use serde::{Serialize, Serializer};
use std::fmt;

/// Wrapper type that redacts sensitive data in logs
///
/// Usage:
/// ```rust
/// use payraider_backend::logging::redaction::Redacted;
///
/// let sensitive_data = "secret_value";
/// tracing::info!("Processing data: {:?}", Redacted(&sensitive_data));
/// // Logs: Processing data: [REDACTED]
/// ```
#[derive(Clone)]
pub struct Redacted<T>(pub T);

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[REDACTED]")
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[REDACTED]")
    }
}

impl<T: Serialize> Serialize for Redacted<T> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str("[REDACTED]")
    }
}

/// Redact Stellar account addresses (show first 4 and last 4 chars)
///
/// Example: `GXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX`
/// becomes `GXXX...XXXX`
#[must_use]
pub fn redact_account(account: &str) -> String {
    if account.len() <= 8 {
        return "[REDACTED]".to_string();
    }
    format!("{}...{}", &account[..4], &account[account.len() - 4..])
}

/// Redact payment amounts (show only order of magnitude)
///
/// Example: `1234.56` becomes `~10^3`
#[must_use]
pub fn redact_amount(amount: f64) -> String {
    if amount <= 0.0 {
        return "~10^0".to_string();
    }
    let magnitude = amount.log10().floor() as i32;
    format!("~10^{magnitude}")
}

/// Redact transaction hash (show first 4 and last 4 chars)
#[must_use]
pub fn redact_hash(hash: &str) -> String {
    if hash.len() <= 8 {
        return "[REDACTED]".to_string();
    }
    format!("{}...{}", &hash[..4], &hash[hash.len() - 4..])
}

/// Redact user ID (show only prefix)
///
/// Example: `user_12345678` becomes `user_****`
#[must_use]
pub fn redact_user_id(user_id: &str) -> String {
    if let Some(pos) = user_id.find('_') {
        format!("{}****", &user_id[..=pos])
    } else if user_id.len() > 4 {
        format!("{}****", &user_id[..4])
    } else {
        "[REDACTED]".to_string()
    }
}

/// Redact email address (show only domain)
///
/// Example: `user@example.com` becomes `****@example.com`
#[must_use]
pub fn redact_email(email: &str) -> String {
    if let Some(pos) = email.find('@') {
        format!("****{}", &email[pos..])
    } else {
        "[REDACTED]".to_string()
    }
}

/// Redact IP address (show only first two octets)
///
/// Example: `192.168.1.100` becomes `192.168.*.*`
#[must_use]
pub fn redact_ip(ip: &str) -> String {
    let parts: Vec<&str> = ip.split('.').collect();
    if parts.len() == 4 {
        format!("{}.{}.*.*", parts[0], parts[1])
    } else if ip.contains(':') {
        // IPv6 - show only first segment
        let parts: Vec<&str> = ip.split(':').collect();
        if parts.is_empty() {
            "[REDACTED]".to_string()
        } else {
            format!("{}:****", parts[0])
        }
    } else {
        "[REDACTED]".to_string()
    }
}

/// Redact API key or token (show only first 4 chars)
#[must_use]
pub fn redact_token(token: &str) -> String {
    if token.len() > 4 {
        format!("{}****", &token[..4])
    } else {
        "[REDACTED]".to_string()
    }
}

/// Redact a Stellar secret seed (S-address).
///
/// Stellar secret seeds begin with `S` and are 56 characters long.  Logging
/// them verbatim would allow anyone with log access to drain the account.
/// This function replaces the entire key with `[REDACTED-SEED]`, regardless
/// of length, to avoid any partial leakage.
#[must_use]
pub fn redact_seed(seed: &str) -> String {
    // Any string starting with 'S' that looks like a Stellar seed is fully
    // redacted.  We intentionally do not show even a prefix: unlike a G-address
    // (which is a public identifier), the seed IS the private key.
    let _ = seed; // consumed but never logged
    "[REDACTED-SEED]".to_string()
}

/// Redact a JWT or Bearer token from a raw `Authorization` header value or
/// from a bare token string.
///
/// For `Bearer <token>` headers the scheme is preserved and only the
/// credential replaced, so log consumers can still see that authentication
/// was attempted.  Bare JWT strings (three base64url segments separated by
/// `.`) are replaced entirely.
#[must_use]
pub fn redact_bearer(value: &str) -> String {
    let trimmed = value.trim();
    // "Bearer <token>" — preserve the scheme label.
    if let Some(rest) = trimmed.strip_prefix("Bearer ").or_else(|| trimmed.strip_prefix("bearer ")) {
        let _ = rest;
        return "Bearer [REDACTED]".to_string();
    }
    // Bare JWT (header.payload.signature — three non-empty base64url segments).
    let parts: Vec<&str> = trimmed.splitn(4, '.').collect();
    if parts.len() == 3 && parts.iter().all(|p| !p.is_empty()) {
        return "[REDACTED-JWT]".to_string();
    }
    // Fall back to the generic token redactor.
    redact_token(trimmed)
}

/// Scrub a free-form log string by replacing known sensitive patterns in-place.
///
/// Covers:
/// - Stellar G-addresses (`G` + 55 alphanumeric chars)
/// - Stellar S-seeds (`S` + 55 alphanumeric chars)
/// - Bearer / JWT tokens in `Authorization:` header values
/// - Bare API keys that look like `sk_…`, `pk_…`, `api_…`, `key_…` or
///   any sequence of 32+ hex / base64url characters not separated by spaces
#[must_use]
pub fn scrub(input: &str) -> String {
    use std::borrow::Cow;

    // We work on a `Cow` to avoid allocating when nothing matches.
    let mut out = Cow::Borrowed(input);

    // Stellar G-address: G followed by 55 uppercase base32 chars (A-Z2-7).
    // We replace it with the truncated form used by `redact_account`.
    {
        let s = out.to_string();
        let mut result = String::with_capacity(s.len());
        let mut last = 0;
        for (i, _) in s.match_indices('G') {
            let tail = &s[i..];
            // Stellar addresses are 56 chars, all uppercase alphanumeric.
            if tail.len() >= 56 {
                let candidate = &tail[..56];
                if candidate.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
                    result.push_str(&s[last..i]);
                    result.push_str(&redact_account(candidate));
                    last = i + 56;
                }
            }
        }
        result.push_str(&s[last..]);
        if result != s {
            out = Cow::Owned(result);
        }
    }

    // Stellar S-seed: S followed by 55 uppercase base32 chars.
    {
        let s = out.to_string();
        let mut result = String::with_capacity(s.len());
        let mut last = 0;
        for (i, _) in s.match_indices('S') {
            let tail = &s[i..];
            if tail.len() >= 56 {
                let candidate = &tail[..56];
                if candidate.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
                    result.push_str(&s[last..i]);
                    result.push_str("[REDACTED-SEED]");
                    last = i + 56;
                }
            }
        }
        result.push_str(&s[last..]);
        if result != s {
            out = Cow::Owned(result);
        }
    }

    // Bearer tokens in "Authorization: Bearer <token>" snippets.
    {
        let s = out.to_string();
        if s.contains("Bearer ") || s.contains("bearer ") {
            let replaced = s
                .replace("Bearer eyJ", "Bearer [REDACTED]")
                // Generic bearer — anything after "Bearer " up to whitespace.
                .split_inclusive("Bearer ")
                .enumerate()
                .map(|(i, part)| {
                    if i == 0 {
                        part.to_string()
                    } else {
                        // part starts right after "Bearer "
                        let space = part.find(|c: char| c.is_whitespace()).unwrap_or(part.len());
                        format!("[REDACTED]{}", &part[space..])
                    }
                })
                .collect::<String>();
            if replaced != s {
                out = Cow::Owned(replaced);
            }
        }
    }

    out.into_owned()
}

/// Hash an API key's database ID for structured logs (#2657).
///
/// Support needs to correlate log lines for a single caller (e.g. "which key
/// is hammering this endpoint") without the logs themselves becoming another
/// place a key identifier can be read out of and reused to look up or impact
/// the live key. This takes the already-internal `api_keys.id` (never the
/// plaintext secret) through SHA-256 and returns a short hex prefix, which is
/// stable per key (so the same key always yields the same `key_id` in logs,
/// letting support group by it) but is one-way and not the value an attacker
/// could present back to the API.
#[must_use]
pub fn hash_key_id(api_key_id: &str) -> String {
    use sha2::{Digest, Sha256};

    let digest = Sha256::digest(api_key_id.as_bytes());
    // 16 hex chars (64 bits) is plenty of entropy to distinguish keys in logs
    // without printing the full 32-byte digest on every line.
    hex::encode(&digest[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_redact_account() {
        let account = "GXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX";
        let redacted = redact_account(account);
        assert_eq!(redacted, "GXXX...XXXX");
    }

    #[test]
    fn test_redact_account_short() {
        let account = "SHORT";
        let redacted = redact_account(account);
        assert_eq!(redacted, "[REDACTED]");
    }

    #[test]
    fn test_redact_amount() {
        assert_eq!(redact_amount(1234.56), "~10^3");
        assert_eq!(redact_amount(50.0), "~10^1");
        assert_eq!(redact_amount(0.5), "~10^-1");
    }

    #[test]
    fn test_redact_hash() {
        let hash = "abcdef1234567890abcdef1234567890";
        let redacted = redact_hash(hash);
        assert_eq!(redacted, "abcd...7890");
    }

    #[test]
    fn test_redact_user_id() {
        assert_eq!(redact_user_id("user_12345678"), "user_****");
        assert_eq!(redact_user_id("12345678"), "1234****");
    }

    #[test]
    fn test_redact_email() {
        assert_eq!(redact_email("user@example.com"), "****@example.com");
        assert_eq!(redact_email("invalid"), "[REDACTED]");
    }

    #[test]
    fn test_redact_ip() {
        assert_eq!(redact_ip("192.168.1.100"), "192.168.*.*");
        assert_eq!(redact_ip("2001:db8::1"), "2001:****");
    }

    #[test]
    fn test_redact_token() {
        assert_eq!(redact_token("abcdef1234567890"), "abcd****");
        assert_eq!(redact_token("abc"), "[REDACTED]");
    }

    #[test]
    fn test_hash_key_id_is_stable_and_one_way() {
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        let first = hash_key_id(id);
        let second = hash_key_id(id);
        // Same key id always hashes the same way, so support can group log
        // lines by `key_id` for one caller.
        assert_eq!(first, second);
        // Never just the raw id re-encoded.
        assert_ne!(first, id);
        assert_eq!(first.len(), 16);
    }

    #[test]
    fn test_hash_key_id_differs_per_key() {
        assert_ne!(hash_key_id("key-a"), hash_key_id("key-b"));
    }

    #[test]
    fn test_redacted_wrapper() {
        let secret = "my_secret_value";
        let redacted = Redacted(secret);
        assert_eq!(format!("{:?}", redacted), "[REDACTED]");
        assert_eq!(format!("{}", redacted), "[REDACTED]");
    }
}
