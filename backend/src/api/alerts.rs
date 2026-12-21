//! Alert rule / history API handlers.
//!
//! #1868 N+1 audit: list/create/update/delete handlers issue one DB call each.
//! No loops over related entities with per-iteration queries.

use crate::models::alerts::{AlertHistory, AlertRule};
use axum::{
    extract::{ws::WebSocket, Path, State, WebSocketUpgrade},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use std::sync::Arc;

use crate::{
    alerts::AlertManager,
    auth_middleware::AuthUser,
    error::{ApiError, ApiResult},
    models::alerts::{CreateAlertRuleRequest, SnoozeAlertRequest, UpdateAlertRuleRequest},
    state::AppState,
    validation::ValidatedJson,
};

// Route configuration
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/rules", get(list_rules).post(create_rule))
        .route("/rules/{id}", put(update_rule).delete(delete_rule))
        .route("/history", get(list_history))
        .route("/history/{id}/read", post(mark_history_read))
        .route("/history/{id}/dismiss", post(dismiss_history))
        .route("/history/{id}/snooze", post(snooze_rule_from_history)) // snoozes the underlying rule
}

// Rule Handlers

/// Reject rules the engine could never evaluate (unknown metric or
/// condition, non-finite threshold, malformed corridor key). Free-form values
/// used to be stored and then silently never fire.
fn validate_rule_fields(
    corridor_id: Option<&str>,
    metric_type: Option<&str>,
    condition: Option<&str>,
    threshold: Option<f64>,
) -> ApiResult<()> {
    use crate::services::alert_rule_engine::{
        canonical_metric, SUPPORTED_CONDITIONS, SUPPORTED_METRICS,
    };
    if let Some(m) = metric_type {
        if canonical_metric(m).is_none() {
            return Err(crate::error::ApiError::bad_request(
                "INVALID_METRIC",
                format!(
                    "metric_type must be one of {}",
                    SUPPORTED_METRICS.join(", ")
                ),
            ));
        }
    }
    if let Some(c) = condition {
        if !SUPPORTED_CONDITIONS.contains(&c) {
            return Err(crate::error::ApiError::bad_request(
                "INVALID_CONDITION",
                format!(
                    "condition must be one of {}",
                    SUPPORTED_CONDITIONS.join(", ")
                ),
            ));
        }
    }
    if threshold.is_some_and(|t| !t.is_finite()) {
        return Err(crate::error::ApiError::bad_request(
            "INVALID_THRESHOLD",
            "threshold must be a finite number",
        ));
    }
    if let Some(key) = corridor_id.filter(|k| !k.is_empty()) {
        crate::services::corridor_series::validate_corridor_key(key)
            .map_err(|m| crate::error::ApiError::bad_request("INVALID_CORRIDOR_FORMAT", m))?;
    }
    Ok(())
}

/// GET /api/alerts/rules - List all alert rules for the authenticated user
#[utoipa::path(
    get,
    path = "/api/alerts/rules",
    responses(
        (status = 200, description = "List of alert rules", body = Vec<AlertRule>),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Alerts"
)]
async fn list_rules(
    State(state): State<AppState>,
    auth_user: AuthUser,
) -> ApiResult<impl IntoResponse> {
    let rules = state
        .db
        .get_alert_rules_for_user(&auth_user.user_id)
        .await?;
    Ok(Json(rules))
}

/// POST /api/alerts/rules - Create a new alert rule
#[utoipa::path(
    post,
    path = "/api/alerts/rules",
    request_body = CreateAlertRuleRequest,
    responses(
        (status = 201, description = "Alert rule created", body = AlertRule),
        (status = 400, description = "Invalid request"),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Alerts"
)]
async fn create_rule(
    State(state): State<AppState>,
    auth_user: AuthUser,
    ValidatedJson(payload): ValidatedJson<CreateAlertRuleRequest>,
) -> ApiResult<impl IntoResponse> {
    validate_rule_fields(
        payload.corridor_id.as_deref(),
        Some(&payload.metric_type),
        Some(&payload.condition),
        Some(payload.threshold),
    )?;
    let rule = state
        .db
        .create_alert_rule(&auth_user.user_id, payload)
        .await?;
    Ok((StatusCode::CREATED, Json(rule)))
}

/// PUT /api/alerts/rules/{id} - Update an existing alert rule
#[utoipa::path(
    put,
    path = "/api/alerts/rules/{id}",
    params(
        ("id" = String, Path, description = "Alert rule ID")
    ),
    request_body = UpdateAlertRuleRequest,
    responses(
        (status = 200, description = "Alert rule updated", body = AlertRule),
        (status = 400, description = "Invalid request"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Alert rule not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Alerts"
)]
async fn update_rule(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(id): Path<String>,
    ValidatedJson(payload): ValidatedJson<UpdateAlertRuleRequest>,
) -> ApiResult<impl IntoResponse> {
    validate_rule_fields(
        payload.corridor_id.as_deref(),
        payload.metric_type.as_deref(),
        payload.condition.as_deref(),
        payload.threshold,
    )?;
    let rule = state
        .db
        .update_alert_rule(&id, &auth_user.user_id, payload)
        .await?;
    Ok(Json(rule))
}

/// DELETE /api/alerts/rules/{id} - Delete an alert rule
#[utoipa::path(
    delete,
    path = "/api/alerts/rules/{id}",
    params(
        ("id" = String, Path, description = "Alert rule ID")
    ),
    responses(
        (status = 204, description = "Alert rule deleted"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Alert rule not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Alerts"
)]
async fn delete_rule(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    state.db.delete_alert_rule(&id, &auth_user.user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// History Handlers

/// GET /api/alerts/history - List alert history for the authenticated user
#[utoipa::path(
    get,
    path = "/api/alerts/history",
    responses(
        (status = 200, description = "List of alert history entries", body = Vec<AlertHistory>),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Alerts"
)]
async fn list_history(
    State(state): State<AppState>,
    auth_user: AuthUser,
) -> ApiResult<impl IntoResponse> {
    // default limit
    let history = state
        .db
        .get_alert_history_for_user(&auth_user.user_id, 100)
        .await?;
    Ok(Json(history))
}

/// POST /api/alerts/history/{id}/read - Mark an alert history entry as read
#[utoipa::path(
    post,
    path = "/api/alerts/history/{id}/read",
    params(
        ("id" = String, Path, description = "Alert history ID")
    ),
    responses(
        (status = 200, description = "Alert history marked as read"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Alert history not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Alerts"
)]
async fn mark_history_read(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    state
        .db
        .mark_alert_history_read(&id, &auth_user.user_id)
        .await?;
    Ok(StatusCode::OK)
}

/// POST /api/alerts/history/{id}/dismiss - Dismiss an alert history entry
#[utoipa::path(
    post,
    path = "/api/alerts/history/{id}/dismiss",
    params(
        ("id" = String, Path, description = "Alert history ID")
    ),
    responses(
        (status = 200, description = "Alert history dismissed"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Alert history not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Alerts"
)]
async fn dismiss_history(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    state
        .db
        .dismiss_alert_history(&id, &auth_user.user_id)
        .await?;
    Ok(StatusCode::OK)
}

/// POST /api/alerts/history/{id}/snooze - Snooze the underlying rule from an alert history entry
#[utoipa::path(
    post,
    path = "/api/alerts/history/{id}/snooze",
    params(
        ("id" = String, Path, description = "Alert history ID")
    ),
    request_body = SnoozeAlertRequest,
    responses(
        (status = 200, description = "Rule snoozed", body = AlertRule),
        (status = 400, description = "Invalid request"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Alert history not found"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Alerts"
)]
async fn snooze_rule_from_history(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(id): Path<String>,
    Json(payload): Json<SnoozeAlertRequest>,
) -> ApiResult<impl IntoResponse> {
    // Reject snooze times in the past
    if payload.snoozed_until <= chrono::Utc::now() {
        return Err(ApiError::bad_request(
            "INVALID_SNOOZE_TIME",
            "snoozed_until must be a future timestamp",
        ));
    }
    // Id passed here is the rule's ID since we are snoozing the rule
    let rule = state
        .db
        .snooze_alert_rule(&id, &auth_user.user_id, payload)
        .await?;
    Ok(Json(rule))
}
// WebSocket Handler for real-time alerts

pub fn alert_websocket_handler(
    ws: WebSocketUpgrade,
    State(alert_manager): State<Arc<AlertManager>>,
) -> Response {
    ws.on_upgrade(|socket| handle_alert_socket(socket, alert_manager))
}

async fn handle_alert_socket(socket: WebSocket, alert_manager: Arc<AlertManager>) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = alert_manager.subscribe();

    let mut send_task = tokio::spawn(async move {
        while let Ok(alert) = rx.recv().await {
            if let Ok(msg) = serde_json::to_string(&alert) {
                if sender
                    .send(axum::extract::ws::Message::Text(msg.into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    });

    let mut recv_task =
        tokio::spawn(async move { while let Some(Ok(_)) = receiver.next().await {} });

    tokio::select! {
        _ = &mut send_task => recv_task.abort(),
        _ = &mut recv_task => send_task.abort(),
    }
}
