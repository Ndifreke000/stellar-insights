use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::Utc;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use crate::auth::brute_force;
use crate::auth::{
    AuthService, LoginRequest, LogoutRequest, RefreshTokenRequest, VerifyTwoFaRequest,
};
use crate::auth_middleware::AuthUser;
use crate::observability::metrics::record_auth_security_event;

const TOKEN_ENDPOINT_LIMIT_PER_MINUTE: usize = 5;
const ACCOUNT_LOCKOUT_THRESHOLD: u32 = 5;
const CAPTCHA_THRESHOLD: u32 = 3;
const ACCOUNT_LOCKOUT_DURATION: Duration = Duration::from_secs(15 * 60);
const MAX_BACKOFF_SECONDS: u64 = 300;

#[derive(Debug, Clone)]
struct FailedAuthState {
    failed_attempts: u32,
    lockout_until: Option<Instant>,
    next_allowed_attempt_at: Option<Instant>,
}

static TOKEN_RATE_LIMIT_WINDOWS: LazyLock<Mutex<HashMap<String, VecDeque<Instant>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static FAILED_LOGIN_STATE: LazyLock<Mutex<HashMap<String, FailedAuthState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug)]
pub enum AuthApiError {
    InvalidCredentials,
    InvalidToken,
    AccountLocked {
        retry_after_seconds: u64,
    },
    CaptchaRequired,
    CaptchaInvalid,
    RateLimited {
        retry_after_seconds: u64,
    },
    /// Session doesn't exist, is already revoked/expired, or belongs to a
    /// different user. Deliberately the same response for "doesn't exist"
    /// and "not yours" -- returning 403 for the latter would let a caller
    /// enumerate other users' valid session IDs by the status code alone.
    SessionNotFound,
    InternalError,
}

impl IntoResponse for AuthApiError {
    fn into_response(self) -> Response {
        let (status, code, message, retry_after) = match self {
            Self::InvalidCredentials => (
                StatusCode::UNAUTHORIZED,
                "INVALID_CREDENTIALS",
                "Invalid username or password".to_string(),
                None,
            ),
            Self::InvalidToken => (
                StatusCode::UNAUTHORIZED,
                "INVALID_TOKEN",
                "Invalid or expired token".to_string(),
                None,
            ),
            Self::AccountLocked {
                retry_after_seconds,
            } => (
                StatusCode::TOO_MANY_REQUESTS,
                "ACCOUNT_LOCKED",
                "Account temporarily locked due to repeated failed login attempts".to_string(),
                Some(retry_after_seconds),
            ),
            Self::CaptchaRequired => (
                StatusCode::TOO_MANY_REQUESTS,
                "CAPTCHA_REQUIRED",
                "CAPTCHA verification required after repeated failed login attempts".to_string(),
                None,
            ),
            Self::CaptchaInvalid => (
                StatusCode::TOO_MANY_REQUESTS,
                "CAPTCHA_INVALID",
                "CAPTCHA verification failed".to_string(),
                None,
            ),
            Self::RateLimited {
                retry_after_seconds,
            } => (
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
                "Too many authentication attempts. Please try again later.".to_string(),
                Some(retry_after_seconds),
            ),
            Self::SessionNotFound => (
                StatusCode::NOT_FOUND,
                "SESSION_NOT_FOUND",
                "Session not found".to_string(),
                None,
            ),
            Self::InternalError => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "An internal error occurred".to_string(),
                None,
            ),
        };

        let body = json!({
            "error": {
                "code": code,
                "message": message,
            }
        });

        let mut response = (status, Json(body)).into_response();
        if let Some(seconds) = retry_after {
            if let Ok(value) = axum::http::HeaderValue::from_str(&seconds.to_string()) {
                response
                    .headers_mut()
                    .insert(axum::http::header::RETRY_AFTER, value);
            }
        }
        response
    }
}

/// Client IP as reported by the ingress (first X-Forwarded-For hop).
pub(crate) fn client_ip(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

pub(crate) async fn check_rate_limit_for_account(account_key: &str) -> Option<u64> {
    let now = Instant::now();
    let mut windows = TOKEN_RATE_LIMIT_WINDOWS.lock().await;
    let entries = windows
        .entry(account_key.to_string())
        .or_insert_with(VecDeque::new);
    let window = Duration::from_secs(60);

    while let Some(oldest) = entries.front().copied() {
        if now.duration_since(oldest) >= window {
            entries.pop_front();
        } else {
            break;
        }
    }

    if entries.len() >= TOKEN_ENDPOINT_LIMIT_PER_MINUTE {
        let retry_after_seconds = entries
            .front()
            .copied()
            .map(|first| {
                window
                    .saturating_sub(now.duration_since(first))
                    .as_secs()
                    .max(1)
            })
            .unwrap_or(60);
        return Some(retry_after_seconds);
    }

    entries.push_back(now);
    None
}

pub(crate) async fn preflight_login_guards(
    username: &str,
    headers: &HeaderMap,
    client_ip: &str,
) -> Result<(), AuthApiError> {
    let account = username.to_lowercase();
    let now = Instant::now();
    let mut states = FAILED_LOGIN_STATE.lock().await;
    let mut captcha_token = None;
    if let Some(state) = states.get_mut(&account) {
        if let Some(lock_until) = state.lockout_until {
            if now < lock_until {
                return Err(AuthApiError::AccountLocked {
                    retry_after_seconds: lock_until.duration_since(now).as_secs().max(1),
                });
            }
            state.lockout_until = None;
        }

        if let Some(next_allowed) = state.next_allowed_attempt_at {
            if now < next_allowed {
                return Err(AuthApiError::RateLimited {
                    retry_after_seconds: next_allowed.duration_since(now).as_secs().max(1),
                });
            }
        }

        if state.failed_attempts >= CAPTCHA_THRESHOLD {
            let captcha = headers
                .get("x-captcha-token")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .unwrap_or_default();
            if captcha.is_empty() {
                tracing::warn!(
                    username = %account,
                    failed_attempts = state.failed_attempts,
                    "Suspicious auth attempt blocked: missing CAPTCHA token"
                );
                return Err(AuthApiError::CaptchaRequired);
            }
            captcha_token = Some(captcha.to_string());
        }
    }
    // Don't hold the lock across the provider round-trip.
    drop(states);

    if let Some(token) = captcha_token {
        if !brute_force::verify_captcha(&token, client_ip).await {
            tracing::warn!(
                username = %account,
                client_ip,
                "Suspicious auth attempt blocked: CAPTCHA verification failed"
            );
            return Err(AuthApiError::CaptchaInvalid);
        }
    }

    Ok(())
}

pub(crate) async fn record_failed_login(endpoint: &str, username: &str, client_ip: &str) {
    let account = username.to_lowercase();
    brute_force::record_failure(endpoint, &account, client_ip);
    let now = Instant::now();
    let mut states = FAILED_LOGIN_STATE.lock().await;
    let state = states.entry(account.clone()).or_insert(FailedAuthState {
        failed_attempts: 0,
        lockout_until: None,
        next_allowed_attempt_at: None,
    });

    state.failed_attempts = state.failed_attempts.saturating_add(1);
    let backoff_seconds = 2_u64
        .saturating_pow(state.failed_attempts.saturating_sub(1))
        .min(MAX_BACKOFF_SECONDS);
    state.next_allowed_attempt_at = Some(now + Duration::from_secs(backoff_seconds));

    if state.failed_attempts >= ACCOUNT_LOCKOUT_THRESHOLD {
        state.lockout_until = Some(now + ACCOUNT_LOCKOUT_DURATION);
        record_auth_security_event(endpoint, "account_locked");
        tracing::warn!(
            username = %account,
            failed_attempts = state.failed_attempts,
            "Brute-force pattern detected: account lockout enforced"
        );
    } else {
        tracing::warn!(
            username = %account,
            failed_attempts = state.failed_attempts,
            backoff_seconds,
            "Suspicious authentication failure recorded"
        );
    }
}

pub(crate) async fn clear_failed_login_state(username: &str) {
    let account = username.to_lowercase();
    let mut states = FAILED_LOGIN_STATE.lock().await;
    states.remove(&account);
}

/// POST /api/auth/login - User login
///
/// Response is one of two shapes, distinguished by `status`:
/// - `{"status":"success","access_token":...,"refresh_token":...,"expires_in":...}`
/// - `{"status":"two_fa_required","pending_token":...,"expires_in":...}` --
///   the account has 2FA enabled; call POST /api/auth/verify-2fa with this
///   `pending_token` and a TOTP/backup code to get real tokens.
#[utoipa::path(
    post,
    path = "/api/auth/login",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Login successful, or 2FA required (see status field)"),
        (status = 401, description = "Invalid credentials")
    ),
    tag = "Auth"
)]
pub async fn login(
    State(auth_service): State<Arc<AuthService>>,
    headers: HeaderMap,
    Json(request): Json<LoginRequest>,
) -> Result<Response, AuthApiError> {
    let account_key = request.username.to_lowercase();
    if let Some(retry_after_seconds) = check_rate_limit_for_account(&account_key).await {
        tracing::warn!(
            username = %account_key,
            retry_after_seconds,
            "Token endpoint rate limit exceeded for account"
        );
        record_auth_security_event("login", "rate_limited");
        return Err(AuthApiError::RateLimited {
            retry_after_seconds,
        });
    }

    let ip_address = client_ip(&headers);
    preflight_login_guards(&request.username, &headers, &ip_address).await?;

    // Extract device user agent and IP for session tracking
    let device_user_agent = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let response = auth_service
        .login(request, device_user_agent, &ip_address)
        .await
        .map_err(|_| AuthApiError::InvalidCredentials);
    match response {
        Ok(login_response) => {
            clear_failed_login_state(&account_key).await;
            Ok((StatusCode::OK, Json(login_response)).into_response())
        }
        Err(e) => {
            record_failed_login("login", &account_key, &ip_address).await;
            Err(e)
        }
    }
}

/// POST /api/auth/verify-2fa - Complete a 2FA-gated login
#[utoipa::path(
    post,
    path = "/api/auth/verify-2fa",
    request_body = VerifyTwoFaRequest,
    responses(
        (status = 200, description = "Login successful"),
        (status = 401, description = "Invalid/expired pending token, or invalid code")
    ),
    tag = "Auth"
)]
pub async fn verify_2fa(
    State(auth_service): State<Arc<AuthService>>,
    headers: HeaderMap,
    Json(request): Json<VerifyTwoFaRequest>,
) -> Result<Response, AuthApiError> {
    // Rate-limit/lockout keyed by the pending token itself, not username --
    // the caller hasn't proven who they are yet (that's what this endpoint
    // checks), and decoding the token first just to get a username would
    // let an attacker probe token validity via response-timing differences
    // before the real check below runs. Each pending token is also already
    // single-use and 5 minutes old at most (see AuthService::login), which
    // bounds how much this key can ever be reused for anyway.
    let account_key = format!("2fa:{}", request.pending_token);
    if let Some(retry_after_seconds) = check_rate_limit_for_account(&account_key).await {
        return Err(AuthApiError::RateLimited {
            retry_after_seconds,
        });
    }
    let ip_address = client_ip(&headers);
    preflight_login_guards(&account_key, &headers, &ip_address).await?;

    let device_user_agent = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let response = auth_service
        .complete_2fa_login(request, device_user_agent, &ip_address)
        .await
        .map_err(|_| AuthApiError::InvalidCredentials);

    match response {
        Ok(login_response) => {
            clear_failed_login_state(&account_key).await;
            Ok((StatusCode::OK, Json(login_response)).into_response())
        }
        Err(e) => {
            record_failed_login("verify_2fa", &account_key, &ip_address).await;
            Err(e)
        }
    }
}

/// POST /api/auth/refresh - Refresh access token
#[utoipa::path(
    post,
    path = "/api/auth/refresh",
    request_body = RefreshTokenRequest,
    responses(
        (status = 200, description = "Token refreshed"),
        (status = 401, description = "Invalid or expired token")
    ),
    tag = "Auth"
)]
pub async fn refresh(
    State(auth_service): State<Arc<AuthService>>,
    headers: HeaderMap,
    Json(request): Json<RefreshTokenRequest>,
) -> Result<Response, AuthApiError> {
    // Refresh tokens are opaque, so the refresh endpoint is limited per client IP.
    let ip_address = client_ip(&headers);
    if let Some(retry_after_seconds) =
        check_rate_limit_for_account(&format!("refresh:{ip_address}")).await
    {
        record_auth_security_event("refresh", "rate_limited");
        return Err(AuthApiError::RateLimited {
            retry_after_seconds,
        });
    }

    let response = auth_service.refresh(request).await.map_err(|_| {
        brute_force::record_failure("refresh", &format!("ip:{ip_address}"), &ip_address);
        AuthApiError::InvalidToken
    })?;

    Ok((StatusCode::OK, Json(response)).into_response())
}

/// POST /api/auth/logout - Logout user
#[utoipa::path(
    post,
    path = "/api/auth/logout",
    request_body = LogoutRequest,
    responses(
        (status = 200, description = "Logged out successfully"),
        (status = 401, description = "Invalid or expired token")
    ),
    tag = "Auth"
)]
pub async fn logout(
    State(auth_service): State<Arc<AuthService>>,
    Json(request): Json<LogoutRequest>,
) -> Result<Response, AuthApiError> {
    auth_service
        .logout(request)
        .await
        .map_err(|_| AuthApiError::InvalidToken)?;

    let body = json!({
        "message": "Logged out successfully"
    });

    Ok((StatusCode::OK, Json(body)).into_response())
}

/// GET /api/auth/sessions - List active sessions for authenticated user
#[utoipa::path(
    get,
    path = "/api/auth/sessions",
    responses(
        (status = 200, description = "Active sessions listed"),
        (status = 401, description = "Unauthorized")
    ),
    tag = "Auth"
)]
pub async fn list_sessions(
    State(auth_service): State<Arc<AuthService>>,
    auth_user: AuthUser,
) -> Result<Response, AuthApiError> {
    let sessions = auth_service
        .session_service()
        .list_active_sessions(&auth_user.user_id)
        .await
        .map_err(|_| AuthApiError::InternalError)?;

    let sessions_json: Vec<_> = sessions
        .into_iter()
        .map(|s| {
            let is_current = auth_user.session_id.as_deref() == Some(s.id.as_str());
            json!({
                "id": s.id,
                "device_user_agent": s.device_user_agent,
                "ip_address": s.ip_address,
                "created_at": s.created_at,
                "last_activity_at": s.last_activity_at,
                "expires_at": s.expires_at,
                "is_current": is_current,
            })
        })
        .collect();

    let body = json!({
        "sessions": sessions_json
    });

    Ok((StatusCode::OK, Json(body)).into_response())
}

/// DELETE /api/auth/sessions/{session_id} - Revoke specific session
#[utoipa::path(
    delete,
    path = "/api/auth/sessions/{session_id}",
    responses(
        (status = 204, description = "Session revoked"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Session not found")
    ),
    tag = "Auth"
)]
pub async fn revoke_session(
    State(auth_service): State<Arc<AuthService>>,
    auth_user: AuthUser,
    Path(session_id): Path<String>,
) -> Result<StatusCode, AuthApiError> {
    // get_active_session (not a raw lookup) also rejects already-expired/
    // revoked sessions, so this doubles as "does it still exist to revoke".
    let session = auth_service
        .session_service()
        .get_active_session(&session_id)
        .await
        .map_err(|_| AuthApiError::InternalError)?
        .ok_or(AuthApiError::SessionNotFound)?;

    if session.user_id != auth_user.user_id {
        // Same response as "doesn't exist" -- see SessionNotFound's doc comment.
        return Err(AuthApiError::SessionNotFound);
    }

    auth_service
        .session_service()
        .revoke_session(&session_id)
        .await
        .map_err(|_| AuthApiError::InternalError)?;

    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/auth/sessions/revoke-others - Revoke all other sessions
#[utoipa::path(
    post,
    path = "/api/auth/sessions/revoke-others",
    responses(
        (status = 200, description = "Other sessions revoked"),
        (status = 401, description = "Unauthorized")
    ),
    tag = "Auth"
)]
pub async fn revoke_other_sessions(
    State(auth_service): State<Arc<AuthService>>,
    auth_user: AuthUser,
) -> Result<Response, AuthApiError> {
    // Requires the token to actually carry a session_id -- a token issued
    // without one (see Claims::session_id) has no "current session" to
    // exclude, so there's nothing safe to do here.
    let current_session_id = auth_user.session_id.ok_or(AuthApiError::InvalidToken)?;

    auth_service
        .session_service()
        .revoke_all_other_sessions(&auth_user.user_id, &current_session_id)
        .await
        .map_err(|_| AuthApiError::InternalError)?;

    let body = json!({
        "message": "Other sessions revoked"
    });
    Ok((StatusCode::OK, Json(body)).into_response())
}

/// GET /.well-known/jwks.json - Key IDs of the active and retired JWT keys
///
/// Public discovery document. Only key IDs are published (see
/// `KeyRing::jwks`); the signing secrets are never included.
#[utoipa::path(
    get,
    path = "/.well-known/jwks.json",
    responses(
        (status = 200, description = "JWKS document with active and retired key IDs")
    ),
    tag = "Auth"
)]
pub async fn jwks(State(auth_service): State<Arc<AuthService>>) -> Response {
    let body = auth_service.key_ring().jwks(Utc::now());
    (
        [(axum::http::header::CACHE_CONTROL, "public, max-age=300")],
        Json(body),
    )
        .into_response()
}

/// POST /api/auth/sessions/revoke-all - Revoke every session, including this one
#[utoipa::path(
    post,
    path = "/api/auth/sessions/revoke-all",
    responses(
        (status = 200, description = "All sessions revoked"),
        (status = 401, description = "Unauthorized")
    ),
    tag = "Auth"
)]
pub async fn revoke_all_sessions(
    State(auth_service): State<Arc<AuthService>>,
    auth_user: AuthUser,
) -> Result<Response, AuthApiError> {
    auth_service
        .session_service()
        .revoke_all_sessions(&auth_user.user_id)
        .await
        .map_err(|_| AuthApiError::InternalError)?;

    let body = json!({
        "message": "All sessions revoked"
    });
    Ok((StatusCode::OK, Json(body)).into_response())
}

/// Create auth routes
pub fn routes(auth_service: Arc<AuthService>) -> Router {
    // Public: no token exists yet to check.
    let public = Router::new()
        .route("/api/auth/login", post(login))
        .route("/api/auth/verify-2fa", post(verify_2fa))
        .route("/api/auth/refresh", post(refresh))
        .route("/api/auth/logout", post(logout))
        .route("/.well-known/jwks.json", get(jwks));

    // Protected: these act on the caller's own session(s), so they need a
    // verified identity. AuthUser (used inside the handlers) only resolves
    // from request extensions that auth_middleware populates -- without
    // this layer they'd 401 with AuthError::MissingToken on every call.
    let protected = Router::new()
        .route("/api/auth/sessions", get(list_sessions))
        .route("/api/auth/sessions/{session_id}", delete(revoke_session))
        .route(
            "/api/auth/sessions/revoke-others",
            post(revoke_other_sessions),
        )
        .route("/api/auth/sessions/revoke-all", post(revoke_all_sessions))
        .layer(axum::middleware::from_fn(
            crate::auth_middleware::auth_middleware,
        ));

    public.merge(protected).with_state(auth_service)
}
