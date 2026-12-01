use crate::database::Database;
use crate::models::{ApiAnalyticsOverview, EndpointStat, StatusStat};
use axum::{extract::State, routing::get, Json, Router};
use std::sync::Arc;

/// GET /api/admin/analytics/overview - Get API analytics overview
#[utoipa::path(
    get,
    path = "/api/admin/analytics/overview",
    responses(
        (status = 200, description = "API analytics overview", body = ApiAnalyticsOverview),
        (status = 401, description = "Missing or invalid token"),
        (status = 403, description = "Not an admin"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Analytics"
)]
#[allow(clippy::cast_precision_loss)]
pub async fn get_analytics_overview(
    State(db): State<Arc<Database>>,
    // Platform-wide traffic (top endpoints, error rates) is operator data;
    // this route used to be mounted with no authentication at all.
    _admin: crate::auth_middleware::AdminUser,
) -> Json<ApiAnalyticsOverview> {
    // 1. Total Requests
    let total_requests: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM api_usage_stats")
        .fetch_one(db.pool())
        .await
        .unwrap_or(0);

    // 2. Avg Response Time
    let avg_response_time_ms: f64 =
        sqlx::query_scalar("SELECT AVG(response_time_ms) FROM api_usage_stats")
            .fetch_one(db.pool())
            .await
            .unwrap_or(0.0);

    // 3. Error Rate (4xx and 5xx)
    let error_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM api_usage_stats WHERE status_code >= 400")
            .fetch_one(db.pool())
            .await
            .unwrap_or(0);

    let error_rate = if total_requests > 0 {
        (error_count as f64 / total_requests as f64) * 100.0
    } else {
        0.0
    };

    // 4. Top Endpoints
    let top_endpoints = sqlx::query_as::<_, EndpointStat>(
        "SELECT endpoint, method, COUNT(*) as count, AVG(response_time_ms) as avg_response_time_ms
         FROM api_usage_stats
         GROUP BY endpoint, method
         ORDER BY count DESC
         LIMIT 10",
    )
    .fetch_all(db.pool())
    .await
    .unwrap_or_default();

    // 5. Status Distribution
    let status_distribution = sqlx::query_as::<_, StatusStat>(
        "SELECT status_code, COUNT(*) as count
         FROM api_usage_stats
         GROUP BY status_code
         ORDER BY count DESC",
    )
    .fetch_all(db.pool())
    .await
    .unwrap_or_default();

    Json(ApiAnalyticsOverview {
        total_requests,
        avg_response_time_ms,
        error_rate,
        top_endpoints,
        status_distribution,
    })
}

/// Default retention window for sampled request logs (in days).
pub const DEFAULT_LOG_RETENTION_DAYS: i64 = 30;

/// Prune sampled request logs older than the retention window. Returns the
/// number of rows removed. Safe to call periodically (e.g. from a cron task).
pub async fn prune_request_logs(db: &Database, retention_days: i64) -> Result<u64, sqlx::Error> {
    let days = retention_days.max(1);
    let result = sqlx::query(
        "DELETE FROM api_request_logs
         WHERE created_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)",
    )
    .bind(format!("-{days} days"))
    .execute(db.pool())
    .await?;

    Ok(result.rows_affected())
}

/// Routes relative to the API root (mounted under /api and /api/v1); must
/// sit behind `auth_middleware`.
pub fn routes(db: Arc<Database>) -> Router {
    Router::new()
        .route("/admin/analytics/overview", get(get_analytics_overview))
        .with_state(db)
}
