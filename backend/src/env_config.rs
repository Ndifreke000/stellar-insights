//! Environment configuration validation and loading
//!
//! This module provides validation for required environment variables
//! and ensures the application fails fast with clear error messages
//! if critical configuration is missing.

use anyhow::Result;
use std::env;
use std::path::{Path, PathBuf};

/// Required environment variables that must be set
const REQUIRED_VARS: &[&str] = &["DATABASE_URL", "ENCRYPTION_KEY", "JWT_SECRET"];

/// Every environment variable this application recognises. Any variable whose
/// name matches one of the prefixes below but that does **not** appear in this
/// list is treated as an unknown or misspelled variable and causes a startup
/// failure (issue #3048).
///
/// Variables not starting with a known prefix (e.g. `HOME`, `PATH`, `TERM`)
/// are silently ignored so that the check is not disrupted by standard OS or
/// shell variables.
///
/// Keep sorted. Every app-prefixed variable the backend reads must be listed,
/// or startup fails when an operator sets it.
const KNOWN_VARS: &[&str] = &[
    "CACHE_ANCHOR_DATA_TTL",
    "CACHE_CORRIDOR_METRICS_TTL",
    "CACHE_DASHBOARD_STATS_TTL",
    "COMPRESSION_ENABLED",
    "COMPRESSION_LEVEL",
    "COMPRESSION_MIN_SIZE",
    "COMPRESSION_MOBILE_ALGORITHM",
    "CORS_ALLOWED_ORIGINS",
    "DATABASE_BACKEND",
    "DATABASE_PASSWORD",
    "DATABASE_URL",
    "DB_BACKEND",
    "DB_BUSY_TIMEOUT_MS",
    "DB_LOG_LEVEL",
    "DB_POOL_CONNECT_TIMEOUT_SECONDS",
    "DB_POOL_IDLE_TIMEOUT_SECONDS",
    "DB_POOL_MAX_CONNECTIONS",
    "DB_POOL_MAX_LIFETIME_SECONDS",
    "DB_POOL_MIN_CONNECTIONS",
    "DB_ROLE",
    "DB_SLOW_QUERY_MS",
    "DB_WRITE_POOL_MAX_CONNECTIONS",
    "ENCRYPTION_KEY",
    "ENCRYPTION_KEY_PREVIOUS",
    "ENCRYPTION_KEY_VERSION",
    "JWT_ACTIVE_KID",
    "JWT_AUDIENCE",
    "JWT_RETIRED_KEYS",
    "JWT_SECRET",
    "MAX_IN_FLIGHT_REQUESTS",
    "PRICE_FEED_API_KEY",
    "PRICE_FEED_CACHE_TTL_SECONDS",
    "PRICE_FEED_MAD_THRESHOLD",
    "PRICE_FEED_MAX_STALENESS_SECONDS",
    "PRICE_FEED_MIN_SOURCES",
    "PRICE_FEED_PROVIDER",
    "PRICE_FEED_REQUEST_TIMEOUT_SECONDS",
    "REDIS_URL",
    "REQUEST_TIMEOUT_SECONDS",
    "RPC_CIRCUIT_BREAKER_FAILURE_THRESHOLD",
    "RPC_CIRCUIT_BREAKER_SUCCESS_THRESHOLD",
    "RPC_CIRCUIT_BREAKER_TIMEOUT_SECONDS",
    "RPC_INITIAL_BACKOFF_MS",
    "RPC_MAX_BACKOFF_MS",
    "RPC_MAX_RECORDS_PER_REQUEST",
    "RPC_MAX_RETRIES",
    "RPC_MAX_TOTAL_RECORDS",
    "RPC_MOCK_MODE",
    "RPC_PAGINATION_DELAY_MS",
    "RPC_PROVIDER_EJECTION_COOLDOWN_SECS",
    "RPC_PROVIDER_ERROR_THRESHOLD",
    "RPC_PROVIDER_MAX_LEDGER_LAG",
    "RPC_RATE_LIMIT_BURST_SIZE",
    "RPC_RATE_LIMIT_QUEUE_SIZE",
    "RPC_RATE_LIMIT_REQUESTS_PER_MINUTE",
    "RUST_LOG",
    "SEP10_CHALLENGE_EXPIRY_SECONDS",
    "SEP10_HOME_DOMAIN",
    "SEP10_SERVER_PUBLIC_KEY",
    "SEP10_SERVER_SECRET",
    "SEP10_SESSION_EXPIRY_DAYS",
    "SEP10_WEB_AUTH_DOMAIN",
    "SERVER_HOST",
    "SERVER_PORT",
    "SLACK_WEBHOOK_URL",
    "SLOW_QUERY_LOG_PATH",
    "SLOW_QUERY_THRESHOLD_MS",
    "SNAPSHOT_CONTRACT_ID",
    "SOROBAN_RPC_URL",
    "STELLAR_CONTRACT_TESTS_TESTNET",
    "STELLAR_HORIZON_URL",
    "STELLAR_HORIZON_URL_MAINNET",
    "STELLAR_HORIZON_URL_TESTNET",
    "STELLAR_NETWORK",
    "STELLAR_NETWORK_PASSPHRASE",
    "STELLAR_PRIMARY_NETWORK",
    "STELLAR_RPC_PROVIDERS_MAINNET",
    "STELLAR_RPC_PROVIDERS_TESTNET",
    "STELLAR_RPC_URL_MAINNET",
    "STELLAR_RPC_URL_TESTNET",
    "STELLAR_SOURCE_SECRET_KEY",
    "TELEGRAM_BOT_TOKEN",
    "WEBHOOK_DISPATCHER_MAX_RESTARTS",
];

/// Variable-name prefixes that belong to this application. Any env var that
/// starts with one of these prefixes is compared against [`KNOWN_VARS`]; vars
/// with other prefixes are assumed to be OS/shell variables and are skipped.
const APP_PREFIXES: &[&str] = &[
    "DATABASE_",
    "DB_",
    "ENCRYPTION_",
    "JWT_",
    "STELLAR_",
    "SOROBAN_",
    "RPC_",
    "SERVER_",
    "REQUEST_",
    "MAX_IN_FLIGHT",
    "COMPRESSION_",
    "CORS_",
    "SLOW_QUERY_",
    "CACHE_",
    "WEBHOOK_",
    "SLACK_",
    "SNAPSHOT_",
    "SEP10_",
    "REDIS_",
    "PRICE_FEED_",
    "TELEGRAM_",
    "RUST_LOG",
];

/// Scan the process environment for variables that look like they belong to
/// this application (match [`APP_PREFIXES`]) but are not in [`KNOWN_VARS`].
/// Returns each unrecognised name together with the closest known name (by
/// edit distance) so the operator sees an actionable suggestion.
///
/// Call this from [`validate_env`] so the process aborts on startup rather
/// than silently running with a misconfigured environment.
pub fn check_unknown_vars() -> Vec<String> {
    let known: std::collections::HashSet<&str> = KNOWN_VARS.iter().copied().collect();
    let mut errors = Vec::new();
    for (key, _) in std::env::vars() {
        let is_app_var = APP_PREFIXES.iter().any(|prefix| key.starts_with(prefix));
        if !is_app_var {
            continue;
        }
        if known.contains(key.as_str()) {
            continue;
        }
        // Find the closest known var to give the operator a hint.
        let suggestion = closest_known_var(&key);
        errors.push(format!(
            "Unknown environment variable '{key}' (not recognised by this application). \
             Did you mean '{suggestion}'?"
        ));
    }
    errors.sort(); // deterministic order for tests
    errors
}

/// Return the name from [`KNOWN_VARS`] with the smallest Levenshtein distance
/// to `name`. Ties are broken by alphabetical order because `KNOWN_VARS` is
/// sorted and `min_by_key` is stable-ordered.
fn closest_known_var(name: &str) -> &'static str {
    KNOWN_VARS
        .iter()
        .copied()
        .min_by_key(|known| levenshtein(name, known))
        .unwrap_or("DATABASE_URL")
}

/// Simple iterative Levenshtein distance (Wagner–Fischer).
fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (m, n) = (a.len(), b.len());
    let mut row: Vec<usize> = (0..=n).collect();
    for i in 1..=m {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=n {
            let old = row[j];
            row[j] = if a[i - 1] == b[j - 1] {
                prev
            } else {
                1 + prev.min(row[j]).min(row[j - 1])
            };
            prev = old;
        }
    }
    row[n]
}

/// Environment variables that should be validated if present
const VALIDATED_VARS: &[(&str, fn(&str) -> bool)] = &[
    ("SERVER_PORT", validate_port),
    ("DB_POOL_MAX_CONNECTIONS", validate_db_pool_max_connections),
    ("DB_POOL_MIN_CONNECTIONS", validate_db_pool_min_connections),
    (
        "DB_POOL_CONNECT_TIMEOUT_SECONDS",
        validate_db_pool_connect_timeout,
    ),
    (
        "DB_POOL_IDLE_TIMEOUT_SECONDS",
        validate_db_pool_idle_timeout,
    ),
    (
        "DB_POOL_MAX_LIFETIME_SECONDS",
        validate_db_pool_max_lifetime,
    ),
    ("DB_BUSY_TIMEOUT_MS", validate_db_busy_timeout),
    (
        "DB_WRITE_POOL_MAX_CONNECTIONS",
        validate_db_write_pool_max_connections,
    ),
    (
        "RPC_MAX_RECORDS_PER_REQUEST",
        validate_rpc_max_records_per_request,
    ),
    ("RPC_MAX_TOTAL_RECORDS", validate_rpc_max_total_records),
    ("RPC_PAGINATION_DELAY_MS", validate_rpc_pagination_delay_ms),
    (
        "RPC_CIRCUIT_BREAKER_FAILURE_THRESHOLD",
        validate_circuit_breaker_failure_threshold,
    ),
    (
        "RPC_CIRCUIT_BREAKER_SUCCESS_THRESHOLD",
        validate_circuit_breaker_success_threshold,
    ),
    (
        "RPC_CIRCUIT_BREAKER_TIMEOUT_SECONDS",
        validate_circuit_breaker_timeout_seconds,
    ),
    ("RPC_MAX_RETRIES", validate_rpc_max_retries),
    ("RPC_INITIAL_BACKOFF_MS", validate_rpc_initial_backoff_ms),
    ("RPC_MAX_BACKOFF_MS", validate_rpc_max_backoff_ms),
    ("REQUEST_TIMEOUT_SECONDS", validate_request_timeout),
    ("SLOW_QUERY_THRESHOLD_MS", validate_slow_query_threshold),
    ("CACHE_CORRIDOR_METRICS_TTL", validate_cache_ttl),
    ("CACHE_ANCHOR_DATA_TTL", validate_cache_ttl),
    ("CACHE_DASHBOARD_STATS_TTL", validate_cache_ttl),
    ("MAX_IN_FLIGHT_REQUESTS", validate_max_in_flight_requests),
    ("COMPRESSION_MIN_SIZE", validate_compression_min_size),
    (
        "WEBHOOK_DISPATCHER_MAX_RESTARTS",
        validate_webhook_dispatcher_max_restarts,
    ),
    ("JWT_SECRET", validate_jwt_secret),
    ("ENCRYPTION_KEY", validate_encryption_key),
];

/// Outcome of trying to load a `.env` file at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DotenvStatus {
    /// A `.env` file was found and every entry was loaded.
    Loaded(PathBuf),
    /// No `.env` file exists; configuration comes from the process environment only.
    NotFound,
}

impl DotenvStatus {
    /// Human-readable description, suitable for log lines and error context.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Loaded(path) => format!("loaded environment from {}", path.display()),
            Self::NotFound => {
                ".env file not found, using process environment variables only".to_string()
            }
        }
    }
}

/// Turns the raw `dotenvy` result into a [`DotenvStatus`].
///
/// A missing file is a normal deployment mode (containers, CI, secrets injected
/// by the orchestrator). Anything else - a malformed line, an unreadable file -
/// means the operator intended to supply configuration and it was not applied,
/// so it is returned as an error instead of being swallowed.
fn interpret_dotenv_result(result: Result<PathBuf, dotenvy::Error>) -> Result<DotenvStatus> {
    match result {
        Ok(path) => Ok(DotenvStatus::Loaded(path)),
        Err(dotenvy::Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            Ok(DotenvStatus::NotFound)
        }
        Err(e) => Err(anyhow::anyhow!(
            ".env file is present but could not be loaded: {e}. \
             Fix the file or remove it; refusing to start with partial configuration"
        )),
    }
}

/// Loads `.env` from the current directory (or a parent). See [`interpret_dotenv_result`].
///
/// This runs before the tracing subscriber exists, so it only reports through
/// its return value; pass the result to [`log_dotenv_status`] once logging is up.
pub fn load_dotenv() -> Result<DotenvStatus> {
    interpret_dotenv_result(dotenvy::dotenv())
}

/// Loads a specific env file. See [`interpret_dotenv_result`].
pub fn load_dotenv_from(path: &Path) -> Result<DotenvStatus> {
    interpret_dotenv_result(dotenvy::from_path(path).map(|()| path.to_path_buf()))
}

/// Logs the outcome of [`load_dotenv`]. A missing file is a warning, not an error.
pub fn log_dotenv_status(status: &DotenvStatus) {
    match status {
        DotenvStatus::Loaded(_) => tracing::info!("{}", status.describe()),
        DotenvStatus::NotFound => tracing::warn!("{}", status.describe()),
    }
}

/// Validates all required environment variables are set
pub fn validate_env() -> Result<()> {
    // STELLAR_NETWORK is a fatal startup guard: a missing or unknown value would
    // silently route a testnet deployment against mainnet data.
    match env::var("STELLAR_NETWORK") {
        Ok(ref n) if n == "mainnet" || n == "testnet" => {}
        Ok(ref n) => panic!("STELLAR_NETWORK must be set to 'mainnet' or 'testnet', got '{n}'"),
        Err(_) => panic!("STELLAR_NETWORK must be set to 'mainnet' or 'testnet'"),
    }

    let mut errors = Vec::new();

    // Reject unknown / misspelled env vars that look like they belong to this
    // application (issue #3048).
    errors.extend(check_unknown_vars());

    // Check required variables
    for var in REQUIRED_VARS {
        if env::var(var).is_err() {
            errors.push(format!("Missing required environment variable: {var}"));
        }
    }

    // Validate format of present variables
    for (var, validator) in VALIDATED_VARS {
        if let Ok(value) = env::var(var) {
            if !validator(&value) {
                errors.push(format!(
                    "Invalid value for environment variable {var}: '{value}'"
                ));
            }
        }
    }

    // Specific, actionable validation for JWT_SECRET
    if let Ok(jwt_secret) = env::var("JWT_SECRET") {
        if let Err(e) = validate_jwt_secret_strength(&jwt_secret) {
            errors.push(e);
        }
    }

    // Specific, actionable validation for ENCRYPTION_KEY
    if let Ok(encryption_key) = env::var("ENCRYPTION_KEY") {
        if let Err(e) = validate_encryption_key_strength(&encryption_key) {
            errors.push(e);
        }
    }

    // SNAPSHOT_CONTRACT_ID must not be the placeholder value when set.
    // This is the primary contract ID consumed by ContractService for
    // snapshot submission; a placeholder silently disables on-chain anchoring.
    if let Ok(contract_id) = env::var("SNAPSHOT_CONTRACT_ID") {
        if contract_id == "CHANGE_ME_source_contracts_env_testnet" {
            errors.push(
                "SNAPSHOT_CONTRACT_ID is set to the placeholder value. \
                Source contracts/.env.testnet to get the real deployed contract ID: \
                source contracts/.env.testnet && export SNAPSHOT_CONTRACT_ID=$PAYRAIDER_CONTRACT_ID"
                    .to_string(),
            );
        }
    }

    // SEP10_SERVER_PUBLIC_KEY must be a valid Stellar public key when set
    if let Ok(sep10_key) = env::var("SEP10_SERVER_PUBLIC_KEY") {
        if !validate_stellar_public_key(&sep10_key) {
            errors.push(
                "SEP10_SERVER_PUBLIC_KEY is not a valid Stellar public key. \
                It must start with 'G', be exactly 56 characters, use base32 encoding (A-Z, 2-7), \
                and must not be a placeholder. \
                Generate one with: stellar keys generate"
                    .to_string(),
            );
        }
    }

    if !errors.is_empty() {
        anyhow::bail!(
            "Environment configuration errors:\n  - {}",
            errors.join("\n  - ")
        );
    }

    Ok(())
}

/// Logs all configured environment variables (without sensitive values)
pub fn log_env_config() {
    tracing::info!("Environment configuration:");

    // Database
    if let Ok(db_url) = env::var("DATABASE_URL") {
        let sanitized = sanitize_database_url(&db_url);
        tracing::info!("  DATABASE_URL: {}", sanitized);
    }

    // Server
    log_var("SERVER_HOST");
    log_var("SERVER_PORT");
    log_var("RUST_LOG");

    // Redis
    if let Ok(redis_url) = env::var("REDIS_URL") {
        let sanitized = sanitize_url(&redis_url);
        tracing::info!("  REDIS_URL: {}", sanitized);
    }

    // Network
    log_var("STELLAR_NETWORK");
    log_var("RPC_MOCK_MODE");

    // Soroban contract IDs
    log_var("SOROBAN_RPC_URL");
    log_var("SNAPSHOT_CONTRACT_ID");
    if env::var("STELLAR_SOURCE_SECRET_KEY").is_ok() {
        tracing::info!("  STELLAR_SOURCE_SECRET_KEY: [REDACTED]");
    }

    // Pool config
    log_var("DB_POOL_MAX_CONNECTIONS");
    log_var("DB_POOL_MIN_CONNECTIONS");
    log_var("DB_POOL_CONNECT_TIMEOUT_SECONDS");
    log_var("DB_POOL_IDLE_TIMEOUT_SECONDS");
    log_var("DB_POOL_MAX_LIFETIME_SECONDS");

    // Request timeout
    log_var("REQUEST_TIMEOUT_SECONDS");

    // CORS
    log_var("CORS_ALLOWED_ORIGINS");

    // Slack Bot
    if let Ok(slack_url) = env::var("SLACK_WEBHOOK_URL") {
        let sanitized = sanitize_url(&slack_url);
        tracing::info!("  SLACK_WEBHOOK_URL: {}", sanitized);
    }

    // Price feed (don't log API key)
    log_var("PRICE_FEED_PROVIDER");
    if env::var("PRICE_FEED_API_KEY").is_ok() {
        tracing::info!("  PRICE_FEED_API_KEY: [REDACTED]");
    }

    // RPC Pagination
    log_var("RPC_MAX_RECORDS_PER_REQUEST");
    log_var("RPC_MAX_TOTAL_RECORDS");
    log_var("RPC_PAGINATION_DELAY_MS");

    // Telegram
    if env::var("TELEGRAM_BOT_TOKEN").is_ok() {
        tracing::info!("  TELEGRAM_BOT_TOKEN: [REDACTED]");
    }
}

/// Helper to log a single environment variable
fn log_var(name: &str) {
    if let Ok(value) = env::var(name) {
        tracing::info!("  {}: {}", name, value);
    }
}

/// Sanitize database URL to hide credentials
fn sanitize_database_url(url: &str) -> String {
    if url.starts_with("sqlite:") {
        return url.to_string();
    }

    // For postgres/mysql URLs, hide password
    if let Some(at_pos) = url.rfind('@') {
        if let Some(colon_pos) = url[..at_pos].rfind(':') {
            if let Some(scheme_end) = url.find("://") {
                let scheme = &url[..scheme_end + 3];
                let user = &url[scheme_end + 3..colon_pos];
                let host_and_db = &url[at_pos..];
                return format!("{scheme}{user}:****{host_and_db}");
            }
        }
    }

    "[REDACTED]".to_string()
}

/// Sanitize generic URL to hide credentials
fn sanitize_url(url: &str) -> String {
    if let Some(at_pos) = url.rfind('@') {
        if let Some(scheme_end) = url.find("://") {
            let scheme = &url[..scheme_end + 3];
            let host_and_path = &url[at_pos + 1..];
            return format!("{scheme}****@{host_and_path}");
        }
    }
    url.to_string()
}

/// Validate port number
fn validate_port(value: &str) -> bool {
    value.parse::<u16>().map(|p| p > 0).unwrap_or(false)
}

/// Validate positive number (only the unbounded form exercised by tests).
#[cfg(test)]
fn validate_positive_number(value: &str) -> bool {
    value.parse::<u32>().map(|n| n > 0).unwrap_or(false)
}

/// Validate positive number with maximum bound
fn validate_positive_number_with_max(value: &str, max: u32) -> bool {
    value
        .parse::<u32>()
        .map(|n| n > 0 && n <= max)
        .unwrap_or(false)
}

/// Validate DB pool max connections: [1, 1000]
fn validate_db_pool_max_connections(value: &str) -> bool {
    validate_positive_number_with_max(value, 1000)
}

/// Validate DB pool min connections: [1, 100]
fn validate_db_pool_min_connections(value: &str) -> bool {
    validate_positive_number_with_max(value, 100)
}

/// Validate DB pool connect timeout: [1, 60] seconds
fn validate_db_pool_connect_timeout(value: &str) -> bool {
    validate_positive_number_with_max(value, 60)
}

/// Validate DB pool idle timeout: [60, 3600] seconds
fn validate_db_pool_idle_timeout(value: &str) -> bool {
    value
        .parse::<u64>()
        .map(|n| (60..=3600).contains(&n))
        .unwrap_or(false)
}

/// Validate DB pool max lifetime: [300, 7200] seconds
fn validate_db_pool_max_lifetime(value: &str) -> bool {
    value
        .parse::<u64>()
        .map(|n| (300..=7200).contains(&n))
        .unwrap_or(false)
}

/// Validate DB busy timeout: [100, 30000] ms
fn validate_db_busy_timeout(value: &str) -> bool {
    value
        .parse::<u64>()
        .map(|n| (100..=30_000).contains(&n))
        .unwrap_or(false)
}

/// Validate DB write pool max connections: [1, 10]
fn validate_db_write_pool_max_connections(value: &str) -> bool {
    validate_positive_number_with_max(value, 10)
}

/// Validate RPC max records per request: [1, 1000]
fn validate_rpc_max_records_per_request(value: &str) -> bool {
    validate_positive_number_with_max(value, 1000)
}

/// Validate RPC max total records: [1, 100000]
fn validate_rpc_max_total_records(value: &str) -> bool {
    validate_positive_number_with_max(value, 100_000)
}

/// Validate RPC pagination delay: [0, 1000] ms
fn validate_rpc_pagination_delay_ms(value: &str) -> bool {
    value.parse::<u64>().map(|n| n <= 1000).unwrap_or(false)
}

/// Validate circuit breaker failure threshold: [1, 100]
fn validate_circuit_breaker_failure_threshold(value: &str) -> bool {
    validate_positive_number_with_max(value, 100)
}

/// Validate circuit breaker success threshold: [1, 100]
fn validate_circuit_breaker_success_threshold(value: &str) -> bool {
    validate_positive_number_with_max(value, 100)
}

/// Validate circuit breaker timeout: [1, 3600] seconds
fn validate_circuit_breaker_timeout_seconds(value: &str) -> bool {
    validate_positive_number_with_max(value, 3600)
}

/// Validate RPC max retries: [0, 20]
fn validate_rpc_max_retries(value: &str) -> bool {
    value.parse::<u32>().map(|n| n <= 20).unwrap_or(false)
}

/// Validate RPC initial backoff: [10, 10000] ms
fn validate_rpc_initial_backoff_ms(value: &str) -> bool {
    value
        .parse::<u64>()
        .map(|n| (10..=10_000).contains(&n))
        .unwrap_or(false)
}

/// Validate RPC max backoff: [100, 60000] ms
fn validate_rpc_max_backoff_ms(value: &str) -> bool {
    value
        .parse::<u64>()
        .map(|n| (100..=60_000).contains(&n))
        .unwrap_or(false)
}

/// Validate REQUEST_TIMEOUT_SECONDS: must be in range [5, 300]
fn validate_request_timeout(value: &str) -> bool {
    value
        .parse::<u64>()
        .map(|n| (5..=300).contains(&n))
        .unwrap_or(false)
}

/// Validate SLOW_QUERY_THRESHOLD_MS: must be in range [1, 60000]
fn validate_slow_query_threshold(value: &str) -> bool {
    value
        .parse::<u64>()
        .map(|n| (1..=60_000).contains(&n))
        .unwrap_or(false)
}

/// Validate cache TTL: must be in range [10, 86400] seconds
fn validate_cache_ttl(value: &str) -> bool {
    value
        .parse::<u64>()
        .map(|n| (10..=86_400).contains(&n))
        .unwrap_or(false)
}

/// Validate MAX_IN_FLIGHT_REQUESTS: must be in range [1, 10000]
fn validate_max_in_flight_requests(value: &str) -> bool {
    validate_positive_number_with_max(value, 10_000)
}

/// Validate COMPRESSION_MIN_SIZE: must be in range [100, 65535]
fn validate_compression_min_size(value: &str) -> bool {
    value
        .parse::<u16>()
        .map(|n| (100..=65_535).contains(&n))
        .unwrap_or(false)
}

/// Validate WEBHOOK_DISPATCHER_MAX_RESTARTS: must be in range [0, 100]
fn validate_webhook_dispatcher_max_restarts(value: &str) -> bool {
    value.parse::<u32>().map(|n| n <= 100).unwrap_or(false)
}

/// Validate JWT secret strength and return a descriptive error if it fails.
///
/// Rejects:
/// - Any value that starts with `"CHANGE_ME"` (placeholder pattern)
/// - Any value shorter than 32 characters
///
/// Called during startup validation before the server binds.
pub fn validate_jwt_secret_strength(secret: &str) -> std::result::Result<(), String> {
    if secret.starts_with("CHANGE_ME") {
        return Err("JWT_SECRET is set to the placeholder value. \
            This is a critical security risk. \
            Generate a secure secret with: openssl rand -base64 48"
            .to_string());
    }
    if secret.len() < 32 {
        return Err(format!(
            "JWT_SECRET is too short ({} characters). \
            Must be at least 32 characters. \
            Generate a secure secret with: openssl rand -base64 48",
            secret.len()
        ));
    }
    Ok(())
}

/// Validate JWT secret
/// Must not be the placeholder value and should be at least 32 characters
fn validate_jwt_secret(value: &str) -> bool {
    validate_jwt_secret_strength(value).is_ok()
}

/// Validate encryption key strength and return a descriptive error if it fails.
///
/// Rejects:
/// - Any value starting with `"CHANGE_ME"` (placeholder pattern)
/// - Any value that is not exactly 64 characters (must encode exactly 32 bytes as hex)
/// - Any value that contains non-hex characters
/// - Any value composed of a single repeated character (e.g. 64 zeros or 64 `a`s)
///
/// Called during startup validation before the server binds.
pub fn validate_encryption_key_strength(key: &str) -> std::result::Result<(), String> {
    const CMD: &str = "openssl rand -hex 32";

    if key.starts_with("CHANGE_ME") {
        return Err(format!(
            "ENCRYPTION_KEY is set to the placeholder value. \
            This is a critical security risk. \
            Generate a secure encryption key with: {CMD}"
        ));
    }

    if key.len() != 64 {
        return Err(format!(
            "ENCRYPTION_KEY must be exactly 64 hex characters (32 bytes), \
            got {} characters. \
            Generate a secure encryption key with: {CMD}",
            key.len()
        ));
    }

    if !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!(
            "ENCRYPTION_KEY must contain only hexadecimal characters (0-9, a-f, A-F). \
            Generate a secure encryption key with: {CMD}"
        ));
    }

    // Reject trivially weak keys: all characters identical (e.g. 64 zeros).
    let first = key.chars().next().expect("length already checked to be 64");
    if key.chars().all(|c| c == first) {
        return Err(format!(
            "ENCRYPTION_KEY is trivially weak (all characters are identical). \
            Generate a secure encryption key with: {CMD}"
        ));
    }

    Ok(())
}

/// Validate encryption key
/// Must not be the placeholder value and should be 64 characters (32 bytes as hex)
fn validate_encryption_key(value: &str) -> bool {
    validate_encryption_key_strength(value).is_ok()
}

/// Validate Stellar public key format
/// Must start with 'G' and be exactly 56 characters (Ed25519 public key in base32)
fn validate_stellar_public_key(value: &str) -> bool {
    if !value.starts_with('G') || value.len() != 56 {
        return false;
    }

    // Check if it's not the placeholder value
    if value == "GXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX" {
        return false;
    }

    // Validate base32 characters (A-Z, 2-7)
    value
        .chars()
        .all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_sqlite_url() {
        let url = "sqlite:./payraider.db";
        assert_eq!(sanitize_database_url(url), url);
    }

    #[test]
    fn test_sanitize_postgres_url() {
        let url = "postgresql://user:secret123@localhost:5432/db";
        let sanitized = sanitize_database_url(url);
        assert_eq!(sanitized, "postgresql://user:****@localhost:5432/db");
        assert!(!sanitized.contains("secret123"));
    }

    #[test]
    fn test_sanitize_redis_url() {
        let url = "redis://user:pass@localhost:6379";
        let sanitized = sanitize_url(url);
        assert_eq!(sanitized, "redis://****@localhost:6379");
        assert!(!sanitized.contains("pass"));
    }

    #[test]
    fn test_validate_port() {
        assert!(validate_port("8080"));
        assert!(validate_port("80"));
        assert!(validate_port("65535"));
        assert!(!validate_port("0"));
        assert!(!validate_port("70000"));
        assert!(!validate_port("abc"));
        assert!(!validate_port("-1"));
    }

    #[test]
    fn test_validate_jwt_secret() {
        // Valid secrets
        assert!(validate_jwt_secret("a".repeat(32).as_str()));
        assert!(validate_jwt_secret(
            "this_is_a_very_secure_jwt_secret_key_12345"
        ));

        // Invalid - placeholder
        assert!(!validate_jwt_secret(
            "CHANGE_ME_generate_with_openssl_rand_base64_48"
        ));

        // Invalid - too short
        assert!(!validate_jwt_secret("short"));
        assert!(!validate_jwt_secret("only_31_chars_long_x"));
    }

    #[test]
    fn test_validate_encryption_key() {
        // Valid key: exactly 64 hex characters
        assert!(validate_encryption_key(
            "0123456789abcdef".repeat(4).as_str()
        ));

        // Invalid - placeholder
        assert!(!validate_encryption_key(
            "CHANGE_ME_generate_with_openssl_rand_hex_32"
        ));

        // Invalid - too short
        assert!(!validate_encryption_key("short"));
        assert!(!validate_encryption_key("a".repeat(63).as_str()));

        // Invalid - trivially weak (a single repeated character)
        assert!(!validate_encryption_key("a".repeat(64).as_str()));
    }

    #[test]
    fn test_validate_positive_number() {
        assert!(validate_positive_number("1"));
        assert!(validate_positive_number("100"));
        assert!(!validate_positive_number("0"));
        assert!(!validate_positive_number("-1"));
        assert!(!validate_positive_number("abc"));
    }

    #[test]
    fn test_validate_env_rejects_jwt_placeholder() {
        let _guard = crate::lock_env_test();
        std::env::set_var("STELLAR_NETWORK", "testnet");
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        std::env::set_var("ENCRYPTION_KEY", "a".repeat(32));
        std::env::set_var(
            "JWT_SECRET",
            "CHANGE_ME_generate_with_openssl_rand_base64_48",
        );

        let result = validate_env();
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("placeholder"),
            "Error should mention 'placeholder', got: {msg}"
        );
        assert!(
            msg.contains("openssl rand -base64 48"),
            "Error should include generation command, got: {msg}"
        );

        std::env::remove_var("STELLAR_NETWORK");
        std::env::remove_var("DATABASE_URL");
        std::env::remove_var("ENCRYPTION_KEY");
        std::env::remove_var("JWT_SECRET");
    }

    #[test]
    fn test_validate_env_rejects_short_jwt_secret() {
        let _guard = crate::lock_env_test();
        std::env::set_var("STELLAR_NETWORK", "testnet");
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        std::env::set_var("ENCRYPTION_KEY", "a".repeat(32));
        std::env::set_var("JWT_SECRET", "tooshort");

        let result = validate_env();
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("too short"),
            "Error should mention 'too short', got: {msg}"
        );
        assert!(
            msg.contains("32 characters"),
            "Error should mention minimum length, got: {msg}"
        );

        std::env::remove_var("STELLAR_NETWORK");
        std::env::remove_var("DATABASE_URL");
        std::env::remove_var("ENCRYPTION_KEY");
        std::env::remove_var("JWT_SECRET");
    }

    #[test]
    fn known_vars_are_sorted_and_cover_rpc_urls() {
        assert!(
            KNOWN_VARS.windows(2).all(|w| w[0] < w[1]),
            "KNOWN_VARS not sorted/unique"
        );
        for var in [
            "STELLAR_RPC_URL_MAINNET",
            "STELLAR_HORIZON_URL_MAINNET",
            "JWT_ACTIVE_KID",
        ] {
            assert!(KNOWN_VARS.contains(&var), "{var} missing from KNOWN_VARS");
        }
    }

    /// The README quick start copies `.env.example`, so startup must accept
    /// every variable named in it, commented out or not.
    #[test]
    fn env_example_only_names_known_vars() {
        for line in include_str!("../.env.example").lines() {
            let line = line.trim_start_matches(['#', ' ']);
            let Some((name, _)) = line.split_once('=') else {
                continue;
            };
            if APP_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) && !name.contains(' ') {
                assert!(KNOWN_VARS.contains(&name), "{name} is not in KNOWN_VARS");
            }
        }
    }

    #[test]
    fn test_validate_env_accepts_valid_jwt_secret() {
        let _guard = crate::lock_env_test();
        std::env::set_var("STELLAR_NETWORK", "mainnet");
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        std::env::set_var(
            "ENCRYPTION_KEY",
            "a3f1c2e4b5d607890a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f",
        );
        std::env::set_var("JWT_SECRET", "a".repeat(48));

        let result = validate_env();
        assert!(
            result.is_ok(),
            "Should accept a valid JWT secret: {result:?}"
        );

        std::env::remove_var("STELLAR_NETWORK");
        std::env::remove_var("DATABASE_URL");
        std::env::remove_var("ENCRYPTION_KEY");
        std::env::remove_var("JWT_SECRET");
    }

    #[test]
    #[should_panic(expected = "STELLAR_NETWORK must be set to 'mainnet' or 'testnet'")]
    fn test_validate_env_panics_when_stellar_network_missing() {
        let _guard = crate::lock_env_test();
        std::env::remove_var("STELLAR_NETWORK");
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        std::env::set_var("ENCRYPTION_KEY", "a".repeat(32));
        std::env::set_var("JWT_SECRET", "a".repeat(48));
        let _ = validate_env();
    }

    #[test]
    #[should_panic(expected = "STELLAR_NETWORK must be set to 'mainnet' or 'testnet'")]
    fn test_validate_env_panics_on_unknown_network() {
        let _guard = crate::lock_env_test();
        std::env::set_var("STELLAR_NETWORK", "devnet");
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        std::env::set_var("ENCRYPTION_KEY", "a".repeat(32));
        std::env::set_var("JWT_SECRET", "a".repeat(48));
        let _ = validate_env();
    }

    #[test]
    fn test_validate_env_rejects_encryption_key_placeholder() {
        let _guard = crate::lock_env_test();
        std::env::set_var("STELLAR_NETWORK", "testnet");
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        std::env::set_var(
            "ENCRYPTION_KEY",
            "CHANGE_ME_generate_with_openssl_rand_hex_32",
        );
        std::env::set_var("JWT_SECRET", "a".repeat(48));

        let result = validate_env();
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("placeholder"),
            "Error should mention 'placeholder', got: {msg}"
        );
        assert!(
            msg.contains("openssl rand -hex 32"),
            "Error should include generation command, got: {msg}"
        );

        std::env::remove_var("STELLAR_NETWORK");
        std::env::remove_var("DATABASE_URL");
        std::env::remove_var("ENCRYPTION_KEY");
        std::env::remove_var("JWT_SECRET");
    }

    #[test]
    fn test_validate_env_rejects_short_encryption_key() {
        let _guard = crate::lock_env_test();
        std::env::set_var("STELLAR_NETWORK", "testnet");
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        std::env::set_var("ENCRYPTION_KEY", "tooshort");
        std::env::set_var("JWT_SECRET", "a".repeat(48));

        let result = validate_env();
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("exactly 64 hex characters"),
            "Error should mention the required length, got: {msg}"
        );

        std::env::remove_var("STELLAR_NETWORK");
        std::env::remove_var("DATABASE_URL");
        std::env::remove_var("ENCRYPTION_KEY");
        std::env::remove_var("JWT_SECRET");
    }

    #[test]
    fn test_validate_env_accepts_valid_encryption_key() {
        let _guard = crate::lock_env_test();
        std::env::set_var("STELLAR_NETWORK", "mainnet");
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        std::env::set_var(
            "ENCRYPTION_KEY",
            "a3f1c2e4b5d607890a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f",
        );
        std::env::set_var("JWT_SECRET", "a".repeat(48));

        let result = validate_env();
        assert!(
            result.is_ok(),
            "Should accept a valid ENCRYPTION_KEY: {result:?}"
        );

        std::env::remove_var("STELLAR_NETWORK");
        std::env::remove_var("DATABASE_URL");
        std::env::remove_var("ENCRYPTION_KEY");
        std::env::remove_var("JWT_SECRET");
    }

    // ── validate_jwt_secret_strength unit tests (issue #2319) ────────────────

    #[test]
    fn test_jwt_secret_strength_rejects_placeholder() {
        let err = validate_jwt_secret_strength("CHANGE_ME_generate_with_openssl_rand_base64_48")
            .unwrap_err();
        assert!(
            err.contains("placeholder"),
            "Error should mention 'placeholder', got: {err}"
        );
        assert!(
            err.contains("openssl rand -base64 48"),
            "Error should include generation command, got: {err}"
        );
    }

    #[test]
    fn test_jwt_secret_strength_rejects_any_change_me_prefix() {
        // Any value starting with "CHANGE_ME" must be rejected, not just the
        // exact placeholder string.
        let err = validate_jwt_secret_strength("CHANGE_ME_something_else_entirely").unwrap_err();
        assert!(
            err.contains("placeholder"),
            "Error should mention 'placeholder', got: {err}"
        );
        assert!(
            err.contains("openssl rand -base64 48"),
            "Error should include generation command, got: {err}"
        );
    }

    #[test]
    fn test_jwt_secret_strength_rejects_short_secret() {
        let err = validate_jwt_secret_strength("tooshort").unwrap_err();
        assert!(
            err.contains("too short"),
            "Error should mention 'too short', got: {err}"
        );
        assert!(
            err.contains("32 characters"),
            "Error should mention minimum length, got: {err}"
        );
        assert!(
            err.contains("openssl rand -base64 48"),
            "Error should include generation command, got: {err}"
        );
    }

    #[test]
    fn test_jwt_secret_strength_accepts_valid_48_char_secret() {
        // A realistic openssl rand -base64 48 output is 64 base64 chars; use a
        // simple 48-char ASCII string to verify the minimum length passes.
        let secret = "a".repeat(48);
        assert!(
            validate_jwt_secret_strength(&secret).is_ok(),
            "Should accept a 48-character secret"
        );
    }

    // ── validate_encryption_key_strength unit tests (issue #2321) ────────────

    #[test]
    fn test_encryption_key_strength_rejects_all_zeros() {
        let err = validate_encryption_key_strength(&"0".repeat(64)).unwrap_err();
        assert!(
            err.contains("trivially weak"),
            "Error should mention 'trivially weak', got: {err}"
        );
        assert!(
            err.contains("openssl rand -hex 32"),
            "Error should include generation command, got: {err}"
        );
    }

    #[test]
    fn test_encryption_key_strength_rejects_wrong_length() {
        // Too short
        let err = validate_encryption_key_strength("deadbeef").unwrap_err();
        assert!(
            err.contains("exactly 64 hex characters"),
            "Error should mention correct length, got: {err}"
        );
        assert!(
            err.contains("openssl rand -hex 32"),
            "Error should include generation command, got: {err}"
        );

        // Too long (65 chars)
        let long = format!("{}0", "a".repeat(64));
        let err = validate_encryption_key_strength(&long).unwrap_err();
        assert!(
            err.contains("exactly 64 hex characters"),
            "Error should mention correct length, got: {err}"
        );
    }

    #[test]
    fn test_encryption_key_strength_rejects_non_hex() {
        // 64 chars but contains non-hex characters ('z', 'x', ' ')
        let non_hex = format!("{:z<64}", "");
        let err = validate_encryption_key_strength(&non_hex).unwrap_err();
        assert!(
            err.contains("hexadecimal characters"),
            "Error should mention hex requirement, got: {err}"
        );
        assert!(
            err.contains("openssl rand -hex 32"),
            "Error should include generation command, got: {err}"
        );
    }

    #[test]
    fn test_encryption_key_strength_accepts_valid_hex_key() {
        // A realistic `openssl rand -hex 32` output (64 lowercase hex chars)
        let key = "a3f1c2e4b5d607890a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f";
        assert_eq!(key.len(), 64);
        assert!(
            validate_encryption_key_strength(key).is_ok(),
            "Should accept a valid 64-char lowercase hex key"
        );

        // Also accept uppercase hex
        let key_upper = "A3F1C2E4B5D607890A1B2C3D4E5F6A7B8C9D0E1F2A3B4C5D6E7F8A9B0C1D2E3F";
        assert_eq!(key_upper.len(), 64);
        assert!(
            validate_encryption_key_strength(key_upper).is_ok(),
            "Should accept a valid 64-char uppercase hex key"
        );
    }

    // ── check_unknown_vars tests (issue #3048) ────────────────────────────────

    #[test]
    fn test_unknown_var_with_app_prefix_is_detected() {
        let _guard = crate::lock_env_test();
        std::env::set_var("DATABASE_TYPO_URL", "value");
        let errors = check_unknown_vars();
        assert!(
            errors.iter().any(|e| e.contains("DATABASE_TYPO_URL")),
            "Should flag unknown DATABASE_ prefixed var, got: {errors:?}"
        );
        std::env::remove_var("DATABASE_TYPO_URL");
    }

    #[test]
    fn test_known_var_is_not_flagged() {
        let _guard = crate::lock_env_test();
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        let errors = check_unknown_vars();
        assert!(
            !errors
                .iter()
                .any(|e| e.contains("DATABASE_URL") && !e.contains("DATABASE_TYPO")),
            "Known var DATABASE_URL must not be flagged, got: {errors:?}"
        );
        std::env::remove_var("DATABASE_URL");
    }

    #[test]
    fn test_non_app_prefix_var_is_ignored() {
        let _guard = crate::lock_env_test();
        // HOME and PATH have no app prefix; they must never be reported.
        let errors = check_unknown_vars();
        assert!(
            !errors
                .iter()
                .any(|e| e.contains("HOME") || e.contains("PATH")),
            "OS vars must not be flagged, got: {errors:?}"
        );
    }

    #[test]
    fn test_misspelled_rpc_var_is_detected_with_suggestion() {
        let _guard = crate::lock_env_test();
        // Simulate a common typo: RPC_MAX_RETREIS instead of RPC_MAX_RETRIES
        std::env::set_var("RPC_MAX_RETREIS", "5");
        let errors = check_unknown_vars();
        let found = errors.iter().find(|e| e.contains("RPC_MAX_RETREIS"));
        assert!(
            found.is_some(),
            "Misspelled RPC var should be detected, got: {errors:?}"
        );
        // The error should suggest the correct name
        assert!(
            found.unwrap().contains("RPC_MAX_RETRIES"),
            "Error should suggest RPC_MAX_RETRIES, got: {found:?}"
        );
        std::env::remove_var("RPC_MAX_RETREIS");
    }

    #[test]
    fn test_validate_env_fails_on_unknown_var() {
        let _guard = crate::lock_env_test();
        std::env::set_var("STELLAR_NETWORK", "testnet");
        std::env::set_var("DATABASE_URL", "sqlite://test.db");
        std::env::set_var(
            "ENCRYPTION_KEY",
            "a3f1c2e4b5d607890a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f",
        );
        std::env::set_var("JWT_SECRET", "a".repeat(48));
        std::env::set_var("DB_POOL_TYPO_SIZE", "10");

        let result = validate_env();
        assert!(result.is_err(), "validate_env must fail on unknown var");
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("DB_POOL_TYPO_SIZE"),
            "Error must name the unknown var, got: {msg}"
        );

        std::env::remove_var("STELLAR_NETWORK");
        std::env::remove_var("DATABASE_URL");
        std::env::remove_var("ENCRYPTION_KEY");
        std::env::remove_var("JWT_SECRET");
        std::env::remove_var("DB_POOL_TYPO_SIZE");
    }

    #[test]
    fn test_levenshtein_distance() {
        assert_eq!(levenshtein("", ""), 0);
        assert_eq!(levenshtein("abc", "abc"), 0);
        assert_eq!(levenshtein("abc", "ab"), 1);
        assert_eq!(levenshtein("DATABASE_URL", "DATABSE_URL"), 1);
        assert_eq!(levenshtein("RPC_MAX_RETRIES", "RPC_MAX_RETREIS"), 2);
    }
}
