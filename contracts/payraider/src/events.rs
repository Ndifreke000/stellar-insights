use soroban_sdk::{contracttype, symbol_short, Address, BytesN, Env, Symbol};

use crate::RotationReason;

// ============================================================================
// Event Schema Registry (#2881)
// ============================================================================
//
// Every event emitted by this contract is described by a versioned schema.
// The schema version is carried in the event *topics* so that off-chain
// decoders (e.g. `backend/src/replay/event_processor.rs`) can select the
// correct data layout without guessing. When a payload shape changes, bump
// `EVENT_SCHEMA_VERSION` and add a new decoder branch on the backend; older
// versions remain decodable for historical ledgers.
//
// Topic layout: `(event_name, EVENT_SCHEMA_TOPIC, version, ...extra)`
// Data layout:  the `#[contracttype]` struct for that event/version.

/// Current schema version for all events emitted by this contract.
pub const EVENT_SCHEMA_VERSION: u32 = 1;

/// Topic marker identifying a versioned event (filterable by indexers).
/// Short symbols are limited to 9 characters.
pub const EVENT_SCHEMA_TOPIC: Symbol = symbol_short!("EVT_SCHEM");

/// Build the canonical versioned topic tuple for an event.
///
/// Returns `(name, EVENT_SCHEMA_TOPIC, version)`.
pub fn versioned_topic(env: &Env, name: Symbol, version: u32) -> (Symbol, Symbol, u32) {
    let _ = env;
    (name, EVENT_SCHEMA_TOPIC, version)
}

// ============================================================================
// Event Topics - Short symbols for efficient on-chain storage
// ============================================================================

/// Topic for snapshot submission events
pub const SNAPSHOT_SUBMITTED: Symbol = symbol_short!("SNAP_SUB");

/// Topic for snapshot lifecycle events (for filtering)
pub const SNAPSHOT_LIFECYCLE: Symbol = symbol_short!("SNAP_LFE");

/// Topic for contract lifecycle events (init, pause, unpause)
pub const CONTRACT_LIFECYCLE: Symbol = symbol_short!("CTR_LFE");

/// Topic for privileged admin / role / governance changes (#3056)
pub const ADMIN_CHANGE: Symbol = symbol_short!("ADM_CHG");

// ============================================================================
// Event Structures
// ============================================================================

/// Event emitted when an analytics snapshot is successfully submitted.
///
/// This event enables off-chain indexing services to:
/// - Track all snapshot submissions in real-time
/// - Verify data integrity by comparing stored hash with off-chain data
/// - Build historical records of analytics epochs
///
/// # Fields
/// - `hash`: The 32-byte SHA-256 hash of the analytics snapshot data
/// - `epoch`: The epoch identifier for this snapshot (positive integer)
/// - `timestamp`: Ledger timestamp when the snapshot was recorded on-chain
/// - `submitter`: Address of the admin who submitted the snapshot
/// - `chain_hash`: `sha256(prev_chain_hash || epoch_be || hash)` (#2782)
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnapshotSubmitted {
    /// SHA-256 hash of the analytics snapshot data
    pub hash: BytesN<32>,
    /// Epoch identifier for this snapshot
    pub epoch: u64,
    /// Ledger timestamp when the snapshot was recorded
    pub timestamp: u64,
    /// Address of the admin who submitted the snapshot
    pub submitter: Address,
    /// Rolling hash-chain commitment over every epoch up to this one (#2782)
    pub chain_hash: BytesN<32>,
}

impl SnapshotSubmitted {
    /// Create and publish a SnapshotSubmitted event
    ///
    /// # Arguments
    /// * `env` - Contract environment
    /// * `hash` - 32-byte SHA-256 hash of the snapshot
    /// * `epoch` - Epoch identifier
    /// * `timestamp` - Ledger timestamp
    /// * `submitter` - Address of the submitter
    ///
    /// # Event Format
    /// Topic: (SNAPSHOT_SUBMITTED, SNAPSHOT_LIFECYCLE, EVENT_SCHEMA_TOPIC, EVENT_SCHEMA_VERSION)
    /// Data: SnapshotSubmitted struct containing hash, epoch, timestamp, submitter, chain_hash
    pub fn publish(
        env: &Env,
        hash: BytesN<32>,
        epoch: u64,
        timestamp: u64,
        submitter: Address,
        chain_hash: BytesN<32>,
    ) {
        let event = SnapshotSubmitted {
            hash,
            epoch,
            timestamp,
            submitter,
            chain_hash,
        };

        // Publish with multiple topics for flexible filtering
        // Indexers can filter by SNAPSHOT_SUBMITTED or SNAPSHOT_LIFECYCLE, and
        // read the schema version from the trailing topic.
        env.events().publish(
            (
                SNAPSHOT_SUBMITTED,
                SNAPSHOT_LIFECYCLE,
                EVENT_SCHEMA_TOPIC,
                EVENT_SCHEMA_VERSION,
            ),
            event,
        );
    }
}

/// Legacy event structure for backwards compatibility
///
/// This event emitted when an analytics snapshot is successfully submitted.
/// Deprecated: Use `SnapshotSubmitted` for new implementations.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalyticsSnapshotSubmitted {
    /// Epoch identifier for this snapshot
    pub epoch: u64,
    /// SHA-256 hash of the analytics snapshot
    pub hash: BytesN<32>,
    /// Ledger timestamp when the snapshot was recorded
    pub timestamp: u64,
}

impl AnalyticsSnapshotSubmitted {
    /// Publish this event to the blockchain (legacy format)
    ///
    /// # Deprecated
    /// Use `SnapshotSubmitted::publish()` instead for new implementations.
    pub fn publish(env: &Env, epoch: u64, hash: BytesN<32>, timestamp: u64) {
        let event = AnalyticsSnapshotSubmitted {
            epoch,
            hash: hash.clone(),
            timestamp,
        };

        env.events().publish((SNAPSHOT_SUBMITTED,), event);
    }
}

// ============================================================================
// Event Helper Functions
// ============================================================================

/// Emit a snapshot submitted event with full payload
///
/// This is the primary function for emitting snapshot lifecycle events.
/// It ensures the event payload matches the stored data exactly.
///
/// # Arguments
/// * `env` - Contract environment
/// * `hash` - The exact hash that was stored
/// * `epoch` - The exact epoch that was stored
/// * `timestamp` - The exact timestamp that was stored
/// * `submitter` - The address of the caller who submitted
/// * `chain_hash` - The chain commitment stored with this epoch
pub fn emit_snapshot_submitted(
    env: &Env,
    hash: BytesN<32>,
    epoch: u64,
    timestamp: u64,
    submitter: Address,
    chain_hash: BytesN<32>,
) {
    SnapshotSubmitted::publish(env, hash, epoch, timestamp, submitter, chain_hash);
}

/// Emit an event when the contract is initialized.
pub fn emit_contract_initialized(env: &Env, admin: Address) {
    env.events().publish(
        (
            symbol_short!("init"),
            CONTRACT_LIFECYCLE,
            EVENT_SCHEMA_TOPIC,
            EVENT_SCHEMA_VERSION,
        ),
        admin,
    );
}

/// Emit an event when the contract is paused.
pub fn emit_contract_paused(env: &Env, caller: Address) {
    env.events().publish(
        (
            symbol_short!("paused"),
            CONTRACT_LIFECYCLE,
            EVENT_SCHEMA_TOPIC,
            EVENT_SCHEMA_VERSION,
        ),
        caller,
    );
}

/// Emit an event when the contract is unpaused.
pub fn emit_contract_unpaused(env: &Env, caller: Address) {
    env.events().publish(
        (
            symbol_short!("unpaused"),
            CONTRACT_LIFECYCLE,
            EVENT_SCHEMA_TOPIC,
            EVENT_SCHEMA_VERSION,
        ),
        caller,
    );
}

// ============================================================================
// Privileged Admin / Role / Governance Events (#3056)
// ============================================================================

/// Emit an event when a role is granted to an account.
///
/// Topic: (symbol_short!("role_grant"), ADMIN_CHANGE, EVENT_SCHEMA_TOPIC, EVENT_SCHEMA_VERSION)
/// Data: (account, role)
pub fn emit_role_granted(env: &Env, account: Address, role: Symbol) {
    env.events().publish(
        (
            symbol_short!("role_grant"),
            ADMIN_CHANGE,
            EVENT_SCHEMA_TOPIC,
            EVENT_SCHEMA_VERSION,
        ),
        (account, role),
    );
}

/// Emit an event when a role is revoked from an account.
///
/// Topic: (symbol_short!("role_revoke"), ADMIN_CHANGE, EVENT_SCHEMA_TOPIC, EVENT_SCHEMA_VERSION)
/// Data: (account, role)
pub fn emit_role_revoked(env: &Env, account: Address, role: Symbol) {
    env.events().publish(
        (
            symbol_short!("role_revoke"),
            ADMIN_CHANGE,
            EVENT_SCHEMA_TOPIC,
            EVENT_SCHEMA_VERSION,
        ),
        (account, role),
    );
}

/// Emit an event when the governance address is set/changed.
///
/// Topic: (symbol_short!("gov_set"), ADMIN_CHANGE, EVENT_SCHEMA_TOPIC, EVENT_SCHEMA_VERSION)
/// Data: (old_governance, new_governance)
pub fn emit_governance_set(env: &Env, old_governance: Option<Address>, new_governance: Address) {
    env.events().publish(
        (
            symbol_short!("gov_set"),
            ADMIN_CHANGE,
            EVENT_SCHEMA_TOPIC,
            EVENT_SCHEMA_VERSION,
        ),
        (old_governance, new_governance),
    );
}

/// Emit an event when the upgrade delay is changed.
///
/// Topic: (symbol_short!("upg_delay"), ADMIN_CHANGE, EVENT_SCHEMA_TOPIC, EVENT_SCHEMA_VERSION)
/// Data: (old_delay, new_delay)
pub fn emit_upgrade_delay_set(env: &Env, old_delay: u64, new_delay: u64) {
    env.events().publish(
        (
            symbol_short!("upg_delay"),
            ADMIN_CHANGE,
            EVENT_SCHEMA_TOPIC,
            EVENT_SCHEMA_VERSION,
        ),
        (old_delay, new_delay),
    );
}

// ============================================================================
// Admin Transfer Event
// ============================================================================

/// Event emitted when the admin address is transferred to a new owner.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminTransferredEvent {
    pub old_admin: Address,
    pub new_admin: Address,
}

impl AdminTransferredEvent {
    /// Publish an admin transfer event.
    pub fn publish(env: &Env, old_admin: Address, new_admin: Address) {
        let event = AdminTransferredEvent {
            old_admin,
            new_admin,
        };
        env.events().publish(
            (
                symbol_short!("admin_xfr"),
                ADMIN_CHANGE,
                EVENT_SCHEMA_TOPIC,
                EVENT_SCHEMA_VERSION,
            ),
            event,
        );
    }
}

/// Emit an event when the admin is transferred.
pub fn emit_admin_transferred(env: &Env, old_admin: Address, new_admin: Address) {
    AdminTransferredEvent::publish(env, old_admin, new_admin);
}
