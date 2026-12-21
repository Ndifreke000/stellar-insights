use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::Arc;

use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap};
use ipnetwork::IpNetwork;

use crate::admin_ip_whitelist::IpWhitelistService;
use crate::auth_middleware::AdminUser;

#[derive(Debug, Deserialize, Serialize, utoipa::ToSchema)]
pub struct AddWhitelistRequest {
    pub ip_or_cidr: String,
    pub description: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WhitelistEntryResponse {
    pub id: String,
    pub ip_or_cidr: String,
    pub description: Option<String>,
    pub added_by_user_id: Option<String>,
    pub added_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug)]
pub enum IpWhitelistApiError {
    InvalidIp,
    NotFound,
    AlreadyExists,
    FailedClosed,
    Unauthorized,
    ServerError,
}

impl IntoResponse for IpWhitelistApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::InvalidIp => (
                StatusCode::BAD_REQUEST,
                "INVALID_IP",
                "Invalid IP address or CIDR notation",
            ),
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                "Whitelist entry not found",
            ),
            Self::AlreadyExists => (
                StatusCode::CONFLICT,
                "ALREADY_EXISTS",
                "IP or CIDR already in whitelist",
            ),
            Self::FailedClosed => (
                StatusCode::FORBIDDEN,
                "ADMIN_ACCESS_DENIED",
                "Admin access denied: IP not whitelisted",
            ),
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "UNAUTHORIZED",
                "Unauthorized: admin authentication required",
            ),
            Self::ServerError => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "SERVER_ERROR",
                "Internal server error",
            ),
        };

        let body = json!({
            "error": {
                "code": code,
                "message": message,
            }
        });

        (status, Json(body)).into_response()
    }
}

/// GET /admin/ip-whitelist - List all whitelisted IPs
#[utoipa::path(
    get,
    path = "/admin/ip-whitelist",
    responses(
        (status = 200, description = "Whitelist entries returned"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Access denied (IP not whitelisted)")
    ),
    tag = "Admin"
)]
pub async fn list_whitelist(
    State(service): State<Arc<IpWhitelistService>>,
    _admin: AdminUser,
) -> Result<Response, IpWhitelistApiError> {
    let entries = service
        .get_all_entries()
        .await
        .map_err(|_| IpWhitelistApiError::ServerError)?;

    let response = json!({
        "entries": entries
            .into_iter()
            .map(|e| json!({
                "id": e.id,
                "ip_or_cidr": e.ip_or_cidr,
                "description": e.description,
                "added_by_user_id": e.added_by_user_id,
                "added_at": e.added_at,
            }))
            .collect::<Vec<_>>()
    });

    Ok((StatusCode::OK, Json(response)).into_response())
}

/// POST /admin/ip-whitelist - Add IP to whitelist
#[utoipa::path(
    post,
    path = "/admin/ip-whitelist",
    request_body = AddWhitelistRequest,
    responses(
        (status = 201, description = "Entry added to whitelist"),
        (status = 400, description = "Invalid IP or CIDR"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Access denied (IP not whitelisted)")
    ),
    tag = "Admin"
)]
pub async fn add_to_whitelist(
    State(service): State<Arc<IpWhitelistService>>,
    admin: AdminUser,
    Json(request): Json<AddWhitelistRequest>,
) -> Result<Response, IpWhitelistApiError> {
    // This previously didn't call the service at all -- it returned a
    // "success" response built straight from the request body, without
    // ever writing to admin_ip_whitelist. IpWhitelistService::add_to_whitelist
    // (admin_ip_whitelist.rs) already existed, validated, and worked; it
    // just wasn't being called.
    let entry = service
        .add_to_whitelist(
            &request.ip_or_cidr,
            request.description,
            Some(&admin.0.user_id),
        )
        .await
        .map_err(|e| {
            let msg = e.to_string();
            if msg.contains("Invalid IP") {
                IpWhitelistApiError::InvalidIp
            } else if msg.contains("UNIQUE constraint") {
                IpWhitelistApiError::AlreadyExists
            } else {
                IpWhitelistApiError::ServerError
            }
        })?;

    let response = json!({
        "message": "IP added to whitelist",
        "entry": {
            "id": entry.id,
            "ip_or_cidr": entry.ip_or_cidr,
            "description": entry.description,
            "added_by_user_id": entry.added_by_user_id,
            "added_at": entry.added_at,
        }
    });

    Ok((StatusCode::CREATED, Json(response)).into_response())
}

/// DELETE /admin/ip-whitelist/{ip_or_cidr} - Remove IP from whitelist
#[utoipa::path(
    delete,
    path = "/admin/ip-whitelist/{ip_or_cidr}",
    responses(
        (status = 204, description = "Entry removed from whitelist"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Access denied (IP not whitelisted)"),
        (status = 404, description = "Entry not found")
    ),
    tag = "Admin"
)]
pub async fn remove_from_whitelist(
    State(service): State<Arc<IpWhitelistService>>,
    _admin: AdminUser,
    headers: HeaderMap,
    extensions: Extensions,
    axum::extract::Path(ip_or_cidr): axum::extract::Path<String>,
) -> Result<StatusCode, IpWhitelistApiError> {
    // Same client-IP resolution as the admin IP middleware.
    let peer = extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let caller = crate::client_ip::client_ip(&headers, peer);

    let entries: Vec<String> = service
        .get_all_entries()
        .await
        .map_err(|_| IpWhitelistApiError::ServerError)?
        .into_iter()
        .map(|e| e.ip_or_cidr)
        .collect();

    if removal_locks_out(&entries, &ip_or_cidr, caller) {
        if !break_glass_enabled() {
            return Err(IpWhitelistApiError::FailedClosed);
        }
        tracing::warn!(
            removed = %ip_or_cidr,
            caller = ?caller,
            "ADMIN_IP_WHITELIST_BREAK_GLASS set: allowing allowlist removal that locks out the caller"
        );
    }

    service
        .remove_from_whitelist(&ip_or_cidr)
        .await
        .map_err(|_| IpWhitelistApiError::ServerError)?;

    Ok(StatusCode::NO_CONTENT)
}

/// Env override for emergencies: `ADMIN_IP_WHITELIST_BREAK_GLASS=true` lets a
/// removal through even when it would lock the caller (or everyone) out.
fn break_glass_enabled() -> bool {
    std::env::var("ADMIN_IP_WHITELIST_BREAK_GLASS")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

fn entry_covers(entry: &str, ip: IpAddr) -> bool {
    IpNetwork::from_str(entry).is_ok_and(|net| net.contains(ip))
        || IpAddr::from_str(entry).is_ok_and(|e| e == ip)
}

/// True when deleting `removing` would empty the allowlist, or would drop the
/// caller's own access with no other entry still covering their IP. When the
/// caller's IP is unknown only the empty-list rule applies.
pub(crate) fn removal_locks_out(
    entries: &[String],
    removing: &str,
    caller: Option<IpAddr>,
) -> bool {
    let remaining: Vec<&String> = entries.iter().filter(|e| e.as_str() != removing).collect();
    if remaining.is_empty() {
        return true;
    }
    match caller {
        Some(ip) => {
            entries.iter().any(|e| entry_covers(e, ip))
                && !remaining.iter().any(|e| entry_covers(e, ip))
        }
        None => false,
    }
}

/// POST /admin/ip-whitelist/check - Check if an IP is whitelisted
#[utoipa::path(
    post,
    path = "/admin/ip-whitelist/check",
    request_body(content = serde_json::Value, description = "IP address to check, e.g. {\"ip\": \"192.168.1.1\"}"),
    responses(
        (status = 200, description = "Check result returned"),
        (status = 400, description = "Invalid IP format"),
        (status = 401, description = "Unauthorized")
    ),
    tag = "Admin"
)]
pub async fn check_whitelist(
    State(service): State<Arc<IpWhitelistService>>,
    Json(request): Json<serde_json::Value>,
) -> Result<Response, IpWhitelistApiError> {
    let ip = request
        .get("ip")
        .and_then(|v| v.as_str())
        .ok_or(IpWhitelistApiError::InvalidIp)?;

    let is_whitelisted = service
        .is_whitelisted(ip)
        .await
        .map_err(|_| IpWhitelistApiError::InvalidIp)?;

    let response = json!({
        "ip": ip,
        "is_whitelisted": is_whitelisted,
        "access": if is_whitelisted {
            "allowed"
        } else {
            "denied"
        }
    });

    Ok((StatusCode::OK, Json(response)).into_response())
}

/// Create admin IP whitelist routes
pub fn routes(service: Arc<IpWhitelistService>) -> Router {
    Router::new()
        .route("/", get(list_whitelist).post(add_to_whitelist))
        .route("/{ip_or_cidr}", delete(remove_from_whitelist))
        .route("/check", post(check_whitelist))
        .route(
            "/admin/ip-whitelist",
            get(list_whitelist).post(add_to_whitelist),
        )
        .route(
            "/admin/ip-whitelist/{ip_or_cidr}",
            delete(remove_from_whitelist),
        )
        .route("/admin/ip-whitelist/check", post(check_whitelist))
        .with_state(service)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    fn ip(s: &str) -> Option<IpAddr> {
        Some(s.parse().unwrap())
    }

    #[test]
    fn removing_own_ip_is_rejected() {
        let entries = list(&["203.0.113.7", "198.51.100.50"]);
        assert!(removal_locks_out(
            &entries,
            "203.0.113.7",
            ip("203.0.113.7")
        ));
    }

    #[test]
    fn removing_own_ip_is_allowed_when_a_cidr_still_covers_it() {
        let entries = list(&["203.0.113.7", "203.0.113.0/24"]);
        assert!(!removal_locks_out(
            &entries,
            "203.0.113.7",
            ip("203.0.113.7")
        ));
    }

    #[test]
    fn removing_own_cidr_is_rejected() {
        let entries = list(&["10.0.0.0/8", "198.51.100.50"]);
        assert!(removal_locks_out(&entries, "10.0.0.0/8", ip("10.1.2.3")));
    }

    #[test]
    fn removing_someone_elses_entry_is_allowed() {
        let entries = list(&["203.0.113.7", "198.51.100.50"]);
        assert!(!removal_locks_out(
            &entries,
            "198.51.100.50",
            ip("203.0.113.7")
        ));
    }

    #[test]
    fn removing_the_last_entry_is_rejected_even_for_unknown_caller() {
        assert!(removal_locks_out(&list(&["127.0.0.1"]), "127.0.0.1", None));
        assert!(removal_locks_out(
            &list(&["127.0.0.1"]),
            "127.0.0.1",
            ip("8.8.8.8")
        ));
    }

    #[test]
    fn unknown_caller_may_remove_when_entries_remain() {
        let entries = list(&["127.0.0.1", "::1"]);
        assert!(!removal_locks_out(&entries, "::1", None));
    }

    #[test]
    fn ipv6_caller_is_matched() {
        let entries = list(&["2001:db8::/32", "127.0.0.1"]);
        assert!(removal_locks_out(
            &entries,
            "2001:db8::/32",
            ip("2001:db8::1")
        ));
    }

    #[test]
    fn break_glass_reads_env() {
        std::env::set_var("ADMIN_IP_WHITELIST_BREAK_GLASS", "true");
        assert!(break_glass_enabled());
        std::env::set_var("ADMIN_IP_WHITELIST_BREAK_GLASS", "no");
        assert!(!break_glass_enabled());
        std::env::remove_var("ADMIN_IP_WHITELIST_BREAK_GLASS");
        assert!(!break_glass_enabled());
    }
}
