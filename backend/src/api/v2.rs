//! API v2 (issue #2994).
//!
//! First real v2 surface:
//! * `GET /api/v2/status` — build, network and version-lifecycle info.
//! * `GET /api/v2/corridors` — the corridor list with cursor-only
//!   pagination. `offset` (deprecated in v1) is rejected with the standard
//!   error envelope, so integrators cannot carry the old paging model over.
//!
//! Anything else under `/api/v2` still answers with a structured
//! "not implemented" body (see `backend/docs/api/API_VERSIONING.md`).

use axum::{
    extract::{OriginalUri, Query, State},
    http::HeaderMap,
    response::Response,
    routing::get,
    Extension, Json, Router,
};
use serde::Serialize;
use std::sync::Arc;

use crate::api::corridors::{self, ListCorridorsQuery};
use crate::cache::CacheManager;
use crate::database::Database;
use crate::error::{ApiError, ApiResult};
use crate::models::api_versioning::{
    V1_DEPRECATION_ISO8601, V1_SUNSET_HTTP_DATE, V1_SUNSET_ISO8601,
};
use crate::network::NetworkConfig;
use crate::request_id::RequestId;
use crate::rpc::StellarRpcClient;
use crate::services::price_feed::PriceFeedClient;

pub type V2State = (
    Arc<Database>,
    Arc<CacheManager>,
    Arc<StellarRpcClient>,
    Arc<PriceFeedClient>,
);

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct BuildInfo {
    pub version: &'static str,
    /// Commit the binary was built from, when `GIT_SHA` is set at build time.
    pub git_sha: Option<&'static str>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct NetworkInfo {
    pub name: String,
    pub passphrase: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct VersionDeprecation {
    pub version: &'static str,
    pub deprecated_at: &'static str,
    pub sunset_at: &'static str,
    pub sunset_http_date: &'static str,
    pub migration_guide: &'static str,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct V2Status {
    pub api_version: &'static str,
    pub status: &'static str,
    pub build: BuildInfo,
    pub network: NetworkInfo,
    pub deprecations: Vec<VersionDeprecation>,
    /// v2 resources that are live (everything else returns `not_implemented`).
    pub resources: Vec<&'static str>,
}

pub const V2_RESOURCES: &[&str] = &["/api/v2/status", "/api/v2/corridors"];

#[must_use]
pub fn build_status(network: &NetworkConfig) -> V2Status {
    V2Status {
        api_version: "v2",
        status: "ok",
        build: BuildInfo {
            version: env!("CARGO_PKG_VERSION"),
            git_sha: option_env!("GIT_SHA"),
        },
        network: NetworkInfo {
            name: network.network.to_string(),
            passphrase: network.network_passphrase.clone(),
        },
        deprecations: vec![VersionDeprecation {
            version: "v1",
            deprecated_at: V1_DEPRECATION_ISO8601,
            sunset_at: V1_SUNSET_ISO8601,
            sunset_http_date: V1_SUNSET_HTTP_DATE,
            migration_guide: "backend/docs/api/API_VERSIONING.md#migrating-to-v2",
        }],
        resources: V2_RESOURCES.to_vec(),
    }
}

/// `GET /api/v2/status`
pub async fn get_status() -> Json<V2Status> {
    Json(build_status(&NetworkConfig::from_env()))
}

/// Reject v1-only paging parameters before delegating to the shared
/// corridor listing logic.
pub fn validate_v2_corridor_query(params: &ListCorridorsQuery) -> ApiResult<()> {
    if params.offset.is_some() {
        return Err(ApiError::bad_request(
            "OFFSET_NOT_SUPPORTED",
            "API v2 uses cursor pagination only; pass `cursor` from `pagination.next_cursor` instead of `offset`",
        ));
    }
    Ok(())
}

/// `GET /api/v2/corridors` — cursor-paginated corridor list.
pub async fn list_corridors(
    request_id: Extension<RequestId>,
    state: State<V2State>,
    uri: OriginalUri,
    Query(params): Query<ListCorridorsQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    validate_v2_corridor_query(&params)?;
    corridors::list_corridors(request_id, state, uri, Query(params), headers).await
}

async fn not_implemented() -> ApiError {
    ApiError::not_found(
        "V2_NOT_IMPLEMENTED",
        "This resource is not available in API v2 yet; see GET /api/v2/status for live resources",
    )
}

pub fn routes(state: V2State) -> Router {
    Router::new()
        .route("/status", get(get_status))
        .route("/corridors", get(list_corridors))
        .with_state(state)
        .fallback(not_implemented)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reports_build_network_and_v1_deprecation() {
        let network = NetworkConfig::from_env();
        let status = build_status(&network);
        assert_eq!(status.api_version, "v2");
        assert_eq!(status.build.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(status.network.passphrase, network.network_passphrase);
        assert_eq!(status.deprecations[0].version, "v1");
        assert_eq!(status.deprecations[0].sunset_http_date, V1_SUNSET_HTTP_DATE);
        assert!(status.resources.contains(&"/api/v2/corridors"));
    }

    #[test]
    fn v2_corridors_rejects_offset_paging() {
        let with_offset = ListCorridorsQuery {
            offset: Some(10),
            ..Default::default()
        };
        let err = validate_v2_corridor_query(&with_offset).unwrap_err();
        assert!(
            matches!(err, ApiError::BadRequest { ref code, .. } if code == "OFFSET_NOT_SUPPORTED")
        );

        let with_cursor = ListCorridorsQuery {
            cursor: Some("abc".to_string()),
            ..Default::default()
        };
        assert!(validate_v2_corridor_query(&with_cursor).is_ok());
    }
}
