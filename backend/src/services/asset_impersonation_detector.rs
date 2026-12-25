//! Asset Impersonation Detection Service
//!
//! Detects potential asset impersonation by:
//! 1. Maintaining canonical issuer allowlists for popular asset codes
//! 2. Flagging same-code different-issuer assets
//! 3. Detecting lookalike domains (punycode, homoglyphs, edit distance)

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

/// Edit distance algorithm for similarity comparison
#[derive(Debug, Clone)]
pub struct EditDistance {
    /// The threshold below which strings are considered similar (0-100)
    similarity_threshold: u8,
}

impl Default for EditDistance {
    fn default() -> Self {
        Self::new()
    }
}

impl EditDistance {
    /// Create a new EditDistance detector with a 70% similarity threshold
    pub fn new() -> Self {
        Self {
            similarity_threshold: 70,
        }
    }

    /// Calculate the Levenshtein distance between two strings
    pub fn distance(&self, s1: &str, s2: &str) -> usize {
        let s1_chars: Vec<char> = s1.chars().collect();
        let s2_chars: Vec<char> = s2.chars().collect();
        let len1 = s1_chars.len();
        let len2 = s2_chars.len();

        if len1 == 0 {
            return len2;
        }
        if len2 == 0 {
            return len1;
        }

        let mut dp = vec![vec![0; len2 + 1]; len1 + 1];

        for (i, row) in dp.iter_mut().enumerate() {
            row[0] = i;
        }
        for (j, cell) in dp[0].iter_mut().enumerate() {
            *cell = j;
        }

        for i in 1..=len1 {
            for j in 1..=len2 {
                let cost = if s1_chars[i - 1] == s2_chars[j - 1] {
                    0
                } else {
                    1
                };

                dp[i][j] = std::cmp::min(
                    std::cmp::min(
                        dp[i - 1][j] + 1, // deletion
                        dp[i][j - 1] + 1, // insertion
                    ),
                    dp[i - 1][j - 1] + cost, // substitution
                );
            }
        }

        dp[len1][len2]
    }

    /// Calculate similarity as a percentage (0-100)
    pub fn similarity(&self, s1: &str, s2: &str) -> u8 {
        if s1.is_empty() && s2.is_empty() {
            return 100;
        }
        if s1.is_empty() || s2.is_empty() {
            return 0;
        }

        let max_len = std::cmp::max(s1.len(), s2.len());
        let distance = self.distance(s1, s2);

        ((max_len - distance) as f64 / max_len as f64 * 100.0).round() as u8
    }

    /// Check if two strings are similar based on threshold
    pub fn is_similar(&self, s1: &str, s2: &str) -> bool {
        self.similarity(s1, s2) >= self.similarity_threshold
    }
}

/// Homoglyph detector for detecting visually similar characters
#[derive(Debug, Clone)]
pub struct HomoglyphDetector;

impl HomoglyphDetector {
    /// Common homoglyph character mappings (Latin alphabet)
    const HOMOGLYPHS: &'static [(&'static str, &'static str)] = &[
        ("o", "0"),
        ("0", "o"),
        ("i", "1"),
        ("1", "i"),
        ("l", "1"),
        ("1", "l"),
        ("l", "i"),
        ("i", "l"),
        ("s", "5"),
        ("5", "s"),
        ("e", "e"),
        ("e", "e"),
        ("a", "a"),
        ("a", "a"),
        ("c", "c"),
        ("c", "c"),
        ("n", "n"),
        ("n", "n"),
        ("u", "u"),
        ("u", "u"),
        ("m", "m"),
        ("m", "m"),
    ];

    /// Check if two domains are homoglyph-similar
    pub fn is_homoglyph_similar(&self, domain1: &str, domain2: &str) -> bool {
        // Normalize to lowercase
        let d1 = domain1.to_lowercase();
        let d2 = domain2.to_lowercase();

        // Check character-by-character homoglyph similarity
        let d1_chars: Vec<char> = d1.chars().collect();
        let d2_chars: Vec<char> = d2.chars().collect();

        if d1_chars.len() != d2_chars.len() {
            return false;
        }

        for (c1, c2) in d1_chars.iter().zip(d2_chars.iter()) {
            let s1 = c1.to_string();
            let s2 = c2.to_string();
            let is_similar = Self::HOMOGLYPHS
                .iter()
                .any(|&(a, b)| a == s1.as_str() && b == s2.as_str());

            if !is_similar && c1 != c2 {
                return false;
            }
        }

        true
    }

    /// Normalize Unicode domains (handle punycode)
    pub fn normalize_domain(domain: &str) -> String {
        // Remove punycode prefix if present
        let domain = domain.strip_prefix("xn--").unwrap_or(domain);

        // Normalize Unicode
        let normalized: String = domain.nfkc().collect();

        normalized.to_lowercase()
    }
}

/// Environment variable naming the allowlist file loaded at startup (#2990).
pub const ASSET_ALLOWLIST_PATH_ENV: &str = "ASSET_ALLOWLIST_PATH";

/// One canonical-issuer allowlist entry as persisted in the config file.
///
/// File schema (JSON):
///
/// ```json
/// {
///   "version": 1,
///   "entries": [
///     { "code": "USDC", "issuer": "G...", "home_domain": "centre.io", "note": "Circle" }
///   ]
/// }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AllowlistEntry {
    pub code: String,
    pub issuer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AllowlistFile {
    pub version: u32,
    pub entries: Vec<AllowlistEntry>,
}

impl AllowlistEntry {
    fn validate(&self) -> Result<(), String> {
        let code_ok = !self.code.is_empty()
            && self.code.len() <= 12
            && self.code.chars().all(|c| c.is_ascii_alphanumeric());
        if !code_ok {
            return Err(format!(
                "invalid asset code {:?}: must be 1-12 alphanumeric characters",
                self.code
            ));
        }
        if stellar_strkey::ed25519::PublicKey::from_string(&self.issuer).is_err() {
            return Err(format!(
                "invalid issuer {:?} for {}: not a valid Stellar G-address",
                self.issuer, self.code
            ));
        }
        Ok(())
    }
}

/// Canonical issuer allowlist per asset code
#[derive(Debug, Clone)]
pub struct CanonicalIssuerAllowlist {
    /// Map of asset code -> list of canonical issuer accounts
    allowlists: HashMap<String, Vec<String>>,
    /// Metadata per (code, issuer), kept in stable order for export.
    entries: BTreeMap<(String, String), AllowlistEntry>,
    /// Default known issuers for popular assets
    known_issuers: HashMap<String, Vec<String>>,
}

impl Default for CanonicalIssuerAllowlist {
    fn default() -> Self {
        Self::new()
    }
}

impl CanonicalIssuerAllowlist {
    /// Create a new allowlist with seed data
    pub fn new() -> Self {
        let mut known_issuers = HashMap::new();

        // USDC: Circle (canonical)
        known_issuers.insert(
            "USDC".to_string(),
            vec!["GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN".to_string()],
        );

        // XLM: Stellar Foundation (native)
        known_issuers.insert("XLM:native".to_string(), vec![]);

        // EURC: Circle
        known_issuers.insert(
            "EURC".to_string(),
            vec!["GDQO4YMT4JRVNQS4KGEc6ZbB5qPfB3Q5X7V7V7V7V7V7".to_string()],
        );

        // BTC: WBTC
        known_issuers.insert(
            "BTC".to_string(),
            vec!["EBVU45U5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5".to_string()],
        );

        // ETH: WETH
        known_issuers.insert(
            "ETH".to_string(),
            vec!["EETHU45U5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q5Q".to_string()],
        );

        Self {
            allowlists: HashMap::new(),
            entries: BTreeMap::new(),
            known_issuers,
        }
    }

    /// Add a canonical issuer for an asset code
    pub fn add_canonical_issuer(&mut self, asset_code: &str, issuer: &str) {
        self.add_entry(AllowlistEntry {
            code: asset_code.to_string(),
            issuer: issuer.to_string(),
            home_domain: None,
            note: None,
        });
    }

    /// Add (or replace the metadata of) an allowlist entry.
    pub fn add_entry(&mut self, entry: AllowlistEntry) {
        let issuers = self.allowlists.entry(entry.code.clone()).or_default();
        if !issuers.iter().any(|i| i == &entry.issuer) {
            issuers.push(entry.issuer.clone());
        }
        let key = (entry.code.clone(), entry.issuer.clone());
        // Don't drop metadata when re-adding a bare code/issuer pair.
        let bare = entry.home_domain.is_none() && entry.note.is_none();
        if !(bare && self.entries.contains_key(&key)) {
            self.entries.insert(key, entry);
        }
    }

    /// All configured entries, sorted by (code, issuer).
    pub fn entries(&self) -> Vec<AllowlistEntry> {
        self.entries.values().cloned().collect()
    }

    /// Parse and validate an allowlist document, adding every entry.
    /// Nothing is added if any entry is invalid.
    pub fn load_from_str(&mut self, json: &str) -> Result<usize, String> {
        let file: AllowlistFile =
            serde_json::from_str(json).map_err(|e| format!("invalid allowlist file: {e}"))?;
        for (i, entry) in file.entries.iter().enumerate() {
            entry
                .validate()
                .map_err(|e| format!("allowlist entry {i}: {e}"))?;
        }
        let count = file.entries.len();
        for entry in file.entries {
            self.add_entry(entry);
        }
        Ok(count)
    }

    /// Serialise the allowlist with stable (code, issuer) ordering.
    pub fn export_to_string(&self) -> Result<String, String> {
        let file = AllowlistFile {
            version: 1,
            entries: self.entries(),
        };
        serde_json::to_string_pretty(&file)
            .map(|s| s + "\n")
            .map_err(|e| format!("failed to serialise allowlist: {e}"))
    }

    /// Synchronous load used at startup. A missing file is not an error:
    /// it is logged and the allowlist is left unchanged.
    pub fn load_from_path(&mut self, config_path: &str) -> Result<usize, String> {
        match std::fs::read_to_string(config_path) {
            Ok(json) => self
                .load_from_str(&json)
                .map_err(|e| format!("{config_path}: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tracing::warn!(
                    path = config_path,
                    "asset allowlist file not found; skipping"
                );
                Ok(0)
            }
            Err(e) => Err(format!("failed to read {config_path}: {e}")),
        }
    }

    /// Check if an issuer is canonical for an asset code
    pub fn is_canonical_issuer(&self, asset_code: &str, issuer: &str) -> bool {
        // Check allowlist first
        if let Some(issuers) = self.allowlists.get(asset_code) {
            return issuers.iter().any(|i| i == issuer);
        }

        // Check known issuers
        if let Some(issuers) = self.known_issuers.get(asset_code) {
            return issuers.iter().any(|i| i == issuer);
        }

        false
    }

    /// Get all canonical issuers for an asset code
    pub fn get_canonical_issuers(&self, asset_code: &str) -> Vec<String> {
        self.allowlists.get(asset_code).cloned().unwrap_or_default()
    }

    /// Load the allowlist from a JSON config file (see [`AllowlistFile`]).
    /// Issuers are validated as G-addresses; a missing file is skipped.
    pub async fn load_from_config(&mut self, config_path: &str) -> Result<(), String> {
        match tokio::fs::read_to_string(config_path).await {
            Ok(json) => self
                .load_from_str(&json)
                .map(|_| ())
                .map_err(|e| format!("{config_path}: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tracing::warn!(
                    path = config_path,
                    "asset allowlist file not found; skipping"
                );
                Ok(())
            }
            Err(e) => Err(format!("failed to read {config_path}: {e}")),
        }
    }

    /// Export the allowlist to a JSON config file, sorted by (code, issuer).
    pub async fn export_to_config(&self, config_path: &str) -> Result<(), String> {
        let json = self.export_to_string()?;
        tokio::fs::write(config_path, json)
            .await
            .map_err(|e| format!("failed to write {config_path}: {e}"))
    }
}

/// Asset impersonation report
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpersonationReport {
    pub asset_code: String,
    pub asset_issuer: String,
    pub report_type: ImpersonationReportType,
    pub risk_level: RiskLevel,
    pub details: String,
    pub evidence: Vec<String>,
    pub canonical_issuers: Vec<String>,
}

/// Type of impersonation detected
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ImpersonationReportType {
    SameCodeDifferentIssuer,
    LookalikeDomain,
    HomoglyphDomain,
    PunycodeDomain,
    LowTrustlineCount,
    /// The asset's home domain differs from every canonical issuer's home
    /// domain without being a lookalike (issue #2991).
    HomeDomainMismatch,
}

/// Source of an issuer account's `home_domain` (issue #2991). Abstracted so
/// the detector can be tested without network access.
#[async_trait::async_trait]
pub trait HomeDomainSource: Send + Sync {
    async fn home_domain(&self, issuer: &str) -> Option<String>;
}

/// Reads `home_domain` from Horizon's `/accounts/{id}`.
pub struct HorizonHomeDomainSource {
    client: reqwest::Client,
    horizon_url: String,
}

impl HorizonHomeDomainSource {
    pub fn new(horizon_url: impl Into<String>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            client,
            horizon_url: horizon_url.into().trim_end_matches('/').to_string(),
        }
    }
}

#[async_trait::async_trait]
impl HomeDomainSource for HorizonHomeDomainSource {
    async fn home_domain(&self, issuer: &str) -> Option<String> {
        #[derive(Deserialize)]
        struct Account {
            home_domain: Option<String>,
        }
        let url = format!("{}/accounts/{issuer}", self.horizon_url);
        let resp = self.client.get(&url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        resp.json::<Account>()
            .await
            .ok()?
            .home_domain
            .filter(|d| !d.is_empty())
    }
}

/// Positive home-domain lookups are cached for a day, misses for an hour.
const HOME_DOMAIN_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const HOME_DOMAIN_MISS_TTL: Duration = Duration::from_secs(60 * 60);

#[derive(Clone)]
struct CachedHomeDomain {
    domain: Option<String>,
    fetched_at: Instant,
    /// Seeded entries (configuration) never expire.
    pinned: bool,
}

/// Lowercase, strip scheme/path, trailing dot and a leading `www.`.
pub fn canonicalize_domain(domain: &str) -> String {
    let d = domain.trim().to_lowercase();
    let d = d
        .strip_prefix("https://")
        .or_else(|| d.strip_prefix("http://"))
        .unwrap_or(&d)
        .to_string();
    let d = d
        .split('/')
        .next()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_string();
    d.strip_prefix("www.").unwrap_or(&d).to_string()
}

/// `pay.circle.com` is the same organisation as `circle.com`.
fn is_same_or_subdomain(candidate: &str, canonical: &str) -> bool {
    candidate == canonical || candidate.ends_with(&format!(".{canonical}"))
}

/// Brand label of a domain: `circle.com` -> `circle`.
fn brand_label(domain: &str) -> Option<&str> {
    let mut labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 {
        return None;
    }
    labels.pop();
    labels.last().copied().filter(|l| l.len() >= 4)
}

/// Risk level for impersonation
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

impl RiskLevel {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

/// Asset Impersonation Detector
pub struct AssetImpersonationDetector {
    canonical_issuers: CanonicalIssuerAllowlist,
    edit_distance: EditDistance,
    homoglyph_detector: HomoglyphDetector,
    home_domain_source: Arc<dyn HomeDomainSource>,
    home_domain_cache: RwLock<HashMap<String, CachedHomeDomain>>,
}

impl Default for AssetImpersonationDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetImpersonationDetector {
    /// Create a new detector
    pub fn new() -> Self {
        let horizon = std::env::var("STELLAR_HORIZON_URL")
            .unwrap_or_else(|_| "https://horizon.stellar.org".to_string());
        Self {
            canonical_issuers: CanonicalIssuerAllowlist::new(),
            edit_distance: EditDistance::new(),
            homoglyph_detector: HomoglyphDetector,
            home_domain_source: Arc::new(HorizonHomeDomainSource::new(horizon)),
            home_domain_cache: RwLock::new(HashMap::new()),
        }
    }

    /// Replace the home-domain source (tests, alternative Horizon).
    #[must_use]
    pub fn with_home_domain_source(mut self, source: Arc<dyn HomeDomainSource>) -> Self {
        self.home_domain_source = source;
        self
    }

    /// Pin a canonical issuer's home domain (configuration); never expires.
    pub fn set_canonical_home_domain(&self, issuer: &str, domain: &str) {
        if let Ok(mut cache) = self.home_domain_cache.write() {
            cache.insert(
                issuer.to_string(),
                CachedHomeDomain {
                    domain: Some(canonicalize_domain(domain)),
                    fetched_at: Instant::now(),
                    pinned: true,
                },
            );
        }
    }

    /// Home domain of a canonical issuer, fetched once and cached.
    pub async fn canonical_home_domain(&self, issuer: &str) -> Option<String> {
        if let Ok(cache) = self.home_domain_cache.read() {
            if let Some(entry) = cache.get(issuer) {
                let ttl = if entry.domain.is_some() {
                    HOME_DOMAIN_TTL
                } else {
                    HOME_DOMAIN_MISS_TTL
                };
                if entry.pinned || entry.fetched_at.elapsed() < ttl {
                    return entry.domain.clone();
                }
            }
        }
        let domain = self
            .home_domain_source
            .home_domain(issuer)
            .await
            .map(|d| canonicalize_domain(d.as_str()))
            .filter(|d| !d.is_empty());
        if let Ok(mut cache) = self.home_domain_cache.write() {
            cache.insert(
                issuer.to_string(),
                CachedHomeDomain {
                    domain: domain.clone(),
                    fetched_at: Instant::now(),
                    pinned: false,
                },
            );
        }
        domain
    }

    /// Compare an asset's home domain with the canonical issuers' home
    /// domains (issue #2991).
    ///
    /// * exact match (or a subdomain of a canonical domain) passes;
    /// * homoglyph / edit-distance lookalikes, or domains embedding the
    ///   canonical brand (`circle-usdc.io` vs `circle.com`), are flagged at
    ///   least **High** (homoglyphs stay Critical);
    /// * any other domain is a **Medium** mismatch.
    ///
    /// Returns `None` when there are no canonical domains to compare with.
    pub fn check_home_domain(
        &self,
        asset_code: &str,
        asset_issuer: &str,
        home_domain: &str,
        canonical_domains: &[String],
    ) -> Option<ImpersonationReport> {
        let candidate = canonicalize_domain(home_domain);
        if candidate.is_empty() || canonical_domains.is_empty() {
            return None;
        }
        if canonical_domains
            .iter()
            .any(|c| is_same_or_subdomain(&candidate, c))
        {
            return None;
        }

        for canonical in canonical_domains {
            if let Some(mut report) = self.check_lookalike_domain(&candidate, canonical) {
                if report.risk_level != RiskLevel::Critical {
                    report.risk_level = RiskLevel::High;
                }
                report.asset_code = asset_code.to_string();
                report.asset_issuer = asset_issuer.to_string();
                report.details = format!(
                    "Home domain {candidate} of {asset_code} issuer looks like canonical domain {canonical}"
                );
                report.canonical_issuers = canonical_domains.to_vec();
                return Some(report);
            }
            if let Some(brand) = brand_label(canonical) {
                if candidate.contains(brand) {
                    return Some(ImpersonationReport {
                        asset_code: asset_code.to_string(),
                        asset_issuer: asset_issuer.to_string(),
                        report_type: ImpersonationReportType::LookalikeDomain,
                        risk_level: RiskLevel::High,
                        details: format!(
                            "Home domain {candidate} embeds the brand of canonical domain {canonical}"
                        ),
                        evidence: vec![
                            format!("Asset home domain: {candidate}"),
                            format!("Canonical home domain: {canonical}"),
                        ],
                        canonical_issuers: canonical_domains.to_vec(),
                    });
                }
            }
        }

        Some(ImpersonationReport {
            asset_code: asset_code.to_string(),
            asset_issuer: asset_issuer.to_string(),
            report_type: ImpersonationReportType::HomeDomainMismatch,
            risk_level: RiskLevel::Medium,
            details: format!(
                "Home domain {candidate} does not match any canonical {asset_code} issuer domain"
            ),
            evidence: canonical_domains
                .iter()
                .map(|d| format!("Canonical home domain: {d}"))
                .collect(),
            canonical_issuers: canonical_domains.to_vec(),
        })
    }

    /// Create a detector, loading the canonical-issuer allowlist from
    /// `ASSET_ALLOWLIST_PATH` when set (#2990). An invalid file is an error
    /// so a bad deploy fails fast; a missing file is logged and skipped.
    pub fn from_env() -> Result<Self, String> {
        let mut detector = Self::new();
        if let Ok(path) = std::env::var(ASSET_ALLOWLIST_PATH_ENV) {
            if !path.trim().is_empty() {
                let n = detector.canonical_issuers.load_from_path(path.trim())?;
                tracing::info!(path = %path, entries = n, "loaded asset allowlist");
            }
        }
        Ok(detector)
    }

    /// The underlying allowlist (e.g. to export it).
    pub fn allowlist(&self) -> &CanonicalIssuerAllowlist {
        &self.canonical_issuers
    }

    /// Check for same-code different-issuer impersonation
    pub fn check_same_code_different_issuer(
        &self,
        asset_code: &str,
        asset_issuer: &str,
    ) -> Option<ImpersonationReport> {
        // Check if this issuer is canonical for this code
        if self
            .canonical_issuers
            .is_canonical_issuer(asset_code, asset_issuer)
        {
            return None;
        }

        // Get canonical issuers for this code
        let canonical_issuers = self.canonical_issuers.get_canonical_issuers(asset_code);

        if canonical_issuers.is_empty() {
            return None;
        }

        Some(ImpersonationReport {
            asset_code: asset_code.to_string(),
            asset_issuer: asset_issuer.to_string(),
            report_type: ImpersonationReportType::SameCodeDifferentIssuer,
            risk_level: RiskLevel::High,
            details: format!(
                "Issuer {} is not a canonical issuer for {}",
                asset_issuer, asset_code
            ),
            evidence: vec![format!(
                "Canonical issuers for {}: {:?}",
                asset_code, canonical_issuers
            )],
            canonical_issuers,
        })
    }

    /// Check for lookalike domain impersonation
    pub fn check_lookalike_domain(
        &self,
        domain1: &str,
        domain2: &str,
    ) -> Option<ImpersonationReport> {
        let normalized1 = HomoglyphDetector::normalize_domain(domain1);
        let normalized2 = HomoglyphDetector::normalize_domain(domain2);

        // Check for homoglyph similarity
        if self
            .homoglyph_detector
            .is_homoglyph_similar(&normalized1, &normalized2)
        {
            return Some(ImpersonationReport {
                asset_code: format!("{} vs {}", domain1, domain2),
                asset_issuer: "domain_check".to_string(),
                report_type: ImpersonationReportType::HomoglyphDomain,
                risk_level: RiskLevel::Critical,
                details: format!("Domains {} and {} are homoglyph-similar", domain1, domain2),
                evidence: vec![
                    format!("Normalized 1: {}", normalized1),
                    format!("Normalized 2: {}", normalized2),
                ],
                canonical_issuers: vec![domain1.to_string(), domain2.to_string()],
            });
        }

        // Check for edit distance similarity
        if self.edit_distance.is_similar(&normalized1, &normalized2) {
            let similarity = self.edit_distance.similarity(&normalized1, &normalized2);

            if (70..100).contains(&similarity) {
                return Some(ImpersonationReport {
                    asset_code: format!("{} vs {}", domain1, domain2),
                    asset_issuer: "domain_check".to_string(),
                    report_type: ImpersonationReportType::LookalikeDomain,
                    risk_level: if similarity >= 85 {
                        RiskLevel::High
                    } else {
                        RiskLevel::Medium
                    },
                    details: format!(
                        "Domains {} and {} have {}% similarity",
                        domain1, domain2, similarity
                    ),
                    evidence: vec![
                        format!("Normalized 1: {}", normalized1),
                        format!("Normalized 2: {}", normalized2),
                        format!(
                            "Edit distance: {}",
                            self.edit_distance.distance(&normalized1, &normalized2)
                        ),
                    ],
                    canonical_issuers: vec![domain1.to_string(), domain2.to_string()],
                });
            }
        }

        None
    }

    /// Full asset verification with impersonation checks
    pub async fn verify_with_impersonation_check(
        &self,
        asset_code: &str,
        asset_issuer: &str,
        home_domain: Option<&str>,
    ) -> VerificationWithImpersonationReport {
        let mut reports = Vec::new();

        // Check same-code different-issuer
        if let Some(report) = self.check_same_code_different_issuer(asset_code, asset_issuer) {
            reports.push(report);
        }

        // Compare the asset's home domain with the canonical issuers'
        // home domains (#2991). Canonical issuers themselves are skipped.
        if let Some(domain) = home_domain {
            if !self
                .canonical_issuers
                .is_canonical_issuer(asset_code, asset_issuer)
            {
                let mut canonical_domains = Vec::new();
                for issuer in self.canonical_issuers.get_canonical_issuers(asset_code) {
                    if let Some(d) = self.canonical_home_domain(&issuer).await {
                        if !canonical_domains.contains(&d) {
                            canonical_domains.push(d);
                        }
                    }
                }
                if let Some(report) =
                    self.check_home_domain(asset_code, asset_issuer, domain, &canonical_domains)
                {
                    reports.push(report);
                }
            }
        }

        // Determine overall risk level
        let risk_level = if reports.iter().any(|r| r.risk_level == RiskLevel::Critical) {
            RiskLevel::Critical
        } else if reports.iter().any(|r| r.risk_level == RiskLevel::High) {
            RiskLevel::High
        } else if reports.iter().any(|r| r.risk_level == RiskLevel::Medium) {
            RiskLevel::Medium
        } else {
            RiskLevel::Low
        };

        VerificationWithImpersonationReport {
            asset_code: asset_code.to_string(),
            asset_issuer: asset_issuer.to_string(),
            impersonation_reports: reports,
            overall_risk_level: risk_level,
        }
    }

    /// Add a known canonical issuer
    pub fn add_canonical_issuer(&mut self, asset_code: &str, issuer: &str) {
        self.canonical_issuers
            .add_canonical_issuer(asset_code, issuer);
    }

    /// Get the canonical issuers allowlist
    pub fn get_canonical_issuers(&self) -> &HashMap<String, Vec<String>> {
        &self.canonical_issuers.allowlists
    }
}

/// Verification result with impersonation reports
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationWithImpersonationReport {
    pub asset_code: String,
    pub asset_issuer: String,
    pub impersonation_reports: Vec<ImpersonationReport>,
    pub overall_risk_level: RiskLevel,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_edit_distance_basic() {
        let ed = EditDistance::new();
        assert_eq!(ed.distance("USDC", "USDC"), 0);
        assert_eq!(ed.distance("USDC", "USDc"), 1);
        assert_eq!(ed.distance("USDC", "USDE"), 1);
        assert_eq!(ed.distance("USDC", "XUSD"), 1);
        assert_eq!(ed.distance("USDC", "USDC1"), 1);
    }

    #[test]
    fn test_edit_distance_similarity() {
        let ed = EditDistance::new();
        assert_eq!(ed.similarity("USDC", "USDC"), 100);
        assert!(ed.similarity("USDC", "USDc") >= 90);
        assert!(ed.similarity("USDC", "USDE") >= 90);
        assert!(ed.similarity("USDC", "XUSD") >= 70);
    }

    #[test]
    fn test_homoglyph_detection() {
        let detector = HomoglyphDetector;
        assert!(detector.is_homoglyph_similar("usdc", "usdc"));
        assert!(detector.is_homoglyph_similar("u5dc", "usdc")); // 5=s
    }

    #[test]
    fn test_canonical_issuer_allowlist() {
        let mut allowlist = CanonicalIssuerAllowlist::new();

        // Add a custom canonical issuer
        allowlist.add_canonical_issuer("CUSTOM", "GTEST123");

        assert!(allowlist.is_canonical_issuer("CUSTOM", "GTEST123"));
        assert!(!allowlist.is_canonical_issuer("USDC", "GTEST123"));
        assert!(!allowlist.is_canonical_issuer("USDC", "GUNKNOWN"));
    }

    #[test]
    fn test_impersonation_detection() {
        let detector = AssetImpersonationDetector::new();

        // Test same-code different-issuer
        let report = detector.check_same_code_different_issuer("USDC", "GUNKNOWN");
        assert!(report.is_some());

        // Test homoglyph domain
        let report = detector.check_lookalike_domain("usdc.com", "u5dc.com");
        assert!(report.is_some());

        // Test similar domains
        let report = detector.check_lookalike_domain("circle.com", "circie.com");
        assert!(report.is_some());
    }

    #[test]
    fn test_risk_level_conversion() {
        assert_eq!(RiskLevel::Low.as_str(), "low");
        assert_eq!(RiskLevel::Medium.as_str(), "medium");
        assert_eq!(RiskLevel::High.as_str(), "high");
        assert_eq!(RiskLevel::Critical.as_str(), "critical");
    }

    const ISSUER_A: &str = "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN";
    const ISSUER_B: &str = "GBNZILSTVQZ4R7IKQDGHYGY2QXL5QOFJYQMXPKWRRM5PAV7Y4M67AQUA";

    #[test]
    fn test_allowlist_round_trip_is_identical() {
        let json = format!(
            r#"{{"version":1,"entries":[
                {{"code":"USDC","issuer":"{ISSUER_A}","home_domain":"centre.io","note":"Circle"}},
                {{"code":"AQUA","issuer":"{ISSUER_B}"}}
            ]}}"#
        );
        let mut first = CanonicalIssuerAllowlist::new();
        assert_eq!(first.load_from_str(&json), Ok(2));
        let exported = first.export_to_string().unwrap();

        let mut second = CanonicalIssuerAllowlist::new();
        second.load_from_str(&exported).unwrap();
        assert_eq!(second.export_to_string().unwrap(), exported);
        assert_eq!(first.entries(), second.entries());
        // Stable ordering: AQUA before USDC.
        assert_eq!(second.entries()[0].code, "AQUA");
        assert!(second.is_canonical_issuer("USDC", ISSUER_A));
    }

    #[test]
    fn test_allowlist_rejects_invalid_issuer() {
        let mut allowlist = CanonicalIssuerAllowlist::new();
        let err = allowlist
            .load_from_str(r#"{"version":1,"entries":[{"code":"USDC","issuer":"GNOTVALID"}]}"#)
            .unwrap_err();
        assert!(err.contains("not a valid Stellar G-address"), "{err}");
        assert!(allowlist.entries().is_empty());
    }

    #[test]
    fn test_allowlist_missing_file_is_graceful() {
        let mut allowlist = CanonicalIssuerAllowlist::new();
        assert_eq!(
            allowlist.load_from_path("/nonexistent/asset-allowlist.json"),
            Ok(0)
        );
    }

    #[tokio::test]
    async fn test_allowlist_config_file_round_trip() {
        let path = std::env::temp_dir().join(format!("allowlist-{}.json", uuid::Uuid::new_v4()));
        let path = path.to_str().unwrap();
        let mut allowlist = CanonicalIssuerAllowlist::new();
        allowlist.add_canonical_issuer("USDC", ISSUER_A);
        allowlist.export_to_config(path).await.unwrap();

        let mut loaded = CanonicalIssuerAllowlist::new();
        loaded.load_from_config(path).await.unwrap();
        assert_eq!(loaded.entries(), allowlist.entries());
        let _ = std::fs::remove_file(path);
    }
}
