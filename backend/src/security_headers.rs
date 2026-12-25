//! Baseline HTTP security response headers for the API.
//!
//! Follows the OWASP Secure Headers Project / ASVS 5.0 V3 (web frontend
//! security) recommendations for JSON APIs. Headers are only added when a
//! handler has not already set them, so individual routes can override.
//!
//! - `Content-Security-Policy: default-src 'none'; frame-ancestors 'none'` is
//!   applied to non-HTML responses only, because the Swagger UI and GraphQL
//!   playground serve HTML pages that need their own scripts.
//! - `Strict-Transport-Security` is harmless over plain HTTP (browsers ignore
//!   it) and protects clients once TLS is terminated in front of the service.

use axum::{
    extract::Request,
    http::{header, HeaderName, HeaderValue},
    middleware::Next,
    response::Response,
};

const API_CSP: &str = "default-src 'none'; frame-ancestors 'none'";

const STATIC_HEADERS: &[(&str, &str)] = &[
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    (
        "strict-transport-security",
        "max-age=63072000; includeSubDomains",
    ),
    ("cross-origin-opener-policy", "same-origin"),
    ("x-permitted-cross-domain-policies", "none"),
    (
        "permissions-policy",
        "camera=(), microphone=(), geolocation=(), payment=(), usb=(), browsing-topics=()",
    ),
];

/// Axum middleware that adds the baseline security headers to every response.
pub async fn security_headers_middleware(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    apply_security_headers(&mut response);
    response
}

/// Adds the security headers to `response` without overwriting existing ones.
pub fn apply_security_headers(response: &mut Response) {
    let is_html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/html"));

    let headers = response.headers_mut();
    for (name, value) in STATIC_HEADERS {
        headers
            .entry(HeaderName::from_static(name))
            .or_insert_with(|| HeaderValue::from_static(value));
    }
    if !is_html {
        headers
            .entry(header::CONTENT_SECURITY_POLICY)
            .or_insert_with(|| HeaderValue::from_static(API_CSP));
    }
    // Do not advertise the server implementation.
    headers.remove(header::SERVER);
    headers.remove(HeaderName::from_static("x-powered-by"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, routing::get, Router};
    use tower::ServiceExt;

    fn app() -> Router {
        Router::new()
            .route(
                "/json",
                get(|| async { axum::Json(serde_json::json!({"ok": true})) }),
            )
            .route(
                "/html",
                get(|| async { axum::response::Html("<html></html>") }),
            )
            .route(
                "/override",
                get(|| async { ([("x-frame-options", "SAMEORIGIN")], "x") }),
            )
            .layer(axum::middleware::from_fn(security_headers_middleware))
    }

    async fn get_path(path: &str) -> Response {
        app()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn json_responses_get_all_headers_and_strict_csp() {
        let res = get_path("/json").await;
        let h = res.headers();
        assert_eq!(h["x-content-type-options"], "nosniff");
        assert_eq!(h["x-frame-options"], "DENY");
        assert_eq!(h["referrer-policy"], "no-referrer");
        assert!(h.contains_key("strict-transport-security"));
        assert_eq!(h["content-security-policy"], API_CSP);
    }

    #[tokio::test]
    async fn html_responses_skip_api_csp() {
        let res = get_path("/html").await;
        assert!(!res.headers().contains_key("content-security-policy"));
        assert_eq!(res.headers()["x-content-type-options"], "nosniff");
    }

    #[tokio::test]
    async fn handler_headers_are_not_overwritten() {
        let res = get_path("/override").await;
        assert_eq!(res.headers()["x-frame-options"], "SAMEORIGIN");
    }
}
