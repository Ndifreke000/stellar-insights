use payraider_backend::network::{NetworkConfig, StellarNetwork};

#[test]
fn test_network_config_mainnet() {
    if std::env::var("STELLAR_RPC_URL_MAINNET").is_err() {
        std::env::set_var("STELLAR_RPC_URL_MAINNET", "https://rpc.example.com");
    }
    if std::env::var("STELLAR_HORIZON_URL_MAINNET").is_err() {
        std::env::set_var("STELLAR_HORIZON_URL_MAINNET", "https://horizon.example.com");
    }
    let config = NetworkConfig::for_network(StellarNetwork::Mainnet);

    assert_eq!(config.network, StellarNetwork::Mainnet);
    assert!(config.is_mainnet());
    assert!(!config.is_testnet());
    assert_eq!(config.display_name(), "Stellar Mainnet");
    assert_eq!(config.color(), "#00D4AA");
    assert_eq!(
        config.network_passphrase(),
        "Public Global Stellar Network ; September 2015"
    );
}

#[test]
fn test_network_config_testnet() {
    let config = NetworkConfig::for_network(StellarNetwork::Testnet);

    assert_eq!(config.network, StellarNetwork::Testnet);
    assert!(!config.is_mainnet());
    assert!(config.is_testnet());
    assert_eq!(config.display_name(), "Stellar Testnet");
    assert_eq!(config.color(), "#FF6B35");
    assert_eq!(
        config.network_passphrase(),
        "Test SDF Network ; September 2015"
    );
}

#[test]
fn test_network_parsing() {
    assert_eq!(
        "mainnet".parse::<StellarNetwork>().unwrap(),
        StellarNetwork::Mainnet
    );
    assert_eq!(
        "testnet".parse::<StellarNetwork>().unwrap(),
        StellarNetwork::Testnet
    );
    assert_eq!(
        "MAINNET".parse::<StellarNetwork>().unwrap(),
        StellarNetwork::Mainnet
    );
    assert_eq!(
        "TESTNET".parse::<StellarNetwork>().unwrap(),
        StellarNetwork::Testnet
    );

    assert!("invalid".parse::<StellarNetwork>().is_err());
    assert!("".parse::<StellarNetwork>().is_err());
}

#[test]
fn test_network_display() {
    assert_eq!(StellarNetwork::Mainnet.to_string(), "mainnet");
    assert_eq!(StellarNetwork::Testnet.to_string(), "testnet");
}

#[tokio::test]
async fn test_network_api_endpoints() {
    if std::env::var("STELLAR_RPC_URL_MAINNET").is_err() {
        std::env::set_var("STELLAR_RPC_URL_MAINNET", "https://rpc.example.com");
    }
    if std::env::var("STELLAR_HORIZON_URL_MAINNET").is_err() {
        std::env::set_var("STELLAR_HORIZON_URL_MAINNET", "https://horizon.example.com");
    }
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use payraider_backend::api::network;
    use tower::ServiceExt;

    let app = network::routes();

    // Test get network info
    let response = app
        .clone()
        .oneshot(Request::builder().uri("/info").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    // Test get available networks
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/available")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    // Runtime network switching was removed (#2993): the route answers 410.
    let request_body = r#"{"network": "testnet"}"#;
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/switch")
                .header("content-type", "application/json")
                .body(Body::from(request_body))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::GONE);
}
