//! Contract Events API Handlers
//!
//! Provides REST API endpoints for querying contract events,
//! verification status, and on-chain audit trails.

use crate::error::{ApiError, ApiResult};
use crate::pagination::PaginatedResponse;
use crate::services::event_indexer::{
    EventCursor, EventIndexer, EventOrderBy, EventQuery, VerificationSummary, resolve_page_limit,
};
use axum::{
    extract::{OriginalUri, Path, Query, State},
    response::Json,
    routing::get,
    Router,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::{error, info};

/// Response for verification summary endpoint
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct VerificationSummaryResponse {
    #[serde(rename = "latestEpoch")]
    pub latest_epoch: Option<u64>,
    #[serde(rename = "latestStatus")]
    pub latest_status: Option<String>,
    #[serde(rename = "latestHash")]
    pub latest_hash: Option<String>,
    #[serde(rename = "latestLedger")]
    pub latest_ledger: Option<u64>,
    #[serde(rename = "latestSubmitted")]
    pub latest_submitted: Option<String>,
    #[serde(rename = "auditTrail")]
    pub audit_trail: Vec<VerificationSummary>,
}

/// Query parameters for event listing
#[derive(Debug, Deserialize)]
pub struct EventListQuery {
    /// Maximum number of events to return; clamped to 1..=1000.
    pub limit: Option<i64>,
    /// Opaque cursor from a previous response's `pagination.next_cursor`.
    pub cursor: Option<String>,
    pub event_type: Option<String>,
    pub verification_status: Option<String>,
    /// Filter by one or more contract IDs (repeated query param, e.g. contract_ids=a&contract_ids=b)
    pub contract_ids: Option<Vec<String>>,
}

/// Handler for GET /api/analytics/verification-summary
#[utoipa::path(
    get,
    path = "/api/analytics/verification-summary",
    responses(
        (status = 200, description = "Verification summary retrieved", body = VerificationSummaryResponse),
        (status = 500, description = "Internal server error")
    ),
    tag = "Contract Events"
)]
pub async fn get_verification_summary(
    State(event_indexer): State<Arc<EventIndexer>>,
) -> ApiResult<Json<VerificationSummaryResponse>> {
    info!("Fetching verification summary");

    let summaries = event_indexer
        .get_verification_summary(10)
        .await
        .map_err(|e| {
            error!("Failed to get verification summary: {}", e);
            ApiError::internal(
                "VERIFICATION_SUMMARY_FAILED",
                "Failed to fetch verification summary",
            )
        })?;

    let latest = summaries.first();

    let response = VerificationSummaryResponse {
        latest_epoch: latest.map(|s| s.epoch),
        latest_status: latest.map(|s| s.verification_status.clone()),
        latest_hash: latest.and_then(|s| s.hash.clone()),
        latest_ledger: latest.map(|s| s.ledger),
        latest_submitted: latest.map(|s| s.created_at.to_rfc3339()),
        audit_trail: summaries,
    };

    Ok(Json(response))
}

/// Handler for GET /api/analytics/contract-events
///
/// Returns one bounded page of events plus an opaque `next_cursor` built from
/// the `(ledger, id)` of the last event in the page. Walking pages with that
/// cursor returns every event exactly once, without an offset scan.
#[utoipa::path(
    get,
    path = "/api/analytics/contract-events",
    params(
        ("limit" = Option<i64>, Query, description = "Maximum number of events to return (default 50, max 1000)"),
        ("cursor" = Option<String>, Query, description = "Opaque cursor from `pagination.next_cursor`; returns events after that position"),
        ("event_type" = Option<String>, Query, description = "Filter by event type"),
        ("verification_status" = Option<String>, Query, description = "Filter by verification status"),
        ("contract_ids" = Option<Vec<String>>, Query, description = "Filter by one or more contract IDs (repeated query param)")
    ),
    responses(
        (status = 200, description = "One cursor-paginated page of contract events (`PaginatedResponse<IndexedEvent>`; `total` and `offset` are null)"),
        (status = 400, description = "Invalid pagination cursor"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Contract Events"
)]
pub async fn list_contract_events(
    State(event_indexer): State<Arc<EventIndexer>>,
    OriginalUri(uri): OriginalUri,
    Query(params): Query<EventListQuery>,
) -> ApiResult<Json<PaginatedResponse<crate::services::event_indexer::IndexedEvent>>> {
    info!("Listing contract events with params: {:?}", params);

    // Validate the cursor at the boundary: malformed tokens get the standard
    // 400 error shape rather than reaching the query layer.
    let cursor = params
        .cursor
        .as_deref()
        .filter(|c| !c.is_empty())
        .map(EventCursor::decode)
        .transpose()
        .map_err(ApiError::from)?;

    let page_limit = resolve_page_limit(params.limit);

    let query = EventQuery {
        event_type: params.event_type,
        verification_status: params.verification_status,
        contract_ids: params.contract_ids.unwrap_or_default(),
        limit: Some(page_limit),
        cursor,
        order_by: Some(EventOrderBy::LedgerDesc),
        ..Default::default()
    };

    let (events, next_cursor) = event_indexer
        .query_events_with_cursor(query)
        .await
        .map_err(|e| {
            error!("Failed to query events: {}", e);
            ApiError::internal("QUERY_EVENTS_FAILED", "Failed to query events")
        })?;

    let next_cursor = next_cursor.map(|c| c.encode());
    Ok(Json(
        PaginatedResponse::from_tokens(events, page_limit, next_cursor, None).with_links(&uri),
    ))
}

/// Handler for GET /api/analytics/contract-events/:id
#[utoipa::path(
    get,
    path = "/api/analytics/contract-events/{id}",
    params(
        ("id" = String, Path, description = "Event ID")
    ),
    responses(
        (status = 200, description = "Contract event details", body = crate::services::event_indexer::IndexedEvent),
        (status = 404, description = "Event not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Contract Events"
)]
pub async fn get_contract_event(
    State(event_indexer): State<Arc<EventIndexer>>,
    Path(id): Path<String>,
) -> ApiResult<Json<crate::services::event_indexer::IndexedEvent>> {
    info!("Fetching contract event: {}", id);

    let event = event_indexer
        .get_event_by_id(&id)
        .await
        .map_err(|e| {
            error!("Failed to get event: {}", e);
            ApiError::internal("GET_EVENT_FAILED", "Failed to get event")
        })?
        .ok_or_else(|| ApiError::not_found("EVENT_NOT_FOUND", format!("Event not found: {id}")))?;

    Ok(Json(event))
}

/// Handler for GET /api/analytics/contract-events/epoch/:epoch
#[utoipa::path(
    get,
    path = "/api/analytics/contract-events/epoch/{epoch}",
    params(
        ("epoch" = u64, Path, description = "Epoch number")
    ),
    responses(
        (status = 200, description = "List of events for the epoch", body = Vec<crate::services::event_indexer::IndexedEvent>),
        (status = 500, description = "Internal server error")
    ),
    tag = "Contract Events"
)]
pub async fn get_events_for_epoch(
    State(event_indexer): State<Arc<EventIndexer>>,
    Path(epoch): Path<u64>,
) -> ApiResult<Json<Vec<crate::services::event_indexer::IndexedEvent>>> {
    info!("Fetching events for epoch: {}", epoch);

    let events = event_indexer
        .get_events_for_epoch(epoch)
        .await
        .map_err(|e| {
            error!("Failed to get events for epoch: {}", e);
            ApiError::internal("GET_EPOCH_EVENTS_FAILED", "Failed to get events for epoch")
        })?;

    Ok(Json(events))
}

/// Handler for GET /api/analytics/event-stats
#[utoipa::path(
    get,
    path = "/api/analytics/event-stats",
    responses(
        (status = 200, description = "Event statistics", body = crate::services::event_indexer::EventStats),
        (status = 500, description = "Internal server error")
    ),
    tag = "Contract Events"
)]
pub async fn get_event_stats(
    State(event_indexer): State<Arc<EventIndexer>>,
) -> ApiResult<Json<crate::services::event_indexer::EventStats>> {
    info!("Fetching event statistics");

    let stats = event_indexer.get_event_stats().await.map_err(|e| {
        error!("Failed to get event stats: {}", e);
        ApiError::internal("GET_EVENT_STATS_FAILED", "Failed to get event stats")
    })?;

    Ok(Json(stats))
}

/// Create router with all contract event endpoints
pub fn routes(event_indexer: Arc<EventIndexer>) -> Router {
    Router::new()
        .route(
            "/api/analytics/verification-summary",
            get(get_verification_summary),
        )
        .route("/api/analytics/contract-events", get(list_contract_events))
        .route(
            "/api/analytics/contract-events/{id}",
            get(get_contract_event),
        )
        .route(
            "/api/analytics/contract-events/epoch/{epoch}",
            get(get_events_for_epoch),
        )
        .route("/api/analytics/event-stats", get(get_event_stats))
        .with_state(event_indexer)
}
