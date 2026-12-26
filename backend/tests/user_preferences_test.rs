//! Integration tests for `GET/PUT /api/users/me/preferences` behind the real
//! auth middleware, on the real migrations.

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    middleware, Router,
};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use std::sync::Arc;
use tower::util::ServiceExt;

use payraider_backend::auth::Claims;
use payraider_backend::auth_middleware::{auth_middleware, JwtSecret, TokenRevocationStore};

const SECRET: &str = "test-secret-value-at-least-32-characters";

async fn app() -> Router {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    payraider_backend::api::user_preferences::routes(pool.clone())
        .layer(middleware::from_fn(auth_middleware))
        .layer(axum::Extension(JwtSecret(Arc::new(key_ring()))))
        .layer(axum::Extension(TokenRevocationStore(Arc::new(pool))))
}

fn token(user: &str) -> String {
    let now = chrono::Utc::now().timestamp();
    let claims = Claims {
        sub: user.into(),
        username: user.into(),
        exp: now + 600,
        iat: now,
        token_type: "access".into(),
        jti: None,
        session_id: None,
        sid: None,
        is_admin: false,
    };
    key_ring().encode(&claims).unwrap()
}

fn key_ring() -> payraider_backend::auth::key_ring::KeyRing {
    payraider_backend::auth::key_ring::KeyRing::new(
        payraider_backend::auth::key_ring::DEFAULT_KID,
        SECRET,
    )
    .unwrap()
}

async fn call(
    app: &Router,
    method: &str,
    user: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri("/users/me/preferences");
    if let Some(u) = user {
        req = req.header(header::AUTHORIZATION, format!("Bearer {}", token(u)));
    }
    let req = match body {
        Some(b) => req
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(b.to_string()))
            .unwrap(),
        None => req.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn requires_a_token() {
    let app = app().await;
    assert_eq!(
        call(&app, "GET", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "PUT", None, Some(json!({}))).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn defaults_then_round_trip_per_user() {
    let app = app().await;
    let (status, body) = call(&app, "GET", Some("alice"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["dashboard_layout"], json!([]));
    assert!(body["updated_at"].is_null());

    let prefs = json!({
        "dashboard_layout": [
            { "id": "live-feed", "visible": false, "order": 2 },
            { "id": "volume", "visible": true, "order": 1 }
        ],
        "default_window": "30d",
        "favorite_corridors": ["USDC:GA->XLM:native"]
    });
    let (status, saved) = call(&app, "PUT", Some("alice"), Some(prefs)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    // Stored sorted by order.
    assert_eq!(saved["dashboard_layout"][0]["id"], "volume");
    assert!(saved["updated_at"].is_string());

    let (_, read) = call(&app, "GET", Some("alice"), None).await;
    assert_eq!(read["default_window"], "30d");
    assert_eq!(read["dashboard_layout"].as_array().unwrap().len(), 2);
    assert_eq!(read["favorite_corridors"][0], "USDC:GA->XLM:native");

    // Another user sees only their own (default) preferences.
    let (_, other) = call(&app, "GET", Some("bob"), None).await;
    assert_eq!(other["dashboard_layout"], json!([]));

    // PUT replaces the whole document.
    let (status, _) = call(
        &app,
        "PUT",
        Some("alice"),
        Some(json!({ "dashboard_layout": [] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, read) = call(&app, "GET", Some("alice"), None).await;
    assert!(read.get("default_window").is_none());
}

#[tokio::test]
async fn rejects_invalid_documents() {
    let app = app().await;
    let (status, body) = call(
        &app,
        "PUT",
        Some("alice"),
        Some(json!({ "dashboard_layout": [{ "id": "a b", "visible": true, "order": 0 }] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "INVALID_PREFERENCES");
    let (status, _) = call(
        &app,
        "PUT",
        Some("alice"),
        Some(json!({ "is_admin": true })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
