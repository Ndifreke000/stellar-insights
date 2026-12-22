use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Key, Nonce,
};
use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as base64_standard, Engine as _};
use rand::Rng;

/// Encrypts plaintext using AES-256-GCM.
/// Returns a base64 encoded string containing the nonce and ciphertext separated by a colon `nonce:ciphertext`.
pub fn encrypt_data(plain_text: &str, key_hex: &str) -> Result<String> {
    if plain_text.is_empty() {
        return Ok(String::new());
    }

    let key_bytes = hex::decode(key_hex).map_err(|e| anyhow!("Invalid hex key: {e}"))?;

    if key_bytes.len() != 32 {
        return Err(anyhow!(
            "Encryption key must be exactly 32 bytes (64 hex characters)"
        ));
    }

    let key = Key::<Aes256Gcm>::try_from(key_bytes.as_slice())
        .map_err(|_| anyhow!("Encryption key must be exactly 32 bytes (64 hex characters)"))?;
    let cipher = Aes256Gcm::new(&key);

    // 96-bit nonce; unique per message. `AeadCore::generate_nonce` was removed
    // upstream, so the nonce is filled manually instead.
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from(nonce_bytes);

    let cipher_text = cipher
        .encrypt(&nonce, plain_text.as_bytes())
        .map_err(|e| anyhow!("Encryption failed: {e}"))?;

    let nonce_b64 = base64_standard.encode(nonce);
    let cipher_text_b64 = base64_standard.encode(cipher_text);

    Ok(format!("{nonce_b64}:{cipher_text_b64}"))
}

/// Decrypts a base64 encoded `nonce:ciphertext` string using AES-256-GCM.
pub fn decrypt_data(encrypted_data: &str, key_hex: &str) -> Result<String> {
    if encrypted_data.is_empty() {
        return Ok(String::new());
    }

    let parts: Vec<&str> = encrypted_data.split(':').collect();
    if parts.len() != 2 {
        // If the data is not in the correct format, we return as-is for backward compatibility
        // or fail. Secure approach is to fail.
        // But for a migration, maybe we just return the original if it isn't encrypted.
        // For security, if it's supposed to be encrypted, we fail.
        return Err(anyhow!(
            "Invalid encrypted data format. Expected nonce:ciphertext"
        ));
    }

    let key_bytes = hex::decode(key_hex).map_err(|e| anyhow!("Invalid hex key: {e}"))?;

    if key_bytes.len() != 32 {
        return Err(anyhow!(
            "Encryption key must be exactly 32 bytes (64 hex characters)"
        ));
    }

    let key = Key::<Aes256Gcm>::try_from(key_bytes.as_slice())
        .map_err(|_| anyhow!("Encryption key must be exactly 32 bytes (64 hex characters)"))?;
    let cipher = Aes256Gcm::new(&key);

    let nonce_bytes = base64_standard
        .decode(parts[0])
        .map_err(|e| anyhow!("Invalid nonce base64: {e}"))?;
    let cipher_text_bytes = base64_standard
        .decode(parts[1])
        .map_err(|e| anyhow!("Invalid ciphertext base64: {e}"))?;

    // The nonce comes from caller-supplied data; reject a wrong length
    // instead of panicking.
    let nonce = Nonce::try_from(nonce_bytes.as_slice()).map_err(|_| {
        anyhow!(
            "Invalid nonce length: expected 12 bytes, got {}",
            nonce_bytes.len()
        )
    })?;

    let plain_text_bytes = cipher
        .decrypt(&nonce, cipher_text_bytes.as_ref())
        .map_err(|e| anyhow!("Decryption failed: {e}"))?;

    String::from_utf8(plain_text_bytes).map_err(|e| anyhow!("Invalid UTF-8 in decrypted data: {e}"))
}

/// Compares two byte strings in time that depends only on their lengths,
/// not on where they first differ. Use this for secrets, MACs and tokens so
/// an attacker cannot recover them byte-by-byte through response timing.
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

/// Helper function to check if a string appears to be encrypted
#[must_use]
pub fn is_encrypted(data: &str) -> bool {
    data.contains(':') && data.split(':').count() == 2
}

#[path = "crypto/encryption.rs"]
pub mod encryption;

pub use encryption::{EncryptedData, EncryptionService};

/// High-level crypto service used by twofa and sensitive field storage
#[derive(Clone)]
pub struct CryptoService {
    service: std::sync::Arc<EncryptionService>,
}

impl CryptoService {
    pub fn new(key_hex: &str) -> Result<Self> {
        EncryptionService::new(key_hex)
            .map(|s| Self {
                service: std::sync::Arc::new(s),
            })
            .map_err(|e| anyhow!("{e}"))
    }

    pub fn new_for_tests() -> Self {
        let key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        Self::new(key).expect("valid test key")
    }

    /// Version tag written into every new ciphertext.
    pub fn key_version(&self) -> u32 {
        self.service.key_version()
    }

    /// Rebuild the service with a key ring: `version` becomes the primary key
    /// used for new writes, and each `(old_version, old_key_hex)` in
    /// `previous` stays available for decrypting data written before rotation.
    pub fn with_key_ring(
        primary_key_hex: &str,
        version: u32,
        previous: &[(u32, String)],
    ) -> Result<Self> {
        let mut service = EncryptionService::new_with_version(primary_key_hex, version)
            .map_err(|e| anyhow!("{e}"))?;
        for (old_version, old_key_hex) in previous {
            if *old_version == version {
                return Err(anyhow!(
                    "previous key version {old_version} collides with the primary key version"
                ));
            }
            service = service
                .with_previous_key(*old_version, old_key_hex)
                .map_err(|e| anyhow!("{e}"))?;
        }
        Ok(Self {
            service: std::sync::Arc::new(service),
        })
    }

    /// Parse `ENCRYPTION_KEY_PREVIOUS` (`version:hex,version:hex`).
    fn parse_previous_keys(raw: &str) -> Result<Vec<(u32, String)>> {
        raw.split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(|entry| -> Result<(u32, String)> {
                let (version, key_hex) = entry.split_once(':').ok_or_else(|| {
                    anyhow!("ENCRYPTION_KEY_PREVIOUS entries must be `version:hex`")
                })?;
                let version = version
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| anyhow!("ENCRYPTION_KEY_PREVIOUS has a non-numeric version"))?;
                Ok((version, key_hex.trim().to_string()))
            })
            .collect()
    }

    /// If `stored` was encrypted under a key other than the primary one,
    /// decrypt it and return a fresh ciphertext under the primary key.
    /// Returns `Ok(None)` when it is already current.
    pub fn rotate(&self, stored: &str) -> Result<Option<String>> {
        let data: EncryptedData = stored.parse().map_err(|e| anyhow!("{e}"))?;
        if data.key_version == self.key_version() {
            return Ok(None);
        }
        let plaintext = self.service.decrypt(&data).map_err(|e| anyhow!("{e}"))?;
        self.encrypt(&plaintext).map(Some)
    }

    /// Build the field-encryption service from the real `ENCRYPTION_KEY`
    /// (Vault or env var), refusing the well-known placeholder value the
    /// same way `AuthService::new` refuses a placeholder `JWT_SECRET`.
    ///
    /// This is the constructor production call sites must use.
    /// `api/v1/mod.rs` previously called `new_for_tests()` directly to
    /// build the `TwoFAService` that encrypts every user's TOTP secret --
    /// every deployment of this open-source repo was encrypting 2FA
    /// secrets with the same hardcoded key visible in source, regardless
    /// of any `ENCRYPTION_KEY` set in its environment.
    #[must_use]
    pub fn from_env() -> Self {
        let key = crate::vault::SecretsService::from_env()
            .map(|s| s.encryption_key)
            .unwrap_or_else(|_| {
                std::env::var("ENCRYPTION_KEY").expect(
                    "ENCRYPTION_KEY environment variable is required. Generate a random \
                     64-character hex string (32 bytes), e.g. `openssl rand -hex 32`.",
                )
            });

        assert!(
            key != "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "ENCRYPTION_KEY must not use the well-known placeholder/test value — \
             generate a real random key"
        );

        // Rotation config (see docs/architecture/key-rotation.md):
        //   ENCRYPTION_KEY_VERSION  version tag of the current ENCRYPTION_KEY (default 1)
        //   ENCRYPTION_KEY_PREVIOUS retired keys still needed for reads, `v:hex,v:hex`
        let version: u32 = std::env::var("ENCRYPTION_KEY_VERSION")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(|v| {
                v.trim()
                    .parse::<u32>()
                    .unwrap_or_else(|_| panic!("ENCRYPTION_KEY_VERSION must be a positive integer"))
            })
            .unwrap_or(1);
        let previous = std::env::var("ENCRYPTION_KEY_PREVIOUS")
            .ok()
            .map(|raw| {
                Self::parse_previous_keys(&raw)
                    .unwrap_or_else(|e| panic!("Invalid ENCRYPTION_KEY_PREVIOUS: {e}"))
            })
            .unwrap_or_default();

        Self::with_key_ring(&key, version, &previous)
            .unwrap_or_else(|e| panic!("Invalid ENCRYPTION_KEY: {e}"))
    }

    pub fn encrypt(&self, plaintext: &str) -> Result<String> {
        self.service
            .encrypt(plaintext)
            .map(|d| d.to_string())
            .map_err(|e| anyhow!("{e}"))
    }

    pub fn decrypt(&self, encrypted_str: &str) -> Result<String> {
        let data: EncryptedData = encrypted_str.parse().map_err(|e| anyhow!("{e}"))?;
        self.service.decrypt(&data).map_err(|e| anyhow!("{e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_matches_equality() {
        assert!(constant_time_eq(b"sha256=abc", b"sha256=abc"));
        assert!(!constant_time_eq(b"sha256=abc", b"sha256=abd"));
        assert!(!constant_time_eq(b"sha256=abc", b"sha256=ab"));
        assert!(constant_time_eq(b"", b""));
    }

    fn generate_test_key() -> String {
        let mut key = [0u8; 32];
        rand::rng().fill_bytes(&mut key);
        hex::encode(key)
    }

    #[test]
    fn test_encryption_decryption() {
        let key = generate_test_key();
        let plain_text = "super_secret_token_123!@#";

        let encrypted = encrypt_data(plain_text, &key).unwrap();
        assert_ne!(plain_text, encrypted);
        assert!(encrypted.contains(':'));
        assert!(is_encrypted(&encrypted));

        let decrypted = decrypt_data(&encrypted, &key).unwrap();
        assert_eq!(plain_text, decrypted);
    }

    #[test]
    fn test_decryption_wrong_key() {
        let key1 = generate_test_key();
        let key2 = generate_test_key();

        let encrypted = encrypt_data("test data", &key1).unwrap();

        let result = decrypt_data(&encrypted, &key2);
        assert!(result.is_err());
    }

    #[test]
    fn test_empty_string() {
        let key = generate_test_key();
        let encrypted = encrypt_data("", &key).unwrap();
        assert_eq!(encrypted, "");

        let decrypted = decrypt_data("", &key).unwrap();
        assert_eq!(decrypted, "");
    }
}
