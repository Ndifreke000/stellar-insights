//! Contract Event Backfill Job
//!
//! Fetches historical contract events from the Stellar RPC for a ledger range,
//! indexes them via [`EventIndexer`], and tracks progress so the job can be
//! paused and resumed without re-processing already-indexed ledgers.
//!
//! # Design
//!
//! - **Gap detection**: queries the `ledger_scan_ranges` coverage table
//!   (#2765) for ledger ranges that were never scanned and schedules only
//!   those for backfill. Ledgers that were scanned but emitted no contract
//!   events are covered and are not re-fetched.
//! - **Progress tracking**: an in-memory [`BackfillState`] is shared behind an
//!   `Arc<RwLock<_>>` so the status endpoint can read it without blocking the
//!   worker.
//! - **RPC retention window** (#2770): Stellar RPC only keeps events for a
//!   limited window (~7 days by default). Before backfilling, the job queries
//!   `getHealth` for `oldestLedger`/`latestLedger` and splits each requested
//!   range into an in-window part (backfilled from RPC) and an out-of-window
//!   part. Out-of-window ranges are **never** marked as covered: they are
//!   recorded as `unrecoverable_via_rpc`, an alert is raised, and they are
//!   handed to a configured [`HistoricalEventSource`] (e.g. a Galexie/S3
//!   ledger-meta lake) if one is set. They are surfaced on
//!   `GET /admin/backfill/health`.
//! - **Rate limiting**: a configurable delay between RPC page requests prevents
//!   overwhelming the upstream node.
//! - **Idempotency**: events are inserted with `INSERT … ON CONFLICT DO NOTHING`
//!   on the `(network, ledger, tx_hash, op_index, event_index)` identity key and
//!   the checkpoint only moves forward, so re-running a range is safe (#2769).

use crate::observability::job_metrics::JobMetricsCollector;
use crate::rpc::StellarRpcClient;
use crate::services::event_indexer::{EventIndexer, IndexedEvent};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::RwLock;
use tokio::time::{sleep, Duration};
use tracing::{error, info, warn};

// ── Constants ────────────────────────────────────────────────────────────────

/// Maximum ledger range that can be requested in a single backfill job.
const MAX_BACKFILL_RANGE: u64 = 100_000;
/// Number of ledgers fetched per RPC page during backfill.
const BACKFILL_PAGE_SIZE: u32 = 200;
/// Default delay between RPC page requests (ms).
const DEFAULT_BACKFILL_DELAY_MS: u64 = 250;

// ── Public types ─────────────────────────────────────────────────────────────

/// Request body for `POST /admin/backfill`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BackfillRequest {
    /// First ledger to include (inclusive).
    pub from_ledger: u64,
    /// Last ledger to include (inclusive).
    pub to_ledger: u64,
    /// Optional contract ID filter. When `None` all contracts are indexed.
    pub contract_id: Option<String>,
    /// Milliseconds to wait between RPC page requests. Defaults to 250 ms.
    pub delay_ms: Option<u64>,
}

/// Current status of the backfill worker.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackfillStatus {
    /// No backfill has been requested yet.
    Idle,
    /// A backfill is actively running.
    Running,
    /// The last backfill completed successfully.
    Completed,
    /// The last backfill was aborted due to an error.
    Failed,
}

/// Snapshot of backfill progress exposed by the status endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackfillState {
    pub status: BackfillStatus,
    /// Ledger range requested for the current (or last) job.
    pub from_ledger: u64,
    pub to_ledger: u64,
    /// Last ledger successfully processed.
    pub current_ledger: u64,
    /// Total events indexed during this run.
    pub events_indexed: u64,
    /// Total ledgers processed so far.
    pub ledgers_processed: u64,
    /// Total ledgers in the requested range.
    pub ledgers_total: u64,
    /// Gaps detected in the indexed event sequence.
    pub gaps_detected: u64,
    /// When the current (or last) job started.
    pub started_at: Option<DateTime<Utc>>,
    /// When the current (or last) job finished (success or failure).
    pub finished_at: Option<DateTime<Utc>>,
    /// Error message if status is `Failed`.
    pub error: Option<String>,
    /// Ranges from this run that fell outside the RPC retention window and
    /// were not backfilled (#2770).
    #[serde(default)]
    pub unrecoverable_ranges: Vec<UnrecoverableRange>,
}

impl Default for BackfillState {
    fn default() -> Self {
        Self {
            status: BackfillStatus::Idle,
            from_ledger: 0,
            to_ledger: 0,
            current_ledger: 0,
            events_indexed: 0,
            ledgers_processed: 0,
            ledgers_total: 0,
            gaps_detected: 0,
            started_at: None,
            finished_at: None,
            error: None,
            unrecoverable_ranges: Vec::new(),
        }
    }
}

/// Why a range could not be backfilled.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnrecoverableReason {
    /// The range is older than the RPC's `oldestLedger`.
    UnrecoverableViaRpc,
}

/// A ledger range that RPC can no longer serve (#2770).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnrecoverableRange {
    pub start: u64,
    pub end: u64,
    pub reason: UnrecoverableReason,
    /// `oldestLedger` reported by RPC when the range was evaluated.
    pub rpc_oldest_ledger: u64,
    pub detected_at: DateTime<Utc>,
}

/// Result of splitting a requested range against the RPC retention window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RetentionSplit {
    /// Part of the range RPC can still serve.
    pub in_window: Option<(u64, u64)>,
    /// Part older than `oldest_ledger` that RPC can no longer serve.
    pub out_of_window: Option<(u64, u64)>,
}

/// Split the inclusive range `[start, end]` by the RPC retention window
/// `[oldest, latest]`. Ledgers newer than `latest` don't exist yet and are
/// dropped from the in-window part (they'll be picked up by tailing).
#[must_use]
pub fn split_by_retention(start: u64, end: u64, oldest: u64, latest: u64) -> RetentionSplit {
    if start > end {
        return RetentionSplit::default();
    }
    let out_of_window = (start < oldest).then(|| (start, end.min(oldest.saturating_sub(1))));
    let lo = start.max(oldest);
    let hi = end.min(latest);
    let in_window = (lo <= hi).then_some((lo, hi));
    RetentionSplit {
        in_window,
        out_of_window,
    }
}

/// A full-history event source used for ranges outside RPC retention
/// (e.g. Galexie ledger-meta in S3/GCS, or Hubble).
#[async_trait::async_trait]
pub trait HistoricalEventSource: Send + Sync {
    /// Human-readable name for logs/health output.
    fn name(&self) -> &str;

    /// Fetch events for the inclusive ledger range `[start, end]`.
    async fn fetch_events(
        &self,
        start: u64,
        end: u64,
        contract_id: Option<&str>,
    ) -> Result<Vec<IndexedEvent>>;
}

/// Default Galexie datastore schema (`ledgers_per_file`, `files_per_partition`).
pub const GALEXIE_DEFAULT_LEDGERS_PER_FILE: u32 = 1;
pub const GALEXIE_DEFAULT_FILES_PER_PARTITION: u32 = 64_000;
/// Batch files fetched concurrently from the bucket.
const GALEXIE_FETCH_CONCURRENCY: usize = 8;

/// Errors from [`GalexieS3Source`]. `is_retryable` tells callers whether the
/// range may succeed on a later attempt (missing object, 5xx, network) or
/// will never decode as-is (bad XDR, wrong ledger in a batch).
#[derive(Debug, thiserror::Error)]
pub enum GalexieError {
    #[error("batch object {key} not found in bucket")]
    ObjectMissing { key: String },
    #[error("fetching {key} failed: HTTP {status}")]
    Http { key: String, status: u16 },
    #[error("fetching {key} failed: {source}")]
    Network {
        key: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("decoding {key} failed: {reason}")]
    Decode { key: String, reason: String },
}

impl GalexieError {
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::ObjectMissing { .. } | Self::Network { .. } => true,
            Self::Http { status, .. } => *status == 429 || *status >= 500,
            Self::Decode { .. } => false,
        }
    }
}

/// Historical source backed by a Galexie ledger-meta export (#2984).
///
/// Galexie writes zstd-compressed XDR `LedgerCloseMetaBatch` objects to a
/// bucket using the datastore schema
/// `{partition}/{file}.xdr.zstd`, where
/// `partition = "%08X--{pstart}-{pend}"` (omitted when
/// `files_per_partition == 1`) and `file = "%08X--{fstart}[-{fend}]"`, the
/// hex prefix being `u32::MAX - start` so objects sort newest-first.
///
/// `bucket_url` is an HTTP(S) base URL of the export (e.g. a public
/// `https://<bucket>.s3.amazonaws.com/<prefix>` or
/// `https://storage.googleapis.com/<bucket>/<prefix>`); `s3://` and `gs://`
/// URLs are mapped to those public endpoints.
#[derive(Debug, Clone)]
pub struct GalexieS3Source {
    pub bucket_url: String,
    pub ledgers_per_file: u32,
    pub files_per_partition: u32,
    client: reqwest::Client,
}

impl GalexieS3Source {
    #[must_use]
    pub fn new(bucket_url: impl Into<String>) -> Self {
        Self::with_schema(
            bucket_url,
            GALEXIE_DEFAULT_LEDGERS_PER_FILE,
            GALEXIE_DEFAULT_FILES_PER_PARTITION,
        )
    }

    #[must_use]
    pub fn with_schema(
        bucket_url: impl Into<String>,
        ledgers_per_file: u32,
        files_per_partition: u32,
    ) -> Self {
        Self {
            bucket_url: bucket_url.into(),
            ledgers_per_file: ledgers_per_file.max(1),
            files_per_partition: files_per_partition.max(1),
            client: reqwest::Client::new(),
        }
    }

    /// Build from `GALEXIE_BUCKET_URL` (plus optional
    /// `GALEXIE_LEDGERS_PER_FILE` / `GALEXIE_FILES_PER_PARTITION`).
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let url = std::env::var("GALEXIE_BUCKET_URL")
            .ok()
            .filter(|u| !u.is_empty())?;
        let num = |k: &str, d: u32| {
            std::env::var(k)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(d)
        };
        Some(Self::with_schema(
            url,
            num("GALEXIE_LEDGERS_PER_FILE", GALEXIE_DEFAULT_LEDGERS_PER_FILE),
            num(
                "GALEXIE_FILES_PER_PARTITION",
                GALEXIE_DEFAULT_FILES_PER_PARTITION,
            ),
        ))
    }

    fn file_start(&self, ledger: u32) -> u32 {
        (ledger / self.ledgers_per_file) * self.ledgers_per_file
    }

    /// Object key of the batch file containing `ledger`.
    #[must_use]
    pub fn object_key(&self, ledger: u32) -> String {
        let mut key = String::new();
        if self.files_per_partition > 1 {
            let size = self
                .ledgers_per_file
                .saturating_mul(self.files_per_partition);
            let pstart = (ledger / size) * size;
            let pend = pstart.saturating_add(size - 1);
            key.push_str(&format!("{:08X}--{pstart}-{pend}/", u32::MAX - pstart));
        }
        let fstart = self.file_start(ledger);
        let fend = fstart.saturating_add(self.ledgers_per_file - 1);
        key.push_str(&format!("{:08X}--{fstart}", u32::MAX - fstart));
        if fstart != fend {
            key.push_str(&format!("-{fend}"));
        }
        key.push_str(".xdr.zstd");
        key
    }

    fn base_url(&self) -> String {
        let url = self.bucket_url.trim_end_matches('/');
        if let Some(rest) = url.strip_prefix("s3://") {
            let (bucket, prefix) = rest.split_once('/').unwrap_or((rest, ""));
            let base = format!("https://{bucket}.s3.amazonaws.com");
            if prefix.is_empty() {
                base
            } else {
                format!("{base}/{prefix}")
            }
        } else if let Some(rest) = url.strip_prefix("gs://") {
            format!("https://storage.googleapis.com/{rest}")
        } else {
            url.to_string()
        }
    }

    async fn fetch_batch(
        &self,
        key: String,
    ) -> std::result::Result<stellar_xdr::curr::LedgerCloseMetaBatch, GalexieError> {
        let url = format!("{}/{key}", self.base_url());
        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|source| GalexieError::Network {
                key: key.clone(),
                source,
            })?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Err(GalexieError::ObjectMissing { key });
        }
        if !resp.status().is_success() {
            return Err(GalexieError::Http { key, status });
        }
        let body = resp.bytes().await.map_err(|source| GalexieError::Network {
            key: key.clone(),
            source,
        })?;
        decode_galexie_batch(&body).map_err(|reason| GalexieError::Decode { key, reason })
    }
}

/// Decode one zstd-compressed XDR `LedgerCloseMetaBatch` object.
pub fn decode_galexie_batch(
    compressed: &[u8],
) -> std::result::Result<stellar_xdr::curr::LedgerCloseMetaBatch, String> {
    use stellar_xdr::curr::{LedgerCloseMetaBatch, Limits, ReadXdr};
    let raw = zstd::stream::decode_all(compressed).map_err(|e| format!("zstd: {e}"))?;
    LedgerCloseMetaBatch::from_xdr(raw, Limits::none()).map_err(|e| format!("xdr: {e}"))
}

/// Extract Soroban contract events from one `LedgerCloseMeta`, optionally
/// restricted to `contract_id` (a `C…` strkey).
#[must_use]
pub fn events_from_ledger_close_meta(
    meta: &stellar_xdr::curr::LedgerCloseMeta,
    contract_id: Option<&str>,
) -> Vec<IndexedEvent> {
    use stellar_xdr::curr::{
        ContractEvent, ContractEventBody, ContractEventType, LedgerCloseMeta, ScVal,
        TransactionMeta,
    };

    let (header, txs): (_, Vec<(&[u8; 32], &TransactionMeta)>) = match meta {
        LedgerCloseMeta::V0(_) => return Vec::new(), // pre-Soroban
        LedgerCloseMeta::V1(m) => (
            &m.ledger_header.header,
            m.tx_processing
                .iter()
                .map(|t| (&t.result.transaction_hash.0, &t.tx_apply_processing))
                .collect(),
        ),
        LedgerCloseMeta::V2(m) => (
            &m.ledger_header.header,
            m.tx_processing
                .iter()
                .map(|t| (&t.result.transaction_hash.0, &t.tx_apply_processing))
                .collect(),
        ),
    };
    let ledger = u64::from(header.ledger_seq);
    let close_time = header.scp_value.close_time.0;
    let created_at = DateTime::<Utc>::from_timestamp(i64::try_from(close_time).unwrap_or(0), 0)
        .unwrap_or_else(Utc::now);

    let mut out = Vec::new();
    for (tx_hash, tx_meta) in txs {
        // (op_index, events) per operation.
        let per_op: Vec<(usize, &[ContractEvent])> = match tx_meta {
            TransactionMeta::V3(v3) => v3
                .soroban_meta
                .as_ref()
                .map(|s| vec![(0, s.events.as_slice())])
                .unwrap_or_default(),
            TransactionMeta::V4(v4) => v4
                .operations
                .iter()
                .enumerate()
                .map(|(i, op)| (i, op.events.as_slice()))
                .collect(),
            _ => Vec::new(),
        };
        let tx_hash_hex = hex::encode(tx_hash);

        for (op_index, events) in per_op {
            for (event_index, event) in events.iter().enumerate() {
                if event.type_ != ContractEventType::Contract {
                    continue;
                }
                let Some(cid) = &event.contract_id else {
                    continue;
                };
                let cid = format!("{}", stellar_strkey::Contract(cid.0 .0));
                if contract_id.is_some_and(|want| want != cid) {
                    continue;
                }
                let ContractEventBody::V0(body) = &event.body;
                let event_type = match body.topics.first() {
                    Some(ScVal::Symbol(sym)) => sym.0.to_utf8_string_lossy(),
                    Some(ScVal::String(s)) => s.0.to_utf8_string_lossy(),
                    _ => "contract".to_string(),
                };
                let op_index = u32::try_from(op_index).unwrap_or(u32::MAX);
                let event_index = u32::try_from(event_index).unwrap_or(u32::MAX);
                out.push(IndexedEvent {
                    // Deterministic id so re-fetching a range is idempotent (#2769).
                    id: format!("galexie-{ledger}-{tx_hash_hex}-{op_index}-{event_index}"),
                    contract_id: cid,
                    event_type,
                    epoch: None,
                    hash: None,
                    timestamp: Some(close_time),
                    ledger,
                    transaction_hash: tx_hash_hex.clone(),
                    created_at,
                    verification_status: Some("backfilled".to_string()),
                    op_index,
                    event_index,
                });
            }
        }
    }
    out
}

#[async_trait::async_trait]
impl HistoricalEventSource for GalexieS3Source {
    fn name(&self) -> &str {
        "galexie-s3"
    }

    async fn fetch_events(
        &self,
        start: u64,
        end: u64,
        contract_id: Option<&str>,
    ) -> Result<Vec<IndexedEvent>> {
        use futures::{StreamExt, TryStreamExt};

        anyhow::ensure!(start <= end, "inverted range {start}-{end}");
        let start32 = u32::try_from(start).context("start ledger exceeds u32")?;
        let end32 = u32::try_from(end).context("end ledger exceeds u32")?;

        let mut keys = Vec::new();
        let mut seq = self.file_start(start32);
        while seq <= end32 {
            keys.push(self.object_key(seq));
            match seq.checked_add(self.ledgers_per_file) {
                Some(next) => seq = next,
                None => break,
            }
        }

        let batches: Vec<_> = futures::stream::iter(keys.into_iter().map(|k| self.fetch_batch(k)))
            .buffered(GALEXIE_FETCH_CONCURRENCY)
            .try_collect()
            .await
            .map_err(anyhow::Error::new)?;

        let mut events = Vec::new();
        for batch in &batches {
            for meta in batch.ledger_close_metas.iter() {
                let ledger_events = events_from_ledger_close_meta(meta, contract_id);
                events.extend(
                    ledger_events
                        .into_iter()
                        .filter(|e| e.ledger >= start && e.ledger <= end),
                );
            }
        }
        Ok(events)
    }
}

/// Shared handle to the backfill state, readable from the status endpoint.
pub type BackfillStateRef = Arc<RwLock<BackfillState>>;

// ── BackfillJob ───────────────────────────────────────────────────────────────

/// Orchestrates historical event backfill for a ledger range.
pub struct BackfillJob {
    event_indexer: Arc<EventIndexer>,
    rpc_client: Arc<StellarRpcClient>,
    state: BackfillStateRef,
    historical_source: Option<Arc<dyn HistoricalEventSource>>,
    /// All unrecoverable ranges seen since startup, for the health endpoint.
    unrecoverable: Arc<RwLock<Vec<UnrecoverableRange>>>,
}

impl BackfillJob {
    /// Create a new backfill job.
    #[must_use]
    pub fn new(
        event_indexer: Arc<EventIndexer>,
        rpc_client: Arc<StellarRpcClient>,
        state: BackfillStateRef,
    ) -> Self {
        Self {
            event_indexer,
            rpc_client,
            state,
            historical_source: None,
            unrecoverable: Arc::new(RwLock::new(Vec::new())),
        }
    }

    /// Use `source` to fill ranges that fall outside RPC retention.
    #[must_use]
    pub fn with_historical_source(mut self, source: Arc<dyn HistoricalEventSource>) -> Self {
        self.historical_source = Some(source);
        self
    }

    /// Every range flagged `unrecoverable_via_rpc` since startup.
    pub async fn unrecoverable_ranges(&self) -> Vec<UnrecoverableRange> {
        self.unrecoverable.read().await.clone()
    }

    /// Split `[from, to]` against RPC retention, record and alert on the
    /// out-of-window part, and return the in-window part (if any).
    async fn apply_retention(&self, from: u64, to: u64) -> Result<Option<(u64, u64)>> {
        let health = self
            .rpc_client
            .check_health()
            .await
            .map_err(|e| anyhow::anyhow!("RPC getHealth failed before backfill: {e}"))?;
        let split = split_by_retention(from, to, health.oldest_ledger, health.latest_ledger);

        if let Some((start, end)) = split.out_of_window {
            let range = UnrecoverableRange {
                start,
                end,
                reason: UnrecoverableReason::UnrecoverableViaRpc,
                rpc_oldest_ledger: health.oldest_ledger,
                detected_at: Utc::now(),
            };
            crate::observability::metrics::record_backfill_unrecoverable_range();
            error!(
                alert = "backfill_unrecoverable_via_rpc",
                start,
                end,
                rpc_oldest_ledger = health.oldest_ledger,
                "Backfill range is outside the RPC retention window; not marking it covered"
            );

            let recovered = match &self.historical_source {
                Some(src) => match src.fetch_events(start, end, None).await {
                    Ok(events) => {
                        // Events and `[start, end]` coverage are written in one
                        // transaction, so the range is only marked covered once
                        // the write has succeeded (#2984).
                        self.event_indexer
                            .index_events_with_scan_range(events, start, end)
                            .await?;
                        info!(
                            source = src.name(),
                            start, end, "Recovered range from historical source"
                        );
                        true
                    }
                    Err(e) => {
                        warn!(source = src.name(), start, end, error = %e, "Historical source failed");
                        false
                    }
                },
                None => false,
            };

            if !recovered {
                self.unrecoverable.write().await.push(range.clone());
                self.state.write().await.unrecoverable_ranges.push(range);
            }
        }
        Ok(split.in_window)
    }

    /// The last ledger the indexer has durably processed (its persisted
    /// `last_processed_ledger` cursor), or 0 when there is no checkpoint yet.
    ///
    /// A read failure is logged and also reported as 0. The resume endpoint
    /// then sees a gap wider than the retention window and asks for a manual
    /// backfill instead of guessing a starting point.
    pub async fn last_ledger(&self) -> u32 {
        match self.event_indexer.get_last_processed_ledger().await {
            Ok(Some(ledger)) => u32::try_from(ledger).unwrap_or(u32::MAX),
            Ok(None) => 0,
            Err(e) => {
                warn!(error = %e, "Failed to read the indexer checkpoint");
                0
            }
        }
    }

    /// Validate the request and spawn the backfill worker as a background task.
    ///
    /// Returns immediately; progress can be polled via the shared [`BackfillStateRef`].
    pub async fn start(&self, req: BackfillRequest) -> Result<()> {
        // Validate range
        if req.from_ledger > req.to_ledger {
            anyhow::bail!(
                "from_ledger ({}) must be <= to_ledger ({})",
                req.from_ledger,
                req.to_ledger
            );
        }
        let range = req.to_ledger - req.from_ledger;
        if range > MAX_BACKFILL_RANGE {
            anyhow::bail!(
                "Requested range ({} ledgers) exceeds maximum ({} ledgers). \
                 Split into smaller ranges.",
                range,
                MAX_BACKFILL_RANGE
            );
        }

        // Reject if already running
        {
            let state = self.state.read().await;
            if state.status == BackfillStatus::Running {
                anyhow::bail!("A backfill is already in progress");
            }
        }

        // Initialise state
        {
            let mut state = self.state.write().await;
            *state = BackfillState {
                status: BackfillStatus::Running,
                from_ledger: req.from_ledger,
                to_ledger: req.to_ledger,
                current_ledger: req.from_ledger,
                ledgers_total: range + 1,
                started_at: Some(Utc::now()),
                ..Default::default()
            };
        }

        // Split against the RPC retention window (#2770). Anything older than
        // `oldestLedger` is flagged and alerted on, never walked via RPC.
        let mut req = req;
        match self.apply_retention(req.from_ledger, req.to_ledger).await {
            Ok(Some((from, to))) => {
                req.from_ledger = from;
                req.to_ledger = to;
            }
            Ok(None) => {
                let mut state = self.state.write().await;
                state.status = BackfillStatus::Completed;
                state.finished_at = Some(Utc::now());
                warn!("Entire backfill range is outside RPC retention; nothing to fetch");
                return Ok(());
            }
            Err(e) => {
                let mut state = self.state.write().await;
                state.status = BackfillStatus::Failed;
                state.error = Some(e.to_string());
                state.finished_at = Some(Utc::now());
                return Err(e);
            }
        }

        // Detect gaps before starting so we can report them
        // If coverage cannot be read, fall back to the whole range rather
        // than silently treating it as fully indexed.
        let gaps = match self
            .event_indexer
            .detect_ledger_gaps(req.from_ledger, req.to_ledger)
            .await
        {
            Ok(gaps) => gaps,
            Err(e) => {
                warn!(error = %e, "Gap detection failed; backfilling the full range");
                vec![LedgerGap {
                    start: req.from_ledger,
                    end: req.to_ledger,
                }]
            }
        };

        {
            let mut state = self.state.write().await;
            state.gaps_detected = gaps.len() as u64;
        }

        if gaps.is_empty() {
            info!(
                from = req.from_ledger,
                to = req.to_ledger,
                "No gaps detected — range already fully indexed"
            );
        } else {
            info!(
                from = req.from_ledger,
                to = req.to_ledger,
                gaps = gaps.len(),
                "Starting backfill"
            );
        }

        // Spawn worker
        let indexer = Arc::clone(&self.event_indexer);
        let rpc = Arc::clone(&self.rpc_client);
        let state_ref = Arc::clone(&self.state);
        let delay_ms = req.delay_ms.unwrap_or(DEFAULT_BACKFILL_DELAY_MS);

        tokio::spawn(async move {
            let metrics = JobMetricsCollector::new("event-backfill");
            let result = run_backfill(indexer, rpc, state_ref.clone(), req, gaps, delay_ms).await;

            let mut state = state_ref.write().await;
            state.finished_at = Some(Utc::now());
            match result {
                Ok(()) => {
                    state.status = BackfillStatus::Completed;
                    info!(
                        events = state.events_indexed,
                        ledgers = state.ledgers_processed,
                        "Backfill completed"
                    );
                    metrics.complete_success();
                }
                Err(e) => {
                    state.status = BackfillStatus::Failed;
                    state.error = Some(e.to_string());
                    error!(error = %e, "Backfill failed");
                    metrics.complete_failure(&e.to_string());
                }
            }
        });

        Ok(())
    }

    /// Return a snapshot of the current backfill state.
    pub async fn status(&self) -> BackfillState {
        self.state.read().await.clone()
    }
}

// ── Worker ────────────────────────────────────────────────────────────────────

/// A contiguous ledger range that has never been scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerGap {
    pub start: u64,
    pub end: u64,
}

/// Core backfill loop. Iterates over detected gaps, fetches ledgers from the
/// RPC in pages, and indexes any contract events found.
async fn run_backfill(
    indexer: Arc<EventIndexer>,
    rpc: Arc<StellarRpcClient>,
    state_ref: BackfillStateRef,
    req: BackfillRequest,
    gaps: Vec<LedgerGap>,
    delay_ms: u64,
) -> Result<()> {
    // Only truly missing ranges are requested from RPC (#2765): if gap
    // detection found nothing, the whole range is already covered.
    let ranges_to_process = ranges_to_process(&gaps);

    for (range_start, range_end) in ranges_to_process {
        let mut cursor: Option<String> = None;
        let mut current = range_start;

        let mut events_buffer = Vec::new();
        let mut chunk_ledgers = 0;
        // First ledger of the not-yet-committed chunk; committed together
        // with the events as a scanned range.
        let mut chunk_start: Option<u64> = None;

        loop {
            // Fetch a page of ledgers
            let result = rpc
                .fetch_ledgers(Some(current), BACKFILL_PAGE_SIZE, cursor.as_deref())
                .await
                .context("RPC fetch_ledgers failed during backfill")?;

            let fetched_count = result.ledgers.len() as u64;
            if fetched_count == 0 {
                break;
            }

            let mut page_events: u64 = 0;

            // Capture each ledger's protocol version for replay (#2768).
            // Best-effort: a header write failure must not abort the backfill.
            if let Err(e) = indexer.record_ledger_headers(&result.ledgers).await {
                warn!(error = %e, "Failed to record ledger headers");
            }

            for ledger in &result.ledgers {
                if ledger.sequence > range_end {
                    // Past the requested range — stop this gap's loop
                    break;
                }

                // Build synthetic events from ledger metadata.
                let events = extract_events_from_ledger(ledger, req.contract_id.as_deref());
                page_events += events.len() as u64;
                events_buffer.extend(events);
                chunk_ledgers += 1;
                let start = *chunk_start.get_or_insert(ledger.sequence);

                if chunk_ledgers >= 1000 {
                    if let Err(e) = indexer
                        .index_events_with_scan_range(
                            std::mem::take(&mut events_buffer),
                            start,
                            ledger.sequence,
                        )
                        .await
                    {
                        warn!(ledger = ledger.sequence, error = %e, "Failed to index event chunk — aborting");
                        return Err(e);
                    }
                    chunk_ledgers = 0;
                    chunk_start = None;
                }

                // Update progress
                {
                    let mut state = state_ref.write().await;
                    state.current_ledger = ledger.sequence;
                    state.ledgers_processed += 1;
                }
            }

            // Update events indexed for the page
            {
                let mut state = state_ref.write().await;
                state.events_indexed += page_events;
            }

            // Check if we've covered the range
            let last_ledger = result.ledgers.last().map(|l| l.sequence).unwrap_or(current);

            if last_ledger >= range_end || result.cursor.is_none() {
                break;
            }

            cursor = result.cursor;
            current = last_ledger + 1;

            // Rate-limit between pages
            if delay_ms > 0 {
                sleep(Duration::from_millis(delay_ms)).await;
            }
        }

        // Commit the remaining chunk for this gap, even when it produced no
        // events: the scanned range still has to be recorded as covered.
        // `current` has already been advanced past the last processed ledger,
        // so use the state's `current_ledger` as the checkpoint target.
        if let Some(start) = chunk_start {
            let current_ledger = state_ref.read().await.current_ledger;
            if let Err(e) = indexer
                .index_events_with_scan_range(
                    std::mem::take(&mut events_buffer),
                    start,
                    current_ledger,
                )
                .await
            {
                warn!(ledger = current_ledger, error = %e, "Failed to index remaining event chunk — aborting");
                return Err(e);
            }
        }
    }

    Ok(())
}

/// Ranges the worker should fetch: exactly the detected gaps. An empty
/// list means the requested range is already fully covered.
fn ranges_to_process(gaps: &[LedgerGap]) -> Vec<(u64, u64)> {
    gaps.iter().map(|g| (g.start, g.end)).collect()
}

/// Extract [`IndexedEvent`]s from a single [`crate::rpc::stellar::RpcLedger`].
///
/// In a full implementation this would decode `ledger.metadata_xdr` using the
/// `stellar-xdr` crate to extract Soroban contract events. For now it emits a
/// single ledger-checkpoint event per ledger so that gap detection and progress
/// tracking work end-to-end without requiring XDR parsing.
fn extract_events_from_ledger(
    ledger: &crate::rpc::stellar::RpcLedger,
    contract_id_filter: Option<&str>,
) -> Vec<IndexedEvent> {
    // Parse the close time from the ledger
    let timestamp = chrono::DateTime::parse_from_rfc3339(&ledger.ledger_close_time)
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now());

    let contract_id = contract_id_filter
        .unwrap_or("backfill-checkpoint")
        .to_string();

    // Emit one checkpoint event per ledger so the ledger is marked as indexed.
    vec![IndexedEvent {
        // Deterministic id: a retried page must map to the same row (#2769).
        id: format!("backfill-{}", ledger.sequence),
        contract_id,
        event_type: "LEDGER_CHECKPOINT".to_string(),
        epoch: None,
        hash: Some(ledger.hash.clone()),
        timestamp: Some(timestamp.timestamp() as u64),
        ledger: ledger.sequence,
        transaction_hash: ledger.hash.clone(),
        created_at: timestamp,
        verification_status: Some("backfilled".to_string()),
        op_index: 0,
        event_index: 0,
    }]
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backfill_state_default_is_idle() {
        let state = BackfillState::default();
        assert_eq!(state.status, BackfillStatus::Idle);
        assert_eq!(state.events_indexed, 0);
        assert!(state.started_at.is_none());
    }

    #[test]
    fn no_gaps_means_nothing_to_fetch() {
        // Regression for #2765: an empty gap list used to trigger a walk of
        // the full requested range.
        assert!(ranges_to_process(&[]).is_empty());
        assert_eq!(
            ranges_to_process(&[
                LedgerGap { start: 5, end: 9 },
                LedgerGap { start: 20, end: 20 }
            ]),
            vec![(5, 9), (20, 20)]
        );
    }

    #[test]
    fn backfill_request_serialises() {
        let req = BackfillRequest {
            from_ledger: 1000,
            to_ledger: 2000,
            contract_id: None,
            delay_ms: Some(100),
        };
        let json = serde_json::to_string(&req).expect("BackfillRequest should serialize");
        assert!(json.contains("from_ledger"));
        assert!(json.contains("1000"));
    }

    #[tokio::test]
    async fn start_rejects_inverted_range() {
        let _guard = crate::lock_env_test();
        use crate::database::Database;
        use crate::db::schema::Schema;

        let pool = sqlx::SqlitePool::connect(":memory:")
            .await
            .expect("in-memory sqlite pool should connect");
        sqlx::query(Schema::CREATE_CONTRACT_EVENTS)
            .execute(&pool)
            .await
            .expect("contract_events table creation should succeed");
        sqlx::query(Schema::CREATE_CONTRACT_EVENTS_INDEXES)
            .execute(&pool)
            .await
            .expect("contract_events indexes creation should succeed");
        let db = Arc::new(Database::new(pool));
        let indexer = Arc::new(EventIndexer::new(db));
        let rpc = Arc::new(StellarRpcClient::new_with_defaults(true));
        let state = Arc::new(RwLock::new(BackfillState::default()));
        let job = BackfillJob::new(indexer, rpc, state);

        let result = job
            .start(BackfillRequest {
                from_ledger: 2000,
                to_ledger: 1000,
                contract_id: None,
                delay_ms: None,
            })
            .await;

        assert!(result.is_err());
        assert!(result
            .expect_err("start should reject an inverted range")
            .to_string()
            .contains("must be <="));
    }

    #[tokio::test]
    async fn start_rejects_oversized_range() {
        let _guard = crate::lock_env_test();
        use crate::database::Database;
        use crate::db::schema::Schema;

        let pool = sqlx::SqlitePool::connect(":memory:")
            .await
            .expect("in-memory sqlite pool should connect");
        sqlx::query(Schema::CREATE_CONTRACT_EVENTS)
            .execute(&pool)
            .await
            .expect("contract_events table creation should succeed");
        sqlx::query(Schema::CREATE_CONTRACT_EVENTS_INDEXES)
            .execute(&pool)
            .await
            .expect("contract_events indexes creation should succeed");
        let db = Arc::new(Database::new(pool));
        let indexer = Arc::new(EventIndexer::new(db));
        let rpc = Arc::new(StellarRpcClient::new_with_defaults(true));
        let state = Arc::new(RwLock::new(BackfillState::default()));
        let job = BackfillJob::new(indexer, rpc, state);

        let result = job
            .start(BackfillRequest {
                from_ledger: 1,
                to_ledger: MAX_BACKFILL_RANGE + 10,
                contract_id: None,
                delay_ms: None,
            })
            .await;

        assert!(result.is_err());
        assert!(result
            .expect_err("start should reject an oversized range")
            .to_string()
            .contains("exceeds maximum"));
    }

    #[tokio::test]
    async fn start_rejects_concurrent_run() {
        let _guard = crate::lock_env_test();
        use crate::database::Database;
        use crate::db::schema::Schema;

        let pool = sqlx::SqlitePool::connect(":memory:")
            .await
            .expect("in-memory sqlite pool should connect");
        sqlx::query(Schema::CREATE_CONTRACT_EVENTS)
            .execute(&pool)
            .await
            .expect("contract_events table creation should succeed");
        sqlx::query(Schema::CREATE_CONTRACT_EVENTS_INDEXES)
            .execute(&pool)
            .await
            .expect("contract_events indexes creation should succeed");
        let db = Arc::new(Database::new(pool));
        let indexer = Arc::new(EventIndexer::new(db));
        let rpc = Arc::new(StellarRpcClient::new_with_defaults(true));
        let state = Arc::new(RwLock::new(BackfillState {
            status: BackfillStatus::Running,
            ..Default::default()
        }));
        let job = BackfillJob::new(indexer, rpc, state);

        let result = job
            .start(BackfillRequest {
                from_ledger: 1000,
                to_ledger: 2000,
                contract_id: None,
                delay_ms: None,
            })
            .await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("already in progress"));
    }

    #[test]
    fn split_fully_in_window() {
        let s = split_by_retention(150, 180, 100, 200);
        assert_eq!(s.in_window, Some((150, 180)));
        assert_eq!(s.out_of_window, None);
    }

    #[test]
    fn split_straddles_oldest_ledger() {
        let s = split_by_retention(50, 150, 100, 200);
        assert_eq!(s.out_of_window, Some((50, 99)));
        assert_eq!(s.in_window, Some((100, 150)));
    }

    #[test]
    fn split_fully_out_of_window() {
        let s = split_by_retention(10, 20, 100, 200);
        assert_eq!(s.out_of_window, Some((10, 20)));
        assert_eq!(s.in_window, None);
    }

    #[test]
    fn split_clamps_future_ledgers_and_rejects_inverted() {
        let s = split_by_retention(190, 500, 100, 200);
        assert_eq!(s.in_window, Some((190, 200)));
        assert_eq!(split_by_retention(5, 1, 0, 10), RetentionSplit::default());
    }

    async fn job_with_db() -> (BackfillJob, Arc<crate::database::Database>) {
        use crate::database::Database;
        use crate::db::schema::Schema;
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect(":memory:")
            .await
            .expect("pool");
        for q in [
            Schema::CREATE_CONTRACT_EVENTS,
            Schema::CREATE_CONTRACT_EVENTS_INDEXES,
            Schema::CREATE_BACKFILL_STATE,
            Schema::CREATE_LEDGER_SCAN_RANGES,
        ] {
            sqlx::query(q).execute(&pool).await.expect("schema");
        }
        let db = Arc::new(Database::new(pool));
        let indexer = Arc::new(EventIndexer::new(Arc::clone(&db)));
        let rpc = Arc::new(StellarRpcClient::new_with_defaults(true));
        let state = Arc::new(RwLock::new(BackfillState::default()));
        (BackfillJob::new(indexer, rpc, state), db)
    }

    #[tokio::test]
    async fn out_of_window_range_is_flagged_and_not_covered() {
        use crate::rpc::mock_stellar::{MOCK_LATEST_LEDGER, MOCK_OLDEST_LEDGER};
        let _guard = crate::lock_env_test();
        let (job, db) = job_with_db().await;

        // Mock RPC reports oldestLedger > requested start.
        let start = MOCK_OLDEST_LEDGER - 100;
        let in_window = job
            .apply_retention(start, MOCK_LATEST_LEDGER)
            .await
            .expect("retention");
        assert_eq!(in_window, Some((MOCK_OLDEST_LEDGER, MOCK_LATEST_LEDGER)));

        let flagged = job.unrecoverable_ranges().await;
        assert_eq!(flagged.len(), 1);
        assert_eq!(flagged[0].start, start);
        assert_eq!(flagged[0].end, MOCK_OLDEST_LEDGER - 1);
        assert_eq!(flagged[0].reason, UnrecoverableReason::UnrecoverableViaRpc);
        assert_eq!(job.status().await.unrecoverable_ranges.len(), 1);

        // Nothing was written for the out-of-window part.
        let covered: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM contract_events WHERE ledger < ?")
                .bind(MOCK_OLDEST_LEDGER as i64)
                .fetch_one(db.pool())
                .await
                .expect("count");
        assert_eq!(covered, 0);
    }

    #[tokio::test]
    async fn in_window_range_is_not_flagged() {
        use crate::rpc::mock_stellar::{MOCK_LATEST_LEDGER, MOCK_OLDEST_LEDGER};
        let _guard = crate::lock_env_test();
        let (job, _db) = job_with_db().await;
        let in_window = job
            .apply_retention(MOCK_OLDEST_LEDGER, MOCK_LATEST_LEDGER)
            .await
            .expect("retention");
        assert_eq!(in_window, Some((MOCK_OLDEST_LEDGER, MOCK_LATEST_LEDGER)));
        assert!(job.unrecoverable_ranges().await.is_empty());
    }

    #[tokio::test]
    async fn failing_historical_source_keeps_range_flagged() {
        use crate::rpc::mock_stellar::MOCK_OLDEST_LEDGER;
        let _guard = crate::lock_env_test();
        let (job, _db) = job_with_db().await;
        // Nothing listens here, so every fetch fails with a retryable error.
        let job = job
            .with_historical_source(Arc::new(GalexieS3Source::new("http://127.0.0.1:9/ledgers")));
        let in_window = job
            .apply_retention(1, MOCK_OLDEST_LEDGER - 1)
            .await
            .expect("retention");
        assert_eq!(in_window, None);
        assert_eq!(job.unrecoverable_ranges().await.len(), 1);
    }

    // ── Galexie decoding (#2984) ────────────────────────────────────────────

    fn fixture_batch() -> Vec<u8> {
        use stellar_xdr::curr::{
            ContractEvent, ContractEventBody, ContractEventType, ContractEventV0, ContractId, Hash,
            LedgerCloseMeta, LedgerCloseMetaBatch, LedgerCloseMetaV2, Limits, OperationMetaV2,
            ScSymbol, ScVal, TimePoint, TransactionMeta, TransactionMetaV4,
            TransactionResultMetaV1, WriteXdr,
        };
        let event = |contract: u8, ty: ContractEventType, topic: &str| ContractEvent {
            contract_id: Some(ContractId(Hash([contract; 32]))),
            type_: ty,
            body: ContractEventBody::V0(ContractEventV0 {
                topics: vec![ScVal::Symbol(ScSymbol(topic.try_into().unwrap()))]
                    .try_into()
                    .unwrap(),
                data: ScVal::U32(1),
            }),
            ..Default::default()
        };
        let mut tx = TransactionResultMetaV1::default();
        tx.result.transaction_hash = Hash([9; 32]);
        tx.tx_apply_processing = TransactionMeta::V4(TransactionMetaV4 {
            operations: vec![OperationMetaV2 {
                events: vec![
                    event(1, ContractEventType::Contract, "transfer"),
                    event(1, ContractEventType::Diagnostic, "debug"),
                    event(2, ContractEventType::Contract, "mint"),
                ]
                .try_into()
                .unwrap(),
                ..Default::default()
            }]
            .try_into()
            .unwrap(),
            ..Default::default()
        });
        let mut meta = LedgerCloseMetaV2::default();
        meta.ledger_header.header.ledger_seq = 100;
        meta.ledger_header.header.scp_value.close_time = TimePoint(1_700_000_000);
        meta.tx_processing = vec![tx].try_into().unwrap();
        let batch = LedgerCloseMetaBatch {
            start_sequence: 100,
            end_sequence: 100,
            ledger_close_metas: vec![LedgerCloseMeta::V2(meta)].try_into().unwrap(),
        };
        zstd::stream::encode_all(&batch.to_xdr(Limits::none()).unwrap()[..], 3).unwrap()
    }

    #[test]
    fn galexie_fixture_batch_decodes_contract_events() {
        let batch = decode_galexie_batch(&fixture_batch()).expect("decode");
        let all: Vec<_> = batch
            .ledger_close_metas
            .iter()
            .flat_map(|m| events_from_ledger_close_meta(m, None))
            .collect();
        // The diagnostic event is skipped.
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].event_type, "transfer");
        assert_eq!(all[1].event_type, "mint");
        assert_eq!(all[0].ledger, 100);
        assert_eq!(all[0].timestamp, Some(1_700_000_000));
        assert_eq!(all[0].transaction_hash, hex::encode([9u8; 32]));
        assert_eq!((all[1].op_index, all[1].event_index), (0, 2));

        let c1 = stellar_strkey::Contract([1; 32])
            .to_string()
            .as_str()
            .to_owned();
        let only: Vec<_> = batch
            .ledger_close_metas
            .iter()
            .flat_map(|m| events_from_ledger_close_meta(m, Some(&c1)))
            .collect();
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].contract_id, c1);
    }

    #[test]
    fn galexie_object_keys_follow_datastore_schema() {
        let src = GalexieS3Source::new("s3://bucket/ledgers/pubnet");
        assert_eq!(
            src.object_key(100),
            "FFFFFFFF--0-63999/FFFFFF9B--100.xdr.zstd"
        );
        let multi = GalexieS3Source::with_schema("gs://b/p", 64, 1);
        assert_eq!(multi.object_key(100), "FFFFFFBF--64-127.xdr.zstd");
        assert_eq!(
            src.base_url(),
            "https://bucket.s3.amazonaws.com/ledgers/pubnet"
        );
        assert_eq!(multi.base_url(), "https://storage.googleapis.com/b/p");
    }

    #[test]
    fn galexie_missing_object_is_retryable() {
        assert!(GalexieError::ObjectMissing { key: "k".into() }.is_retryable());
        assert!(GalexieError::Http {
            key: "k".into(),
            status: 503
        }
        .is_retryable());
        assert!(!GalexieError::Decode {
            key: "k".into(),
            reason: "x".into()
        }
        .is_retryable());
    }

    #[tokio::test]
    async fn range_is_covered_only_after_historical_write() {
        use crate::rpc::mock_stellar::MOCK_OLDEST_LEDGER;

        struct Fixed;
        #[async_trait::async_trait]
        impl HistoricalEventSource for Fixed {
            fn name(&self) -> &str {
                "fixed"
            }
            async fn fetch_events(
                &self,
                _: u64,
                _: u64,
                _: Option<&str>,
            ) -> Result<Vec<IndexedEvent>> {
                let batch = decode_galexie_batch(&fixture_batch()).unwrap();
                Ok(batch
                    .ledger_close_metas
                    .iter()
                    .flat_map(|m| events_from_ledger_close_meta(m, None))
                    .collect())
            }
        }

        let _guard = crate::lock_env_test();
        let (job, db) = job_with_db().await;
        let job = job.with_historical_source(Arc::new(Fixed));
        job.apply_retention(1, MOCK_OLDEST_LEDGER - 1)
            .await
            .expect("retention");
        assert!(job.unrecoverable_ranges().await.is_empty());
        let covered: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM ledger_scan_ranges WHERE start_ledger <= 1 AND end_ledger >= ?",
        )
        .bind(i64::try_from(MOCK_OLDEST_LEDGER - 1).unwrap())
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(covered, 1);
    }
}
