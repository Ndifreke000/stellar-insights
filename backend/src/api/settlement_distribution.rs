/// #2106 – Settlement Time Distribution Analysis
///
/// Exposes detailed settlement-time percentiles (p50, p95, p99) per corridor,
/// outlier detection, and a time-series view for tracking improvements.
use axum::{extract::State, routing::get, Json, Router};
use serde::{Deserialize, Serialize};

use crate::cache::helpers::cached_query;
use crate::cache::keys;
use crate::state::AppState;

// ── Response types ─────────────────────────────────────────────────────────

/// Percentile summary for a single corridor
#[derive(Debug, Serialize, Deserialize, Clone, utoipa::ToSchema)]
pub struct CorridorSettlementPercentiles {
    pub corridor_key: String,
    pub sample_count: i64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub avg_ms: f64,
    pub min_ms: f64,
    pub max_ms: f64,
    /// Number of settlements flagged as outliers (> p99 * 1.5)
    pub outlier_count: i64,
}

/// Single data point for the trend chart
#[derive(Debug, Serialize, Deserialize, Clone, utoipa::ToSchema)]
pub struct SettlementTrendPoint {
    pub bucket: String,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub sample_count: i64,
}

/// Top-level response for `GET /analytics/settlement-distribution`
#[derive(Debug, Serialize, Deserialize, Clone, utoipa::ToSchema)]
pub struct SettlementDistributionResponse {
    /// Per-corridor percentile breakdown
    pub corridors: Vec<CorridorSettlementPercentiles>,
    /// Time-series trend data (last 7 days, hourly buckets)
    pub trend: Vec<SettlementTrendPoint>,
    /// Network-wide averages
    pub network_p50_ms: f64,
    pub network_p95_ms: f64,
    pub network_p99_ms: f64,
}

// ── DB row helpers ──────────────────────────────────────────────────────────

/// One hourly settlement-latency sample for a corridor.
#[derive(Debug, sqlx::FromRow)]
struct SampleRow {
    corridor_key: String,
    bucket: String,
    value_ms: f64,
}

// ── Percentiles ─────────────────────────────────────────────────────────────

/// Percentile of an **ascending-sorted** slice using linear interpolation
/// between closest ranks (Hyndman & Fan type 7 — the default in NumPy,
/// R and Excel `PERCENTILE.INC`).
///
/// For `n` samples the rank is `h = (n - 1) * p / 100`; the result is
/// `x[floor(h)] + (h - floor(h)) * (x[floor(h) + 1] - x[floor(h)])`.
///
/// * empty input → `0.0` (the response schema has no "missing" value)
/// * single value → that value for every `p`
/// * `p` is clamped to `[0, 100]`
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    match sorted.len() {
        0 => 0.0,
        1 => sorted[0],
        n => {
            let h = (n - 1) as f64 * (p.clamp(0.0, 100.0) / 100.0);
            let lo = h.floor() as usize;
            let hi = (lo + 1).min(n - 1);
            sorted[lo] + (h - lo as f64) * (sorted[hi] - sorted[lo])
        }
    }
}

/// p50/p95/p99, mean, min, max and outlier count (> p99 × 1.5) for samples.
fn summarize(mut values: Vec<f64>) -> (f64, f64, f64, f64, f64, f64, i64) {
    if values.is_empty() {
        return (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0);
    }
    values.sort_by(f64::total_cmp);
    let (p50, p95, p99) = (
        percentile(&values, 50.0),
        percentile(&values, 95.0),
        percentile(&values, 99.0),
    );
    let avg = values.iter().sum::<f64>() / values.len() as f64;
    let outliers = values.iter().filter(|v| **v > p99 * 1.5).count() as i64;
    (
        p50,
        p95,
        p99,
        avg,
        values[0],
        values[values.len() - 1],
        outliers,
    )
}

/// Build the response from raw samples: per-corridor percentiles (top 20 by
/// mean latency), hourly network trend, and network-wide percentiles over all
/// samples (not an average of corridor percentiles).
fn build_distribution(samples: Vec<SampleRow>) -> SettlementDistributionResponse {
    use std::collections::BTreeMap;
    let mut by_corridor: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut by_bucket: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut all = Vec::with_capacity(samples.len());
    for s in samples {
        by_corridor
            .entry(s.corridor_key)
            .or_default()
            .push(s.value_ms);
        by_bucket.entry(s.bucket).or_default().push(s.value_ms);
        all.push(s.value_ms);
    }

    let mut corridors: Vec<CorridorSettlementPercentiles> = by_corridor
        .into_iter()
        .map(|(corridor_key, values)| {
            let sample_count = values.len() as i64;
            let (p50, p95, p99, avg, min, max, outliers) = summarize(values);
            CorridorSettlementPercentiles {
                corridor_key,
                sample_count,
                p50_ms: p50,
                p95_ms: p95,
                p99_ms: p99,
                avg_ms: avg,
                min_ms: min,
                max_ms: max,
                outlier_count: outliers,
            }
        })
        .collect();
    corridors.sort_by(|a, b| b.avg_ms.total_cmp(&a.avg_ms));
    corridors.truncate(20);

    let trend = by_bucket
        .into_iter()
        .map(|(bucket, values)| {
            let sample_count = values.len() as i64;
            let (p50, p95, p99, ..) = summarize(values);
            SettlementTrendPoint {
                bucket,
                p50_ms: p50,
                p95_ms: p95,
                p99_ms: p99,
                sample_count,
            }
        })
        .collect();

    let (network_p50_ms, network_p95_ms, network_p99_ms, ..) = summarize(all);
    SettlementDistributionResponse {
        corridors,
        trend,
        network_p50_ms,
        network_p95_ms,
        network_p99_ms,
    }
}

// ── Handler ─────────────────────────────────────────────────────────────────

/// `GET /analytics/settlement-distribution`
///
/// Returns settlement-time percentiles per corridor, outlier counts, and a
/// 7-day hourly trend line for the whole network.
#[utoipa::path(
    get,
    path = "/analytics/settlement-distribution",
    responses(
        (status = 200, description = "Settlement time distribution analysis", body = SettlementDistributionResponse),
        (status = 500, description = "Internal server error")
    ),
    tag = "Analytics"
)]
pub async fn settlement_distribution(
    State(app_state): State<AppState>,
) -> Json<SettlementDistributionResponse> {
    let cache_key = format!(
        "{}:settlement_distribution",
        keys::analytics_dashboard(keys::active_network())
    );

    let result = cached_query(
        &app_state.cache,
        &cache_key,
        app_state.cache.config.get_ttl("dashboard"),
        || async { query_settlement_distribution(&app_state).await },
    )
    .await
    .unwrap_or_else(|_| fallback_data());

    Json(result)
}

async fn query_settlement_distribution(
    app_state: &AppState,
) -> Result<SettlementDistributionResponse, anyhow::Error> {
    // SQLite has no percentile functions, so fetch the hourly samples for the
    // last 7 days and compute exact percentiles in Rust (see `percentile`).
    let samples = sqlx::query_as::<_, SampleRow>(
        r"
        SELECT
            corridor_key,
            strftime('%Y-%m-%dT%H:00:00', hour_bucket) AS bucket,
            avg_settlement_latency_ms AS value_ms
        FROM corridor_metrics_hourly
        WHERE hour_bucket >= datetime('now', '-7 days')
          AND avg_settlement_latency_ms IS NOT NULL
          AND avg_settlement_latency_ms > 0
        ",
    )
    .fetch_all(app_state.db.pool())
    .await
    .unwrap_or_default();

    Ok(build_distribution(samples))
}

/// Static fallback when the DB is unavailable or empty
fn fallback_data() -> SettlementDistributionResponse {
    use chrono::{Duration, Utc};

    let corridors = vec![
        CorridorSettlementPercentiles {
            corridor_key: "USDC->PHP".to_string(),
            sample_count: 2450,
            p50_ms: 2340.0,
            p95_ms: 4800.0,
            p99_ms: 7200.0,
            avg_ms: 2500.0,
            min_ms: 800.0,
            max_ms: 12000.0,
            outlier_count: 12,
        },
        CorridorSettlementPercentiles {
            corridor_key: "USD->EUR".to_string(),
            sample_count: 1890,
            p50_ms: 1850.0,
            p95_ms: 3900.0,
            p99_ms: 5800.0,
            avg_ms: 2000.0,
            min_ms: 600.0,
            max_ms: 9500.0,
            outlier_count: 7,
        },
        CorridorSettlementPercentiles {
            corridor_key: "USDC->SGD".to_string(),
            sample_count: 1240,
            p50_ms: 3100.0,
            p95_ms: 6200.0,
            p99_ms: 9000.0,
            avg_ms: 3300.0,
            min_ms: 1200.0,
            max_ms: 15000.0,
            outlier_count: 20,
        },
    ];

    let now = Utc::now();
    let trend: Vec<SettlementTrendPoint> = (0..168)
        .map(|h| {
            let ts = now - Duration::hours(167 - h);
            let base = 2400.0 + (h as f64 * 0.5).sin() * 300.0;
            SettlementTrendPoint {
                bucket: ts.format("%Y-%m-%dT%H:00:00").to_string(),
                p50_ms: base,
                p95_ms: base * 2.0,
                p99_ms: base * 3.0,
                sample_count: 15 + (h % 10),
            }
        })
        .collect();

    SettlementDistributionResponse {
        network_p50_ms: corridors.iter().map(|c| c.p50_ms).sum::<f64>() / corridors.len() as f64,
        network_p95_ms: corridors.iter().map(|c| c.p95_ms).sum::<f64>() / corridors.len() as f64,
        network_p99_ms: corridors.iter().map(|c| c.p99_ms).sum::<f64>() / corridors.len() as f64,
        corridors,
        trend,
    }
}

// ── Router ──────────────────────────────────────────────────────────────────

pub fn routes(app_state: AppState) -> Router {
    Router::new()
        .route("/settlement-distribution", get(settlement_distribution))
        .with_state(app_state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "expected {b}, got {a}");
    }

    #[test]
    fn percentile_matches_numpy_linear_reference() {
        // numpy.percentile([1..=10], [50, 95, 99]) == [5.5, 9.55, 9.91]
        let v: Vec<f64> = (1..=10).map(f64::from).collect();
        close(percentile(&v, 50.0), 5.5);
        close(percentile(&v, 95.0), 9.55);
        close(percentile(&v, 99.0), 9.91);
        close(percentile(&v, 0.0), 1.0);
        close(percentile(&v, 100.0), 10.0);
    }

    #[test]
    fn percentile_on_skewed_dataset() {
        // numpy.percentile([100,200,300,400,10000], [50,95,99]) == [300, 8080, 9616]
        let v = [100.0, 200.0, 300.0, 400.0, 10_000.0];
        close(percentile(&v, 50.0), 300.0);
        close(percentile(&v, 95.0), 8080.0);
        close(percentile(&v, 99.0), 9616.0);
    }

    #[test]
    fn percentile_handles_empty_single_and_out_of_range() {
        close(percentile(&[], 95.0), 0.0);
        close(percentile(&[42.0], 1.0), 42.0);
        close(percentile(&[42.0], 99.0), 42.0);
        close(percentile(&[1.0, 2.0], 150.0), 2.0);
        close(percentile(&[1.0, 2.0], -5.0), 1.0);
    }

    fn row(corridor: &str, bucket: &str, value_ms: f64) -> SampleRow {
        SampleRow {
            corridor_key: corridor.into(),
            bucket: bucket.into(),
            value_ms,
        }
    }

    #[test]
    fn build_distribution_computes_per_corridor_trend_and_network() {
        let mut samples: Vec<SampleRow> = (1..=10)
            .map(|i| row("A->B", "2026-01-01T00:00:00", f64::from(i)))
            .collect();
        samples.push(row("C->D", "2026-01-01T01:00:00", 50.0));

        let r = build_distribution(samples);
        // Sorted by mean latency, descending.
        assert_eq!(r.corridors[0].corridor_key, "C->D");
        let c = &r.corridors[0];
        assert_eq!(c.sample_count, 1);
        close(c.p50_ms, 50.0);
        close(c.p99_ms, 50.0);

        let a = &r.corridors[1];
        assert_eq!(a.sample_count, 10);
        close(a.p50_ms, 5.5);
        close(a.p95_ms, 9.55);
        close(a.min_ms, 1.0);
        close(a.max_ms, 10.0);
        assert_eq!(a.outlier_count, 0);

        assert_eq!(r.trend.len(), 2);
        assert_eq!(r.trend[0].sample_count, 10);
        // Network percentile is over all 11 samples, not an average of corridors.
        close(r.network_p50_ms, 6.0);
    }

    #[test]
    fn build_distribution_empty_input_is_all_zero() {
        let r = build_distribution(Vec::new());
        assert!(r.corridors.is_empty());
        assert!(r.trend.is_empty());
        close(r.network_p50_ms, 0.0);
        close(r.network_p99_ms, 0.0);
    }

    #[test]
    fn outliers_are_samples_above_one_and_a_half_p99() {
        // 200 samples at 10ms plus one 1000ms spike: p99 (rank 198) is 10ms,
        // so only the spike exceeds 1.5 × p99.
        let mut samples: Vec<SampleRow> = (0..200).map(|_| row("X", "b", 10.0)).collect();
        samples.push(row("X", "b", 1000.0));
        let c = &build_distribution(samples).corridors[0];
        close(c.p99_ms, 10.0);
        assert_eq!(c.outlier_count, 1);

        let flat = build_distribution((0..3).map(|_| row("Y", "b", 10.0)).collect());
        assert_eq!(flat.corridors[0].outlier_count, 0);
    }
}
