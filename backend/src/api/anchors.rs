use axum::{
    extract::{OriginalUri, Path, Query, State},
    http::HeaderMap,
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

// use anyhow::Context;

use crate::broadcast::broadcast_anchor_update;
use crate::cache::helpers::cached_query;
use crate::cache::keys;
use crate::cache::CacheManager;
use crate::database::Database;
use crate::error::{ApiError, ApiResult};
use crate::models::{
    AnchorDetailResponse, AnchorHealthScoreExplanation, AnchorSettlementStagesResponse,
    CreateAnchorRequest,
};
use crate::pagination::{Page, PaginatedResponse, PaginationParams};
use crate::rpc::circuit_breaker::rpc_circuit_breaker;
use crate::rpc::error::{with_retry, RetryConfig, RpcError};
use crate::rpc::StellarRpcClient;
use crate::services::price_feed::PriceFeedClient;
use crate::services::stellar_toml::TomlValidationReport;
use crate::state::AppState;
use tracing::warn;

#[derive(Debug, Serialize, Deserialize)]
pub struct AnchorMetrics {
    pub anchor_id: Uuid,
    pub total_payments: u64,
    pub successful_payments: u64,
    pub failed_payments: u64,
    pub total_volume: f64,
}

#[derive(Debug, Serialize)]
pub struct ListAnchorsResponse {
    pub anchors: Vec<crate::models::Anchor>,
    pub total: usize,
}

/// GET /api/analytics/muxed - Muxed account usage analytics
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MuxedAnalyticsQuery {
    #[serde(default = "default_muxed_limit")]
    #[param(example = 20, minimum = 1, maximum = 100)]
    pub limit: i64,
}

const fn default_muxed_limit() -> i64 {
    20
}

/// GET /api/anchors/:id - Get detailed anchor information
#[utoipa::path(
    get,
    path = "/api/anchors/{id}",
    params(
        ("id" = String, Path, description = "Anchor UUID")
    ),
    responses(
        (status = 200, description = "Anchor details retrieved successfully"),
        (status = 404, description = "Anchor not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Anchors"
)]
#[tracing::instrument(skip(app_state), fields(anchor_id = %id))]
pub async fn get_anchor(
    State(app_state): State<AppState>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AnchorDetailResponse>> {
    let anchor_detail = app_state.db.get_anchor_detail(id).await?.ok_or_else(|| {
        let mut details = HashMap::new();
        details.insert("anchor_id".to_string(), serde_json::json!(id.to_string()));
        ApiError::not_found_with_details(
            "ANCHOR_NOT_FOUND",
            format!("Anchor with id {id} not found"),
            details,
        )
    })?;

    Ok(Json(anchor_detail))
}

/// GET /api/anchors/account/:stellar_account - Get anchor by Stellar account (G- or M-address)
#[utoipa::path(
    get,
    path = "/api/anchors/account/{stellar_account}",
    params(
        ("stellar_account" = String, Path, description = "Anchor Stellar account address (G... or M...)")
    ),
    responses(
        (status = 200, description = "Anchor retrieved successfully"),
        (status = 404, description = "Anchor not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Anchors"
)]
#[tracing::instrument(skip(app_state), fields(stellar_account = %stellar_account))]
pub async fn get_anchor_by_account(
    State(app_state): State<AppState>,
    Path(stellar_account): Path<String>,
) -> ApiResult<Json<crate::models::Anchor>> {
    let account_lookup = stellar_account.trim();
    // If M-address, resolve to base account for anchor lookup (anchors are keyed by G-address)
    let lookup_key = if crate::muxed::is_muxed_address(account_lookup) {
        crate::muxed::parse_muxed_address(account_lookup)
            .and_then(|i| i.base_account)
            .unwrap_or_else(|| account_lookup.to_string())
    } else {
        account_lookup.to_string()
    };
    let anchor = app_state
        .db
        .get_anchor_by_stellar_account(&lookup_key)
        .await?
        .ok_or_else(|| {
            let mut details = HashMap::new();
            details.insert(
                "stellar_account".to_string(),
                serde_json::json!(account_lookup),
            );
            ApiError::not_found_with_details(
                "ANCHOR_NOT_FOUND",
                format!("Anchor with stellar account {account_lookup} not found"),
                details,
            )
        })?;

    Ok(Json(anchor))
}

#[utoipa::path(
    get,
    path = "/api/analytics/muxed",
    params(MuxedAnalyticsQuery),
    responses(
        (status = 200, description = "Muxed account analytics retrieved successfully"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Anchors"
)]
#[tracing::instrument(skip(app_state), fields(limit = params.limit))]
pub async fn get_muxed_analytics(
    State(app_state): State<AppState>,
    Query(params): Query<MuxedAnalyticsQuery>,
) -> ApiResult<Json<crate::models::MuxedAccountAnalytics>> {
    let limit = params.limit.clamp(1, 100);
    let analytics = app_state.db.get_muxed_analytics(limit).await?;
    Ok(Json(analytics))
}

/// POST /api/anchors - Create a new anchor
#[utoipa::path(
    post,
    path = "/api/anchors",
    request_body = CreateAnchorRequest,
    responses(
        (status = 200, description = "Anchor created", body = crate::models::Anchor),
        (status = 400, description = "Validation error"),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 500, description = "Internal server error")
    ),
    security(("bearer_auth" = [])),
    tag = "Anchors"
)]
#[tracing::instrument(skip(app_state, req), fields(anchor_name = %req.name))]
pub async fn create_anchor(
    State(app_state): State<AppState>,
    crate::validation::ValidatedJson(req): crate::validation::ValidatedJson<CreateAnchorRequest>,
) -> ApiResult<Json<crate::models::Anchor>> {
    // Business logic: stellar account must start with 'G'
    crate::validation::validate_stellar_account(&req.stellar_account)?;

    let anchor = app_state.db.create_anchor(req).await?;

    broadcast_anchor_update(&app_state.ws_state, &anchor);

    Ok(Json(anchor))
}

/// PUT /api/anchors/:id/metrics - Update anchor metrics
#[derive(Debug, Deserialize, ToSchema)]
#[schema(example = json!({
    "total_transactions": 1000,
    "successful_transactions": 980,
    "failed_transactions": 20,
    "avg_settlement_time_ms": 4200,
    "volume_usd": 125000.5
}))]
pub struct UpdateMetricsRequest {
    pub total_transactions: i64,
    pub successful_transactions: i64,
    pub failed_transactions: i64,
    pub avg_settlement_time_ms: Option<i32>,
    pub volume_usd: Option<f64>,
}

#[utoipa::path(
    put,
    path = "/api/anchors/{id}/metrics",
    params(("id" = String, Path, description = "Anchor UUID")),
    request_body = UpdateMetricsRequest,
    responses(
        (status = 200, description = "Anchor metrics updated", body = crate::models::Anchor),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 404, description = "Anchor not found"),
        (status = 500, description = "Internal server error")
    ),
    security(("bearer_auth" = [])),
    tag = "Anchors"
)]
#[tracing::instrument(skip(app_state, req), fields(anchor_id = %id))]
pub async fn update_anchor_metrics(
    State(app_state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateMetricsRequest>,
) -> ApiResult<Json<crate::models::Anchor>> {
    // Reject impossible counters: negative values or more successes+failures
    // than transactions produce success/failure rates outside 0..=100% and a
    // reliability score that is persisted and broadcast to every client.
    if req.total_transactions < 0
        || req.successful_transactions < 0
        || req.failed_transactions < 0
        || req
            .successful_transactions
            .checked_add(req.failed_transactions)
            .is_none_or(|sum| sum > req.total_transactions)
    {
        return Err(ApiError::bad_request(
            "INVALID_METRICS",
            "Transaction counts must be non-negative and successful + failed must not exceed total",
        ));
    }
    if req.avg_settlement_time_ms.is_some_and(|ms| ms < 0)
        || req.volume_usd.is_some_and(|v| !v.is_finite() || v < 0.0)
    {
        return Err(ApiError::bad_request(
            "INVALID_METRICS",
            "avg_settlement_time_ms and volume_usd must be non-negative",
        ));
    }

    // Verify anchor exists
    if app_state.db.get_anchor_by_id(id).await?.is_none() {
        let mut details = HashMap::new();
        details.insert("anchor_id".to_string(), serde_json::json!(id.to_string()));
        return Err(ApiError::not_found_with_details(
            "ANCHOR_NOT_FOUND",
            format!("Anchor with id {id} not found"),
            details,
        ));
    }

    let computed = crate::analytics::compute_anchor_metrics(
        req.total_transactions,
        req.successful_transactions,
        req.failed_transactions,
        req.avg_settlement_time_ms,
    );
    let anchor = app_state
        .db
        .update_anchor_metrics(crate::database::AnchorMetricsUpdate {
            anchor_id: id,
            total_transactions: req.total_transactions,
            successful_transactions: req.successful_transactions,
            failed_transactions: req.failed_transactions,
            avg_settlement_time_ms: req.avg_settlement_time_ms,
            volume_usd: req.volume_usd,
            reliability_score: computed.reliability_score,
            success_rate: computed.success_rate,
            failure_rate: computed.failure_rate,
            status: computed.status.as_str().to_string(),
        })
        .await?;

    // Broadcast the anchor update to WebSocket clients
    broadcast_anchor_update(&app_state.ws_state, &anchor);

    Ok(Json(anchor))
}

/// GET /api/anchors/:id/assets - Get assets for an anchor
#[utoipa::path(
    get,
    path = "/api/anchors/{id}/assets",
    params(("id" = String, Path, description = "Anchor UUID")),
    responses(
        (status = 200, description = "Assets issued by the anchor", body = Vec<crate::models::Asset>),
        (status = 404, description = "Anchor not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Anchors"
)]
#[tracing::instrument(skip(app_state), fields(anchor_id = %id))]
pub async fn get_anchor_assets(
    State(app_state): State<AppState>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<crate::models::Asset>>> {
    // Verify anchor exists
    if app_state.db.get_anchor_by_id(id).await?.is_none() {
        let mut details = HashMap::new();
        details.insert("anchor_id".to_string(), serde_json::json!(id.to_string()));
        return Err(ApiError::not_found_with_details(
            "ANCHOR_NOT_FOUND",
            format!("Anchor with id {id} not found"),
            details,
        ));
    }

    let assets = app_state.db.get_assets_by_anchor(id).await?;

    Ok(Json(assets))
}

/// POST /api/anchors/:id/assets - Add asset to anchor
#[derive(Debug, Deserialize, validator::Validate, ToSchema)]
#[schema(example = json!({
    "asset_code": "USDC",
    "asset_issuer": "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN"
}))]
pub struct CreateAssetRequest {
    #[validate(length(
        min = 1,
        max = 12,
        message = "Asset code must be between 1 and 12 characters"
    ))]
    pub asset_code: String,

    #[validate(length(
        min = 1,
        max = 56,
        message = "Asset issuer must be at most 56 characters"
    ))]
    pub asset_issuer: String,
}

#[utoipa::path(
    post,
    path = "/api/anchors/{id}/assets",
    params(("id" = String, Path, description = "Anchor UUID")),
    request_body = CreateAssetRequest,
    responses(
        (status = 200, description = "Asset added to anchor", body = crate::models::Asset),
        (status = 400, description = "Validation error"),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 404, description = "Anchor not found"),
        (status = 500, description = "Internal server error")
    ),
    security(("bearer_auth" = [])),
    tag = "Anchors"
)]
#[tracing::instrument(skip(app_state, req), fields(anchor_id = %id, asset_code = %req.asset_code))]
pub async fn create_anchor_asset(
    State(app_state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<CreateAssetRequest>,
) -> ApiResult<Json<crate::models::Asset>> {
    // Field validation
    crate::validation::validate_request(&req)?;

    // Verify anchor exists
    if app_state.db.get_anchor_by_id(id).await?.is_none() {
        let mut details = HashMap::new();
        details.insert("anchor_id".to_string(), serde_json::json!(id.to_string()));
        return Err(ApiError::not_found_with_details(
            "ANCHOR_NOT_FOUND",
            format!("Anchor with id {id} not found"),
            details,
        ));
    }

    let asset = app_state
        .db
        .create_asset(id, req.asset_code, req.asset_issuer)
        .await?;

    Ok(Json(asset))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListAnchorsQuery {
    /// Maximum number of results to return (default: 50, max: 200)
    #[param(example = 50)]
    pub limit: Option<i64>,
    /// Opaque cursor from `pagination.next_cursor` / `prev_cursor`
    pub cursor: Option<String>,
    /// Deprecated: pagination offset. Prefer `cursor`.
    #[param(example = 0)]
    pub offset: Option<i64>,
}

impl ListAnchorsQuery {
    fn page(&self) -> ApiResult<Page> {
        PaginationParams {
            limit: self.limit,
            cursor: self.cursor.clone(),
            offset: self.offset,
        }
        .resolve(50, 200)
    }
}

/// Anchor metrics derived from the anchor account's Horizon payment history
/// (issue #2995), behind the shared RPC circuit breaker.
pub async fn get_anchor_metrics_with_rpc(
    anchor_id: Uuid,
    stellar_account: &str,
    rpc_client: Arc<StellarRpcClient>,
) -> anyhow::Result<AnchorMetrics> {
    let circuit_breaker = rpc_circuit_breaker();
    let rpc = Arc::clone(&rpc_client);
    let account: Arc<str> = Arc::from(stellar_account);

    let metrics = with_retry(
        move || {
            let rpc = Arc::clone(&rpc);
            let account = Arc::clone(&account);
            async move { rpc.fetch_anchor_metrics(anchor_id, &account).await }
        },
        RetryConfig::default(),
        circuit_breaker,
    )
    .await
    .map_err(|e| match e {
        RpcError::CircuitBreakerOpen => {
            anyhow::anyhow!("Circuit breaker open - RPC service unavailable")
        }
        other => anyhow::anyhow!(other.to_string()),
    })?;

    Ok(metrics)
}

pub async fn get_anchor_metrics_with_fallback(
    anchor_id: Uuid,
    stellar_account: &str,
    rpc_client: Arc<StellarRpcClient>,
    cache: Arc<CacheManager>,
) -> anyhow::Result<AnchorMetrics> {
    match get_anchor_metrics_with_rpc(anchor_id, stellar_account, rpc_client).await {
        Ok(metrics) => Ok(metrics),
        Err(e) if e.to_string().contains("Circuit breaker open") => {
            warn!("Circuit breaker open, using cached data");
            cache
                .get::<AnchorMetrics>(&format!("anchor_metrics:{}", anchor_id))
                .await?
                .ok_or_else(|| anyhow::anyhow!("No cached data available"))
        }
        Err(e) => Err(e),
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, ToSchema)]
pub struct AnchorMetricsResponse {
    /// Unique identifier for the anchor
    #[schema(example = "550e8400-e29b-41d4-a716-446655440000")]
    pub id: String,
    /// Name of the anchor
    #[schema(example = "MoneyGram Access")]
    pub name: String,
    /// Stellar account address
    #[schema(example = "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN")]
    pub stellar_account: String,
    /// Reliability score (0-100)
    #[schema(example = 99.5)]
    pub reliability_score: f64,
    /// Number of assets supported
    #[schema(example = 5)]
    pub asset_coverage: usize,
    /// Failure rate percentage
    #[schema(example = 0.5)]
    pub failure_rate: f64,
    /// Total number of transactions
    #[schema(example = 10000)]
    pub total_transactions: i64,
    /// Number of successful transactions
    #[schema(example = 9950)]
    pub successful_transactions: i64,
    /// Number of failed transactions
    #[schema(example = 50)]
    pub failed_transactions: i64,
    /// Health status (green, yellow, red)
    #[schema(example = "green")]
    pub status: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, ToSchema)]
pub struct AnchorsResponse {
    /// List of anchors with their metrics
    pub anchors: Vec<AnchorMetricsResponse>,
    /// Total number of anchors
    #[schema(example = 25)]
    pub total: usize,
}

/// List all anchors with key metrics
///
/// Returns a paginated list of all anchors with their performance metrics.
/// Data is cached for improved performance.
///
/// **DATA SOURCE: RPC + Database**
/// - Anchor metadata (name, account) from database
/// - Transaction metrics calculated from RPC payment data
#[utoipa::path(
    get,
    path = "/api/anchors",
    params(ListAnchorsQuery),
    responses(
        (status = 200, description = "Paginated list of anchors (`PaginatedResponse<AnchorMetricsResponse>`)", body = PaginatedResponse<AnchorMetricsResponse>),
        (status = 400, description = "Invalid pagination cursor"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Anchors"
)]
#[tracing::instrument(skip(db, cache, rpc_client, _price_feed, params, headers, uri), fields(limit = ?params.limit, cursor = ?params.cursor))]
pub async fn get_anchors(
    State((db, cache, rpc_client, _price_feed)): State<(
        Arc<Database>,
        Arc<CacheManager>,
        Arc<StellarRpcClient>,
        Arc<PriceFeedClient>,
    )>,
    OriginalUri(uri): OriginalUri,
    Query(params): Query<ListAnchorsQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let page = params.page()?;
    let cache_key = keys::anchor_list(keys::active_network(), page.limit, page.offset);

    let response = cached_query(
        &cache,
        &cache_key,
        cache.config.get_ttl("anchor"),
        || async {
            // Get anchor metadata from database (names, accounts, etc.)
            let anchors: Vec<crate::models::Anchor> =
                db.list_anchors(page.limit, page.offset).await?;

            // Total count for pagination metadata (runs in parallel with list query)
            let total = db.count_anchors().await.unwrap_or(0);

            if anchors.is_empty() {
                return Ok(PaginatedResponse::from_page(
                    Vec::<AnchorMetricsResponse>::new(),
                    total,
                    page,
                ));
            }

            // OPTIMIZATION: Batch fetch all assets for these anchors (1 query instead of N)
            let anchor_ids: Vec<uuid::Uuid> = anchors
                .iter()
                .map(|a| uuid::Uuid::parse_str(&a.id).unwrap_or_else(|_| uuid::Uuid::nil()))
                .collect();

            let asset_map: HashMap<String, Vec<crate::models::Asset>> = db
                .get_assets_by_anchors(&anchor_ids)
                .await
                .unwrap_or_default();

            let circuit_breaker = rpc_circuit_breaker();
            let mut anchor_responses = Vec::new();

            // Process anchors with pre-fetched data
            for anchor in anchors {
                // Get pre-fetched assets (no additional query needed)
                let assets = asset_map.get(&anchor.id).cloned().unwrap_or_default();

                // **RPC DATA**: Fetch real-time payment data for this anchor with pagination
                // Wrapped in circuit breaker as requested in Issue #671
                let payments: Vec<crate::rpc::Payment> = with_retry(
                    || async {
                        rpc_client
                            .fetch_all_account_payments(&anchor.stellar_account, Some(500))
                            .await
                            .map_err(|e| RpcError::categorize(&e.to_string()))
                    },
                    RetryConfig::default(),
                    circuit_breaker.clone(),
                )
                .await
                .map_err(|e| anyhow::anyhow!(e.to_string()))
                .unwrap_or_else(|e| {
                    tracing::warn!(
                        "Failed to fetch payments for anchor {}: {}",
                        anchor.stellar_account,
                        e
                    );
                    vec![]
                });

                // Calculate metrics from RPC payment data
                let (total_transactions, successful_transactions, failed_transactions) =
                    if payments.is_empty() {
                        (
                            anchor.total_transactions,
                            anchor.successful_transactions,
                            anchor.failed_transactions,
                        )
                    } else {
                        let total = payments.len() as i64;
                        // In Stellar, if a payment appears in the ledger, it was successful
                        // Failed payments don't appear in the payment stream
                        let successful = total;
                        let failed = 0;
                        (total, successful, failed)
                    };

                let failure_rate = if total_transactions > 0 {
                    (failed_transactions as f64 / total_transactions as f64) * 100.0
                } else {
                    0.0
                };

                let reliability_score = if total_transactions > 0 {
                    (successful_transactions as f64 / total_transactions as f64) * 100.0
                } else {
                    anchor.reliability_score
                };

                let status = if reliability_score >= 99.0 {
                    "green".to_string()
                } else if reliability_score >= 95.0 {
                    "yellow".to_string()
                } else {
                    "red".to_string()
                };

                let anchor_response = AnchorMetricsResponse {
                    id: anchor.id.to_string(),
                    name: anchor.name,
                    stellar_account: anchor.stellar_account,
                    reliability_score,
                    asset_coverage: assets.len(),
                    failure_rate,
                    total_transactions,
                    successful_transactions,
                    failed_transactions,
                    status,
                };

                anchor_responses.push(anchor_response);
            }

            Ok(PaginatedResponse::from_page(anchor_responses, total, page))
        },
    )
    .await?;
    let response = response.with_links(&uri);

    let ttl = cache.config.get_ttl("anchor");
    let response = crate::http_cache::cached_json_response(&headers, &cache_key, &response, ttl)?;
    Ok(response)
}

/// GET /api/anchors/:id/score - Get transparent anchor health score explanation (#2816)
#[utoipa::path(
    get,
    path = "/api/anchors/{id}/score",
    params(
        ("id" = String, Path, description = "Anchor UUID")
    ),
    responses(
        (status = 200, description = "Transparent health score explanation", body = AnchorHealthScoreExplanation),
        (status = 404, description = "Anchor not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Anchors"
)]
pub async fn get_anchor_health_score(
    State(app_state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<crate::models::AnchorHealthScoreExplanation>> {
    let explanation = crate::services::anchor_monitor::AnchorMonitor::get_score_explanation_for_db(
        &app_state.db,
        &id,
    )
    .await
    .map_err(|e| ApiError::internal("ANCHOR_SCORE_FAILED", e.to_string()))?;

    Ok(Json(explanation))
}

/// GET /api/anchors/:id/settlement-stages - Get end-to-end settlement stage latencies (#2814)
#[utoipa::path(
    get,
    path = "/api/anchors/{id}/settlement-stages",
    params(
        ("id" = String, Path, description = "Anchor UUID")
    ),
    responses(
        (status = 200, description = "Stage latency statistics retrieved successfully", body = AnchorSettlementStagesResponse),
        (status = 404, description = "Anchor not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Anchors"
)]
pub async fn get_anchor_settlement_stages(
    State(app_state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<crate::models::AnchorSettlementStagesResponse>> {
    let stages = crate::services::anchor_monitor::AnchorMonitor::get_settlement_stages_for_db(
        &app_state.db,
        &id,
    )
    .await
    .map_err(|e| ApiError::internal("SETTLEMENT_STAGES_FAILED", e.to_string()))?;

    Ok(Json(stages))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ValidateTomlRequest {
    pub content: String,
}

/// POST /api/toml/validate - Validate raw stellar.toml text (#2818)
#[utoipa::path(
    post,
    path = "/api/toml/validate",
    request_body = ValidateTomlRequest,
    responses(
        (status = 200, description = "Validation report", body = TomlValidationReport)
    ),
    tag = "StellarToml"
)]
pub async fn validate_toml_content(
    Json(payload): Json<ValidateTomlRequest>,
) -> ApiResult<Json<crate::services::stellar_toml::TomlValidationReport>> {
    let report = crate::services::stellar_toml::validate_sep1_content(&payload.content);
    Ok(Json(report))
}

/// GET /api/toml/validate/{domain} - Fetch and validate stellar.toml for a domain (#2818)
#[utoipa::path(
    get,
    path = "/api/toml/validate/{domain}",
    params(
        ("domain" = String, Path, description = "Home domain of anchor/organization")
    ),
    responses(
        (status = 200, description = "Validation report", body = TomlValidationReport),
        (status = 500, description = "Validation or network error")
    ),
    tag = "StellarToml"
)]
pub async fn validate_toml_domain(
    Path(domain): Path<String>,
) -> ApiResult<Json<crate::services::stellar_toml::TomlValidationReport>> {
    let report = crate::services::stellar_toml::validate_domain_toml(&domain)
        .await
        .map_err(|e| ApiError::internal("TOML_VALIDATION_FAILED", e.to_string()))?;
    Ok(Json(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{CacheConfig, CacheManager};
    use crate::rpc::circuit_breaker::rpc_circuit_breaker;
    use crate::rpc::StellarRpcClient;

    const TEST_ACCOUNT: &str = "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN";

    #[tokio::test]
    async fn test_circuit_breaker_opens_on_failures() {
        let _guard = crate::lock_env_test();
        let rpc_client = Arc::new(StellarRpcClient::new_with_defaults(false));
        let anchor_id = Uuid::new_v4();

        let circuit_breaker = rpc_circuit_breaker();
        while matches!(
            circuit_breaker
                .call_sync(|| Err::<(), anyhow::Error>(anyhow::anyhow!("forced failure"))),
            Err(crate::rpc::CallError::Inner(_))
        ) {}

        for _ in 0..5 {
            let _ = get_anchor_metrics_with_rpc(anchor_id, TEST_ACCOUNT, rpc_client.clone()).await;
        }

        let result = get_anchor_metrics_with_rpc(anchor_id, TEST_ACCOUNT, rpc_client.clone()).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Circuit breaker open"));
    }

    #[tokio::test]
    async fn test_circuit_breaker_fallback() {
        let _guard = crate::lock_env_test();
        let rpc_client = Arc::new(StellarRpcClient::new_with_defaults(false));
        let cache = Arc::new(CacheManager::new_in_memory_for_tests(CacheConfig::default()));
        let anchor_id = Uuid::new_v4();

        // Pre-fill cache
        let metrics = AnchorMetrics {
            anchor_id,
            total_payments: 100,
            successful_payments: 95,
            failed_payments: 5,
            total_volume: 1000.0,
        };
        cache
            .set(&format!("anchor_metrics:{}", anchor_id), &metrics, 60)
            .await
            .unwrap();

        // Open the shared breaker with repeated failures.
        let circuit_breaker = rpc_circuit_breaker();
        while matches!(
            circuit_breaker
                .call_sync(|| Err::<(), anyhow::Error>(anyhow::anyhow!("forced failure"))),
            Err(crate::rpc::CallError::Inner(_))
        ) {}

        // The live path now fails fast instead of returning canned data...
        let live = get_anchor_metrics_with_rpc(anchor_id, TEST_ACCOUNT, rpc_client.clone()).await;
        assert!(live
            .unwrap_err()
            .to_string()
            .contains("Circuit breaker open"));

        // ...and the fallback serves the cached metrics.
        let result =
            get_anchor_metrics_with_fallback(anchor_id, TEST_ACCOUNT, rpc_client, cache).await;
        assert!(result.is_ok());
        let returned_metrics = result.unwrap();
        assert_eq!(returned_metrics.total_payments, 100);
    }

    #[test]
    fn test_cache_key_generation() {
        let key = keys::anchor_list(crate::network::StellarNetwork::Mainnet, 50, 0);
        assert_eq!(key, "mainnet:anchor:list:50:0");
    }

    #[test]
    fn test_anchor_metrics_response_creation() {
        let response = AnchorMetricsResponse {
            id: "123".to_string(),
            name: "Test Anchor".to_string(),
            stellar_account: "GA123".to_string(),
            reliability_score: 95.5,
            asset_coverage: 3,
            failure_rate: 5.0,
            total_transactions: 1000,
            successful_transactions: 950,
            failed_transactions: 50,
            status: "green".to_string(),
        };

        assert_eq!(response.name, "Test Anchor");
        assert_eq!(response.reliability_score, 95.5);
        assert_eq!(response.asset_coverage, 3);
    }
}
