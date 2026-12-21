use axum::{extract::State, http::HeaderMap, response::Response, routing::post, Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;
use utoipa::ToSchema;

use crate::error::{ApiError, DomainError};
use crate::http_cache::cached_json_response;
use crate::services::price_feed::PriceFeedClient;

const DEFAULT_CACHE_TTL_SECONDS: usize = 60;
const USDC_ISSUER: &str = "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN";
/// Cache TTL for Horizon strict-send path results (30 seconds as per issue #2550).
const SLIPPAGE_CACHE_TTL_SECS: u64 = 30;
/// Cache TTL for Horizon fee_stats results.
const FEE_STATS_CACHE_TTL_SECS: u64 = 30;
/// Fallback base fee (stroops) used when Horizon fee_stats is unavailable.
const DEFAULT_BASE_FEE_STROOPS: u64 = 100;
/// Fallback fee percentile (stroops) used when Horizon fee_stats is unavailable.
const DEFAULT_FEE_PERCENTILE_STROOPS: u64 = 100;

// ── Horizon fee_stats model ──────────────────────────────────────────────────
// Cost estimates must reflect the current network base fee and surge pricing
// rather than a fixed assumption.  We fetch `/fee_stats` from Horizon and model
// the p50/p90/p99 fee percentiles so callers can see the expected and worst-case
// fee for a transaction.

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub struct FeeModel {
    /// Current base fee in stroops (minimum fee per operation).
    pub base_fee_stroops: u64,
    /// 50th percentile fee charged in the last ledger (stroops).
    pub p50_fee_stroops: u64,
    /// 90th percentile fee charged in the last ledger (stroops).
    pub p90_fee_stroops: u64,
    /// 99th percentile fee charged in the last ledger (stroops).
    pub p99_fee_stroops: u64,
    /// Whether the values came from live Horizon fee_stats (false = fallback).
    pub live: bool,
}

impl Default for FeeModel {
    fn default() -> Self {
        Self {
            base_fee_stroops: DEFAULT_BASE_FEE_STROOPS,
            p50_fee_stroops: DEFAULT_FEE_PERCENTILE_STROOPS,
            p90_fee_stroops: DEFAULT_FEE_PERCENTILE_STROOPS,
            p99_fee_stroops: DEFAULT_FEE_PERCENTILE_STROOPS,
            live: false,
        }
    }
}

impl FeeModel {
    /// Estimate the fee (in stroops) for a transaction with `num_operations`
    /// operations.  Uses the p90 percentile as the expected surge-adjusted fee,
    /// falling back to the base fee when percentiles are lower than base.
    pub fn estimate_fee_stroops(&self, num_operations: u32) -> u64 {
        let per_op = self.p90_fee_stroops.max(self.base_fee_stroops);
        per_op.saturating_mul(num_operations.max(1) as u64)
    }

    /// Worst-case fee (in stroops) using the p99 percentile.
    pub fn worst_case_fee_stroops(&self, num_operations: u32) -> u64 {
        let per_op = self.p99_fee_stroops.max(self.base_fee_stroops);
        per_op.saturating_mul(num_operations.max(1) as u64)
    }
}

struct FeeStatsEntry {
    model: FeeModel,
    fetched_at: Instant,
}

static FEE_STATS_CACHE: LazyLock<Mutex<HashMap<String, FeeStatsEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn horizon_base_url() -> String {
    std::env::var("STELLAR_HORIZON_URL_MAINNET")
        .or_else(|_| std::env::var("STELLAR_HORIZON_URL_TESTNET"))
        .unwrap_or_else(|_| "https://horizon.stellar.org".to_string())
}

/// Parse a Horizon `/fee_stats` JSON payload into a `FeeModel`.
fn parse_fee_stats(value: &serde_json::Value) -> Option<FeeModel> {
    let base_fee = value
        .get("last_ledger_base_fee")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok())?;
    let p50 = value
        .get("fee_charged")
        .and_then(|v| v.get("p50"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(base_fee);
    let p90 = value
        .get("fee_charged")
        .and_then(|v| v.get("p90"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(p50);
    let p99 = value
        .get("fee_charged")
        .and_then(|v| v.get("p99"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(p90);
    Some(FeeModel {
        base_fee_stroops: base_fee,
        p50_fee_stroops: p50,
        p90_fee_stroops: p90,
        p99_fee_stroops: p99,
        live: true,
    })
}

/// Fetch the current fee model from Horizon `/fee_stats`, with a short-lived
/// in-process cache.  Falls back to `FeeModel::default()` on any failure so
/// cost estimates never hard-fail on a Horizon outage.
async fn fetch_fee_model() -> FeeModel {
    let horizon_url = horizon_base_url();
    let cache_key = horizon_url.clone();

    if let Ok(cache) = FEE_STATS_CACHE.lock() {
        if let Some(entry) = cache.get(&cache_key) {
            if entry.fetched_at.elapsed().as_secs() < FEE_STATS_CACHE_TTL_SECS {
                return entry.model;
            }
        }
    }

    let url = format!("{horizon_url}/fee_stats");
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    {
        Ok(c) => c,
        Err(_) => return FeeModel::default(),
    };

    let model = match client.get(&url).send().await {
        Ok(resp) if resp.status().is_success() => match resp.json::<serde_json::Value>().await {
            Ok(value) => parse_fee_stats(&value).unwrap_or_default(),
            Err(_) => FeeModel::default(),
        },
        _ => FeeModel::default(),
    };

    if let Ok(mut cache) = FEE_STATS_CACHE.lock() {
        cache.insert(
            cache_key,
            FeeStatsEntry {
                model,
                fetched_at: Instant::now(),
            },
        );
    }

    model
}

// ── World Bank Remittance Prices Worldwide (RPW) benchmarks ──────────────────
// A small, curated snapshot of RPW corridor averages (percent total cost to send
// $200 / $500).  RPW is published quarterly; this table is the ingestion target
// and is refreshed by replacing the entries below.  Each entry maps a sending
// country to a receiving country (ISO-3166 alpha-2) with the average total cost
// as a percentage of the send amount.

#[derive(Debug, Clone, Copy)]
struct RpwBenchmark {
    from_country: &'static str,
    to_country: &'static str,
    /// Average total cost (%) for a $200 send.
    cost_pct_200: f64,
    /// Average total cost (%) for a $500 send.
    cost_pct_500: f64,
}

/// Curated RPW snapshot.  Values are illustrative corridor averages from the
/// World Bank Remittance Prices Worldwide dataset and are used as benchmarks.
static RPW_BENCHMARKS: &[RpwBenchmark] = &[
    RpwBenchmark {
        from_country: "US",
        to_country: "NG",
        cost_pct_200: 5.4,
        cost_pct_500: 4.1,
    },
    RpwBenchmark {
        from_country: "US",
        to_country: "KE",
        cost_pct_200: 4.9,
        cost_pct_500: 3.8,
    },
    RpwBenchmark {
        from_country: "US",
        to_country: "GH",
        cost_pct_200: 6.1,
        cost_pct_500: 4.7,
    },
    RpwBenchmark {
        from_country: "US",
        to_country: "PH",
        cost_pct_200: 4.6,
        cost_pct_500: 3.5,
    },
    RpwBenchmark {
        from_country: "US",
        to_country: "IN",
        cost_pct_200: 4.2,
        cost_pct_500: 3.2,
    },
    RpwBenchmark {
        from_country: "US",
        to_country: "MX",
        cost_pct_200: 4.8,
        cost_pct_500: 3.7,
    },
    RpwBenchmark {
        from_country: "GB",
        to_country: "NG",
        cost_pct_200: 5.9,
        cost_pct_500: 4.4,
    },
    RpwBenchmark {
        from_country: "GB",
        to_country: "IN",
        cost_pct_200: 4.5,
        cost_pct_500: 3.4,
    },
    RpwBenchmark {
        from_country: "EU",
        to_country: "NG",
        cost_pct_200: 6.3,
        cost_pct_500: 4.9,
    },
];

/// Map a currency code to the ISO-3166 country used by RPW corridors.
/// Returns `None` for currencies that are not tied to a single country.
fn currency_to_country(currency: &str) -> Option<&'static str> {
    match currency.to_uppercase().as_str() {
        "USD" | "USDC" => Some("US"),
        "GBP" => Some("GB"),
        "EUR" => Some("EU"),
        "NGN" => Some("NG"),
        "KES" => Some("KE"),
        "GHS" => Some("GH"),
        "PHP" => Some("PH"),
        "INR" => Some("IN"),
        "MXN" => Some("MX"),
        _ => None,
    }
}

/// Look up the RPW benchmark for a currency pair, if one exists.
fn rpw_benchmark(source_currency: &str, destination_currency: &str) -> Option<RpwBenchmark> {
    let from = currency_to_country(source_currency)?;
    let to = currency_to_country(destination_currency)?;
    RPW_BENCHMARKS
        .iter()
        .find(|b| b.from_country == from && b.to_country == to)
        .copied()
}

/// Side-by-side comparison of a Stellar route against the RPW benchmark for a
/// given send amount.  `stellar_cost_pct` is the total cost as a percentage of
/// the send amount; `rpw_cost_pct` is the World Bank benchmark.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RpwComparison {
    pub send_amount_usd: f64,
    pub stellar_cost_pct: f64,
    pub rpw_cost_pct: f64,
    pub stellar_cost_usd: f64,
    pub rpw_cost_usd: f64,
    /// Positive when Stellar is cheaper than the RPW benchmark.
    pub savings_usd: f64,
    pub savings_pct_points: f64,
}

/// Build a comparison for a single send amount, if an RPW benchmark exists.
fn build_rpw_comparison(
    source_currency: &str,
    destination_currency: &str,
    send_amount_usd: f64,
    stellar_cost_pct: f64,
) -> Option<RpwComparison> {
    let benchmark = rpw_benchmark(source_currency, destination_currency)?;
    let rpw_cost_pct = if send_amount_usd <= 200.0 {
        benchmark.cost_pct_200
    } else {
        benchmark.cost_pct_500
    };
    let stellar_cost_usd = send_amount_usd * stellar_cost_pct / 100.0;
    let rpw_cost_usd = send_amount_usd * rpw_cost_pct / 100.0;
    Some(RpwComparison {
        send_amount_usd,
        stellar_cost_pct,
        rpw_cost_pct,
        stellar_cost_usd,
        rpw_cost_usd,
        savings_usd: rpw_cost_usd - stellar_cost_usd,
        savings_pct_points: rpw_cost_pct - stellar_cost_pct,
    })
}

// ── Horizon strict-send slippage cache ───────────────────────────────────────
// A simple in-process cache keyed by (source_asset, destination_asset, amount_bucket).
// The amount bucket rounds down to the nearest 100 to avoid excessive cache misses
// while still capturing the depth-dependence of slippage.

struct SlippageEntry {
    slippage_bps: f64,
    fetched_at: Instant,
}

static SLIPPAGE_CACHE: LazyLock<Mutex<HashMap<String, SlippageEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn slippage_cache_key(source: &str, destination: &str, amount: f64) -> String {
    // Bucket by rounding to nearest 100 units.
    let bucket = ((amount / 100.0).floor() as u64) * 100;
    format!("{source}/{destination}/{bucket}")
}

/// Query Horizon `/paths/strict-send` and return the actual slippage in bps.
/// Returns `None` when no path exists or the network call fails.
async fn horizon_slippage_bps(
    source_asset: &str,
    destination_asset: &str,
    source_amount: f64,
    mid_market_rate: f64,
) -> Option<f64> {
    let cache_key = slippage_cache_key(source_asset, destination_asset, source_amount);

    // Check cache first.
    {
        if let Ok(cache) = SLIPPAGE_CACHE.lock() {
            if let Some(entry) = cache.get(&cache_key) {
                if entry.fetched_at.elapsed().as_secs() < SLIPPAGE_CACHE_TTL_SECS {
                    return Some(entry.slippage_bps);
                }
            }
        }
    }

    let horizon_url = horizon_base_url();

    // Build asset query params for Horizon.  Assets are either "native" (XLM)
    // or "credit_alphanum4"/"credit_alphanum12" with an issuer.  We encode them
    // as the simpler `asset_type=native` / `asset_code=X&asset_issuer=Y` form.
    let (src_type, src_code, src_issuer) = encode_horizon_asset(source_asset);
    let (dst_type, dst_code, dst_issuer) = encode_horizon_asset(destination_asset);

    let mut url = format!(
        "{horizon_url}/paths/strict-send?source_amount={source_amount:.7}&source_asset_type={src_type}&destination_asset_type={dst_type}"
    );
    if let Some(code) = src_code {
        url.push_str(&format!("&source_asset_code={code}"));
    }
    if let Some(issuer) = src_issuer {
        url.push_str(&format!("&source_asset_issuer={issuer}"));
    }
    if let Some(code) = dst_code {
        url.push_str(&format!("&destination_asset_code={code}"));
    }
    if let Some(issuer) = dst_issuer {
        url.push_str(&format!("&destination_asset_issuer={issuer}"));
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .ok()?;

    let resp: serde_json::Value = client.get(&url).send().await.ok()?.json().await.ok()?;
    let records = resp.get("_embedded")?.get("records")?.as_array()?;
    let best = records.first()?;
    let dest_amount: f64 = best
        .get("destination_amount")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())?;
    if dest_amount <= 0.0 || mid_market_rate <= 0.0 {
        return None;
    }
    let expected = source_amount * mid_market_rate;
    let slippage_bps = ((expected - dest_amount) / expected) * 10_000.0;

    if let Ok(mut cache) = SLIPPAGE_CACHE.lock() {
        cache.insert(
            cache_key,
            SlippageEntry {
                slippage_bps,
                fetched_at: Instant::now(),
            },
        );
    }

    Some(slippage_bps)
}

/// Encode an asset string ("native" or "CODE:ISSUER") into Horizon query parts.
fn encode_horizon_asset(asset: &str) -> (&'static str, Option<String>, Option<String>) {
    if asset.eq_ignore_ascii_case("native") || asset.eq_ignore_ascii_case("xlm") {
        return ("native", None, None);
    }
    if let Some((code, issuer)) = asset.split_once(':') {
        let asset_type = if code.len() <= 4 {
            "credit_alphanum4"
        } else {
            "credit_alphanum12"
        };
        return (asset_type, Some(code.to_string()), Some(issuer.to_string()));
    }
    ("native", None, None)
}

#[cfg(test)]
mod fee_model_tests {
    use super::*;

    #[test]
    fn parse_fee_stats_extracts_percentiles() {
        let payload = serde_json::json!({
            "last_ledger_base_fee": "100",
            "fee_charged": {
                "p50": "150",
                "p90": "500",
                "p99": "2000"
            }
        });
        let model = parse_fee_stats(&payload).expect("should parse");
        assert_eq!(model.base_fee_stroops, 100);
        assert_eq!(model.p50_fee_stroops, 150);
        assert_eq!(model.p90_fee_stroops, 500);
        assert_eq!(model.p99_fee_stroops, 2000);
        assert!(model.live);
    }

    #[test]
    fn high_fee_stats_raises_estimate() {
        let low = FeeModel {
            base_fee_stroops: 100,
            p50_fee_stroops: 100,
            p90_fee_stroops: 100,
            p99_fee_stroops: 100,
            live: true,
        };
        let high = FeeModel {
            base_fee_stroops: 100,
            p50_fee_stroops: 500,
            p90_fee_stroops: 5000,
            p99_fee_stroops: 20000,
            live: true,
        };
        assert!(high.estimate_fee_stroops(2) > low.estimate_fee_stroops(2));
        assert!(high.worst_case_fee_stroops(2) > high.estimate_fee_stroops(2));
    }

    #[test]
    fn estimate_never_below_base_fee() {
        let model = FeeModel {
            base_fee_stroops: 1000,
            p50_fee_stroops: 10,
            p90_fee_stroops: 10,
            p99_fee_stroops: 10,
            live: true,
        };
        assert_eq!(model.estimate_fee_stroops(1), 1000);
        assert_eq!(model.worst_case_fee_stroops(1), 1000);
    }

    #[test]
    fn parse_fee_stats_missing_base_fee_returns_none() {
        let payload = serde_json::json!({ "fee_charged": { "p50": "100" } });
        assert!(parse_fee_stats(&payload).is_none());
    }
}
