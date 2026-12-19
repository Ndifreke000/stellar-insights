//! Corridor insights computed from the stored hourly aggregates:
//! trends with period-over-period comparison, anomaly detection and an
//! explainable health score.

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::Response,
    routing::get,
    Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::cache::helpers::cached_query;
use crate::cache::keys;
use crate::error::{ApiError, ApiResult};
use crate::services::corridor_anomalies::{
    self, detect_all, detect_corridor, Anomaly, DetectionConfig, Severity,
};
use crate::services::corridor_health::{score_corridor, HealthScore};
use crate::services::corridor_series::{
    self, bucketize, current_hour_end, load_hourly, pct_change, summarize, Bucket, PeriodSummary,
    SeriesPoint, Window,
};
use crate::state::AppState;

/// Trends are recomputed at most every two minutes per corridor/window.
const TRENDS_TTL_SECS: usize = 120;
/// Anomaly scans and health scores change at most once per aggregation run.
const ANOMALY_TTL_SECS: usize = 300;
/// Bounds for the caller-supplied anomaly threshold.
const MIN_THRESHOLD: f64 = 2.0;
const MAX_THRESHOLD: f64 = 10.0;
/// Bounds for the number of most recent hours scored.
const MAX_DETECT_HOURS: usize = 72;
/// Maximum anomalies returned by the cross-corridor feed.
const MAX_FEED_LIMIT: usize = 200;

pub(crate) fn validated_key(key: &str) -> ApiResult<()> {
    corridor_series::validate_corridor_key(key)
        .map_err(|msg| ApiError::bad_request("INVALID_CORRIDOR_FORMAT", msg))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct TrendsQuery {
    /// `24h`, `7d` (default), `30d` or `90d`.
    pub window: Option<String>,
    /// `hour` or `day`; defaults to hourly up to 7d, daily beyond.
    pub bucket: Option<String>,
}

/// Change of the current period against the previous one of equal length.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct PeriodChange {
    /// Percent change; `null` when the previous period had none.
    pub volume_usd_pct: Option<f64>,
    pub total_transactions_pct: Option<f64>,
    /// Difference in percentage points.
    pub success_rate_pts: Option<f64>,
    pub avg_latency_ms_pct: Option<f64>,
    pub avg_liquidity_depth_usd_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CorridorTrendsResponse {
    pub corridor_key: String,
    pub window: Window,
    pub bucket: Bucket,
    /// Inclusive start of the current period.
    pub from: DateTime<Utc>,
    /// Exclusive end (end of the current hour).
    pub to: DateTime<Utc>,
    pub series: Vec<SeriesPoint>,
    pub current: PeriodSummary,
    pub previous: PeriodSummary,
    pub change: PeriodChange,
    pub generated_at: DateTime<Utc>,
}

#[must_use]
pub fn compare(current: &PeriodSummary, previous: &PeriodSummary) -> PeriodChange {
    let opt_pct = |c: Option<f64>, p: Option<f64>| match (c, p) {
        (Some(c), Some(p)) => pct_change(c, p),
        _ => None,
    };
    PeriodChange {
        volume_usd_pct: pct_change(current.volume_usd, previous.volume_usd),
        total_transactions_pct: pct_change(
            current.total_transactions as f64,
            previous.total_transactions as f64,
        ),
        success_rate_pts: match (current.success_rate, previous.success_rate) {
            (Some(c), Some(p)) => Some(((c - p) * 100.0).round() / 100.0),
            _ => None,
        },
        avg_latency_ms_pct: opt_pct(current.avg_latency_ms, previous.avg_latency_ms),
        avg_liquidity_depth_usd_pct: pct_change(
            current.avg_liquidity_depth_usd,
            previous.avg_liquidity_depth_usd,
        ),
    }
}

/// Build the trends response for a corridor (no caching).
pub async fn build_trends(
    pool: &sqlx::SqlitePool,
    corridor_key: &str,
    window: Window,
    bucket: Bucket,
    now: DateTime<Utc>,
) -> anyhow::Result<Option<CorridorTrendsResponse>> {
    let to = current_hour_end(now);
    let from = to - window.duration();
    let prev_from = from - window.duration();

    let rows = load_hourly(pool, Some(corridor_key), prev_from, to).await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let split = rows.partition_point(|r| r.hour < from);
    let (previous_rows, current_rows) = rows.split_at(split);

    let current = summarize(current_rows);
    let previous = summarize(previous_rows);
    Ok(Some(CorridorTrendsResponse {
        corridor_key: corridor_key.to_string(),
        window,
        bucket,
        from,
        to,
        series: bucketize(current_rows, bucket, from, to),
        change: compare(&current, &previous),
        current,
        previous,
        generated_at: now,
    }))
}

/// Corridor time series with current-vs-previous period comparison.
#[utoipa::path(
    get,
    path = "/api/corridors/{corridor_key}/trends",
    params(
        ("corridor_key" = String, Path, description = "Corridor key, e.g. USDC:GA5Z...->XLM:native"),
        TrendsQuery
    ),
    responses(
        (status = 200, description = "Bucketed series and period comparison", body = CorridorTrendsResponse),
        (status = 304, description = "Not modified (ETag match)"),
        (status = 400, description = "Invalid corridor key, window or bucket"),
        (status = 404, description = "No stored data for this corridor in the window or the one before it")
    ),
    tag = "Corridors"
)]
pub async fn get_corridor_trends(
    State(state): State<AppState>,
    Path(corridor_key): Path<String>,
    Query(params): Query<TrendsQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    validated_key(&corridor_key)?;
    let window = Window::parse(params.window.as_deref(), Window::Week)
        .map_err(|m| ApiError::bad_request("INVALID_WINDOW", m))?;
    let bucket = Bucket::parse(params.bucket.as_deref(), window.default_bucket())
        .map_err(|m| ApiError::bad_request("INVALID_BUCKET", m))?;
    if window == Window::Quarter && bucket == Bucket::Hour {
        return Err(ApiError::bad_request(
            "INVALID_BUCKET",
            "hourly buckets are limited to windows of 30 days or less",
        ));
    }

    let cache_key = format!(
        "{}:corridor:trends:{}:{}:{}",
        keys::active_network(),
        corridor_key,
        window.as_str(),
        bucket.as_str()
    );
    let pool = state.db.pool().clone();
    let response: Option<CorridorTrendsResponse> =
        cached_query(&state.cache, &cache_key, TRENDS_TTL_SECS, || async {
            build_trends(&pool, &corridor_key, window, bucket, Utc::now()).await
        })
        .await?;
    let Some(response) = response else {
        return Err(ApiError::not_found(
            "NO_CORRIDOR_DATA",
            "No stored metrics for this corridor in the requested window",
        ));
    };
    Ok(crate::http_cache::cached_json_response(
        &headers,
        &cache_key,
        &response,
        TRENDS_TTL_SECS,
    )?)
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct AnomalyQuery {
    /// Baseline history to compare against: `24h`, `7d` (default), `30d`.
    pub lookback: Option<String>,
    /// Robust z-score threshold, 2-10 (default 3.5).
    pub threshold: Option<f64>,
    /// Most recent hours that are scored, 1-72 (default 24).
    pub detect_hours: Option<usize>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct AnomalyFeedQuery {
    /// Robust z-score threshold, 2-10 (default 3.5).
    pub threshold: Option<f64>,
    /// Only report anomalies at or above this severity
    /// (`medium` default, `high`, `critical`).
    pub min_severity: Option<String>,
    /// Only harmful movements (volume drops, failure/latency spikes).
    pub adverse_only: Option<bool>,
    /// Maximum anomalies returned, 1-200 (default 50).
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AnomalyReport {
    /// Set for the per-corridor endpoint, `null` for the feed.
    pub corridor_key: Option<String>,
    pub threshold: f64,
    pub detect_hours: usize,
    /// Start of the baseline history.
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    /// Corridors that had data in the range.
    pub corridors_scanned: usize,
    pub anomalies: Vec<Anomaly>,
    pub generated_at: DateTime<Utc>,
}

fn detection_config(threshold: Option<f64>, detect_hours: Option<usize>) -> ApiResult<DetectionConfig> {
    let threshold = threshold.unwrap_or(corridor_anomalies::DEFAULT_THRESHOLD);
    if !threshold.is_finite() || !(MIN_THRESHOLD..=MAX_THRESHOLD).contains(&threshold) {
        return Err(ApiError::bad_request(
            "INVALID_THRESHOLD",
            format!("threshold must be between {MIN_THRESHOLD} and {MAX_THRESHOLD}"),
        ));
    }
    let detect_hours = detect_hours.unwrap_or(24);
    if !(1..=MAX_DETECT_HOURS).contains(&detect_hours) {
        return Err(ApiError::bad_request(
            "INVALID_DETECT_HOURS",
            format!("detect_hours must be between 1 and {MAX_DETECT_HOURS}"),
        ));
    }
    Ok(DetectionConfig {
        threshold,
        detect_hours,
    })
}

/// Scan one corridor (or all, with `None`) for anomalies.
pub async fn build_anomaly_report(
    pool: &sqlx::SqlitePool,
    corridor_key: Option<&str>,
    lookback: Window,
    config: DetectionConfig,
    now: DateTime<Utc>,
) -> anyhow::Result<AnomalyReport> {
    let to = current_hour_end(now);
    let from = to - lookback.duration();
    let rows = load_hourly(pool, corridor_key, from, to).await?;
    let corridors_scanned = rows
        .iter()
        .map(|r| r.corridor_key.as_str())
        .collect::<std::collections::HashSet<_>>()
        .len();
    let anomalies = if corridor_key.is_some() {
        let mut found = detect_corridor(&rows, config);
        corridor_anomalies::sort_anomalies(&mut found);
        found
    } else {
        detect_all(rows, config)
    };
    Ok(AnomalyReport {
        corridor_key: corridor_key.map(str::to_string),
        threshold: config.threshold,
        detect_hours: config.detect_hours,
        from,
        to,
        corridors_scanned,
        anomalies,
        generated_at: now,
    })
}

/// Anomalies in one corridor's recent hours.
#[utoipa::path(
    get,
    path = "/api/corridors/{corridor_key}/anomalies",
    params(
        ("corridor_key" = String, Path, description = "Corridor key"),
        AnomalyQuery
    ),
    responses(
        (status = 200, description = "Detected anomalies, most severe first", body = AnomalyReport),
        (status = 400, description = "Invalid corridor key or parameters")
    ),
    tag = "Corridors"
)]
pub async fn get_corridor_anomalies(
    State(state): State<AppState>,
    Path(corridor_key): Path<String>,
    Query(params): Query<AnomalyQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    validated_key(&corridor_key)?;
    let lookback = Window::parse(params.lookback.as_deref(), Window::Week)
        .map_err(|m| ApiError::bad_request("INVALID_LOOKBACK", m))?;
    if lookback == Window::Quarter {
        return Err(ApiError::bad_request(
            "INVALID_LOOKBACK",
            "lookback must be 24h, 7d or 30d",
        ));
    }
    let config = detection_config(params.threshold, params.detect_hours)?;
    let cache_key = format!(
        "{}:corridor:anomalies:{}:{}:{}:{}",
        keys::active_network(),
        corridor_key,
        lookback.as_str(),
        config.threshold,
        config.detect_hours
    );
    let pool = state.db.pool().clone();
    let report = cached_query(&state.cache, &cache_key, ANOMALY_TTL_SECS, || async {
        build_anomaly_report(&pool, Some(&corridor_key), lookback, config, Utc::now()).await
    })
    .await?;
    Ok(crate::http_cache::cached_json_response(
        &headers,
        &cache_key,
        &report,
        ANOMALY_TTL_SECS,
    )?)
}

/// Anomalies across every corridor with recent data (7-day baseline).
#[utoipa::path(
    get,
    path = "/api/anomalies",
    params(AnomalyFeedQuery),
    responses(
        (status = 200, description = "Anomalies across corridors, most severe first", body = AnomalyReport),
        (status = 400, description = "Invalid parameters")
    ),
    tag = "Corridors"
)]
pub async fn get_anomaly_feed(
    State(state): State<AppState>,
    Query(params): Query<AnomalyFeedQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let config = detection_config(params.threshold, None)?;
    let min_severity = match params.min_severity.as_deref().map(str::trim) {
        None | Some("" | "medium") => Severity::Medium,
        Some("high") => Severity::High,
        Some("critical") => Severity::Critical,
        Some(_) => {
            return Err(ApiError::bad_request(
                "INVALID_SEVERITY",
                "min_severity must be medium, high or critical",
            ))
        }
    };
    let adverse_only = params.adverse_only.unwrap_or(false);
    let limit = params.limit.unwrap_or(50).clamp(1, MAX_FEED_LIMIT);

    let cache_key = format!(
        "{}:corridor:anomaly-feed:{}",
        keys::active_network(),
        config.threshold
    );
    let pool = state.db.pool().clone();
    let mut report = cached_query(&state.cache, &cache_key, ANOMALY_TTL_SECS, || async {
        build_anomaly_report(&pool, None, Window::Week, config, Utc::now()).await
    })
    .await?;
    report
        .anomalies
        .retain(|a| a.severity >= min_severity && (!adverse_only || a.adverse));
    report.anomalies.truncate(limit);
    let resource_key = format!("{cache_key}:{min_severity:?}:{adverse_only}:{limit}");
    Ok(crate::http_cache::cached_json_response(
        &headers,
        &resource_key,
        &report,
        ANOMALY_TTL_SECS,
    )?)
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct HealthQuery {
    /// Scoring window: `24h`, `7d` (default) or `30d`.
    pub window: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CorridorHealthResponse {
    pub corridor_key: String,
    pub window: Window,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    #[serde(flatten)]
    pub health: HealthScore,
    /// Anomalies from the last 24 hours that fed the penalty.
    pub anomalies: Vec<Anomaly>,
    pub generated_at: DateTime<Utc>,
}

/// Compute the health score for a corridor (no caching).
pub async fn build_health(
    pool: &sqlx::SqlitePool,
    corridor_key: &str,
    window: Window,
    now: DateTime<Utc>,
) -> anyhow::Result<Option<CorridorHealthResponse>> {
    let to = current_hour_end(now);
    let from = to - window.duration();
    // Anomalies always use a 7-day baseline, whatever the scoring window.
    let baseline_from = (to - Window::Week.duration()).min(from);
    let rows = load_hourly(pool, Some(corridor_key), baseline_from, to).await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let split = rows.partition_point(|r| r.hour < from);
    let window_rows = &rows[split..];
    let mut anomalies = detect_corridor(&rows, DetectionConfig::default());
    corridor_anomalies::sort_anomalies(&mut anomalies);
    let window_hours = usize::try_from(window.duration().num_hours()).unwrap_or(0);
    Ok(Some(CorridorHealthResponse {
        corridor_key: corridor_key.to_string(),
        window,
        from,
        to,
        health: score_corridor(window_rows, window_hours, &anomalies),
        anomalies,
        generated_at: now,
    }))
}

/// Explainable health score for a corridor.
#[utoipa::path(
    get,
    path = "/api/corridors/{corridor_key}/health-score",
    params(
        ("corridor_key" = String, Path, description = "Corridor key"),
        HealthQuery
    ),
    responses(
        (status = 200, description = "Score, grade, weighted components and reasons", body = CorridorHealthResponse),
        (status = 400, description = "Invalid corridor key or window"),
        (status = 404, description = "No stored data for this corridor")
    ),
    tag = "Corridors"
)]
pub async fn get_corridor_health_score(
    State(state): State<AppState>,
    Path(corridor_key): Path<String>,
    Query(params): Query<HealthQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    validated_key(&corridor_key)?;
    let window = Window::parse(params.window.as_deref(), Window::Week)
        .map_err(|m| ApiError::bad_request("INVALID_WINDOW", m))?;
    if window == Window::Quarter {
        return Err(ApiError::bad_request(
            "INVALID_WINDOW",
            "window must be 24h, 7d or 30d",
        ));
    }
    let cache_key = format!(
        "{}:corridor:health:{}:{}",
        keys::active_network(),
        corridor_key,
        window.as_str()
    );
    let pool = state.db.pool().clone();
    let response: Option<CorridorHealthResponse> =
        cached_query(&state.cache, &cache_key, ANOMALY_TTL_SECS, || async {
            build_health(&pool, &corridor_key, window, Utc::now()).await
        })
        .await?;
    let Some(response) = response else {
        return Err(ApiError::not_found(
            "NO_CORRIDOR_DATA",
            "No stored metrics for this corridor in the last 7 days",
        ));
    };
    Ok(crate::http_cache::cached_json_response(
        &headers,
        &cache_key,
        &response,
        ANOMALY_TTL_SECS,
    )?)
}

pub fn routes(state: AppState) -> Router {
    Router::new()
        .route("/corridors/{corridor_key}/trends", get(get_corridor_trends))
        .route(
            "/corridors/{corridor_key}/anomalies",
            get(get_corridor_anomalies),
        )
        .route(
            "/corridors/{corridor_key}/health-score",
            get(get_corridor_health_score),
        )
        .route("/anomalies", get(get_anomaly_feed))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_reports_deltas() {
        let current = PeriodSummary {
            total_transactions: 150,
            success_rate: Some(97.5),
            volume_usd: 2_000.0,
            avg_latency_ms: Some(900.0),
            avg_liquidity_depth_usd: 50.0,
            ..PeriodSummary::default()
        };
        let previous = PeriodSummary {
            total_transactions: 100,
            success_rate: Some(99.0),
            volume_usd: 1_000.0,
            avg_latency_ms: Some(1_000.0),
            avg_liquidity_depth_usd: 0.0,
            ..PeriodSummary::default()
        };
        let c = compare(&current, &previous);
        assert_eq!(c.volume_usd_pct, Some(100.0));
        assert_eq!(c.total_transactions_pct, Some(50.0));
        assert_eq!(c.success_rate_pts, Some(-1.5));
        assert_eq!(c.avg_latency_ms_pct, Some(-10.0));
        assert_eq!(c.avg_liquidity_depth_usd_pct, None);
    }
}
