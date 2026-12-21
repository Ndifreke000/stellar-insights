//! Anomaly detection on hourly corridor aggregates.
//!
//! For each corridor the most recent hours (the detection window) are scored
//! against a baseline made of the hours before them, using a robust z-score:
//! `z = 0.6745 * (x - median) / MAD`. Median and MAD are not dragged around
//! by the outliers we are trying to find, unlike mean and standard deviation,
//! so a single huge spike in the baseline does not hide the next one.
//!
//! Three metrics are scored: USD volume, failure rate and settlement latency.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

use super::corridor_series::{median, HourlyRow};

/// Consistency constant that makes MAD comparable to a standard deviation.
const MAD_SCALE: f64 = 0.6745;
/// Fewest baseline hours needed before a metric is scored.
pub const MIN_BASELINE_POINTS: usize = 12;
/// Failure rates are only scored for hours with at least this many payments,
/// so 1 failure out of 2 does not read as a 50% failure spike.
pub const MIN_TX_FOR_FAILURE_RATE: i64 = 10;
/// Default |z| above which a point is reported.
pub const DEFAULT_THRESHOLD: f64 = 3.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyMetric {
    VolumeUsd,
    FailureRate,
    Latency,
}

impl AnomalyMetric {
    const fn label(self) -> &'static str {
        match self {
            Self::VolumeUsd => "USD volume",
            Self::FailureRate => "failure rate",
            Self::Latency => "settlement latency",
        }
    }

    fn format(self, v: f64) -> String {
        match self {
            Self::VolumeUsd => format!("${v:.0}"),
            Self::FailureRate => format!("{v:.1}%"),
            Self::Latency => format!("{v:.0} ms"),
        }
    }

    /// Whether movement in this direction is bad for users of the corridor.
    const fn is_adverse(self, direction: Direction) -> bool {
        match self {
            // Both a volume collapse and a sudden surge deserve attention,
            // but only a drop hurts payments.
            Self::VolumeUsd => matches!(direction, Direction::Drop),
            Self::FailureRate | Self::Latency => matches!(direction, Direction::Spike),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Spike,
    Drop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct Anomaly {
    pub corridor_key: String,
    pub metric: AnomalyMetric,
    /// Start of the anomalous hour.
    pub hour: DateTime<Utc>,
    pub observed: f64,
    /// Baseline median.
    pub expected: f64,
    pub robust_z: f64,
    pub direction: Direction,
    pub severity: Severity,
    /// True when the movement is harmful (volume drop, failure/latency spike).
    pub adverse: bool,
    pub explanation: String,
}

#[derive(Debug, Clone, Copy)]
pub struct DetectionConfig {
    /// Report points with |z| at or above this.
    pub threshold: f64,
    /// Hours at the end of the input that are scored.
    pub detect_hours: usize,
}

impl Default for DetectionConfig {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_THRESHOLD,
            detect_hours: 24,
        }
    }
}

/// Robust z-score of `x` against `baseline`, or `None` when the baseline is
/// too small or has no spread at all.
#[must_use]
pub fn robust_z(x: f64, baseline: &[f64]) -> Option<(f64, f64)> {
    if baseline.len() < MIN_BASELINE_POINTS {
        return None;
    }
    let med = median(baseline)?;
    let deviations: Vec<f64> = baseline.iter().map(|v| (v - med).abs()).collect();
    let mut mad = median(&deviations)?;
    if mad <= f64::EPSILON {
        // More than half the baseline is identical (common for quiet
        // corridors). Fall back to the mean absolute deviation, scaled to
        // match MAD; if that is also zero there is no spread to compare to.
        let mean_ad = deviations.iter().sum::<f64>() / deviations.len() as f64;
        mad = mean_ad / 1.2533 * MAD_SCALE;
        if mad <= f64::EPSILON {
            return None;
        }
    }
    Some((MAD_SCALE * (x - med) / mad, med))
}

fn severity(z_abs: f64, threshold: f64) -> Severity {
    if z_abs >= threshold * 2.0 {
        Severity::Critical
    } else if z_abs >= threshold * 1.5 {
        Severity::High
    } else {
        Severity::Medium
    }
}

fn metric_value(metric: AnomalyMetric, row: &HourlyRow) -> Option<f64> {
    match metric {
        AnomalyMetric::VolumeUsd => Some(row.volume_usd),
        AnomalyMetric::FailureRate => {
            (row.total_transactions >= MIN_TX_FOR_FAILURE_RATE).then(|| row.failure_rate())?
        }
        AnomalyMetric::Latency => row.avg_settlement_latency_ms,
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Detect anomalies in one corridor's rows (sorted by hour ascending).
#[must_use]
pub fn detect_corridor(rows: &[HourlyRow], config: DetectionConfig) -> Vec<Anomaly> {
    if rows.is_empty() {
        return Vec::new();
    }
    let Some(last) = rows.last() else {
        return Vec::new();
    };
    let detect_from = last.hour - chrono::Duration::hours(config.detect_hours as i64 - 1);
    let split = rows.partition_point(|r| r.hour < detect_from);
    let (baseline_rows, recent_rows) = rows.split_at(split);

    let mut out = Vec::new();
    for metric in [
        AnomalyMetric::VolumeUsd,
        AnomalyMetric::FailureRate,
        AnomalyMetric::Latency,
    ] {
        let baseline: Vec<f64> = baseline_rows
            .iter()
            .filter_map(|r| metric_value(metric, r))
            .collect();
        for row in recent_rows {
            let Some(x) = metric_value(metric, row) else {
                continue;
            };
            let Some((z, expected)) = robust_z(x, &baseline) else {
                continue;
            };
            if !z.is_finite() || z.abs() < config.threshold {
                continue;
            }
            let direction = if z > 0.0 {
                Direction::Spike
            } else {
                Direction::Drop
            };
            let ratio = if expected.abs() > f64::EPSILON {
                format!(" ({:.1}x the usual level)", x / expected)
            } else {
                String::new()
            };
            out.push(Anomaly {
                corridor_key: row.corridor_key.clone(),
                metric,
                hour: row.hour,
                observed: round2(x),
                expected: round2(expected),
                robust_z: round2(z),
                direction,
                severity: severity(z.abs(), config.threshold),
                adverse: metric.is_adverse(direction),
                explanation: format!(
                    "{} {} to {} against a median of {}{} over {} baseline hours",
                    metric.label(),
                    if z > 0.0 { "rose" } else { "fell" },
                    metric.format(x),
                    metric.format(expected),
                    ratio,
                    baseline.len()
                ),
            });
        }
    }
    out
}

/// Detect anomalies over rows of many corridors (sorted by corridor, hour)
/// and return them most severe first.
#[must_use]
pub fn detect_all(rows: Vec<HourlyRow>, config: DetectionConfig) -> Vec<Anomaly> {
    let mut by_corridor: BTreeMap<String, Vec<HourlyRow>> = BTreeMap::new();
    for row in rows {
        by_corridor
            .entry(row.corridor_key.clone())
            .or_default()
            .push(row);
    }
    let mut out: Vec<Anomaly> = by_corridor
        .values_mut()
        .flat_map(|rows| {
            rows.sort_by_key(|r| r.hour);
            detect_corridor(rows, config)
        })
        .collect();
    sort_anomalies(&mut out);
    out
}

/// Most severe first; adverse before benign; then larger |z|; then newest.
pub fn sort_anomalies(anomalies: &mut [Anomaly]) {
    anomalies.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then(b.adverse.cmp(&a.adverse))
            .then(
                b.robust_z
                    .abs()
                    .partial_cmp(&a.robust_z.abs())
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(b.hour.cmp(&a.hour))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::corridor_series::tests::row;
    use chrono::{Duration, TimeZone};

    fn steady(hours: i64) -> Vec<HourlyRow> {
        let t0 = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        (0..hours)
            .map(|h| {
                // Small deterministic wobble so the MAD is non-zero.
                let wobble = ((h * 7) % 5) as f64;
                let mut r = row(
                    t0 + Duration::hours(h),
                    100,
                    2 + (h % 2),
                    1_000.0 + wobble * 20.0,
                );
                r.avg_settlement_latency_ms = Some(800.0 + wobble * 10.0);
                r
            })
            .collect()
    }

    #[test]
    fn steady_series_has_no_anomalies() {
        assert!(detect_corridor(&steady(72), DetectionConfig::default()).is_empty());
    }

    #[test]
    fn detects_volume_drop_and_failure_spike() {
        let mut rows = steady(72);
        let n = rows.len();
        rows[n - 1].volume_usd = 50.0;
        rows[n - 2].failed_transactions = 40;
        rows[n - 2].successful_transactions = 60;
        let found = detect_corridor(&rows, DetectionConfig::default());

        let drop = found
            .iter()
            .find(|a| a.metric == AnomalyMetric::VolumeUsd)
            .expect("volume drop");
        assert_eq!(drop.direction, Direction::Drop);
        assert!(drop.adverse);
        assert_eq!(drop.hour, rows[n - 1].hour);
        assert!(drop.explanation.contains("fell"));

        let spike = found
            .iter()
            .find(|a| a.metric == AnomalyMetric::FailureRate)
            .expect("failure spike");
        assert_eq!(spike.direction, Direction::Spike);
        assert_eq!(spike.severity, Severity::Critical);
        assert_eq!(spike.observed, 40.0);
    }

    #[test]
    fn baseline_outlier_does_not_mask_new_spike() {
        let mut rows = steady(72);
        rows[10].avg_settlement_latency_ms = Some(60_000.0);
        let n = rows.len();
        rows[n - 1].avg_settlement_latency_ms = Some(5_000.0);
        let found = detect_corridor(&rows, DetectionConfig::default());
        assert!(found
            .iter()
            .any(|a| a.metric == AnomalyMetric::Latency && a.direction == Direction::Spike));
    }

    #[test]
    fn short_or_flat_baselines_are_skipped() {
        assert!(robust_z(10.0, &[1.0; 5]).is_none());
        assert!(robust_z(10.0, &[1.0; 20]).is_none());
        // Mostly flat with one deviation: falls back to mean absolute deviation.
        let mut flat = vec![1.0; 20];
        flat[0] = 2.0;
        assert!(robust_z(10.0, &flat).unwrap().0 > 3.5);
    }

    #[test]
    fn low_volume_hours_do_not_score_failure_rate() {
        let mut rows = steady(72);
        let n = rows.len();
        rows[n - 1].total_transactions = 2;
        rows[n - 1].failed_transactions = 1;
        rows[n - 1].successful_transactions = 1;
        let found = detect_corridor(&rows, DetectionConfig::default());
        assert!(!found.iter().any(|a| a.metric == AnomalyMetric::FailureRate));
    }

    #[test]
    fn detect_all_sorts_by_severity() {
        let mut a = steady(72);
        let n = a.len();
        a[n - 1].volume_usd = 50.0;
        let mut b = steady(72);
        for r in &mut b {
            r.corridor_key = "EURC:GB->XLM:native".into();
        }
        b[n - 1].volume_usd = 1_300.0;
        let mut rows = a;
        rows.extend(b);
        let found = detect_all(rows, DetectionConfig::default());
        assert!(found.len() >= 2);
        assert!(found[0].severity >= found[found.len() - 1].severity);
        assert_eq!(found[0].corridor_key, "USDC:GA->XLM:native");
    }
}
