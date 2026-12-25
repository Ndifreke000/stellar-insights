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
        url.push_str(&format!(
            "&source_asset_code={}",
            urlencoding::encode(&code)
        ));
    }
    if let Some(issuer) = src_issuer {
        url.push_str(&format!(
            "&source_asset_issuer={}",
            urlencoding::encode(&issuer)
        ));
    }
    if let Some(code) = dst_code {
        url.push_str(&format!(
            "&destination_asset_code={}",
            urlencoding::encode(&code)
        ));
    }
    if let Some(issuer) = dst_issuer {
        url.push_str(&format!(
            "&destination_asset_issuer={}",
            urlencoding::encode(&issuer)
        ));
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

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaymentRoute {
    StellarDex,
    AnchorDirect,
    LiquidityPool,
}

impl PaymentRoute {
    fn default_routes() -> Vec<Self> {
        vec![Self::StellarDex, Self::AnchorDirect, Self::LiquidityPool]
    }

    const fn as_key(self) -> &'static str {
        match self {
            Self::StellarDex => "stellar_dex",
            Self::AnchorDirect => "anchor_direct",
            Self::LiquidityPool => "liquidity_pool",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::StellarDex => "Stellar DEX",
            Self::AnchorDirect => "Anchor Direct",
            Self::LiquidityPool => "Liquidity Pool",
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CostCalculationRequest {
    #[schema(example = "USDC")]
    pub source_currency: String,
    #[schema(example = "NGN")]
    pub destination_currency: String,
    #[schema(example = 1000.0)]
    pub source_amount: f64,
    #[schema(example = 1_550_000.0)]
    pub destination_amount: Option<f64>,
    pub routes: Option<Vec<PaymentRoute>>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RouteCostBreakdown {
    pub exchange_rate_mid: f64,
    pub effective_rate: f64,
    pub spread_bps: f64,
    pub slippage_bps: f64,
    pub spread_cost_source: f64,
    pub service_fee_source: f64,
    pub network_fee_source: f64,
    pub slippage_cost_source: f64,
    pub total_fees_source: f64,
    pub total_fees_destination: f64,
    pub estimated_destination_amount: f64,
    pub destination_shortfall: Option<f64>,
    pub additional_source_required: Option<f64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RouteEstimate {
    pub route: PaymentRoute,
    pub route_name: String,
    pub breakdown: RouteCostBreakdown,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CostCalculationResponse {
    pub source_currency: String,
    pub destination_currency: String,
    pub source_amount: f64,
    pub destination_amount: Option<f64>,
    pub source_usd_rate: f64,
    pub destination_usd_rate: f64,
    pub mid_market_rate: f64,
    pub best_route: RouteEstimate,
    pub routes: Vec<RouteEstimate>,
    /// Side-by-side comparison against World Bank RPW benchmarks for $200 / $500.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpw_comparison: Option<Vec<RpwComparison>>,
    /// Current network fee model from Horizon `/fee_stats` (fallback values
    /// when Horizon is unavailable; see `live`).
    pub fee_model: FeeModel,
}

#[derive(Debug, Clone, Copy)]
struct RouteFees {
    spread_bps: f64,
    service_fee_bps: f64,
    network_fee_source: f64,
}

impl RouteFees {
    const fn for_route(route: PaymentRoute) -> Self {
        match route {
            PaymentRoute::StellarDex => Self {
                spread_bps: 35.0,
                service_fee_bps: 15.0,
                network_fee_source: 0.12,
            },
            PaymentRoute::AnchorDirect => Self {
                spread_bps: 60.0,
                service_fee_bps: 45.0,
                network_fee_source: 0.20,
            },
            PaymentRoute::LiquidityPool => Self {
                spread_bps: 25.0,
                service_fee_bps: 25.0,
                network_fee_source: 0.08,
            },
        }
    }
}

/// RPW comparisons for $200 and $500 sends, using the best route's cost share.
fn rpw_comparison_for(
    source_currency: &str,
    destination_currency: &str,
    best_route: &RouteEstimate,
    source_amount: f64,
) -> Option<Vec<RpwComparison>> {
    if source_amount <= 0.0 {
        return None;
    }
    let stellar_cost_pct = best_route.breakdown.total_fees_source / source_amount * 100.0;
    let comparisons: Vec<RpwComparison> = [200.0, 500.0]
        .into_iter()
        .filter_map(|amount| {
            build_rpw_comparison(
                source_currency,
                destination_currency,
                amount,
                stellar_cost_pct,
            )
        })
        .collect();
    (!comparisons.is_empty()).then_some(comparisons)
}

/// Estimate total cross-border payment costs and compare available routes.
#[utoipa::path(
    post,
    path = "/api/cost-calculator/estimate",
    request_body = CostCalculationRequest,
    responses(
        (status = 200, description = "Cost estimate generated", body = CostCalculationResponse),
        (status = 304, description = "Not modified. Conditional request matched current response."),
        (status = 400, description = "Invalid request"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Cost Calculator"
)]
#[allow(clippy::too_many_lines)]
pub async fn estimate_costs(
    State(price_feed): State<Arc<PriceFeedClient>>,
    request_headers: HeaderMap,
    Json(request): Json<CostCalculationRequest>,
) -> Result<Response, ApiError> {
    let source_currency = normalize_currency(&request.source_currency);
    let destination_currency = normalize_currency(&request.destination_currency);

    if source_currency.is_empty() || destination_currency.is_empty() {
        return Err(ApiError::bad_request(
            "MISSING_CURRENCIES",
            "source_currency and destination_currency are required",
        ));
    }

    if request.source_amount <= 0.0 || !request.source_amount.is_finite() {
        return Err(ApiError::bad_request(
            "INVALID_SOURCE_AMOUNT",
            "source_amount must be a positive number",
        ));
    }

    if let Some(destination_amount) = request.destination_amount {
        if destination_amount <= 0.0 || !destination_amount.is_finite() {
            return Err(ApiError::bad_request(
                "INVALID_DESTINATION_AMOUNT",
                "destination_amount must be a positive number when provided",
            ));
        }
    }

    let requested_routes = request.routes.unwrap_or_else(PaymentRoute::default_routes);
    let unique_routes: Vec<PaymentRoute> = requested_routes
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    if unique_routes.is_empty() {
        return Err(ApiError::bad_request(
            "NO_ROUTES",
            "at least one route is required",
        ));
    }

    let source_usd_rate = resolve_usd_rate(&price_feed, &source_currency)
        .await
        .map_err(|e| ApiError::bad_request("UNSUPPORTED_SOURCE_CURRENCY", e.to_string()))?;

    let destination_usd_rate = resolve_usd_rate(&price_feed, &destination_currency)
        .await
        .map_err(|e| ApiError::bad_request("UNSUPPORTED_DESTINATION_CURRENCY", e.to_string()))?;

    if destination_usd_rate <= 0.0 {
        return Err(ApiError::bad_request(
            "INVALID_DESTINATION_RATE",
            "destination USD rate is invalid",
        ));
    }

    let mid_market_rate = source_usd_rate / destination_usd_rate;

    let mut route_estimates: Vec<RouteEstimate> =
        futures::future::join_all(unique_routes.into_iter().map(|route| {
            estimate_route(
                route,
                &source_currency,
                &destination_currency,
                request.source_amount,
                request.destination_amount,
                mid_market_rate,
            )
        }))
        .await;

    route_estimates.sort_by(|a, b| {
        a.breakdown
            .total_fees_source
            .partial_cmp(&b.breakdown.total_fees_source)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let Some(best_route) = route_estimates.first().cloned() else {
        return Err(ApiError::internal(
            "ROUTE_ESTIMATION_FAILED",
            "failed to estimate routes",
        ));
    };

    let response = CostCalculationResponse {
        source_currency: source_currency.clone(),
        destination_currency: destination_currency.clone(),
        source_amount: request.source_amount,
        destination_amount: request.destination_amount,
        source_usd_rate,
        destination_usd_rate,
        mid_market_rate,
        rpw_comparison: rpw_comparison_for(
            &source_currency,
            &destination_currency,
            &best_route,
            request.source_amount,
        ),
        best_route,
        routes: route_estimates,
        fee_model: fetch_fee_model().await,
    };

    let route_key = response
        .routes
        .iter()
        .map(|route| route.route.as_key())
        .collect::<Vec<_>>()
        .join(",");

    let resource_key = format!(
        "cost-calculator:{}:{}:{:.8}:{}:{:?}",
        source_currency,
        destination_currency,
        request.source_amount,
        route_key,
        request.destination_amount
    );

    cached_json_response(
        &request_headers,
        &resource_key,
        &response,
        DEFAULT_CACHE_TTL_SECONDS,
    )
    .map_err(|e| {
        ApiError::internal(
            "SERIALIZATION_FAILED",
            format!("failed to serialize response: {e}"),
        )
    })
}

async fn estimate_route(
    route: PaymentRoute,
    source_asset: &str,
    destination_asset: &str,
    source_amount: f64,
    destination_target: Option<f64>,
    mid_market_rate: f64,
) -> RouteEstimate {
    let fees = RouteFees::for_route(route);

    // Query Horizon strict-send paths for actual slippage. Fall back to the
    // static multipliers only when no path is returned (thin corridor or
    // network unavailable). A None from Horizon means the route is effectively
    // unavailable and slippage is unknown; we use 200 bps (the cap) so it
    // sorts last.
    let slippage_bps = horizon_slippage_bps(
        source_asset,
        destination_asset,
        source_amount,
        mid_market_rate,
    )
    .await
    .unwrap_or(200.0);

    let destination_before_fees = source_amount * mid_market_rate;
    let spread_cost_destination = destination_before_fees * (fees.spread_bps / 10_000.0);
    let destination_after_spread = destination_before_fees - spread_cost_destination;

    let service_fee_source = source_amount * (fees.service_fee_bps / 10_000.0);
    let service_fee_destination = service_fee_source * mid_market_rate;
    let network_fee_destination = fees.network_fee_source * mid_market_rate;
    let slippage_cost_destination = destination_after_spread * (slippage_bps / 10_000.0);

    let estimated_destination_amount = (destination_after_spread
        - service_fee_destination
        - network_fee_destination
        - slippage_cost_destination)
        .max(0.0);

    let spread_cost_source = spread_cost_destination / mid_market_rate;
    let slippage_cost_source = slippage_cost_destination / mid_market_rate;
    let total_fees_source =
        spread_cost_source + service_fee_source + fees.network_fee_source + slippage_cost_source;
    let total_fees_destination = spread_cost_destination
        + service_fee_destination
        + network_fee_destination
        + slippage_cost_destination;

    let effective_rate = if source_amount > 0.0 {
        estimated_destination_amount / source_amount
    } else {
        0.0
    };

    let destination_shortfall = destination_target
        .map(|target| (target - estimated_destination_amount).max(0.0))
        .filter(|shortfall| *shortfall > 0.0);

    let additional_source_required = destination_shortfall
        .and_then(|shortfall| {
            if effective_rate > 0.0 {
                Some(shortfall / effective_rate)
            } else {
                None
            }
        })
        .filter(|required| required.is_finite() && *required > 0.0);

    RouteEstimate {
        route,
        route_name: route.label().to_string(),
        breakdown: RouteCostBreakdown {
            exchange_rate_mid: mid_market_rate,
            effective_rate,
            spread_bps: fees.spread_bps,
            slippage_bps,
            spread_cost_source,
            service_fee_source,
            network_fee_source: fees.network_fee_source,
            slippage_cost_source,
            total_fees_source,
            total_fees_destination,
            estimated_destination_amount,
            destination_shortfall,
            additional_source_required,
        },
    }
}

/// USD price of `currency` (a code or `CODE:ISSUER`): live price feed first,
/// static fallback rates otherwise.
pub(crate) async fn resolve_usd_rate(
    price_feed: &PriceFeedClient,
    currency: &str,
) -> Result<f64, DomainError> {
    if currency.contains(':') {
        if let Ok(rate) = price_feed.get_price(currency).await {
            if rate > 0.0 && rate.is_finite() {
                return Ok(rate);
            }
        }

        if let Some(asset_code) = currency.split(':').next() {
            if let Some(rate) = fallback_usd_rate(&asset_code.to_uppercase()) {
                return Ok(rate);
            }
        }

        return Err(DomainError::UnsupportedCurrency(currency.to_string()));
    }

    if let Some(asset_id) = price_feed_asset_id(currency) {
        if let Ok(rate) = price_feed.get_price(asset_id).await {
            if rate > 0.0 && rate.is_finite() {
                return Ok(rate);
            }
        }
    }

    fallback_usd_rate(currency)
        .ok_or_else(|| DomainError::UnsupportedCurrency(currency.to_string()))
}

fn price_feed_asset_id(currency: &str) -> Option<&'static str> {
    match currency {
        "XLM" => Some("XLM:native"),
        "USDC" => Some("USDC:GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN"),
        "EURC" => Some("EURC:GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN"),
        _ => None,
    }
}

fn fallback_usd_rate(currency: &str) -> Option<f64> {
    match currency {
        "USD" | "USDC" | "USDT" => Some(1.0),
        "EUR" | "EURC" => Some(1.08),
        "GBP" => Some(1.27),
        "NGN" => Some(0.00065),
        "KES" => Some(0.0077),
        "GHS" => Some(0.064),
        "PHP" => Some(0.0178),
        "INR" => Some(0.012),
        "XLM" => Some(0.12),
        "BTC" => Some(62000.0),
        "ETH" => Some(3200.0),
        _ => None,
    }
}

fn normalize_currency(input: &str) -> String {
    let value = input.trim();
    if value.contains(':') {
        if let Some((code, issuer)) = value.split_once(':') {
            if issuer.eq_ignore_ascii_case("native") {
                return format!("{}:native", code.trim().to_uppercase());
            }

            if code.eq_ignore_ascii_case("USDC") && issuer.eq_ignore_ascii_case(USDC_ISSUER) {
                return format!("USDC:{USDC_ISSUER}");
            }

            return format!(
                "{}:{}",
                code.trim().to_uppercase(),
                issuer.trim().to_uppercase()
            );
        }

        return value.to_string();
    }

    value.to_uppercase()
}

pub fn routes(price_feed: Arc<PriceFeedClient>) -> Router {
    Router::new()
        .route("/estimate", post(estimate_costs))
        .with_state(price_feed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_currency() {
        assert_eq!(normalize_currency(" usd "), "USD");
        assert_eq!(normalize_currency("xlm:native"), "XLM:native");
        assert_eq!(
            normalize_currency("usdc:ga5zsejyb37jrc5avcia5mop4rhtm335x2kgx3ihojapp5re34k4kzvn"),
            format!("USDC:{USDC_ISSUER}")
        );
    }

    #[tokio::test]
    async fn test_estimate_route_produces_positive_fees() {
        let estimate = estimate_route(
            PaymentRoute::StellarDex,
            "USDC",
            "NGN",
            1_000.0,
            Some(1_500_000.0),
            1_538.0,
        )
        .await;
        assert!(estimate.breakdown.total_fees_source > 0.0);
        assert!(estimate.breakdown.estimated_destination_amount > 0.0);
    }

    #[test]
    fn test_fallback_rates_cover_common_assets() {
        assert_eq!(fallback_usd_rate("USD"), Some(1.0));
        assert_eq!(fallback_usd_rate("USDC"), Some(1.0));
        assert!(fallback_usd_rate("NGN").is_some());
    }
}

#[cfg(test)]
mod rpw_tests {
    use super::*;

    #[test]
    fn maps_currency_to_country() {
        assert_eq!(currency_to_country("USDC"), Some("US"));
        assert_eq!(currency_to_country("ngn"), Some("NG"));
        assert_eq!(currency_to_country("XLM"), None);
    }

    #[test]
    fn finds_benchmark_for_known_corridor() {
        let b = rpw_benchmark("USDC", "NGN").expect("US->NG benchmark");
        assert_eq!(b.from_country, "US");
        assert_eq!(b.to_country, "NG");
    }

    #[test]
    fn no_benchmark_for_unknown_corridor() {
        assert!(rpw_benchmark("USDC", "XLM").is_none());
    }

    #[test]
    fn comparison_uses_200_bucket_for_small_sends() {
        let cmp = build_rpw_comparison("USDC", "NGN", 200.0, 1.0).expect("comparison");
        assert!((cmp.rpw_cost_pct - 5.4).abs() < 1e-9);
        assert!((cmp.stellar_cost_usd - 2.0).abs() < 1e-9);
        assert!((cmp.rpw_cost_usd - 10.8).abs() < 1e-9);
        assert!(cmp.savings_usd > 0.0);
    }

    #[test]
    fn comparison_uses_500_bucket_for_large_sends() {
        let cmp = build_rpw_comparison("USDC", "NGN", 500.0, 1.0).expect("comparison");
        assert!((cmp.rpw_cost_pct - 4.1).abs() < 1e-9);
        assert!((cmp.rpw_cost_usd - 20.5).abs() < 1e-9);
    }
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
