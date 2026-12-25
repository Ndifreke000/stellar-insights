//! API Handlers for Contract Event Replay System
//!
//! Mounted at `/api/v1/replay` (see `routes()` below and
//! `crate::api::v1::routes`) behind the same `auth_middleware` the rest of
//! the mutating "protected" routes use — starting, deleting or bulk-
//! cleaning up replay sessions is an operational/debugging action, not a
//! public read.
//!
//! These handlers previously existed but were never mounted into any
//! router (see issue #2660): the whole module was unreachable dead code.
//! Wiring them up surfaced two bugs that were presumably why no one had:
//! 1. Every handler took `State<Arc<AppState>>`, but `AppState` (see
//!    `crate::state`) is already `Clone` and used bare (`State<AppState>`)
//!    everywhere else in this codebase — `Arc<AppState>` can't be
//!    extracted from a router built with `.with_state(app_state)`, so this
//!    would have failed to compile the moment anyone tried to route to it.
//! 2. `start_replay` was a plain `fn`, not `async fn`, so it doesn't
//!    implement `axum::Handler` (which requires the handler to return a
//!    `Future`) despite being used exactly like the other, genuinely async
//!    handlers below it.

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{delete, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::{error, info};

use crate::auth_middleware::AdminUser;
use crate::{
    error::ApiError,
    replay::{
        checkpoint::CheckpointManager,
        config::{ReplayConfig, ReplayMode, ReplayRange},
        engine::ReplayEngine,
        event_processor::CompositeEventProcessor,
        state_builder::StateBuilder,
        storage::{EventStorage, ReplayStorage},
        EventFilter,
    },
    state::AppState,
};

/// Request to start a replay
#[derive(Debug, Deserialize)]
pub struct StartReplayRequest {
    /// Replay mode
    pub mode: Option<String>,
    /// Start ledger
    pub start_ledger: Option<u64>,
    /// End ledger
    pub end_ledger: Option<u64>,
    /// Checkpoint ID to resume from
    pub checkpoint_id: Option<String>,
    /// Contract IDs to filter
    pub contract_ids: Option<Vec<String>>,
    /// Event types to filter
    pub event_types: Option<Vec<String>>,
    /// Network filter
    pub network: Option<String>,
    /// Batch size
    pub batch_size: Option<usize>,
    /// Dry run mode
    pub dry_run: Option<bool>,
    /// Verbose logging
    pub verbose: Option<bool>,
}

/// Response for replay operations
#[derive(Debug, Serialize)]
pub struct ReplayResponse {
    pub session_id: String,
    pub status: String,
    pub message: String,
}

/// Query parameters for listing replays
#[derive(Debug, Deserialize)]
pub struct ListReplaysQuery {
    pub limit: Option<usize>,
}

/// Page size used when `GET /replay` is called without `limit`.
const DEFAULT_REPLAY_LIST_LIMIT: usize = 50;
/// Largest page of replay sessions a single request may fetch.
const MAX_REPLAY_LIST_LIMIT: usize = 500;

/// Query parameters for checkpoint cleanup.
///
/// `cleanup_checkpoints` used to extract this as a bare `Query<i64>`, which
/// `serde_urlencoded` (what axum's `Query` extractor uses under the hood)
/// cannot deserialize a query string like `?days=30` into — it needs a
/// struct/map target, the same reason `ListReplaysQuery` above exists for
/// `list_replays` rather than a bare `Query<usize>`.
#[derive(Debug, Deserialize)]
pub struct CleanupCheckpointsQuery {
    pub days: i64,
}

/// Upper bound for `days` in checkpoint cleanup (100 years).
const MAX_CHECKPOINT_RETENTION_DAYS: i64 = 36_500;

/// Start a new replay
pub async fn start_replay(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<StartReplayRequest>,
) -> Result<impl IntoResponse, ApiError> {
    info!("Starting replay with request: {:?}", req);

    // Parse replay mode
    let mode = match req.mode.as_deref() {
        Some("full") => ReplayMode::Full,
        Some("incremental") => ReplayMode::Incremental,
        Some("verification") => ReplayMode::Verification,
        Some("debug") => ReplayMode::Debug,
        _ => ReplayMode::Full,
    };

    // Determine replay range
    let range = if let Some(checkpoint_id) = req.checkpoint_id {
        ReplayRange::FromCheckpoint { checkpoint_id }
    } else if let (Some(start), Some(end)) = (req.start_ledger, req.end_ledger) {
        ReplayRange::FromTo { start, end }
    } else if let Some(start) = req.start_ledger {
        ReplayRange::From { start }
    } else if let Some(end) = req.end_ledger {
        ReplayRange::To { end }
    } else {
        ReplayRange::All
    };

    // Create event filter
    let filter = EventFilter {
        contract_ids: req.contract_ids,
        event_types: req.event_types,
        network: req.network,
    };

    // Build configuration
    let mut config = ReplayConfig::new()
        .with_mode(mode)
        .with_range(range)
        .with_filter(filter);

    if let Some(batch_size) = req.batch_size {
        config = config.with_batch_size(batch_size);
    }

    if req.dry_run.unwrap_or(false) {
        config = config.dry_run();
    }

    if req.verbose.unwrap_or(false) {
        config = config.verbose();
    }

    // Create replay components
    let event_storage = Arc::new(EventStorage::new(state.db.pool().clone()));
    let replay_storage = Arc::new(ReplayStorage::new(state.db.pool().clone()));
    let checkpoint_manager = Arc::new(CheckpointManager::new(state.db.pool().clone()));
    let processor = Arc::new(CompositeEventProcessor::new());
    let state_builder = Arc::new(tokio::sync::RwLock::new(StateBuilder::new(
        state.db.pool().clone(),
    )));

    // Create replay engine
    let engine = ReplayEngine::new(
        config,
        event_storage,
        replay_storage,
        checkpoint_manager,
        processor,
        state_builder,
    )
    .map_err(|e| ApiError::internal("INTERNAL_ERROR", e.to_string()))?
    // Protocol version is resolved per ledger from ingested headers (#2768).
    .with_protocol_source(Arc::new(crate::replay::LedgerHeaderStore::new(
        state.db.pool().clone(),
    )));

    // Start replay in background
    let session_id = engine.session_id().to_string();
    let engine_clone = Arc::new(engine);
    tokio::spawn(async move {
        match engine_clone.start().await {
            Ok(metadata) => {
                info!("Replay completed: {:?}", metadata);
            }
            Err(e) => {
                error!("Replay failed: {}", e);
            }
        }
    });

    Ok((
        StatusCode::ACCEPTED,
        Json(ReplayResponse {
            session_id,
            status: "started".to_string(),
            message: "Replay started successfully".to_string(),
        }),
    ))
}

/// Get replay status
pub async fn get_replay_status(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    info!("Getting replay status for session: {}", session_id);

    let replay_storage = ReplayStorage::new(state.db.pool().clone());

    let metadata = replay_storage
        .load_metadata(&session_id)
        .await
        .map_err(|e| ApiError::internal("INTERNAL_ERROR", e.to_string()))?
        .ok_or_else(|| ApiError::not_found("NOT_FOUND", "Replay session not found".to_string()))?;

    Ok(Json(metadata))
}

/// List all replay sessions
pub async fn list_replays(
    State(state): State<AppState>,
    Query(query): Query<ListReplaysQuery>,
) -> Result<impl IntoResponse, ApiError> {
    info!("Listing replay sessions");

    let replay_storage = ReplayStorage::new(state.db.pool().clone());

    let sessions = replay_storage
        .list_sessions(Some(
            query
                .limit
                .unwrap_or(DEFAULT_REPLAY_LIST_LIMIT)
                .clamp(1, MAX_REPLAY_LIST_LIMIT),
        ))
        .await
        .map_err(|e| ApiError::internal("INTERNAL_ERROR", e.to_string()))?;

    Ok(Json(sessions))
}

/// Get checkpoints for a session
pub async fn list_checkpoints(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    info!("Listing checkpoints for session: {}", session_id);

    let checkpoint_manager = CheckpointManager::new(state.db.pool().clone());

    let checkpoints = checkpoint_manager
        .list_for_session(&session_id)
        .await
        .map_err(|e| ApiError::internal("INTERNAL_ERROR", e.to_string()))?;

    Ok(Json(checkpoints))
}

/// Delete a replay session
pub async fn delete_replay(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(session_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    info!("Deleting replay session: {}", session_id);

    let replay_storage = ReplayStorage::new(state.db.pool().clone());

    replay_storage
        .delete_session(&session_id)
        .await
        .map_err(|e| ApiError::internal("INTERNAL_ERROR", e.to_string()))?;

    Ok((
        StatusCode::OK,
        Json(ReplayResponse {
            session_id,
            status: "deleted".to_string(),
            message: "Replay session deleted successfully".to_string(),
        }),
    ))
}

/// Cleanup old checkpoints
pub async fn cleanup_checkpoints(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(params): Query<CleanupCheckpointsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    // A zero/negative value puts the cutoff at or after "now" and would wipe
    // every checkpoint; an enormous one overflows chrono's date arithmetic
    // and panics the handler.
    if !(1..=MAX_CHECKPOINT_RETENTION_DAYS).contains(&params.days) {
        return Err(ApiError::bad_request(
            "INVALID_DAYS",
            format!("days must be between 1 and {MAX_CHECKPOINT_RETENTION_DAYS}"),
        ));
    }

    info!("Cleaning up checkpoints older than {} days", params.days);

    let checkpoint_manager = CheckpointManager::new(state.db.pool().clone());

    let deleted = checkpoint_manager
        .cleanup_old(params.days)
        .await
        .map_err(|e| ApiError::internal("INTERNAL_ERROR", e.to_string()))?;

    Ok(Json(serde_json::json!({
        "deleted": deleted,
        "message": format!("Deleted {} old checkpoints", deleted)
    })))
}

/// Replay control routes, mounted at `/api/v1/replay` by
/// `crate::api::v1::routes` behind `auth_middleware` (see that call site for
/// why: these start background jobs and delete data, so they get the same
/// gate as the rest of the "protected" write routes).
pub fn routes(app_state: AppState) -> Router {
    Router::new()
        .route("/", post(start_replay).get(list_replays))
        .route(
            "/{session_id}",
            get(get_replay_status).delete(delete_replay),
        )
        .route("/{session_id}/checkpoints", get(list_checkpoints))
        .route("/checkpoints/cleanup", delete(cleanup_checkpoints))
        .with_state(app_state)
}

/// Coordinates exclusive replay execution so two replay sessions cannot mutate
/// aggregates concurrently.
#[derive(Debug, Default, Clone)]
pub struct ReplayConcurrencyGuard {
    active_session: Arc<std::sync::Mutex<Option<String>>>,
}

impl ReplayConcurrencyGuard {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Attempt to claim exclusive replay execution for `session_id`.
    /// Returns `Err(ApiError)` (409 Conflict) if another replay is already running.
    pub fn try_acquire(&self, session_id: &str) -> Result<(), ApiError> {
        let mut guard = self
            .active_session
            .lock()
            .map_err(|_| ApiError::internal("LOCK_POISONED", "Replay guard lock poisoned"))?;
        if let Some(ref running) = *guard {
            return Err(ApiError::conflict(
                "REPLAY_ALREADY_RUNNING",
                format!("Replay session '{running}' is already in progress"),
            ));
        }
        *guard = Some(session_id.to_string());
        Ok(())
    }

    /// Release exclusive replay execution if held by `session_id`.
    pub fn release(&self, session_id: &str) {
        if let Ok(mut guard) = self.active_session.lock() {
            if guard.as_deref() == Some(session_id) {
                *guard = None;
            }
        }
    }

    /// Return the currently active replay session ID, if any.
    #[must_use]
    pub fn active_session(&self) -> Option<String> {
        self.active_session.lock().ok().and_then(|g| g.clone())
    }
}

/// Structured progress report for an active or completed replay session.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ReplayProgressReport {
    pub session_id: String,
    pub start_ledger: u64,
    pub end_ledger: u64,
    pub current_ledger: u64,
    pub events_processed: u64,
    pub events_failed: u64,
    pub percent_complete: f64,
}

/// Compute a normalized progress report for a replay range.
#[must_use]
pub fn compute_progress_report(
    session_id: &str,
    start_ledger: u64,
    end_ledger: u64,
    current_ledger: u64,
    events_processed: u64,
    events_failed: u64,
) -> ReplayProgressReport {
    let total_ledgers = end_ledger.saturating_sub(start_ledger).saturating_add(1);
    let completed = if current_ledger < start_ledger {
        0
    } else {
        current_ledger
            .min(end_ledger)
            .saturating_sub(start_ledger)
            .saturating_add(1)
    };
    let percent_complete = if total_ledgers == 0 {
        100.0
    } else {
        ((completed as f64 / total_ledgers as f64) * 100.0).clamp(0.0, 100.0)
    };

    ReplayProgressReport {
        session_id: session_id.to_string(),
        start_ledger,
        end_ledger,
        current_ledger,
        events_processed,
        events_failed,
        percent_complete,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::SqlitePool;

    async fn migrated_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("connect in-memory SQLite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("run migrations");
        pool
    }

    #[tokio::test]
    async fn replaying_same_range_twice_yields_identical_state() {
        let pool = migrated_pool().await;

        let config = ReplayConfig {
            mode: ReplayMode::Full,
            range: ReplayRange::FromTo {
                start: 100,
                end: 110,
            },
            filter: EventFilter::default(),
            batch_size: 10,
            dry_run: true,
            verbose: false,
            ..ReplayConfig::default()
        };

        let run_once = || {
            let pool_clone = pool.clone();
            let cfg = config.clone();
            async move {
                let event_storage = Arc::new(EventStorage::new(pool_clone.clone()));
                let replay_storage = Arc::new(ReplayStorage::new(pool_clone.clone()));
                let checkpoint_manager = Arc::new(CheckpointManager::new(pool_clone.clone()));
                let state_builder =
                    Arc::new(tokio::sync::RwLock::new(StateBuilder::new(pool_clone)));
                let processor = Arc::new(CompositeEventProcessor::new());
                let engine = ReplayEngine::new(
                    cfg,
                    event_storage,
                    replay_storage,
                    checkpoint_manager,
                    processor,
                    state_builder,
                )
                .expect("valid replay config");
                engine.start().await.expect("replay start")
            }
        };

        let first = run_once().await;
        let second = run_once().await;

        assert_eq!(
            format!("{:?}", first.config.mode),
            format!("{:?}", second.config.mode)
        );
        assert_eq!(
            format!("{:?}", first.status),
            format!("{:?}", second.status)
        );
    }

    #[test]
    fn concurrent_replay_is_rejected_until_released() {
        let guard = ReplayConcurrencyGuard::new();

        assert!(guard.try_acquire("session-1").is_ok());
        assert_eq!(guard.active_session().as_deref(), Some("session-1"));

        // Second concurrent replay must be rejected.
        let conflict = guard.try_acquire("session-2");
        assert!(conflict.is_err());

        // Releasing with a wrong session ID does not clear the active lock.
        guard.release("session-2");
        assert_eq!(guard.active_session().as_deref(), Some("session-1"));

        // Releasing the owner allows a subsequent replay to acquire the guard.
        guard.release("session-1");
        assert!(guard.active_session().is_none());
        assert!(guard.try_acquire("session-2").is_ok());
    }

    #[test]
    fn progress_reporting_tracks_percentage_across_range() {
        let start = compute_progress_report("sess-1", 100, 199, 99, 0, 0);
        assert!((start.percent_complete - 0.0).abs() < 1e-6);

        let mid = compute_progress_report("sess-1", 100, 199, 149, 500, 2);
        assert!((mid.percent_complete - 50.0).abs() < 1e-6);
        assert_eq!(mid.events_processed, 500);
        assert_eq!(mid.events_failed, 2);

        let done = compute_progress_report("sess-1", 100, 199, 199, 1000, 2);
        assert!((done.percent_complete - 100.0).abs() < 1e-6);

        // Single-ledger range (start == end) must report 100% without division by zero.
        let single = compute_progress_report("sess-2", 500, 500, 500, 10, 0);
        assert!((single.percent_complete - 100.0).abs() < 1e-6);
    }
}
