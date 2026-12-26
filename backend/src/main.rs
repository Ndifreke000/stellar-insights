use anyhow::Context;
use axum::{
    middleware,
    routing::{get, post},
    Router,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tower_http::{
    compression::{
        predicate::{NotForContentType, Predicate, SizeAbove},
        CompressionLayer, CompressionLevel,
    },
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

use payraider_backend::{
    alerts::AlertManager,
    api::v1::routes,
    backup::{BackupConfig, BackupManager},
    cache::{CacheConfig, CacheManager},
    cors::{build_cors_layer, DEFAULT_ALLOWED_ORIGINS},
    database::{Database, PoolConfig},
    distributed_lock::{instance_id, DistributedLock},
    env_config,
    ingestion::{
        ledger::{LedgerIngestionService, LedgerSourceKind},
        DataIngestionService,
    },
    jobs::backfill::{BackfillJob, BackfillState, GalexieS3Source},
    jobs::{env_flag, JobScheduler},
    leader_election::{spawn_leader_task, DEFAULT_LEASE_TTL},
    middleware::{
        concurrency_limit_middleware, panic_recovery_middleware, ConcurrencyLimitState,
        DatabaseSchemaSeparation, ETagCachingSupport, MobilePaginationEndpoints,
        NetworkAwareRpcClient, NetworkContextMiddleware, PushNotificationRegistration,
        PushNotificationService, ResponseCompression, Sep10ForMobile, WebSocketRealTimeUpdates,
    },
    network::StellarNetwork,
    observability::logging::request_response_logging_middleware,
    observability::metrics as obs_metrics,
    observability::tracing::trace_propagation_middleware,
    rate_limit::RateLimiter,
    request_id::request_id_middleware,
    rpc::StellarRpcClient,
    services::{
        event_indexer::EventIndexer, service_container::ServiceContainer,
        webhook_dispatcher::WebhookDispatcher, webhook_event_service::WebhookEventService,
    },
    shutdown::{
        flush_cache, log_shutdown_summary, shutdown_background_tasks, shutdown_database,
        shutdown_signal, shutdown_websockets, wait_for_signal, ShutdownConfig, ShutdownCoordinator,
    },
    state::AppState,
    websocket::WsState,
};
// Telegram and Slack notification bots are optional: they're excluded from
// the default binary (smaller artifact, smaller attack surface) and only
// compiled in when their feature is explicitly enabled.
#[cfg(feature = "slack-bot")]
use payraider_backend::services::slack_bot::SlackBotService;
#[cfg(feature = "telegram-bot")]
use payraider_backend::telegram::{SubscriptionService, TelegramBot};

const DB_POOL_LOG_INTERVAL: Duration = Duration::from_secs(60);
const DB_POOL_IDLE_LOW_WATERMARK: usize = 2;

/// Default request timeout in seconds
/// Configurable via REQUEST_TIMEOUT_SECONDS env var (range: 5–300). Fixes #2332.
const DEFAULT_REQUEST_TIMEOUT_SECONDS: u64 = 30;
/// Minimum allowed request timeout (prevents misconfiguration)
const MIN_REQUEST_TIMEOUT_SECONDS: u64 = 5;
/// Maximum allowed request timeout (prevents resource exhaustion)
const MAX_REQUEST_TIMEOUT_SECONDS: u64 = 300;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Load .env before anything reads the environment. The tracing subscriber
    // does not exist yet, so keep the outcome and log it once logging is up;
    // a present-but-malformed file aborts startup right here instead of
    // letting the server run with partial configuration.
    let dotenv_status =
        env_config::load_dotenv().context("Failed to load .env - refusing to start")?;

    env_config::validate_env().with_context(|| {
        format!(
            "Environment validation failed - please check your configuration ({})",
            dotenv_status.describe()
        )
    })?;

    let _tracing_guard =
        payraider_backend::observability::tracing::init_tracing("payraider-backend")?;
    env_config::log_dotenv_status(&dotenv_status);
    env_config::log_env_config();
    payraider_backend::observability::metrics::init_metrics();
    tracing::info!(
        instance_id = instance_id(),
        "PayRaider Backend - Initializing Server"
    );

    // Initialize SecretsService (Vault with fallback to environment)
    if let Ok(secrets_service) = payraider_backend::vault::SecretsService::new().await {
        if let Ok(secrets) = secrets_service.get_secrets().await {
            tracing::info!("SecretsService initialized successfully (Vault/env)");
            let _ = secrets;
        }
    }

    let db_url =
        std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite://payraider.db".to_string());
    let pool_config = PoolConfig::from_env();
    let pool = pool_config
        .create_pool(&db_url)
        .await
        .context("Failed to create database pool")?;
    let write_pool = pool_config
        .create_write_pool(&db_url)
        .await
        .context("Failed to create database write pool")?;

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("Failed to run database migrations")?;
    tracing::info!("Database migrations completed successfully");

    let db = Arc::new(Database::with_write_pool(pool.clone(), write_pool));

    // Database pool metrics logger
    let pool_metrics_handle: JoinHandle<()> = {
        let pool_metrics_db = Arc::clone(&db);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(DB_POOL_LOG_INTERVAL);
            loop {
                interval.tick().await;
                let metrics = pool_metrics_db.pool_metrics();
                tracing::info!(
                    pool_size = metrics.size,
                    pool_idle = metrics.idle,
                    pool_active = metrics.active,
                    "Database pool metrics"
                );
                if metrics.idle <= DB_POOL_IDLE_LOW_WATERMARK {
                    tracing::warn!(
                        pool_size = metrics.size,
                        pool_idle = metrics.idle,
                        pool_active = metrics.active,
                        low_watermark = DB_POOL_IDLE_LOW_WATERMARK,
                        "Database pool idle connections are low"
                    );
                }

                let write_metrics = pool_metrics_db.write_pool_metrics();
                tracing::info!(
                    write_pool_size = write_metrics.size,
                    write_pool_idle = write_metrics.idle,
                    write_pool_active = write_metrics.active,
                    "Database write pool metrics"
                );
            }
        })
    };

    // Pool exhaustion monitoring: warn at >90% utilization, update Prometheus gauges
    let pool_exhaustion_handle: JoinHandle<()> = {
        let monitor_pool = pool.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                interval.tick().await;
                let size = monitor_pool.size();
                let idle = monitor_pool.num_idle() as u32;
                let active = size.saturating_sub(idle);
                if size > 0 && active as f64 / size as f64 > 0.9 {
                    tracing::warn!(
                        "Database pool nearly exhausted: {}/{} connections active",
                        active,
                        size
                    );
                    payraider_backend::observability::metrics::record_pool_error("near_exhaustion");
                }
                payraider_backend::observability::metrics::set_pool_connections(
                    active,
                    idle as usize,
                    size,
                );
            }
        })
    };

    // Initialize cache manager
    let cache = Arc::new(
        CacheManager::new(CacheConfig::from_env())
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(
                    "Failed to initialize cache manager, using in-memory fallback: {}",
                    e
                );
                CacheManager::new_in_memory_for_tests(CacheConfig::from_env())
            }),
    );

    // Initialize Stellar RPC Client
    let mock_mode = std::env::var("RPC_MOCK_MODE")
        .unwrap_or_else(|_| "false".to_string())
        .parse::<bool>()
        .unwrap_or(false);

    // Respect STELLAR_NETWORK rather than hardcoding mainnet — a testnet
    // deployment must not silently issue RPC calls against mainnet.
    let stellar_network = std::env::var("STELLAR_NETWORK")
        .ok()
        .and_then(|s| s.parse::<StellarNetwork>().ok())
        .unwrap_or(StellarNetwork::Mainnet);

    let rpc_client = Arc::new(
        StellarRpcClient::try_new_with_network(stellar_network, mock_mode)
            .context("Failed to build Stellar RPC HTTP client")?,
    );

    let ws_state = Arc::new(WsState::new());
    ws_state.spawn_redis_subscriber();
    let ingestion = Arc::new(DataIngestionService::new(rpc_client.clone(), db.clone()));

    let app_state = AppState::new(
        db.clone(),
        cache.clone(),
        ws_state.clone(),
        Arc::clone(&ingestion),
        rpc_client.clone(),
    );

    // Build all services via the container (dependency injection)
    let services = ServiceContainer::build(
        pool.clone(),
        rpc_client.clone(),
        ws_state.clone(),
        db.clone(),
    );

    // Extract services from container for use
    let fee_bump_tracker = services.fee_bump_tracker;
    let account_merge_detector = services.account_merge_detector;
    let lp_analyzer = services.lp_analyzer;
    let price_feed = services.price_feed.clone();

    // Start the realtime broadcaster background task
    let mut broadcaster = services.realtime_broadcaster;
    let broadcaster_handle = tokio::spawn(async move {
        broadcaster.start().await;
    });
    tracing::info!("Realtime broadcaster service started");

    // Initialize new middleware components (lightweight registration)
    let _network_context_middleware = NetworkContextMiddleware::new();
    let _network_aware_rpc_client = NetworkAwareRpcClient::new(Default::default());
    let _mobile_pagination_endpoints = MobilePaginationEndpoints::new(Default::default());
    let _database_schema_separation = DatabaseSchemaSeparation::new(Default::default());
    let _websocket_real_time_updates = WebSocketRealTimeUpdates::new(Default::default());
    let _etag_caching_support = ETagCachingSupport::new(Default::default());
    let _response_compression = ResponseCompression::new(
        payraider_backend::models::response_compression::CompressionConfig::from_env(),
    );
    if let Err(e) = _response_compression.validate() {
        tracing::warn!("Response compression config invalid: {}", e);
    }

    let _push_notification_service = PushNotificationService::new(
        payraider_backend::models::push_notification_service::Config::default(),
    );
    tracing::info!("Push notification service initialized");

    // Initialize SEP-10 for mobile (issue #1376)
    let _sep10_for_mobile =
        Sep10ForMobile::new(payraider_backend::models::sep10_for_mobile::Config::default());
    tracing::info!("SEP-10 for mobile initialized");

    // Initialize push notification registration (issue #1377)
    let _push_notification_registration = PushNotificationRegistration::new(
        payraider_backend::models::push_notification_registration::Config::default(),
    );
    tracing::info!("Push notification registration initialized");

    let cached_state = (
        db.clone(),
        cache.clone(),
        rpc_client.clone(),
        price_feed.clone(),
    );

    let backup_config = BackupConfig::from_env();
    if backup_config.enabled {
        let backup_manager = Arc::new(BackupManager::new(backup_config));

        // Spawn the backup scheduler (runs daily at configured hour)
        std::mem::drop(Arc::clone(&backup_manager).spawn_scheduler());

        // Spawn the restore drill job (runs nightly at 4 AM UTC to verify backups)
        std::mem::drop(backup_manager.spawn_restore_drill());

        tracing::info!("Backup scheduler enabled with restore drill verification");
    }

    // GDPR erasure: execute confirmed deletion requests once their
    // scheduled_deletion_at passes. Per-store steps + certificate are
    // persisted by services::erasure.
    let erasure_service = Arc::new(payraider_backend::services::erasure::ErasureService::new(
        pool.clone(),
    ));
    std::mem::drop(erasure_service.spawn_scheduler());
    tracing::info!("GDPR erasure scheduler enabled");

    // Build the backfill job (shared state allows the status endpoint to read progress)
    let backfill_state = Arc::new(tokio::sync::RwLock::new(BackfillState::default()));
    let event_indexer_for_backfill =
        Arc::new(EventIndexer::for_network(db.clone(), stellar_network));
    let mut backfill_job = BackfillJob::new(
        event_indexer_for_backfill,
        rpc_client.clone(),
        backfill_state,
    );
    // Ranges older than RPC retention are read from a Galexie ledger-meta
    // export when GALEXIE_BUCKET_URL is set (#2984).
    if let Some(galexie) = GalexieS3Source::from_env() {
        tracing::info!(bucket = %galexie.bucket_url, "Galexie historical backfill source enabled");
        backfill_job = backfill_job.with_historical_source(Arc::new(galexie));
    }
    let backfill_job = Arc::new(backfill_job);

    let rate_limiter = Arc::new(
        RateLimiter::new_with_db(Some(pool.clone()))
            .await
            .context("Failed to initialize rate limiter")?,
    );

    // Concurrency limiter — caps in-flight requests to prevent 500s under spike load
    let concurrency_state = ConcurrencyLimitState::from_env();
    tracing::info!(
        max_in_flight = concurrency_state.current(),
        "Concurrency limit initialized (MAX_IN_FLIGHT_REQUESTS env var, default 500)"
    );

    // Configure rate limits for expensive operations
    use payraider_backend::rate_limit::{ClientRateLimits, RateLimitConfig};

    // Export endpoints (CSV/Excel generation)
    rate_limiter
        .register_endpoint(
            "/api/export/csv".to_string(),
            RateLimitConfig {
                requests_per_minute: 5,
                whitelist_ips: vec![],
                client_limits: Some(ClientRateLimits {
                    authenticated: 10,
                    premium: 20,
                    anonymous: 5,
                }),
            },
        )
        .await;

    rate_limiter
        .register_endpoint(
            "/api/export/excel".to_string(),
            RateLimitConfig {
                requests_per_minute: 5,
                whitelist_ips: vec![],
                client_limits: Some(ClientRateLimits {
                    authenticated: 10,
                    premium: 20,
                    anonymous: 5,
                }),
            },
        )
        .await;

    // Analytics aggregation queries
    rate_limiter
        .register_endpoint(
            "/api/analytics".to_string(),
            RateLimitConfig {
                requests_per_minute: 20,
                whitelist_ips: vec![],
                client_limits: Some(ClientRateLimits {
                    authenticated: 40,
                    premium: 100,
                    anonymous: 20,
                }),
            },
        )
        .await;

    // RPC proxy endpoints
    rate_limiter
        .register_endpoint(
            "/api/rpc".to_string(),
            RateLimitConfig {
                requests_per_minute: 100,
                whitelist_ips: vec![],
                client_limits: Some(ClientRateLimits {
                    authenticated: 200,
                    premium: 500,
                    anonymous: 100,
                }),
            },
        )
        .await;

    // Cross-replica coordination (Redis). Without REDIS_URL this runs in
    // single-instance mode and every singleton task runs locally.
    let cluster_lock = DistributedLock::shared().await;
    tracing::info!(
        distributed = cluster_lock.is_distributed(),
        "Cluster coordination initialized"
    );

    // The webhook dispatcher must run on exactly one replica, otherwise every
    // replica would pick up the same pending events and deliver them N times.
    let webhook_dispatcher_handle: JoinHandle<()> = {
        let webhook_pool = pool.clone();
        let max_restarts: u32 = std::env::var("WEBHOOK_DISPATCHER_MAX_RESTARTS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(10);
        spawn_leader_task(
            Arc::clone(&cluster_lock),
            "webhook-dispatcher",
            DEFAULT_LEASE_TTL,
            move || {
                let webhook_pool = webhook_pool.clone();
                async move {
                    let mut restarts: u32 = 0;
                    loop {
                        let mut dispatcher = WebhookDispatcher::new(webhook_pool.clone());
                        match dispatcher.run().await {
                            Ok(()) => {
                                tracing::warn!("Webhook dispatcher exited cleanly; restarting");
                            }
                            Err(e) => {
                                restarts += 1;
                                tracing::error!(
                                    restarts,
                                    max_restarts,
                                    error = %e,
                                    "Webhook dispatcher failed"
                                );
                                if restarts >= max_restarts {
                                    tracing::error!(
                                        "Webhook dispatcher exceeded max restarts ({}); giving up",
                                        max_restarts
                                    );
                                    break;
                                }
                            }
                        }
                        // Exponential back-off capped at 60 s before restarting.
                        let backoff_secs = std::cmp::min(2u64.saturating_pow(restarts), 60);
                        tracing::info!("Restarting webhook dispatcher in {}s", backoff_secs);
                        tokio::time::sleep(std::time::Duration::from_secs(backoff_secs)).await;
                    }
                }
            },
        )
    };

    // User alert rules: evaluated against stored hourly aggregates on one
    // replica; fires into alert_history, the owner's webhooks and the
    // WebSocket anomaly feed.
    let alert_rule_engine_handle: JoinHandle<()> = {
        let engine = Arc::new(
            payraider_backend::services::alert_rule_engine::AlertRuleEngine::new(
                db.clone(),
                Some(Arc::clone(&ws_state)),
            ),
        );
        let interval_secs: u64 = std::env::var("ALERT_RULE_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(300);
        spawn_leader_task(
            Arc::clone(&cluster_lock),
            "alert-rule-engine",
            DEFAULT_LEASE_TTL,
            move || {
                let engine = Arc::clone(&engine);
                async move { engine.run(interval_secs).await }
            },
        )
    };

    // #2126 — the alert manager is built with the webhook event service so an
    // alert fans out to every registered webhook. `AlertManager::new` leaves
    // that service unset, which left every webhook-emitting branch in alerts.rs
    // unreachable; nothing in the codebase called `new_with_webhooks`.
    //
    // Constructed unconditionally: webhook delivery for alerts must not depend
    // on whether the optional Telegram bot below happens to be enabled.
    let (alert_manager, _alert_rx) =
        AlertManager::new_with_webhooks(Arc::new(WebhookEventService::new(pool.clone())));
    let alert_manager = Arc::new(alert_manager);

    // Corridor Performance Monitor — evaluates corridor metrics against user
    // alert configs every 60 seconds and triggers alerts when thresholds are breached.
    let (corridor_monitor, _corridor_alert_rx) =
        payraider_backend::services::corridor_performance_monitor::CorridorPerformanceMonitor::new(
            db.clone(),
            alert_manager.clone(),
        );
    let corridor_monitor = Arc::new(corridor_monitor);
    let corridor_monitor_handle = corridor_monitor.spawn(60);
    tracing::info!("Corridor performance monitor started (60s interval)");

    // #2129 — Telegram notification bot.
    //
    // Opt-in twice over: the `telegram-bot` Cargo feature controls whether the
    // bot is compiled into the binary at all (default build excludes it, per
    // #2658), and TELEGRAM_BOT_TOKEN controls whether it starts at runtime
    // when the feature is enabled.
    #[cfg(feature = "telegram-bot")]
    let telegram_handle: Option<JoinHandle<()>> = match std::env::var("TELEGRAM_BOT_TOKEN") {
        Ok(token) if !token.trim().is_empty() => {
            let subscriptions = Arc::new(SubscriptionService::new(pool.clone()));
            let bot = TelegramBot::new(
                &token,
                Arc::clone(&db),
                Arc::clone(&cache),
                Arc::clone(&rpc_client),
                subscriptions,
                &alert_manager,
            );

            // The bot owns its own shutdown receiver; the sender is dropped
            // with the process, which ends the polling and alert loops.
            let (bot_shutdown_tx, bot_shutdown_rx) = tokio::sync::broadcast::channel::<()>(1);
            std::mem::forget(bot_shutdown_tx);

            tracing::info!("Telegram bot enabled");
            Some(tokio::spawn(async move {
                bot.run(bot_shutdown_rx).await;
            }))
        }
        _ => {
            tracing::info!("TELEGRAM_BOT_TOKEN not set; Telegram bot disabled");
            None
        }
    };
    #[cfg(not(feature = "telegram-bot"))]
    let telegram_handle: Option<JoinHandle<()>> = None;

    // Opt-in Slack notifications for corridor and anchor alerts. Same two
    // layers of opt-in as the Telegram bot above: `slack-bot` feature gates
    // compilation, SLACK_WEBHOOK_URL gates whether it runs.
    #[cfg(feature = "slack-bot")]
    let slack_handle: Option<JoinHandle<()>> = match std::env::var("SLACK_WEBHOOK_URL") {
        Ok(webhook_url) if !webhook_url.trim().is_empty() => {
            tracing::info!("Slack notifications enabled");
            Some(tokio::spawn(
                SlackBotService::new(webhook_url, alert_manager.subscribe()).start(),
            ))
        }
        _ => {
            tracing::info!("SLACK_WEBHOOK_URL not set; Slack notifications disabled");
            None
        }
    };
    #[cfg(not(feature = "slack-bot"))]
    let slack_handle: Option<JoinHandle<()>> = None;

    // CORS: allow-list from CORS_ALLOWED_ORIGINS (see `cors` module). A wildcard
    // is only accepted in mock mode; production startup fails on it.
    let cors_origins = std::env::var("CORS_ALLOWED_ORIGINS")
        .unwrap_or_else(|_| DEFAULT_ALLOWED_ORIGINS.to_string());
    let cors = build_cors_layer(&cors_origins, mock_mode)?;

    // Compression configuration
    let compression_min_size: u16 = std::env::var("COMPRESSION_MIN_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1024);

    // COMPRESSION_LEVEL: "fastest", "best", or a numeric quality (0-9). Default: "default".
    let compression_level = match std::env::var("COMPRESSION_LEVEL")
        .unwrap_or_default()
        .to_lowercase()
        .as_str()
    {
        "fastest" => CompressionLevel::Fastest,
        "best" => CompressionLevel::Best,
        s => s
            .parse::<i32>()
            .map(CompressionLevel::Precise)
            .unwrap_or(CompressionLevel::Default),
    };

    tracing::info!(
        "Compression enabled (gzip, brotli) for responses > {} bytes, level={:?}",
        compression_min_size,
        compression_level
    );

    // Request timeout configuration — reads REQUEST_TIMEOUT_SECONDS from env,
    // defaults to 30s, clamped to [5, 300] to prevent misconfiguration.
    let request_timeout_seconds = std::env::var("REQUEST_TIMEOUT_SECONDS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(DEFAULT_REQUEST_TIMEOUT_SECONDS)
        .clamp(MIN_REQUEST_TIMEOUT_SECONDS, MAX_REQUEST_TIMEOUT_SECONDS);

    tracing::info!(
        "Request timeout configured: {}s (env REQUEST_TIMEOUT_SECONDS, range {}-{})",
        request_timeout_seconds,
        MIN_REQUEST_TIMEOUT_SECONDS,
        MAX_REQUEST_TIMEOUT_SECONDS,
    );

    // Request timeout: 408 on exceeded time. WebSocket routes are excluded (see `ws_routes`).
    let timeout_layer = TimeoutLayer::with_status_code(
        axum::http::StatusCode::REQUEST_TIMEOUT,
        Duration::from_secs(request_timeout_seconds),
    );

    // WebSocket routes are excluded from the timeout layer — WS connections
    // are long-lived and must not be killed by the HTTP request timeout.
    let ws_routes = Router::new()
        .route("/ws", payraider_backend::websocket::ws_route())
        .with_state(Arc::clone(&ws_state))
        .layer(cors.clone());

    let base_routes = routes(
        app_state.clone(),
        cached_state,
        rpc_client.clone(),
        fee_bump_tracker,
        account_merge_detector,
        lp_analyzer,
        price_feed.clone(),
        rate_limiter,
        cors,
        pool.clone(),
        cache.clone(),
    );

    // Admin routes (backfill, etc.) — mounted at /admin
    let admin_routes = payraider_backend::api::backfill::routes(backfill_job);

    // ── Consolidated GraphQL API (Issues #2121-#2125) ────────────────────────────
    //
    // The consolidated schema replaces the feature-level `GraphQLAPI` with the
    // full database-backed schema from `graphql/schema.rs`. It includes:
    //   - Query resolvers for all entities (anchors, corridors, payments, etc.)
    //   - Mutation resolvers for create/update/delete operations
    //   - Subscription resolvers for real-time updates via WebSocket (shared
    //     with the native WS handler via ws_state.tx — issue #2794)
    //   - Query complexity/depth limiting via async-graphql
    let graphql_schema =
        payraider_backend::graphql::build_schema(Arc::new(pool.clone()), Arc::clone(&ws_state));
    let graphql_routes = Router::new()
        .route(
            "/graphql",
            post(payraider_backend::graphql::handlers::graphql_handler)
                .get(payraider_backend::graphql::handlers::graphql_playground),
        )
        .route(
            "/graphql/ws",
            get(payraider_backend::graphql::handlers::graphql_ws_handler),
        )
        .route(
            "/graphql/health",
            get(payraider_backend::graphql::handlers::graphql_health_handler),
        )
        .with_state(graphql_schema);

    let app = base_routes
        .nest("/admin", admin_routes)
        .merge(graphql_routes)
        .merge(ws_routes)
        .merge(utoipa_swagger_ui::SwaggerUi::new("/api/docs").url(
            "/api/docs/openapi.json",
            payraider_backend::openapi::full_openapi(),
        ))
        .route(
            "/swagger-ui",
            get(|| async { axum::response::Redirect::permanent("/api/docs/") }),
        )
        .layer(middleware::from_fn(
            payraider_backend::payload_limit::payload_limit_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            db.clone(),
            payraider_backend::api_analytics_middleware::api_analytics_middleware,
        ))
        // Concurrency limiter — rejects excess requests with 503 instead of letting them pile up
        .layer(middleware::from_fn_with_state(
            concurrency_state,
            concurrency_limit_middleware,
        ))
        // Panic recovery — converts handler panics to 500 JSON responses
        .layer(middleware::from_fn(panic_recovery_middleware))
        // trace_propagation_middleware must be inside TraceLayer so a span already
        // exists when it calls set_parent(). In Axum's layer stack the last
        // .layer() is outermost (runs first), so placing trace_propagation_middleware
        // before TraceLayer here means it executes after TraceLayer at runtime.
        .layer(middleware::from_fn(trace_propagation_middleware))
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn(obs_metrics::http_metrics_middleware))
        .layer(middleware::from_fn(request_response_logging_middleware))
        .layer(middleware::from_fn(request_id_middleware))
        // Baseline OWASP security response headers (nosniff, DENY framing, HSTS, CSP for JSON).
        .layer(middleware::from_fn(
            payraider_backend::security_headers::security_headers_middleware,
        ))
        .layer(timeout_layer)
        .layer(
            CompressionLayer::new()
                .gzip(true)
                .br(true)
                .quality(compression_level)
                .compress_when(
                    SizeAbove::new(compression_min_size.into())
                        .and(NotForContentType::IMAGES)
                        .and(NotForContentType::SSE),
                ),
        );

    let port = std::env::var("SERVER_PORT").unwrap_or_else(|_| "8080".to_string());
    let addr = format!("0.0.0.0:{}", port);
    tracing::info!("Server listening on {}", addr);

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    let start_shutdown = std::time::Instant::now();

    // Shutdown coordinator
    let shutdown_coordinator = Arc::new(ShutdownCoordinator::new(ShutdownConfig::from_env()));

    // Periodic refresh jobs (anchor metrics sync, cache invalidation, price
    // feed warm-up). Each job takes a per-job distributed lock, so every
    // replica may run the scheduler. Toggle with JOB_SCHEDULER_ENABLED, or
    // per job with JOB_<NAME>_ENABLED / JOB_<NAME>_INTERVAL_SECONDS.
    let _job_scheduler = env_flag("JOB_SCHEDULER_ENABLED", true).then(|| {
        tracing::info!("Job scheduler started");
        JobScheduler::start(
            db.clone(),
            cache.clone(),
            Arc::clone(&ingestion),
            price_feed.clone(),
        )
    });

    // Ledger ingestion fills `ledgers`/`payments`, which the health check's
    // ledger freshness, aggregation finality and replay read. Off by default:
    // it issues continuous Horizon/RPC calls. Runs on one replica only.
    let ledger_ingestion_handle = env_flag("LEDGER_INGESTION_ENABLED", false).then(|| {
        let interval = Duration::from_secs(
            std::env::var("LEDGER_INGESTION_INTERVAL_SECONDS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(5),
        );
        let batch_size: u32 = std::env::var("LEDGER_INGESTION_BATCH_SIZE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(100);
        let source = LedgerSourceKind::from_config(
            &std::env::var("LEDGER_INGESTION_SOURCE").unwrap_or_default(),
        );
        let service = Arc::new(
            LedgerIngestionService::new(rpc_client.clone(), pool.clone(), stellar_network)
                .with_ledger_source(source)
                .with_shutdown_flag(shutdown_coordinator.shutdown_flag()),
        );
        tracing::info!(?interval, batch_size, "Ledger ingestion enabled");
        spawn_leader_task(
            Arc::clone(&cluster_lock),
            "ledger-ingestion",
            DEFAULT_LEASE_TTL,
            move || {
                let service = Arc::clone(&service);
                async move { service.run_forever(batch_size, interval).await }
            },
        )
    });

    let mut background_tasks: Vec<JoinHandle<()>> = vec![
        pool_metrics_handle,
        pool_exhaustion_handle,
        webhook_dispatcher_handle,
        alert_rule_engine_handle,
        corridor_monitor_handle,
    ];
    if let Some(handle) = telegram_handle {
        background_tasks.push(handle);
    }
    if let Some(handle) = ledger_ingestion_handle {
        background_tasks.push(handle);
    }
    if let Some(handle) = slack_handle {
        background_tasks.push(handle);
    }
    background_tasks.push(broadcaster_handle);

    // Graceful shutdown handler
    let shutdown_handler: JoinHandle<()> = {
        let shutdown_pool = pool.clone();
        let shutdown_cache = cache.clone();
        let shutdown_ws_state = ws_state.clone();
        let coordinator = shutdown_coordinator.clone();
        tokio::spawn(async move {
            wait_for_signal().await;
            coordinator.trigger_shutdown();
            shutdown_websockets(shutdown_ws_state, coordinator.background_task_timeout()).await;
            flush_cache(shutdown_cache, coordinator.background_task_timeout()).await;
            shutdown_database(shutdown_pool, coordinator.db_close_timeout()).await;
        })
    };

    background_tasks.push(shutdown_handler);
    // Clone references needed inside the graceful shutdown future
    let shutdown_pool = pool.clone();
    let shutdown_cache = cache.clone();
    let shutdown_ws_state = ws_state.clone();

    // Connect info is required by the WebSocket handler and rate limiter
    // (client IP); without it `/ws` fails with a missing-extension error.
    let make_service = app.into_make_service_with_connect_info::<std::net::SocketAddr>();
    // Graceful shutdown: SIGTERM/SIGINT handled via shutdown_signal(). In-flight
    // requests are allowed to complete before the server stops. Fixes #2333.
    axum::serve(listener, make_service)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            let coordinator = shutdown_coordinator.clone();
            coordinator.trigger_shutdown();
            shutdown_websockets(shutdown_ws_state, coordinator.background_task_timeout()).await;
            flush_cache(shutdown_cache, coordinator.background_task_timeout()).await;
            shutdown_database(shutdown_pool, coordinator.db_close_timeout()).await;
        })
        .await?;

    shutdown_background_tasks(
        background_tasks,
        ShutdownConfig::from_env().background_task_timeout,
    )
    .await;

    log_shutdown_summary(start_shutdown);
    tracing::info!("Server shutdown complete");
    payraider_backend::observability::tracing::shutdown_tracing();

    Ok(())
}

pub mod data_quality;

#[cfg(test)]
mod data_quality_test;
