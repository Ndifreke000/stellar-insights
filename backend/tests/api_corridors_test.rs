use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    middleware, Router,
};
use serde_json::Value;
use sqlx::SqlitePool;
use std::sync::Arc;
use tower::util::ServiceExt;

// Use correct handlers from the updated API
use payraider_backend::api::corridors::{
    get_corridor_detail, get_corridor_failures, list_corridors,
};
use payraider_backend::cache::{CacheConfig, CacheManager};
use payraider_backend::database::Database;
use payraider_backend::request_id::request_id_middleware;
use payraider_backend::rpc::StellarRpcClient;
use payraider_backend::services::price_feed::{
    default_asset_mapping, PriceFeedClient, PriceFeedConfig,
};

async fn setup_test_db() -> SqlitePool {
    SqlitePool::connect(":memory:").await.unwrap()
}

async fn create_test_router(db: Arc<Database>) -> Router {
    let cache = Arc::new(CacheManager::new_in_memory_for_tests(CacheConfig::default()));
    let rpc_client = Arc::new(StellarRpcClient::new_with_defaults(true));
    let price_feed = Arc::new(PriceFeedClient::new(
        PriceFeedConfig::default(),
        default_asset_mapping(),
    ));

    let state = (db, cache, rpc_client, price_feed);

    Router::new()
        .route("/api/corridors", axum::routing::get(list_corridors))
        .route(
            "/api/corridors/{corridor_key}",
            axum::routing::get(get_corridor_detail),
        )
        .route(
            "/api/corridors/{corridor_key}/failures",
            axum::routing::get(get_corridor_failures),
        )
        .with_state(state)
        .layer(middleware::from_fn(request_id_middleware))
}

#[tokio::test]
async fn test_list_corridors_success() {
    let pool = setup_test_db().await;
    let db = Arc::new(Database::new(pool));

    let app = create_test_router(db).await;

    let request = Request::builder()
        .uri("/api/corridors")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();

    assert!(json["data"].is_array());
    let corridors = json["data"].as_array().unwrap();
    assert!(!corridors.is_empty());
    assert!(corridors[0].get("id").is_some());
}

#[tokio::test]
async fn test_get_corridor_detail_success() {
    let pool = setup_test_db().await;
    let db = Arc::new(Database::new(pool));

    let app = create_test_router(db).await;

    // This corridor exists in the mock Stellar RPC payment stream.
    let corridor_key = "XLM%3Anative-%3EXLM%3Anative";
    let request = Request::builder()
        .uri(format!("/api/corridors/{corridor_key}"))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["corridor"]["id"], "XLM:native->XLM:native");
}

#[tokio::test]
async fn test_get_corridor_detail_not_found() {
    let pool = setup_test_db().await;
    let db = Arc::new(Database::new(pool));

    let app = create_test_router(db).await;

    // Use URL encoded corridor key
    let corridor_key = "NONEXISTENT%3Aissuer-%3EFAKE%3Aissuer";
    let request = Request::builder()
        .uri(format!("/api/corridors/{corridor_key}"))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_get_corridor_detail_invalid_format() {
    let pool = setup_test_db().await;
    let db = Arc::new(Database::new(pool));
    let app = create_test_router(db).await;

    let invalid_key = "INVALID_FORMAT";
    let request = Request::builder()
        .uri(format!("/api/corridors/{invalid_key}"))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    // Handler should return BadRequest for invalid format
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_corridor_detail_returns_cache_headers() {
    let pool = setup_test_db().await;
    let db = Arc::new(Database::new(pool));
    let app = create_test_router(db).await;

    let corridor_key = "XLM%3Anative-%3EXLM%3Anative";
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/corridors/{corridor_key}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers().get(header::CACHE_CONTROL).is_some(),
        "Cache-Control header missing"
    );
    assert!(
        response.headers().get(header::ETAG).is_some(),
        "ETag header missing"
    );
    assert!(
        response.headers().get(header::LAST_MODIFIED).is_some(),
        "Last-Modified header missing"
    );
}

#[tokio::test]
async fn test_corridor_detail_returns_304_on_if_none_match() {
    let pool = setup_test_db().await;
    let db = Arc::new(Database::new(pool));
    let app = create_test_router(db).await;

    let corridor_key = "XLM%3Anative-%3EXLM%3Anative";

    // First request — get the ETag
    let first = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/corridors/{corridor_key}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let etag = first
        .headers()
        .get(header::ETAG)
        .expect("ETag missing on first response")
        .to_str()
        .unwrap()
        .to_string();

    // Second request with If-None-Match — expect 304
    let second = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/corridors/{corridor_key}"))
                .header(header::IF_NONE_MATCH, &etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::NOT_MODIFIED);
}

async fn get_json(app: &Router, uri: &str) -> Value {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&body).unwrap()
}

/// The detail endpoint used to report every corridor at 100% because it
/// ignored failed payments, and it invented latency figures.
#[tokio::test]
async fn corridor_detail_counts_failed_payments() {
    let db = Arc::new(Database::new(setup_test_db().await));
    let app = create_test_router(db).await;

    let json = get_json(&app, "/api/corridors/XLM%3Anative-%3EXLM%3Anative").await;
    let corridor = &json["corridor"];

    let total = corridor["total_attempts"].as_i64().unwrap();
    let failed = corridor["failed_payments"].as_i64().unwrap();
    assert!(failed > 0, "mock mode fails every seventh payment");
    assert_eq!(
        corridor["successful_payments"].as_i64().unwrap() + failed,
        total
    );
    let expected = (total - failed) as f64 / total as f64 * 100.0;
    assert!((corridor["success_rate"].as_f64().unwrap() - expected).abs() < 1e-6);

    let history = json["historical_success_rate"].as_array().unwrap();
    assert!(history[0]["success_rate"].as_f64().unwrap() < 100.0);
    assert!(!json["historical_volume"].as_array().unwrap().is_empty());
    assert_eq!(corridor["average_latency_ms"], 0.0);
    assert!(json["latency_distribution"].as_array().unwrap().is_empty());
}

/// Failures are the failed payments of the stream, with the result code read
/// from their transaction. They used to be generated.
#[tokio::test]
async fn corridor_failures_come_from_the_payment_stream() {
    let db = Arc::new(Database::new(setup_test_db().await));
    let app = create_test_router(db).await;
    let key = "/api/corridors/XLM%3Anative-%3EXLM%3Anative/failures";

    let first = get_json(&app, &format!("{key}?limit=2")).await;
    let total = first["total"].as_u64().unwrap();
    assert!(total > 2);
    assert_eq!(first["total_pages"].as_u64().unwrap(), total.div_ceil(2));
    let items = first["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for item in items {
        let index: u32 = item["transaction_hash"]
            .as_str()
            .unwrap()
            .strip_prefix("txhash_")
            .expect("hash comes from the mock stream")
            .parse()
            .unwrap();
        assert_eq!(index % 7, 3, "mock mode fails every seventh payment");
        assert_eq!(item["result_code"], "op_too_few_offers");
        assert_eq!(item["category"], "path_not_found");
        assert!(item["amount"].as_f64().unwrap() > 0.0);
        assert_eq!(item["amount_asset"], "XLM");
    }

    let second = get_json(&app, &format!("{key}?limit=2&page=2")).await;
    assert_ne!(first["items"][0]["id"], second["items"][0]["id"]);

    // No failures seen is an empty list, not made-up rows.
    let none = get_json(
        &app,
        "/api/corridors/NONE%3Aissuer-%3EFAKE%3Aissuer/failures",
    )
    .await;
    assert_eq!(none["total"], 0);
    assert!(none["items"].as_array().unwrap().is_empty());
}
