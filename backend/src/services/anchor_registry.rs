//! Curated anchor registry (#2989).
//!
//! A verified anchor directory is one of the strongest signals against
//! asset impersonation. The registry is a list of `{code, issuer,
//! home_domain}` entries:
//!
//! - a curated copy is compiled in from `anchor_registry.json` so the check
//!   works offline and on first boot;
//! - when `ANCHOR_REGISTRY_URL` is set, the same JSON schema is fetched from
//!   that URL and refreshed every `ANCHOR_REGISTRY_REFRESH_SECS` (default
//!   6h). A failed refresh keeps serving the last good copy.
//!
//! The age of the cached copy is reported by the `/health` endpoint.

use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

const BUILTIN_REGISTRY: &str = include_str!("anchor_registry.json");
const DEFAULT_REFRESH_SECS: u64 = 6 * 60 * 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnchorRegistryEntry {
    pub code: String,
    pub issuer: String,
    /// When set, the issuer account's `home_domain` must match too.
    #[serde(default)]
    pub home_domain: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RegistryFile {
    anchors: Vec<AnchorRegistryEntry>,
}

/// One loaded copy of the registry.
#[derive(Debug, Clone)]
pub struct AnchorRegistry {
    entries: Vec<AnchorRegistryEntry>,
    loaded_at: DateTime<Utc>,
    source: String,
}

fn normalize_domain(d: &str) -> String {
    d.trim().trim_end_matches('.').to_ascii_lowercase()
}

impl AnchorRegistry {
    /// Parse and validate a registry document.
    pub fn from_json(json: &str, source: &str) -> Result<Self> {
        let file: RegistryFile =
            serde_json::from_str(json).context("anchor registry is not valid JSON")?;
        for entry in &file.anchors {
            if entry.code.is_empty() || entry.code.len() > 12 {
                bail!("anchor registry: invalid asset code {:?}", entry.code);
            }
            if stellar_strkey::ed25519::PublicKey::from_string(&entry.issuer).is_err() {
                bail!(
                    "anchor registry: invalid issuer {:?} for {}",
                    entry.issuer,
                    entry.code
                );
            }
        }
        Ok(Self {
            entries: file.anchors,
            loaded_at: Utc::now(),
            source: source.to_string(),
        })
    }

    /// The curated copy compiled into the binary.
    pub fn builtin() -> Self {
        Self::from_json(BUILTIN_REGISTRY, "builtin")
            .expect("builtin anchor_registry.json must be valid")
    }

    /// True when `code`+`issuer` is a registered anchor asset and, if the
    /// entry pins a home domain, `home_domain` matches it.
    pub fn is_verified(&self, code: &str, issuer: &str, home_domain: Option<&str>) -> bool {
        self.entries.iter().any(|e| {
            e.code == code
                && e.issuer == issuer
                && match (&e.home_domain, home_domain) {
                    (None, _) => true,
                    (Some(expected), Some(actual)) => {
                        normalize_domain(expected) == normalize_domain(actual)
                    }
                    (Some(_), None) => false,
                }
        })
    }

    /// True when `code`+`issuer` has a registry entry (home domain ignored).
    pub fn lists(&self, code: &str, issuer: &str) -> bool {
        self.entries
            .iter()
            .any(|e| e.code == code && e.issuer == issuer)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn loaded_at(&self) -> DateTime<Utc> {
        self.loaded_at
    }

    pub fn age_seconds(&self) -> u64 {
        (Utc::now() - self.loaded_at).num_seconds().max(0) as u64
    }
}

/// Thread-safe cache holding the last good registry copy.
#[derive(Debug)]
pub struct RegistryCache {
    current: RwLock<Arc<AnchorRegistry>>,
}

impl RegistryCache {
    pub fn new(initial: AnchorRegistry) -> Self {
        Self {
            current: RwLock::new(Arc::new(initial)),
        }
    }

    pub fn current(&self) -> Arc<AnchorRegistry> {
        self.current
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Apply the outcome of a fetch. On failure (network or validation),
    /// the cached copy is kept and `false` is returned.
    pub fn apply_fetch(&self, fetched: Result<String>, source: &str) -> bool {
        match fetched.and_then(|body| AnchorRegistry::from_json(&body, source)) {
            Ok(registry) => {
                info!(
                    entries = registry.len(),
                    source, "anchor registry refreshed"
                );
                *self
                    .current
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(registry);
                true
            }
            Err(e) => {
                let cached = self.current();
                warn!(
                    error = %e,
                    cached_source = cached.source(),
                    cached_age_secs = cached.age_seconds(),
                    "anchor registry refresh failed; using cached copy"
                );
                false
            }
        }
    }
}

fn global() -> &'static RegistryCache {
    static CACHE: OnceLock<RegistryCache> = OnceLock::new();
    CACHE.get_or_init(|| RegistryCache::new(AnchorRegistry::builtin()))
}

/// Current registry copy.
pub fn current() -> Arc<AnchorRegistry> {
    global().current()
}

fn refresh_interval() -> Duration {
    Duration::from_secs(
        std::env::var("ANCHOR_REGISTRY_REFRESH_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_REFRESH_SECS),
    )
}

/// Refresh from `ANCHOR_REGISTRY_URL` when configured and the cached copy is
/// older than the refresh interval. Never fails: errors keep the cache.
pub async fn refresh_if_stale(client: &reqwest::Client) {
    let Ok(url) = std::env::var("ANCHOR_REGISTRY_URL") else {
        return;
    };
    let cached = current();
    if cached.source() == url && cached.age_seconds() < refresh_interval().as_secs() {
        return;
    }
    let fetched = async {
        let resp = client
            .get(&url)
            .send()
            .await
            .context("anchor registry request failed")?
            .error_for_status()
            .context("anchor registry returned an error status")?;
        resp.text().await.context("anchor registry body unreadable")
    }
    .await;
    global().apply_fetch(fetched, &url);
}

#[cfg(test)]
mod tests {
    use super::*;

    const USDC: &str = "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN";
    const OTHER: &str = "GBNZILSTVQZ4R7IKQDGHYGY2QXL5QOFJYQMXPKWRRM5PAV7Y4M67AQUA";

    #[test]
    fn builtin_registry_is_valid() {
        assert!(!AnchorRegistry::builtin().is_empty());
    }

    #[test]
    fn known_anchor_asset_is_verified() {
        let r = AnchorRegistry::builtin();
        assert!(r.is_verified("USDC", USDC, Some("centre.io")));
        assert!(r.is_verified("USDC", USDC, Some("Centre.IO.")));
    }

    #[test]
    fn same_code_different_issuer_is_not_verified() {
        let r = AnchorRegistry::builtin();
        assert!(!r.is_verified("USDC", OTHER, Some("centre.io")));
    }

    #[test]
    fn home_domain_mismatch_is_not_verified() {
        let r = AnchorRegistry::builtin();
        assert!(!r.is_verified("USDC", USDC, Some("centre-io.com")));
        assert!(!r.is_verified("USDC", USDC, None));
    }

    #[test]
    fn invalid_issuer_rejected() {
        let json = r#"{"anchors":[{"code":"USDC","issuer":"GBAD"}]}"#;
        assert!(AnchorRegistry::from_json(json, "t").is_err());
    }

    #[test]
    fn fetch_failure_falls_back_to_cached_copy() {
        let cache = RegistryCache::new(AnchorRegistry::builtin());
        assert!(!cache.apply_fetch(Err(anyhow::anyhow!("timeout")), "https://x"));
        assert_eq!(cache.current().source(), "builtin");
        assert!(!cache.apply_fetch(Ok("not json".into()), "https://x"));
        assert!(cache.current().is_verified("USDC", USDC, Some("centre.io")));

        let fresh = format!(r#"{{"anchors":[{{"code":"ABC","issuer":"{OTHER}"}}]}}"#);
        assert!(cache.apply_fetch(Ok(fresh), "https://x"));
        assert_eq!(cache.current().source(), "https://x");
        assert!(cache.current().is_verified("ABC", OTHER, None));
    }
}
