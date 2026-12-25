use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chrono::Utc;
use redis::aio::MultiplexedConnection;
use redis::AsyncCommands;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::RwLock;

/// SEP-10 challenge transaction validity duration (default: 5 minutes)
fn default_challenge_expiry_seconds() -> i64 {
    300
}

/// SEP-10 session expiry (default: 7 days)
fn default_session_expiry_days() -> i64 {
    7
}

fn challenge_expiry_seconds() -> i64 {
    std::env::var("SEP10_CHALLENGE_EXPIRY_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(default_challenge_expiry_seconds)
}

fn session_expiry_days() -> i64 {
    std::env::var("SEP10_SESSION_EXPIRY_DAYS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(default_session_expiry_days)
}

/// SEP-10 Challenge Request
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ChallengeRequest {
    pub account: String,
    #[serde(default)]
    pub home_domain: Option<String>,
    #[serde(default)]
    pub client_domain: Option<String>,
    #[serde(default)]
    pub memo: Option<String>,
}

/// SEP-10 Challenge Response
#[derive(Debug, Serialize)]
pub struct ChallengeResponse {
    pub transaction: String, // Base64-encoded XDR
    pub network_passphrase: String,
}

/// SEP-10 Verification Request
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct VerificationRequest {
    /// The challenge transaction (base64 XDR envelope) as returned by
    /// `/api/sep10/auth`, with the client's signature(s) added — and, for
    /// `client_domain` challenges, the wallet's SIGNING_KEY signature.
    pub transaction: String,
}

/// SEP-10 Verification Response
#[derive(Debug, Serialize)]
pub struct VerificationResponse {
    pub token: String,
    pub expires_in: i64,
}

/// SEP-10 Session Info
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sep10Session {
    pub account: String,
    pub client_domain: Option<String>,
    pub created_at: i64,
    pub expires_at: i64,
}

/// SEP-10 Authentication Service (canonical implementation used by API)
///
/// Issues standard SEP-10 challenge transactions signed by the server key
/// (`SEP10_SERVER_SECRET`) and verifies signed challenges against the client
/// account's signers and medium threshold on Horizon (#2982).
///
/// Use `crate::auth::sep10_simple::Sep10Service` in handler wiring.
pub struct Sep10Service {
    pub server_public_key: String,
    pub network_passphrase: String,
    pub home_domain: String,
    /// Domain serving this auth endpoint (`web_auth_domain` op). Defaults to
    /// `home_domain`.
    pub web_auth_domain: String,
    horizon_url: String,
    server_signing_key: Option<ed25519_dalek::SigningKey>,
    redis_connection: Arc<RwLock<Option<MultiplexedConnection>>>,
}

impl Sep10Service {
    /// Create new SEP-10 service
    pub fn new(
        server_public_key: String,
        network_passphrase: String,
        home_domain: String,
        redis_connection: Arc<RwLock<Option<MultiplexedConnection>>>,
    ) -> Result<Self> {
        // Validate server public key format (should start with G and be 56 chars)
        if !server_public_key.starts_with('G') || server_public_key.len() != 56 {
            return Err(anyhow!("Invalid server public key format"));
        }

        // Reject placeholder keys (e.g. GXXX...XXX) where all non-G chars are identical
        if server_public_key
            .chars()
            .skip(1)
            .all(|c| c == server_public_key.chars().nth(1).unwrap_or('X'))
        {
            return Err(anyhow!(
                "SEP10_SERVER_PUBLIC_KEY is a placeholder. Set a real Stellar public key."
            ));
        }

        let horizon_url = default_horizon_url(&network_passphrase);
        Ok(Self {
            server_public_key,
            network_passphrase,
            web_auth_domain: home_domain.clone(),
            home_domain,
            horizon_url,
            server_signing_key: None,
            redis_connection,
        })
    }

    /// Set the server signing secret (`S...`). It must belong to
    /// `server_public_key`.
    pub fn with_signing_secret(mut self, secret: &str) -> Result<Self> {
        let seed = stellar_strkey::ed25519::PrivateKey::from_string(secret.trim())
            .map_err(|_| anyhow!("SEP10_SERVER_SECRET is not a valid Stellar secret key"))?;
        let key = ed25519_dalek::SigningKey::from_bytes(&seed.0);
        if account_strkey(&key.verifying_key().to_bytes()) != self.server_public_key {
            return Err(anyhow!(
                "SEP10_SERVER_SECRET does not match SEP10_SERVER_PUBLIC_KEY"
            ));
        }
        self.server_signing_key = Some(key);
        Ok(self)
    }

    /// Horizon used to load client account signers and thresholds.
    #[must_use]
    pub fn with_horizon_url(mut self, horizon_url: String) -> Self {
        self.horizon_url = horizon_url;
        self
    }

    /// Override the `web_auth_domain` (defaults to the home domain).
    #[must_use]
    pub fn with_web_auth_domain(mut self, web_auth_domain: String) -> Self {
        self.web_auth_domain = web_auth_domain;
        self
    }

    /// Generate a SEP-10 challenge transaction signed by the server key.
    pub async fn generate_challenge(&self, request: ChallengeRequest) -> Result<ChallengeResponse> {
        account_id_bytes(&request.account)?;

        if let Some(ref domain) = request.home_domain {
            if domain != &self.home_domain {
                return Err(anyhow!("Invalid home domain"));
            }
        }

        let server_key = self
            .server_signing_key
            .as_ref()
            .ok_or_else(|| anyhow!("SEP-10 server signing key is not configured"))?;

        let memo = request
            .memo
            .as_deref()
            .map(|m| {
                m.parse::<u64>()
                    .map_err(|_| anyhow!("memo must be an ID (u64) memo"))
            })
            .transpose()?;

        let client_domain_key = match request.client_domain.as_deref() {
            Some(domain) => Some(fetch_client_domain_signing_key(domain).await?),
            None => None,
        };

        let (transaction, nonce) = build_challenge(&ChallengeParams {
            server_key,
            network_passphrase: &self.network_passphrase,
            home_domain: &self.home_domain,
            web_auth_domain: &self.web_auth_domain,
            client_account: &request.account,
            client_domain: request
                .client_domain
                .as_deref()
                .zip(client_domain_key.as_deref()),
            memo,
            now: Utc::now().timestamp().max(0) as u64,
            expiry_seconds: challenge_expiry_seconds().max(1) as u64,
            nonce: self.generate_nonce(),
        })?;

        // Remember the nonce so each challenge can be redeemed once.
        self.store_challenge(&request.account, &nonce, challenge_expiry_seconds())
            .await?;

        Ok(ChallengeResponse {
            transaction,
            network_passphrase: self.network_passphrase.clone(),
        })
    }

    /// Verify a signed challenge transaction and open a session.
    ///
    /// The challenge must be server-issued and signed for this network,
    /// unexpired, and carry client signatures meeting the account's medium
    /// threshold (or the master key's signature if the account does not
    /// exist yet). Each challenge nonce can be redeemed once.
    pub async fn verify_challenge(
        &self,
        request: VerificationRequest,
    ) -> Result<VerificationResponse> {
        let parsed = parse_challenge(
            &request.transaction,
            &self.server_public_key,
            &self.network_passphrase,
            &self.home_domain,
            &self.web_auth_domain,
            Utc::now().timestamp().max(0) as u64,
        )?;

        let signers = load_account_signers(&self.horizon_url, &parsed.client_account).await?;
        parsed.verify_client_signatures(signers.as_ref())?;

        self.validate_and_consume_challenge(&parsed.client_account, &parsed.nonce)
            .await?;

        let client_account = parsed.client_account;
        let client_domain = parsed.client_domain;

        // Generate session token
        let token = self.generate_session_token(&client_account)?;

        // Store session
        let session = Sep10Session {
            account: client_account,
            client_domain,
            created_at: Utc::now().timestamp(),
            expires_at: Utc::now().timestamp() + (session_expiry_days() * 24 * 60 * 60),
        };

        self.store_session(&token, &session).await?;

        Ok(VerificationResponse {
            token,
            expires_in: session_expiry_days() * 24 * 60 * 60,
        })
    }

    /// Validate session token
    pub async fn validate_session(&self, token: &str) -> Result<Sep10Session> {
        let session = self.get_session(token).await?;

        // Check expiration
        if session.expires_at < Utc::now().timestamp() {
            self.invalidate_session(token).await?;
            return Err(anyhow!("Session expired"));
        }

        Ok(session)
    }

    /// Invalidate session (logout)
    pub async fn invalidate_session(&self, token: &str) -> Result<()> {
        if let Some(conn) = self.redis_connection.read().await.as_ref() {
            let mut conn = conn.clone();
            let key = format!("sep10:session:{token}");
            conn.del::<_, ()>(&key)
                .await
                .map_err(|e| anyhow!("Failed to invalidate session: {e}"))?;
        }
        Ok(())
    }

    // Private helper methods

    fn generate_nonce(&self) -> [u8; 48] {
        use rand::RngExt;
        let mut rng = rand::rng();
        let a: [u8; 32] = rng.random();
        let b: [u8; 32] = rng.random();
        let mut nonce = [0u8; 48];
        nonce[..32].copy_from_slice(&a);
        nonce[32..].copy_from_slice(&b[..16]);
        nonce
    }

    fn generate_session_token(&self, account: &str) -> Result<String> {
        use rand::RngExt;
        let mut rng = rand::rng();
        let random_bytes: [u8; 32] = rng.random();
        let token = format!("{}:{}", account, BASE64.encode(random_bytes));
        Ok(BASE64.encode(token.as_bytes()))
    }

    async fn store_challenge(&self, account: &str, nonce: &str, expiry: i64) -> Result<()> {
        if let Some(conn) = self.redis_connection.read().await.as_ref() {
            let mut conn = conn.clone();
            let key = format!("sep10:challenge:{account}:{nonce}");
            conn.set_ex::<_, _, ()>(&key, "1", expiry as u64)
                .await
                .map_err(|e| anyhow!("Failed to store challenge: {e}"))?;
        }
        Ok(())
    }

    async fn validate_and_consume_challenge(&self, account: &str, nonce: &str) -> Result<()> {
        if let Some(conn) = self.redis_connection.read().await.as_ref() {
            let mut conn = conn.clone();
            let key = format!("sep10:challenge:{account}:{nonce}");

            // Check if challenge exists
            let exists: bool = conn
                .exists(&key)
                .await
                .map_err(|e| anyhow!("Failed to check challenge: {e}"))?;

            if !exists {
                return Err(anyhow!("Challenge not found or already used"));
            }

            // Delete challenge (consume it)
            conn.del::<_, ()>(&key)
                .await
                .map_err(|e| anyhow!("Failed to consume challenge: {e}"))?;
        } else {
            // Fail closed: refuse to validate without Redis (SEC-007)
            tracing::error!(
                "Redis unavailable - refusing SEP-10 challenge validation (fail closed)"
            );
            return Err(anyhow!("Challenge validation service unavailable"));
        }
        Ok(())
    }

    async fn store_session(&self, token: &str, session: &Sep10Session) -> Result<()> {
        if let Some(conn) = self.redis_connection.read().await.as_ref() {
            let mut conn = conn.clone();
            let key = format!("sep10:session:{token}");
            let session_json = serde_json::to_string(session)?;
            let expiry = session_expiry_days() * 24 * 60 * 60;

            conn.set_ex::<_, _, ()>(&key, session_json, expiry as u64)
                .await
                .map_err(|e| anyhow!("Failed to store session: {e}"))?;
        }
        Ok(())
    }

    async fn get_session(&self, token: &str) -> Result<Sep10Session> {
        if let Some(conn) = self.redis_connection.read().await.as_ref() {
            let mut conn = conn.clone();
            let key = format!("sep10:session:{token}");

            let session_json: Option<String> = conn
                .get(&key)
                .await
                .map_err(|e| anyhow!("Failed to get session: {e}"))?;

            if let Some(json) = session_json {
                let session: Sep10Session = serde_json::from_str(&json)?;
                return Ok(session);
            }
        }
        Err(anyhow!("Session not found"))
    }
}

// ── SEP-10 challenge transactions (#2982) ────────────────────────────────────
//
// A challenge is a real Stellar transaction, as specified by SEP-10:
// source = server account, sequence number 0, time bounds, a first
// `ManageData` op `<home_domain> auth` (source = client account, value =
// 48 random bytes base64-encoded to 64 bytes), a `web_auth_domain` op
// (source = server) and optionally a `client_domain` op (source = the
// wallet's SIGNING_KEY). It is signed by the server key and returned as
// base64 XDR. Standard wallets (`stellar-sdk`'s `WebAuth`, Freighter's
// `signTransaction`) sign it and send the signed envelope back.

/// Fee per operation on the (never-submitted) challenge transaction.
const CHALLENGE_BASE_FEE: u32 = 100;
/// Clock skew tolerated on the challenge's `min_time`.
const MIN_TIME_GRACE_SECONDS: u64 = 300;

fn network_id(network_passphrase: &str) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(network_passphrase.as_bytes()).into()
}

fn account_id_bytes(account: &str) -> Result<[u8; 32]> {
    stellar_strkey::ed25519::PublicKey::from_string(account)
        .map(|k| k.0)
        .map_err(|_| anyhow!("Invalid account address format"))
}

fn account_strkey(key: &[u8; 32]) -> String {
    stellar_strkey::ed25519::PublicKey(*key)
        .to_string()
        .to_string()
}

fn muxed(key: [u8; 32]) -> stellar_xdr::curr::MuxedAccount {
    stellar_xdr::curr::MuxedAccount::Ed25519(stellar_xdr::curr::Uint256(key))
}

fn muxed_key(account: &stellar_xdr::curr::MuxedAccount) -> Option<[u8; 32]> {
    match account {
        stellar_xdr::curr::MuxedAccount::Ed25519(k) => Some(k.0),
        // Muxed (M...) client accounts are not supported.
        stellar_xdr::curr::MuxedAccount::MuxedEd25519(_) => None,
    }
}

fn manage_data_op(
    source: [u8; 32],
    name: &str,
    value: &[u8],
) -> Result<stellar_xdr::curr::Operation> {
    use stellar_xdr::curr::{DataValue, ManageDataOp, Operation, OperationBody};
    Ok(Operation {
        source_account: Some(muxed(source)),
        body: OperationBody::ManageData(ManageDataOp {
            data_name: stellar_xdr::curr::String64(
                stellar_xdr::curr::StringM::try_from(name)
                    .map_err(|_| anyhow!("ManageData name too long: {name}"))?,
            ),
            data_value: Some(DataValue(
                value
                    .to_vec()
                    .try_into()
                    .map_err(|_| anyhow!("ManageData value too long for {name}"))?,
            )),
        }),
    })
}

/// SHA-256 of the transaction signature payload for `network_passphrase`.
pub fn challenge_tx_hash(
    tx: &stellar_xdr::curr::Transaction,
    network_passphrase: &str,
) -> Result<[u8; 32]> {
    use sha2::Digest;
    use stellar_xdr::curr::{
        Hash, Limits, TransactionSignaturePayload, TransactionSignaturePayloadTaggedTransaction,
        WriteXdr,
    };
    let payload = TransactionSignaturePayload {
        network_id: Hash(network_id(network_passphrase)),
        tagged_transaction: TransactionSignaturePayloadTaggedTransaction::Tx(tx.clone()),
    };
    let bytes = payload
        .to_xdr(Limits::none())
        .map_err(|e| anyhow!("Failed to encode signature payload: {e}"))?;
    Ok(sha2::Sha256::digest(bytes).into())
}

fn decorated_signature(
    key: &ed25519_dalek::SigningKey,
    hash: &[u8; 32],
) -> Result<stellar_xdr::curr::DecoratedSignature> {
    use ed25519_dalek::Signer;
    use stellar_xdr::curr::{DecoratedSignature, Signature, SignatureHint};
    let public = key.verifying_key().to_bytes();
    let mut hint = [0u8; 4];
    hint.copy_from_slice(&public[28..]);
    Ok(DecoratedSignature {
        hint: SignatureHint(hint),
        signature: Signature(
            key.sign(hash)
                .to_bytes()
                .to_vec()
                .try_into()
                .map_err(|_| anyhow!("signature length"))?,
        ),
    })
}

/// Does `sig` verify as `key`'s signature over `hash`?
fn signature_matches(
    key: &[u8; 32],
    hash: &[u8; 32],
    sig: &stellar_xdr::curr::DecoratedSignature,
) -> bool {
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    if sig.hint.0 != key[28..] {
        return false;
    }
    let Ok(bytes) = <[u8; 64]>::try_from(sig.signature.0.as_slice()) else {
        return false;
    };
    VerifyingKey::from_bytes(key)
        .map(|vk| vk.verify(hash, &Signature::from_bytes(&bytes)).is_ok())
        .unwrap_or(false)
}

/// Inputs for building a challenge.
pub struct ChallengeParams<'a> {
    pub server_key: &'a ed25519_dalek::SigningKey,
    pub network_passphrase: &'a str,
    pub home_domain: &'a str,
    pub web_auth_domain: &'a str,
    pub client_account: &'a str,
    /// `(domain, SIGNING_KEY)` when the client requested `client_domain`.
    pub client_domain: Option<(&'a str, &'a str)>,
    pub memo: Option<u64>,
    pub now: u64,
    pub expiry_seconds: u64,
    /// 48 random bytes; base64-encoded into the 64-byte ManageData value.
    pub nonce: [u8; 48],
}

/// Build and server-sign a SEP-10 challenge. Returns `(base64 XDR, nonce)`.
pub fn build_challenge(p: &ChallengeParams<'_>) -> Result<(String, String)> {
    use stellar_xdr::curr::{
        Limits, Memo, Preconditions, SequenceNumber, TimeBounds, TimePoint, Transaction,
        TransactionEnvelope, TransactionExt, TransactionV1Envelope, WriteXdr,
    };
    let client = account_id_bytes(p.client_account)?;
    let server = p.server_key.verifying_key().to_bytes();
    let nonce = BASE64.encode(p.nonce);

    let mut ops = vec![
        manage_data_op(client, &format!("{} auth", p.home_domain), nonce.as_bytes())?,
        manage_data_op(server, "web_auth_domain", p.web_auth_domain.as_bytes())?,
    ];
    if let Some((domain, signing_key)) = p.client_domain {
        ops.push(manage_data_op(
            account_id_bytes(signing_key)?,
            "client_domain",
            domain.as_bytes(),
        )?);
    }

    let tx = Transaction {
        source_account: muxed(server),
        fee: CHALLENGE_BASE_FEE * ops.len() as u32,
        seq_num: SequenceNumber(0),
        cond: Preconditions::Time(TimeBounds {
            min_time: TimePoint(p.now),
            max_time: TimePoint(p.now + p.expiry_seconds),
        }),
        memo: p.memo.map_or(Memo::None, Memo::Id),
        operations: ops.try_into().map_err(|_| anyhow!("too many operations"))?,
        ext: TransactionExt::V0,
    };
    let hash = challenge_tx_hash(&tx, p.network_passphrase)?;
    let envelope = TransactionEnvelope::Tx(TransactionV1Envelope {
        tx,
        signatures: vec![decorated_signature(p.server_key, &hash)?]
            .try_into()
            .map_err(|_| anyhow!("signature list"))?,
    });
    let xdr = envelope
        .to_xdr_base64(Limits::none())
        .map_err(|e| anyhow!("Failed to encode challenge: {e}"))?;
    Ok((xdr, nonce))
}

/// A structurally valid, server-signed, unexpired challenge.
#[derive(Debug, Clone)]
pub struct ParsedChallenge {
    pub client_account: String,
    pub nonce: String,
    pub client_domain: Option<String>,
    /// `SIGNING_KEY` of `client_domain`, as embedded in the challenge.
    pub client_domain_key: Option<[u8; 32]>,
    pub max_time: u64,
    hash: [u8; 32],
    signatures: Vec<stellar_xdr::curr::DecoratedSignature>,
}

fn decode_challenge_envelope(xdr: &str) -> Result<stellar_xdr::curr::TransactionV1Envelope> {
    use stellar_xdr::curr::{Limits, ReadXdr, TransactionEnvelope};
    match TransactionEnvelope::from_xdr_base64(xdr.trim(), Limits::len(100_000))
        .map_err(|e| anyhow!("Challenge is not a valid transaction envelope: {e}"))?
    {
        TransactionEnvelope::Tx(v1) => Ok(v1),
        _ => Err(anyhow!("Challenge must be a v1 transaction envelope")),
    }
}

/// Client account a challenge was issued to (no signature checks).
pub fn challenge_client_account(xdr: &str) -> Option<String> {
    use stellar_xdr::curr::OperationBody;
    let env = decode_challenge_envelope(xdr).ok()?;
    let op = env.tx.operations.first()?;
    matches!(op.body, OperationBody::ManageData(_))
        .then(|| op.source_account.as_ref().and_then(muxed_key))
        .flatten()
        .map(|k| account_strkey(&k))
}

/// `max_time` of a challenge's time bounds (no signature checks).
pub fn challenge_max_time(xdr: &str) -> Option<i64> {
    use stellar_xdr::curr::Preconditions;
    match decode_challenge_envelope(xdr).ok()?.tx.cond {
        Preconditions::Time(tb) => i64::try_from(tb.max_time.0).ok(),
        _ => None,
    }
}

/// Validate a challenge per SEP-10: server-issued (source, sequence 0,
/// server signature for *this* network), within its time bounds, with the
/// expected `<home_domain> auth` / `web_auth_domain` operations.
pub fn parse_challenge(
    xdr: &str,
    server_account: &str,
    network_passphrase: &str,
    home_domain: &str,
    web_auth_domain: &str,
    now: u64,
) -> Result<ParsedChallenge> {
    use stellar_xdr::curr::{OperationBody, Preconditions};
    let server = account_id_bytes(server_account)?;
    let env = decode_challenge_envelope(xdr)?;
    let tx = &env.tx;

    if muxed_key(&tx.source_account) != Some(server) {
        return Err(anyhow!(
            "Challenge source account is not the server account"
        ));
    }
    if tx.seq_num.0 != 0 {
        return Err(anyhow!("Challenge sequence number must be 0"));
    }
    let Preconditions::Time(tb) = &tx.cond else {
        return Err(anyhow!("Challenge has no time bounds"));
    };
    if tb.max_time.0 == 0 || now > tb.max_time.0 {
        return Err(anyhow!("Challenge expired"));
    }
    if now + MIN_TIME_GRACE_SECONDS < tb.min_time.0 {
        return Err(anyhow!("Challenge is not yet valid"));
    }

    let mut client_account = None;
    let mut nonce = None;
    let mut client_domain = None;
    let mut client_domain_key = None;
    for (i, op) in tx.operations.iter().enumerate() {
        let OperationBody::ManageData(md) = &op.body else {
            return Err(anyhow!("Challenge operations must all be ManageData"));
        };
        let source = op
            .source_account
            .as_ref()
            .and_then(muxed_key)
            .ok_or_else(|| anyhow!("Challenge operation {i} has no ed25519 source account"))?;
        let name = std::str::from_utf8(md.data_name.as_slice())
            .map_err(|_| anyhow!("Challenge data name is not UTF-8"))?;
        let value = md
            .data_value
            .as_ref()
            .map(|v| v.0.as_slice().to_vec())
            .unwrap_or_default();
        if i == 0 {
            if name != format!("{home_domain} auth") {
                return Err(anyhow!("Challenge home domain does not match"));
            }
            if value.len() != 64 {
                return Err(anyhow!("Challenge nonce must be 64 bytes"));
            }
            client_account = Some(account_strkey(&source));
            nonce = Some(String::from_utf8(value).map_err(|_| anyhow!("Invalid nonce"))?);
            continue;
        }
        match name {
            "client_domain" => {
                client_domain =
                    Some(String::from_utf8(value).map_err(|_| anyhow!("Invalid client_domain"))?);
                client_domain_key = Some(source);
            }
            _ if source != server => {
                return Err(anyhow!(
                    "Challenge operation {name} must have the server as source"
                ));
            }
            "web_auth_domain" => {
                if value != web_auth_domain.as_bytes() {
                    return Err(anyhow!("Challenge web_auth_domain does not match"));
                }
            }
            _ => {}
        }
    }

    let hash = challenge_tx_hash(tx, network_passphrase)?;
    if !env
        .signatures
        .iter()
        .any(|s| signature_matches(&server, &hash, s))
    {
        return Err(anyhow!(
            "Challenge is not signed by the server for this network"
        ));
    }

    Ok(ParsedChallenge {
        client_account: client_account.ok_or_else(|| anyhow!("Challenge has no operations"))?,
        nonce: nonce.ok_or_else(|| anyhow!("Challenge has no nonce"))?,
        client_domain,
        client_domain_key,
        max_time: tb.max_time.0,
        hash,
        signatures: env.signatures.to_vec(),
    })
}

/// An account's signers and threshold as loaded from Horizon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountSigners {
    /// `(G... key, weight)` for ed25519 signers.
    pub signers: Vec<(String, u32)>,
    /// Weight the client's signatures must reach (medium threshold).
    pub threshold: u32,
}

impl ParsedChallenge {
    /// Check the client signatures. With `signers` (account exists) the
    /// distinct signers' weights must reach the threshold (at least 1); for a
    /// non-existent account the master key must have signed. A
    /// `client_domain` challenge also needs the wallet's SIGNING_KEY.
    pub fn verify_client_signatures(&self, signers: Option<&AccountSigners>) -> Result<()> {
        if let Some(key) = self.client_domain_key {
            if !self
                .signatures
                .iter()
                .any(|s| signature_matches(&key, &self.hash, s))
            {
                return Err(anyhow!("client_domain signature verification failed"));
            }
        }

        let signed_by = |account: &str| -> bool {
            account_id_bytes(account)
                .map(|k| {
                    self.signatures
                        .iter()
                        .any(|s| signature_matches(&k, &self.hash, s))
                })
                .unwrap_or(false)
        };

        match signers {
            None => {
                if signed_by(&self.client_account) {
                    Ok(())
                } else {
                    Err(anyhow!("Challenge is not signed by the client account"))
                }
            }
            Some(acct) => {
                let weight: u32 = acct
                    .signers
                    .iter()
                    .filter(|(key, w)| *w > 0 && signed_by(key))
                    .map(|(_, w)| *w)
                    .sum();
                let required = acct.threshold.max(1);
                if weight >= required {
                    Ok(())
                } else {
                    Err(anyhow!(
                        "Signature weight {weight} does not meet the account threshold {required}"
                    ))
                }
            }
        }
    }
}

/// Load signers and the medium threshold from Horizon. `Ok(None)` when the
/// account does not exist.
async fn load_account_signers(horizon_url: &str, account: &str) -> Result<Option<AccountSigners>> {
    #[derive(Deserialize)]
    struct HorizonSigner {
        key: String,
        weight: u32,
        #[serde(rename = "type")]
        kind: String,
    }
    #[derive(Deserialize)]
    struct Thresholds {
        med_threshold: u32,
    }
    #[derive(Deserialize)]
    struct HorizonAccount {
        signers: Vec<HorizonSigner>,
        thresholds: Thresholds,
    }

    let url = format!("{}/accounts/{account}", horizon_url.trim_end_matches('/'));
    let resp = reqwest::Client::new()
        .get(&url)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| anyhow!("Failed to load account signers: {e}"))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !resp.status().is_success() {
        return Err(anyhow!(
            "Horizon returned {} loading account",
            resp.status()
        ));
    }
    let acct: HorizonAccount = resp
        .json()
        .await
        .map_err(|e| anyhow!("Invalid Horizon account response: {e}"))?;
    Ok(Some(AccountSigners {
        signers: acct
            .signers
            .into_iter()
            .filter(|s| s.kind == "ed25519_public_key")
            .map(|s| (s.key, s.weight))
            .collect(),
        threshold: acct.thresholds.med_threshold,
    }))
}

fn default_horizon_url(network_passphrase: &str) -> String {
    if network_passphrase.starts_with("Public Global Stellar Network") {
        "https://horizon.stellar.org".to_string()
    } else {
        "https://horizon-testnet.stellar.org".to_string()
    }
}

/// Fetch the SIGNING_KEY from a wallet provider's stellar.toml for
/// client_domain verification (#2797).
///
/// Performs a capped HTTP GET to `https://<domain>/.well-known/stellar.toml`
/// and extracts the `SIGNING_KEY` field.  Returns an error if the domain is
/// unreachable, the file is malformed, or no SIGNING_KEY is present.
async fn fetch_client_domain_signing_key(domain: &str) -> Result<String> {
    let url = format!("https://{}/.well-known/stellar.toml", domain);
    let body = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let resp = reqwest::get(&url)
            .await
            .map_err(|e| anyhow!("Failed to fetch stellar.toml for {domain}: {e}"))?;
        if !resp.status().is_success() {
            return Err(anyhow!(
                "stellar.toml fetch returned {} for {domain}",
                resp.status()
            ));
        }
        resp.text()
            .await
            .map_err(|e| anyhow!("Failed to read stellar.toml body for {domain}: {e}"))
    })
    .await
    .map_err(|_| anyhow!("Timeout fetching stellar.toml for {domain}"))??;

    // Simple line-by-line TOML parse for SIGNING_KEY = "G..."
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("SIGNING_KEY") {
            let rest = rest.trim_start_matches([' ', '=']).trim();
            let key = rest.trim_matches('"');
            if key.starts_with('G') && key.len() == 56 {
                return Ok(key.to_string());
            }
        }
    }
    Err(anyhow!(
        "No valid SIGNING_KEY found in stellar.toml for {domain}"
    ))
}

/// Check that `signature` (base64) is the Ed25519 signature of `message` by
/// the Stellar account `account` (a `G...` public key).
pub fn verify_account_signature(
    account: &str,
    message: &[u8],
    signature: Option<&str>,
) -> Result<()> {
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};

    let signature = signature.ok_or_else(|| anyhow!("Missing challenge signature"))?;
    let signature_bytes: [u8; 64] = BASE64
        .decode(signature)
        .map_err(|_| anyhow!("Invalid signature encoding"))?
        .try_into()
        .map_err(|_| anyhow!("Invalid signature length"))?;

    let public_key = stellar_strkey::ed25519::PublicKey::from_string(account)
        .map_err(|_| anyhow!("Invalid account address"))?;
    let verifying_key =
        VerifyingKey::from_bytes(&public_key.0).map_err(|_| anyhow!("Invalid account key"))?;

    let signature = Signature::from_bytes(&signature_bytes);

    // Wallets that implement SEP-53 (Freighter's signMessage) sign
    // SHA-256("Stellar Signed Message:\n" + message) rather than the raw
    // bytes. Accept either form; both prove control of the account key.
    let sep53_digest = {
        use sha2::Digest;
        let mut hasher = sha2::Sha256::new();
        hasher.update(b"Stellar Signed Message:\n");
        hasher.update(message);
        hasher.finalize()
    };

    if verifying_key.verify(message, &signature).is_ok()
        || verifying_key.verify(&sep53_digest, &signature).is_ok()
    {
        Ok(())
    } else {
        Err(anyhow!("Challenge signature does not match the account"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account_and_key(seed: u8) -> (String, ed25519_dalek::SigningKey) {
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let account = stellar_strkey::ed25519::PublicKey(key.verifying_key().to_bytes())
            .to_string()
            .to_string();
        (account, key)
    }

    fn sign(key: &ed25519_dalek::SigningKey, message: &[u8]) -> String {
        use ed25519_dalek::Signer;
        BASE64.encode(key.sign(message).to_bytes())
    }

    #[test]
    fn accepts_the_accounts_own_signature() {
        let (account, key) = account_and_key(7);
        let challenge = b"challenge-bytes";
        let signature = sign(&key, challenge);

        assert!(verify_account_signature(&account, challenge, Some(&signature)).is_ok());
    }

    #[test]
    fn accepts_a_sep53_signed_message() {
        use sha2::Digest;
        let (account, key) = account_and_key(7);
        let challenge = b"challenge-bytes";
        let mut hasher = sha2::Sha256::new();
        hasher.update(b"Stellar Signed Message:\n");
        hasher.update(challenge);
        let signature = sign(&key, &hasher.finalize());

        assert!(verify_account_signature(&account, challenge, Some(&signature)).is_ok());
    }

    #[test]
    fn rejects_a_missing_signature() {
        let (account, _) = account_and_key(7);
        assert!(verify_account_signature(&account, b"challenge", None).is_err());
    }

    #[test]
    fn rejects_a_signature_from_another_account() {
        let (account, _) = account_and_key(7);
        let (_, attacker) = account_and_key(9);
        let challenge = b"challenge-bytes";
        let forged = sign(&attacker, challenge);

        assert!(verify_account_signature(&account, challenge, Some(&forged)).is_err());
    }

    #[test]
    fn rejects_a_signature_over_a_different_challenge() {
        let (account, key) = account_and_key(7);
        let signature = sign(&key, b"an older challenge");

        assert!(verify_account_signature(&account, b"this challenge", Some(&signature)).is_err());
    }

    #[test]
    fn rejects_malformed_input() {
        let (account, _) = account_and_key(7);
        assert!(verify_account_signature(&account, b"c", Some("not base64!")).is_err());
        assert!(verify_account_signature(&account, b"c", Some(&BASE64.encode([0u8; 10]))).is_err());
        assert!(
            verify_account_signature("GNOTAKEY", b"c", Some(&BASE64.encode([0u8; 64]))).is_err()
        );
    }

    const TESTNET: &str = "Test SDF Network ; September 2015";
    const HOME: &str = "example.com";

    fn server() -> (String, ed25519_dalek::SigningKey) {
        account_and_key(1)
    }

    fn service_with_key() -> Sep10Service {
        let (server_account, server_key) = server();
        let secret = stellar_strkey::ed25519::PrivateKey(server_key.to_bytes())
            .as_unredacted()
            .to_string()
            .as_str()
            .to_owned();
        Sep10Service::new(
            server_account,
            TESTNET.into(),
            HOME.into(),
            Arc::new(RwLock::new(None)),
        )
        .unwrap()
        .with_signing_secret(&secret)
        .unwrap()
    }

    fn challenge_for(client: &str, now: u64) -> String {
        let (_, server_key) = server();
        build_challenge(&ChallengeParams {
            server_key: &server_key,
            network_passphrase: TESTNET,
            home_domain: HOME,
            web_auth_domain: HOME,
            client_account: client,
            client_domain: None,
            memo: None,
            now,
            expiry_seconds: 300,
            nonce: [5; 48],
        })
        .unwrap()
        .0
    }

    /// Add `key`'s signature for `network` to a challenge envelope, as a
    /// wallet (`stellar-sdk` `Transaction.sign`) would.
    fn wallet_sign(xdr: &str, key: &ed25519_dalek::SigningKey, network: &str) -> String {
        use stellar_xdr::curr::{Limits, TransactionEnvelope, WriteXdr};
        let mut env = decode_challenge_envelope(xdr).unwrap();
        let hash = challenge_tx_hash(&env.tx, network).unwrap();
        let mut sigs = env.signatures.to_vec();
        sigs.push(decorated_signature(key, &hash).unwrap());
        env.signatures = sigs.try_into().unwrap();
        TransactionEnvelope::Tx(env)
            .to_xdr_base64(Limits::none())
            .unwrap()
    }

    fn parse(xdr: &str, now: u64) -> Result<ParsedChallenge> {
        parse_challenge(xdr, &server().0, TESTNET, HOME, HOME, now)
    }

    #[tokio::test]
    async fn test_generate_challenge_is_a_signed_transaction() {
        let (client, _) = account_and_key(7);
        let response = service_with_key()
            .generate_challenge(ChallengeRequest {
                account: client.clone(),
                home_domain: Some(HOME.into()),
                client_domain: None,
                memo: None,
            })
            .await
            .unwrap();
        assert_eq!(response.network_passphrase, TESTNET);
        assert_eq!(
            challenge_client_account(&response.transaction),
            Some(client)
        );
        let now = Utc::now().timestamp() as u64;
        let parsed = parse(&response.transaction, now).unwrap();
        assert_eq!(parsed.nonce.len(), 64);
        assert!(challenge_max_time(&response.transaction).unwrap() >= now as i64);
    }

    #[test]
    fn challenge_has_sep10_shape() {
        use stellar_xdr::curr::{OperationBody, Preconditions};
        let (client, _) = account_and_key(7);
        let env = decode_challenge_envelope(&challenge_for(&client, 1_000)).unwrap();
        assert_eq!(env.tx.seq_num.0, 0);
        assert!(
            matches!(env.tx.cond, Preconditions::Time(ref tb) if tb.min_time.0 == 1_000 && tb.max_time.0 == 1_300)
        );
        let names: Vec<String> = env
            .tx
            .operations
            .iter()
            .map(|op| match &op.body {
                OperationBody::ManageData(md) => {
                    String::from_utf8(md.data_name.as_slice().to_vec()).unwrap()
                }
                _ => panic!("non-ManageData op"),
            })
            .collect();
        assert_eq!(
            names,
            vec![
                "example.com auth".to_string(),
                "web_auth_domain".to_string()
            ]
        );
    }

    #[test]
    fn signed_challenge_round_trip_is_accepted() {
        let (client, key) = account_and_key(7);
        let signed = wallet_sign(&challenge_for(&client, 1_000), &key, TESTNET);
        let parsed = parse(&signed, 1_100).unwrap();
        assert_eq!(parsed.client_account, client);
        // Account not on-chain yet: the master key signature suffices.
        assert!(parsed.verify_client_signatures(None).is_ok());
    }

    #[test]
    fn unsigned_challenge_is_rejected() {
        let (client, _) = account_and_key(7);
        let parsed = parse(&challenge_for(&client, 1_000), 1_100).unwrap();
        assert!(parsed.verify_client_signatures(None).is_err());
    }

    #[test]
    fn expired_challenge_is_rejected() {
        let (client, key) = account_and_key(7);
        let signed = wallet_sign(&challenge_for(&client, 1_000), &key, TESTNET);
        assert!(parse(&signed, 1_301).is_err());
    }

    #[test]
    fn wrong_network_challenge_is_rejected() {
        let (client, key) = account_and_key(7);
        let signed = wallet_sign(&challenge_for(&client, 1_000), &key, TESTNET);
        // Server signature was made for testnet; verifying for mainnet fails.
        assert!(parse_challenge(
            &signed,
            &server().0,
            "Public Global Stellar Network ; September 2015",
            HOME,
            HOME,
            1_100
        )
        .is_err());
        // Client signing for the wrong network does not count either.
        let wrong = wallet_sign(&challenge_for(&client, 1_000), &key, "Other Network");
        assert!(parse(&wrong, 1_100)
            .unwrap()
            .verify_client_signatures(None)
            .is_err());
    }

    #[test]
    fn challenge_from_another_server_is_rejected() {
        let (client, _) = account_and_key(7);
        let (_, other_server) = account_and_key(3);
        let (xdr, _) = build_challenge(&ChallengeParams {
            server_key: &other_server,
            network_passphrase: TESTNET,
            home_domain: HOME,
            web_auth_domain: HOME,
            client_account: &client,
            client_domain: None,
            memo: None,
            now: 1_000,
            expiry_seconds: 300,
            nonce: [5; 48],
        })
        .unwrap();
        assert!(parse(&xdr, 1_100).is_err());
    }

    #[test]
    fn multisig_account_meeting_threshold_is_accepted() {
        let (client, master) = account_and_key(7);
        let (cosigner, cosigner_key) = account_and_key(8);
        let signers = AccountSigners {
            signers: vec![(client.clone(), 1), (cosigner.clone(), 1)],
            threshold: 2,
        };
        let challenge = challenge_for(&client, 1_000);

        let one = wallet_sign(&challenge, &master, TESTNET);
        assert!(parse(&one, 1_100)
            .unwrap()
            .verify_client_signatures(Some(&signers))
            .is_err());

        let both = wallet_sign(&one, &cosigner_key, TESTNET);
        assert!(parse(&both, 1_100)
            .unwrap()
            .verify_client_signatures(Some(&signers))
            .is_ok());
    }

    #[test]
    fn duplicate_signatures_do_not_add_weight() {
        let (client, master) = account_and_key(7);
        let signers = AccountSigners {
            signers: vec![(client.clone(), 1)],
            threshold: 2,
        };
        let once = wallet_sign(&challenge_for(&client, 1_000), &master, TESTNET);
        let twice = wallet_sign(&once, &master, TESTNET);
        assert!(parse(&twice, 1_100)
            .unwrap()
            .verify_client_signatures(Some(&signers))
            .is_err());
    }

    #[test]
    fn signing_secret_must_match_public_key() {
        let (server_account, _) = server();
        let (_, other) = account_and_key(9);
        let secret = stellar_strkey::ed25519::PrivateKey(other.to_bytes())
            .as_unredacted()
            .to_string()
            .as_str()
            .to_owned();
        assert!(Sep10Service::new(
            server_account,
            TESTNET.into(),
            HOME.into(),
            Arc::new(RwLock::new(None))
        )
        .unwrap()
        .with_signing_secret(&secret)
        .is_err());
    }

    #[tokio::test]
    async fn test_invalid_account_format() {
        let request = ChallengeRequest {
            account: "INVALID".to_string(),
            home_domain: Some(HOME.to_string()),
            client_domain: None,
            memo: None,
        };
        assert!(service_with_key()
            .generate_challenge(request)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn test_invalid_home_domain() {
        let (client, _) = account_and_key(7);
        let request = ChallengeRequest {
            account: client,
            home_domain: Some("wrong.com".to_string()),
            client_domain: None,
            memo: None,
        };
        assert!(service_with_key()
            .generate_challenge(request)
            .await
            .is_err());
    }
}
