use axum::{
    extract::{Path, Query, State},
    response::IntoResponse,
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use crate::api::corridors::ListCorridorsQuery;
use crate::broadcast::{broadcast_anchor_update, broadcast_corridor_update};
use crate::cache::CacheManager;
use crate::database::Database;
use crate::error::{ApiError, ApiResult};
use crate::models::corridor::Corridor;
use crate::models::{CreateAnchorRequest, CreateCorridorRequest};
use crate::rpc::StellarRpcClient;
use crate::state::AppState;

pub mod job_monitoring;
pub mod probes;

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DataFreshnessInfo {
    pub healthy: bool,
    pub lag_seconds: Option<i64>,
    pub max_lag_seconds: i64,
    pub last_ledger_close_time: Option<DateTime<Utc>>,
    pub message: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct HealthStatus {
    pub status: String,
    pub timestamp: DateTime<Utc>,
    pub version: String,
    pub uptime_seconds: u64,
    pub checks: HealthChecks,
    pub network: NetworkInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_freshness: Option<DataFreshnessInfo>,
    /// Ledger scan coverage gaps for this network (#2765).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ledger_coverage: Option<crate::services::event_indexer::LedgerGapSummary>,
    /// Age and source of the cached anchor registry (#2989).
    pub anchor_registry: AnchorRegistryHealth,
    pub client_info: Option<ClientInfo>,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AnchorRegistryHealth {
    pub source: String,
    pub entries: usize,
    pub loaded_at: DateTime<Utc>,
    pub age_seconds: u64,
}

impl AnchorRegistryHealth {
    pub fn current() -> Self {
        let registry = crate::services::anchor_registry::current();
        Self {
            source: registry.source().to_string(),
            entries: registry.len(),
            loaded_at: registry.loaded_at(),
            age_seconds: registry.age_seconds(),
        }
    }
}

#[derive(Serialize, Debug, Clone)]
pub struct NetworkInfo {
    pub network: String,
    pub display_name: String,
    pub is_primary: bool,
}

#[derive(Serialize, Debug, Clone)]
pub struct ClientInfo {
    pub client_type: String,
    pub client_version: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct HealthChecks {
    pub database: ComponentHealth,
    pub cache: ComponentHealth,
    pub rpc: ComponentHealth,
    /// Per-provider breakdown when multi-provider failover is configured (#2776).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rpc_providers: Vec<crate::rpc::provider_pool::ProviderStatus>,
}

#[derive(Serialize, Debug, Clone)]
pub struct ComponentHealth {
    pub healthy: bool,
    pub response_time_ms: Option<u64>,
    pub message: Option<String>,
}

#[derive(Serialize)]
pub struct ListCorridorsResponse {
    pub corridors: Vec<Corridor>,
    pub total: usize,
}

/// Check database health
async fn check_database(db: &Arc<Database>) -> ComponentHealth {
    let start = Instant::now();
    match sqlx::query("SELECT 1").fetch_one(db.pool()).await {
        Ok(_) => ComponentHealth {
            healthy: true,
            response_time_ms: Some(start.elapsed().as_millis() as u64),
            message: None,
        },
        Err(e) => ComponentHealth {
            healthy: false,
            response_time_ms: Some(start.elapsed().as_millis() as u64),
            message: Some(format!("Database connection failed: {}", e)),
        },
    }
}

/// Check cache health
async fn check_cache(cache: &Arc<CacheManager>) -> ComponentHealth {
    let start = Instant::now();
    match cache.ping().await {
        Ok(_) => ComponentHealth {
            healthy: true,
            response_time_ms: Some(start.elapsed().as_millis() as u64),
            message: None,
        },
        Err(e) => ComponentHealth {
            healthy: false,
            response_time_ms: Some(start.elapsed().as_millis() as u64),
            message: Some(format!("Cache connection failed: {}", e)),
        },
    }
}

/// Check RPC health
async fn check_rpc(rpc: &Arc<StellarRpcClient>) -> ComponentHealth {
    let start = Instant::now();
    match rpc.check_health().await {
        Ok(_) => ComponentHealth {
            healthy: true,
            response_time_ms: Some(start.elapsed().as_millis() as u64),
            message: None,
        },
        Err(e) => ComponentHealth {
            healthy: false,
            response_time_ms: Some(start.elapsed().as_millis() as u64),
            message: Some(format!("RPC connection failed: {}", e)),
        },
    }
}

/// Detailed health check endpoint with network and client context
pub async fn health_check(State(app_state): State<AppState>) -> Json<HealthStatus> {
    let db_health = check_database(&app_state.db).await;
    let cache_health = check_cache(&app_state.cache).await;
    let rpc_health = check_rpc(&app_state.rpc_client).await;

    let freshness_status =
        crate::health_check_enhanced::EnhancedHealthChecker::check_ingestion_lag_enhanced(
            &app_state.db,
            app_state.network_context.network,
            crate::health_check_enhanced::DEFAULT_MAX_INGESTION_LAG_SECONDS,
        )
        .await;

    // Ledger gaps degrade health: they mean real, unbackfilled data loss
    // rather than ledgers that simply had no events (#2765).
    let ledger_coverage = crate::services::event_indexer::EventIndexer::for_network(
        app_state.db.clone(),
        app_state.network_context.network,
    )
    .coverage_gap_summary()
    .await
    .ok();
    let has_ledger_gaps = ledger_coverage.as_ref().is_some_and(|c| c.gap_count > 0);

    let is_high_lag = freshness_status
        .lag_seconds
        .map(|s| s > freshness_status.max_lag_seconds)
        .unwrap_or(false);

    let overall_status = if !db_health.healthy || !rpc_health.healthy {
        "unhealthy"
    } else if !cache_health.healthy || is_high_lag || has_ledger_gaps {
        "degraded"
    } else {
        "healthy"
    };

    let start_epoch = app_state.server_start_time.load(Ordering::Relaxed);
    let now_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let uptime_seconds = now_epoch.saturating_sub(start_epoch);

    let network_context = &app_state.network_context;
    let is_primary = network_context.network == app_state.multi_network_config.primary_network;

    let data_freshness = Some(DataFreshnessInfo {
        healthy: !is_high_lag,
        lag_seconds: freshness_status.lag_seconds,
        max_lag_seconds: freshness_status.max_lag_seconds,
        last_ledger_close_time: freshness_status.last_ledger_close_time,
        message: freshness_status.message,
    });

    Json(HealthStatus {
        status: overall_status.to_string(),
        timestamp: Utc::now(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        uptime_seconds,
        checks: HealthChecks {
            database: db_health,
            cache: cache_health,
            rpc: rpc_health,
            rpc_providers: crate::rpc::provider_pool::registered_statuses(),
        },
        network: NetworkInfo {
            network: network_context.network_id(),
            display_name: network_context.display_name().to_string(),
            is_primary,
        },
        data_freshness,
        ledger_coverage,
        anchor_registry: AnchorRegistryHealth::current(),
        client_info: None,
    })
}

/// PUT /api/anchors/:id/metrics - Update anchor metrics
#[derive(Debug, Deserialize)]
pub struct UpdateMetricsRequest {
    pub total_transactions: i64,
    pub successful_transactions: i64,
    pub failed_transactions: i64,
    pub avg_settlement_time_ms: Option<i32>,
    pub volume_usd: Option<f64>,
}

pub async fn update_anchor_metrics(
    State(app_state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateMetricsRequest>,
) -> ApiResult<Json<crate::models::Anchor>> {
    // Verify anchor exists
    if app_state.db.get_anchor_by_id(id).await?.is_none() {
        return Err(ApiError::not_found(
            "ANCHOR_NOT_FOUND",
            format!("Anchor with id {id} not found"),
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
pub async fn get_anchor_assets(
    State(app_state): State<AppState>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<crate::models::Asset>>> {
    // Verify anchor exists
    if app_state.db.get_anchor_by_id(id).await?.is_none() {
        return Err(ApiError::not_found(
            "ANCHOR_NOT_FOUND",
            format!("Anchor with id {id} not found"),
        ));
    }

    let assets = app_state.db.get_assets_by_anchor(id).await?;

    Ok(Json(assets))
}

/// POST /api/anchors/:id/assets - Add asset to anchor
#[derive(Debug, Deserialize)]
pub struct CreateAssetRequest {
    pub asset_code: String,
    pub asset_issuer: String,
}

pub async fn create_anchor_asset(
    State(app_state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<CreateAssetRequest>,
) -> ApiResult<Json<crate::models::Asset>> {
    // Verify anchor exists
    if app_state.db.get_anchor_by_id(id).await?.is_none() {
        return Err(ApiError::not_found(
            "ANCHOR_NOT_FOUND",
            format!("Anchor with id {id} not found"),
        ));
    }

    let asset = app_state
        .db
        .create_asset(id, req.asset_code, req.asset_issuer)
        .await?;

    Ok(Json(asset))
}

/// GET /api/anchors/:id - Get anchor by ID
pub async fn get_anchor(
    State(app_state): State<AppState>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<crate::models::Anchor>> {
    let anchor =
        app_state.db.get_anchor_by_id(id).await?.ok_or_else(|| {
            ApiError::not_found("ANCHOR_NOT_FOUND", format!("Anchor {id} not found"))
        })?;
    Ok(Json(anchor))
}

/// GET /api/anchors/account/:stellar_account - Get anchor by Stellar account
pub async fn get_anchor_by_account(
    State(app_state): State<AppState>,
    Path(stellar_account): Path<String>,
) -> ApiResult<Json<crate::models::Anchor>> {
    let anchor = app_state
        .db
        .get_anchor_by_stellar_account(&stellar_account)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "ANCHOR_NOT_FOUND",
                format!("Anchor for account {stellar_account} not found"),
            )
        })?;
    Ok(Json(anchor))
}

/// GET /metrics - Prometheus metrics endpoint (all registered metrics via global registry)
pub async fn get_prometheus_metrics() -> impl IntoResponse {
    crate::observability::metrics::metrics_handler()
}

#[cfg(test)]
fn render_pool_metrics_prometheus(metrics: &crate::database::PoolMetrics) -> String {
    format!(
        "# HELP payraider_db_pool_size Database pool size\n\
# TYPE payraider_db_pool_size gauge\n\
payraider_db_pool_size {}\n\
# HELP payraider_db_pool_idle Database pool idle connections\n\
# TYPE payraider_db_pool_idle gauge\n\
payraider_db_pool_idle {}\n\
# HELP payraider_db_pool_active Database pool active connections\n\
# TYPE payraider_db_pool_active gauge\n\
payraider_db_pool_active {}\n",
        metrics.size, metrics.idle, metrics.active
    )
}

/// GET /db/pool-metrics - Return current database pool metrics as JSON
pub async fn pool_metrics(State(state): State<AppState>) -> impl IntoResponse {
    let metrics = state.db.pool_metrics();
    crate::observability::metrics::set_pool_size(metrics.size as i64);
    crate::observability::metrics::set_pool_idle(metrics.idle as i64);
    crate::observability::metrics::set_pool_active(metrics.active as i64);
    Json(metrics)
}

/// GET /api/corridors - List all corridors
pub async fn list_corridors(
    State(app_state): State<AppState>,
    Query(params): Query<ListCorridorsQuery>,
) -> ApiResult<Json<ListCorridorsResponse>> {
    let page = crate::pagination::PaginationParams {
        limit: params.limit,
        cursor: params.cursor.clone(),
        offset: params.offset,
    }
    .resolve(50, 200)?;
    let corridors = app_state.db.list_corridors(page.limit, page.offset).await?;
    let total = corridors.len();
    Ok(Json(ListCorridorsResponse { corridors, total }))
}

/// POST /api/anchors - Create a new anchor
pub async fn create_anchor(
    State(app_state): State<AppState>,
    Json(req): Json<CreateAnchorRequest>,
) -> ApiResult<Json<crate::models::Anchor>> {
    let anchor = app_state.db.create_anchor(req).await?;
    Ok(Json(anchor))
}

/// POST /api/corridors - Create a new corridor
pub async fn create_corridor(
    State(app_state): State<AppState>,
    Json(req): Json<CreateCorridorRequest>,
) -> ApiResult<Json<Corridor>> {
    let corridor = app_state.db.create_corridor(req).await?;
    // Broadcast the new corridor to WebSocket clients
    broadcast_corridor_update(&app_state.ws_state, &corridor);
    Ok(Json(corridor))
}

/// Recently captured slow queries with EXPLAIN plans and per-operation aggregates
#[utoipa::path(
    get,
    path = "/api/v1/db/slow-queries",
    responses((status = 200, description = "Slow query report with EXPLAIN QUERY PLAN output")),
    tag = "Database"
)]
pub async fn slow_queries(State(state): State<AppState>) -> impl IntoResponse {
    Json(crate::observability::db_performance::slow_query_report(
        state.db.slow_query_threshold_ms(),
    ))
}

/// Index inventory plus missing-index candidates derived from slow query plans
#[utoipa::path(
    get,
    path = "/api/v1/db/index-report",
    responses(
        (status = 200, description = "Existing indexes, full table scans and index suggestions"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Database"
)]
pub async fn index_report(
    State(state): State<AppState>,
) -> crate::error::ApiResult<Json<crate::observability::db_performance::IndexReport>> {
    let report = crate::observability::db_performance::index_report(state.db.pool())
        .await
        .map_err(|e| {
            crate::error::ApiError::internal("DATABASE_ERROR", format!("Index report failed: {e}"))
        })?;
    Ok(Json(report))
}

pub async fn ingestion_status(
    State(app_state): State<AppState>,
) -> ApiResult<Json<crate::ingestion::IngestionStatus>> {
    let status = app_state.ingestion.get_ingestion_status().await?;
    Ok(Json(status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_pool_metrics_prometheus() {
        let metrics = crate::database::PoolMetrics::new(12, 3, 9);
        let rendered = render_pool_metrics_prometheus(&metrics);

        assert!(rendered.contains("payraider_db_pool_size 12"));
        assert!(rendered.contains("payraider_db_pool_idle 3"));
        assert!(rendered.contains("payraider_db_pool_active 9"));
        assert!(rendered.contains("# TYPE payraider_db_pool_size gauge"));
    }
}
