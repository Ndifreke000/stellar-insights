//! Time series over the stored hourly corridor aggregates
//! (`corridor_metrics_hourly`), shared by the trends, anomaly, health-score
//! and history-export endpoints.
//!
//! Everything here works on rows the aggregation job already persisted, so
//! the numbers match what the rest of the platform reports and no RPC call is
//! needed at request time.

use chrono::{DateTime, Duration, DurationRound, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// Longest corridor key accepted from a URL.
pub const MAX_CORRIDOR_KEY_LEN: usize = 256;

/// One stored hourly aggregate.
#[derive(Debug, Clone, PartialEq)]
pub struct HourlyRow {
    pub corridor_key: String,
    pub hour: DateTime<Utc>,
    pub total_transactions: i64,
    pub successful_transactions: i64,
    pub failed_transactions: i64,
    pub volume_usd: f64,
    pub avg_settlement_latency_ms: Option<f64>,
    pub liquidity_depth_usd: f64,
}

impl HourlyRow {
    /// Failure rate in percent, or `None` with no transactions.
    #[must_use]
    pub fn failure_rate(&self) -> Option<f64> {
        (self.total_transactions > 0)
            .then_some(self.failed_transactions as f64 / self.total_transactions as f64 * 100.0)
    }
}

/// Validate a `CODE:ISSUER->CODE:ISSUER` corridor key from a request path.
pub fn validate_corridor_key(key: &str) -> Result<(), &'static str> {
    if key.is_empty() || key.len() > MAX_CORRIDOR_KEY_LEN {
        return Err("corridor key is empty or too long");
    }
    let Some((src, dst)) = key.split_once("->") else {
        return Err("corridor key must be in format 'ASSET1:ISSUER1->ASSET2:ISSUER2'");
    };
    for side in [src, dst] {
        let mut parts = side.split(':');
        let (Some(code), Some(issuer), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err("asset format must be 'CODE:ISSUER'");
        };
        let code_ok =
            !code.is_empty() && code.len() <= 12 && code.chars().all(|c| c.is_ascii_alphanumeric());
        let issuer_ok = !issuer.is_empty()
            && issuer.len() <= 64
            && issuer.chars().all(|c| c.is_ascii_alphanumeric());
        if !code_ok || !issuer_ok {
            return Err("asset code and issuer must be alphanumeric");
        }
    }
    Ok(())
}

/// Window of history a request covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum Window {
    #[serde(rename = "24h")]
    Day,
    #[serde(rename = "7d")]
    Week,
    #[serde(rename = "30d")]
    Month,
    #[serde(rename = "90d")]
    Quarter,
}

impl Window {
    pub fn parse(value: Option<&str>, default: Self) -> Result<Self, &'static str> {
        match value.map(str::trim) {
            None | Some("") => Ok(default),
            Some("24h" | "1d") => Ok(Self::Day),
            Some("7d") => Ok(Self::Week),
            Some("30d") => Ok(Self::Month),
            Some("90d") => Ok(Self::Quarter),
            Some(_) => Err("window must be one of 24h, 7d, 30d, 90d"),
        }
    }

    #[must_use]
    pub fn duration(self) -> Duration {
        match self {
            Self::Day => Duration::hours(24),
            Self::Week => Duration::days(7),
            Self::Month => Duration::days(30),
            Self::Quarter => Duration::days(90),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Day => "24h",
            Self::Week => "7d",
            Self::Month => "30d",
            Self::Quarter => "90d",
        }
    }

    /// Bucket used when the caller does not choose one: hourly up to a week,
    /// daily beyond (keeps responses under ~170 points).
    #[must_use]
    pub const fn default_bucket(self) -> Bucket {
        match self {
            Self::Day | Self::Week => Bucket::Hour,
            Self::Month | Self::Quarter => Bucket::Day,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Bucket {
    Hour,
    Day,
}

impl Bucket {
    pub fn parse(value: Option<&str>, default: Self) -> Result<Self, &'static str> {
        match value.map(str::trim) {
            None | Some("") => Ok(default),
            Some("hour") => Ok(Self::Hour),
            Some("day") => Ok(Self::Day),
            Some(_) => Err("bucket must be 'hour' or 'day'"),
        }
    }

    #[must_use]
    pub fn step(self) -> Duration {
        match self {
            Self::Hour => Duration::hours(1),
            Self::Day => Duration::days(1),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Day => "day",
        }
    }

    /// Start of the bucket containing `t`.
    #[must_use]
    pub fn floor(self, t: DateTime<Utc>) -> DateTime<Utc> {
        match self {
            Self::Hour => t.duration_trunc(Duration::hours(1)).unwrap_or(t),
            Self::Day => t
                .date_naive()
                .and_hms_opt(0, 0, 0)
                .map_or(t, |d| d.and_utc()),
        }
    }
}

/// End of the current (partial) hour: the exclusive upper bound of "now".
#[must_use]
pub fn current_hour_end(now: DateTime<Utc>) -> DateTime<Utc> {
    Bucket::Hour.floor(now) + Duration::hours(1)
}

/// Load hourly rows with `from <= hour < to`, optionally for one corridor.
pub async fn load_hourly(
    pool: &SqlitePool,
    corridor_key: Option<&str>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> anyhow::Result<Vec<HourlyRow>> {
    type Raw = (String, String, i64, i64, i64, f64, Option<f64>, f64);
    let rows: Vec<Raw> = sqlx::query_as(
        r"
        SELECT corridor_key, hour_bucket,
               COALESCE(total_transactions, 0),
               COALESCE(successful_transactions, 0),
               COALESCE(failed_transactions, 0),
               COALESCE(volume_usd, 0),
               CAST(avg_settlement_latency_ms AS REAL),
               COALESCE(liquidity_depth_usd, 0)
        FROM corridor_metrics_hourly
        WHERE (?1 IS NULL OR corridor_key = ?1)
          AND hour_bucket >= ?2 AND hour_bucket < ?3
        ORDER BY corridor_key, hour_bucket
        ",
    )
    .bind(corridor_key)
    .bind(from.to_rfc3339())
    .bind(to.to_rfc3339())
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .filter_map(|(key, bucket, total, ok, failed, volume, latency, depth)| {
            let hour = DateTime::parse_from_rfc3339(&bucket)
                .ok()?
                .with_timezone(&Utc);
            Some(HourlyRow {
                corridor_key: key,
                hour,
                total_transactions: total.max(0),
                successful_transactions: ok.max(0),
                failed_transactions: failed.max(0),
                volume_usd: if volume.is_finite() {
                    volume.max(0.0)
                } else {
                    0.0
                },
                avg_settlement_latency_ms: latency.filter(|l| l.is_finite() && *l >= 0.0),
                liquidity_depth_usd: if depth.is_finite() {
                    depth.max(0.0)
                } else {
                    0.0
                },
            })
        })
        .collect())
}

/// One point of a bucketed series.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct SeriesPoint {
    /// Bucket start (RFC 3339, UTC).
    pub bucket_start: DateTime<Utc>,
    pub total_transactions: i64,
    pub successful_transactions: i64,
    pub failed_transactions: i64,
    /// Percent, or `null` when the bucket had no transactions.
    pub success_rate: Option<f64>,
    pub volume_usd: f64,
    /// Transaction-weighted mean settlement latency.
    pub avg_latency_ms: Option<f64>,
    /// Mean liquidity depth across the hours in the bucket.
    pub liquidity_depth_usd: f64,
}

/// Aggregated figures for a whole period.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct PeriodSummary {
    pub total_transactions: i64,
    pub successful_transactions: i64,
    pub failed_transactions: i64,
    pub success_rate: Option<f64>,
    pub volume_usd: f64,
    pub avg_latency_ms: Option<f64>,
    pub avg_liquidity_depth_usd: f64,
    /// Hours that had a stored aggregate.
    pub active_hours: usize,
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Accumulator shared by buckets and periods.
#[derive(Default)]
struct Acc {
    total: i64,
    ok: i64,
    failed: i64,
    volume: f64,
    latency_weighted: f64,
    latency_weight: f64,
    depth_sum: f64,
    hours: usize,
}

impl Acc {
    fn add(&mut self, row: &HourlyRow) {
        self.total += row.total_transactions;
        self.ok += row.successful_transactions;
        self.failed += row.failed_transactions;
        self.volume += row.volume_usd;
        if let Some(l) = row.avg_settlement_latency_ms {
            // Weight by transactions so a quiet hour does not dominate; an
            // hour with a latency but no counted transactions still counts once.
            let w = row.total_transactions.max(1) as f64;
            self.latency_weighted += l * w;
            self.latency_weight += w;
        }
        self.depth_sum += row.liquidity_depth_usd;
        self.hours += 1;
    }

    fn success_rate(&self) -> Option<f64> {
        (self.total > 0).then(|| round2(self.ok as f64 / self.total as f64 * 100.0))
    }

    fn latency(&self) -> Option<f64> {
        (self.latency_weight > 0.0).then(|| round2(self.latency_weighted / self.latency_weight))
    }

    fn depth(&self) -> f64 {
        if self.hours == 0 {
            0.0
        } else {
            round2(self.depth_sum / self.hours as f64)
        }
    }
}

/// Summarize rows into one period.
#[must_use]
pub fn summarize(rows: &[HourlyRow]) -> PeriodSummary {
    let mut acc = Acc::default();
    rows.iter().for_each(|r| acc.add(r));
    PeriodSummary {
        total_transactions: acc.total,
        successful_transactions: acc.ok,
        failed_transactions: acc.failed,
        success_rate: acc.success_rate(),
        volume_usd: round2(acc.volume),
        avg_latency_ms: acc.latency(),
        avg_liquidity_depth_usd: acc.depth(),
        active_hours: acc.hours,
    }
}

/// Bucket rows into a gap-free series covering `from..to`. Buckets with no
/// stored data appear with zero counts so charts stay continuous.
#[must_use]
pub fn bucketize(
    rows: &[HourlyRow],
    bucket: Bucket,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Vec<SeriesPoint> {
    let mut accs: BTreeMap<DateTime<Utc>, Acc> = BTreeMap::new();
    let mut t = bucket.floor(from);
    while t < to {
        accs.insert(t, Acc::default());
        t += bucket.step();
    }
    for row in rows {
        if row.hour >= from && row.hour < to {
            accs.entry(bucket.floor(row.hour)).or_default().add(row);
        }
    }
    accs.into_iter()
        .map(|(start, acc)| SeriesPoint {
            bucket_start: start,
            total_transactions: acc.total,
            successful_transactions: acc.ok,
            failed_transactions: acc.failed,
            success_rate: acc.success_rate(),
            volume_usd: round2(acc.volume),
            avg_latency_ms: acc.latency(),
            liquidity_depth_usd: acc.depth(),
        })
        .collect()
}

/// Percent change from `previous` to `current`; `None` when there is no base.
#[must_use]
pub fn pct_change(current: f64, previous: f64) -> Option<f64> {
    (previous.abs() > f64::EPSILON && current.is_finite() && previous.is_finite())
        .then(|| round2((current - previous) / previous * 100.0))
}

/// Median of a slice (`None` if empty). Sorts a copy.
#[must_use]
pub fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = v.len() / 2;
    Some(if v.len().is_multiple_of(2) {
        (v[mid - 1] + v[mid]) / 2.0
    } else {
        v[mid]
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::TimeZone;

    pub(crate) fn row(hour: DateTime<Utc>, total: i64, failed: i64, volume: f64) -> HourlyRow {
        HourlyRow {
            corridor_key: "USDC:GA->XLM:native".into(),
            hour,
            total_transactions: total,
            successful_transactions: total - failed,
            failed_transactions: failed,
            volume_usd: volume,
            avg_settlement_latency_ms: Some(1000.0),
            liquidity_depth_usd: 10_000.0,
        }
    }

    #[test]
    fn key_validation() {
        assert!(validate_corridor_key("USDC:GABC->XLM:native").is_ok());
        assert!(validate_corridor_key("USDC:GABC").is_err());
        assert!(validate_corridor_key("USDC->XLM").is_err());
        assert!(validate_corridor_key("US DC:G->XLM:native").is_err());
        assert!(validate_corridor_key("A:B:C->XLM:native").is_err());
        assert!(validate_corridor_key(&"A".repeat(300)).is_err());
    }

    #[test]
    fn window_and_bucket_parsing() {
        assert_eq!(Window::parse(None, Window::Week).unwrap(), Window::Week);
        assert_eq!(
            Window::parse(Some("30d"), Window::Week).unwrap(),
            Window::Month
        );
        assert!(Window::parse(Some("1y"), Window::Week).is_err());
        assert_eq!(Window::Month.default_bucket(), Bucket::Day);
        assert!(Bucket::parse(Some("minute"), Bucket::Hour).is_err());
    }

    #[test]
    fn bucketize_fills_gaps_and_weights_latency() {
        let t0 = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let mut a = row(t0, 10, 1, 100.0);
        a.avg_settlement_latency_ms = Some(1000.0);
        let mut b = row(t0 + Duration::hours(2), 30, 0, 300.0);
        b.avg_settlement_latency_ms = Some(2000.0);
        let series = bucketize(
            &[a.clone(), b.clone()],
            Bucket::Hour,
            t0,
            t0 + Duration::hours(4),
        );
        assert_eq!(series.len(), 4);
        assert_eq!(series[1].total_transactions, 0);
        assert_eq!(series[1].success_rate, None);
        assert_eq!(series[0].success_rate, Some(90.0));

        let daily = bucketize(&[a, b], Bucket::Day, t0, t0 + Duration::days(1));
        assert_eq!(daily.len(), 1);
        assert_eq!(daily[0].total_transactions, 40);
        // (1000*10 + 2000*30) / 40
        assert_eq!(daily[0].avg_latency_ms, Some(1750.0));
        assert_eq!(daily[0].volume_usd, 400.0);
    }

    #[test]
    fn summary_and_changes() {
        let t0 = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let s = summarize(&[row(t0, 50, 5, 10.0), row(t0, 50, 5, 30.0)]);
        assert_eq!(s.success_rate, Some(90.0));
        assert_eq!(s.volume_usd, 40.0);
        assert_eq!(s.active_hours, 2);
        assert_eq!(summarize(&[]).success_rate, None);
        assert_eq!(pct_change(150.0, 100.0), Some(50.0));
        assert_eq!(pct_change(1.0, 0.0), None);
    }

    #[test]
    fn median_works() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
    }
}
