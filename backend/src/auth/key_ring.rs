//! JWT signing key ring with key rotation support.
//!
//! The ring holds one active key, used to sign every new token, plus any
//! number of retired keys. A retired key keeps verifying tokens until its
//! `retire_at` instant, after which it is dropped from both verification and
//! the JWKS document. Tokens carry the signing key's `kid` in their header so
//! verification picks the right key without trying every key in the ring.
//!
//! Configuration (environment):
//! - `JWT_SECRET`: secret of the active key (existing variable).
//! - `JWT_ACTIVE_KID`: identifier of the active key (default `default`).
//! - `JWT_RETIRED_KEYS`: optional JSON array of
//!   `{"kid": "...", "secret": "...", "retire_at": "<RFC 3339>"}` objects.

use anyhow::{anyhow, ensure, Result};
use chrono::{DateTime, Utc};
use jsonwebtoken::{decode, decode_header, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

/// Default `kid` for the active key when `JWT_ACTIVE_KID` is unset.
pub const DEFAULT_KID: &str = "default";
/// Environment variable naming the active key's `kid`.
pub const ACTIVE_KID_ENV: &str = "JWT_ACTIVE_KID";
/// Environment variable holding the JSON array of retired keys.
pub const RETIRED_KEYS_ENV: &str = "JWT_RETIRED_KEYS";

const MIN_SECRET_LEN: usize = 32;

/// One HMAC signing key. The secret is never printed by `Debug`.
#[derive(Clone)]
pub struct SigningKey {
    kid: String,
    secret: String,
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningKey")
            .field("kid", &self.kid)
            .field("secret", &"<redacted>")
            .finish()
    }
}

impl SigningKey {
    fn new(kid: &str, secret: &str) -> Result<Self> {
        ensure!(!kid.trim().is_empty(), "JWT key id must not be empty");
        ensure!(
            secret.len() >= MIN_SECRET_LEN,
            "JWT key '{kid}' must be at least {MIN_SECRET_LEN} characters"
        );
        ensure!(
            !secret.starts_with("CHANGE_ME"),
            "JWT key '{kid}' must not use a placeholder value"
        );
        Ok(Self {
            kid: kid.to_string(),
            secret: secret.to_string(),
        })
    }

    #[must_use]
    pub fn kid(&self) -> &str {
        &self.kid
    }
}

#[derive(Clone, Debug)]
struct RetiredKey {
    key: SigningKey,
    retire_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
struct RetiredKeyConfig {
    kid: String,
    secret: String,
    retire_at: DateTime<Utc>,
}

/// Active signing key plus retired keys that still verify tokens.
#[derive(Clone, Debug)]
pub struct KeyRing {
    active: SigningKey,
    retired: Vec<RetiredKey>,
}

impl KeyRing {
    /// Ring with a single active key and no retired keys.
    pub fn new(active_kid: &str, active_secret: &str) -> Result<Self> {
        Ok(Self {
            active: SigningKey::new(active_kid, active_secret)?,
            retired: Vec::new(),
        })
    }

    /// Builds the ring from `JWT_ACTIVE_KID` and `JWT_RETIRED_KEYS`, using
    /// `active_secret` (the `JWT_SECRET` value) as the active key material.
    pub fn from_env(active_secret: &str) -> Result<Self> {
        let active_kid = std::env::var(ACTIVE_KID_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_KID.to_string());
        let mut ring = Self::new(&active_kid, active_secret)?;

        if let Ok(raw) = std::env::var(RETIRED_KEYS_ENV) {
            if !raw.trim().is_empty() {
                let configs: Vec<RetiredKeyConfig> = serde_json::from_str(&raw)
                    .map_err(|e| anyhow!("{RETIRED_KEYS_ENV} is not valid JSON: {e}"))?;
                for config in configs {
                    ring = ring.with_retired(&config.kid, &config.secret, config.retire_at)?;
                }
            }
        }
        Ok(ring)
    }

    /// Adds a retired key that verifies tokens until `retire_at`.
    pub fn with_retired(
        mut self,
        kid: &str,
        secret: &str,
        retire_at: DateTime<Utc>,
    ) -> Result<Self> {
        let key = SigningKey::new(kid, secret)?;
        ensure!(
            kid != self.active.kid && self.retired.iter().all(|r| r.key.kid != kid),
            "JWT key id '{kid}' is already in use"
        );
        self.retired.push(RetiredKey { key, retire_at });
        Ok(self)
    }

    /// The key used to sign new tokens.
    #[must_use]
    pub const fn active(&self) -> &SigningKey {
        &self.active
    }

    /// Key that may verify a token with the given `kid` at time `now`.
    /// A token without a `kid` is checked against the active key, which keeps
    /// tokens issued before `kid` headers existed working.
    #[must_use]
    pub fn verification_key(&self, kid: Option<&str>, now: DateTime<Utc>) -> Option<&SigningKey> {
        match kid {
            None => Some(&self.active),
            Some(kid) if kid == self.active.kid => Some(&self.active),
            Some(kid) => self
                .retired
                .iter()
                .find(|r| r.key.kid == kid && now < r.retire_at)
                .map(|r| &r.key),
        }
    }

    /// Signs `claims` with the active key and sets the `kid` header.
    pub fn encode<T: Serialize>(&self, claims: &T) -> Result<String> {
        let header = Header {
            kid: Some(self.active.kid.clone()),
            ..Header::default()
        };
        let key = EncodingKey::from_secret(self.active.secret.as_bytes())
            .map_err(|e| anyhow!("Invalid JWT secret: {e}"))?;
        encode(&header, claims, &key).map_err(|e| anyhow!("Failed to sign token: {e}"))
    }

    /// Verifies `token` with the key named by its `kid` header, as it stands
    /// at `now`. Unknown or retired-and-expired keys are rejected.
    pub fn decode<T: DeserializeOwned>(&self, token: &str, now: DateTime<Utc>) -> Result<T> {
        let header = decode_header(token).map_err(|e| anyhow!("Invalid token: {e}"))?;
        let key = self
            .verification_key(header.kid.as_deref(), now)
            .ok_or_else(|| anyhow!("Invalid token: unknown signing key"))?;
        let decoding_key = DecodingKey::from_secret(key.secret.as_bytes())
            .map_err(|e| anyhow!("Invalid JWT secret: {e}"))?;
        decode::<T>(token, &decoding_key, &Validation::default())
            .map(|data| data.claims)
            .map_err(|e| anyhow!("Invalid token: {e}"))
    }

    /// JWKS document listing the active key and retired keys that have not
    /// yet reached their retirement time. HMAC key bytes are never included:
    /// only `kid`, `kty`, `alg` and `use` are published, so clients can see
    /// which key ids are current without learning the signing secret.
    #[must_use]
    pub fn jwks(&self, now: DateTime<Utc>) -> Value {
        let mut keys = vec![jwk(&self.active.kid)];
        keys.extend(
            self.retired
                .iter()
                .filter(|r| now < r.retire_at)
                .map(|r| jwk(&r.key.kid)),
        );
        json!({ "keys": keys })
    }
}

fn jwk(kid: &str) -> Value {
    json!({
        "kty": "oct",
        "use": "sig",
        "alg": "HS256",
        "kid": kid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    const SECRET_OLD: &str = "old-secret-0123456789abcdefghijklmnop";
    const SECRET_NEW: &str = "new-secret-0123456789abcdefghijklmnop";

    #[derive(Debug, Serialize, Deserialize)]
    struct TestClaims {
        sub: String,
        exp: i64,
    }

    fn claims() -> TestClaims {
        TestClaims {
            sub: "user-1".into(),
            exp: (Utc::now() + Duration::hours(1)).timestamp(),
        }
    }

    fn rotated_ring(retire_at: DateTime<Utc>) -> KeyRing {
        KeyRing::new("new", SECRET_NEW)
            .unwrap()
            .with_retired("old", SECRET_OLD, retire_at)
            .unwrap()
    }

    #[test]
    fn issued_token_carries_active_kid() {
        let ring = KeyRing::new("new", SECRET_NEW).unwrap();
        let token = ring.encode(&claims()).unwrap();
        let header = decode_header(&token).unwrap();
        assert_eq!(header.kid.as_deref(), Some("new"));
    }

    #[test]
    fn old_key_token_valid_until_retirement_then_rejected() {
        let retire_at = Utc::now() + Duration::minutes(30);
        let old_ring = KeyRing::new("old", SECRET_OLD).unwrap();
        let token = old_ring.encode(&claims()).unwrap();

        let ring = rotated_ring(retire_at);
        // Before retirement: signed by the retired key, still accepted.
        let before = retire_at - Duration::minutes(1);
        assert!(ring.decode::<TestClaims>(&token, before).is_ok());
        // After retirement: key removed, token rejected.
        let after = retire_at + Duration::seconds(1);
        assert!(ring.decode::<TestClaims>(&token, after).is_err());
    }

    #[test]
    fn token_with_unknown_kid_is_rejected() {
        let other = KeyRing::new("invented", SECRET_OLD).unwrap();
        let token = other.encode(&claims()).unwrap();
        let ring = rotated_ring(Utc::now() + Duration::hours(1));
        assert!(ring.decode::<TestClaims>(&token, Utc::now()).is_err());
    }

    #[test]
    fn token_signed_with_wrong_secret_for_kid_is_rejected() {
        // Claims a known kid but is signed with a different secret.
        let forged = KeyRing::new("new", SECRET_OLD).unwrap();
        let token = forged.encode(&claims()).unwrap();
        let ring = KeyRing::new("new", SECRET_NEW).unwrap();
        assert!(ring.decode::<TestClaims>(&token, Utc::now()).is_err());
    }

    #[test]
    fn kidless_token_verifies_against_active_key() {
        let header = Header::default();
        let token = encode(
            &header,
            &claims(),
            &EncodingKey::from_secret(SECRET_NEW.as_bytes()).unwrap(),
        )
        .unwrap();
        let ring = KeyRing::new("new", SECRET_NEW).unwrap();
        assert!(ring.decode::<TestClaims>(&token, Utc::now()).is_ok());
    }

    #[test]
    fn jwks_lists_active_and_unretired_keys_without_secrets() {
        let retire_at = Utc::now() + Duration::minutes(30);
        let ring = rotated_ring(retire_at);

        let before = ring.jwks(retire_at - Duration::minutes(1));
        let kids: Vec<&str> = before["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["kid"].as_str().unwrap())
            .collect();
        assert_eq!(kids, vec!["new", "old"]);

        let serialized = before.to_string();
        assert!(!serialized.contains(SECRET_OLD));
        assert!(!serialized.contains(SECRET_NEW));
        assert!(!serialized.contains("\"k\""));

        let after = ring.jwks(retire_at + Duration::seconds(1));
        assert_eq!(after["keys"].as_array().unwrap().len(), 1);
        assert_eq!(after["keys"][0]["kid"], "new");
    }

    #[test]
    fn rejects_duplicate_kid_and_short_secret() {
        let ring = KeyRing::new("new", SECRET_NEW).unwrap();
        assert!(ring
            .clone()
            .with_retired("new", SECRET_OLD, Utc::now())
            .is_err());
        assert!(KeyRing::new("new", "too-short").is_err());
        assert!(KeyRing::new("", SECRET_NEW).is_err());
    }

    #[test]
    fn debug_output_redacts_secret() {
        let ring = KeyRing::new("new", SECRET_NEW).unwrap();
        let debug = format!("{ring:?}");
        assert!(!debug.contains(SECRET_NEW));
    }
}
