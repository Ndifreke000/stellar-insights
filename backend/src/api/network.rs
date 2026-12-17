use crate::network::{NetworkConfig, StellarNetwork};
use axum::{
    http::StatusCode,
    response::Json,
    routing::{get, post},
    Router,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct NetworkInfo {
    pub network: StellarNetwork,
    pub display_name: String,
    pub rpc_url: String,
    pub horizon_url: String,
    pub network_passphrase: String,
    pub color: String,
    pub is_mainnet: bool,
    pub is_testnet: bool,
}

/// Get current network information
#[utoipa::path(
    get,
    path = "/api/network/info",
    responses(
        (status = 200, description = "Current network information", body = NetworkInfo),
        (status = 500, description = "Internal server error")
    ),
    tag = "Network"
)]
pub async fn get_network_info() -> Result<Json<NetworkInfo>, StatusCode> {
    let network_config = NetworkConfig::from_env();

    let network_info = NetworkInfo {
        network: network_config.network,
        display_name: network_config.display_name().to_string(),
        rpc_url: network_config.rpc_url.clone(),
        horizon_url: network_config.horizon_url.clone(),
        network_passphrase: network_config.network_passphrase.clone(),
        color: network_config.color().to_string(),
        is_mainnet: network_config.is_mainnet(),
        is_testnet: network_config.is_testnet(),
    };

    Ok(Json(network_info))
}

/// Get available networks
#[utoipa::path(
    get,
    path = "/api/network/available",
    responses(
        (status = 200, description = "List of available networks", body = Vec<NetworkInfo>),
        (status = 500, description = "Internal server error")
    ),
    tag = "Network"
)]
pub async fn get_available_networks() -> Json<Vec<NetworkInfo>> {
    let networks = vec![
        NetworkConfig::for_network(StellarNetwork::Mainnet),
        NetworkConfig::for_network(StellarNetwork::Testnet),
    ];

    let network_infos = networks
        .into_iter()
        .map(|config| NetworkInfo {
            network: config.network,
            display_name: config.display_name().to_string(),
            rpc_url: config.rpc_url.clone(),
            horizon_url: config.horizon_url.clone(),
            network_passphrase: config.network_passphrase.clone(),
            color: config.color().to_string(),
            is_mainnet: config.is_mainnet(),
            is_testnet: config.is_testnet(),
        })
        .collect();

    Json(network_infos)
}

/// `POST /network/switch` — removed (#2993).
///
/// The Stellar network is a deployment-level setting (`STELLAR_NETWORK` /
/// `NetworkConfig::from_env`), not something a client can change at runtime.
/// The old endpoint returned 200 and changed nothing, so clients believed the
/// network had switched. It now answers `410 Gone` and points callers at the
/// read-only endpoints; to use another network, call that network's
/// deployment. Not advertised in OpenAPI.
pub async fn switch_network_gone() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::GONE,
        Json(serde_json::json!({
            "error": "network_switch_removed",
            "message": "Runtime network switching is not supported. The network is fixed per deployment; \
                        use GET /api/v1/network/info to see it and GET /api/v1/network/available for the \
                        endpoints of each network's deployment.",
        })),
    )
}

/// Create network routes
pub fn routes() -> Router {
    Router::new()
        .route("/info", get(get_network_info))
        .route("/available", get(get_available_networks))
        .route("/switch", post(switch_network_gone))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_get_network_info() {
        let _guard = crate::lock_env_test();
        let result = get_network_info().await;
        assert!(result.is_ok());

        let network_info = result.unwrap().0;
        assert!(!network_info.display_name.is_empty());
        assert!(!network_info.rpc_url.is_empty());
        assert!(!network_info.horizon_url.is_empty());
    }

    #[tokio::test]
    async fn test_get_available_networks() {
        let _guard = crate::lock_env_test();
        let result = get_available_networks().await;
        let networks = result.0;

        assert_eq!(networks.len(), 2);
        assert!(networks.iter().any(|n| n.is_mainnet));
        assert!(networks.iter().any(|n| n.is_testnet));
    }

    #[tokio::test]
    async fn test_switch_network_is_gone() {
        let (status, body) = switch_network_gone().await;
        assert_eq!(status, StatusCode::GONE);
        assert_eq!(body.0["error"], "network_switch_removed");
    }
}
