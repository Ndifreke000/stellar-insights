use anyhow::{Context, Result};
use base64::{engine::general_purpose, Engine as _};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant};
use stellar_xdr::curr::{
    ContractDataDurability, ContractId, DecoratedSignature, Hash, LedgerEntryData, LedgerKey,
    LedgerKeyContractData, Limits, ReadXdr, ScAddress, ScSymbol, ScVal, ScVec, Signature,
    SignatureHint, TransactionEnvelope, TransactionSignaturePayload,
    TransactionSignaturePayloadTaggedTransaction, WriteXdr,
};

use crate::services::envelope_policy;
use crate::services::signature_audit::{SignatureAuditor, SignatureStatus};
use crate::services::snapshot_chain::{self, ChainRecord};
use crate::services::transaction_signer::{
    self, signature_hint_from_public_key, verify_ed25519_signature, LocalSeedSigner,
    TransactionSigner,
};
use crate::snapshot::verify::OnChainRecord;
use tracing::{debug, error, info, warn};

/// Computes the Stellar `NETWORK_ID` for a given network passphrase, per the
/// Stellar protocol's transaction signature base definition
/// (`NETWORK_ID = SHA256(network_passphrase)`).
fn network_id(passphrase: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(passphrase.as_bytes());
    hasher.finalize().into()
}

const MAX_RETRIES: u32 = 3;
const INITIAL_BACKOFF_MS: u64 = 1000;
const BACKOFF_MULTIPLIER: u64 = 2;
const REQUEST_TIMEOUT_SECS: u64 = 30;

/// Configuration for the contract service
#[derive(Clone)]
pub struct ContractConfig {
    /// Soroban RPC endpoint URL
    pub rpc_url: String,
    /// Contract address (ID) on Stellar
    pub contract_id: String,
    /// Network passphrase (e.g., "Test SDF Network ; September 2015" for testnet)
    pub network_passphrase: String,
    /// Source account secret key for signing transactions
    pub source_secret_key: String,
}

// Manual Debug so the signing seed never ends up in logs or panic messages.
impl std::fmt::Debug for ContractConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContractConfig")
            .field("rpc_url", &self.rpc_url)
            .field("contract_id", &self.contract_id)
            .field("network_passphrase", &self.network_passphrase)
            .field("source_secret_key", &"[REDACTED]")
            .finish()
    }
}

/// Service for interacting with the Soroban snapshot contract
#[derive(Clone)]
pub struct ContractService {
    client: Client,
    config: ContractConfig,
    /// Transaction signing backend. `None` on read-only clients; submitting
    /// without one fails with an explicit error.
    signer: Option<Arc<dyn TransactionSigner>>,
    /// Audit trail for every signature attempt (tracing + optional DB).
    auditor: SignatureAuditor,
}

/// RPC request structure for Soroban
#[derive(Debug, Serialize)]
struct JsonRpcRequest {
    jsonrpc: String,
    id: u64,
    method: String,
    params: serde_json::Value,
}

/// RPC response structure
#[derive(Debug, Deserialize)]
struct JsonRpcResponse<T> {
    #[serde(default)]
    result: Option<T>,
    #[serde(default)]
    error: Option<RpcError>,
}

/// RPC error details
#[derive(Debug, Deserialize, Clone)]
struct RpcError {
    code: i32,
    message: String,
    #[serde(default)]
    data: Option<serde_json::Value>,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.data {
            Some(data) => write!(f, "{} (code={}, data={})", self.message, self.code, data),
            None => write!(f, "{} (code={})", self.message, self.code),
        }
    }
}

/// Classification of contract submission errors for retry and fee-bump handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmissionErrorKind {
    /// Account sequence number mismatch (`tx_bad_seq`); retry with fresh sequence.
    BadSequence,
    /// Transaction fee too low (`tx_insufficient_fee`); retry with bumped fee.
    InsufficientFee,
    /// Transient RPC or network error; retry with exponential backoff.
    Transient,
    /// Non-retryable configuration or policy error.
    Fatal,
}

/// Classify a submission error message into a retry/fee-bump category.
#[must_use]
pub fn classify_submission_error(err_msg: &str) -> SubmissionErrorKind {
    let lower = err_msg.to_ascii_lowercase();
    if lower.contains("tx_bad_seq") || lower.contains("bad sequence") {
        SubmissionErrorKind::BadSequence
    } else if lower.contains("tx_insufficient_fee") || lower.contains("insufficient fee") {
        SubmissionErrorKind::InsufficientFee
    } else if lower.contains("no transaction signer configured")
        || lower.contains("envelope policy")
        || lower.contains("invalid contract")
    {
        SubmissionErrorKind::Fatal
    } else {
        SubmissionErrorKind::Transient
    }
}

/// Configurable retry and fee-bump policy for snapshot submissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubmissionRetryPolicy {
    pub max_retries: u32,
    pub base_fee_stroops: u64,
    pub fee_bump_multiplier: u64,
    pub max_fee_stroops: u64,
    pub initial_backoff_ms: u64,
    pub backoff_multiplier: u64,
}

impl Default for SubmissionRetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: MAX_RETRIES,
            base_fee_stroops: 100_000,
            fee_bump_multiplier: 2,
            max_fee_stroops: 10_000_000,
            initial_backoff_ms: INITIAL_BACKOFF_MS,
            backoff_multiplier: BACKOFF_MULTIPLIER,
        }
    }
}

impl SubmissionRetryPolicy {
    /// Compute the next fee in stroops after a `tx_insufficient_fee` error, capped at `max_fee_stroops`.
    #[must_use]
    pub fn bumped_fee(&self, current_fee: u64) -> u64 {
        current_fee
            .saturating_mul(self.fee_bump_multiplier.max(2))
            .min(self.max_fee_stroops)
    }
}

/// Execute a submission attempt closure with retry on `tx_bad_seq`, fee-bump on
/// `tx_insufficient_fee`, and exponential backoff on transient errors.
pub async fn execute_with_retry<F, Fut>(
    policy: &SubmissionRetryPolicy,
    mut attempt_fn: F,
) -> Result<SubmissionResult>
where
    F: FnMut(u32, u64, bool) -> Fut,
    Fut: std::future::Future<Output = Result<SubmissionResult>>,
{
    let mut attempt = 0u32;
    let mut current_fee = policy.base_fee_stroops;
    let mut refresh_sequence = false;
    let mut backoff_ms = policy.initial_backoff_ms;

    loop {
        attempt += 1;

        match attempt_fn(attempt, current_fee, refresh_sequence).await {
            Ok(result) => return Ok(result),
            Err(e) => {
                let kind = classify_submission_error(&e.to_string());
                if kind == SubmissionErrorKind::Fatal || attempt >= policy.max_retries {
                    return Err(e).context(format!(
                        "Failed to submit snapshot after {attempt} attempt(s) (kind={kind:?})"
                    ));
                }

                match kind {
                    SubmissionErrorKind::BadSequence => {
                        refresh_sequence = true;
                        warn!(
                            "Attempt {}/{} hit tx_bad_seq: {}. Retrying with fresh sequence...",
                            attempt, policy.max_retries, e
                        );
                    }
                    SubmissionErrorKind::InsufficientFee => {
                        let next_fee = policy.bumped_fee(current_fee);
                        warn!(
                            "Attempt {}/{} hit tx_insufficient_fee: {}. Bumping fee from {} to {} stroops...",
                            attempt, policy.max_retries, e, current_fee, next_fee
                        );
                        current_fee = next_fee;
                        refresh_sequence = false;
                    }
                    SubmissionErrorKind::Transient => {
                        refresh_sequence = false;
                        warn!(
                            "Attempt {}/{} failed: {}. Retrying in {}ms...",
                            attempt, policy.max_retries, e, backoff_ms
                        );
                    }
                    SubmissionErrorKind::Fatal => unreachable!(),
                }

                if backoff_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                    backoff_ms = backoff_ms.saturating_mul(policy.backoff_multiplier);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmissionResult {
    pub hash: String,
    pub transaction_hash: String,
    pub ledger: u64,
    pub timestamp: u64,
}

impl ContractService {
    #[must_use]
    pub fn new(config: ContractConfig) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
            .build()
            .expect("Failed to build HTTP client");

        // Backwards-compatible construction: a non-empty secret seed becomes
        // a local signer. `from_env` is the production entry point and picks
        // the backend via TX_SIGNER_BACKEND instead.
        let signer = if config.source_secret_key.trim().is_empty() {
            None
        } else {
            LocalSeedSigner::from_secret_seed(&config.source_secret_key)
                .ok()
                .map(|s| Arc::new(s) as Arc<dyn TransactionSigner>)
        };

        Self {
            client,
            config,
            signer,
            auditor: SignatureAuditor::default(),
        }
    }

    /// Attach a specific signer (tests, or callers that built one themselves).
    #[must_use]
    pub fn with_signer(mut self, signer: Arc<dyn TransactionSigner>) -> Self {
        self.signer = Some(signer);
        self
    }

    /// Persist signature audit records to the given database pool, in
    /// addition to the always-on tracing events.
    #[must_use]
    pub fn with_audit_pool(mut self, pool: sqlx::SqlitePool) -> Self {
        self.auditor = SignatureAuditor::new(Some(pool));
        self
    }

    /// Create from environment variables.
    ///
    /// The signing backend is selected by `TX_SIGNER_BACKEND`
    /// (`local` default, `gcp-kms`, `aws-kms`); see
    /// `services::transaction_signer` for the full variable list. With a KMS
    /// backend no secret seed is loaded into process memory.
    pub async fn from_env() -> Result<Self> {
        let config = ContractConfig {
            rpc_url: std::env::var("SOROBAN_RPC_URL")
                .unwrap_or_else(|_| "https://soroban-testnet.stellar.org".to_string()),
            contract_id: std::env::var("SNAPSHOT_CONTRACT_ID")
                .context("SNAPSHOT_CONTRACT_ID environment variable not set")?,
            network_passphrase: std::env::var("STELLAR_NETWORK_PASSPHRASE")
                .unwrap_or_else(|_| "Test SDF Network ; September 2015".to_string()),
            // Only used by the local signer backend; KMS backends ignore it.
            source_secret_key: std::env::var("STELLAR_SOURCE_SECRET_KEY").unwrap_or_default(),
        };

        let signer = transaction_signer::signer_from_env().await?;
        Ok(Self::new(config).with_signer(signer))
    }

    /// Create a read-only client from environment variables.
    ///
    /// Reads go through `getLedgerEntries`, which needs no source account and
    /// no signer, so only `SNAPSHOT_CONTRACT_ID` is required. Calling the
    /// submit path on a read-only client fails with an explicit "no signer"
    /// error.
    pub fn read_only_from_env() -> Result<Self> {
        let config = ContractConfig {
            rpc_url: std::env::var("SOROBAN_RPC_URL")
                .unwrap_or_else(|_| "https://soroban-testnet.stellar.org".to_string()),
            contract_id: std::env::var("SNAPSHOT_CONTRACT_ID")
                .context("SNAPSHOT_CONTRACT_ID environment variable not set")?,
            network_passphrase: std::env::var("STELLAR_NETWORK_PASSPHRASE")
                .unwrap_or_else(|_| "Test SDF Network ; September 2015".to_string()),
            source_secret_key: String::new(),
        };

        Ok(Self::new(config))
    }

    pub async fn submit_snapshot(&self, hash: [u8; 32], epoch: u64) -> Result<SubmissionResult> {
        self.submit_snapshot_hash(hash, epoch).await
    }

    /// Submit a snapshot hash to the on-chain contract
    ///
    /// This function will:
    /// 1. Build and simulate the transaction
    /// 2. Sign the transaction
    /// 3. Submit to the network
    /// 4. Wait for confirmation
    /// 5. Retry on transient failures
    ///
    /// # Arguments
    /// * `hash` - 32-byte snapshot hash
    /// * `epoch` - Epoch identifier
    ///
    /// # Returns
    /// Result containing submission details or error
    pub async fn submit_snapshot_hash(
        &self,
        hash: [u8; 32],
        epoch: u64,
    ) -> Result<SubmissionResult> {
        info!(
            "Submitting snapshot hash for epoch {}: {}",
            epoch,
            hex::encode(hash)
        );

        let policy = SubmissionRetryPolicy::default();
        let result = execute_with_retry(&policy, |attempt, fee_stroops, refresh_seq| async move {
            debug!(
                attempt,
                fee_stroops, refresh_seq, epoch, "Executing contract snapshot submission attempt"
            );
            self.try_submit_snapshot(hash, epoch).await
        })
        .await;

        match &result {
            Ok(res) => info!(
                "✓ Successfully submitted snapshot for epoch {} (tx: {}, ledger: {})",
                epoch, res.transaction_hash, res.ledger
            ),
            Err(e) => error!("✗ Failed to submit snapshot for epoch {}: {}", epoch, e),
        }

        result
    }

    /// Single attempt to submit snapshot (without retry logic)
    async fn try_submit_snapshot(&self, hash: [u8; 32], epoch: u64) -> Result<SubmissionResult> {
        // Step 1: Build the contract invocation
        debug!("Building contract invocation for epoch {}", epoch);
        let invoke_args = self.build_invoke_args(hash, epoch)?;

        // Step 2: Simulate the transaction
        debug!("Simulating transaction");
        let simulated = self.simulate_transaction(&invoke_args).await?;

        // Step 3: Prepare and sign the transaction
        debug!("Preparing and signing transaction");
        let signed_xdr = self
            .prepare_and_sign_transaction(&simulated, hash, epoch)
            .await?;

        // Step 4: Send the transaction
        debug!("Sending transaction to network");
        let tx_hash = self.send_transaction(&signed_xdr).await?;

        // Step 5: Wait for transaction confirmation
        debug!("Waiting for transaction confirmation: {}", tx_hash);
        let result = self.wait_for_transaction(&tx_hash, epoch).await?;

        Ok(result)
    }

    /// Build contract invocation arguments
    fn build_invoke_args(&self, hash: [u8; 32], epoch: u64) -> Result<serde_json::Value> {
        // Convert hash to hex for the contract call
        let hash_hex = hex::encode(hash);

        // Build Soroban contract invocation parameters
        // Format: invoke contract_id submit_snapshot [hash_bytes, epoch_u64]
        Ok(json!({
            "contractId": self.config.contract_id,
            "function": "submit_snapshot",
            "args": [
                {
                    "type": "bytes",
                    "value": hash_hex
                },
                {
                    "type": "u64",
                    "value": epoch.to_string()
                }
            ]
        }))
    }

    /// Simulate the transaction to get resource estimates
    async fn simulate_transaction(
        &self,
        invoke_args: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let request = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: 1,
            method: "simulateTransaction".to_string(),
            params: json!({
                "transaction": invoke_args
            }),
        };

        let response = self
            .client
            .post(&self.config.rpc_url)
            .json(&request)
            .send()
            .await
            .context("Failed to send simulation request")?;

        let status = response.status();
        let body: JsonRpcResponse<serde_json::Value> = response
            .json()
            .await
            .context("Failed to parse simulation response")?;

        if let Some(error) = body.error {
            return Err(anyhow::anyhow!(
                "Transaction simulation failed: {} (code: {})",
                error.message,
                error.code
            ));
        }

        body.result
            .ok_or_else(|| anyhow::anyhow!("No simulation result returned (status: {status})"))
    }

    /// Prepare and sign the transaction using the Soroban RPC simulation result.
    ///
    /// The simulation response contains a `transactionData` field with the
    /// assembled XDR that already includes resource estimates. Before any
    /// signature is produced, the decoded envelope is checked against the
    /// envelope policy (`services::envelope_policy`): it must be exactly the
    /// `submit_snapshot(hash, epoch)` call on the configured contract.
    /// Only then is the transaction signature base
    /// (`SHA256(NETWORK_ID ++ XDR(TransactionSignaturePayload))`) handed to
    /// the configured [`TransactionSigner`], which never sees anything but
    /// the 32-byte hash.
    async fn prepare_and_sign_transaction(
        &self,
        simulated: &serde_json::Value,
        hash: [u8; 32],
        epoch: u64,
    ) -> Result<String> {
        let transaction_xdr = simulated
            .get("transactionData")
            .and_then(|t| t.as_str())
            .ok_or_else(|| anyhow::anyhow!("Simulation did not return transaction data"))?;

        if transaction_xdr.is_empty() {
            return Err(anyhow::anyhow!("Simulation returned empty transactionData"));
        }

        // Decode the transaction envelope returned by simulation.
        let xdr_bytes = general_purpose::STANDARD
            .decode(transaction_xdr)
            .context("Failed to decode simulation XDR")?;

        let mut envelope = TransactionEnvelope::from_xdr(&xdr_bytes, Limits::none())
            .map_err(|e| anyhow::anyhow!("Failed to parse transaction XDR: {}", e))?;

        let tx = match &envelope {
            TransactionEnvelope::Tx(v1) => v1.tx.clone(),
            _ => return Err(anyhow::anyhow!("Unsupported transaction envelope version")),
        };

        // Envelope policy gate: refuse to sign anything that is not exactly
        // the submit_snapshot(hash, epoch) call we asked the RPC to simulate.
        if let Err(e) = envelope_policy::validate_submit_snapshot_envelope(
            &tx,
            &self.config.contract_id,
            &hash,
            epoch,
        ) {
            self.audit(
                SignatureStatus::PolicyRejected,
                "",
                epoch,
                None,
                Some(e.to_string()),
            )
            .await;
            return Err(e.context("Envelope policy rejected the simulated transaction"));
        }

        // Build the transaction signature base per the Stellar protocol:
        // SHA256(NETWORK_ID ++ XDR(TransactionSignaturePayload)).
        let payload = TransactionSignaturePayload {
            network_id: stellar_xdr::curr::Hash(network_id(&self.config.network_passphrase)),
            tagged_transaction: TransactionSignaturePayloadTaggedTransaction::Tx(tx),
        };
        let payload_bytes = payload
            .to_xdr(Limits::none())
            .context("Failed to encode transaction signature payload")?;
        let mut hasher = Sha256::new();
        hasher.update(&payload_bytes);
        let tx_hash: [u8; 32] = hasher.finalize().into();
        let tx_hash_hex = hex::encode(tx_hash);

        let signer = self.signer.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "No transaction signer configured; cannot submit snapshots \
                 (read-only client or missing TX_SIGNER_BACKEND credentials)"
            )
        })?;

        // The signer only ever sees the 32-byte signature base.
        let started = Instant::now();
        let signature = match signer.sign(&tx_hash).await {
            Ok(sig) => sig,
            Err(e) => {
                self.audit(
                    SignatureStatus::SignError,
                    &tx_hash_hex,
                    epoch,
                    None,
                    Some(format!("{}: {e}", signer.backend())),
                )
                .await;
                return Err(e.context("Transaction signing failed"));
            }
        };
        let latency_ms = started.elapsed().as_millis() as u64;

        if signature.len() != 64 {
            self.audit(
                SignatureStatus::SignError,
                &tx_hash_hex,
                epoch,
                None,
                Some(format!(
                    "{}: bad signature length {}",
                    signer.backend(),
                    signature.len()
                )),
            )
            .await;
            return Err(anyhow::anyhow!(
                "Signer returned {} bytes; expected a 64-byte Ed25519 signature",
                signature.len()
            ));
        }

        // Defense in depth: verify the signature against the signer's public
        // key before attaching it, so a misbehaving KMS cannot produce a
        // transaction that will fail on-chain.
        let public_key = signer
            .public_key()
            .await
            .context("Failed to fetch signer public key")?;
        if let Err(e) = verify_ed25519_signature(&public_key, &tx_hash, &signature) {
            self.audit(
                SignatureStatus::SignError,
                &tx_hash_hex,
                epoch,
                None,
                Some(format!(
                    "{}: signature self-check failed: {e}",
                    signer.backend()
                )),
            )
            .await;
            return Err(e.context("Signer produced an invalid signature"));
        }

        let hint = signature_hint_from_public_key(&public_key);
        let decorated_sig = DecoratedSignature {
            hint: SignatureHint(hint),
            signature: Signature(
                signature
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("Unexpected signature length"))?,
            ),
        };

        if let TransactionEnvelope::Tx(ref mut v1) = envelope {
            // `VecM` exposes no push of its own; the bounded conversion back
            // from `Vec` is what enforces the 20-signature limit.
            let mut signatures = v1.signatures.to_vec();
            signatures.push(decorated_sig);
            v1.signatures = signatures
                .try_into()
                .map_err(|e| anyhow::anyhow!("Failed to attach signature: {e}"))?;
        }

        self.audit(
            SignatureStatus::Signed,
            &tx_hash_hex,
            epoch,
            Some(latency_ms),
            None,
        )
        .await;

        let signed_xdr = envelope
            .to_xdr_base64(Limits::none())
            .context("Failed to re-encode signed transaction XDR")?;

        debug!("Signed transaction XDR ({} chars)", signed_xdr.len());

        Ok(signed_xdr)
    }

    /// Emit a signature audit event for the current signer.
    async fn audit(
        &self,
        status: SignatureStatus,
        tx_hash: &str,
        epoch: u64,
        latency_ms: Option<u64>,
        error: Option<String>,
    ) {
        let (backend, key_id) = self
            .signer
            .as_ref()
            .map(|s| (s.backend().to_string(), s.key_id().to_string()))
            .unwrap_or_else(|| ("none".to_string(), "none".to_string()));
        self.auditor
            .record(&crate::services::signature_audit::SignatureAuditEvent {
                signer_backend: backend,
                signer_key_id: key_id,
                tx_hash: tx_hash.to_string(),
                contract_id: self.config.contract_id.clone(),
                function_name: envelope_policy::SUBMIT_SNAPSHOT_FUNCTION.to_string(),
                epoch: Some(epoch),
                status,
                error,
                latency_ms: latency_ms.unwrap_or(0),
            })
            .await;
    }

    async fn send_transaction(&self, signed_xdr: &str) -> Result<String> {
        let request = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: 1,
            method: "sendTransaction".to_string(),
            params: json!({ "transaction": signed_xdr }),
        };

        let response = self
            .client
            .post(&self.config.rpc_url)
            .json(&request)
            .send()
            .await
            .context("Failed to send sendTransaction RPC request")?;

        let body: JsonRpcResponse<serde_json::Value> = response
            .json()
            .await
            .context("Failed to parse sendTransaction RPC response")?;

        if let Some(error) = body.error {
            return Err(anyhow::anyhow!(
                "sendTransaction failed: {} (code: {})",
                error.message,
                error.code
            ));
        }

        let result = body
            .result
            .ok_or_else(|| anyhow::anyhow!("sendTransaction returned empty result"))?;

        result
            .get("hash")
            .or_else(|| result.get("transactionHash"))
            .and_then(|h| h.as_str())
            .map(std::string::ToString::to_string)
            .context("sendTransaction result missing transaction hash")
    }

    async fn wait_for_transaction(&self, tx_hash: &str, epoch: u64) -> Result<SubmissionResult> {
        let request = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: 1,
            method: "getTransaction".to_string(),
            params: json!({ "hash": tx_hash }),
        };

        for _ in 0..60 {
            let response = self
                .client
                .post(&self.config.rpc_url)
                .json(&request)
                .send()
                .await
                .context("Failed to send getTransaction RPC request")?;

            let body: JsonRpcResponse<serde_json::Value> = response
                .json()
                .await
                .context("Failed to parse getTransaction RPC response")?;

            if let Some(error) = &body.error {
                let transient = error.message.to_ascii_lowercase().contains("not found");
                if !transient {
                    return Err(anyhow::anyhow!(
                        "getTransaction failed: {} (code: {})",
                        error.message,
                        error.code
                    ));
                }
            } else if let Some(result) = body.result {
                let status = result.get("status").and_then(|s| s.as_str()).unwrap_or("");
                if status.eq_ignore_ascii_case("success") || status.eq_ignore_ascii_case("failed") {
                    let ledger = result
                        .get("ledger")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0);
                    let timestamp = result
                        .get("createdAt")
                        .and_then(|s| s.as_str())
                        .and_then(|s| {
                            chrono::DateTime::parse_from_rfc3339(s)
                                .ok()
                                .map(|d| d.timestamp() as u64)
                        })
                        .unwrap_or(0);

                    return Ok(SubmissionResult {
                        hash: tx_hash.to_string(),
                        transaction_hash: tx_hash.to_string(),
                        ledger,
                        timestamp,
                    });
                }
            }

            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        Err(anyhow::anyhow!(
            "Timed out waiting for transaction {tx_hash} (epoch {epoch})"
        ))
    }

    pub async fn health_check(&self) -> Result<bool> {
        Ok(false)
    }

    /// Check that `hash` is the hash anchored on-chain for `epoch`.
    pub async fn verify_snapshot_exists(&self, hash: &str, epoch: u64) -> Result<bool> {
        Ok(self
            .get_snapshot_record(epoch)
            .await?
            .is_some_and(|record| {
                record
                    .hash
                    .eq_ignore_ascii_case(hash.trim_start_matches("0x"))
            }))
    }

    /// Hex hash anchored on-chain for `epoch`, if any.
    pub async fn get_snapshot_by_epoch(&self, epoch: u64) -> Result<Option<String>> {
        Ok(self
            .get_snapshot_record(epoch)
            .await?
            .map(|record| record.hash))
    }

    /// Read the snapshot record for `epoch` straight from contract storage.
    ///
    /// Storage v2 of the `payraider` contract keeps one persistent entry per
    /// epoch (`DataKey::Snapshot(epoch)`, #2781). A contract that has not yet
    /// run its v1 -> v2 migration still holds the legacy single
    /// `DataKey::Snapshots -> Map<u64, Snapshot>` entry, so both keys are
    /// fetched in one `getLedgerEntries` call and the per-epoch one wins.
    /// Unlike simulating `get_snapshot`, this needs no source account and no fee.
    pub async fn get_snapshot_record(&self, epoch: u64) -> Result<Option<OnChainRecord>> {
        let contract_id = &self.config.contract_id;
        let epoch_key = snapshot_ledger_key(contract_id, epoch)?;
        let legacy_key = legacy_snapshots_ledger_key(contract_id)?;
        let entries = self
            .get_ledger_entries(vec![epoch_key.clone(), legacy_key.clone()])
            .await?;

        let found = if let Some(entry) = entries.iter().find(|e| e.key == epoch_key) {
            let snap = parse_snapshot_struct(&entry.contract_data()?.val, epoch)?;
            Some((entry, snap.hash, snap.timestamp))
        } else if let Some(entry) = entries.iter().find(|e| e.key == legacy_key) {
            find_snapshot_in_map(&entry.contract_data()?.val, epoch)?
                .map(|(hash, timestamp)| (entry, hash, timestamp))
        } else {
            // No entry at all: nothing submitted for this epoch (or archived).
            None
        };

        Ok(found.map(|(entry, hash, timestamp)| OnChainRecord {
            contract_id: contract_id.clone(),
            epoch,
            hash: hex::encode(hash),
            timestamp,
            last_modified_ledger: entry.last_modified_ledger,
            live_until_ledger: entry.live_until_ledger,
        }))
    }

    /// Full chain record for `epoch` from the per-epoch (v2) storage entry.
    pub async fn get_chain_record(&self, epoch: u64) -> Result<Option<ChainRecord>> {
        let key = snapshot_ledger_key(&self.config.contract_id, epoch)?;
        let entries = self.get_ledger_entries(vec![key.clone()]).await?;
        match entries.iter().find(|e| e.key == key) {
            Some(entry) => Ok(Some(
                parse_snapshot_struct(&entry.contract_data()?.val, epoch)?.into_chain_record(),
            )),
            None => Ok(None),
        }
    }

    /// The chain tip: `DataKey::Latest` from the contract's instance storage,
    /// i.e. what `get_chain_head()` returns. `None` before the first snapshot.
    pub async fn get_chain_head(&self) -> Result<Option<ChainRecord>> {
        let key = instance_ledger_key(&self.config.contract_id)?;
        let entries = self.get_ledger_entries(vec![key.clone()]).await?;
        let Some(entry) = entries.iter().find(|e| e.key == key) else {
            return Err(anyhow::anyhow!("Contract instance entry not found"));
        };
        let ScVal::ContractInstance(instance) = &entry.contract_data()?.val else {
            return Err(anyhow::anyhow!("Instance entry is not a contract instance"));
        };
        let latest_key = data_key("Latest", vec![])?;
        let Some(latest) = instance
            .storage
            .as_ref()
            .and_then(|m| m.0.iter().find(|e| e.key == latest_key))
        else {
            return Ok(None);
        };
        let ScVal::Map(Some(fields)) = &latest.val else {
            return Err(anyhow::anyhow!("Latest snapshot is not a struct"));
        };
        let epoch = match struct_field(fields, "epoch") {
            Some(ScVal::U64(e)) => *e,
            _ => return Err(anyhow::anyhow!("Latest snapshot has no epoch")),
        };
        Ok(Some(
            parse_snapshot_struct(&latest.val, epoch)?.into_chain_record(),
        ))
    }

    /// Verify the whole snapshot hash chain (#2782): walk back from the
    /// on-chain tip via `prev_epoch` to genesis, then recompute every link
    /// with [`snapshot_chain::verify_full_history`]. Reads at most
    /// `max_epochs` records. Returns the number of epochs verified.
    ///
    /// The outer `Result` is an RPC/decoding failure; the inner one is the
    /// verdict on the chain itself.
    pub async fn verify_chain_history(
        &self,
        max_epochs: usize,
    ) -> Result<std::result::Result<usize, snapshot_chain::ChainError>> {
        let Some(head) = self.get_chain_head().await? else {
            return Ok(Err(snapshot_chain::ChainError::Empty));
        };
        let head_hash = head.chain_hash;
        let mut records = vec![head];
        while let Some(prev) = records.last().map(|r| r.prev_epoch).filter(|e| *e != 0) {
            if records.len() >= max_epochs {
                return Err(anyhow::anyhow!(
                    "Chain longer than {max_epochs} epochs; raise the limit"
                ));
            }
            match self.get_chain_record(prev).await? {
                Some(rec) => records.push(rec),
                // A missing (e.g. archived) link means the history can't be
                // proven; report it as a broken back-link.
                None => {
                    let epoch = records.last().map_or(prev, |r| r.epoch);
                    return Ok(Err(snapshot_chain::ChainError::BadBackLink { epoch }));
                }
            }
        }
        records.reverse();
        Ok(snapshot_chain::verify_full_history(&records, &head_hash).map(|()| records.len()))
    }

    /// `getLedgerEntries` for base64 `LedgerKey`s. Missing keys are simply
    /// absent from the result.
    async fn get_ledger_entries(&self, keys: Vec<String>) -> Result<Vec<LedgerEntryResult>> {
        let request = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: 1,
            method: "getLedgerEntries".to_string(),
            params: json!({ "keys": keys }),
        };

        let body: JsonRpcResponse<serde_json::Value> = self
            .client
            .post(&self.config.rpc_url)
            .json(&request)
            .send()
            .await
            .context("Failed to send getLedgerEntries RPC request")?
            .json()
            .await
            .context("Failed to parse getLedgerEntries RPC response")?;

        if let Some(error) = body.error {
            return Err(anyhow::anyhow!(
                "getLedgerEntries failed: {} (code: {})",
                error.message,
                error.code
            ));
        }

        let entries = body
            .result
            .as_ref()
            .and_then(|r| r.get("entries"))
            .and_then(|e| e.as_array())
            .cloned()
            .unwrap_or_default();

        entries.iter().map(LedgerEntryResult::from_json).collect()
    }
}

/// One entry of a `getLedgerEntries` response.
struct LedgerEntryResult {
    /// Base64 `LedgerKey`, as sent in the request.
    key: String,
    data: LedgerEntryData,
    last_modified_ledger: Option<u32>,
    live_until_ledger: Option<u32>,
}

impl LedgerEntryResult {
    fn from_json(entry: &serde_json::Value) -> Result<Self> {
        let as_u32 = |field: &str| {
            entry
                .get(field)
                .and_then(serde_json::Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
        };
        let key = entry
            .get("key")
            .and_then(|k| k.as_str())
            .context("getLedgerEntries entry missing key")?
            .to_string();
        let entry_xdr = entry
            .get("xdr")
            .and_then(|x| x.as_str())
            .context("getLedgerEntries entry missing xdr")?;
        let data = LedgerEntryData::from_xdr_base64(entry_xdr, Limits::none())
            .map_err(|e| anyhow::anyhow!("Failed to decode ledger entry XDR: {e}"))?;
        Ok(Self {
            key,
            data,
            last_modified_ledger: as_u32("lastModifiedLedgerSeq"),
            live_until_ledger: as_u32("liveUntilLedgerSeq"),
        })
    }

    fn contract_data(&self) -> Result<&stellar_xdr::curr::ContractDataEntry> {
        match &self.data {
            LedgerEntryData::ContractData(cd) => Ok(cd),
            _ => Err(anyhow::anyhow!("Ledger entry is not contract data")),
        }
    }
}

/// A `#[contracttype]` enum variant key: `ScVec[Symbol(variant), args...]`.
fn data_key(variant: &str, args: Vec<ScVal>) -> Result<ScVal> {
    let symbol = ScSymbol(
        variant
            .try_into()
            .map_err(|e| anyhow::anyhow!("Invalid symbol: {e}"))?,
    );
    let mut items = vec![ScVal::Symbol(symbol)];
    items.extend(args);
    let key_vec = ScVec(
        items
            .try_into()
            .map_err(|e| anyhow::anyhow!("Invalid key vec: {e}"))?,
    );
    Ok(ScVal::Vec(Some(key_vec)))
}

/// Base64 persistent `LedgerKey` for `key` in the contract's storage.
fn contract_data_ledger_key(contract_id: &str, key: ScVal) -> Result<String> {
    let contract = stellar_strkey::Contract::from_string(contract_id)
        .map_err(|e| anyhow::anyhow!("Invalid SNAPSHOT_CONTRACT_ID: {e}"))?;
    LedgerKey::ContractData(LedgerKeyContractData {
        contract: ScAddress::Contract(ContractId(Hash(contract.0))),
        key,
        durability: ContractDataDurability::Persistent,
    })
    .to_xdr_base64(Limits::none())
    .context("Failed to encode ledger key")
}

/// `DataKey::Snapshot(epoch)` — storage v2, one entry per epoch.
fn snapshot_ledger_key(contract_id: &str, epoch: u64) -> Result<String> {
    contract_data_ledger_key(contract_id, data_key("Snapshot", vec![ScVal::U64(epoch)])?)
}

/// `DataKey::Snapshots` — legacy storage v1 `Map<u64, Snapshot>`.
fn legacy_snapshots_ledger_key(contract_id: &str) -> Result<String> {
    contract_data_ledger_key(contract_id, data_key("Snapshots", vec![])?)
}

/// The contract instance entry, which holds instance storage
/// (`DataKey::Latest`, `DataKey::ChainHead`, ...).
fn instance_ledger_key(contract_id: &str) -> Result<String> {
    contract_data_ledger_key(contract_id, ScVal::LedgerKeyContractInstance)
}

fn struct_field<'a>(fields: &'a stellar_xdr::curr::ScMap, name: &str) -> Option<&'a ScVal> {
    fields.0.iter().find_map(|f| match &f.key {
        ScVal::Symbol(sym) if sym.0.to_utf8_string_lossy() == name => Some(&f.val),
        _ => None,
    })
}

fn bytes32_field(fields: &stellar_xdr::curr::ScMap, name: &str) -> Option<[u8; 32]> {
    match struct_field(fields, name) {
        Some(ScVal::Bytes(bytes)) => <[u8; 32]>::try_from(bytes.0.as_vec().as_slice()).ok(),
        _ => None,
    }
}

fn u64_field(fields: &stellar_xdr::curr::ScMap, name: &str) -> Option<u64> {
    match struct_field(fields, name) {
        Some(ScVal::U64(v)) => Some(*v),
        _ => None,
    }
}

/// A decoded `payraider::Snapshot`. Chain fields are absent on legacy (v1)
/// records and default to zero.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSnapshot {
    epoch: u64,
    hash: [u8; 32],
    timestamp: u64,
    prev_epoch: u64,
    prev_chain_hash: [u8; 32],
    chain_hash: [u8; 32],
}

impl ParsedSnapshot {
    fn into_chain_record(self) -> ChainRecord {
        ChainRecord {
            epoch: self.epoch,
            hash: self.hash,
            prev_epoch: self.prev_epoch,
            prev_chain_hash: self.prev_chain_hash,
            chain_hash: self.chain_hash,
        }
    }
}

/// Decode a `#[contracttype]` `Snapshot` struct (an `ScMap` keyed by field
/// symbols) stored for `epoch`.
fn parse_snapshot_struct(val: &ScVal, epoch: u64) -> Result<ParsedSnapshot> {
    let ScVal::Map(Some(fields)) = val else {
        return Err(anyhow::anyhow!(
            "Snapshot for epoch {epoch} is not a struct"
        ));
    };
    let hash = bytes32_field(fields, "hash")
        .ok_or_else(|| anyhow::anyhow!("Snapshot for epoch {epoch} has no 32-byte hash field"))?;
    Ok(ParsedSnapshot {
        epoch: u64_field(fields, "epoch").unwrap_or(epoch),
        hash,
        timestamp: u64_field(fields, "timestamp").unwrap_or(0),
        prev_epoch: u64_field(fields, "prev_epoch").unwrap_or(0),
        prev_chain_hash: bytes32_field(fields, "prev_chain_hash").unwrap_or([0u8; 32]),
        chain_hash: bytes32_field(fields, "chain_hash").unwrap_or([0u8; 32]),
    })
}

/// Extract `(hash, timestamp)` for `epoch` from the legacy `Map<u64, Snapshot>`.
fn find_snapshot_in_map(val: &ScVal, epoch: u64) -> Result<Option<([u8; 32], u64)>> {
    let ScVal::Map(Some(snapshots)) = val else {
        return Err(anyhow::anyhow!("Snapshots entry is not a map"));
    };
    let Some(entry) = snapshots
        .0
        .iter()
        .find(|e| matches!(e.key, ScVal::U64(k) if k == epoch))
    else {
        return Ok(None);
    };
    let snap = parse_snapshot_struct(&entry.val, epoch)?;
    Ok(Some((snap.hash, snap.timestamp)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn sym(name: &str) -> ScVal {
        ScVal::Symbol(ScSymbol(name.try_into().unwrap()))
    }

    fn bytes32(b: u8) -> ScVal {
        ScVal::Bytes(stellar_xdr::curr::ScBytes(vec![b; 32].try_into().unwrap()))
    }

    fn scmap(entries: Vec<(ScVal, ScVal)>) -> ScVal {
        let entries: Vec<stellar_xdr::curr::ScMapEntry> = entries
            .into_iter()
            .map(|(key, val)| stellar_xdr::curr::ScMapEntry { key, val })
            .collect();
        ScVal::Map(Some(stellar_xdr::curr::ScMap(entries.try_into().unwrap())))
    }

    fn v2_snapshot(epoch: u64) -> ScVal {
        scmap(vec![
            (sym("chain_hash"), bytes32(3)),
            (sym("epoch"), ScVal::U64(epoch)),
            (sym("hash"), bytes32(1)),
            (sym("prev_chain_hash"), bytes32(2)),
            (sym("prev_epoch"), ScVal::U64(epoch - 1)),
            (sym("timestamp"), ScVal::U64(1_700_000_000)),
        ])
    }

    #[test]
    fn per_epoch_key_differs_from_legacy_key() {
        let id = &stellar_strkey::Contract([7u8; 32])
            .to_string()
            .as_str()
            .to_owned();
        let k1 = snapshot_ledger_key(id, 1).unwrap();
        let k2 = snapshot_ledger_key(id, 2).unwrap();
        let legacy = legacy_snapshots_ledger_key(id).unwrap();
        assert_ne!(k1, k2);
        assert_ne!(k1, legacy);
        assert_ne!(instance_ledger_key(id).unwrap(), legacy);
        assert_eq!(
            data_key("Snapshot", vec![ScVal::U64(7)]).unwrap(),
            ScVal::Vec(Some(ScVec(
                vec![sym("Snapshot"), ScVal::U64(7)].try_into().unwrap()
            )))
        );
    }

    #[test]
    fn parses_v2_snapshot_with_chain_fields() {
        let snap = parse_snapshot_struct(&v2_snapshot(5), 5).unwrap();
        assert_eq!(snap.hash, [1; 32]);
        assert_eq!(snap.timestamp, 1_700_000_000);
        let rec = snap.into_chain_record();
        assert_eq!(rec.epoch, 5);
        assert_eq!(rec.prev_epoch, 4);
        assert_eq!(rec.prev_chain_hash, [2; 32]);
        assert_eq!(rec.chain_hash, [3; 32]);
    }

    #[test]
    fn legacy_map_lookup_still_works() {
        let legacy = scmap(vec![(
            ScVal::U64(9),
            scmap(vec![
                (sym("epoch"), ScVal::U64(9)),
                (sym("hash"), bytes32(8)),
                (sym("timestamp"), ScVal::U64(42)),
            ]),
        )]);
        assert_eq!(
            find_snapshot_in_map(&legacy, 9).unwrap(),
            Some(([8; 32], 42))
        );
        assert_eq!(find_snapshot_in_map(&legacy, 10).unwrap(), None);
        assert!(parse_snapshot_struct(&ScVal::U64(1), 1).is_err());
    }

    fn fast_policy() -> SubmissionRetryPolicy {
        SubmissionRetryPolicy {
            max_retries: 3,
            base_fee_stroops: 100_000,
            fee_bump_multiplier: 2,
            max_fee_stroops: 500_000,
            initial_backoff_ms: 0,
            backoff_multiplier: 1,
        }
    }

    fn ok_result() -> SubmissionResult {
        SubmissionResult {
            hash: "00".repeat(32),
            transaction_hash: "tx_ok_123".to_string(),
            ledger: 42,
            timestamp: 1_700_000_000,
        }
    }

    #[test]
    fn classifies_submission_errors_correctly() {
        assert_eq!(
            classify_submission_error("Transaction failed: tx_bad_seq"),
            SubmissionErrorKind::BadSequence
        );
        assert_eq!(
            classify_submission_error("RPC rejected: tx_insufficient_fee"),
            SubmissionErrorKind::InsufficientFee
        );
        assert_eq!(
            classify_submission_error("No transaction signer configured; cannot submit"),
            SubmissionErrorKind::Fatal
        );
        assert_eq!(
            classify_submission_error("connection reset by peer"),
            SubmissionErrorKind::Transient
        );
    }

    #[tokio::test]
    async fn retries_once_with_fresh_sequence_on_tx_bad_seq() {
        let seen = Arc::new(Mutex::new(Vec::<(u32, u64, bool)>::new()));
        let seen_clone = Arc::clone(&seen);

        let result = execute_with_retry(&fast_policy(), |attempt, fee, refresh_seq| {
            let seen_inner = Arc::clone(&seen_clone);
            async move {
                seen_inner.lock().unwrap().push((attempt, fee, refresh_seq));
                if attempt == 1 {
                    Err(anyhow::anyhow!("Transaction rejected: tx_bad_seq"))
                } else {
                    Ok(ok_result())
                }
            }
        })
        .await;

        assert!(result.is_ok());
        let calls = seen.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], (1, 100_000, false));
        assert_eq!(calls[1], (2, 100_000, true));
    }

    #[tokio::test]
    async fn applies_fee_bump_on_tx_insufficient_fee() {
        let fees = Arc::new(Mutex::new(Vec::<u64>::new()));
        let fees_clone = Arc::clone(&fees);

        let result = execute_with_retry(&fast_policy(), |attempt, fee, _refresh_seq| {
            let fees_inner = Arc::clone(&fees_clone);
            async move {
                fees_inner.lock().unwrap().push(fee);
                if attempt < 3 {
                    Err(anyhow::anyhow!("RPC error: tx_insufficient_fee"))
                } else {
                    Ok(ok_result())
                }
            }
        })
        .await;

        assert!(result.is_ok());
        assert_eq!(*fees.lock().unwrap(), vec![100_000, 200_000, 400_000]);
    }

    #[test]
    fn caps_fee_bump_at_max_fee_stroops() {
        let policy = fast_policy();
        assert_eq!(policy.bumped_fee(100_000), 200_000);
        assert_eq!(policy.bumped_fee(400_000), 500_000);
        assert_eq!(policy.bumped_fee(500_000), 500_000);
    }

    #[tokio::test]
    async fn stops_immediately_on_fatal_error() {
        let attempts = Arc::new(Mutex::new(0u32));
        let attempts_clone = Arc::clone(&attempts);

        let result = execute_with_retry(&fast_policy(), |_attempt, _fee, _refresh_seq| {
            let attempts_inner = Arc::clone(&attempts_clone);
            async move {
                *attempts_inner.lock().unwrap() += 1;
                Err(anyhow::anyhow!("No transaction signer configured"))
            }
        })
        .await;

        assert!(result.is_err());
        assert_eq!(*attempts.lock().unwrap(), 1);
    }
}
