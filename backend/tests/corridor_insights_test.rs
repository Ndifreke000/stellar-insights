//! Integration tests for the corridor insight endpoints (trends, anomalies,
//! health score), run against the real migrations on an in-memory database.

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use chrono::{DateTime, Duration, DurationRound, Utc};
use serde_json::Value;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use std::sync::Arc;
use tower::util::ServiceExt;

use payraider_backend::cache::{CacheConfig, CacheManager};
use payraider_backend::database::Database;
use payraider_backend::ingestion::DataIngestionService;
use payraider_backend::rpc::StellarRpcClient;
use payraider_backend::state::AppState;
use payraider_backend::websocket::WsState;

const KEY: &str = "USDC:GAUSDC->XLM:native";
const KEY_PATH: &str = "USDC:GAUSDC-%3EXLM:native";

async fn app() -> (Router, SqlitePool) {
    if std::env::var("STELLAR_RPC_URL_MAINNET").is_err() {
        std::env::set_var("STELLAR_RPC_URL_MAINNET", "https://rpc.example.com");
    }
    if std::env::var("STELLAR_HORIZON_URL_MAINNET").is_err() {
        std::env::set_var("STELLAR_HORIZON_URL_MAINNET", "https://horizon.example.com");
    }
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let db = Arc::new(Database::new(pool.clone()));
    let cache = Arc::new(CacheManager::new_in_memory_for_tests(CacheConfig::default()));
    let rpc = Arc::new(StellarRpcClient::new_with_defaults(true));
    let ingestion = Arc::new(DataIngestionService::new(rpc.clone(), Arc::clone(&db)));
    let state = AppState::new(db, cache, Arc::new(WsState::new()), ingestion, rpc);
    (
        Router::new().nest(
            "/api",
            payraider_backend::api::corridor_insights::routes(state.clone())
                .merge(payraider_backend::api::corridor_report::routes(state)),
        ),
        pool,
    )
}

fn hour_ago(h: i64) -> DateTime<Utc> {
    Utc::now().duration_trunc(Duration::hours(1)).unwrap() - Duration::hours(h)
}

#[allow(clippy::too_many_arguments)]
async fn insert_hour(
    pool: &SqlitePool,
    key: &str,
    hour: DateTime<Utc>,
    total: i64,
    failed: i64,
    volume: f64,
    latency: Option<i64>,
    depth: f64,
) {
    sqlx::query(
        "INSERT INTO corridor_metrics_hourly (id, corridor_key, asset_a_code, asset_a_issuer,
            asset_b_code, asset_b_issuer, hour_bucket, total_transactions, successful_transactions,
            failed_transactions, success_rate, volume_usd, avg_settlement_latency_ms, liquidity_depth_usd)
         VALUES (?, ?, 'A', 'A', 'B', 'B', ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(key)
    .bind(hour.to_rfc3339())
    .bind(total)
    .bind(total - failed)
    .bind(failed)
    .bind(if total > 0 { (total - failed) as f64 / total as f64 * 100.0 } else { 0.0 })
    .bind(volume)
    .bind(latency)
    .bind(depth)
    .execute(pool)
    .await
    .unwrap();
}

/// 14 days of steady hourly data with a small deterministic wobble.
async fn seed_steady(pool: &SqlitePool, key: &str, hours: i64) {
    for h in 0..hours {
        let wobble = ((h * 7) % 5) as f64;
        insert_hour(
            pool,
            key,
            hour_ago(h),
            100,
            2 + (h % 2),
            1_000.0 + wobble * 20.0,
            Some(800 + (wobble as i64) * 10),
            250_000.0,
        )
        .await;
    }
}

async fn get(app: &Router, uri: &str) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = to_bytes(resp.into_body(), 4 << 20).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn trends_compare_current_and_previous_periods() {
    let (app, pool) = app().await;
    // Current 24h: 10 tx/hour, previous 24h: 5 tx/hour; one quiet hour gap.
    for h in 0..48 {
        if h == 3 {
            continue;
        }
        let (total, volume) = if h < 24 { (10, 200.0) } else { (5, 100.0) };
        insert_hour(
            &pool,
            KEY,
            hour_ago(h),
            total,
            1,
            volume,
            Some(1_000),
            5_000.0,
        )
        .await;
    }

    let (status, body) = get(
        &app,
        &format!("/api/corridors/{KEY_PATH}/trends?window=24h"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["corridor_key"], KEY);
    assert_eq!(body["window"], "24h");
    assert_eq!(body["bucket"], "hour");
    let series = body["series"].as_array().unwrap();
    assert_eq!(series.len(), 24);
    // Gap-filled bucket.
    assert_eq!(
        series
            .iter()
            .filter(|p| p["total_transactions"] == 0)
            .count(),
        1
    );
    assert_eq!(body["current"]["total_transactions"], 230);
    assert_eq!(body["previous"]["total_transactions"], 120);
    assert_eq!(body["current"]["success_rate"], 90.0);
    assert_eq!(body["previous"]["success_rate"], 80.0);
    assert_eq!(body["change"]["success_rate_pts"], 10.0);
    // 23 * 200 vs 24 * 100
    assert_eq!(body["change"]["volume_usd_pct"], 91.67);
}

#[tokio::test]
async fn trends_daily_buckets_and_validation() {
    let (app, pool) = app().await;
    seed_steady(&pool, KEY, 24 * 3).await;

    let (status, body) = get(
        &app,
        &format!("/api/corridors/{KEY_PATH}/trends?window=30d"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["bucket"], "day");
    assert!(body["series"].as_array().unwrap().len() >= 30);

    let (status, _) = get(&app, &format!("/api/corridors/{KEY_PATH}/trends?window=1y")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = get(
        &app,
        &format!("/api/corridors/{KEY_PATH}/trends?window=90d&bucket=hour"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = get(&app, "/api/corridors/not-a-key/trends").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = get(&app, "/api/corridors/EURC:GB-%3EXLM:native/trends").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "NO_CORRIDOR_DATA");
}

#[tokio::test]
async fn anomalies_flag_recent_failure_spike() {
    let (app, pool) = app().await;
    seed_steady(&pool, KEY, 24 * 7).await;
    // Replace the current hour with a failure spike.
    sqlx::query(
        "UPDATE corridor_metrics_hourly SET failed_transactions = 45, successful_transactions = 55
         WHERE corridor_key = ? AND hour_bucket = ?",
    )
    .bind(KEY)
    .bind(hour_ago(0).to_rfc3339())
    .execute(&pool)
    .await
    .unwrap();

    let (status, body) = get(&app, &format!("/api/corridors/{KEY_PATH}/anomalies")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["corridors_scanned"], 1);
    let anomalies = body["anomalies"].as_array().unwrap();
    assert_eq!(anomalies.len(), 1, "{anomalies:?}");
    assert_eq!(anomalies[0]["metric"], "failure_rate");
    assert_eq!(anomalies[0]["direction"], "spike");
    assert_eq!(anomalies[0]["severity"], "critical");
    assert_eq!(anomalies[0]["adverse"], true);
    assert_eq!(anomalies[0]["observed"], 45.0);

    // Cross-corridor feed: a steady second corridor contributes nothing.
    seed_steady(&pool, "EURC:GBEURC->XLM:native", 24 * 7).await;
    let (status, body) = get(&app, "/api/anomalies?adverse_only=true&min_severity=high").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["corridors_scanned"], 2);
    assert_eq!(body["anomalies"].as_array().unwrap().len(), 1);
    assert_eq!(body["anomalies"][0]["corridor_key"], KEY);

    for bad in [
        "/api/anomalies?threshold=1",
        "/api/anomalies?min_severity=low",
        &format!("/api/corridors/{KEY_PATH}/anomalies?detect_hours=0"),
        &format!("/api/corridors/{KEY_PATH}/anomalies?lookback=90d"),
    ] {
        assert_eq!(get(&app, bad).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn health_score_explains_degradation() {
    let (app, pool) = app().await;
    seed_steady(&pool, KEY, 24 * 7).await;

    let (status, healthy) = get(&app, &format!("/api/corridors/{KEY_PATH}/health-score")).await;
    assert_eq!(status, StatusCode::OK, "{healthy}");
    assert_eq!(healthy["window"], "7d");
    assert_eq!(healthy["components"].as_array().unwrap().len(), 5);
    assert!(healthy["penalties"].as_array().unwrap().is_empty());
    let healthy_score = healthy["score"].as_f64().unwrap();

    // A degraded corridor: 20% failures over the last day.
    let degraded = "EURC:GBEURC->XLM:native";
    seed_steady(&pool, degraded, 24 * 7).await;
    sqlx::query(
        "UPDATE corridor_metrics_hourly SET failed_transactions = 20, successful_transactions = 80
         WHERE corridor_key = ? AND hour_bucket >= ?",
    )
    .bind(degraded)
    .bind(hour_ago(23).to_rfc3339())
    .execute(&pool)
    .await
    .unwrap();
    let (status, body) = get(
        &app,
        "/api/corridors/EURC:GBEURC-%3EXLM:native/health-score?window=24h",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["score"].as_f64().unwrap() < healthy_score);
    assert_eq!(body["data_points"], 24);
    let success = body["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "success_rate")
        .unwrap();
    assert_eq!(success["value"], 80.0);
    assert_eq!(success["score"], 0.0);
    assert!(body["reasons"][0].as_str().unwrap().contains("80.00%"));

    let (status, _) = get(&app, "/api/corridors/GBP:GX-%3EXLM:native/health-score").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get(
        &app,
        &format!("/api/corridors/{KEY_PATH}/health-score?window=90d"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn report_downloads_as_json_and_csv() {
    let (app, pool) = app().await;
    seed_steady(&pool, KEY, 48).await;

    let resp = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/export/corridors/{KEY_PATH}/report?window=24h&format=csv"
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/csv"));
    assert_eq!(
        resp.headers()["content-disposition"],
        "attachment; filename=\"corridor-USDC-XLM-24h.csv\""
    );
    let body = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8(body.to_vec()).unwrap();
    assert_eq!(text.lines().count(), 25);
    assert!(text.lines().nth(1).unwrap().starts_with(KEY));

    let (status, json) = get(&app, &format!("/api/export/corridors/{KEY_PATH}/report")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["corridor_key"], KEY);
    assert_eq!(json["trends"]["window"], "7d");
    assert!(json["health"]["score"].is_number());

    let (status, json) = get(
        &app,
        &format!("/api/export/corridors/{KEY_PATH}/report?window=90d"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(json["health"].is_null());

    assert_eq!(
        get(
            &app,
            &format!("/api/export/corridors/{KEY_PATH}/report?format=xml")
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&app, "/api/export/corridors/EURC:GB-%3EXLM:native/report")
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}
