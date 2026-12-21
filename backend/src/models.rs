use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

pub mod alerts;
pub mod api_gateway;
pub mod api_key;
pub mod api_versioning;
pub mod asset_verification;
pub mod batch_endpoints;
pub mod corridor;
pub mod corridor_alerts;
pub mod database_schema_separation;
pub mod distributed_tracing;
pub mod elasticsearch_integration;
pub mod etag_caching_support;
pub mod field_selection_parameter;
pub mod graphql_api;
pub mod jwt_token_refresh;
pub mod message_queue_system;
pub mod mobile_pagination_endpoints;
pub mod mobile_request_logging;
pub mod network_aware_rpc_client;
pub mod network_context_middleware;
pub mod network_status_endpoint;
pub mod push_notification_registration;
pub mod push_notification_service;
pub mod rate_limiting_advanced;
pub mod rate_limiting_by_client;
pub mod redis_caching_models;
pub mod response_compression;
pub mod sep10_for_mobile;
pub mod service_mesh;
pub mod websocket_real_time_updates;
pub mod websocket_streaming_models;

/// Number of decimal places used by Stellar asset amounts (stroops).
pub const STROOPS_PER_UNIT: i128 = 10_000_000;

/// Exact asset amount represented as an integer number of stroops (1e-7 units).
///
/// Stellar amounts have 7 decimal places; storing them as `i128` stroops avoids
/// the precision loss that occurs when summing `f64` values (issue #3002).
///
/// * JSON: serialized as a decimal **string** (`"12.5"`) so no client parses
///   it into a float. Deserializes from a decimal string, or from an integer
///   meaning raw stroops (the previous wire format).
/// * SQLite: stored as `INTEGER` stroops. Decoding also accepts legacy `REAL`
///   unit values and `TEXT` decimals so pre-migration rows still load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Amount(pub i128);

impl Amount {
    /// Zero amount.
    pub const ZERO: Self = Self(0);

    /// Construct from a raw stroop count.
    #[must_use]
    pub const fn from_stroops(stroops: i128) -> Self {
        Self(stroops)
    }

    /// Return the raw stroop count.
    #[must_use]
    pub const fn stroops(self) -> i128 {
        self.0
    }

    /// Parse a decimal string with up to 7 fractional digits into stroops.
    ///
    /// Returns `None` for malformed input or more than 7 fractional digits.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let (negative, digits) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s.strip_prefix('+').unwrap_or(s)),
        };
        let (int_part, frac_part) = match digits.split_once('.') {
            Some((i, f)) => (i, f),
            None => (digits, ""),
        };
        if int_part.is_empty() && frac_part.is_empty() {
            return None;
        }
        if frac_part.len() > 7 {
            return None;
        }
        if !int_part.chars().all(|c| c.is_ascii_digit())
            || !frac_part.chars().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        let int_val: i128 = if int_part.is_empty() {
            0
        } else {
            int_part.parse().ok()?
        };
        let mut frac_val: i128 = if frac_part.is_empty() {
            0
        } else {
            frac_part.parse().ok()?
        };
        for _ in frac_part.len()..7 {
            frac_val *= 10;
        }
        let total = int_val
            .checked_mul(STROOPS_PER_UNIT)?
            .checked_add(frac_val)?;
        Some(Self(if negative { -total } else { total }))
    }

    /// Format as a decimal string with trailing zeros trimmed (e.g. `"1.5"`).
    #[must_use]
    pub fn to_string_trimmed(self) -> String {
        let negative = self.0 < 0;
        let abs = self.0.unsigned_abs();
        let int_part = abs / STROOPS_PER_UNIT as u128;
        let frac_part = abs % STROOPS_PER_UNIT as u128;
        let mut out = String::new();
        if negative {
            out.push('-');
        }
        out.push_str(&int_part.to_string());
        if frac_part != 0 {
            let frac = format!("{:07}", frac_part);
            let trimmed = frac.trim_end_matches('0');
            out.push('.');
            out.push_str(trimmed);
        }
        out
    }

    /// Checked addition; returns `None` on overflow.
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self)
    }

    /// Convert a legacy floating-point unit value to stroops, rounding to the
    /// nearest stroop. Returns `None` for NaN/infinite input.
    #[must_use]
    pub fn from_f64_units(value: f64) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        let stroops = (value * STROOPS_PER_UNIT as f64).round();
        if stroops.abs() >= i128::MAX as f64 {
            return None;
        }
        Some(Self(stroops as i128))
    }

    /// Lossy conversion to a unit `f64`, for display-only maths (charts,
    /// percentages). Never feed the result back into stored amounts.
    #[must_use]
    pub fn to_f64_lossy(self) -> f64 {
        self.0 as f64 / STROOPS_PER_UNIT as f64
    }
}

impl Serialize for Amount {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string_trimmed())
    }
}

impl<'de> Deserialize<'de> for Amount {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Decimal(String),
            Stroops(i64),
        }
        match Wire::deserialize(deserializer)? {
            Wire::Decimal(s) => Self::parse(&s).ok_or_else(|| {
                serde::de::Error::custom(format!(
                    "invalid amount {s:?}: expected a decimal with at most 7 fractional digits"
                ))
            }),
            Wire::Stroops(n) => Ok(Self(i128::from(n))),
        }
    }
}

impl sqlx::Type<sqlx::Sqlite> for Amount {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <i64 as sqlx::Type<sqlx::Sqlite>>::type_info()
    }

    fn compatible(ty: &<sqlx::Sqlite as sqlx::Database>::TypeInfo) -> bool {
        <i64 as sqlx::Type<sqlx::Sqlite>>::compatible(ty)
            || <f64 as sqlx::Type<sqlx::Sqlite>>::compatible(ty)
            || <String as sqlx::Type<sqlx::Sqlite>>::compatible(ty)
    }
}

impl<'q> sqlx::Encode<'q, sqlx::Sqlite> for Amount {
    fn encode_by_ref(
        &self,
        buf: &mut <sqlx::Sqlite as sqlx::Database>::ArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        // Stellar amounts are int64 stroops on-chain, so this never fails
        // for real ledger data.
        let stroops = i64::try_from(self.0)?;
        <i64 as sqlx::Encode<'q, sqlx::Sqlite>>::encode_by_ref(&stroops, buf)
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for Amount {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, sqlx::error::BoxDynError> {
        use sqlx::{TypeInfo, ValueRef};
        let kind = value.type_info().name().to_string();
        match kind.as_str() {
            "REAL" => {
                let units = <f64 as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
                Self::from_f64_units(units).ok_or_else(|| "non-finite amount".into())
            }
            "TEXT" => {
                let text = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
                Self::parse(&text).ok_or_else(|| format!("invalid amount {text:?}").into())
            }
            _ => Ok(Self(i128::from(
                <i64 as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?,
            ))),
        }
    }
}

impl std::fmt::Display for Amount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_string_trimmed())
    }
}

impl std::str::FromStr for Amount {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}

impl std::ops::Add for Amount {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self(self.0 + rhs.0)
    }
}

impl std::iter::Sum for Amount {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::ZERO, |acc, x| acc + x)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(utoipa::ToSchema)]
pub enum SortBy {
    #[serde(rename = "success_rate")]
    SuccessRate,
    /// Liquidity/volume in USD. `liquidity` is accepted as an alias (frontend naming).
    #[serde(rename = "volume", alias = "liquidity")]
    Volume,
    #[serde(rename = "health_score")]
    HealthScore,
}

impl Default for SortBy {
    fn default() -> Self {
        Self::SuccessRate
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct Anchor {
    pub id: String,
    pub name: String,
    pub stellar_account: String,
    pub home_domain: Option<String>,
    pub total_transactions: i64,
    pub successful_transactions: i64,
    pub failed_transactions: i64,
    pub total_volume_usd: f64,
    pub avg_settlement_time_ms: i32,
    pub reliability_score: f64,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct Asset {
    pub id: String,
    pub anchor_id: String,
    pub asset_code: String,
    pub asset_issuer: String,
    pub total_supply: Option<f64>,
    pub num_holders: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct AnchorMetricsHistory {
    pub id: String,
    pub anchor_id: String,
    pub timestamp: DateTime<Utc>,
    pub success_rate: f64,
    pub failure_rate: f64,
    pub reliability_score: f64,
    pub total_transactions: i64,
    pub successful_transactions: i64,
    pub failed_transactions: i64,
    pub avg_settlement_time_ms: Option<i32>,
    pub volume_usd: Option<f64>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnchorMetrics {
    pub success_rate: f64,
    pub failure_rate: f64,
    pub reliability_score: f64,
    pub total_transactions: i64,
    pub successful_transactions: i64,
    pub failed_transactions: i64,
    pub avg_settlement_time_ms: Option<i32>,
    pub status: AnchorStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum AnchorStatus {
    Green,
    Yellow,
    Red,
}

impl AnchorStatus {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Green => "green",
            Self::Yellow => "yellow",
            Self::Red => "red",
        }
    }

    #[must_use]
    pub fn from_metrics(success_rate: f64, failure_rate: f64) -> Self {
        if success_rate > 98.0 && failure_rate <= 1.0 {
            Self::Green
        } else if success_rate >= 95.0 && failure_rate <= 5.0 {
            Self::Yellow
        } else {
            Self::Red
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, ToSchema)]
#[schema(example = json!({
    "name": "Example Anchor",
    "stellar_account": "GAEXAMPLEACCOUNTXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX",
    "home_domain": "anchor.example.com"
}))]
pub struct CreateAnchorRequest {
    #[validate(length(
        min = 1,
        max = 100,
        message = "Name must be between 1 and 100 characters"
    ))]
    pub name: String,

    #[validate(length(
        min = 56,
        max = 56,
        message = "Stellar account must be exactly 56 characters"
    ))]
    pub stellar_account: String,

    #[validate(length(max = 253, message = "Home domain must be at most 253 characters"))]
    pub home_domain: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, ToSchema)]
#[schema(example = json!({
    "source_asset_code": "USDC",
    "source_asset_issuer": "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN",
    "dest_asset_code": "EURC",
    "dest_asset_issuer": "GDHU6WRG4IEQXM5NZ4BMPKOXHW76MZM4Y2IEMFDVXBSDP6SJY4ITNPP2"
}))]
pub struct CreateCorridorRequest {
    #[validate(length(
        min = 1,
        max = 12,
        message = "Source asset code must be between 1 and 12 characters"
    ))]
    pub source_asset_code: String,

    #[validate(length(
        min = 56,
        max = 56,
        message = "Source asset issuer must be exactly 56 characters"
    ))]
    pub source_asset_issuer: String,

    #[validate(length(
        min = 1,
        max = 12,
        message = "Destination asset code must be between 1 and 12 characters"
    ))]
    pub dest_asset_code: String,

    #[validate(length(
        min = 56,
        max = 56,
        message = "Destination asset issuer must be exactly 56 characters"
    ))]
    pub dest_asset_issuer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnchorDetailResponse {
    pub anchor: Anchor,
    pub assets: Vec<Asset>,
    pub metrics_history: Vec<AnchorMetricsHistory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnchorWithAssets {
    #[serde(flatten)]
    pub anchor: Anchor,
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct CorridorRecord {
    pub id: String,
    pub source_asset_code: String,
    pub source_asset_issuer: String,
    pub destination_asset_code: String,
    pub destination_asset_issuer: String,
    pub reliability_score: f64,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct MetricRecord {
    pub id: String,
    pub name: String,
    pub value: f64,
    pub entity_id: Option<String>,
    pub entity_type: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct SnapshotRecord {
    pub id: String,
    pub entity_id: String,
    pub entity_type: String,
    pub data: String,
    pub hash: Option<String>,
    pub epoch: Option<i64>,
    pub timestamp: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// Database row for a payment fetched from the `payments` table.
/// For the analytics domain model, see [`crate::models::corridor::PaymentRecord`].
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct PaymentRow {
    pub id: String,
    pub transaction_hash: String,
    pub source_account: String,
    pub destination_account: String,
    pub asset_type: String,
    pub asset_code: Option<String>,
    pub asset_issuer: Option<String>,
    #[sqlx(default)]
    pub source_asset_code: String,
    #[sqlx(default)]
    pub source_asset_issuer: String,
    #[sqlx(default)]
    pub destination_asset_code: String,
    #[sqlx(default)]
    pub destination_asset_issuer: String,
    /// Exact amount (stroops); stored in `payments.amount_stroops` (#3002).
    pub amount: Amount,
    #[sqlx(default)]
    pub successful: bool,
    #[sqlx(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[sqlx(default)]
    pub submission_time: Option<DateTime<Utc>>,
    #[sqlx(default)]
    pub confirmation_time: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl PaymentRow {
    #[must_use]
    pub fn to_corridor(&self) -> crate::models::corridor::Corridor {
        let src_code = if self.source_asset_code.is_empty() {
            self.asset_code.clone().unwrap_or_default()
        } else {
            self.source_asset_code.clone()
        };
        let src_issuer = if self.source_asset_issuer.is_empty() {
            self.asset_issuer.clone().unwrap_or_default()
        } else {
            self.source_asset_issuer.clone()
        };
        let dst_code = if self.destination_asset_code.is_empty() {
            self.asset_code.clone().unwrap_or_default()
        } else {
            self.destination_asset_code.clone()
        };
        let dst_issuer = if self.destination_asset_issuer.is_empty() {
            self.asset_issuer.clone().unwrap_or_default()
        } else {
            self.destination_asset_issuer.clone()
        };

        crate::models::corridor::Corridor::new(src_code, src_issuer, dst_code, dst_issuer)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct IngestionState {
    pub task_name: String,
    pub last_cursor: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct FeeBumpTransaction {
    pub transaction_hash: String,
    pub ledger_sequence: i64,
    pub fee_source: String,
    pub fee_charged: i64,
    pub max_fee: i64,
    pub inner_transaction_hash: String,
    pub inner_max_fee: i64,
    pub signatures_count: i32,
    /// Source account of the inner (wrapped) transaction. This is who actually
    /// initiated the transaction and is the account success-rate / corridor
    /// attribution should credit or charge, as opposed to `fee_source`, which
    /// is only the account that paid the bumped fee.
    pub inner_source: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct FeeBumpStats {
    pub total_fee_bumps: i64,
    pub avg_fee_charged: f64,
    pub max_fee_charged: i64,
    pub min_fee_charged: i64,
    pub unique_fee_sources: i64,
    /// Distinct inner (originating) sources, i.e. attribution by the account
    /// that actually submitted the wrapped transaction rather than the one
    /// that fronted the fee.
    pub unique_inner_sources: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct LiquidityPool {
    pub pool_id: String,
    pub pool_type: String,
    pub fee_bp: i32,
    pub total_trustlines: i32,
    pub total_shares: String,
    pub reserve_a_asset_code: String,
    pub reserve_a_asset_issuer: Option<String>,
    pub reserve_a_amount: f64,
    pub reserve_b_asset_code: String,
    pub reserve_b_asset_issuer: Option<String>,
    pub reserve_b_amount: f64,
    pub total_value_usd: f64,
    pub volume_24h_usd: f64,
    pub fees_earned_24h_usd: f64,
    pub apy: f64,
    pub impermanent_loss_pct: f64,
    pub trade_count_24h: i32,
    pub last_synced_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct LiquidityPoolSnapshot {
    pub id: i64,
    pub pool_id: String,
    pub reserve_a_amount: f64,
    pub reserve_b_amount: f64,
    pub total_value_usd: f64,
    pub volume_usd: f64,
    pub fees_usd: f64,
    pub apy: f64,
    pub impermanent_loss_pct: f64,
    pub trade_count: i32,
    pub snapshot_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LiquidityPoolStats {
    pub total_pools: i64,
    pub total_liquidity_usd: f64,
    pub avg_pool_size_usd: f64,
    pub total_value_locked_usd: f64,
    pub total_volume_24h_usd: f64,
    pub total_fees_24h_usd: f64,
    pub avg_apy: f64,
    pub avg_impermanent_loss: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LpSnapshotReturn {
    pub snapshot_at: DateTime<Utc>,
    pub fee_apr: f64,
    pub impermanent_loss_pct: f64,
    pub net_apr: f64,
    pub cumulative_fees_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LpReturnsAnalytics {
    pub pool_id: String,
    pub fee_apr: f64,
    pub impermanent_loss_pct: f64,
    pub net_apr: f64,
    pub fee_income_24h_usd: f64,
    pub fee_income_7d_usd: f64,
    pub fee_income_30d_usd: f64,
    pub price_source: String,
    pub initial_price_ratio: f64,
    pub current_price_ratio: f64,
    pub hodl_value_usd: f64,
    pub pool_value_usd: f64,
    pub historical_returns: Vec<LpSnapshotReturn>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MuxedAccountAnalytics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_muxed_accounts: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_accounts: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_accounts: Option<Vec<MuxedAccountUsage>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_muxed_payments: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unique_muxed_addresses: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_muxed_by_activity: Option<Vec<MuxedAccountUsage>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_accounts_with_muxed: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MuxedAccountUsage {
    pub account_address: String,
    pub base_account: Option<String>,
    pub muxed_id: Option<u64>,
    pub payment_count_as_source: i64,
    pub payment_count_as_destination: i64,
    pub total_payments: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct PendingTransaction {
    pub id: String,
    pub source_account: String,
    pub xdr: String,
    pub required_signatures: i32,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct Signature {
    pub id: String,
    pub transaction_id: String,
    pub signer: String,
    pub signature: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PendingTransactionWithSignatures {
    #[serde(flatten)]
    pub transaction: PendingTransaction,
    pub collected_signatures: Vec<Signature>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TransactionResult {
    pub hash: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct TrustlineStat {
    pub asset_code: String,
    pub asset_issuer: String,
    pub total_trustlines: i64,
    pub authorized_trustlines: i64,
    pub unauthorized_trustlines: i64,
    pub total_supply: f64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct TrustlineSnapshot {
    pub id: i64,
    pub asset_code: String,
    pub asset_issuer: String,
    pub total_trustlines: i64,
    pub authorized_trustlines: i64,
    pub unauthorized_trustlines: i64,
    pub total_supply: f64,
    pub snapshot_at: DateTime<Utc>,
}

/// Retention of one weekly trustline cohort `week_number` weeks after it formed (#2916).
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CohortWeekRetention {
    pub week_number: i32,
    pub active_accounts: i64,
    pub retention_rate: f64,
    pub churn_rate: f64,
}

/// Accounts that opened a trustline in `cohort_week`, and how many stayed.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TrustlineCohortRetention {
    pub cohort_week: String,
    pub cohort_size: i64,
    pub retention: Vec<CohortWeekRetention>,
}

/// Weekly cohort retention matrix for one asset's trustlines.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TrustlineCohortMatrix {
    pub asset_code: String,
    pub asset_issuer: String,
    pub total_tracked_accounts: i64,
    pub spam_accounts_excluded: i64,
    pub cohorts: Vec<TrustlineCohortRetention>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TrustlineMetrics {
    pub total_assets_tracked: i64,
    pub total_trustlines_across_network: i64,
    pub active_assets: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ScoreComponentDetail {
    pub name: String,
    pub raw_metric: f64,
    pub normalized_score: f64,
    pub weight: f64,
    pub weighted_score: f64,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AnchorHealthScoreExplanation {
    pub anchor_id: String,
    pub methodology_version: String,
    pub composite_score: f64,
    pub status: String,
    pub components: Vec<ScoreComponentDetail>,
    pub methodology_doc_url: String,
    pub computed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StageLatencyStat {
    pub stage: String,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub avg_ms: f64,
    pub sample_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AnchorSettlementStagesResponse {
    pub anchor_id: String,
    pub total_sample_count: i64,
    pub stages: Vec<StageLatencyStat>,
    pub overall_p50_ms: f64,
    pub overall_p95_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct ApiUsageStat {
    pub id: String,
    pub endpoint: String,
    pub method: String,
    pub status_code: i32,
    pub response_time_ms: i32,
    pub user_id: Option<String>,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ApiAnalyticsOverview {
    pub total_requests: i64,
    pub avg_response_time_ms: f64,
    pub error_rate: f64,
    pub top_endpoints: Vec<EndpointStat>,
    pub status_distribution: Vec<StatusStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct EndpointStat {
    pub endpoint: String,
    pub method: String,
    pub count: i64,
    pub avg_response_time_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct StatusStat {
    pub status_code: i32,
    pub count: i64,
}
pub mod cost;
pub mod retention;

#[cfg(test)]
mod amount_tests {
    use super::Amount;

    #[test]
    fn summing_point_one_ten_times_is_exactly_one() {
        let tenth = Amount::parse("0.1").unwrap();
        let total: Amount = std::iter::repeat(tenth).take(10).sum();
        assert_eq!(total, Amount::parse("1").unwrap());
        // The f64 equivalent is not exact.
        let float_total: f64 = std::iter::repeat(0.1f64).take(10).sum();
        assert_ne!(float_total, 1.0);
    }

    #[test]
    fn serializes_as_decimal_string() {
        let a = Amount::parse("100.5000000").unwrap();
        assert_eq!(serde_json::to_value(a).unwrap(), serde_json::json!("100.5"));
        let back: Amount = serde_json::from_value(serde_json::json!("100.5")).unwrap();
        assert_eq!(back, a);
        // Legacy wire format: integer stroops.
        let legacy: Amount = serde_json::from_value(serde_json::json!(1_005_000_000)).unwrap();
        assert_eq!(legacy, a);
        assert!(serde_json::from_value::<Amount>(serde_json::json!("1.12345678")).is_err());
    }

    #[test]
    fn legacy_float_values_convert_to_the_nearest_stroop() {
        for s in ["0.1", "123.4567891", "922337203685.4775807", "0.0000001"] {
            let exact = Amount::parse(s).unwrap();
            let via_float = Amount::from_f64_units(s.parse::<f64>().unwrap()).unwrap();
            // f64 has ~15.9 significant digits: exact below 2^53 stroops.
            if exact.stroops().unsigned_abs() < (1u128 << 53) {
                assert_eq!(via_float, exact, "{s}");
            }
        }
        assert!(Amount::from_f64_units(f64::NAN).is_none());
    }

    #[tokio::test]
    async fn sqlite_round_trip_and_legacy_real_column() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE t (i INTEGER, r REAL, s TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        let a = Amount::parse("42.1234567").unwrap();
        sqlx::query("INSERT INTO t (i, r, s) VALUES (?, ?, ?)")
            .bind(a)
            .bind(42.1234567f64)
            .bind("42.1234567")
            .execute(&pool)
            .await
            .unwrap();
        let (i, r, s): (Amount, Amount, Amount) = sqlx::query_as("SELECT i, r, s FROM t")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((i, r, s), (a, a, a));
        let raw: i64 = sqlx::query_scalar("SELECT i FROM t")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(raw, 421_234_567);
    }
}
