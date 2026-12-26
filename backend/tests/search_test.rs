//! Integration tests for `GET /api/search`, run against the real migrations
//! on an in-memory database.

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use serde_json::Value;
use sqlx::sqlite::SqlitePoolOptions;
use std::sync::Arc;
use tower::util::ServiceExt;

use payraider_backend::cache::{CacheConfig, CacheManager};
use payraider_backend::database::Database;
use payraider_backend::ingestion::DataIngestionService;
use payraider_backend::rpc::StellarRpcClient;
use payraider_backend::state::AppState;
use payraider_backend::websocket::WsState;

async fn app() -> (Router, sqlx::SqlitePool) {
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

    sqlx::query(
        "INSERT INTO anchors (id, name, stellar_account, home_domain, reliability_score, status)
         VALUES ('a-zebra', 'Zebrapay', 'GZEBRA0000000000000000000000000000000000000000000000000001', 'zebrapay.example', 92.0, 'green'),
                ('a-quag', 'Quagga Zebrapay Labs', 'GQUAGGA000000000000000000000000000000000000000000000000001', NULL, 50.0, 'yellow')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO assets (id, anchor_id, asset_code, asset_issuer, num_holders)
         VALUES ('as-1', 'a-zebra', 'ZEBRA', 'GZEBRA0000000000000000000000000000000000000000000000000001', 1200)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let today = chrono::Utc::now().date_naive().to_string();
    sqlx::query(
        "INSERT INTO corridor_metrics (corridor_key, asset_a_code, asset_a_issuer, asset_b_code, asset_b_issuer, date, volume_usd)
         VALUES ('ZEBRA:GZEBRA->XLM:native', 'ZEBRA', 'GZEBRA', 'XLM', 'native', ?, 50000)",
    )
    .bind(&today)
    .execute(&pool)
    .await
    .unwrap();

    let db = Arc::new(Database::new(pool.clone()));
    let cache = Arc::new(CacheManager::new_in_memory_for_tests(CacheConfig::default()));
    let rpc = Arc::new(StellarRpcClient::new_with_defaults(true));
    let ingestion = Arc::new(DataIngestionService::new(rpc.clone(), Arc::clone(&db)));
    let state = AppState::new(db, cache, Arc::new(WsState::new()), ingestion, rpc);
    (
        Router::new().nest("/api", payraider_backend::api::search::routes(state)),
        pool,
    )
}

async fn get(app: &Router, uri: &str) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    if status.is_server_error() {
        eprintln!("{uri}: {}", String::from_utf8_lossy(&body));
    }
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn finds_anchors_assets_and_corridors() {
    let (app, _pool) = app().await;
    let (status, body) = get(&app, "/api/search?q=zebra").await;
    assert_eq!(status, StatusCode::OK);
    let results = body["results"].as_array().unwrap();
    let types: Vec<&str> = results
        .iter()
        .map(|r| r["type"].as_str().unwrap())
        .collect();
    assert!(types.contains(&"anchor"));
    assert!(types.contains(&"asset"));
    assert!(types.contains(&"corridor"));
    assert_eq!(body["counts"]["anchor"], 2);
    assert_eq!(body["counts"]["asset"], 1);
    assert_eq!(body["counts"]["corridor"], 1);

    // Exact code matches (the asset and the corridor) outrank the anchors,
    // which only match by prefix or substring.
    let asset = results.iter().find(|r| r["type"] == "asset").unwrap();
    assert_eq!(asset["title"], "ZEBRA");
    assert_eq!(asset["matched_field"], "code");
    assert_ne!(results[0]["type"], "anchor");
    assert!(results
        .iter()
        .filter(|r| r["type"] == "anchor")
        .all(|r| r["score"].as_f64() < asset["score"].as_f64()));

    // Prefix match on the anchor name beats a mid-string match.
    let anchors: Vec<&Value> = results.iter().filter(|r| r["type"] == "anchor").collect();
    assert_eq!(anchors[0]["title"], "Zebrapay");
    assert!(anchors[0]["score"].as_f64() > anchors[1]["score"].as_f64());

    let corridor = results.iter().find(|r| r["type"] == "corridor").unwrap();
    assert_eq!(corridor["id"], "ZEBRA:GZEBRA->XLM:native");
    assert_eq!(corridor["title"], "ZEBRA → XLM");
}

#[tokio::test]
async fn filters_by_type_and_domain() {
    let (app, _pool) = app().await;
    let (status, body) = get(&app, "/api/search?q=zebrapay.example&types=anchor").await;
    assert_eq!(status, StatusCode::OK);
    let results = body["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["matched_field"], "home_domain");
    assert_eq!(body["counts"]["asset"], 0);
}

#[tokio::test]
async fn like_wildcards_are_literal() {
    let (app, _pool) = app().await;
    let (status, body) = get(&app, "/api/search?q=%25%25").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["results"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn rejects_bad_input() {
    let (app, _pool) = app().await;
    assert_eq!(
        get(&app, "/api/search?q=z").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&app, "/api/search?q=zebra&types=wallet").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(get(&app, "/api/search").await.0, StatusCode::BAD_REQUEST);
}
