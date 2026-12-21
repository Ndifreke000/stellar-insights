//! Explainable corridor health score.
//!
//! The score (0-100) is a weighted mean of five components computed from the
//! stored hourly aggregates of the scoring window, minus a capped penalty for
//! adverse anomalies in the last 24 hours. Every component reports its raw
//! value, its 0-100 sub-score, its weight and a sentence saying why, so a
//! client can show *why* a corridor is degraded instead of only a number.
//! Components without data are left out and the remaining weights are
//! renormalized; the response says which ones were skipped.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::corridor_anomalies::{Anomaly, Severity};
use super::corridor_series::{median, summarize, HourlyRow};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct HealthComponent {
    /// `success_rate`, `latency`, `liquidity`, `volume_stability`, `activity`.
    pub name: String,
    /// Nominal weight (0-1) before renormalization.
    pub weight: f64,
    /// Sub-score 0-100, or `null` when there was no data.
    pub score: Option<f64>,
    /// Contribution to the final score after renormalization.
    pub contribution: f64,
    /// Raw input value (percent, ms, USD or ratio; see `unit`).
    pub value: Option<f64>,
    pub unit: String,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct HealthPenalty {
    pub reason: String,
    pub points: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HealthStatus {
    Healthy,
    Degraded,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct HealthScore {
    pub score: f64,
    /// A (>=90), B (>=80), C (>=70), D (>=60), F.
    pub grade: String,
    pub status: HealthStatus,
    pub components: Vec<HealthComponent>,
    pub penalties: Vec<HealthPenalty>,
    /// Most important reasons first: low-scoring components and penalties.
    pub reasons: Vec<String>,
    /// Hours of stored data the score was computed from.
    pub data_points: usize,
}

/// Linear map of `x` from `[lo, hi]` onto 0..=100 (clamped). `lo` may be
/// greater than `hi` for "lower is better" metrics.
fn scale(x: f64, lo: f64, hi: f64) -> f64 {
    if (hi - lo).abs() < f64::EPSILON {
        return 100.0;
    }
    ((x - lo) / (hi - lo) * 100.0).clamp(0.0, 100.0)
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

const W_SUCCESS: f64 = 0.35;
const W_LATENCY: f64 = 0.20;
const W_LIQUIDITY: f64 = 0.20;
const W_STABILITY: f64 = 0.15;
const W_ACTIVITY: f64 = 0.10;
/// Penalty cap for anomalies, in score points.
const MAX_ANOMALY_PENALTY: f64 = 15.0;

fn component(
    name: &str,
    weight: f64,
    score: Option<f64>,
    value: Option<f64>,
    unit: &str,
    explanation: String,
) -> HealthComponent {
    HealthComponent {
        name: name.to_string(),
        weight,
        score: score.map(round1),
        contribution: 0.0,
        value: value.map(|v| (v * 100.0).round() / 100.0),
        unit: unit.to_string(),
        explanation,
    }
}

/// Score a corridor from its hourly rows over `window_hours` and the
/// anomalies detected in its recent hours.
#[must_use]
pub fn score_corridor(
    rows: &[HourlyRow],
    window_hours: usize,
    anomalies: &[Anomaly],
) -> HealthScore {
    let summary = summarize(rows);
    let mut components = Vec::with_capacity(5);

    // Success rate: 99.5%+ is perfect, 90% or worse scores zero.
    let sr = summary.success_rate;
    components.push(component(
        "success_rate",
        W_SUCCESS,
        sr.map(|v| scale(v, 90.0, 99.5)),
        sr,
        "percent",
        sr.map_or_else(
            || "No payments recorded in the window.".to_string(),
            |v| {
                format!(
                    "{v:.2}% of {} payments succeeded ({} failed).",
                    summary.total_transactions, summary.failed_transactions
                )
            },
        ),
    ));

    // Latency: 2s or less is perfect, 30s or more scores zero.
    let lat = summary.avg_latency_ms;
    components.push(component(
        "latency",
        W_LATENCY,
        lat.map(|v| scale(v, 30_000.0, 2_000.0)),
        lat,
        "ms",
        lat.map_or_else(
            || "No settlement latency recorded.".to_string(),
            |v| format!("Average settlement took {:.1}s.", v / 1000.0),
        ),
    ));

    // Liquidity: log scale, $10k scores zero, $10M is perfect.
    let depth = (summary.active_hours > 0).then_some(summary.avg_liquidity_depth_usd);
    components.push(component(
        "liquidity",
        W_LIQUIDITY,
        depth.map(|d| scale((d.max(0.0) + 1.0).log10(), 4.0, 7.0)),
        depth,
        "usd",
        depth.map_or_else(
            || "No liquidity snapshots in the window.".to_string(),
            |d| format!("Average liquidity depth was ${d:.0}."),
        ),
    ));

    // Volume stability: coefficient of variation of hourly volume, robustly
    // estimated as MAD/median. 0.25 or less is perfect, 2.0 or more is zero.
    let volumes: Vec<f64> = rows.iter().map(|r| r.volume_usd).collect();
    let cv = (volumes.len() >= 6)
        .then(|| median(&volumes))
        .flatten()
        .filter(|m| *m > 0.0)
        .and_then(|m| {
            let dev: Vec<f64> = volumes.iter().map(|v| (v - m).abs()).collect();
            median(&dev).map(|mad| mad * 1.4826 / m)
        });
    components.push(component(
        "volume_stability",
        W_STABILITY,
        cv.map(|c| scale(c, 2.0, 0.25)),
        cv,
        "ratio",
        cv.map_or_else(
            || "Not enough hours with volume to judge stability.".to_string(),
            |c| {
                format!(
                    "Hourly volume varies by about {:.0}% around its median.",
                    c * 100.0
                )
            },
        ),
    ));

    // Activity: share of hours in the window that saw any payment.
    let active = rows.iter().filter(|r| r.total_transactions > 0).count();
    let activity = if window_hours == 0 {
        0.0
    } else {
        active as f64 / window_hours as f64
    };
    components.push(component(
        "activity",
        W_ACTIVITY,
        Some(scale(activity, 0.0, 0.9)),
        Some(activity),
        "ratio",
        format!("Payments were seen in {active} of the last {window_hours} hours."),
    ));

    let total_weight: f64 = components
        .iter()
        .filter(|c| c.score.is_some())
        .map(|c| c.weight)
        .sum();
    let mut base = 0.0;
    for c in &mut components {
        if let Some(s) = c.score {
            c.contribution = round1(s * c.weight / total_weight);
            base += s * c.weight / total_weight;
        }
    }

    let mut penalties = Vec::new();
    let mut penalty_total = 0.0;
    for a in anomalies.iter().filter(|a| a.adverse) {
        let points: f64 = match a.severity {
            Severity::Critical => 8.0,
            Severity::High => 4.0,
            Severity::Medium => 2.0,
        };
        let applied = points.min(MAX_ANOMALY_PENALTY - penalty_total);
        if applied <= 0.0 {
            break;
        }
        penalty_total += applied;
        penalties.push(HealthPenalty {
            reason: format!(
                "{:?} anomaly at {}: {}",
                a.severity,
                a.hour.format("%Y-%m-%d %H:00 UTC"),
                a.explanation
            ),
            points: applied,
        });
    }

    let score = round1((base - penalty_total).clamp(0.0, 100.0));
    let grade = match score {
        s if s >= 90.0 => "A",
        s if s >= 80.0 => "B",
        s if s >= 70.0 => "C",
        s if s >= 60.0 => "D",
        _ => "F",
    }
    .to_string();
    let status = if score >= 75.0 {
        HealthStatus::Healthy
    } else if score >= 50.0 {
        HealthStatus::Degraded
    } else {
        HealthStatus::Critical
    };

    // Reasons: weakest scored components below 80 (weighted by how much
    // they cost), then penalties, then skipped components.
    let mut weak: Vec<&HealthComponent> = components
        .iter()
        .filter(|c| c.score.is_some_and(|s| s < 80.0))
        .collect();
    weak.sort_by(|a, b| {
        let cost = |c: &HealthComponent| (100.0 - c.score.unwrap_or(100.0)) * c.weight;
        cost(b)
            .partial_cmp(&cost(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut reasons: Vec<String> = weak.iter().map(|c| c.explanation.clone()).collect();
    reasons.extend(penalties.iter().map(|p| p.reason.clone()));
    reasons.extend(
        components
            .iter()
            .filter(|c| c.score.is_none())
            .map(|c| format!("{} not scored: {}", c.name, c.explanation)),
    );
    if reasons.is_empty() {
        reasons.push("All components are within healthy ranges.".to_string());
    }

    HealthScore {
        score,
        grade,
        status,
        components,
        penalties,
        reasons,
        data_points: rows.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::corridor_anomalies::{AnomalyMetric, Direction};
    use crate::services::corridor_series::tests::row;
    use chrono::{Duration, TimeZone, Utc};

    fn rows(hours: i64, failed: i64, latency: f64, depth: f64) -> Vec<HourlyRow> {
        let t0 = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        (0..hours)
            .map(|h| {
                let mut r = row(
                    t0 + Duration::hours(h),
                    1000,
                    failed,
                    50_000.0 + (h % 3) as f64 * 1000.0,
                );
                r.avg_settlement_latency_ms = Some(latency);
                r.liquidity_depth_usd = depth;
                r
            })
            .collect()
    }

    #[test]
    fn healthy_corridor_scores_high() {
        let s = score_corridor(&rows(168, 1, 1_500.0, 20_000_000.0), 168, &[]);
        assert!(s.score >= 95.0, "{s:?}");
        assert_eq!(s.grade, "A");
        assert_eq!(s.status, HealthStatus::Healthy);
        assert_eq!(s.reasons, vec!["All components are within healthy ranges."]);
        let sum: f64 = s.components.iter().map(|c| c.contribution).sum();
        assert!((sum - s.score).abs() < 0.6);
    }

    #[test]
    fn failing_slow_corridor_explains_why() {
        let s = score_corridor(&rows(168, 150, 25_000.0, 20_000_000.0), 168, &[]);
        assert!(s.score < 75.0, "{s:?}");
        assert_ne!(s.status, HealthStatus::Healthy);
        // The success rate costs the most, so it is the first reason.
        assert!(s.reasons[0].contains("85.00%"), "{:?}", s.reasons);
        assert!(s
            .reasons
            .iter()
            .any(|r| r.contains("settlement took 25.0s")));
    }

    #[test]
    fn missing_latency_is_skipped_and_renormalized() {
        let mut r = rows(48, 1, 0.0, 20_000_000.0);
        for x in &mut r {
            x.avg_settlement_latency_ms = None;
        }
        let s = score_corridor(&r, 48, &[]);
        let lat = s.components.iter().find(|c| c.name == "latency").unwrap();
        assert_eq!(lat.score, None);
        assert_eq!(lat.contribution, 0.0);
        assert!(s.score >= 95.0);
        assert!(s
            .reasons
            .iter()
            .any(|r| r.starts_with("latency not scored")));
    }

    #[test]
    fn adverse_anomalies_are_penalized_and_capped() {
        let base = rows(168, 1, 1_500.0, 20_000_000.0);
        let anomaly = |adverse| Anomaly {
            corridor_key: "k".into(),
            metric: AnomalyMetric::FailureRate,
            hour: Utc::now(),
            observed: 40.0,
            expected: 1.0,
            robust_z: 50.0,
            direction: Direction::Spike,
            severity: Severity::Critical,
            adverse,
            explanation: "failure rate rose".into(),
        };
        let clean = score_corridor(&base, 168, &[]).score;
        let one = score_corridor(&base, 168, &[anomaly(true)]);
        assert!((clean - one.score - 8.0).abs() < 0.11);
        let many = score_corridor(&base, 168, &vec![anomaly(true); 5]);
        let total: f64 = many.penalties.iter().map(|p| p.points).sum();
        assert_eq!(total, MAX_ANOMALY_PENALTY);
        let benign = score_corridor(&base, 168, &[anomaly(false)]);
        assert!(benign.penalties.is_empty());
    }

    #[test]
    fn empty_window_is_critical() {
        let s = score_corridor(&[], 168, &[]);
        assert_eq!(s.score, 0.0);
        assert_eq!(s.status, HealthStatus::Critical);
        assert_eq!(s.data_points, 0);
    }
}
