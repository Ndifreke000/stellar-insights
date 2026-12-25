use anyhow::{Context, Result};
use chrono::Utc;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::time::Duration;
use tracing::{info, warn};
use uuid::Uuid;

use crate::models::asset_verification::{
    StellarTomlData, VerificationResult, VerificationStatus, VerifiedAsset,
};
use crate::services::asset_impersonation_detector::{
    AssetImpersonationDetector, ImpersonationReport, RiskLevel,
};

const STELLAR_EXPERT_API: &str = "https://api.stellar.expert/explorer/public";

/// Build the `stellar.toml` URL for an issuer-controlled home domain, or `None`
/// when the domain is not a plain hostname or points at a private, loopback or
/// internal address. This stops an issuer from aiming the verifier at internal
/// services (SSRF).
fn public_stellar_toml_url(home_domain: &str) -> Option<String> {
    let domain = home_domain.trim();
    let valid = !domain.is_empty()
        && domain.len() <= 253
        && domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !valid {
        return None;
    }
    let url = format!("https://{domain}/.well-known/stellar.toml");
    crate::validation::transfer_server_is_public(&url).then_some(url)
}
const REQUEST_TIMEOUT_SECS: u64 = 10;
const MAX_RETRIES: u32 = 3;
const RETRY_DELAY_MS: u64 = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StellarExpertAsset {
    asset: String,
    domain: Option<String>,
    toml_info: Option<TomlInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TomlInfo {
    name: Option<String>,
    desc: Option<String>,
    org_name: Option<String>,
    org_url: Option<String>,
    image: Option<String>,
}

/// SEP support declared by an anchor's `stellar.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SepSupport {
    /// SEP-24 hosted deposit/withdrawal endpoint, if declared.
    pub sep24_endpoint: Option<String>,
    /// SEP-31 cross-border payments endpoint, if declared.
    pub sep31_endpoint: Option<String>,
    /// Asset codes declared in the `CURRENCIES` section.
    pub currencies: Vec<String>,
}

impl SepSupport {
    /// An anchor is considered verified when it publishes at least one valid
    /// SEP-24/SEP-31 endpoint and declares at least one currency.
    pub fn is_verified(&self) -> bool {
        (self.sep24_endpoint.is_some() || self.sep31_endpoint.is_some())
            && !self.currencies.is_empty()
    }
}

pub struct AssetVerifier {
    http_client: Client,
    pool: SqlitePool,
    impersonation_detector: AssetImpersonationDetector,
}

impl AssetVerifier {
    pub fn new(pool: SqlitePool) -> Result<Self> {
        let http_client = Client::builder()
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
            .user_agent("PayRaider/1.0")
            .build()
            .context("Failed to create HTTP client")?;

        Ok(Self {
            http_client,
            pool,
            impersonation_detector: AssetImpersonationDetector::from_env()
                .map_err(anyhow::Error::msg)
                .context("Failed to load asset allowlist (ASSET_ALLOWLIST_PATH)")?,
        })
    }

    /// Set the impersonation detector with custom canonical issuers
    pub fn with_impersonation_detector(mut self, detector: AssetImpersonationDetector) -> Self {
        self.impersonation_detector = detector;
        self
    }

    /// Main verification method that checks all sources including impersonation
    pub async fn verify_asset_with_impersonation(
        &self,
        asset_code: &str,
        asset_issuer: &str,
    ) -> Result<VerificationWithImpersonation> {
        info!(
            "Starting verification for asset: {}:{}",
            asset_code, asset_issuer
        );

        // Check Stellar Expert
        let stellar_expert_verified = self
            .check_stellar_expert(asset_code, asset_issuer)
            .await
            .unwrap_or(false);

        // Check stellar.toml
        let (stellar_toml_verified, stellar_toml_data) =
            self.check_stellar_toml(asset_issuer).await;

        // Check the curated anchor registry (code + issuer + home domain)
        let anchor_registry_verified = self
            .check_anchor_registry(asset_code, asset_issuer)
            .await
            .unwrap_or(false);

        // Get on-chain metrics
        let (trustline_count, transaction_count, total_volume_usd) =
            self.get_on_chain_metrics(asset_code, asset_issuer).await;

        // Get home domain for impersonation check
        let home_domain = self
            .get_home_domain_from_account(asset_issuer)
            .await
            .ok()
            .flatten();

        // Run impersonation check
        let impersonation_result = self
            .impersonation_detector
            .verify_with_impersonation_check(asset_code, asset_issuer, home_domain.as_deref())
            .await;

        Ok(VerificationWithImpersonation {
            stellar_expert_verified,
            stellar_toml_verified,
            stellar_toml_data,
            anchor_registry_verified,
            trustline_count,
            transaction_count,
            total_volume_usd,
            impersonation_reports: impersonation_result.impersonation_reports,
            overall_risk_level: impersonation_result.overall_risk_level,
        })
    }
}

impl AssetVerifier {
    /// Main verification method that checks all sources
    pub async fn verify_asset(
        &self,
        asset_code: &str,
        asset_issuer: &str,
    ) -> Result<VerificationResult> {
        info!(
            "Starting verification for asset: {}:{}",
            asset_code, asset_issuer
        );

        // Check Stellar Expert
        let stellar_expert_verified = self
            .check_stellar_expert(asset_code, asset_issuer)
            .await
            .unwrap_or(false);

        // Check stellar.toml
        let (stellar_toml_verified, stellar_toml_data) =
            self.check_stellar_toml(asset_issuer).await;

        // Check the curated anchor registry (code + issuer + home domain)
        let anchor_registry_verified = self
            .check_anchor_registry(asset_code, asset_issuer)
            .await
            .unwrap_or(false);

        // Get on-chain metrics
        let (trustline_count, transaction_count, total_volume_usd) =
            self.get_on_chain_metrics(asset_code, asset_issuer).await;

        Ok(VerificationResult {
            stellar_expert_verified,
            stellar_toml_verified,
            stellar_toml_data,
            anchor_registry_verified,
            trustline_count,
            transaction_count,
            total_volume_usd,
        })
    }

    /// Calculate reputation score based on verification results
    #[must_use]
    pub fn calculate_reputation_score(&self, result: &VerificationResult) -> f64 {
        let mut score: f64 = 0.0;

        // Stellar Expert verification (30 points)
        if result.stellar_expert_verified {
            score += 30.0;
        }

        // Stellar TOML verification (30 points)
        if result.stellar_toml_verified {
            score += 30.0;
        }

        // Anchor registry verification (20 points)
        if result.anchor_registry_verified {
            score += 20.0;
        }

        // Trustline count (up to 10 points)
        if result.trustline_count > 10000 {
            score += 10.0;
        } else if result.trustline_count > 1000 {
            score += 7.0;
        } else if result.trustline_count > 100 {
            score += 5.0;
        } else if result.trustline_count > 10 {
            score += 2.0;
        }

        // Transaction count (up to 10 points)
        if result.transaction_count > 100_000 {
            score += 10.0;
        } else if result.transaction_count > 10_000 {
            score += 7.0;
        } else if result.transaction_count > 1000 {
            score += 5.0;
        } else if result.transaction_count > 100 {
            score += 2.0;
        }

        score.min(100.0)
    }

    /// Determine verification status based on reputation score and other factors
    #[must_use]
    pub fn determine_status(
        &self,
        reputation_score: f64,
        suspicious_reports_count: i64,
    ) -> VerificationStatus {
        if suspicious_reports_count >= 3 {
            return VerificationStatus::Suspicious;
        }

        if reputation_score >= 60.0 {
            VerificationStatus::Verified
        } else {
            VerificationStatus::Unverified
        }
    }

    /// Save or update verification result in database
    pub async fn save_verification_result(
        &self,
        asset_code: &str,
        asset_issuer: &str,
        result: &VerificationResult,
        reputation_score: f64,
        status: VerificationStatus,
    ) -> Result<VerifiedAsset> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now();

        let toml_home_domain = result
            .stellar_toml_data
            .as_ref()
            .map(|d| d.home_domain.clone());
        let toml_name = result
            .stellar_toml_data
            .as_ref()
            .and_then(|d| d.name.clone());
        let toml_description = result
            .stellar_toml_data
            .as_ref()
            .and_then(|d| d.description.clone());
        let toml_org_name = result
            .stellar_toml_data
            .as_ref()
            .and_then(|d| d.org_name.clone());
        let toml_org_url = result
            .stellar_toml_data
            .as_ref()
            .and_then(|d| d.org_url.clone());
        let toml_logo_url = result
            .stellar_toml_data
            .as_ref()
            .and_then(|d| d.logo_url.clone());

        let verified_asset = sqlx::query_as::<_, VerifiedAsset>(
            r"
            INSERT INTO verified_assets (
                id, asset_code, asset_issuer, verification_status, reputation_score,
                stellar_expert_verified, stellar_toml_verified, anchor_registry_verified,
                trustline_count, transaction_count, total_volume_usd,
                toml_home_domain, toml_name, toml_description, toml_org_name, toml_org_url, toml_logo_url,
                last_verified_at, created_at, updated_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20)
            ON CONFLICT (asset_code, asset_issuer) DO UPDATE SET
                verification_status = EXCLUDED.verification_status,
                reputation_score = EXCLUDED.reputation_score,
                stellar_expert_verified = EXCLUDED.stellar_expert_verified,
                stellar_toml_verified = EXCLUDED.stellar_toml_verified,
                anchor_registry_verified = EXCLUDED.anchor_registry_verified,
                trustline_count = EXCLUDED.trustline_count,
                transaction_count = EXCLUDED.transaction_count,
                total_volume_usd = EXCLUDED.total_volume_usd,
                toml_home_domain = EXCLUDED.toml_home_domain,
                toml_name = EXCLUDED.toml_name,
                toml_description = EXCLUDED.toml_description,
                toml_org_name = EXCLUDED.toml_org_name,
                toml_org_url = EXCLUDED.toml_org_url,
                toml_logo_url = EXCLUDED.toml_logo_url,
                last_verified_at = EXCLUDED.last_verified_at,
                updated_at = EXCLUDED.updated_at
            RETURNING *
            ",
        )
        .bind(&id)
        .bind(asset_code)
        .bind(asset_issuer)
        .bind(status.as_str())
        .bind(reputation_score)
        .bind(result.stellar_expert_verified)
        .bind(result.stellar_toml_verified)
        .bind(result.anchor_registry_verified)
        .bind(result.trustline_count)
        .bind(result.transaction_count)
        .bind(result.total_volume_usd)
        .bind(toml_home_domain)
        .bind(toml_name)
        .bind(toml_description)
        .bind(toml_org_name)
        .bind(toml_org_url)
        .bind(toml_logo_url)
        .bind(now)
        .bind(now)
        .bind(now)
        .fetch_one(&self.pool)
        .await?;

        // Record history
        self.record_verification_history(
            asset_code,
            asset_issuer,
            None,
            status.as_str(),
            None,
            reputation_score,
            "Automated verification",
        )
        .await?;

        info!(
            "Saved verification result for {}:{} - Status: {:?}, Score: {}",
            asset_code, asset_issuer, status, reputation_score
        );

        Ok(verified_asset)
    }

    /// Record verification history
    async fn record_verification_history(
        &self,
        asset_code: &str,
        asset_issuer: &str,
        previous_status: Option<&str>,
        new_status: &str,
        previous_score: Option<f64>,
        new_score: f64,
        reason: &str,
    ) -> Result<()> {
        let id = Uuid::new_v4().to_string();

        sqlx::query(
            r"
            INSERT INTO asset_verification_history (
                id, asset_code, asset_issuer, previous_status, new_status,
                previous_reputation_score, new_reputation_score, change_reason, created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ",
        )
        .bind(&id)
        .bind(asset_code)
        .bind(asset_issuer)
        .bind(previous_status)
        .bind(new_status)
        .bind(previous_score)
        .bind(new_score)
        .bind(reason)
        .bind(Utc::now())
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    /// Get verified asset from database
    pub async fn get_verified_asset(
        &self,
        asset_code: &str,
        asset_issuer: &str,
    ) -> Result<Option<VerifiedAsset>> {
        let asset = sqlx::query_as::<_, VerifiedAsset>(
            r"
            SELECT * FROM verified_assets
            WHERE asset_code = $1 AND asset_issuer = $2
            ",
        )
        .bind(asset_code)
        .bind(asset_issuer)
        .fetch_optional(&self.pool)
        .await?;

        Ok(asset)
    }

    /// List verified assets with filters
    pub async fn list_verified_assets(
        &self,
        status: Option<VerificationStatus>,
        min_reputation: Option<f64>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<VerifiedAsset>> {
        use sqlx::QueryBuilder;

        let mut query_builder = QueryBuilder::new("SELECT * FROM verified_assets WHERE 1=1");

        if let Some(status) = status {
            let status_str = status.as_str().to_string();
            query_builder.push(" AND verification_status = ");
            query_builder.push_bind(status_str);
        }

        if let Some(min_rep) = min_reputation {
            query_builder.push(" AND reputation_score >= ");
            query_builder.push_bind(min_rep);
        }

        query_builder.push(" ORDER BY reputation_score DESC, updated_at DESC");
        query_builder.push(" LIMIT ");
        query_builder.push_bind(limit);
        query_builder.push(" OFFSET ");
        query_builder.push_bind(offset);

        let assets = query_builder
            .build_query_as::<VerifiedAsset>()
            .fetch_all(&self.pool)
            .await?;

        Ok(assets)
    }

    /// Verify an anchor by fetching its `stellar.toml` and validating SEP-24/SEP-31
    /// endpoint declarations and currencies. Returns the parsed SEP support.
    pub async fn verify_anchor_sep(&self, asset_issuer: &str) -> Result<SepSupport> {
        let home_domain = match self.get_home_domain_from_account(asset_issuer).await? {
            Some(domain) => domain,
            None => {
                info!("No home domain found for issuer: {}", asset_issuer);
                return Ok(SepSupport::default());
            }
        };

        let Some(toml_url) = public_stellar_toml_url(&home_domain) else {
            warn!(
                "Refusing non-public home domain for issuer {}",
                asset_issuer
            );
            return Ok(SepSupport::default());
        };

        for attempt in 1..=MAX_RETRIES {
            match self.http_client.get(&toml_url).send().await {
                Ok(response) if response.status().is_success() => {
                    if let Ok(toml_content) = response.text().await {
                        return Ok(Self::parse_sep_support(&toml_content));
                    }
                }
                Ok(response) => {
                    warn!(
                        "Anchor TOML fetch returned status {}: attempt {}/{}",
                        response.status(),
                        attempt,
                        MAX_RETRIES
                    );
                }
                Err(e) => {
                    warn!(
                        "Anchor TOML fetch failed: {} (attempt {}/{})",
                        e, attempt, MAX_RETRIES
                    );
                }
            }

            if attempt < MAX_RETRIES {
                tokio::time::sleep(Duration::from_millis(RETRY_DELAY_MS * u64::from(attempt)))
                    .await;
            }
        }

        Ok(SepSupport::default())
    }

    /// Parse SEP-24/SEP-31 endpoints and currencies from `stellar.toml` content.
    pub fn parse_sep_support(toml_content: &str) -> SepSupport {
        let toml_value = match toml_content.parse::<toml::Table>().map(toml::Value::Table) {
            Ok(value) => value,
            Err(e) => {
                warn!("Failed to parse anchor TOML: {}", e);
                return SepSupport::default();
            }
        };

        let sep24_endpoint = toml_value
            .get("TRANSFER_SERVER_SEP0024")
            .and_then(|v| v.as_str())
            .filter(|s| Self::is_valid_endpoint(s))
            .map(String::from);

        let sep31_endpoint = toml_value
            .get("DIRECT_PAYMENT_SERVER")
            .and_then(|v| v.as_str())
            .filter(|s| Self::is_valid_endpoint(s))
            .map(String::from);

        let currencies = toml_value
            .get("CURRENCIES")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| c.get("code").and_then(|v| v.as_str()))
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        SepSupport {
            sep24_endpoint,
            sep31_endpoint,
            currencies,
        }
    }

    /// Validate that a declared endpoint is an absolute http(s) URL.
    fn is_valid_endpoint(endpoint: &str) -> bool {
        let trimmed = endpoint.trim();
        (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
            && trimmed.len() > "https://".len()
    }

    /// Periodic verification job: refreshes SEP verification status for the
    /// given anchors and stores the results so the anchor API can return them.
    pub async fn run_anchor_verification_job(&self, issuers: &[String]) -> Result<()> {
        for issuer in issuers {
            match self.verify_anchor_sep(issuer).await {
                Ok(support) => {
                    let verified = support.is_verified();
                    self.store_anchor_verification(issuer, verified, &support)
                        .await?;
                    info!(
                        "Anchor {} verification refreshed: verified={}",
                        issuer, verified
                    );
                }
                Err(e) => {
                    warn!("Anchor verification failed for {}: {}", issuer, e);
                }
            }
        }

        Ok(())
    }

    /// Persist the latest anchor verification result.
    async fn store_anchor_verification(
        &self,
        asset_issuer: &str,
        verified: bool,
        support: &SepSupport,
    ) -> Result<()> {
        let sep_support_json =
            serde_json::to_string(support).context("Failed to serialize SEP support")?;

        sqlx::query(
            r#"
            INSERT INTO anchor_verifications
                (asset_issuer, verified, sep_support, verified_at)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(asset_issuer) DO UPDATE SET
                verified = excluded.verified,
                sep_support = excluded.sep_support,
                verified_at = excluded.verified_at
            "#,
        )
        .bind(asset_issuer)
        .bind(verified)
        .bind(sep_support_json)
        .bind(Utc::now())
        .execute(&self.pool)
        .await
        .context("Failed to store anchor verification")?;

        Ok(())
    }

    /// Check Stellar Expert for asset verification
    async fn check_stellar_expert(&self, asset_code: &str, asset_issuer: &str) -> Result<bool> {
        let url = format!("{STELLAR_EXPERT_API}/asset/{asset_code}-{asset_issuer}");

        for attempt in 1..=MAX_RETRIES {
            match self.http_client.get(&url).send().await {
                Ok(response) if response.status().is_success() => {
                    let asset_data: StellarExpertAsset = response.json().await?;
                    // Asset exists in Stellar Expert and has domain info
                    return Ok(asset_data.domain.is_some());
                }
                Ok(response) if response.status().as_u16() == 404 => {
                    return Ok(false);
                }
                Ok(response) => {
                    warn!(
                        "Stellar Expert returned status {}: attempt {}/{}",
                        response.status(),
                        attempt,
                        MAX_RETRIES
                    );
                }
                Err(e) => {
                    warn!(
                        "Stellar Expert request failed: {} (attempt {}/{})",
                        e, attempt, MAX_RETRIES
                    );
                }
            }

            if attempt < MAX_RETRIES {
                tokio::time::sleep(Duration::from_millis(RETRY_DELAY_MS * u64::from(attempt)))
                    .await;
            }
        }

        Ok(false)
    }

    /// Check and parse stellar.toml file
    async fn check_stellar_toml(&self, asset_issuer: &str) -> (bool, Option<StellarTomlData>) {
        // First, try to get the home domain from the issuer account
        let home_domain = match self.get_home_domain_from_account(asset_issuer).await {
            Ok(Some(domain)) => domain,
            Ok(None) => {
                info!("No home domain found for issuer: {}", asset_issuer);
                return (false, None);
            }
            Err(e) => {
                warn!("Failed to get home domain: {}", e);
                return (false, None);
            }
        };

        // Fetch and parse stellar.toml. The home domain is set on-chain by the
        // issuer, so only fetch it when it is a plain, public hostname (SSRF).
        let Some(toml_url) = public_stellar_toml_url(&home_domain) else {
            warn!("Refusing non-public home domain: {}", home_domain);
            return (false, None);
        };

        for attempt in 1..=MAX_RETRIES {
            match self.http_client.get(&toml_url).send().await {
                Ok(response) if response.status().is_success() => match response.text().await {
                    Ok(toml_content) => {
                        return self.parse_stellar_toml(&toml_content, &home_domain);
                    }
                    Err(e) => {
                        warn!("Failed to read TOML content: {}", e);
                    }
                },
                Ok(response) => {
                    warn!(
                        "TOML fetch returned status {}: attempt {}/{}",
                        response.status(),
                        attempt,
                        MAX_RETRIES
                    );
                }
                Err(e) => {
                    warn!(
                        "TOML fetch failed: {} (attempt {}/{})",
                        e, attempt, MAX_RETRIES
                    );
                }
            }

            if attempt < MAX_RETRIES {
                tokio::time::sleep(Duration::from_millis(RETRY_DELAY_MS * u64::from(attempt)))
                    .await;
            }
        }

        (false, None)
    }

    /// Get home domain from Stellar account
    async fn get_home_domain_from_account(&self, account_id: &str) -> Result<Option<String>> {
        let url = format!("https://horizon.stellar.org/accounts/{account_id}");

        let response = self.http_client.get(&url).send().await?;

        if !response.status().is_success() {
            return Ok(None);
        }

        #[derive(Deserialize)]
        struct AccountResponse {
            home_domain: Option<String>,
        }

        let account: AccountResponse = response.json().await?;
        Ok(account.home_domain)
    }

    /// Parse stellar.toml content
    fn parse_stellar_toml(
        &self,
        toml_content: &str,
        home_domain: &str,
    ) -> (bool, Option<StellarTomlData>) {
        match toml_content.parse::<toml::Table>().map(toml::Value::Table) {
            Ok(toml_value) => {
                let documentation = toml_value.get("DOCUMENTATION");
                let org_name = documentation
                    .and_then(|d| d.get("ORG_NAME"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let org_url = documentation
                    .and_then(|d| d.get("ORG_URL"))
                    .and_then(|v| v.as_str())
                    .map(String::from);

                // Check for currencies section
                let has_currencies = toml_value.get("CURRENCIES").is_some();

                let toml_data = StellarTomlData {
                    home_domain: home_domain.to_string(),
                    name: None, // Would extract from CURRENCIES section
                    description: None,
                    org_name,
                    org_url,
                    logo_url: None,
                };

                (has_currencies, Some(toml_data))
            }
            Err(e) => {
                warn!("Failed to parse TOML: {}", e);
                (false, None)
            }
        }
    }

    /// Check the curated anchor registry (#2989): the asset code and issuer
    /// must be listed and, where the entry pins one, the issuer account's
    /// `home_domain` must match.
    async fn check_anchor_registry(&self, asset_code: &str, asset_issuer: &str) -> Result<bool> {
        crate::services::anchor_registry::refresh_if_stale(&self.http_client).await;
        let registry = crate::services::anchor_registry::current();
        // Fast path: no entry for this code/issuer, skip the Horizon lookup.
        if !registry.lists(asset_code, asset_issuer) {
            return Ok(false);
        }
        let home_domain = self
            .get_home_domain_from_account(asset_issuer)
            .await
            .ok()
            .flatten();
        Ok(registry.is_verified(asset_code, asset_issuer, home_domain.as_deref()))
    }

    /// Get on-chain metrics for an asset
    async fn get_on_chain_metrics(
        &self,
        _asset_code: &str,
        _asset_issuer: &str,
    ) -> (i64, i64, f64) {
        (0, 0, 0.0)
    }
}

/// Verification result with impersonation check
#[derive(Debug, Clone)]
pub struct VerificationWithImpersonation {
    pub stellar_expert_verified: bool,
    pub stellar_toml_verified: bool,
    pub stellar_toml_data: Option<StellarTomlData>,
    pub anchor_registry_verified: bool,
    pub trustline_count: i64,
    pub transaction_count: i64,
    pub total_volume_usd: f64,
    pub impersonation_reports: Vec<ImpersonationReport>,
    pub overall_risk_level: RiskLevel,
}

#[cfg(test)]
mod tests {

    #[test]
    fn stellar_toml_url_rejects_internal_and_malformed_domains() {
        assert_eq!(
            super::public_stellar_toml_url("anchor.example.com").as_deref(),
            Some("https://anchor.example.com/.well-known/stellar.toml")
        );
        for bad in [
            "127.0.0.1",
            "localhost",
            "10.0.0.5",
            "metadata.internal",
            "evil.com/x?",
            "a@b.com",
            "",
        ] {
            assert!(super::public_stellar_toml_url(bad).is_none(), "{bad}");
        }
    }
    use super::*;
    use crate::services::asset_impersonation_detector::{
        CanonicalIssuerAllowlist, EditDistance, HomoglyphDetector, ImpersonationReportType,
    };

    #[test]
    fn test_impersonation_detector_creation() {
        let detector = AssetImpersonationDetector::new();
        // Built-in default: Circle's USDC issuer is canonical.
        assert!(detector
            .check_same_code_different_issuer(
                "USDC",
                "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN"
            )
            .is_none());
    }

    #[test]
    fn test_risk_level_conversion() {
        assert_eq!(RiskLevel::Low.as_str(), "low");
        assert_eq!(RiskLevel::Medium.as_str(), "medium");
        assert_eq!(RiskLevel::High.as_str(), "high");
        assert_eq!(RiskLevel::Critical.as_str(), "critical");
    }

    #[test]
    fn test_edit_distance_similarity() {
        let ed = EditDistance::new();
        assert_eq!(ed.similarity("USDC", "USDC"), 100);
        assert_eq!(ed.similarity("USDC", "USDc"), 100);
        assert_eq!(ed.similarity("USDC", "USDE"), 75);
    }

    #[test]
    fn test_homoglyph_detection() {
        let detector = HomoglyphDetector;
        assert!(detector.is_homoglyph_similar("usdc", "usdc"));
    }

    #[test]
    fn test_canonical_issuer_allowlist() {
        let mut allowlist = CanonicalIssuerAllowlist::new();
        allowlist.add_canonical_issuer("CUSTOM", "GTEST123");

        assert!(allowlist.is_canonical_issuer("CUSTOM", "GTEST123"));
        assert!(!allowlist.is_canonical_issuer("USDC", "GUNKNOWN"));
    }

    #[test]
    fn test_same_code_different_issuer() {
        let detector = AssetImpersonationDetector::new();
        let report = detector.check_same_code_different_issuer("USDC", "GUNKNOWN");

        assert!(report.is_some());
        assert_eq!(
            report.unwrap().report_type,
            ImpersonationReportType::SameCodeDifferentIssuer
        );
    }

    #[test]
    fn test_lookalike_domain() {
        let detector = AssetImpersonationDetector::new();
        let report = detector.check_lookalike_domain("usdc.com", "u5dc.com");

        assert!(report.is_some());
        assert_eq!(
            report.unwrap().report_type,
            ImpersonationReportType::HomoglyphDomain
        );
    }

    #[test]
    fn parses_sep24_endpoint_and_currencies() {
        let toml = r#"
            TRANSFER_SERVER_SEP0024 = "https://anchor.example/sep24"
            [[CURRENCIES]]
            code = "USDC"
            issuer = "GABC"
            [[CURRENCIES]]
            code = "NGN"
            issuer = "GDEF"
        "#;

        let support = AssetVerifier::parse_sep_support(toml);
        assert_eq!(
            support.sep24_endpoint.as_deref(),
            Some("https://anchor.example/sep24")
        );
        assert_eq!(support.sep31_endpoint, None);
        assert_eq!(support.currencies, vec!["USDC", "NGN"]);
        assert!(support.is_verified());
    }

    #[test]
    fn parses_sep31_endpoint() {
        let toml = r#"
            DIRECT_PAYMENT_SERVER = "https://anchor.example/sep31"
            [[CURRENCIES]]
            code = "USDC"
        "#;

        let support = AssetVerifier::parse_sep_support(toml);
        assert_eq!(
            support.sep31_endpoint.as_deref(),
            Some("https://anchor.example/sep31")
        );
        assert!(support.is_verified());
    }

    #[test]
    fn rejects_invalid_endpoint_and_missing_currencies() {
        let toml = r#"
            TRANSFER_SERVER_SEP0024 = "not-a-url"
        "#;

        let support = AssetVerifier::parse_sep_support(toml);
        assert_eq!(support.sep24_endpoint, None);
        assert!(support.currencies.is_empty());
        assert!(!support.is_verified());
    }

    #[test]
    fn invalid_toml_yields_empty_support() {
        let support = AssetVerifier::parse_sep_support("this is not toml = = =");
        assert_eq!(support, SepSupport::default());
        assert!(!support.is_verified());
    }

    #[tokio::test]
    async fn test_calculate_reputation_score() {
        let pool = SqlitePool::connect(":memory:").await.unwrap();
        let verifier = AssetVerifier::new(pool).unwrap();

        let result = VerificationResult {
            stellar_expert_verified: true,
            stellar_toml_verified: true,
            stellar_toml_data: None,
            anchor_registry_verified: false,
            trustline_count: 5000,
            transaction_count: 50000,
            total_volume_usd: 1_000_000.0,
        };

        let score = verifier.calculate_reputation_score(&result);
        assert!(score >= 60.0);
        assert!(score <= 100.0);
    }

    #[tokio::test]
    async fn test_determine_status() {
        let pool = SqlitePool::connect(":memory:").await.unwrap();
        let verifier = AssetVerifier::new(pool).unwrap();

        assert_eq!(
            verifier.determine_status(80.0, 0),
            VerificationStatus::Verified
        );
        assert_eq!(
            verifier.determine_status(40.0, 0),
            VerificationStatus::Unverified
        );
        assert_eq!(
            verifier.determine_status(80.0, 3),
            VerificationStatus::Suspicious
        );
    }
}
