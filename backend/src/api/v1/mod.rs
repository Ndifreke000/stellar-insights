use crate::api::{
    account_merges, anchors, cache_stats, corridors, cost_calculator, digest, fee_bump,
    liquidity_pools, metrics, oauth, price_feed as price_feed_api, rpc, sep24_proxy, webhooks,
};
use crate::auth_middleware::auth_middleware;
use crate::cache::CacheManager;
use crate::database::Database;
use crate::handlers::job_monitoring;
use crate::ip_whitelist_middleware::IpWhitelistConfig;
use crate::middleware::api_versioning::{
    api_versioning_middleware, ApiVersionPolicy, ApiVersionSummary,
};
use crate::middleware::batch_endpoints::{batch_http_handler, BatchDispatcher, BatchHandlerState};
use crate::middleware::field_selection_parameter::{
    field_selection_middleware, FieldSelectionParameter,
};
use crate::models::batch_endpoints::BatchConfig;
use crate::models::field_selection_parameter::FieldSelectionConfig;
use crate::rate_limit::{api_key_rate_limit_middleware, rate_limit_middleware, RateLimiter};
use crate::rpc::StellarRpcClient;
use crate::services::account_merge_detector::AccountMergeDetector;
use crate::services::fee_bump_tracker::FeeBumpTrackerService;
use crate::services::liquidity_pool_analyzer::LiquidityPoolAnalyzer;
use crate::services::price_feed::PriceFeedClient;
use crate::state::AppState;
use axum::{
    middleware,
    routing::{get, post, put},
    Json, Router,
};
use std::sync::Arc;
use tower_http::cors::CorsLayer;

/// SEP-10 service built from `SEP10_SERVER_PUBLIC_KEY` and
/// `SEP10_HOME_DOMAIN`, or `None` (with a warning) when they are not usable,
/// so a missing wallet-auth config disables those routes instead of aborting
/// startup.
fn sep10_service_from_env(
    cache: &CacheManager,
) -> Option<Arc<crate::auth::sep10_simple::Sep10Service>> {
    let server_public_key = std::env::var("SEP10_SERVER_PUBLIC_KEY").ok()?;
    let home_domain =
        std::env::var("SEP10_HOME_DOMAIN").unwrap_or_else(|_| "localhost".to_string());
    let network_passphrase = std::env::var("STELLAR_NETWORK_PASSPHRASE")
        .unwrap_or_else(|_| crate::network::NetworkConfig::from_env().network_passphrase);

    // #2982 — challenges are real transactions signed by the server key.
    let Ok(server_secret) = std::env::var("SEP10_SERVER_SECRET") else {
        tracing::warn!(
            "SEP-10 disabled, wallet-authenticated routes not mounted: SEP10_SERVER_SECRET is not set"
        );
        return None;
    };
    let horizon_url = crate::network::NetworkConfig::from_env().horizon_url;

    match crate::auth::sep10_simple::Sep10Service::new(
        server_public_key,
        network_passphrase,
        home_domain,
        // Challenges and sessions live in Redis. Without a connection the
        // service fails closed, so wallet sign-in only works with REDIS_URL.
        cache.redis_handle(),
    )
    .and_then(|service| service.with_signing_secret(&server_secret))
    .map(|service| {
        let service = service.with_horizon_url(horizon_url);
        match std::env::var("SEP10_WEB_AUTH_DOMAIN") {
            Ok(domain) if !domain.trim().is_empty() => {
                service.with_web_auth_domain(domain.trim().to_string())
            }
            _ => service,
        }
    }) {
        Ok(service) => Some(Arc::new(service)),
        Err(error) => {
            tracing::warn!("SEP-10 disabled, wallet-authenticated routes not mounted: {error}");
            None
        }
    }
}

/// Job monitoring routes
fn job_monitoring_routes(pool: sqlx::SqlitePool) -> Router {
    Router::new()
        .route("/status", get(job_monitoring::get_job_status))
        .route("/health", get(job_monitoring::get_job_health))
        .route("/metrics", get(job_monitoring::get_job_metrics))
        .with_state(Arc::new(Database::new(pool)))
}

async fn get_api_version() -> Json<ApiVersionSummary> {
    Json(ApiVersionPolicy::default().version_summary())
}

async fn v2_not_implemented() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "message": "API v2 is reserved for future releases",
        "status": "not_implemented"
    }))
}

fn v2_routes() -> Router {
    Router::new()
        .route("/status", get(v2_not_implemented))
        // Catch-all: return a structured JSON "not implemented" response for any
        // /api/v2/* path that doesn't exist yet, rather than a bare 404. This
        // prevents clients from getting a confusing empty response while v2 is
        // still a stub. See docs/API_V2_COVERAGE_1864.md for full gap analysis.
        .fallback(v2_not_implemented)
}

pub fn routes(
    app_state: AppState,
    cached_state: (
        Arc<Database>,
        Arc<CacheManager>,
        Arc<StellarRpcClient>,
        Arc<PriceFeedClient>,
    ),
    rpc_client: Arc<StellarRpcClient>,
    fee_bump_tracker: Arc<FeeBumpTrackerService>,
    account_merge_detector: Arc<AccountMergeDetector>,
    lp_analyzer: Arc<LiquidityPoolAnalyzer>,
    price_feed: Arc<PriceFeedClient>,
    rate_limiter: Arc<RateLimiter>,
    cors: CorsLayer,
    pool: sqlx::SqlitePool,
    cache: Arc<CacheManager>,
) -> Router {
    // 1. Cached routes
    let cached_routes = Router::new()
        .route("/anchors", get(anchors::get_anchors))
        .route("/corridors", get(corridors::list_corridors))
        .route(
            "/corridors/{corridor_key}",
            get(corridors::get_corridor_detail),
        )
        .route(
            "/corridors/{corridor_key}/failures",
            get(corridors::get_corridor_failures),
        )
        // Pre-payment check for off-ramps: public and read-only so an
        // integrator can try it before taking an API key.
        .route(
            "/preflight",
            get(crate::api::preflight::preflight_get).post(crate::api::preflight::preflight_post),
        )
        .route(
            "/preflight/batch",
            post(crate::api::preflight::preflight_batch),
        )
        .with_state(cached_state);

    // 2. Public anchor routes
    let public_anchor_routes = Router::new()
        .route("/health", get(crate::handlers::health_check))
        .route("/livez", get(crate::handlers::probes::livez))
        .route("/readyz", get(crate::handlers::probes::readyz))
        .route("/db/pool-metrics", get(crate::handlers::pool_metrics))
        .route("/anchors/{id}", get(anchors::get_anchor))
        .route(
            "/anchors/account/{stellar_account}",
            get(anchors::get_anchor_by_account),
        )
        .route("/anchors/{id}/assets", get(anchors::get_anchor_assets))
        .route("/anchors/{id}/score", get(anchors::get_anchor_health_score))
        .route(
            "/anchors/{id}/settlement-stages",
            get(anchors::get_anchor_settlement_stages),
        )
        .route(
            "/toml/validate",
            axum::routing::post(anchors::validate_toml_content),
        )
        .route(
            "/toml/validate/{domain}",
            get(anchors::validate_toml_domain),
        )
        .route("/analytics/muxed", get(anchors::get_muxed_analytics))
        .route("/db/slow-queries", get(crate::handlers::slow_queries))
        .route("/db/index-report", get(crate::handlers::index_report))
        .with_state(app_state.clone());

    // 2b. Export routes (#1784) — handlers already existed but were never
    // mounted, so CSV/Excel export was unreachable from the API.
    let export_routes = Router::new()
        .route(
            "/export/corridors",
            get(crate::api::export::export_corridors),
        )
        .route("/export/anchors", get(crate::api::export::export_anchors))
        .route("/export/payments", get(crate::api::export::export_payments))
        .with_state(app_state.clone());

    // Protected routes require JWT; per-API-key limits apply after auth resolves.
    let protected_routes = Router::new()
        .route("/anchors", axum::routing::post(anchors::create_anchor))
        .route("/anchors/{id}/metrics", put(anchors::update_anchor_metrics))
        .route(
            "/anchors/{id}/assets",
            axum::routing::post(anchors::create_anchor_asset),
        )
        .route(
            "/corridors",
            axum::routing::post(corridors::create_corridor),
        )
        .route(
            "/corridors/{id}/metrics-from-transactions",
            put(corridors::update_corridor_metrics_from_transactions),
        )
        .with_state(app_state.clone())
        .layer(middleware::from_fn_with_state(
            rate_limiter.clone(),
            api_key_rate_limit_middleware,
        ))
        .layer(middleware::from_fn(auth_middleware));

    let protected_webhook_routes = Router::new()
        .nest("/webhooks", webhooks::routes(pool.clone()))
        .layer(middleware::from_fn(auth_middleware));

    // GDPR endpoints — require auth; mounted at /api/gdpr. Feature-gated,
    // off by default (see issue #2659) — falls back to an empty router so
    // the `.merge(gdpr_routes)` call below doesn't need its own cfg.
    #[cfg(feature = "gdpr")]
    let gdpr_routes = Router::new()
        .nest("/gdpr", crate::api::gdpr::routes(pool.clone()))
        .layer(middleware::from_fn(auth_middleware));
    #[cfg(not(feature = "gdpr"))]
    let gdpr_routes: Router = Router::new();

    // 4. RPC routes
    let rpc_routes = Router::new()
        .route("/rpc/health", get(rpc::rpc_health_check))
        .route("/rpc/ledger/latest", get(rpc::get_latest_ledger))
        .route("/rpc/payments", get(rpc::get_payments))
        .route(
            "/rpc/payments/account/{account_id}",
            get(rpc::get_account_payments),
        )
        .route("/rpc/trades", get(rpc::get_trades))
        .route("/rpc/orderbook", get(rpc::get_order_book))
        .with_state(Arc::clone(&rpc_client));

    // 5. Special service routes
    let service_routes = Router::new()
        .nest("/fee-bumps", fee_bump::routes(fee_bump_tracker))
        .nest(
            "/account-merges",
            account_merges::routes(account_merge_detector),
        )
        .nest("/liquidity-pools", liquidity_pools::routes(lp_analyzer))
        .nest("/prices", price_feed_api::routes(price_feed.clone()))
        .nest("/cost-calculator", cost_calculator::routes(price_feed))
        .nest("/cache/stats", cache_stats::routes(cache.clone()))
        .nest("/metrics", metrics::routes(cache.clone()))
        .nest(
            "/analytics",
            crate::api::analytics_dashboard::routes(app_state.clone()),
        )
        .nest(
            "/analytics",
            crate::api::failed_payments::routes(app_state.clone()),
        )
        .nest(
            "/analytics",
            crate::api::settlement_distribution::routes(app_state.clone()),
        )
        .nest(
            "/corridor-alerts",
            crate::api::corridor_alerts::public_router().with_state(app_state.clone()),
        )
        .nest(
            "/notifications",
            crate::api::device_tokens::routes(pool.clone()),
        )
        .nest("/jobs", job_monitoring_routes(pool.clone()));

    // Per-user corridor alert configs/events. Their handlers extract
    // AuthUser, which only auth_middleware provides; mounted without it
    // (as part of service_routes) every one of them returned 401 even for
    // a valid bearer token.
    let corridor_alert_routes = Router::new()
        .nest(
            "/corridor-alerts",
            crate::api::corridor_alerts::protected_router().with_state(app_state.clone()),
        )
        .layer(middleware::from_fn(auth_middleware));

    // Replay control (start/list/inspect/delete replay sessions, cleanup
    // checkpoints) — the handlers existed in crate::api::replay_handlers but
    // nothing mounted them (see #2660: same "handlers exist, never wired"
    // pattern as the auth/analytics/trustline groups elsewhere in this
    // file). Gated behind auth_middleware like protected_routes above,
    // since these start background jobs and delete data.
    let replay_routes = Router::new()
        .nest(
            "/replay",
            crate::api::replay_handlers::routes(app_state.clone()),
        )
        .layer(middleware::from_fn(auth_middleware));

    // 5b. Read-only reference modules. Their handlers and OpenAPI entries
    // existed but nothing mounted them, so the SDKs and the MCP plugin got
    // 404s for documented endpoints.
    let trustline_analyzer = Arc::new(crate::services::trustline_analyzer::TrustlineAnalyzer::new(
        pool.clone(),
        Arc::clone(&rpc_client),
    ));
    // #2666 — nothing previously called `sync_assets`/`take_snapshots`, so
    // the trustline endpoints below always queried empty tables. Keep them
    // fresh: re-sync from Horizon hourly, roll a snapshot for the growth
    // chart once a day. `routes()` runs once at startup, so this spawns
    // exactly one background loop per process.
    let _trustline_sync_handle = trustline_analyzer.spawn(3_600, 86_400);

    // Quests/achievements (gamification) — feature-gated, off by default
    // (see issue #2659); falls back to an empty router so the `.merge()`
    // below doesn't need its own cfg.
    #[cfg(feature = "quests")]
    let achievements_routes =
        Router::new().nest("/achievements", crate::api::achievements::routes());
    #[cfg(not(feature = "quests"))]
    let achievements_routes: Router = Router::new();
    let reference_routes = Router::new()
        // The network is fixed per deployment; `POST /network/switch` returns
        // 410 Gone so clients are not told a no-op succeeded (#2993).
        .route("/network/info", get(crate::api::network::get_network_info))
        .route(
            "/network/switch",
            axum::routing::post(crate::api::network::switch_network_gone),
        )
        .route(
            "/network/available",
            get(crate::api::network::get_available_networks),
        )
        .merge(achievements_routes)
        // Public snapshot integrity checks (#2597): read-only, no auth.
        .nest(
            "/snapshots",
            crate::api::snapshots::verify_routes(pool.clone()),
        )
        .nest(
            "/assets",
            crate::api::asset_verification::routes(pool.clone()),
        )
        .nest(
            "/trustlines",
            crate::api::trustlines::routes(trustline_analyzer),
        );

    // 5c. Governance: reads are public, writes need a SEP-10 wallet session.
    // Feature-gated, off by default (see issue #2659) — falls back to an
    // empty router so the `.merge(governance_routes)` call below doesn't
    // need its own cfg.
    let sep10_service = sep10_service_from_env(&cache);
    #[cfg(feature = "governance")]
    let governance_routes = sep10_service.clone().map_or_else(Router::new, |sep10| {
        let governance_service = Arc::new(crate::services::governance::GovernanceService::new(
            app_state.db.clone(),
            cache.clone(),
        ));
        Router::new().nest(
            "/governance",
            crate::api::governance::routes(governance_service, sep10),
        )
    });
    #[cfg(not(feature = "governance"))]
    let governance_routes: Router = Router::new();

    // 5c-ii. API key management. Keys belong to the SEP-10 wallet that
    // created them; a key sent as `Authorization: Bearer si_live_...` puts the
    // caller on its own rate-limit tier (see rate_limit_middleware).
    let api_key_routes = sep10_service.clone().map_or_else(Router::new, |sep10| {
        Router::new().nest(
            "/api-keys",
            crate::api::api_keys::routes(app_state.db.clone(), sep10),
        )
    });

    // 5c-iii. Paid plan, settled in USDC on Stellar. Enabled by
    // PAYRAIDER_TREASURY_ACCOUNT; the plan endpoint reports 503 otherwise.
    let billing_routes = sep10_service.clone().map_or_else(Router::new, |sep10| {
        let state = crate::api::billing::BillingState {
            pool: pool.clone(),
            config: crate::billing::BillingConfig::from_env().map(Arc::new),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .unwrap_or_default(),
        };
        Router::new().nest("/billing", crate::api::billing::routes(state, sep10))
    });

    // 5c-iv. Multi-signature transaction coordination, behind SEP-10.
    let transaction_routes = sep10_service.clone().map_or_else(Router::new, |sep10| {
        Router::new().nest(
            "/transactions",
            crate::api::transactions::routes(app_state.clone(), sep10),
        )
    });

    // 5d. SEP-10 wallet auth (challenge, verify, logout). The module's routes
    // carry absolute /api/sep10 paths, so it is merged at the root below.
    let sep10_routes = sep10_service
        .clone()
        .map_or_else(Router::new, crate::api::sep10::routes);

    // 5e. Alert rules and history are per-user, so they sit behind the JWT.
    let alert_routes = Router::new()
        .nest(
            "/alerts",
            crate::api::alerts::router().with_state(app_state.clone()),
        )
        .layer(middleware::from_fn(auth_middleware));

    // 5f. Per-user UI preferences (dashboard layout etc.), JWT only.
    let preference_routes = crate::api::user_preferences::routes(pool.clone())
        .layer(middleware::from_fn(auth_middleware));

    // 5g. Admin API traffic overview (admin JWT).
    let api_analytics_routes = crate::api::api_analytics::routes(app_state.db.clone())
        .layer(middleware::from_fn(auth_middleware));

    // 6. OAuth routes
    let oauth_routes = oauth::routes(pool.clone());

    // 7. Email digest routes (#2130) — auth-gated: triggering a send is an
    // operator action, not something an anonymous caller should be able to do.
    let digest_routes = Router::new()
        .nest(
            "/digest",
            digest::routes(digest::scheduler_from_env(
                cache.clone(),
                Arc::clone(&rpc_client),
            )),
        )
        .layer(middleware::from_fn(auth_middleware));

    // 8. Admin IP whitelist routes (#2219). This previously had no
    // auth_middleware layer at all -- the comment referenced #2219 as
    // though it required auth, but nothing enforced it; each handler had a
    // "TODO: Verify admin auth" that was never followed up. Added the same
    // layer every other protected group here uses.
    let ip_whitelist_service = Arc::new(crate::admin_ip_whitelist::IpWhitelistService::new(
        pool.clone(),
    ));
    let admin_ip_whitelist_routes = Router::new()
        .nest(
            "/admin/ip-whitelist",
            crate::api::admin_ip_whitelist::routes(ip_whitelist_service),
        )
        .layer(middleware::from_fn(auth_middleware));

    // 9. Admin audit log routes (#2219). Like admin_ip_whitelist_routes
    // above, this had no auth_middleware layer -- query_audit_log and
    // verify_audit_log_integrity took no auth extractor at all, so anyone
    // could read the audit log or trigger integrity checks unauthenticated.
    let audit_logger = Arc::new(crate::admin_audit_log::AdminAuditLogger::new(pool.clone()));
    let audit_log_routes = Router::new()
        .nest(
            "/admin/audit-log",
            crate::api::audit_log::routes(audit_logger),
        )
        .layer(middleware::from_fn(auth_middleware));

    // 10. 2FA routes (#2219). Previously built with
    // CryptoService::new_for_tests() -- a hardcoded key baked into source,
    // used to encrypt every user's TOTP secret in every deployment
    // regardless of environment config. Now sourced from the real
    // ENCRYPTION_KEY (Vault or env), same as jwt_secret is resolved below.
    let crypto = crate::crypto::CryptoService::from_env();
    let twofa_service = Arc::new(crate::twofa::TwoFAService::new(pool.clone(), crypto));
    let twofa_routes = Router::new().nest("/auth/2fa", crate::api::twofa::routes(twofa_service));

    // 11. Login/refresh/logout/session-management routes. AuthService was
    // never constructed anywhere in this codebase before, so this whole
    // group (crate::api::auth) was unreachable dead code -- not merged into
    // any router. redis_connection is optional at the type level
    // (Option<MultiplexedConnection>, see auth.rs's own `if let Some`
    // usage) and only affects a fast-path cache in login/refresh/logout, so
    // None here doesn't reduce correctness of session management.
    let auth_service = Arc::new(crate::auth::AuthService::new(
        Arc::new(tokio::sync::RwLock::new(None)),
        pool.clone(),
    ));
    let auth_routes = crate::api::auth::routes(auth_service.clone());

    let field_selection = Arc::new(FieldSelectionParameter::new(FieldSelectionConfig::default()));
    let version_policy = Arc::new(ApiVersionPolicy::default());
    let admin_ip_whitelist = IpWhitelistConfig::from_env().ok().map(Arc::new);
    let jwt_secret_ext = crate::auth_middleware::JwtSecret(Arc::from(auth_service.jwt_secret()));
    let revocation_store_ext =
        crate::auth_middleware::TokenRevocationStore(Arc::new(auth_service.db_pool().clone()));

    // V1 router (mounted at /api/v1 and also preserved at root for compatibility)
    let v1_router = Router::new()
        .merge(cached_routes)
        .merge(public_anchor_routes)
        .merge(export_routes)
        .merge(protected_routes)
        .merge(protected_webhook_routes)
        .merge(gdpr_routes)
        .merge(rpc_routes)
        .merge(service_routes)
        .merge(reference_routes)
        .merge(governance_routes)
        .merge(api_key_routes)
        .merge(billing_routes)
        .merge(transaction_routes)
        .merge(alert_routes)
        .merge(preference_routes)
        .merge(api_analytics_routes)
        .merge(oauth_routes)
        .merge(digest_routes)
        .merge(admin_ip_whitelist_routes)
        .merge(auth_routes)
        .merge(audit_log_routes)
        .merge(twofa_routes)
        .merge(replay_routes)
        .merge(corridor_alert_routes)
        // Unified search (public, read-only).
        .merge(crate::api::search::routes(app_state.clone()))
        // Trends, anomalies and health scores from stored hourly aggregates.
        .merge(crate::api::corridor_insights::routes(app_state.clone()))
        .merge(crate::api::corridor_report::routes(app_state.clone()))
        .layer(middleware::from_fn_with_state(
            field_selection.clone(),
            field_selection_middleware,
        ))
        // auth_middleware (layered on protected_routes, protected_webhook_routes,
        // gdpr_routes, digest_routes, admin_ip_whitelist_routes,
        // audit_log_routes, and the protected half of auth_routes, above)
        // requires these two
        // extensions to be present on the request or it fails every
        // request. Nothing constructed them anywhere in this codebase
        // before this -- every one of those "protected" groups would 500
        // (Extension rejection), not 401, on every call. Applied here so
        // one Extension layer covers all of them via the merged router.
        .layer(axum::Extension(jwt_secret_ext.clone()))
        .layer(axum::Extension(revocation_store_ext.clone()))
        .layer(axum::Extension(rate_limiter.clone()));

    // Sub-router executed for each sub-request inside POST /api/v1/batch.
    // Built from v1_router WITHOUT the /batch route itself so recursive batch
    // calls are structurally impossible and every sub-request traverses the
    // exact same auth, RBAC, versioning, and field-selection middleware stack.
    let batch_sub_router = Router::new()
        .nest("/api/v1", v1_router.clone())
        .nest("/api/v2", v2_routes())
        .nest("/api", v1_router.clone())
        .merge(v1_router.clone())
        .layer(middleware::from_fn_with_state(
            version_policy.clone(),
            api_versioning_middleware,
        ));

    let batch_dispatcher = Arc::new(BatchDispatcher::new(
        BatchConfig::default(),
        rate_limiter.clone(),
        field_selection,
        admin_ip_whitelist,
    ));
    let batch_routes = Router::new()
        .route("/api/v1/batch", post(batch_http_handler))
        .route("/api/batch", post(batch_http_handler))
        .with_state(BatchHandlerState {
            dispatcher: batch_dispatcher,
            sub_router: batch_sub_router,
        })
        .layer(axum::Extension(jwt_secret_ext))
        .layer(axum::Extension(revocation_store_ext));

    // Combine all routes
    Router::new()
        .merge(batch_routes)
        .nest("/api/v1", v1_router.clone())
        .nest("/api/v2", v2_routes())
        .route("/api/version", get(get_api_version))
        .route(
            "/api/metrics/frontend",
            get(crate::observability::frontend_metrics::frontend_metrics_summary)
                .post(crate::observability::frontend_metrics::ingest_frontend_metrics),
        )
        // Preserve existing unversioned endpoints for backward compatibility.
        // This must be nested under "/api", not merged at the bare root -
        // v1_router's own routes have no prefix (e.g. "/anchors"), so a
        // plain `.merge()` here only ever served bare paths like `/anchors`
        // while the documented contract (openapi.json, the Postman
        // collection, and both the TypeScript and Python SDKs) all call
        // `/api/anchors`. Every unversioned SDK request was 404ing until
        // this was nested under "/api" instead.
        .nest("/api", v1_router.clone())
        .merge(v1_router)
        // SEP-24 proxy routes are mounted separately because the callback
        // endpoint manages its own per-origin CORS headers dynamically
        // (the anchor home_domain is not known at startup).
        .merge(sep24_proxy::routes())
        .merge(sep10_routes)
        .layer(cors)
        .layer(middleware::from_fn(
            crate::request_id::request_id_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            version_policy,
            api_versioning_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            rate_limiter.clone(),
            api_key_rate_limit_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            rate_limiter,
            rate_limit_middleware,
        ))
}
