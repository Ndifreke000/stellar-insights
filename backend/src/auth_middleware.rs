use axum::{
    extract::{Extension, Request},
    http::{header, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use chrono::Utc;
use serde_json::json;
use sqlx::SqlitePool;
use std::sync::Arc;

use crate::auth::Claims;

/// JWT signing keys (active and retired) shared via extension
#[derive(Clone)]
pub struct JwtSecret(pub Arc<crate::auth::key_ring::KeyRing>);

/// SQLite pool for token revocation lookups, shared via extension
#[derive(Clone)]
pub struct TokenRevocationStore(pub Arc<SqlitePool>);

/// Extract user from authenticated request
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: String,
    pub username: String,
    /// Session ID tied to the token that authenticated this request, if the
    /// token carries one (see Claims::session_id). Needed to distinguish
    /// "this session" from "this user's other sessions".
    pub session_id: Option<String>,
    pub is_admin: bool,
}

impl<S> axum::extract::FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = AuthError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or(AuthError::MissingToken)
    }
}

/// The API key a request was authenticated with, if any. Only the key's
/// identifier is carried; the secret itself is never stored in extensions.
#[derive(Debug, Clone)]
pub struct ApiKeyIdentity {
    pub key_id: String,
}

/// Like AuthUser, but only resolves for a user with is_admin = true.
/// Rejects with AuthError::Forbidden for a valid, authenticated non-admin
/// -- distinct from AuthError::MissingToken/InvalidToken, which mean "we
/// don't know who this is" rather than "we know exactly who this is, and
/// they're not allowed here".
#[derive(Debug, Clone)]
pub struct AdminUser(pub AuthUser);

impl<S> axum::extract::FromRequestParts<S> for AdminUser
where
    S: Send + Sync,
{
    type Rejection = AuthError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let auth_user = AuthUser::from_request_parts(parts, state).await?;
        if auth_user.is_admin {
            Ok(Self(auth_user))
        } else {
            Err(AuthError::Forbidden)
        }
    }
}

/// Auth middleware - validates JWT and checks token revocation
pub async fn auth_middleware(
    Extension(JwtSecret(key_ring)): Extension<JwtSecret>,
    Extension(revocation_store): Extension<TokenRevocationStore>,
    mut req: Request,
    next: Next,
) -> Result<Response, AuthError> {
    let auth_header = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .ok_or(AuthError::MissingToken)?;

    let token = auth_header
        .strip_prefix("Bearer ")
        .ok_or(AuthError::InvalidToken)?;

    let claims = validate_access_token(token, &key_ring)?;

    // Check revocation table if the token carries a jti
    if let Some(ref jti) = claims.jti {
        if is_token_revoked(&revocation_store, jti)
            .await
            .map_err(|_| AuthError::InvalidToken)?
        {
            return Err(AuthError::InvalidToken);
        }
    }

    // A revoked session rejects every token issued under it, on its next request
    if let Some(ref session_id) = claims.session_id {
        if is_session_revoked(&revocation_store, session_id)
            .await
            .map_err(|_| AuthError::InvalidToken)?
        {
            return Err(AuthError::InvalidToken);
        }
    }

    let auth_user = AuthUser {
        user_id: claims.sub,
        username: claims.username,
        session_id: claims.session_id,
        is_admin: claims.is_admin,
    };
    req.extensions_mut().insert(auth_user);

    Ok(next.run(req).await)
}

/// Best-effort, verified JWT resolution for endpoints that accept both public
/// and authenticated callers (such as `POST /api/v1/batch`).
///
/// Validates the JWT signature, `token_type == "access"`, expiry, and the
/// token revocation table. Returns `None` if no token is present or if
/// validation fails — never grants elevated privileges on error.
pub async fn resolve_optional_auth_user(
    headers: &axum::http::HeaderMap,
    jwt_secret: &JwtSecret,
    revocation_store: &TokenRevocationStore,
) -> Option<AuthUser> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))?;

    let claims = validate_access_token(token, &jwt_secret.0).ok()?;

    if let Some(ref jti) = claims.jti {
        match is_token_revoked(revocation_store, jti).await {
            Ok(true) | Err(_) => return None,
            Ok(false) => {}
        }
    }

    if let Some(ref session_id) = claims.session_id {
        match is_session_revoked(revocation_store, session_id).await {
            Ok(false) => {}
            Ok(true) | Err(_) => return None,
        }
    }

    Some(AuthUser {
        user_id: claims.sub,
        username: claims.username,
        session_id: claims.session_id,
        is_admin: claims.is_admin,
    })
}

/// Returns true when the jti is in the revocations table and has not yet expired.
///
/// pub(crate) so AuthService::complete_2fa_login (auth.rs) can also use it
/// to enforce that a pending-2FA token is single-use.
pub(crate) async fn is_token_revoked(
    store: &TokenRevocationStore,
    jti: &str,
) -> Result<bool, sqlx::Error> {
    let revoked: bool = sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM token_revocations
            WHERE jti = ? AND expires_at > strftime('%s', 'now')
        )",
    )
    .bind(jti)
    .fetch_one(store.0.as_ref())
    .await?;

    Ok(revoked)
}

/// Returns true when the session is revoked, or when no session row exists
/// for `session_id`. Tokens are only issued under a session row, so a missing
/// row means the session is gone and the token must not be accepted.
pub(crate) async fn is_session_revoked(
    store: &TokenRevocationStore,
    session_id: &str,
) -> Result<bool, sqlx::Error> {
    let active: Option<bool> =
        sqlx::query_scalar("SELECT revoked_at IS NULL FROM sessions WHERE id = ?")
            .bind(session_id)
            .fetch_optional(store.0.as_ref())
            .await?;

    Ok(active != Some(true))
}

/// Insert a revocation record so the given jti is rejected until expires_at.
/// Call this on password change or key rotation, passing the old token's jti
/// and the token's original exp timestamp as expires_at.
pub async fn revoke_token(
    store: &TokenRevocationStore,
    jti: &str,
    user_id: &str,
    expires_at: i64,
) -> Result<(), sqlx::Error> {
    let now = Utc::now().timestamp();
    sqlx::query(
        "INSERT OR IGNORE INTO token_revocations (jti, user_id, revoked_at, expires_at)
         VALUES (?, ?, ?, ?)",
    )
    .bind(jti)
    .bind(user_id)
    .bind(now)
    .bind(expires_at)
    .execute(store.0.as_ref())
    .await?;

    Ok(())
}

/// Validate access token against the key named by its `kid` header
fn validate_access_token(
    token: &str,
    key_ring: &crate::auth::key_ring::KeyRing,
) -> Result<Claims, AuthError> {
    let claims = key_ring
        .decode::<Claims>(token, Utc::now())
        .map_err(|_| AuthError::InvalidToken)?;
    if claims.token_type != "access" {
        return Err(AuthError::InvalidToken);
    }
    Ok(claims)
}

/// Authentication errors
#[derive(Debug)]
pub enum AuthError {
    MissingToken,
    InvalidToken,
    /// Authenticated, but not an admin (see AdminUser).
    Forbidden,
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::MissingToken => (StatusCode::UNAUTHORIZED, "Missing authentication token"),
            Self::InvalidToken => (StatusCode::UNAUTHORIZED, "Invalid or expired token"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "Admin access required"),
        };

        let body = json!({
            "error": message,
        });

        (status, axum::Json(body)).into_response()
    }
}

#[cfg(test)]
mod session_revocation_tests {
    use super::*;
    use crate::auth::key_ring::{KeyRing, DEFAULT_KID};
    use axum::{body::Body, http::Request, middleware, routing::get, Router};
    use chrono::Duration;
    use tower::ServiceExt;
    use uuid::Uuid;

    const SECRET: &str = "session_revocation_test_secret_32_bytes_min";

    async fn migrated_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, created_at, updated_at) \
             VALUES ('user-1', 'alice', 'x', datetime('now'), datetime('now'))",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    async fn insert_session(pool: &SqlitePool, session_id: &str) {
        sqlx::query(
            "INSERT INTO sessions (id, user_id, refresh_token_jti, ip_address, created_at, \
             last_activity_at, expires_at) \
             VALUES (?, 'user-1', ?, '127.0.0.1', datetime('now'), datetime('now'), \
             datetime('now', '+1 day'))",
        )
        .bind(session_id)
        .bind(format!("jti-{session_id}"))
        .execute(pool)
        .await
        .unwrap();
    }

    fn access_token(session_id: &str) -> String {
        let claims = Claims {
            sub: "user-1".to_string(),
            username: "alice".to_string(),
            exp: (Utc::now() + Duration::hours(1)).timestamp(),
            iat: Utc::now().timestamp(),
            token_type: "access".to_string(),
            jti: Some(Uuid::new_v4().to_string()),
            session_id: Some(session_id.to_string()),
            sid: None,
            is_admin: false,
        };
        KeyRing::new(DEFAULT_KID, SECRET)
            .unwrap()
            .encode(&claims)
            .unwrap()
    }

    fn app(pool: SqlitePool) -> Router {
        Router::new()
            .route("/protected", get(|| async { "ok" }))
            .layer(middleware::from_fn(auth_middleware))
            .layer(Extension(JwtSecret(Arc::new(
                KeyRing::new(DEFAULT_KID, SECRET).unwrap(),
            ))))
            .layer(Extension(TokenRevocationStore(Arc::new(pool))))
    }

    async fn status_for(app: &Router, token: &str) -> StatusCode {
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/protected")
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn revoked_session_is_rejected_on_next_request() {
        let pool = migrated_pool().await;
        insert_session(&pool, "session-a").await;
        let app = app(pool.clone());
        let token = access_token("session-a");

        assert_eq!(status_for(&app, &token).await, StatusCode::OK);

        sqlx::query("UPDATE sessions SET revoked_at = datetime('now') WHERE id = 'session-a'")
            .execute(&pool)
            .await
            .unwrap();

        assert_eq!(status_for(&app, &token).await, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn revoking_one_session_leaves_other_sessions_working() {
        let pool = migrated_pool().await;
        insert_session(&pool, "session-a").await;
        insert_session(&pool, "session-b").await;
        let app = app(pool.clone());

        sqlx::query("UPDATE sessions SET revoked_at = datetime('now') WHERE id = 'session-a'")
            .execute(&pool)
            .await
            .unwrap();

        assert_eq!(
            status_for(&app, &access_token("session-a")).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status_for(&app, &access_token("session-b")).await,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn token_for_missing_session_is_rejected() {
        let pool = migrated_pool().await;
        let app = app(pool);
        assert_eq!(
            status_for(&app, &access_token("no-such-session")).await,
            StatusCode::UNAUTHORIZED
        );
    }
}
