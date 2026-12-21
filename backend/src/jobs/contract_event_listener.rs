use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use stellar_xdr::curr::{Limits, ReadXdr, ScVal};
use tokio::time::{interval, Duration as TokioDuration};
use tracing::{debug, error, info, warn};

use crate::observability::job_metrics::JobMetricsCollector;

use crate::database::Database;
use crate::services::contract_listener::ListenerConfig;
use crate::services::event_indexer::{EventIndexer, IndexedEvent};

/// Events requested per `getEvents` page.
const PAGE_LIMIT: u32 = 100;
/// Safety cap on pages fetched in one run.
const MAX_PAGES_PER_RUN: usize = 50;
/// Topic symbols for snapshot submissions (`SNAP_SUB` is what the
/// `payraider` contract emits).
const SNAPSHOT_TOPICS: &[&str] = &["SNAP_SUB", "snapshot_submitted"];
const SNAPSHOT_EVENT_TYPE: &str = "SNAP_SUB";

/// Configuration for contract event listener job
#[derive(Debug, Clone)]
pub struct ContractEventListenerConfig {
    /// Whether the job is enabled
    pub enabled: bool,
    /// Interval between job runs in seconds
    pub interval_seconds: u64,
    /// Contract ID to listen to
    pub contract_id: String,
    /// RPC endpoint URL
    pub rpc_url: String,
    /// Start ledger number (optional)
    pub start_ledger: Option<u64>,
}

impl Default for ContractEventListenerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_seconds: 10,
            contract_id: std::env::var("SNAPSHOT_CONTRACT_ID")
                .unwrap_or_else(|_| "default-contract-id".to_string()),
            rpc_url: std::env::var("SOROBAN_RPC_URL")
                .unwrap_or_else(|_| "https://soroban-testnet.stellar.org".to_string()),
            start_ledger: std::env::var("CONTRACT_EVENT_START_LEDGER")
                .ok()
                .and_then(|s| s.parse().ok()),
        }
    }
}

// ── Soroban RPC getEvents ────────────────────────────────────────────────────

/// One event as returned by Soroban RPC `getEvents`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcEvent {
    pub id: String,
    pub ledger: u64,
    #[serde(default)]
    pub ledger_closed_at: Option<String>,
    #[serde(default)]
    pub contract_id: Option<String>,
    #[serde(default)]
    pub tx_hash: Option<String>,
    /// Base64 XDR `ScVal`s.
    #[serde(default)]
    pub topic: Vec<String>,
    /// Base64 XDR `ScVal`.
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub in_successful_contract_call: Option<bool>,
}

/// One page of `getEvents` results.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcEventsPage {
    #[serde(default)]
    pub events: Vec<RpcEvent>,
    pub latest_ledger: u64,
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Source of contract events (Soroban RPC in production, a mock in tests).
pub(crate) trait EventSource {
    /// Fetch a page starting at `start_ledger`, or continuing from `cursor`.
    async fn get_events(&self, start_ledger: u64, cursor: Option<&str>) -> Result<RpcEventsPage>;
    /// Current network tip.
    async fn latest_ledger(&self) -> Result<u64>;
}

/// `getEvents` client for the configured RPC endpoint and contract.
pub struct SorobanRpcEventSource {
    client: reqwest::Client,
    rpc_url: String,
    contract_id: String,
}

impl SorobanRpcEventSource {
    pub fn new(rpc_url: String, contract_id: String) -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .context("Failed to create HTTP client")?;
        Ok(Self {
            client,
            rpc_url,
            contract_id,
        })
    }
}

impl EventSource for SorobanRpcEventSource {
    async fn get_events(&self, start_ledger: u64, cursor: Option<&str>) -> Result<RpcEventsPage> {
        let filters = json!([{ "type": "contract", "contractIds": [self.contract_id] }]);
        // `startLedger` and `pagination.cursor` are mutually exclusive.
        let params = match cursor {
            Some(c) => {
                json!({ "filters": filters, "pagination": { "cursor": c, "limit": PAGE_LIMIT } })
            }
            None => {
                json!({ "startLedger": start_ledger, "filters": filters, "pagination": { "limit": PAGE_LIMIT } })
            }
        };
        let body: serde_json::Value = self
            .client
            .post(&self.rpc_url)
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "getEvents", "params": params }))
            .send()
            .await
            .context("getEvents request failed")?
            .error_for_status()
            .context("getEvents returned an error status")?
            .json()
            .await
            .context("getEvents response is not JSON")?;
        if let Some(err) = body.get("error") {
            anyhow::bail!("getEvents failed: {err}");
        }
        let result = body
            .get("result")
            .cloned()
            .context("getEvents response has no result")?;
        serde_json::from_value(result).context("Failed to deserialize getEvents result")
    }

    async fn latest_ledger(&self) -> Result<u64> {
        let body: serde_json::Value = self
            .client
            .post(&self.rpc_url)
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "getLatestLedger" }))
            .send()
            .await
            .context("getLatestLedger request failed")?
            .error_for_status()
            .context("getLatestLedger returned an error status")?
            .json()
            .await
            .context("getLatestLedger response is not JSON")?;
        body.pointer("/result/sequence")
            .and_then(serde_json::Value::as_u64)
            .context("getLatestLedger response has no sequence")
    }
}

fn decode_scval(b64: &str) -> Option<ScVal> {
    ScVal::from_xdr_base64(b64, Limits::none()).ok()
}

fn scval_symbol(v: &ScVal) -> Option<String> {
    match v {
        ScVal::Symbol(sym) => std::str::from_utf8(sym.0.as_slice())
            .ok()
            .map(str::to_string),
        ScVal::String(s) => std::str::from_utf8(s.0.as_slice()).ok().map(str::to_string),
        _ => None,
    }
}

fn scval_map_get<'a>(v: &'a ScVal, key: &str) -> Option<&'a ScVal> {
    let ScVal::Map(Some(map)) = v else {
        return None;
    };
    map.0
        .iter()
        .find(|e| scval_symbol(&e.key).as_deref() == Some(key))
        .map(|e| &e.val)
}

fn scval_u64(v: &ScVal) -> Option<u64> {
    match v {
        ScVal::U64(n) => Some(*n),
        ScVal::U32(n) => Some(u64::from(*n)),
        _ => None,
    }
}

fn scval_hex(v: &ScVal) -> Option<String> {
    match v {
        ScVal::Bytes(b) => Some(hex::encode(b.0.as_slice())),
        _ => None,
    }
}

/// Split an RPC event id (`<toid>-<event index>`) into (op index, event index).
/// The TOID's low 12 bits are the operation index.
fn event_position(id: &str) -> (u32, u32) {
    let mut parts = id.splitn(2, '-');
    let toid = parts
        .next()
        .and_then(|p| p.parse::<u64>().ok())
        .unwrap_or(0);
    let event_index = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    ((toid & 0xfff) as u32, event_index)
}

/// Convert a snapshot-submission RPC event into an [`IndexedEvent`].
/// Returns `None` for other events, failed calls and undecodable payloads.
pub fn to_indexed_event(ev: &RpcEvent, fallback_contract: &str) -> Option<IndexedEvent> {
    if ev.in_successful_contract_call == Some(false) {
        return None;
    }
    let first_topic = ev.topic.first().and_then(|t| decode_scval(t))?;
    let symbol = scval_symbol(&first_topic)?;
    if !SNAPSHOT_TOPICS.contains(&symbol.as_str()) {
        return None;
    }
    let value = ev.value.as_deref().and_then(decode_scval);
    let (epoch, hash, timestamp) = match &value {
        Some(v) => (
            scval_map_get(v, "epoch").and_then(scval_u64),
            scval_map_get(v, "hash").and_then(scval_hex),
            scval_map_get(v, "timestamp").and_then(scval_u64),
        ),
        None => (None, None, None),
    };
    let (op_index, event_index) = event_position(&ev.id);
    let created_at = ev
        .ledger_closed_at
        .as_deref()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map_or_else(Utc::now, |t| t.with_timezone(&Utc));
    Some(IndexedEvent {
        id: ev.id.clone(),
        contract_id: ev
            .contract_id
            .clone()
            .unwrap_or_else(|| fallback_contract.to_string()),
        event_type: SNAPSHOT_EVENT_TYPE.to_string(),
        epoch,
        hash,
        timestamp,
        ledger: ev.ledger,
        transaction_hash: ev.tx_hash.clone().unwrap_or_else(|| ev.id.clone()),
        created_at,
        verification_status: Some("pending".to_string()),
        op_index,
        event_index,
    })
}

/// Outcome of one sync run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// Newly indexed events (duplicates excluded).
    pub processed: u64,
    /// Network tip reported by RPC.
    pub latest_ledger: u64,
    /// Checkpoint after this run.
    pub checkpoint: u64,
}

/// Fetch every page since `start_ledger`, index each page together with
/// its checkpoint in one transaction, and return what was done. A failed
/// fetch returns the error before anything for that page is written, so the
/// checkpoint only ever reflects fully indexed pages.
pub(crate) async fn sync_events<S: EventSource>(
    source: &S,
    indexer: &EventIndexer,
    contract_id: &str,
    start_ledger: u64,
) -> Result<(SyncOutcome, Vec<IndexedEvent>)> {
    let mut outcome = SyncOutcome {
        checkpoint: start_ledger.saturating_sub(1),
        ..SyncOutcome::default()
    };
    let mut snapshots = Vec::new();
    let mut cursor: Option<String> = None;
    let mut scan_start = start_ledger;

    for _ in 0..MAX_PAGES_PER_RUN {
        let page = source.get_events(start_ledger, cursor.as_deref()).await?;
        outcome.latest_ledger = page.latest_ledger;
        let last_page = page.events.len() < PAGE_LIMIT as usize || page.cursor.is_none();

        let batch: Vec<IndexedEvent> = page
            .events
            .iter()
            .filter_map(|e| to_indexed_event(e, contract_id))
            .collect();
        let page_max = page.events.iter().map(|e| e.ledger).max();
        // A page that ends mid-ledger only covers up to the previous ledger;
        // the final page covers everything up to the tip.
        let scan_end = if last_page {
            page.latest_ledger.max(page_max.unwrap_or(0))
        } else {
            page_max.map_or(scan_start, |m| m.saturating_sub(1).max(scan_start))
        };
        if scan_end >= scan_start {
            let inserted = indexer
                .index_scanned_page(batch.clone(), scan_start, scan_end)
                .await?;
            outcome.processed += inserted;
            outcome.checkpoint = outcome.checkpoint.max(scan_end);
            scan_start = scan_end + 1;
        }
        snapshots.extend(batch);

        if last_page {
            break;
        }
        cursor = page.cursor;
    }
    Ok((outcome, snapshots))
}

/// Compare a snapshot event's on-chain hash with the stored snapshot for its
/// epoch and record the result on both rows. Leaves the event `pending` when
/// no snapshot is stored for the epoch yet.
async fn verify_snapshot_event(
    db: &Database,
    indexer: &EventIndexer,
    ev: &IndexedEvent,
) -> Result<()> {
    let (Some(epoch), Some(on_chain)) = (ev.epoch, ev.hash.as_deref()) else {
        return Ok(());
    };
    let stored: Option<Option<String>> = sqlx::query_scalar(
        "SELECT hash FROM snapshots WHERE epoch = ? ORDER BY created_at DESC LIMIT 1",
    )
    .bind(epoch as i64)
    .fetch_optional(db.pool())
    .await
    .context("Failed to load snapshot for verification")?;
    let Some(Some(stored)) = stored else {
        debug!(
            epoch,
            "no stored snapshot for epoch yet; leaving event pending"
        );
        return Ok(());
    };
    let verified = stored.eq_ignore_ascii_case(on_chain);
    let status = if verified { "verified" } else { "failed" };
    if !verified {
        warn!(epoch, %stored, %on_chain, "snapshot hash mismatch");
    }
    indexer.update_verification_status(&ev.id, status).await?;
    sqlx::query("UPDATE snapshots SET verification_status = ?, verified_at = ? WHERE epoch = ?")
        .bind(status)
        .bind(Utc::now())
        .bind(epoch as i64)
        .execute(db.pool())
        .await
        .context("Failed to update snapshot verification status")?;
    Ok(())
}

/// Counters exposed through [`ContractEventListenerJob::get_stats`].
#[derive(Debug, Default)]
struct RunState {
    processed_total: AtomicU64,
    latest_ledger: AtomicU64,
    checkpoint: AtomicU64,
    last_error: Mutex<Option<String>>,
}

/// Contract event listener background job
pub struct ContractEventListenerJob {
    db: Arc<Database>,
    config: ContractEventListenerConfig,
    state: RunState,
}

impl ContractEventListenerJob {
    /// Create a new contract event listener job
    #[must_use]
    pub fn new(db: Arc<Database>, config: ContractEventListenerConfig) -> Self {
        Self {
            db,
            config,
            state: RunState::default(),
        }
    }

    /// Start the event listener job
    pub async fn start(self: Arc<Self>) {
        if !self.config.enabled {
            info!("Contract event listener job is disabled");
            return;
        }

        info!("Starting contract event listener job");
        info!("Contract ID: {}", self.config.contract_id);
        info!("RPC URL: {}", self.config.rpc_url);
        info!("Interval: {} seconds", self.config.interval_seconds);

        let mut interval = interval(TokioDuration::from_secs(self.config.interval_seconds));
        interval.tick().await; // Skip first immediate tick

        // Create services
        let event_indexer = Arc::new(EventIndexer::new(self.db.clone()));

        let listener_config = ListenerConfig {
            rpc_url: self.config.rpc_url.clone(),
            contract_id: self.config.contract_id.clone(),
            poll_interval_secs: self.config.interval_seconds,
            start_ledger: self.config.start_ledger,
        };

        let source = match SorobanRpcEventSource::new(
            listener_config.rpc_url.clone(),
            listener_config.contract_id.clone(),
        ) {
            Ok(s) => s,
            Err(e) => {
                error!("Contract event listener cannot start: {}", e);
                return;
            }
        };

        loop {
            interval.tick().await;

            let _metrics = JobMetricsCollector::new("contract-event-listener");
            let result = match self
                .check_for_missed_events(&source, &event_indexer, &listener_config)
                .await
            {
                Ok(events_processed) => {
                    if events_processed > 0 {
                        info!("Processed {} missed contract events", events_processed);
                    }
                    Ok(())
                }
                Err(e) => {
                    error!("Error checking for missed events: {:#}", e);
                    // Continue running despite errors
                    Err(e)
                }
            };

            match result {
                Ok(_) => {
                    _metrics.complete_success();
                }
                Err(e) => {
                    _metrics.complete_failure(&e.to_string());
                }
            }
        }
    }

    /// Poll Soroban RPC for events since the checkpoint, index them and
    /// verify snapshot submissions. Returns the number of new events.
    async fn check_for_missed_events<S: EventSource>(
        &self,
        source: &S,
        event_indexer: &Arc<EventIndexer>,
        listener_config: &ListenerConfig,
    ) -> Result<usize> {
        // Resume from the checkpoint (inclusive: inserts are idempotent, so
        // re-reading the checkpoint ledger never duplicates events).
        let start_ledger = match event_indexer.backfill_checkpoint().await? {
            Some(cp) => cp.max(1),
            None => match listener_config.start_ledger {
                Some(l) => l.max(1),
                // First run with no configured start: anchor at the tip.
                None => match source.latest_ledger().await {
                    Ok(l) => l.max(1),
                    Err(e) => {
                        self.record_error(&e);
                        return Err(e);
                    }
                },
            },
        };

        match sync_events(
            source,
            event_indexer,
            &listener_config.contract_id,
            start_ledger,
        )
        .await
        {
            Ok((outcome, snapshots)) => {
                for ev in &snapshots {
                    if let Err(e) = verify_snapshot_event(&self.db, event_indexer, ev).await {
                        warn!(event = %ev.id, "snapshot verification failed: {:#}", e);
                    }
                }
                self.state
                    .processed_total
                    .fetch_add(outcome.processed, Ordering::Relaxed);
                self.state
                    .latest_ledger
                    .store(outcome.latest_ledger, Ordering::Relaxed);
                self.state
                    .checkpoint
                    .store(outcome.checkpoint, Ordering::Relaxed);
                *self
                    .state
                    .last_error
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                debug!(
                    start_ledger,
                    processed = outcome.processed,
                    checkpoint = outcome.checkpoint,
                    latest = outcome.latest_ledger,
                    "contract event sync complete"
                );
                Ok(outcome.processed as usize)
            }
            Err(e) => {
                self.record_error(&e);
                Err(e)
            }
        }
    }

    fn record_error(&self, e: &anyhow::Error) {
        *self
            .state
            .last_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(format!("{e:#}"));
    }

    /// Get job statistics
    pub async fn get_stats(&self) -> Result<ContractEventListenerStats> {
        let event_indexer = Arc::new(EventIndexer::new(self.db.clone()));
        let event_stats = event_indexer.get_event_stats().await?;

        Ok(ContractEventListenerStats {
            enabled: self.config.enabled,
            interval_seconds: self.config.interval_seconds,
            contract_id: self.config.contract_id.clone(),
            rpc_url: self.config.rpc_url.clone(),
            total_events: event_stats.total_events,
            verified_snapshots: event_stats.verified_snapshots,
            failed_verifications: event_stats.failed_verifications,
            latest_epoch: event_stats.latest_epoch,
            latest_ledger: event_stats.latest_ledger,
            events_last_24h: event_stats.events_last_24h,
            processed_total: self.state.processed_total.load(Ordering::Relaxed),
            rpc_latest_ledger: self.state.latest_ledger.load(Ordering::Relaxed),
            lag_ledgers: self
                .state
                .latest_ledger
                .load(Ordering::Relaxed)
                .saturating_sub(self.state.checkpoint.load(Ordering::Relaxed)),
            last_error: self
                .state
                .last_error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        })
    }
}

/// Statistics for the contract event listener job
#[derive(Debug, Clone)]
pub struct ContractEventListenerStats {
    pub enabled: bool,
    pub interval_seconds: u64,
    pub contract_id: String,
    pub rpc_url: String,
    pub total_events: i64,
    pub verified_snapshots: i64,
    pub failed_verifications: i64,
    pub latest_epoch: Option<u64>,
    pub latest_ledger: Option<u64>,
    pub events_last_24h: i64,
    /// Events newly indexed by this job since start.
    pub processed_total: u64,
    /// Network tip reported by RPC on the last successful run.
    pub rpc_latest_ledger: u64,
    /// Ledgers between the RPC tip and the indexed checkpoint.
    pub lag_ledgers: u64,
    /// Error from the most recent run, if it failed.
    pub last_error: Option<String>,
}

/// Create and start the contract event listener job
pub async fn start_contract_event_listener_job(
    db: Arc<Database>,
) -> Result<Arc<ContractEventListenerJob>> {
    let config = ContractEventListenerConfig::default();
    let job = Arc::new(ContractEventListenerJob::new(db, config));

    let job_clone = job.clone();
    tokio::spawn(async move {
        job_clone.start().await;
    });

    info!("Contract event listener job started");
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;
    use crate::db::schema::Schema;

    async fn setup_contract_event_db() -> Arc<Database> {
        let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
        sqlx::query(Schema::CREATE_CONTRACT_EVENTS)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(Schema::CREATE_CONTRACT_EVENTS_INDEXES)
            .execute(&pool)
            .await
            .unwrap();
        for ddl in [
            Schema::CREATE_INDEXER_STATE,
            Schema::CREATE_LEDGER_SCAN_RANGES,
            Schema::CREATE_BACKFILL_STATE,
            Schema::CREATE_SNAPSHOTS,
        ] {
            sqlx::query(ddl).execute(&pool).await.unwrap();
        }

        Arc::new(Database::new(pool))
    }

    #[tokio::test]
    async fn test_contract_event_listener_job_config() {
        let config = ContractEventListenerConfig::default();

        assert!(config.enabled);
        assert_eq!(config.interval_seconds, 10);
        assert!(!config.contract_id.is_empty());
        assert!(!config.rpc_url.is_empty());
    }

    #[tokio::test]
    async fn test_contract_event_listener_job_creation() {
        let db = setup_contract_event_db().await;
        let config = ContractEventListenerConfig::default();

        let job = ContractEventListenerJob::new(db, config);

        assert_eq!(job.config.interval_seconds, 10);
        assert!(job.config.enabled);
    }

    #[tokio::test]
    async fn test_get_stats() {
        let db = setup_contract_event_db().await;
        let config = ContractEventListenerConfig::default();
        let job = ContractEventListenerJob::new(db, config);

        let stats = job.get_stats().await.unwrap();

        assert!(stats.enabled);
        assert_eq!(stats.interval_seconds, 10);
        assert_eq!(stats.total_events, 0); // No events in empty database
    }

    use std::collections::VecDeque;
    use stellar_xdr::curr::{ScBytes, ScMap, ScMapEntry, ScSymbol, StringM, WriteXdr};

    fn sym(s: &str) -> ScVal {
        ScVal::Symbol(ScSymbol(StringM::try_from(s).unwrap()))
    }

    fn snapshot_event(id: &str, ledger: u64, epoch: u64, hash: [u8; 32]) -> RpcEvent {
        // Keys are already in sorted order, as Soroban requires.
        let value = ScVal::Map(Some(ScMap(
            vec![
                ScMapEntry {
                    key: sym("epoch"),
                    val: ScVal::U64(epoch),
                },
                ScMapEntry {
                    key: sym("hash"),
                    val: ScVal::Bytes(ScBytes(hash.to_vec().try_into().unwrap())),
                },
                ScMapEntry {
                    key: sym("timestamp"),
                    val: ScVal::U64(1_700_000_000),
                },
            ]
            .try_into()
            .unwrap(),
        )));
        RpcEvent {
            id: id.to_string(),
            ledger,
            ledger_closed_at: Some("2026-01-01T00:00:00Z".to_string()),
            contract_id: Some("CTEST".to_string()),
            tx_hash: Some(format!("tx-{id}")),
            topic: vec![sym("SNAP_SUB").to_xdr_base64(Limits::none()).unwrap()],
            value: Some(value.to_xdr_base64(Limits::none()).unwrap()),
            in_successful_contract_call: Some(true),
        }
    }

    /// Scripted RPC: returns queued responses in order and records calls.
    struct MockRpc {
        pages: Mutex<VecDeque<Result<RpcEventsPage>>>,
        calls: Mutex<Vec<(u64, Option<String>)>>,
    }

    impl MockRpc {
        fn new(pages: Vec<Result<RpcEventsPage>>) -> Self {
            Self {
                pages: Mutex::new(pages.into()),
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl EventSource for MockRpc {
        async fn get_events(&self, start: u64, cursor: Option<&str>) -> Result<RpcEventsPage> {
            self.calls
                .lock()
                .unwrap()
                .push((start, cursor.map(str::to_string)));
            self.pages.lock().unwrap().pop_front().unwrap_or_else(|| {
                Ok(RpcEventsPage {
                    events: vec![],
                    latest_ledger: 0,
                    cursor: None,
                })
            })
        }

        async fn latest_ledger(&self) -> Result<u64> {
            Ok(1000)
        }
    }

    fn full_page(first_ledger: u64, cursor: &str) -> RpcEventsPage {
        let events = (0..PAGE_LIMIT as u64)
            .map(|i| {
                snapshot_event(
                    &format!("{:019}-{:010}", (first_ledger + i) << 32, 0),
                    first_ledger + i,
                    i,
                    [1; 32],
                )
            })
            .collect();
        RpcEventsPage {
            events,
            latest_ledger: 500,
            cursor: Some(cursor.to_string()),
        }
    }

    #[test]
    fn decodes_snapshot_event_payload() {
        let ev = snapshot_event("0000000429496729600-0000000003", 100, 7, [0xab; 32]);
        let indexed = to_indexed_event(&ev, "CFALLBACK").unwrap();
        assert_eq!(indexed.event_type, "SNAP_SUB");
        assert_eq!(indexed.epoch, Some(7));
        assert_eq!(indexed.hash.as_deref(), Some(&*"ab".repeat(32)));
        assert_eq!(indexed.timestamp, Some(1_700_000_000));
        assert_eq!(indexed.event_index, 3);
    }

    #[tokio::test]
    async fn two_pages_are_indexed_exactly_once() {
        let db = setup_contract_event_db().await;
        let indexer = EventIndexer::new(db.clone());
        let last = RpcEventsPage {
            events: vec![snapshot_event(
                "0000000000000000999-0000000000",
                450,
                999,
                [2; 32],
            )],
            latest_ledger: 500,
            cursor: Some("c2".into()),
        };
        let rpc = MockRpc::new(vec![Ok(full_page(100, "c1")), Ok(last)]);

        let (outcome, _) = sync_events(&rpc, &indexer, "CTEST", 100).await.unwrap();
        assert_eq!(outcome.processed, PAGE_LIMIT as u64 + 1);
        assert_eq!(outcome.checkpoint, 500);
        assert_eq!(
            indexer.get_event_stats().await.unwrap().total_events,
            PAGE_LIMIT as i64 + 1
        );
        let calls = rpc.calls.lock().unwrap().clone();
        assert_eq!(calls, vec![(100, None), (100, Some("c1".to_string()))]);
    }

    #[tokio::test]
    async fn restart_from_checkpoint_does_not_duplicate() {
        let db = setup_contract_event_db().await;
        let indexer = EventIndexer::new(db.clone());
        let page = || RpcEventsPage {
            events: vec![snapshot_event(
                "0000000000000000001-0000000000",
                120,
                1,
                [3; 32],
            )],
            latest_ledger: 120,
            cursor: None,
        };
        let rpc = MockRpc::new(vec![Ok(page()), Ok(page())]);
        sync_events(&rpc, &indexer, "CTEST", 100).await.unwrap();
        let cp = indexer.backfill_checkpoint().await.unwrap().unwrap();
        assert_eq!(cp, 120);
        // Restart resumes at the checkpoint ledger; the overlap is a no-op.
        let (outcome, _) = sync_events(&rpc, &indexer, "CTEST", cp).await.unwrap();
        assert_eq!(outcome.processed, 0);
        assert_eq!(indexer.get_event_stats().await.unwrap().total_events, 1);
    }

    #[tokio::test]
    async fn rpc_failure_leaves_checkpoint_untouched() {
        let db = setup_contract_event_db().await;
        let indexer = EventIndexer::new(db.clone());
        let rpc = MockRpc::new(vec![Err(anyhow::anyhow!("rpc down"))]);
        assert!(sync_events(&rpc, &indexer, "CTEST", 100).await.is_err());
        assert_eq!(indexer.backfill_checkpoint().await.unwrap(), None);
    }

    #[tokio::test]
    async fn job_records_stats_and_last_error() {
        let db = setup_contract_event_db().await;
        let job = ContractEventListenerJob::new(db.clone(), ContractEventListenerConfig::default());
        let indexer = Arc::new(EventIndexer::new(db.clone()));
        let cfg = ListenerConfig {
            rpc_url: String::new(),
            contract_id: "CTEST".into(),
            poll_interval_secs: 10,
            start_ledger: Some(100),
        };

        let rpc = MockRpc::new(vec![Err(anyhow::anyhow!("rpc down"))]);
        assert!(job
            .check_for_missed_events(&rpc, &indexer, &cfg)
            .await
            .is_err());
        assert!(job
            .get_stats()
            .await
            .unwrap()
            .last_error
            .unwrap()
            .contains("rpc down"));

        let rpc = MockRpc::new(vec![Ok(RpcEventsPage {
            events: vec![snapshot_event(
                "0000000000000000005-0000000000",
                110,
                5,
                [4; 32],
            )],
            latest_ledger: 130,
            cursor: None,
        })]);
        assert_eq!(
            job.check_for_missed_events(&rpc, &indexer, &cfg)
                .await
                .unwrap(),
            1
        );
        let stats = job.get_stats().await.unwrap();
        assert_eq!(stats.processed_total, 1);
        assert_eq!(stats.rpc_latest_ledger, 130);
        assert_eq!(stats.lag_ledgers, 0);
        assert!(stats.last_error.is_none());
    }
}
