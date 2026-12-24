#![allow(clippy::needless_raw_string_hashes)]

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Timelike, Utc};
use std::sync::Arc;
use tokio::time::{interval, Duration as TokioDuration};
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::cache_invalidation::CacheInvalidationService;
use crate::database::Database;
use crate::models::corridor::{CorridorMetrics, HourlyCorridorMetrics, VolumeTrend};
use crate::services::aggregation_finality::{self, BUCKET_HOURLY};
use crate::services::analytics::{compute_metrics_from_payments, filter_merged_accounts};

const MAX_RETRIES: i32 = 3;
const RETRY_DELAY_SECS: u64 = 60;
/// Max queued recompute jobs drained per scheduler tick.
const RECOMPUTE_BATCH_SIZE: i64 = 100;

#[derive(Debug, Clone)]
pub struct AggregationConfig {
    pub interval_hours: u64,
    pub lookback_hours: i64,
    pub batch_size: i64,
}

impl Default for AggregationConfig {
    fn default() -> Self {
        Self {
            interval_hours: 1, // Run every hour
            lookback_hours: 2, // Process last 2 hours of data
            batch_size: 10000, // Process 10k payments at a time
        }
    }
}

pub struct AggregationService {
    db: Arc<Database>,
    config: AggregationConfig,
    /// Evict corridor and metrics caches immediately after each aggregation
    /// run so API readers see fresh data without waiting for TTL expiry (#2790).
    cache_invalidation: Option<Arc<CacheInvalidationService>>,
}

impl AggregationService {
    #[must_use]
    pub fn new(db: Arc<Database>, config: AggregationConfig) -> Self {
        Self {
            db,
            config,
            cache_invalidation: None,
        }
    }

    /// Attach a [`CacheInvalidationService`] so each completed aggregation
    /// run evicts stale corridor/metrics cache keys immediately (#2790).
    #[must_use]
    pub fn with_cache_invalidation(mut self, svc: Arc<CacheInvalidationService>) -> Self {
        self.cache_invalidation = Some(svc);
        self
    }

    /// Invalidate corridor and metrics caches after a successful aggregation
    /// run. Logs but does not propagate errors — a cache miss is preferable
    /// to masking an aggregation failure (#2790).
    async fn invalidate_after_aggregation(&self) {
        let Some(ref svc) = self.cache_invalidation else {
            return;
        };
        if let Err(e) = svc.invalidate_corridors().await {
            warn!("Cache invalidation (corridors) failed after aggregation: {e}");
        }
        if let Err(e) = svc.invalidate_dashboard().await {
            warn!("Cache invalidation (dashboard) failed after aggregation: {e}");
        }
        if let Err(e) = svc.invalidate_metrics().await {
            warn!("Cache invalidation (metrics) failed after aggregation: {e}");
        }
    }

    /// Start the hourly aggregation job scheduler
    pub async fn start_scheduler(self: Arc<Self>) {
        info!(
            "Starting corridor aggregation scheduler (interval: {} hours)",
            self.config.interval_hours
        );

        let mut ticker = interval(TokioDuration::from_secs(self.config.interval_hours * 3600));

        loop {
            ticker.tick().await;

            info!("Triggering hourly corridor aggregation");

            // Check for pending retries first
            if let Err(e) = self.process_pending_retries().await {
                error!("Failed to process pending retries: {}", e);
            }

            // Re-derive buckets touched by late ledger corrections (#3102)
            if let Err(e) = self.process_recompute_queue().await {
                error!("Failed to process aggregation recompute queue: {}", e);
            }

            // Run new aggregation
            if let Err(e) = self.run_hourly_aggregation().await {
                error!("Hourly aggregation failed: {}", e);
                // Continue running despite errors
            }
        }
    }

    /// Fetches every account that has ever appeared as a `source_account` or
    /// `destination_account` on an `account_merges` row, so aggregation can
    /// exclude payments touching those accounts (#2664). Queried directly
    /// against the pool rather than via `AccountMergeDetector` to avoid
    /// threading another dependency through `AggregationService::new`.
    async fn fetch_merged_accounts(&self) -> Result<std::collections::HashSet<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            r"
            SELECT source_account FROM account_merges
            UNION
            SELECT destination_account FROM account_merges
            ",
        )
        .fetch_all(self.db.pool())
        .await
        .context("Failed to fetch merged account set")?;

        Ok(rows.into_iter().map(|(account,)| account).collect())
    }

    /// Backoff before the next retry of a job that has failed `retry_count`
    /// times: `RETRY_DELAY_SECS * 2^(retry_count - 1)`.
    fn retry_backoff(retry_count: i32) -> Duration {
        let exp = u32::try_from(retry_count.saturating_sub(1).clamp(0, 16)).unwrap_or(0);
        Duration::seconds(i64::try_from(RETRY_DELAY_SECS).unwrap_or(60) * (1_i64 << exp))
    }

    /// Re-run hourly jobs marked `pending_retry` (#2985).
    ///
    /// Each retry re-aggregates the job's original window (its `created_at`),
    /// so a window that failed once and then succeeds is aggregated exactly
    /// once; metric writes are upserts keyed on `(corridor_key, hour_bucket)`,
    /// so retries are idempotent per window. Jobs are claimed atomically, so
    /// concurrent schedulers never double-process a window. Retries are
    /// spaced with exponential backoff, and a job that exhausts
    /// `MAX_RETRIES` moves to `failed` (see `handle_job_failure`).
    pub async fn process_pending_retries(&self) -> Result<usize> {
        let jobs = self
            .db
            .aggregation_db()
            .fetch_pending_retry_jobs(MAX_RETRIES)
            .await?;
        let now = Utc::now();
        let mut retried = 0;

        for (job_id, retry_count, created_at, updated_at) in jobs {
            let last_failure = DateTime::parse_from_rfc3339(&updated_at)
                .map(|t| t.with_timezone(&Utc))
                .unwrap_or(now);
            if now < last_failure + Self::retry_backoff(retry_count) {
                continue;
            }
            let Ok(window_end) = DateTime::parse_from_rfc3339(&created_at) else {
                warn!(
                    "Job {} has unparseable created_at {:?}; marking failed",
                    job_id, created_at
                );
                self.update_job_status(&job_id, "failed", Some("unparseable job window"))
                    .await?;
                continue;
            };
            if !self.db.aggregation_db().claim_retry_job(&job_id).await? {
                continue;
            }

            info!(
                "Retrying aggregation job {} (attempt {})",
                job_id,
                retry_count + 1
            );
            retried += 1;
            match self
                .execute_aggregation(&job_id, window_end.with_timezone(&Utc))
                .await
            {
                Ok(count) => {
                    info!(
                        "Retry of job {} succeeded ({} corridor metrics)",
                        job_id, count
                    );
                    self.update_job_status(&job_id, "completed", None).await?;
                    self.invalidate_after_aggregation().await;
                }
                Err(e) => {
                    error!("Retry of job {} failed: {}", job_id, e);
                    self.handle_job_failure(&job_id, &e.to_string()).await?;
                }
            }
        }

        Ok(retried)
    }

    /// Run the hourly aggregation job
    pub async fn run_hourly_aggregation(&self) -> Result<()> {
        let job_id = Uuid::new_v4().to_string();
        let now = Utc::now();

        // Create job record
        self.create_job_record(&job_id, "hourly").await?;

        // Update job status to running
        self.update_job_status(&job_id, "running", None).await?;

        match self.execute_aggregation(&job_id, now).await {
            Ok(metrics_count) => {
                info!(
                    "Aggregation completed successfully. Processed {} corridor metrics",
                    metrics_count
                );
                self.update_job_status(&job_id, "completed", None).await?;
                // Evict stale cache entries so API consumers see fresh aggregated
                // data immediately rather than waiting for TTL expiry (#2790).
                self.invalidate_after_aggregation().await;
                Ok(())
            }
            Err(e) => {
                error!("Aggregation failed: {}", e);
                self.handle_job_failure(&job_id, &e.to_string()).await?;
                Err(e)
            }
        }
    }

    /// Drain the recompute queue that `aggregation_finality::upsert_ledger`
    /// fills when a final ledger is rewritten. Returns the number of jobs
    /// completed. A failing job stops the drain and stays queued, so it is
    /// retried on the next tick rather than being skipped.
    pub async fn process_recompute_queue(&self) -> Result<usize> {
        let pool = self.db.aggregation_db().pool().clone();
        let jobs = aggregation_finality::pending_recomputes(&pool, RECOMPUTE_BATCH_SIZE).await?;
        let mut completed = 0;
        for job in jobs {
            // Daily buckets are derived from hourly rows, and
            // `affected_buckets` enqueues the hourly siblings alongside them.
            if job.bucket_kind == BUCKET_HOURLY {
                self.recompute_hourly_bucket(job.bucket_start)
                    .await
                    .with_context(|| {
                        format!(
                            "Failed to recompute hourly bucket {}",
                            job.bucket_start.to_rfc3339()
                        )
                    })?;
            }
            aggregation_finality::mark_recomputed(&pool, job.id).await?;
            completed += 1;
        }
        if completed > 0 {
            info!("Recomputed {} queued aggregation bucket(s)", completed);
            self.invalidate_after_aggregation().await;
        }
        Ok(completed)
    }

    /// Rebuild one hourly bucket from raw payments: delete its rows, then
    /// store the fresh aggregate. Refuses to write when the bucket may exceed
    /// `batch_size`, so a truncated bucket is never stored.
    async fn recompute_hourly_bucket(&self, bucket_start: DateTime<Utc>) -> Result<()> {
        let bucket_end = bucket_start + Duration::hours(1);
        let payments = self
            .db
            .fetch_payments_by_timerange(bucket_start, bucket_end, self.config.batch_size)
            .await
            .context("Failed to fetch payments for recomputation")?;
        if i64::try_from(payments.len()).unwrap_or(i64::MAX) >= self.config.batch_size {
            anyhow::bail!(
                "bucket {} has {} payments (batch_size {}); refusing partial recompute",
                bucket_start.to_rfc3339(),
                payments.len(),
                self.config.batch_size
            );
        }

        // Same merged-account exclusion as the regular run, so both paths agree.
        let merged_accounts = self.fetch_merged_accounts().await?;
        let (payments, _excluded) = filter_merged_accounts(&payments, &merged_accounts);

        let corridor_metrics = compute_metrics_from_payments(&payments);
        let hourly_metrics = self.group_by_hour_bucket(corridor_metrics, bucket_start);

        self.db
            .delete_hourly_corridor_metrics_at(bucket_start)
            .await?;
        self.store_hourly_metrics(hourly_metrics).await?;
        Ok(())
    }

    /// Execute the actual aggregation logic
    async fn execute_aggregation(&self, job_id: &str, now: DateTime<Utc>) -> Result<usize> {
        // Calculate time window for aggregation
        let end_time = now;
        let start_time = end_time - Duration::hours(self.config.lookback_hours);

        info!(
            "Aggregating corridor metrics from {} to {}",
            start_time.to_rfc3339(),
            end_time.to_rfc3339()
        );

        // Fetch payments from the time window
        let payments = self
            .db
            .fetch_payments_by_timerange(start_time, end_time, self.config.batch_size)
            .await
            .context("Failed to fetch payments for aggregation")?;

        if payments.is_empty() {
            info!("No payments found in time window");
            return Ok(0);
        }

        info!("Processing {} payments", payments.len());

        // Exclude payments touching a merged account before aggregating —
        // otherwise a one-off balance dump into/out of a merged account can
        // distort a corridor's success rate and volume (#2664).
        let merged_accounts = self.fetch_merged_accounts().await.unwrap_or_else(|e| {
            warn!(
                "Failed to load merged-account set, proceeding without filtering: {}",
                e
            );
            std::collections::HashSet::new()
        });
        let (payments, excluded) = filter_merged_accounts(&payments, &merged_accounts);
        if excluded > 0 {
            info!(
                "Excluded {} payment(s) touching a merged account from this aggregation window",
                excluded
            );
        }

        if payments.is_empty() {
            info!("No payments remaining after merged-account filtering");
            return Ok(0);
        }

        // Compute metrics for each corridor
        let corridor_metrics = compute_metrics_from_payments(&payments);

        if corridor_metrics.is_empty() {
            info!("No corridor metrics computed");
            return Ok(0);
        }

        // Group metrics by hour bucket
        let hourly_metrics = self.group_by_hour_bucket(corridor_metrics, start_time);

        // Store aggregated metrics
        let stored_count = self.store_hourly_metrics(hourly_metrics).await?;

        // Update last processed hour
        let last_hour = self.truncate_to_hour(end_time);
        self.update_last_processed_hour(job_id, last_hour).await?;

        Ok(stored_count)
    }

    /// Group metrics by hour bucket
    fn group_by_hour_bucket(
        &self,
        metrics: Vec<CorridorMetrics>,
        _start_time: DateTime<Utc>, // Reserved for future time-based filtering
    ) -> Vec<HourlyCorridorMetrics> {
        use std::collections::HashMap;

        let mut hourly_map: HashMap<(String, String), HourlyCorridorMetrics> = HashMap::new();

        for metric in metrics {
            let hour_bucket = self.truncate_to_hour(metric.date);
            let key = (metric.corridor_key.clone(), hour_bucket.to_rfc3339());

            hourly_map
                .entry(key)
                .and_modify(|existing| Self::merge_hourly_metric(existing, &metric))
                .or_insert_with(|| Self::new_hourly_metric(&metric, hour_bucket));
        }

        // Recalculate success rates
        hourly_map
            .into_values()
            .map(Self::recalculate_success_rate)
            .collect()
    }

    fn merge_hourly_metric(existing: &mut HourlyCorridorMetrics, metric: &CorridorMetrics) {
        let previous_total = existing.total_transactions;
        existing.total_transactions += metric.total_transactions;
        existing.successful_transactions += metric.successful_transactions;
        existing.failed_transactions += metric.failed_transactions;
        existing.volume_usd += metric.volume_usd;

        existing.avg_settlement_latency_ms = Self::merge_latency(
            existing.avg_settlement_latency_ms,
            previous_total,
            metric.avg_settlement_latency_ms,
            metric.total_transactions,
        );

        // Calculate midpoint for liquidity depth manually as f64 doesn't have .midpoint()
        existing.liquidity_depth_usd =
            (existing.liquidity_depth_usd + metric.liquidity_depth_usd) / 2.0;
    }

    fn merge_latency(
        current_latency: Option<i32>,
        current_weight: i64,
        new_latency: Option<i32>,
        new_weight: i64,
    ) -> Option<i32> {
        let incoming = new_latency?;
        let existing = i64::from(current_latency.unwrap_or(0));
        let weighted_sum = existing * current_weight + i64::from(incoming) * new_weight;
        let total_weight = current_weight + new_weight;

        if total_weight > 0 {
            Some((weighted_sum / total_weight) as i32)
        } else {
            Some(incoming)
        }
    }

    fn new_hourly_metric(
        metric: &CorridorMetrics,
        hour_bucket: DateTime<Utc>,
    ) -> HourlyCorridorMetrics {
        HourlyCorridorMetrics {
            id: Uuid::new_v4().to_string(),
            corridor_key: metric.corridor_key.clone(),
            asset_a_code: metric.source_asset_code.clone(),
            asset_a_issuer: metric.source_asset_issuer.clone(),
            asset_b_code: metric.destination_asset_code.clone(),
            asset_b_issuer: metric.destination_asset_issuer.clone(),
            hour_bucket,
            total_transactions: metric.total_transactions,
            successful_transactions: metric.successful_transactions,
            failed_transactions: metric.failed_transactions,
            success_rate: metric.success_rate,
            volume_usd: metric.volume_usd,
            avg_slippage_bps: 0.0,
            avg_settlement_latency_ms: metric.avg_settlement_latency_ms,
            liquidity_depth_usd: metric.liquidity_depth_usd,
        }
    }

    fn recalculate_success_rate(mut metric: HourlyCorridorMetrics) -> HourlyCorridorMetrics {
        if metric.total_transactions > 0 {
            metric.success_rate =
                (metric.successful_transactions as f64 / metric.total_transactions as f64) * 100.0;
        }
        metric
    }

    /// Store hourly metrics in the database
    async fn store_hourly_metrics(&self, metrics: Vec<HourlyCorridorMetrics>) -> Result<usize> {
        let count = metrics.len();

        for metric in metrics {
            // Convert to database model type
            let db_metric = crate::models::corridor::HourlyCorridorMetrics {
                id: metric.id.clone(),
                corridor_key: metric.corridor_key.clone(),
                asset_a_code: metric.asset_a_code.clone(),
                asset_a_issuer: metric.asset_a_issuer.clone(),
                asset_b_code: metric.asset_b_code.clone(),
                asset_b_issuer: metric.asset_b_issuer.clone(),
                hour_bucket: metric.hour_bucket,
                total_transactions: metric.total_transactions,
                successful_transactions: metric.successful_transactions,
                failed_transactions: metric.failed_transactions,
                success_rate: metric.success_rate,
                volume_usd: metric.volume_usd,
                avg_slippage_bps: metric.avg_slippage_bps,
                avg_settlement_latency_ms: metric.avg_settlement_latency_ms,
                liquidity_depth_usd: metric.liquidity_depth_usd,
            };
            self.db
                .upsert_hourly_corridor_metric(&db_metric)
                .await
                .context("Failed to store hourly corridor metric")?;
        }

        info!("Stored {} hourly corridor metrics", count);
        Ok(count)
    }

    /// Truncate datetime to hour boundary
    fn truncate_to_hour(&self, dt: DateTime<Utc>) -> DateTime<Utc> {
        dt.with_minute(0)
            .and_then(|d| d.with_second(0))
            .and_then(|d| d.with_nanosecond(0))
            .unwrap_or(dt)
    }

    /// Create a new job record
    async fn create_job_record(&self, job_id: &str, job_type: &str) -> Result<()> {
        self.db
            .create_aggregation_job(job_id, job_type)
            .await
            .context("Failed to create job record")
    }

    /// Update job status
    async fn update_job_status(
        &self,
        job_id: &str,
        status: &str,
        error_message: Option<&str>,
    ) -> Result<()> {
        self.db
            .update_aggregation_job_status(job_id, status, error_message)
            .await
            .context("Failed to update job status")
    }

    /// Update last processed hour
    async fn update_last_processed_hour(
        &self,
        job_id: &str,
        last_hour: DateTime<Utc>,
    ) -> Result<()> {
        self.db
            .update_last_processed_hour(job_id, &last_hour.to_rfc3339())
            .await
            .context("Failed to update last processed hour")
    }

    /// Handle job failure with retry logic
    async fn handle_job_failure(&self, job_id: &str, error_message: &str) -> Result<()> {
        let retry_count = self.db.get_job_retry_count(job_id).await?;

        if retry_count < MAX_RETRIES {
            warn!(
                "Job {} failed (attempt {}/{}). Will retry in {} seconds",
                job_id,
                retry_count + 1,
                MAX_RETRIES,
                RETRY_DELAY_SECS
            );

            self.db
                .increment_job_retry_count(job_id)
                .await
                .context("Failed to increment retry count")?;

            // Mark for retry - actual retry will be handled by scheduler
            self.update_job_status(job_id, "pending_retry", Some(error_message))
                .await?;
        } else {
            error!(
                alert = "aggregation_job_failed",
                "Job {} failed after {} retries. Marking as failed.", job_id, MAX_RETRIES
            );
            crate::observability::job_metrics::JOB_FAILURES_TOTAL
                .with_label_values(&["corridor_aggregation_hourly", "max_retries_exceeded"])
                .inc();
            self.update_job_status(job_id, "failed", Some(error_message))
                .await?;
        }

        Ok(())
    }

    /// Calculate volume trends for corridors
    pub async fn calculate_volume_trends(&self, hours: i64) -> Result<Vec<VolumeTrend>> {
        let end_time = Utc::now();
        let start_time = end_time - Duration::hours(hours);

        let metrics = self
            .db
            .fetch_hourly_metrics_by_timerange(start_time, end_time)
            .await
            .context("Failed to fetch hourly metrics for trend calculation")?;

        let trends = self.compute_volume_trends(metrics);
        Ok(trends)
    }

    /// Compute volume trends from hourly metrics
    fn compute_volume_trends(&self, metrics: Vec<HourlyCorridorMetrics>) -> Vec<VolumeTrend> {
        use std::collections::HashMap;

        let mut corridor_volumes: HashMap<String, Vec<(DateTime<Utc>, f64)>> = HashMap::new();

        for metric in metrics {
            corridor_volumes
                .entry(metric.corridor_key.clone())
                .or_default()
                .push((metric.hour_bucket, metric.volume_usd));
        }

        corridor_volumes
            .into_iter()
            .map(|(corridor_key, mut volumes)| {
                volumes.sort_by_key(|(time, _)| *time);

                let total_volume: f64 = volumes.iter().map(|(_, v)| v).sum();
                let avg_volume = if volumes.is_empty() {
                    0.0
                } else {
                    total_volume / volumes.len() as f64
                };

                // Calculate trend (simple linear regression slope)
                let trend = if volumes.len() >= 2 {
                    let first_half: f64 = volumes
                        .iter()
                        .take(volumes.len() / 2)
                        .map(|(_, v)| v)
                        .sum::<f64>()
                        / (volumes.len() / 2) as f64;

                    let second_half: f64 = volumes
                        .iter()
                        .skip(volumes.len() / 2)
                        .map(|(_, v)| v)
                        .sum::<f64>()
                        / (volumes.len() - volumes.len() / 2) as f64;

                    if first_half > 0.0 {
                        ((second_half - first_half) / first_half) * 100.0
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };

                VolumeTrend {
                    corridor_key,
                    total_volume,
                    avg_volume,
                    trend_percentage: trend,
                    data_points: volumes.len(),
                }
            })
            .collect()
    }
}

impl Clone for AggregationService {
    fn clone(&self) -> Self {
        Self {
            db: Arc::clone(&self.db),
            config: self.config.clone(),
            cache_invalidation: self.cache_invalidation.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;
    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::Executor;
    use sqlx::{Row, SqlitePool};
    use std::str::FromStr;
    use tempfile::TempDir;
    use uuid::Uuid;

    async fn setup_aggregation_schema(pool: &SqlitePool) {
        pool.execute(
            r#"
            CREATE TABLE IF NOT EXISTS payments (
                id TEXT PRIMARY KEY,
                transaction_hash TEXT NOT NULL,
                source_account TEXT NOT NULL,
                destination_account TEXT NOT NULL,
                asset_type TEXT NOT NULL,
                asset_code TEXT,
                asset_issuer TEXT,
                amount REAL NOT NULL,
                created_at TEXT NOT NULL
            )
            "#,
        )
        .await
        .expect("payments table creation should succeed");

        pool.execute(
            r#"
            CREATE TABLE IF NOT EXISTS corridor_metrics_hourly (
                id TEXT PRIMARY KEY,
                corridor_key TEXT NOT NULL,
                asset_a_code TEXT NOT NULL,
                asset_a_issuer TEXT NOT NULL,
                asset_b_code TEXT NOT NULL,
                asset_b_issuer TEXT NOT NULL,
                hour_bucket TEXT NOT NULL,
                total_transactions INTEGER DEFAULT 0,
                successful_transactions INTEGER DEFAULT 0,
                failed_transactions INTEGER DEFAULT 0,
                success_rate REAL DEFAULT 0,
                volume_usd REAL DEFAULT 0,
                avg_slippage_bps REAL DEFAULT 0,
                avg_settlement_latency_ms INTEGER,
                liquidity_depth_usd REAL DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(corridor_key, hour_bucket)
            )
            "#,
        )
        .await
        .expect("corridor_metrics_hourly table creation should succeed");

        pool.execute(
            r#"
            CREATE TABLE IF NOT EXISTS aggregation_jobs (
                id TEXT PRIMARY KEY,
                job_type TEXT NOT NULL,
                status TEXT NOT NULL,
                start_time TEXT,
                end_time TEXT,
                last_processed_hour TEXT,
                error_message TEXT,
                retry_count INTEGER DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP
            )
            "#,
        )
        .await
        .expect("aggregation_jobs table creation should succeed");
    }

    async fn setup_test_db() -> (Arc<Database>, TempDir) {
        let temp_dir = TempDir::new().expect("temp dir creation should succeed");
        let db_path = temp_dir.path().join("aggregation-tests.db");
        let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", db_path.display()))
            .expect("sqlite connect options should parse")
            .create_if_missing(true);

        let pool = SqlitePool::connect_with(options)
            .await
            .expect("sqlite pool should connect");
        setup_aggregation_schema(&pool).await;

        (Arc::new(Database::new(pool)), temp_dir)
    }

    async fn insert_test_payment(
        db: &Database,
        created_at: DateTime<Utc>,
        amount: f64,
        asset_code: &str,
        asset_issuer: &str,
    ) {
        sqlx::query(
            r#"
            INSERT INTO payments (
                id,
                transaction_hash,
                source_account,
                destination_account,
                asset_type,
                asset_code,
                asset_issuer,
                amount,
                created_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(Uuid::new_v4().to_string())
        .bind(format!("tx-{}", Uuid::new_v4()))
        .bind("G_SOURCE")
        .bind("G_DESTINATION")
        .bind("credit_alphanum4")
        .bind(asset_code)
        .bind(asset_issuer)
        .bind(amount)
        .bind(created_at.to_rfc3339())
        .execute(db.pool())
        .await
        .expect("test payment insert should succeed");
    }

    #[tokio::test]
    async fn test_truncate_to_hour() {
        let pool = sqlx::SqlitePool::connect(":memory:")
            .await
            .expect("in-memory sqlite pool should connect");
        setup_aggregation_schema(&pool).await;
        let service =
            AggregationService::new(Arc::new(Database::new(pool)), AggregationConfig::default());

        let now = Utc::now();
        let truncated = service.truncate_to_hour(now);

        assert_eq!(truncated.minute(), 0);
        assert_eq!(truncated.second(), 0);
        assert_eq!(truncated.nanosecond(), 0);
    }

    #[tokio::test]
    async fn test_aggregate_hourly_metrics() {
        let (db, _temp_dir) = setup_test_db().await;
        let now = Utc::now();
        let start_time = now - Duration::minutes(30);
        let older_time = now - Duration::minutes(90);

        insert_test_payment(&db, start_time, 125.0, "USDC", "issuer1").await;
        insert_test_payment(&db, older_time, 75.0, "USDC", "issuer1").await;

        let service = AggregationService::new(Arc::clone(&db), AggregationConfig::default());
        let result = service.run_hourly_aggregation().await;

        assert!(result.is_ok());

        let metrics_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM corridor_metrics_hourly")
            .fetch_one(db.pool())
            .await
            .expect("metrics count query should succeed");
        assert!(metrics_count > 0);

        let metric = sqlx::query(
            r#"
            SELECT corridor_key, total_transactions, successful_transactions, volume_usd
            FROM corridor_metrics_hourly
            LIMIT 1
            "#,
        )
        .fetch_one(db.pool())
        .await
        .expect("metric row query should succeed");

        assert_eq!(
            metric.get::<String, _>("corridor_key"),
            "USDC:issuer1->USDC:issuer1"
        );
        assert_eq!(metric.get::<i64, _>("total_transactions"), 2);
        assert_eq!(metric.get::<i64, _>("successful_transactions"), 2);
        assert_eq!(metric.get::<f64, _>("volume_usd"), 200.0);

        let job = sqlx::query(
            r#"
            SELECT status, last_processed_hour
            FROM aggregation_jobs
            ORDER BY created_at DESC
            LIMIT 1
            "#,
        )
        .fetch_one(db.pool())
        .await
        .expect("aggregation job row query should succeed");

        assert_eq!(job.get::<String, _>("status"), "completed");
        assert!(job
            .get::<Option<String>, _>("last_processed_hour")
            .is_some());
    }

    #[tokio::test]
    async fn test_aggregate_with_no_data() {
        let (db, _temp_dir) = setup_test_db().await;
        let service = AggregationService::new(Arc::clone(&db), AggregationConfig::default());

        let result = service.run_hourly_aggregation().await;
        assert!(result.is_ok());

        let metrics_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM corridor_metrics_hourly")
            .fetch_one(db.pool())
            .await
            .expect("metrics count query should succeed");
        assert_eq!(metrics_count, 0);

        let status: String = sqlx::query_scalar(
            "SELECT status FROM aggregation_jobs ORDER BY created_at DESC LIMIT 1",
        )
        .fetch_one(db.pool())
        .await
        .expect("aggregation job status query should succeed");
        assert_eq!(status, "completed");
    }

    async fn insert_retry_job(db: &Database, id: &str, retry_count: i32, failed_secs_ago: i64) {
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO aggregation_jobs (id, job_type, status, retry_count, created_at, updated_at)
             VALUES (?, 'hourly', 'pending_retry', ?, ?, ?)",
        )
        .bind(id)
        .bind(retry_count)
        .bind(now.to_rfc3339())
        .bind((now - Duration::seconds(failed_secs_ago)).to_rfc3339())
        .execute(db.pool())
        .await
        .expect("insert retry job");
    }

    async fn job_status(db: &Database, id: &str) -> String {
        sqlx::query_scalar("SELECT status FROM aggregation_jobs WHERE id = ?")
            .bind(id)
            .fetch_one(db.pool())
            .await
            .expect("job status")
    }

    #[tokio::test]
    async fn test_pending_retry_is_aggregated_once() {
        let (db, _temp_dir) = setup_test_db().await;
        insert_test_payment(
            &db,
            Utc::now() - Duration::minutes(10),
            50.0,
            "USDC",
            "issuer1",
        )
        .await;
        insert_retry_job(&db, "job-1", 1, 3600).await;

        let service = AggregationService::new(Arc::clone(&db), AggregationConfig::default());
        assert_eq!(service.process_pending_retries().await.unwrap(), 1);
        assert_eq!(job_status(&db, "job-1").await, "completed");

        // A second pass must not pick the completed window up again.
        assert_eq!(service.process_pending_retries().await.unwrap(), 0);
        let total: i64 =
            sqlx::query_scalar("SELECT SUM(total_transactions) FROM corridor_metrics_hourly")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(total, 1);
    }

    #[tokio::test]
    async fn test_pending_retry_respects_backoff() {
        let (db, _temp_dir) = setup_test_db().await;
        insert_retry_job(&db, "job-2", 2, 1).await;
        let service = AggregationService::new(Arc::clone(&db), AggregationConfig::default());
        assert_eq!(service.process_pending_retries().await.unwrap(), 0);
        assert_eq!(job_status(&db, "job-2").await, "pending_retry");
    }

    #[tokio::test]
    async fn test_claim_retry_job_is_exclusive() {
        let (db, _temp_dir) = setup_test_db().await;
        insert_retry_job(&db, "job-3", 1, 3600).await;
        let agg = db.aggregation_db();
        assert!(agg.claim_retry_job("job-3").await.unwrap());
        assert!(!agg.claim_retry_job("job-3").await.unwrap());
    }

    #[tokio::test]
    async fn test_retry_exhaustion_marks_failed_and_counts_metric() {
        let (db, _temp_dir) = setup_test_db().await;
        insert_retry_job(&db, "job-4", MAX_RETRIES, 0).await;
        let service = AggregationService::new(Arc::clone(&db), AggregationConfig::default());
        let metric = crate::observability::job_metrics::JOB_FAILURES_TOTAL
            .with_label_values(&["corridor_aggregation_hourly", "max_retries_exceeded"]);
        let before = metric.get();
        service.handle_job_failure("job-4", "boom").await.unwrap();
        assert_eq!(job_status(&db, "job-4").await, "failed");
        assert_eq!(metric.get(), before + 1);
    }
}
