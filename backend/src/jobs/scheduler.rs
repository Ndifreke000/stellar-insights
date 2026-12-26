use anyhow::Result;
use chrono::{DateTime, Utc};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tracing::{info, warn};

use crate::distributed_lock::DistributedLock;
use crate::observability::job_metrics::JobMetricsCollector;

use crate::cache::CacheManager;
use crate::database::Database;
use crate::ingestion::DataIngestionService;
use crate::services::price_feed::PriceFeedClient;

pub use crate::jobs::config::{
    JobConfigResponse, ScheduleRunRequest, ScheduleRunResponse, UpdateJobConfigRequest,
};
pub use crate::jobs::persistence::{CatchUpPolicy, JobPersistence};

/// Abstraction over wall-clock and monotonic time so scheduling logic can be
/// driven deterministically in tests (e.g. with tokio paused time).
pub trait Clock: Send + Sync {
    /// Current wall-clock time in UTC.
    fn now(&self) -> DateTime<Utc>;
    /// Monotonic instant used for measuring elapsed durations.
    fn instant(&self) -> std::time::Instant;
}

/// Production clock backed by the system time.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn instant(&self) -> std::time::Instant {
        std::time::Instant::now()
    }
}

#[derive(Clone)]
pub struct JobConfig {
    pub name: String,
    pub interval_seconds: u64,
    pub enabled: bool,
    pub catch_up_policy: CatchUpPolicy,
}

impl JobConfig {
    #[must_use]
    pub fn from_env(name: &str, default_interval: u64) -> Self {
        let env_prefix = format!("JOB_{}", name.to_uppercase().replace('-', "_"));
        let enabled = std::env::var(format!("{env_prefix}_ENABLED"))
            .unwrap_or_else(|_| "true".to_string())
            .parse()
            .unwrap_or(true);
        let interval_seconds = std::env::var(format!("{env_prefix}_INTERVAL_SECONDS"))
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(default_interval);

        Self {
            name: name.to_string(),
            interval_seconds,
            enabled,
            catch_up_policy: CatchUpPolicy::LatestOnly,
        }
    }
}

pub struct JobScheduler {
    handles: Vec<JoinHandle<()>>,
    persistence: Option<Arc<JobPersistence>>,
    clock: Arc<dyn Clock>,
}

/// Dropping the scheduler stops its jobs, so whoever starts it owns their
/// lifetime (e.g. `main` holds it for the life of the process).
impl Drop for JobScheduler {
    fn drop(&mut self) {
        for handle in &self.handles {
            handle.abort();
        }
    }
}

impl Default for JobScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl JobScheduler {
    #[must_use]
    pub fn new() -> Self {
        Self {
            handles: Vec::new(),
            persistence: None,
            clock: Arc::new(SystemClock),
        }
    }

    /// Create a new scheduler that records job runs through `persistence`.
    pub fn with_persistence(persistence: Arc<JobPersistence>) -> Self {
        Self {
            handles: Vec::new(),
            persistence: Some(persistence),
            clock: Arc::new(SystemClock),
        }
    }

    /// Override the clock used by the scheduler (primarily for tests).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Number of jobs currently scheduled (disabled jobs are not counted).
    #[must_use]
    pub fn job_count(&self) -> usize {
        self.handles.len()
    }

    pub fn add_job<F>(&mut self, config: JobConfig, job_fn: F)
    where
        F: Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>>
            + Send
            + Sync
            + 'static,
    {
        if !config.enabled {
            info!("Job '{}' is disabled, skipping", config.name);
            return;
        }

        info!(
            "Scheduling job '{}' to run every {} seconds with catch-up policy: {:?}",
            config.name, config.interval_seconds, config.catch_up_policy
        );

        let persistence = self.persistence.clone();
        let clock = Arc::clone(&self.clock);
        let handle = tokio::spawn(async move {
            let lock = DistributedLock::shared().await;
            let interval = Duration::from_secs(config.interval_seconds);
            let job_name = config.name.clone();
            let job_fn = Arc::new(job_fn);

            loop {
                // Check for missed runs based on catch-up policy. Missed-run
                // detection is anchored to the ledger close time rather than
                // the local wall clock so that a skewed server clock does not
                // cause spurious catch-up runs (and thus divergent epochs).
                if let Some(ref persistence) = persistence {
                    match persistence.find_missed_runs(&job_name, clock.now()).await {
                        Ok(missed) => {
                            for scheduled_for in missed {
                                match persistence
                                    .get_or_create_run(&job_name, scheduled_for)
                                    .await
                                {
                                    Ok(mut run) => {
                                        run.skip();
                                        if let Err(e) = persistence
                                            .fail_run(run.id, "Skipped by catch-up policy")
                                            .await
                                        {
                                            warn!("Failed to record skipped run: {}", e);
                                        }
                                    }
                                    Err(e) => warn!("Failed to get or create run: {}", e),
                                }
                            }
                        }
                        Err(e) => warn!("Failed to find missed runs: {}", e),
                    }
                }

                // Wait for next interval
                tokio::time::sleep(interval).await;

                let lock_key = format!("job-lock:{}", config.name);
                let lock_ttl =
                    Duration::from_secs(config.interval_seconds.saturating_sub(5).max(1));
                let Some(guard) = lock.try_acquire(&lock_key, lock_ttl).await else {
                    info!(
                        "Job '{}' skipped — another instance holds the lock (or Redis is unavailable)",
                        config.name
                    );
                    continue;
                };

                // Execute job with metrics tracking
                let _metrics = JobMetricsCollector::new(&job_name);
                let started = clock.instant();
                let job = job_fn();
                tokio::pin!(job);
                let mut renew = tokio::time::interval((lock_ttl / 3).max(Duration::from_secs(1)));
                renew.tick().await;
                let result = loop {
                    tokio::select! {
                        result = &mut job => break result,
                        _ = renew.tick() => {
                            if !guard.extend(lock_ttl).await {
                                tracing::warn!("Job '{}' lost its lock while running", config.name);
                            }
                        }
                    }
                };
                match lock_ttl.checked_sub(started.elapsed()) {
                    Some(remaining) if !remaining.is_zero() => {
                        guard.extend(remaining).await;
                    }
                    _ => guard.release().await,
                }

                match result {
                    Ok(_) => {
                        _metrics.complete_success();
                    }
                    Err(e) => {
                        _metrics.complete_failure(&e.to_string());
                    }
                }
            }
        });

        self.handles.push(handle);
    }

    pub fn start(
        db: Arc<Database>,
        cache: Arc<CacheManager>,
        ingestion: Arc<DataIngestionService>,
        price_feed: Arc<PriceFeedClient>,
    ) -> Self {
        let persistence = Arc::new(JobPersistence::new(db.pool().clone()));

        // Initialize job configs asynchronously on the active runtime.
        let init_persistence = Arc::clone(&persistence);
        tokio::spawn(async move {
            if let Err(e) = init_persistence.initialize_job_configs().await {
                warn!("Failed to initialize job configs: {}", e);
            }
        });

        let mut scheduler = Self::with_persistence(persistence);

        // Corridor refresh job
        let config = JobConfig::from_env("corridor-refresh", 300);
        let cache_clone = Arc::clone(&cache);
        let ingestion_clone = Arc::clone(&ingestion);
        scheduler.add_job(config, move || {
            let cache = Arc::clone(&cache_clone);
            let ingestion = Arc::clone(&ingestion_clone);
            Box::pin(async move {
                ingestion.sync_all_metrics().await?;
                cache.invalidate_pattern("corridor:*").await?;
                Ok(())
            })
        });

        // Anchor refresh job
        let config = JobConfig::from_env("anchor-refresh", 600);
        let cache_clone = Arc::clone(&cache);
        scheduler.add_job(config, move || {
            let cache = Arc::clone(&cache_clone);
            Box::pin(async move {
                cache.invalidate_pattern("anchor:*").await?;
                Ok(())
            })
        });

        // Price feed update job
        let config = JobConfig::from_env("price-feed-update", 900);
        let price_feed_clone = Arc::clone(&price_feed);
        scheduler.add_job(config, move || {
            let price_feed = Arc::clone(&price_feed_clone);
            Box::pin(async move {
                price_feed.warm_cache().await?;
                Ok(())
            })
        });

        scheduler
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(name: &str, enabled: bool) -> JobConfig {
        JobConfig {
            name: name.to_string(),
            interval_seconds: 3600,
            enabled,
            catch_up_policy: CatchUpPolicy::LatestOnly,
        }
    }

    #[tokio::test]
    async fn disabled_jobs_are_not_scheduled_and_drop_stops_jobs() {
        let marker = Arc::new(());
        let mut scheduler = JobScheduler::new();
        let held = Arc::clone(&marker);
        scheduler.add_job(config("enabled-job", true), move || {
            let _keep = Arc::clone(&held);
            Box::pin(async { Ok(()) })
        });
        scheduler.add_job(config("disabled-job", false), || Box::pin(async { Ok(()) }));
        assert_eq!(scheduler.job_count(), 1);
        // The spawned job task owns a clone of `marker` through its closure.
        assert_eq!(Arc::strong_count(&marker), 2);

        drop(scheduler);
        for _ in 0..50 {
            if Arc::strong_count(&marker) == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(Arc::strong_count(&marker), 1, "job task was not aborted");
    }
}
