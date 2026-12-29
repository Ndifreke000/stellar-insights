use axum::{
    extract::{Extension, OriginalUri, Path, Query, State},
    http::HeaderMap,
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tracing::{error, info, warn};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::broadcast::broadcast_corridor_update;
use crate::cache::helpers::cached_query;
use crate::cache::keys;
use crate::cache::CacheManager;
use crate::database::Database;
use crate::error::{ApiError, ApiResult};
use crate::models::corridor::Corridor;
use crate::models::{CreateCorridorRequest, SortBy};
use crate::pagination::{Page, PaginatedResponse, PaginationParams};
use crate::request_id::RequestId;
use crate::rpc::{
    error::{with_retry, RetryConfig, RpcError},
    Asset as RpcAsset, HorizonLiquidityPool, StellarRpcClient,
};
use crate::services::analytics::{
    compute_combined_liquidity_depth, compute_corridor_metrics, AmmPoolReserves, CorridorPayment,
    OrderBookEntry as AnalyticsOrderBookEntry, OrderBookSnapshot,
};
use crate::services::price_feed::PriceFeedClient;
use crate::state::AppState;
use crate::validation;

/// Represents an asset pair (source -> destination) for a corridor
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct AssetPair {
    source_asset: String,
    destination_asset: String,
}

impl AssetPair {
    fn to_corridor_key(&self) -> String {
        format!("{}->{}", self.source_asset, self.destination_asset)
    }
}

/// Extract asset pair from a payment operation
/// Handles regular payments, `path_payment_strict_send`, and `path_payment_strict_receive`
fn extract_asset_pair_from_payment(payment: &crate::rpc::Payment) -> Option<AssetPair> {
    let operation_type = payment.operation_type.as_deref().unwrap_or("payment");

    match operation_type {
        "path_payment_strict_send" | "path_payment_strict_receive" => {
            // Path payments have explicit source and destination assets
            let source_asset = if let Some(src_type) = &payment.source_asset_type {
                if src_type == "native" {
                    "XLM:native".to_string()
                } else {
                    format!(
                        "{}:{}",
                        payment.source_asset_code.as_deref().unwrap_or("UNKNOWN"),
                        payment.source_asset_issuer.as_deref().unwrap_or("unknown")
                    )
                }
            } else {
                return None;
            };

            let destination_asset = if payment.asset_type == "native" {
                "XLM:native".to_string()
            } else {
                format!(
                    "{}:{}",
                    payment.get_asset_code().as_deref().unwrap_or("UNKNOWN"),
                    payment.get_asset_issuer().as_deref().unwrap_or("unknown")
                )
            };

            Some(AssetPair {
                source_asset,
                destination_asset,
            })
        }
        _ => {
            // Regular payments: same asset for source and destination
            let asset = if payment.asset_type == "native" {
                "XLM:native".to_string()
            } else {
                format!(
                    "{}:{}",
                    payment.get_asset_code().as_deref().unwrap_or("UNKNOWN"),
                    payment.get_asset_issuer().as_deref().unwrap_or("unknown")
                )
            };

            Some(AssetPair {
                source_asset: asset.clone(),
                destination_asset: asset,
            })
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CorridorResponse {
    /// Unique identifier for the corridor
    #[schema(example = "USDC:native->XLM:native")]
    pub id: String,
    /// Source asset code
    #[schema(example = "USDC")]
    pub source_asset: String,
    /// Destination asset code
    #[schema(example = "XLM")]
    pub destination_asset: String,
    /// Success rate percentage
    #[schema(example = 99.8)]
    pub success_rate: f64,
    /// Total payment attempts
    #[schema(example = 5000)]
    pub total_attempts: i64,
    /// Number of successful payments
    #[schema(example = 4990)]
    pub successful_payments: i64,
    /// Number of failed payments
    #[schema(example = 10)]
    pub failed_payments: i64,
    /// Not measured, always 0: the payments stream carries no submission time,
    /// so settlement latency cannot be derived from it.
    #[schema(example = 0.0)]
    pub average_latency_ms: f64,
    /// Not measured, always 0 (see `average_latency_ms`)
    #[schema(example = 0.0)]
    pub median_latency_ms: f64,
    /// Not measured, always 0 (see `average_latency_ms`)
    #[schema(example = 0.0)]
    pub p95_latency_ms: f64,
    /// Not measured, always 0 (see `average_latency_ms`)
    #[schema(example = 0.0)]
    pub p99_latency_ms: f64,
    /// Liquidity depth in USD
    #[schema(example = 1_500_000.0)]
    pub liquidity_depth_usd: f64,
    /// Volume in USD of the sampled payments that settled in the last 24 hours.
    /// A lower bound: only the most recent payments are sampled.
    #[schema(example = 150_000.0)]
    pub liquidity_volume_24h_usd: f64,
    /// Liquidity trend (increasing, stable, decreasing)
    #[schema(example = "stable")]
    pub liquidity_trend: String,
    /// Overall health score (0-100)
    #[schema(example = 95.5)]
    pub health_score: f64,
    /// Last update timestamp
    #[schema(example = "2024-01-15T10:30:00Z")]
    pub last_updated: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SuccessRateDataPoint {
    /// Timestamp of the data point
    #[schema(example = "2024-01-15T10:00:00Z")]
    pub timestamp: String,
    /// Success rate percentage at this time
    #[schema(example = 99.5)]
    pub success_rate: f64,
    /// Number of attempts at this time
    #[schema(example = 150)]
    pub attempts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LatencyDataPoint {
    /// Latency bucket in milliseconds
    #[schema(example = 500)]
    pub latency_bucket_ms: i32,
    /// Number of transactions in this bucket
    #[schema(example = 250)]
    pub count: i64,
    /// Percentage of total transactions
    #[schema(example = 25.5)]
    pub percentage: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LiquidityDataPoint {
    /// Timestamp of the data point
    #[schema(example = "2024-01-15T10:00:00Z")]
    pub timestamp: String,
    /// Liquidity in USD at this time
    #[schema(example = 1_500_000.0)]
    pub liquidity_usd: f64,
    /// 24-hour volume in USD
    #[schema(example = 150_000.0)]
    pub volume_24h_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VolumeDataPoint {
    /// Start of the day (UTC)
    #[schema(example = "2024-01-15T00:00:00Z")]
    pub timestamp: String,
    /// Volume in USD of the payments that settled on this day
    #[schema(example = 150_000.0)]
    pub volume_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CorridorDetailResponse {
    /// Corridor summary information
    pub corridor: CorridorResponse,
    /// Historical success rate data points
    pub historical_success_rate: Vec<SuccessRateDataPoint>,
    /// Always empty: settlement latency is not measured
    pub latency_distribution: Vec<LatencyDataPoint>,
    /// Always empty: past liquidity depth is not recorded
    pub liquidity_trends: Vec<LiquidityDataPoint>,
    /// Settled volume per day over the sampled payments
    pub historical_volume: Vec<VolumeDataPoint>,
    /// Related corridors
    pub related_corridors: Option<Vec<CorridorResponse>>,
}

/// Query parameters for listing corridors with filtering and pagination.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(default)]
#[into_params(parameter_in = Query)]
pub struct ListCorridorsQuery {
    /// Maximum number of results to return (default: 50, max: 200)
    #[param(example = 50)]
    pub limit: Option<i64>,
    /// Opaque cursor from `pagination.next_cursor` / `prev_cursor`
    pub cursor: Option<String>,
    /// Deprecated: pagination offset. Prefer `cursor`.
    #[param(example = 0)]
    pub offset: Option<i64>,
    /// Sort by field (`success_rate`, `volume`/`liquidity`, or `health_score`)
    #[serde(default)]
    pub sort_by: SortBy,
    /// Sort direction (`desc` default, or `asc`)
    #[param(example = "desc")]
    pub sort_order: Option<String>,
    /// Minimum success rate filter
    #[param(example = 95.0)]
    pub success_rate_min: Option<f64>,
    /// Maximum success rate filter
    #[param(example = 100.0)]
    pub success_rate_max: Option<f64>,
    /// Minimum volume filter (USD)
    #[param(example = 100_000.0)]
    pub volume_min: Option<f64>,
    /// Maximum volume filter (USD)
    #[param(example = 10_000_000.0)]
    pub volume_max: Option<f64>,
    /// Filter by asset code (matches either source or destination)
    #[param(example = "USDC")]
    pub asset_code: Option<String>,
    /// Filter by source asset code
    #[param(example = "USDC")]
    pub source_asset: Option<String>,
    /// Filter by destination asset code
    #[param(example = "NGN")]
    pub destination_asset: Option<String>,
    /// Filter by derived corridor health status (`active`, `degraded`, `inactive`)
    #[param(example = "active")]
    pub status: Option<String>,
    /// Free-text search across corridor ID and asset codes
    #[param(example = "USDC")]
    pub search: Option<String>,
    /// Time period for metrics (24h, 7d, 30d)
    #[param(example = "24h")]
    pub time_period: Option<String>,
}

const DEFAULT_LIMIT: i64 = 50;
const MAX_LIMIT: i64 = 200;

impl ListCorridorsQuery {
    fn page(&self) -> ApiResult<Page> {
        PaginationParams {
            limit: self.limit,
            cursor: self.cursor.clone(),
            offset: self.offset,
        }
        .resolve(DEFAULT_LIMIT, MAX_LIMIT)
    }
}

fn calculate_health_score(success_rate: f64, total_transactions: i64, volume_usd: f64) -> f64 {
    let success_weight = 0.6;
    let volume_weight = 0.2;
    let transaction_weight = 0.2;

    let volume_score = if volume_usd > 0.0 {
        ((volume_usd.ln() / 15.0) * 100.0).min(100.0)
    } else {
        0.0
    };

    let transaction_score = if total_transactions > 0 {
        ((total_transactions as f64).ln() / 10.0 * 100.0).min(100.0)
    } else {
        0.0
    };

    success_rate.mul_add(success_weight, volume_score * volume_weight)
        + transaction_score * transaction_weight
}

fn get_liquidity_trend(volume_usd: f64) -> String {
    if volume_usd > 10_000_000.0 {
        "increasing".to_string()
    } else if volume_usd > 1_000_000.0 {
        "stable".to_string()
    } else {
        "decreasing".to_string()
    }
}

/// Generate cache key for corridor list with filters
fn generate_corridor_list_cache_key(params: &ListCorridorsQuery, page: Page) -> String {
    let filter_str = format!(
        "sr_min:{:?}_sr_max:{:?}_vol_min:{:?}_vol_max:{:?}_asset:{:?}_src:{:?}_dst:{:?}_status:{:?}_q:{:?}_period:{:?}_sort:{:?}_dir:{:?}",
        params.success_rate_min,
        params.success_rate_max,
        params.volume_min,
        params.volume_max,
        params.asset_code,
        params.source_asset,
        params.destination_asset,
        params.status,
        params.search,
        params.time_period,
        params.sort_by,
        params.sort_order
    );
    keys::corridor_list(keys::active_network(), page.limit, page.offset, &filter_str)
}

/// List all payment corridors
///
/// Returns a list of payment corridors with performance metrics.
/// Supports filtering by success rate, volume, and asset code.
///
/// **DATA SOURCE: RPC**
/// - Payment data from Horizon API
/// - Trade data from Horizon API
/// - Order book data from Horizon API
/// - Calculates corridor metrics from real-time RPC data
#[utoipa::path(
    get,
    path = "/api/corridors",
    params(ListCorridorsQuery),
    responses(
        (status = 200, description = "Paginated list of corridors (`PaginatedResponse<CorridorResponse>`)", body = PaginatedResponse<CorridorResponse>),
        (status = 400, description = "Invalid filter or pagination cursor"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Corridors"
)]
#[tracing::instrument(
    skip(_db, cache, rpc_client, price_feed, params, headers, uri),
    fields(request_id = %request_id.0, query = ?params)
)]
pub async fn list_corridors(
    Extension(request_id): Extension<RequestId>,
    State((_db, cache, rpc_client, price_feed)): State<(
        Arc<Database>,
        Arc<CacheManager>,
        Arc<StellarRpcClient>,
        Arc<PriceFeedClient>,
    )>,
    OriginalUri(uri): OriginalUri,
    Query(params): Query<ListCorridorsQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    info!("Listing corridors");

    let page = params.page()?;

    validation::validate_corridor_filters(
        params.success_rate_min,
        params.success_rate_max,
        params.volume_min,
        params.volume_max,
    )?;

    let cache_key = generate_corridor_list_cache_key(&params, page);

    let corridors = cached_query(
        &cache,
        &cache_key,
        cache.config.get_ttl("corridor"),
        || async {
            let corridor_responses = compute_live_corridors(&rpc_client, &price_feed).await?;

            // Apply filters
            let filtered: Vec<_> = corridor_responses
                .into_iter()
                .filter(|c| {
                    if let Some(min) = params.success_rate_min {
                        if c.success_rate < min {
                            return false;
                        }
                    }
                    if let Some(max) = params.success_rate_max {
                        if c.success_rate > max {
                            return false;
                        }
                    }
                    if let Some(min) = params.volume_min {
                        if c.liquidity_depth_usd < min {
                            return false;
                        }
                    }
                    if let Some(max) = params.volume_max {
                        if c.liquidity_depth_usd > max {
                            return false;
                        }
                    }
                    if let Some(asset_code) = &params.asset_code {
                        let asset_code_lower = asset_code.to_lowercase();
                        if !c.source_asset.to_lowercase().contains(&asset_code_lower)
                            && !c
                                .destination_asset
                                .to_lowercase()
                                .contains(&asset_code_lower)
                        {
                            return false;
                        }
                    }
                    if let Some(src) = &params.source_asset {
                        if !src.is_empty()
                            && !c.source_asset.to_lowercase().contains(&src.to_lowercase())
                        {
                            return false;
                        }
                    }
                    if let Some(dst) = &params.destination_asset {
                        if !dst.is_empty()
                            && !c
                                .destination_asset
                                .to_lowercase()
                                .contains(&dst.to_lowercase())
                        {
                            return false;
                        }
                    }
                    if let Some(status) = &params.status {
                        let derived = if c.total_attempts <= 0 {
                            "inactive"
                        } else if c.health_score >= 75.0 {
                            "active"
                        } else {
                            "degraded"
                        };
                        if !status.is_empty() && !derived.eq_ignore_ascii_case(status) {
                            return false;
                        }
                    }
                    if let Some(q) = &params.search {
                        let q_lower = q.trim().to_lowercase();
                        if !q_lower.is_empty()
                            && !c.id.to_lowercase().contains(&q_lower)
                            && !c.source_asset.to_lowercase().contains(&q_lower)
                            && !c.destination_asset.to_lowercase().contains(&q_lower)
                        {
                            return false;
                        }
                    }
                    true
                })
                .collect();

            // Corridors come out of a HashMap, so impose a stable order before
            // paging or cursors would skip/repeat items between requests.
            let ascending = params
                .sort_order
                .as_deref()
                .is_some_and(|dir| dir.eq_ignore_ascii_case("asc"));
            let mut filtered = filtered;
            filtered.sort_by(|a, b| {
                let (x, y) = match params.sort_by {
                    SortBy::SuccessRate => (a.success_rate, b.success_rate),
                    SortBy::Volume => (a.liquidity_depth_usd, b.liquidity_depth_usd),
                    SortBy::HealthScore => (a.health_score, b.health_score),
                };
                let primary = if ascending {
                    x.total_cmp(&y)
                } else {
                    y.total_cmp(&x)
                };
                primary.then_with(|| a.id.cmp(&b.id))
            });

            let total = filtered.len() as i64;
            let items: Vec<_> = filtered
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect();

            Ok(PaginatedResponse::from_page(items, total, page))
        },
    )
    .await?;

    crate::observability::metrics::set_corridors_tracked(
        corridors.pagination.total.unwrap_or_default(),
    );
    let corridors = corridors.with_links(&uri);

    let ttl = cache.config.get_ttl("corridor");
    let response = crate::http_cache::cached_json_response(&headers, &cache_key, &corridors, ttl)?;
    Ok(response)
}

/// Build the Horizon `Asset` Stellar's order book/trade endpoints expect
/// from a corridor's parsed `(code, issuer)` pair, where `issuer == "native"`
/// means XLM (see `extract_asset_pair_from_payment` above).
fn to_rpc_asset(code: &str, issuer: &str) -> RpcAsset {
    if code == "XLM" && issuer == "native" {
        RpcAsset {
            asset_type: "native".to_string(),
            asset_code: None,
            asset_issuer: None,
        }
    } else {
        RpcAsset {
            asset_type: if code.len() <= 4 {
                "credit_alphanum4".to_string()
            } else {
                "credit_alphanum12".to_string()
            },
            asset_code: Some(code.to_string()),
            asset_issuer: Some(issuer.to_string()),
        }
    }
}

/// Does this liquidity pool's two reserves match the corridor's asset pair
/// (in either order)?
fn pool_matches_pair(
    pool: &HorizonLiquidityPool,
    source_code: &str,
    source_issuer: &str,
    dest_code: &str,
    dest_issuer: &str,
) -> bool {
    if pool.reserves.len() != 2 {
        return false;
    }

    let matches_side = |reserve_asset: &str, code: &str, issuer: &str| {
        if code == "XLM" && issuer == "native" {
            reserve_asset == "native"
        } else {
            reserve_asset == format!("{code}:{issuer}")
        }
    };

    let r0 = pool.reserves[0].asset.as_str();
    let r1 = pool.reserves[1].asset.as_str();

    (matches_side(r0, source_code, source_issuer) && matches_side(r1, dest_code, dest_issuer))
        || (matches_side(r0, dest_code, dest_issuer)
            && matches_side(r1, source_code, source_issuer))
}

/// Convert a pool's raw reserve amounts into the USD-ish units
/// `compute_amm_pool_depth` expects, using the one price we reliably have
/// (the corridor's source asset price) for both sides — the same
/// simplification `LiquidityPoolAnalyzer::sync_pools` already documents and
/// uses ("assume both sides equivalent for AMM").
fn pool_reserves_usd(
    pool: &HorizonLiquidityPool,
    source_price_usd: f64,
) -> Option<AmmPoolReserves> {
    if pool.reserves.len() != 2 {
        return None;
    }
    let a: f64 = pool.reserves[0].amount.parse().unwrap_or(0.0);
    let b: f64 = pool.reserves[1].amount.parse().unwrap_or(0.0);
    Some(AmmPoolReserves {
        reserve_a_usd: a * source_price_usd,
        reserve_b_usd: b * source_price_usd,
    })
}

/// Fetch the Horizon order book for a corridor's asset pair and combine it
/// with any liquidity pool matching that pair (#2667). Returns `0.0` if
/// neither source has usable data — the caller decides how to treat that
/// (see `compute_live_corridors`, which falls back to the payment-volume
/// proxy rather than reporting zero liquidity on a transient RPC error).
async fn fetch_combined_liquidity_depth(
    rpc_client: &StellarRpcClient,
    source_code: &str,
    source_issuer: &str,
    dest_code: &str,
    dest_issuer: &str,
    source_price_usd: f64,
    amm_pools: &[HorizonLiquidityPool],
) -> f64 {
    let selling = to_rpc_asset(source_code, source_issuer);
    let buying = to_rpc_asset(dest_code, dest_issuer);

    let order_book_snapshot = match rpc_client.fetch_order_book(&selling, &buying, 20).await {
        Ok(ob) => {
            let to_entries =
                |levels: &[crate::rpc::OrderBookEntry]| -> Vec<AnalyticsOrderBookEntry> {
                    levels
                        .iter()
                        .filter_map(|e| {
                            let price: f64 = e.price.parse().ok()?;
                            let amount: f64 = e.amount.parse().ok()?;
                            Some(AnalyticsOrderBookEntry {
                                price,
                                amount_usd: amount * source_price_usd,
                            })
                        })
                        .collect()
                };
            Some(OrderBookSnapshot {
                bids: to_entries(&ob.bids),
                asks: to_entries(&ob.asks),
            })
        }
        Err(e) => {
            tracing::debug!(
                error = %e,
                source_code,
                dest_code,
                "order book unavailable for corridor liquidity check"
            );
            None
        }
    };

    let relevant_pools: Vec<AmmPoolReserves> = amm_pools
        .iter()
        .filter(|p| pool_matches_pair(p, source_code, source_issuer, dest_code, dest_issuer))
        .filter_map(|p| pool_reserves_usd(p, source_price_usd))
        .collect();

    compute_combined_liquidity_depth(order_book_snapshot.as_ref(), &relevant_pools, 1.0)
}

/// Amount a payment took out of its source asset. Horizon reports `amount` in
/// the destination asset for path payments, so pricing it with the source
/// asset's price would be wrong; `source_amount` is the right side there.
fn source_side_amount(payment: &crate::rpc::Payment) -> Option<f64> {
    payment
        .source_amount
        .as_deref()
        .and_then(|a| a.parse::<f64>().ok())
        .or_else(|| payment.get_amount().parse::<f64>().ok())
}

/// What a sample of payments says about one corridor.
struct PaymentStats {
    total_attempts: i64,
    successful_payments: i64,
    /// Percent of attempts that settled.
    success_rate: f64,
    /// Settled volume in USD over the whole sample.
    volume_usd: f64,
    /// Settled volume in USD over the last 24 hours of the sample.
    volume_24h_usd: f64,
}

/// Summarise a corridor's payments. Horizon is queried with
/// `include_failed=true`, so failed payments are in the stream and marked as
/// such; only payments that settled moved value.
///
/// Without a source asset price the raw amounts are used, one unit as one
/// USD, so volumes of unpriced assets are not comparable.
fn payment_stats(
    payments: &[&crate::rpc::Payment],
    source_price_usd: Option<f64>,
    now: chrono::DateTime<chrono::Utc>,
) -> PaymentStats {
    let total_attempts = payments.len() as i64;
    let price = source_price_usd.unwrap_or(1.0);
    let day_ago = now - chrono::Duration::hours(24);

    let mut successful_payments = 0;
    let mut volume_usd = 0.0;
    let mut volume_24h_usd = 0.0;
    for payment in payments.iter().filter(|p| p.succeeded()) {
        successful_payments += 1;
        let amount_usd = source_side_amount(payment).unwrap_or(0.0) * price;
        volume_usd += amount_usd;
        let recent = chrono::DateTime::parse_from_rfc3339(&payment.created_at)
            .is_ok_and(|created| created >= day_ago);
        if recent {
            volume_24h_usd += amount_usd;
        }
    }

    PaymentStats {
        total_attempts,
        successful_payments,
        success_rate: if total_attempts > 0 {
            successful_payments as f64 / total_attempts as f64 * 100.0
        } else {
            0.0
        },
        volume_usd,
        volume_24h_usd,
    }
}

/// Turn payment statistics and a liquidity depth into the API's corridor row.
/// `None` when `corridor_key` is not `CODE:ISSUER->CODE:ISSUER`.
fn corridor_response(
    corridor_key: &str,
    stats: &PaymentStats,
    liquidity_depth_usd: f64,
) -> Option<CorridorResponse> {
    let (source, destination) = corridor_key.split_once("->")?;
    let (source_asset, _) = source.split_once(':')?;
    let (destination_asset, _) = destination.split_once(':')?;
    Some(CorridorResponse {
        id: corridor_key.to_string(),
        source_asset: source_asset.to_string(),
        destination_asset: destination_asset.to_string(),
        success_rate: stats.success_rate,
        total_attempts: stats.total_attempts,
        successful_payments: stats.successful_payments,
        failed_payments: stats.total_attempts - stats.successful_payments,
        average_latency_ms: 0.0,
        median_latency_ms: 0.0,
        p95_latency_ms: 0.0,
        p99_latency_ms: 0.0,
        liquidity_depth_usd,
        liquidity_volume_24h_usd: stats.volume_24h_usd,
        liquidity_trend: get_liquidity_trend(stats.volume_usd),
        health_score: calculate_health_score(
            stats.success_rate,
            stats.total_attempts,
            stats.volume_usd,
        ),
        last_updated: chrono::Utc::now().to_rfc3339(),
    })
}

/// Build the live corridor table from recent RPC payments.
///
/// Shared by the corridor list endpoint and the pre-payment check so both
/// score corridors from the same data.
pub(crate) async fn compute_live_corridors(
    rpc_client: &StellarRpcClient,
    price_feed: &PriceFeedClient,
) -> anyhow::Result<Vec<CorridorResponse>> {
    let circuit_breaker = rpc_client.circuit_breaker();

    // **RPC DATA**: Fetch recent payments with pagination to identify active corridors
    let payments = with_retry(
        || async {
            rpc_client
                .fetch_all_payments(Some(1000))
                .await
                .map_err(|e| RpcError::categorize(&e.to_string()))
        },
        RetryConfig::default(),
        circuit_breaker.clone(),
    )
    .await
    .map_err(|e| anyhow::anyhow!("Failed to fetch payments from RPC: {e}"))?;

    // **RPC DATA**: Fetch recent trades with pagination for volume data
    let _trades = with_retry(
        || async {
            rpc_client
                .fetch_all_trades(Some(1000))
                .await
                .map_err(|e| RpcError::categorize(&e.to_string()))
        },
        RetryConfig::default(),
        circuit_breaker.clone(),
    )
    .await
    .map_err(|e| anyhow::anyhow!("Failed to fetch trades from RPC: {e}"))?;

    // **RPC DATA**: Fetch liquidity pools once (not per corridor below) so
    // each corridor's liquidity check can combine order book depth with
    // real AMM reserves (#2667). A failed fetch degrades to "no AMM
    // liquidity" rather than failing the whole corridor computation.
    let amm_pools = rpc_client
        .fetch_liquidity_pools(200, None)
        .await
        .unwrap_or_default();

    // Group payments by asset pairs to identify corridors
    use std::collections::HashMap;
    let mut corridor_map: HashMap<String, Vec<&crate::rpc::Payment>> = HashMap::new();

    for payment in &payments {
        // Extract the actual asset pair from the payment
        if let Some(asset_pair) = extract_asset_pair_from_payment(payment) {
            let corridor_key = asset_pair.to_corridor_key();
            corridor_map.entry(corridor_key).or_default().push(payment);
        } else {
            warn!(
                payment_id = crate::logging::redaction::redact_hash(&payment.id),
                "Failed to extract asset pair from payment"
            );
        }
    }

    // Calculate metrics for each corridor
    let mut corridor_responses = Vec::new();

    // Batch-fetch prices for every distinct source asset up front instead of
    // awaiting price_feed.get_price() once per corridor below — with a large
    // number of distinct corridors that turned into N sequential round trips.
    let source_assets: Vec<String> = corridor_map
        .keys()
        .filter_map(|k| k.split("->").next())
        .map(String::from)
        .collect();
    let prices = price_feed
        .get_prices(&source_assets)
        .await
        .unwrap_or_default();

    let now = chrono::Utc::now();
    for (corridor_key, corridor_payments) in &corridor_map {
        // Parse corridor key to get assets
        let parts: Vec<&str> = corridor_key.split("->").collect();
        if parts.len() != 2 {
            continue;
        }

        let source_parts: Vec<&str> = parts[0].split(':').collect();
        let dest_parts: Vec<&str> = parts[1].split(':').collect();

        if source_parts.len() != 2 || dest_parts.len() != 2 {
            continue;
        }

        // Price for the source asset from the batch fetched above
        let source_asset_key = parts[0];
        let price = prices.get(source_asset_key).copied();
        if price.is_none() {
            tracing::warn!(
                "Price unavailable for {}, using raw amounts",
                source_asset_key
            );
        }
        let stats = payment_stats(corridor_payments, price, now);

        // #2667 — combine order book depth and AMM pool depth for this
        // corridor's asset pair instead of using payment volume as a
        // liquidity proxy (volume measures how much *did* move through the
        // corridor, not how much *could*). Falls back to the volume when
        // neither source has data (e.g. a brand-new asset pair, or RPC
        // trouble) so a corridor the preceding behaviour could price isn't
        // suddenly reported as having zero liquidity.
        let liquidity_depth_usd = match price {
            Some(price) => {
                let depth = fetch_combined_liquidity_depth(
                    rpc_client,
                    source_parts[0],
                    source_parts[1],
                    dest_parts[0],
                    dest_parts[1],
                    price,
                    &amm_pools,
                )
                .await;
                if depth > 0.0 {
                    depth
                } else {
                    stats.volume_usd
                }
            }
            None => stats.volume_usd,
        };

        corridor_responses.extend(corridor_response(corridor_key, &stats, liquidity_depth_usd));
    }

    Ok(corridor_responses)
}

/// Calculate historical success rate data points (one per day in the sample)
fn calculate_historical_success_rate(
    corridor_payments: &[&crate::rpc::Payment],
) -> Vec<SuccessRateDataPoint> {
    use std::collections::HashMap;

    if corridor_payments.is_empty() {
        return vec![];
    }

    // Group payments by date (day)
    let mut daily_data: HashMap<String, (i64, i64)> = HashMap::new();

    for payment in corridor_payments {
        // Extract date from created_at (format: 2026-01-01T00:00:00Z)
        if let Some(date) = payment.created_at.split('T').next() {
            let entry = daily_data.entry(date.to_string()).or_insert((0, 0));
            entry.0 += 1; // increment total
            if payment.succeeded() {
                entry.1 += 1;
            }
        }
    }

    // Convert to sorted data points
    let mut data_points: Vec<_> = daily_data
        .into_iter()
        .map(|(date, (total, successful))| {
            let success_rate = if total > 0 {
                (successful as f64 / total as f64) * 100.0
            } else {
                0.0
            };
            SuccessRateDataPoint {
                timestamp: format!("{date}T00:00:00Z"),
                success_rate,
                attempts: total,
            }
        })
        .collect();

    data_points.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
    data_points
}

/// Settled volume per day over the sampled payments. `source_price_usd` is
/// today's price, applied to every day; without one, raw amounts are used.
fn calculate_historical_volume(
    corridor_payments: &[&crate::rpc::Payment],
    source_price_usd: Option<f64>,
) -> Vec<VolumeDataPoint> {
    let price = source_price_usd.unwrap_or(1.0);
    let mut daily_volume: std::collections::BTreeMap<&str, f64> = std::collections::BTreeMap::new();

    for payment in corridor_payments.iter().filter(|p| p.succeeded()) {
        if let (Some(date), Some(amount)) = (
            payment.created_at.split('T').next(),
            source_side_amount(payment),
        ) {
            *daily_volume.entry(date).or_insert(0.0) += amount * price;
        }
    }

    daily_volume
        .into_iter()
        .map(|(date, volume_usd)| VolumeDataPoint {
            timestamp: format!("{date}T00:00:00Z"),
            volume_usd,
        })
        .collect()
}

/// Find related corridors (same source or destination asset)
fn find_related_corridors(
    target_corridor_key: &str,
    all_corridors: &[CorridorResponse],
) -> Option<Vec<CorridorResponse>> {
    let parts: Vec<&str> = target_corridor_key.split("->").collect();
    if parts.len() != 2 {
        return None;
    }

    let target_source = parts[0];
    let target_dest = parts[1];

    let related: Vec<_> = all_corridors
        .iter()
        .filter(|c| {
            // Include corridors with same source or destination asset (excluding the target itself)
            (c.id == target_corridor_key)
                || c.id.starts_with(&format!("{target_source}->"))
                || c.id.ends_with(&format!("->{target_dest}"))
        })
        .cloned()
        .collect();

    if related.is_empty() {
        None
    } else {
        Some(related)
    }
}

/// Get detailed corridor information
///
/// Returns detailed metrics and historical data for a specific corridor.
///
/// **DATA SOURCE: RPC**
#[utoipa::path(
    get,
    path = "/api/corridors/{corridor_key}",
    params(
        ("corridor_key" = String, Path, description = "Corridor identifier (e.g., USDC:native->XLM:native)")
    ),
    responses(
        (status = 200, description = "Corridor details retrieved successfully", body = CorridorDetailResponse),
        (status = 404, description = "Corridor not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Corridors"
)]
#[tracing::instrument(
    skip(_db, cache, rpc_client, price_feed, headers),
    fields(request_id = %request_id.0, corridor_key = %corridor_key)
)]
pub async fn get_corridor_detail(
    Extension(request_id): Extension<RequestId>,
    State((_db, cache, rpc_client, price_feed)): State<(
        Arc<Database>,
        Arc<CacheManager>,
        Arc<StellarRpcClient>,
        Arc<PriceFeedClient>,
    )>,
    Path(corridor_key): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    use std::collections::HashMap;
    info!("Fetching corridor");

    // Validate corridor_key format
    let parts: Vec<&str> = corridor_key.split("->").collect();
    if parts.len() != 2 {
        return Err(ApiError::bad_request(
            "INVALID_CORRIDOR_FORMAT",
            "Corridor key must be in format 'ASSET1:ISSUER1->ASSET2:ISSUER2'",
        ));
    }

    let source_key = parts[0];
    let dest_key = parts[1];

    // Parse asset components
    let source_parts: Vec<&str> = source_key.split(':').collect();
    let dest_parts: Vec<&str> = dest_key.split(':').collect();

    if source_parts.len() != 2 || dest_parts.len() != 2 {
        return Err(ApiError::bad_request(
            "INVALID_ASSET_FORMAT",
            "Asset format must be 'CODE:ISSUER'",
        ));
    }

    let cache_key = keys::corridor_detail(keys::active_network(), &corridor_key);
    let response = cached_query(&cache, &cache_key, 300, || async {
        // Fetch payments from RPC
        let circuit_breaker = rpc_client.circuit_breaker();

        let payments = with_retry(
            || async {
                rpc_client
                    .fetch_all_payments(Some(5000))
                    .await
                    .map_err(|e| RpcError::categorize(&e.to_string()))
            },
            RetryConfig::default(),
            circuit_breaker.clone(),
        )
        .await
        .map_err(|e| {
            error!(
                error = %e,
                "Failed to fetch payments from RPC"
            );
            anyhow::anyhow!("Failed to fetch payment data from RPC")
        })?;

        // Filter payments for this specific corridor
        let mut corridor_payments = Vec::new();
        let mut all_corridors = Vec::new();
        let mut corridor_map: HashMap<String, Vec<&crate::rpc::Payment>> = HashMap::new();

        for payment in &payments {
            if let Some(asset_pair) = extract_asset_pair_from_payment(payment) {
                let key = asset_pair.to_corridor_key();
                corridor_map.entry(key.clone()).or_default().push(payment);

                if key == corridor_key {
                    corridor_payments.push(payment);
                }
            }
        }

        // If no payments found for this corridor, return 404
        if corridor_payments.is_empty() {
            return Err(anyhow::anyhow!(
                "No payment data found for corridor: {corridor_key}"
            ));
        }

        // Batch-fetch prices for every distinct source asset up front (see #1785 —
        // this used to be one price_feed.get_price().await per corridor below).
        let related_source_assets: Vec<String> = corridor_map
            .keys()
            .filter_map(|k| k.split("->").next())
            .map(String::from)
            .collect();
        let related_prices = price_feed
            .get_prices(&related_source_assets)
            .await
            .unwrap_or_default();

        // Build all corridor responses for related corridors lookup. Their
        // liquidity is the volume proxy: reading an order book per related
        // corridor would make this endpoint too slow.
        let now = chrono::Utc::now();
        for (key, corr_payments) in &corridor_map {
            let price = key
                .split_once("->")
                .and_then(|(source, _)| related_prices.get(source).copied());
            let stats = payment_stats(corr_payments, price, now);
            all_corridors.extend(corridor_response(key, &stats, stats.volume_usd));
        }

        // The requested corridor is scored the way the list and the
        // pre-payment check score it: failed payments count, and liquidity is
        // order book plus AMM depth when either is available.
        let price = related_prices.get(source_key).copied();
        let stats = payment_stats(&corridor_payments, price, now);
        let mut liquidity_depth_usd = stats.volume_usd;
        if let Some(price) = price {
            let amm_pools = rpc_client
                .fetch_liquidity_pools(200, None)
                .await
                .unwrap_or_default();
            let depth = fetch_combined_liquidity_depth(
                &rpc_client,
                source_parts[0],
                source_parts[1],
                dest_parts[0],
                dest_parts[1],
                price,
                &amm_pools,
            )
            .await;
            if depth > 0.0 {
                liquidity_depth_usd = depth;
            }
        }
        let corridor = corridor_response(&corridor_key, &stats, liquidity_depth_usd)
            .ok_or_else(|| anyhow::anyhow!("Malformed corridor key: {corridor_key}"))?;

        let historical_success_rate = calculate_historical_success_rate(&corridor_payments);
        let historical_volume = calculate_historical_volume(&corridor_payments, price);

        // Find related corridors
        let related_corridors = find_related_corridors(&corridor_key, &all_corridors);

        Ok(CorridorDetailResponse {
            corridor,
            historical_success_rate,
            latency_distribution: Vec::new(),
            liquidity_trends: Vec::new(),
            historical_volume,
            related_corridors,
        })
    })
    .await
    .map_err(|error| {
        let message = error.to_string();
        if message.contains("No payment data found for corridor") {
            ApiError::not_found("CORRIDOR_NOT_FOUND", "Corridor not found")
        } else {
            ApiError::from(error)
        }
    })?;

    // Log successful corridor fetch
    info!(
        corridor_id = %response.corridor.id,
        success_rate = response.corridor.success_rate,
        "Corridor found"
    );

    let ttl = cache.config.get_ttl("corridor");
    let cached = crate::http_cache::cached_json_response(&headers, &cache_key, &response, ttl)?;
    Ok(cached)
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CorridorFailedPayment {
    /// Horizon operation id
    pub id: String,
    pub transaction_hash: String,
    pub timestamp: String,
    pub source_account: String,
    pub destination_account: String,
    /// Amount the sender tried to move, in units of `amount_asset`
    pub amount: f64,
    /// Asset code `amount` is in: the source asset for payments and strict
    /// sends, the destination asset for strict receives
    #[schema(example = "USDC")]
    pub amount_asset: String,
    /// Stellar result code of the operation that aborted the transaction,
    /// `tx_failed` when no operation explains it, `unknown` when the
    /// transaction result could not be read
    #[schema(example = "op_too_few_offers")]
    pub result_code: String,
    pub category: String,
    pub error_message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PaginatedCorridorFailures {
    pub corridor_key: String,
    pub items: Vec<CorridorFailedPayment>,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
    pub total_pages: usize,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct CorridorFailuresQuery {
    /// Page number, from 1
    pub page: Option<usize>,
    /// Items per page (default 10, max 20). Every item costs one Horizon
    /// lookup for its result code, so the cap is low.
    pub limit: Option<usize>,
}

/// Recent payments scanned for failures: the sample the corridor list and the
/// pre-payment check are scored on.
const FAILURE_SAMPLE: u32 = 1000;
const MAX_FAILURES_PER_PAGE: usize = 20;
/// A transaction's result never changes, so it is cached for a day.
const RESULT_CODE_TTL: usize = 86_400;

/// Category and plain explanation for a Stellar result code.
fn describe_failure(result_code: &str) -> (&'static str, &'static str) {
    match result_code {
        "op_underfunded" => (
            "insufficient_balance",
            "The source account does not hold enough of the asset",
        ),
        "op_src_no_trust" => (
            "no_trustline",
            "The source account has no trustline for the asset",
        ),
        "op_no_trust" => (
            "no_trustline",
            "The destination account has no trustline for the asset",
        ),
        "op_line_full" => (
            "no_trustline",
            "The destination's trustline limit would be exceeded",
        ),
        "op_no_destination" => ("account_missing", "The destination account does not exist"),
        "op_too_few_offers" => (
            "path_not_found",
            "Not enough offers on the path to complete the payment",
        ),
        "op_cross_self" => (
            "offer_crossing",
            "The payment would cross one of the sender's own offers",
        ),
        "op_over_source_max" => (
            "price_limit",
            "The path costs more than the sender's maximum",
        ),
        "op_under_dest_min" => (
            "price_limit",
            "The path delivers less than the sender's minimum",
        ),
        "op_src_not_authorized" | "op_not_authorized" => (
            "not_authorized",
            "The issuer has not authorized an account to hold the asset",
        ),
        "unknown" => (
            "unknown",
            "The transaction result could not be read from Horizon",
        ),
        _ => ("transaction_failed", "The transaction failed"),
    }
}

/// Describe one failed payment. The result code is filled in later, for the
/// requested page only.
fn failed_payment(payment: &crate::rpc::Payment, pair: &AssetPair) -> CorridorFailedPayment {
    // Horizon leaves the side the sender did not fix at zero on a failure.
    let sent = payment
        .source_amount
        .as_deref()
        .and_then(|a| a.parse::<f64>().ok())
        .filter(|amount| *amount > 0.0);
    let (amount, asset) = match sent {
        Some(amount) => (amount, &pair.source_asset),
        None => (
            payment.get_amount().parse().unwrap_or(0.0),
            &pair.destination_asset,
        ),
    };
    CorridorFailedPayment {
        id: payment.id.clone(),
        transaction_hash: payment.transaction_hash.clone(),
        timestamp: payment.created_at.clone(),
        source_account: payment
            .from
            .clone()
            .unwrap_or_else(|| payment.source_account.clone()),
        destination_account: payment.get_destination().unwrap_or_default(),
        amount,
        amount_asset: asset.split(':').next().unwrap_or_default().to_string(),
        result_code: String::new(),
        category: String::new(),
        error_message: String::new(),
    }
}

/// Look up why a transaction failed. Best-effort: `unknown` when Horizon does
/// not answer or the result cannot be decoded.
async fn failure_result_code(
    cache: &Arc<CacheManager>,
    rpc_client: &Arc<StellarRpcClient>,
    transaction_hash: &str,
) -> String {
    let cache_key = format!("{}:tx-result:{transaction_hash}", keys::active_network());
    cached_query(cache, &cache_key, RESULT_CODE_TTL, || async {
        let xdr = rpc_client
            .fetch_transaction_result_xdr(transaction_hash)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let code = crate::ingestion::failures::transaction_failure_code(&xdr)?;
        Ok(code.unwrap_or("tx_failed").to_string())
    })
    .await
    .unwrap_or_else(|e| {
        warn!(error = %e, "Could not read the result of a failed payment");
        "unknown".to_string()
    })
}

/// Get recent failed payments for a corridor with result codes
///
/// **DATA SOURCE: RPC**. Failures among the last 1000 payments on the
/// network, newest first. `total` counts that sample, not all history.
#[utoipa::path(
    get,
    path = "/api/corridors/{corridor_key}/failures",
    params(
        ("corridor_key" = String, Path, description = "Corridor identifier (e.g., USDC:native->XLM:native)"),
        CorridorFailuresQuery
    ),
    responses(
        (status = 200, description = "Recent failures for the corridor", body = PaginatedCorridorFailures),
        (status = 400, description = "Invalid corridor format"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Corridors"
)]
pub async fn get_corridor_failures(
    State((_db, cache, rpc_client, _price_feed)): State<(
        Arc<Database>,
        Arc<CacheManager>,
        Arc<StellarRpcClient>,
        Arc<PriceFeedClient>,
    )>,
    Path(corridor_key): Path<String>,
    Query(query): Query<CorridorFailuresQuery>,
) -> ApiResult<Json<PaginatedCorridorFailures>> {
    let parts: Vec<&str> = corridor_key.split("->").collect();
    if parts.len() != 2 {
        return Err(ApiError::bad_request(
            "INVALID_CORRIDOR_FORMAT",
            "Corridor key must be in format 'ASSET1:ISSUER1->ASSET2:ISSUER2'",
        ));
    }

    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.limit.unwrap_or(10).clamp(1, MAX_FAILURES_PER_PAGE);

    // One cached scan holds every corridor's failures, so opening several
    // corridor pages does not read the payments stream again for each.
    let failures_key = format!("{}:corridor:failures", keys::active_network());
    let ttl = cache.config.get_ttl("corridor");
    let failures: HashMap<String, Vec<CorridorFailedPayment>> =
        cached_query(&cache, &failures_key, ttl, || async {
            let payments = with_retry(
                || async {
                    rpc_client
                        .fetch_all_payments(Some(FAILURE_SAMPLE))
                        .await
                        .map_err(|e| RpcError::categorize(&e.to_string()))
                },
                RetryConfig::default(),
                rpc_client.circuit_breaker(),
            )
            .await
            .map_err(|e| anyhow::anyhow!("Failed to fetch payments from RPC: {e}"))?;

            let mut by_corridor: HashMap<String, Vec<CorridorFailedPayment>> = HashMap::new();
            for payment in payments.iter().filter(|p| !p.succeeded()) {
                if let Some(pair) = extract_asset_pair_from_payment(payment) {
                    by_corridor
                        .entry(pair.to_corridor_key())
                        .or_default()
                        .push(failed_payment(payment, &pair));
                }
            }
            Ok(by_corridor)
        })
        .await?;

    let corridor_failures = failures.get(&corridor_key).map_or(&[][..], Vec::as_slice);
    let total_items = corridor_failures.len();

    let mut items: Vec<CorridorFailedPayment> = corridor_failures
        .iter()
        .skip((page - 1).saturating_mul(page_size))
        .take(page_size)
        .cloned()
        .collect();
    for item in &mut items {
        item.result_code = failure_result_code(&cache, &rpc_client, &item.transaction_hash).await;
        let (category, message) = describe_failure(&item.result_code);
        item.category = category.to_string();
        item.error_message = message.to_string();
    }

    let total_pages = if total_items == 0 {
        0
    } else {
        total_items.div_ceil(page_size)
    };

    Ok(Json(PaginatedCorridorFailures {
        corridor_key,
        items,
        total: total_items,
        page,
        page_size,
        total_pages,
    }))
}

/// POST /api/corridors - Create a new corridor
#[utoipa::path(
    post,
    path = "/api/corridors",
    request_body = crate::models::CreateCorridorRequest,
    responses(
        (status = 200, description = "Corridor created", body = Corridor),
        (status = 400, description = "Validation error"),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 500, description = "Internal server error")
    ),
    security(("bearer_auth" = [])),
    tag = "Corridors"
)]
pub async fn create_corridor(
    State(app_state): State<AppState>,
    crate::validation::ValidatedJson(req): crate::validation::ValidatedJson<CreateCorridorRequest>,
) -> ApiResult<Json<Corridor>> {
    // Business logic: source and destination must differ
    crate::validation::validate_corridor_not_self_referential(
        &req.source_asset_code,
        &req.source_asset_issuer,
        &req.dest_asset_code,
        &req.dest_asset_issuer,
    )?;

    let corridor = app_state.db.create_corridor(req).await?;
    Ok(Json(corridor))
}

/// PUT /api/corridors/:id/metrics-from-transactions - Compute metrics from transactions and persist
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateCorridorMetricsFromTxns {
    pub transactions: Vec<CorridorPaymentDto>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[schema(example = json!({"successful": true, "settlement_latency_ms": 3500, "amount_usd": 250.0}))]
pub struct CorridorPaymentDto {
    pub successful: bool,
    pub settlement_latency_ms: Option<i32>,
    pub amount_usd: f64,
}

#[utoipa::path(
    put,
    path = "/api/corridors/{id}/metrics-from-transactions",
    params(("id" = String, Path, description = "Corridor UUID")),
    request_body = UpdateCorridorMetricsFromTxns,
    responses(
        (status = 200, description = "Corridor metrics recomputed", body = Corridor),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 404, description = "Corridor not found"),
        (status = 500, description = "Internal server error")
    ),
    security(("bearer_auth" = [])),
    tag = "Corridors"
)]
pub async fn update_corridor_metrics_from_transactions(
    State(app_state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateCorridorMetricsFromTxns>,
) -> ApiResult<Json<Corridor>> {
    if app_state.db.get_corridor_by_id(id).await?.is_none() {
        let mut details = HashMap::new();
        details.insert("corridor_id".to_string(), serde_json::json!(id.to_string()));
        return Err(ApiError::not_found_with_details(
            "CORRIDOR_NOT_FOUND",
            format!("Corridor with id {id} not found"),
            details,
        ));
    }

    let txs: Vec<CorridorPayment> = req
        .transactions
        .into_iter()
        .map(|t| CorridorPayment {
            successful: t.successful,
            settlement_latency_ms: t.settlement_latency_ms,
            amount_usd: t.amount_usd,
        })
        .collect();

    let metrics = compute_corridor_metrics(&txs, None, 1.0);
    let corridor = app_state
        .db
        .update_corridor_metrics(id, metrics, &app_state.cache)
        .await?;

    // Broadcast the corridor update to WebSocket clients
    broadcast_corridor_update(&app_state.ws_state, &corridor);

    Ok(Json(corridor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn live_corridors_count_failed_payments() {
        use crate::services::price_feed::{default_asset_mapping, PriceFeedConfig};

        // Mock mode marks every seventh payment as failed.
        let rpc_client = StellarRpcClient::new_with_defaults(true);
        let price_feed = PriceFeedClient::new(PriceFeedConfig::default(), default_asset_mapping());

        let corridors = compute_live_corridors(&rpc_client, &price_feed)
            .await
            .expect("mock corridors");

        assert!(!corridors.is_empty());
        for corridor in &corridors {
            assert_eq!(
                corridor.successful_payments + corridor.failed_payments,
                corridor.total_attempts
            );
            let expected =
                corridor.successful_payments as f64 / corridor.total_attempts as f64 * 100.0;
            assert!((corridor.success_rate - expected).abs() < 1e-9);
        }
        assert!(
            corridors
                .iter()
                .any(|c| c.failed_payments > 0 && c.success_rate < 100.0),
            "failed payments must lower a corridor's success rate"
        );
    }

    #[test]
    fn test_health_score_calculation() {
        let score = calculate_health_score(95.0, 1000, 1_000_000.0);
        assert!(score > 0.0 && score <= 100.0);
    }

    #[test]
    fn test_liquidity_trend() {
        assert_eq!(get_liquidity_trend(15_000_000.0), "increasing");
        assert_eq!(get_liquidity_trend(5_000_000.0), "stable");
        assert_eq!(get_liquidity_trend(500_000.0), "decreasing");
    }

    #[test]
    fn test_extract_asset_pair_regular_payment_native() {
        let payment = crate::rpc::Payment {
            id: "test_1".to_string(),
            paging_token: "token_1".to_string(),
            transaction_hash: "hash_1".to_string(),
            source_account: "GTEST".to_string(),
            destination: "GDEST".to_string(),
            asset_type: "native".to_string(),
            asset_code: None,
            asset_issuer: None,
            amount: "100.0".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            operation_type: Some("payment".to_string()),
            source_asset_type: None,
            source_asset_code: None,
            source_asset_issuer: None,
            source_amount: None,
            from: Some("GTEST".to_string()),
            to: Some("GDEST".to_string()),
            asset_balance_changes: None,
            transaction_successful: None,
        };

        let pair = extract_asset_pair_from_payment(&payment)
            .expect("extract_asset_pair_from_payment should succeed for this fixture");
        assert_eq!(pair.source_asset, "XLM:native");
        assert_eq!(pair.destination_asset, "XLM:native");
        assert_eq!(pair.to_corridor_key(), "XLM:native->XLM:native");
    }

    #[test]
    fn test_extract_asset_pair_regular_payment_issued_asset() {
        let payment = crate::rpc::Payment {
            id: "test_2".to_string(),
            paging_token: "token_2".to_string(),
            transaction_hash: "hash_2".to_string(),
            source_account: "GTEST".to_string(),
            destination: "GDEST".to_string(),
            asset_type: "credit_alphanum4".to_string(),
            asset_code: Some("USDC".to_string()),
            asset_issuer: Some("GISSUER".to_string()),
            amount: "100.0".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            operation_type: Some("payment".to_string()),
            source_asset_type: None,
            source_asset_code: None,
            source_asset_issuer: None,
            source_amount: None,
            from: Some("GTEST".to_string()),
            to: Some("GDEST".to_string()),
            asset_balance_changes: None,
            transaction_successful: None,
        };

        let pair = extract_asset_pair_from_payment(&payment)
            .expect("extract_asset_pair_from_payment should succeed for this fixture");
        assert_eq!(pair.source_asset, "USDC:GISSUER");
        assert_eq!(pair.destination_asset, "USDC:GISSUER");
        assert_eq!(pair.to_corridor_key(), "USDC:GISSUER->USDC:GISSUER");
    }

    #[test]
    fn test_extract_asset_pair_path_payment_cross_asset() {
        let payment = crate::rpc::Payment {
            id: "test_3".to_string(),
            paging_token: "token_3".to_string(),
            transaction_hash: "hash_3".to_string(),
            source_account: "GTEST".to_string(),
            destination: "GDEST".to_string(),
            asset_type: "credit_alphanum4".to_string(),
            asset_code: Some("EUR".to_string()),
            asset_issuer: Some("GEURISSUER".to_string()),
            amount: "100.0".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            operation_type: Some("path_payment_strict_send".to_string()),
            source_asset_type: Some("credit_alphanum4".to_string()),
            source_asset_code: Some("USD".to_string()),
            source_asset_issuer: Some("GUSDISSUER".to_string()),
            source_amount: Some("105.0".to_string()),
            from: Some("GTEST".to_string()),
            to: Some("GDEST".to_string()),
            asset_balance_changes: None,
            transaction_successful: None,
        };

        let pair = extract_asset_pair_from_payment(&payment)
            .expect("extract_asset_pair_from_payment should succeed for this fixture");
        assert_eq!(pair.source_asset, "USD:GUSDISSUER");
        assert_eq!(pair.destination_asset, "EUR:GEURISSUER");
        assert_eq!(pair.to_corridor_key(), "USD:GUSDISSUER->EUR:GEURISSUER");
    }

    #[test]
    fn test_extract_asset_pair_path_payment_native_to_issued() {
        let payment = crate::rpc::Payment {
            id: "test_4".to_string(),
            paging_token: "token_4".to_string(),
            transaction_hash: "hash_4".to_string(),
            source_account: "GTEST".to_string(),
            destination: "GDEST".to_string(),
            asset_type: "credit_alphanum4".to_string(),
            asset_code: Some("USDC".to_string()),
            asset_issuer: Some("GISSUER".to_string()),
            amount: "100.0".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            operation_type: Some("path_payment_strict_receive".to_string()),
            source_asset_type: Some("native".to_string()),
            source_asset_code: None,
            source_asset_issuer: None,
            source_amount: Some("150.0".to_string()),
            from: Some("GTEST".to_string()),
            to: Some("GDEST".to_string()),
            asset_balance_changes: None,
            transaction_successful: None,
        };

        let pair = extract_asset_pair_from_payment(&payment)
            .expect("extract_asset_pair_from_payment should succeed for this fixture");
        assert_eq!(pair.source_asset, "XLM:native");
        assert_eq!(pair.destination_asset, "USDC:GISSUER");
        assert_eq!(pair.to_corridor_key(), "XLM:native->USDC:GISSUER");
    }

    #[test]
    fn test_extract_asset_pair_path_payment_issued_to_native() {
        let payment = crate::rpc::Payment {
            id: "test_5".to_string(),
            paging_token: "token_5".to_string(),
            transaction_hash: "hash_5".to_string(),
            source_account: "GTEST".to_string(),
            destination: "GDEST".to_string(),
            asset_type: "native".to_string(),
            asset_code: None,
            asset_issuer: None,
            amount: "100.0".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            operation_type: Some("path_payment_strict_send".to_string()),
            source_asset_type: Some("credit_alphanum4".to_string()),
            source_asset_code: Some("BRL".to_string()),
            source_asset_issuer: Some("GBRLISSUER".to_string()),
            source_amount: Some("500.0".to_string()),
            from: Some("GTEST".to_string()),
            to: Some("GDEST".to_string()),
            asset_balance_changes: None,
            transaction_successful: None,
        };

        let pair = extract_asset_pair_from_payment(&payment)
            .expect("extract_asset_pair_from_payment should succeed for this fixture");
        assert_eq!(pair.source_asset, "BRL:GBRLISSUER");
        assert_eq!(pair.destination_asset, "XLM:native");
        assert_eq!(pair.to_corridor_key(), "BRL:GBRLISSUER->XLM:native");
    }

    #[test]
    fn test_extract_asset_pair_missing_operation_type() {
        // Should default to regular payment behavior
        let payment = crate::rpc::Payment {
            id: "test_6".to_string(),
            paging_token: "token_6".to_string(),
            transaction_hash: "hash_6".to_string(),
            source_account: "GTEST".to_string(),
            destination: "GDEST".to_string(),
            asset_type: "credit_alphanum4".to_string(),
            asset_code: Some("NGNT".to_string()),
            asset_issuer: Some("GNGNTISSUER".to_string()),
            amount: "100.0".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            operation_type: None,
            source_asset_type: None,
            source_asset_code: None,
            source_asset_issuer: None,
            source_amount: None,
            from: Some("GTEST".to_string()),
            to: Some("GDEST".to_string()),
            asset_balance_changes: None,
            transaction_successful: None,
        };

        let pair = extract_asset_pair_from_payment(&payment)
            .expect("extract_asset_pair_from_payment should succeed for this fixture");
        assert_eq!(pair.source_asset, "NGNT:GNGNTISSUER");
        assert_eq!(pair.destination_asset, "NGNT:GNGNTISSUER");
    }

    #[test]
    fn test_calculate_historical_success_rate_empty() {
        let payments = vec![];
        let result = calculate_historical_success_rate(&payments);
        assert_eq!(result.len(), 0);
    }

    #[test]
    fn test_calculate_historical_success_rate_single_day() {
        let payment = crate::rpc::Payment {
            id: "test_1".to_string(),
            paging_token: "token_1".to_string(),
            transaction_hash: "hash_1".to_string(),
            source_account: "GTEST".to_string(),
            destination: "GDEST".to_string(),
            asset_type: "native".to_string(),
            asset_code: None,
            asset_issuer: None,
            amount: "100.0".to_string(),
            created_at: "2026-01-15T10:00:00Z".to_string(),
            operation_type: Some("payment".to_string()),
            source_asset_type: None,
            source_asset_code: None,
            source_asset_issuer: None,
            source_amount: None,
            from: Some("GTEST".to_string()),
            to: Some("GDEST".to_string()),
            asset_balance_changes: None,
            transaction_successful: None,
        };

        let payments = vec![&payment];
        let result = calculate_historical_success_rate(&payments);

        assert!(!result.is_empty());
        assert!(result[0].success_rate == 100.0);
        assert_eq!(result[0].attempts, 1);
        assert!(result[0].timestamp.contains("2026-01-15"));
    }

    fn path_payment(succeeded: bool, created_at: &str) -> crate::rpc::Payment {
        crate::rpc::Payment {
            id: "1".to_string(),
            paging_token: "1".to_string(),
            transaction_hash: "hash".to_string(),
            source_account: "GSRC".to_string(),
            destination: String::new(),
            asset_type: "credit_alphanum4".to_string(),
            asset_code: Some("NGN".to_string()),
            asset_issuer: Some("GNGN".to_string()),
            amount: "150000.0".to_string(),
            created_at: created_at.to_string(),
            operation_type: Some("path_payment_strict_send".to_string()),
            source_asset_type: Some("credit_alphanum4".to_string()),
            source_asset_code: Some("USDC".to_string()),
            source_asset_issuer: Some("GUSDC".to_string()),
            source_amount: Some("100.0".to_string()),
            from: Some("GSRC".to_string()),
            to: Some("GDST".to_string()),
            asset_balance_changes: None,
            transaction_successful: Some(succeeded),
        }
    }

    #[test]
    fn payment_stats_count_failures_and_price_the_source_side() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-01-15T12:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let recent = path_payment(true, "2026-01-15T10:00:00Z");
        let old = path_payment(true, "2026-01-13T10:00:00Z");
        let failed = path_payment(false, "2026-01-15T11:00:00Z");

        let stats = payment_stats(&[&recent, &old, &failed, &failed], Some(1.0), now);

        assert_eq!(stats.total_attempts, 4);
        assert_eq!(stats.successful_payments, 2);
        assert!((stats.success_rate - 50.0).abs() < 1e-9);
        // 100 USDC each, not the 150,000 NGN that arrived.
        assert!((stats.volume_usd - 200.0).abs() < 1e-9);
        assert!((stats.volume_24h_usd - 100.0).abs() < 1e-9);
    }

    #[test]
    fn history_counts_failed_payments_and_only_settled_volume() {
        let ok = path_payment(true, "2026-01-15T10:00:00Z");
        let failed = path_payment(false, "2026-01-15T11:00:00Z");
        let earlier = path_payment(true, "2026-01-14T11:00:00Z");
        let payments = [&ok, &failed, &earlier];

        let rate = calculate_historical_success_rate(&payments);
        assert_eq!(rate.len(), 2);
        assert!((rate[0].success_rate - 100.0).abs() < 1e-9);
        assert!((rate[1].success_rate - 50.0).abs() < 1e-9);

        let volume = calculate_historical_volume(&payments, Some(2.0));
        assert_eq!(volume.len(), 2);
        assert_eq!(volume[0].timestamp, "2026-01-14T00:00:00Z");
        assert!((volume[1].volume_usd - 200.0).abs() < 1e-9);
    }

    #[test]
    fn failed_payment_reports_the_side_the_sender_fixed() {
        let pair = AssetPair {
            source_asset: "USDC:GUSDC".to_string(),
            destination_asset: "NGN:GNGN".to_string(),
        };

        // A failed strict send: Horizon reports the delivered amount as zero.
        let mut send = path_payment(false, "2026-01-15T10:00:00Z");
        send.amount = "0.0000000".to_string();
        let row = failed_payment(&send, &pair);
        assert!((row.amount - 100.0).abs() < 1e-9);
        assert_eq!(row.amount_asset, "USDC");
        assert_eq!(row.destination_account, "GDST");

        // A failed strict receive: the source side is zero.
        let mut receive = path_payment(false, "2026-01-15T10:00:00Z");
        receive.operation_type = Some("path_payment_strict_receive".to_string());
        receive.source_amount = Some("0.0000000".to_string());
        let row = failed_payment(&receive, &pair);
        assert!((row.amount - 150_000.0).abs() < 1e-9);
        assert_eq!(row.amount_asset, "NGN");
    }

    #[test]
    fn test_find_related_corridors_same_source() {
        let target = "USDC:GISSUER->XLM:native";
        let corridors = vec![
            CorridorResponse {
                id: "USDC:GISSUER->XLM:native".to_string(),
                source_asset: "USDC".to_string(),
                destination_asset: "XLM".to_string(),
                success_rate: 100.0,
                total_attempts: 100,
                successful_payments: 100,
                failed_payments: 0,
                average_latency_ms: 400.0,
                median_latency_ms: 300.0,
                p95_latency_ms: 1000.0,
                p99_latency_ms: 1200.0,
                liquidity_depth_usd: 1_000_000.0,
                liquidity_volume_24h_usd: 100_000.0,
                liquidity_trend: "stable".to_string(),
                health_score: 95.0,
                last_updated: "2026-01-15T10:00:00Z".to_string(),
            },
            CorridorResponse {
                id: "USDC:GISSUER->EUR:GEURISSUER".to_string(),
                source_asset: "USDC".to_string(),
                destination_asset: "EUR".to_string(),
                success_rate: 99.0,
                total_attempts: 90,
                successful_payments: 89,
                failed_payments: 1,
                average_latency_ms: 420.0,
                median_latency_ms: 310.0,
                p95_latency_ms: 1050.0,
                p99_latency_ms: 1250.0,
                liquidity_depth_usd: 900_000.0,
                liquidity_volume_24h_usd: 90000.0,
                liquidity_trend: "stable".to_string(),
                health_score: 94.0,
                last_updated: "2026-01-15T10:00:00Z".to_string(),
            },
        ];

        let related = find_related_corridors(target, &corridors);
        assert!(related.is_some());
        let related_corridors =
            related.expect("related corridors should be Some after asserting is_some");
        assert!(related_corridors.len() >= 2); // At least target and one related
    }
}
