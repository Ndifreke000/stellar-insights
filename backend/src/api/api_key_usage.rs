//! Usage statistics for one API key, visible only to the wallet that owns it:
//! `GET /api/api-keys/{id}/usage?window=24h|7d|30d`.
//!
//! Reads `api_request_logs`, which `api_analytics_middleware` fills for every
//! request authenticated with an API key (the key id comes from the rate
//! limiter's verified lookup, never from a client header).

use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use utoipa::{IntoParams, ToSchema};

use crate::auth::Sep10User;
use crate::database::Database;

#[derive(Debug, Deserialize, IntoParams)]
pub struct UsageQuery {
    /// `24h`, `7d` (default) or `30d`.
    pub window: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct UsageByDay {
    /// `YYYY-MM-DD` (UTC).
    pub date: String,
    pub requests: i64,
    pub errors: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct UsageByRoute {
    pub method: String,
    pub route: String,
    pub requests: i64,
    pub errors: i64,
    pub avg_latency_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct UsageByStatus {
    pub status_code: i64,
    pub requests: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct RecentRequest {
    pub method: String,
    pub route: String,
    pub status_code: i64,
    pub latency_ms: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApiKeyUsageResponse {
    pub key_id: String,
    pub window: String,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub total_requests: i64,
    /// Responses with status >= 400.
    pub error_requests: i64,
    /// Percent of requests that errored (0 with no traffic).
    pub error_rate: f64,
    /// Responses with status 429 (rate limited).
    pub rate_limited_requests: i64,
    pub avg_latency_ms: Option<f64>,
    pub p95_latency_ms: Option<i64>,
    pub last_used_at: Option<String>,
    pub by_day: Vec<UsageByDay>,
    /// Ten busiest routes.
    pub top_routes: Vec<UsageByRoute>,
    pub status_codes: Vec<UsageByStatus>,
    /// Twenty most recent requests.
    pub recent: Vec<RecentRequest>,
}

fn window(value: Option<&str>) -> Option<(&'static str, Duration)> {
    match value.map(str::trim) {
        None | Some("" | "7d") => Some(("7d", Duration::days(7))),
        Some("24h") => Some(("24h", Duration::hours(24))),
        Some("30d") => Some(("30d", Duration::days(30))),
        _ => None,
    }
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// Compute usage for a key the caller is known to own.
pub async fn usage_for_key(
    pool: &sqlx::SqlitePool,
    key_id: &str,
    window_label: &str,
    span: Duration,
    now: DateTime<Utc>,
) -> Result<ApiKeyUsageResponse, sqlx::Error> {
    let from = now - span;
    // created_at is stored as `YYYY-MM-DDTHH:MM:SSZ`; compare in that format.
    let since = from.format("%Y-%m-%dT%H:%M:%SZ").to_string();

    let (total, errors, limited, avg): (i64, i64, i64, Option<f64>) = sqlx::query_as(
        "SELECT COUNT(*),
                COALESCE(SUM(CASE WHEN status_code >= 400 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status_code = 429 THEN 1 ELSE 0 END), 0),
                AVG(latency_ms)
         FROM api_request_logs WHERE api_key_id = ? AND created_at >= ?",
    )
    .bind(key_id)
    .bind(&since)
    .fetch_one(pool)
    .await?;

    // p95 by offset into the sorted latencies.
    let p95: Option<i64> = if total > 0 {
        let offset = ((total as f64) * 0.95).ceil() as i64 - 1;
        sqlx::query_scalar(
            "SELECT latency_ms FROM api_request_logs
             WHERE api_key_id = ? AND created_at >= ?
             ORDER BY latency_ms LIMIT 1 OFFSET ?",
        )
        .bind(key_id)
        .bind(&since)
        .bind(offset.max(0))
        .fetch_optional(pool)
        .await?
    } else {
        None
    };

    let by_day: Vec<UsageByDay> = sqlx::query_as(
        "SELECT substr(created_at, 1, 10) AS date, COUNT(*) AS requests,
                SUM(CASE WHEN status_code >= 400 THEN 1 ELSE 0 END) AS errors
         FROM api_request_logs WHERE api_key_id = ? AND created_at >= ?
         GROUP BY date ORDER BY date",
    )
    .bind(key_id)
    .bind(&since)
    .fetch_all(pool)
    .await?;

    let top_routes: Vec<UsageByRoute> = sqlx::query_as(
        "SELECT method, route, COUNT(*) AS requests,
                SUM(CASE WHEN status_code >= 400 THEN 1 ELSE 0 END) AS errors,
                ROUND(AVG(latency_ms), 2) AS avg_latency_ms
         FROM api_request_logs WHERE api_key_id = ? AND created_at >= ?
         GROUP BY method, route ORDER BY requests DESC, route LIMIT 10",
    )
    .bind(key_id)
    .bind(&since)
    .fetch_all(pool)
    .await?;

    let status_codes: Vec<UsageByStatus> = sqlx::query_as(
        "SELECT status_code, COUNT(*) AS requests
         FROM api_request_logs WHERE api_key_id = ? AND created_at >= ?
         GROUP BY status_code ORDER BY requests DESC",
    )
    .bind(key_id)
    .bind(&since)
    .fetch_all(pool)
    .await?;

    let recent: Vec<RecentRequest> = sqlx::query_as(
        "SELECT method, route, status_code, latency_ms, created_at
         FROM api_request_logs WHERE api_key_id = ?
         ORDER BY created_at DESC LIMIT 20",
    )
    .bind(key_id)
    .fetch_all(pool)
    .await?;

    let last_used_at: Option<String> =
        sqlx::query_scalar("SELECT last_used_at FROM api_keys WHERE id = ?")
            .bind(key_id)
            .fetch_optional(pool)
            .await?
            .flatten();

    Ok(ApiKeyUsageResponse {
        key_id: key_id.to_string(),
        window: window_label.to_string(),
        from,
        to: now,
        total_requests: total,
        error_requests: errors,
        error_rate: if total > 0 {
            (errors as f64 / total as f64 * 10_000.0).round() / 100.0
        } else {
            0.0
        },
        rate_limited_requests: limited,
        avg_latency_ms: avg.map(|a| (a * 100.0).round() / 100.0),
        p95_latency_ms: p95,
        last_used_at,
        by_day,
        top_routes,
        status_codes,
        recent,
    })
}

/// GET /api/api-keys/{id}/usage - Usage statistics for one of the caller's keys
#[utoipa::path(
    get,
    path = "/api/api-keys/{id}/usage",
    params(
        ("id" = String, Path, description = "API key ID"),
        UsageQuery
    ),
    responses(
        (status = 200, description = "Usage statistics", body = ApiKeyUsageResponse),
        (status = 400, description = "Invalid window"),
        (status = 401, description = "Missing or invalid SEP-10 session"),
        (status = 404, description = "No such key owned by the caller")
    ),
    tag = "API Keys"
)]
pub async fn get_api_key_usage(
    State(db): State<Arc<Database>>,
    user: Option<Extension<Sep10User>>,
    Path(id): Path<String>,
    Query(params): Query<UsageQuery>,
) -> Response {
    let Some(wallet) = user.map(|Extension(u)| u.account).filter(|a| !a.is_empty()) else {
        return error(
            StatusCode::UNAUTHORIZED,
            "A SEP-10 wallet session is required",
        );
    };
    let Some((label, span)) = window(params.window.as_deref()) else {
        return error(StatusCode::BAD_REQUEST, "window must be 24h, 7d or 30d");
    };
    // Ownership check: a key that exists but belongs to another wallet is
    // reported exactly like a missing one.
    let owned: Option<String> =
        match sqlx::query_scalar("SELECT id FROM api_keys WHERE id = ? AND wallet_address = ?")
            .bind(&id)
            .bind(&wallet)
            .fetch_optional(db.pool())
            .await
        {
            Ok(v) => v,
            Err(e) => {
                tracing::error!("api key usage lookup failed: {e}");
                return error(StatusCode::INTERNAL_SERVER_ERROR, "Failed to load usage");
            }
        };
    if owned.is_none() {
        return error(StatusCode::NOT_FOUND, "API key not found");
    }
    match usage_for_key(db.pool(), &id, label, span, Utc::now()).await {
        Ok(usage) => (StatusCode::OK, Json(usage)).into_response(),
        Err(e) => {
            tracing::error!("api key usage query failed: {e}");
            error(StatusCode::INTERNAL_SERVER_ERROR, "Failed to load usage")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn pool() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    async fn log(
        pool: &sqlx::SqlitePool,
        key: &str,
        route: &str,
        status: i64,
        latency: i64,
        at: DateTime<Utc>,
    ) {
        sqlx::query(
            "INSERT INTO api_request_logs (id, api_key_id, method, route, status_code, latency_ms, created_at)
             VALUES (?, ?, 'GET', ?, ?, ?, ?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(key)
        .bind(route)
        .bind(status)
        .bind(latency)
        .bind(at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn aggregates_requests_for_one_key() {
        let pool = pool().await;
        let now = Utc::now();
        for i in 0..18 {
            log(
                &pool,
                "k1",
                "/api/corridors",
                200,
                10 + i,
                now - Duration::minutes(i),
            )
            .await;
        }
        log(&pool, "k1", "/api/anchors", 429, 5, now).await;
        log(&pool, "k1", "/api/anchors", 500, 900, now).await;
        // Outside the window and another key: ignored.
        log(&pool, "k1", "/api/old", 200, 1, now - Duration::days(10)).await;
        log(&pool, "k2", "/api/corridors", 200, 1, now).await;

        let u = usage_for_key(&pool, "k1", "7d", Duration::days(7), now)
            .await
            .unwrap();
        assert_eq!(u.total_requests, 20);
        assert_eq!(u.error_requests, 2);
        assert_eq!(u.rate_limited_requests, 1);
        assert_eq!(u.error_rate, 10.0);
        assert_eq!(u.p95_latency_ms, Some(27));
        assert_eq!(u.top_routes[0].route, "/api/corridors");
        assert_eq!(u.top_routes[0].requests, 18);
        assert_eq!(u.status_codes[0].status_code, 200);
        assert_eq!(u.by_day.iter().map(|d| d.requests).sum::<i64>(), 20);
        assert_eq!(u.recent.len(), 20);
        assert!(u.recent.iter().all(|r| r.route != "/api/old"));
    }

    #[tokio::test]
    async fn empty_key_has_zero_usage() {
        let pool = pool().await;
        let u = usage_for_key(&pool, "none", "24h", Duration::hours(24), Utc::now())
            .await
            .unwrap();
        assert_eq!(u.total_requests, 0);
        assert_eq!(u.error_rate, 0.0);
        assert_eq!(u.p95_latency_ms, None);
        assert!(u.by_day.is_empty());
    }

    #[test]
    fn window_parsing() {
        assert_eq!(window(None).unwrap().0, "7d");
        assert_eq!(window(Some("24h")).unwrap().0, "24h");
        assert!(window(Some("1y")).is_none());
    }
}
