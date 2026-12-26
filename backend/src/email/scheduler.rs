/// # Email Digest Scheduler
///
/// Drives weekly (Monday 09:00 UTC) and monthly (1st of month 09:00 UTC) digest emails.
///
/// ## SMTP provider
/// Production SMTP settings are controlled by the following environment variables
/// (see `backend/.env.example`):
///
/// | Variable | Default | Notes |
/// |---|---|---|
/// | `SMTP_HOST` | — | Relay hostname, e.g. `smtp.sendgrid.net` |
/// | `SMTP_PORT` | 587 | Submission port (STARTTLS) |
/// | `SMTP_USER` | — | SMTP username / API-key identity |
/// | `SMTP_PASS` | — | SMTP password / API key |
///
/// For CI/integration testing a local [Mailhog](https://github.com/mailhog/MailHog) or
/// [Mailpit](https://github.com/axllent/mailpit) SMTP stub (port 1025, no auth) is the
/// recommended approach.  See `backend/docs/services/smtp-integration-testing.md` for the full setup.
///
/// ## Idempotency
/// Each scheduled send is keyed by `(recipient, template, period)` where `period` is the
/// digest window (e.g. `Weekly:2024-W23`, `Monthly:2024-06`).  Keys are recorded in the
/// cache before the SMTP call so a process restart within the same window does not
/// double-send.  Failed sends release their key so the next tick can retry.
///
/// ## Unsubscribe
/// Every digest carries a `List-Unsubscribe` header pointing at the unsubscribe endpoint
/// (`/api/v1/email/unsubscribe?token=...`).  Tokens are HMAC-signed with `UNSUBSCRIBE_SECRET`
/// (falling back to `SMTP_PASS`) and verified by `verify_unsubscribe_token`.
///
/// ## Failure handling
/// A send failure for any individual recipient is **logged as an error** (via
/// `tracing::error!`) and **skipped** — the scheduler continues to the next recipient
/// rather than aborting the whole digest run.  Failed sends are **not retried**
/// automatically; the next scheduled digest (weekly or monthly) constitutes the
/// natural retry.
///
/// If you need guaranteed delivery, wire up a persistent job queue (e.g. a
/// `scheduled_emails` DB table polled by a separate worker) and push unsent digests
/// there on failure instead of silently dropping them.
use chrono::{Datelike, Timelike, Utc};
use std::sync::Arc;
use tokio::time::{interval, Duration};

#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cache::CacheManager;
use crate::email::report::{generate_html_report, AnchorSummary, CorridorSummary, DigestReport};
use crate::email::service::EmailService;
use crate::rpc::StellarRpcClient;

pub type EmailDigest = DigestReport;

pub struct DigestScheduler {
    email_service: Arc<EmailService>,
    cache: Arc<CacheManager>,
    rpc_client: Arc<StellarRpcClient>,
    recipients: Vec<String>,
}

#[cfg(test)]
static GENERATE_DAILY_DIGEST_CALLS: AtomicU64 = AtomicU64::new(0);

/// Build the idempotency key for a scheduled send.
///
/// The key is scoped to `(recipient, template, period)` so that a restart within the
/// same digest window cannot resend, while the next window (new week/month) is allowed.
#[must_use]
pub fn idempotency_key(recipient: &str, template: &str, period: &str) -> String {
    format!("email_sent:{}:{}:{}", recipient, template, period)
}

/// Compute the digest window identifier for a given period label and timestamp.
///
/// Weekly digests are keyed by ISO week (`Weekly:2024-W23`), monthly digests by
/// `Monthly:2024-06`.  Any other label falls back to the date.
#[must_use]
pub fn period_window(period: &str, now: chrono::DateTime<Utc>) -> String {
    match period {
        "Weekly" => format!(
            "Weekly:{}-W{:02}",
            now.iso_week().year(),
            now.iso_week().week()
        ),
        "Monthly" => format!("Monthly:{}-{:02}", now.year(), now.month()),
        other => format!("{}:{}", other, now.format("%Y-%m-%d")),
    }
}

/// Build the one-click unsubscribe URL for a recipient.
#[must_use]
pub fn unsubscribe_url(recipient: &str) -> String {
    let base =
        std::env::var("PUBLIC_BASE_URL").unwrap_or_else(|_| "http://localhost:8080".to_string());
    let token = sign_unsubscribe_token(recipient);
    format!(
        "{}/api/v1/email/unsubscribe?token={}",
        base.trim_end_matches('/'),
        token
    )
}

/// Sign an unsubscribe token for `recipient` using HMAC-SHA256.
#[must_use]
pub fn sign_unsubscribe_token(recipient: &str) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;

    let secret = unsubscribe_secret();
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(recipient.as_bytes());
    let sig = hex::encode(mac.finalize().into_bytes());
    format!(
        "{}:{}:{}",
        hex::encode(recipient.as_bytes()),
        sig,
        recipient.len()
    )
}

/// Verify an unsubscribe token and return the recipient it was issued for.
///
/// Returns `None` if the token is malformed or the signature does not match.
#[must_use]
pub fn verify_unsubscribe_token(token: &str) -> Option<String> {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;

    let mut parts = token.split(':');
    let encoded = parts.next()?;
    let sig = parts.next()?;
    let len: usize = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }

    let recipient = String::from_utf8(hex::decode(encoded).ok()?).ok()?;
    if recipient.len() != len {
        return None;
    }

    let secret = unsubscribe_secret();
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(recipient.as_bytes());
    let expected = hex::encode(mac.finalize().into_bytes());
    if expected == sig {
        Some(recipient)
    } else {
        None
    }
}

fn unsubscribe_secret() -> String {
    std::env::var("UNSUBSCRIBE_SECRET")
        .or_else(|_| std::env::var("SMTP_PASS"))
        .unwrap_or_else(|_| "payraider-dev-unsubscribe-secret".to_string())
}

impl DigestScheduler {
    #[must_use]
    pub const fn new(
        email_service: Arc<EmailService>,
        cache: Arc<CacheManager>,
        rpc_client: Arc<StellarRpcClient>,
        recipients: Vec<String>,
    ) -> Self {
        Self {
            email_service,
            cache,
            rpc_client,
            recipients,
        }
    }

    pub async fn start(self: Arc<Self>) {
        let mut ticker = interval(Duration::from_secs(3600)); // Check hourly

        loop {
            ticker.tick().await;
            let now = Utc::now();

            // Weekly: Monday at 9 AM
            if now.weekday().num_days_from_monday() == 0 && now.hour() == 9 {
                if let Err(e) = self.send_digest("Weekly").await {
                    tracing::error!("Failed to send weekly digest: {}", e);
                }
            }

            // Monthly: 1st of month at 9 AM
            if now.day() == 1 && now.hour() == 9 {
                if let Err(e) = self.send_digest("Monthly").await {
                    tracing::error!("Failed to send monthly digest: {}", e);
                }
            }
        }
    }

    pub async fn send_digest(&self, period: &str) -> anyhow::Result<()> {
        let cache_key = format!("daily_digest:{}", period);

        let report = if let Some(cached) = self.cache.get::<DigestReport>(&cache_key).await? {
            cached
        } else {
            let fresh = self.generate_report(period).await?;
            let _ = self.cache.set(&cache_key, &fresh, 3600).await;
            fresh
        };

        let html = generate_html_report(&report);
        let window = period_window(period, Utc::now());
        let template = format!("digest:{}", period);

        let mut sent = 0usize;
        let mut failed = 0usize;
        let mut skipped = 0usize;
        for recipient in &self.recipients {
            let key = idempotency_key(recipient, &template, &window);

            // Skip if this (recipient, template, period) was already sent.
            if self.cache.get::<bool>(&key).await?.unwrap_or(false) {
                skipped += 1;
                continue;
            }

            // Record the key before sending so a crash/restart cannot double-send.
            let _ = self.cache.set(&key, &true, 60 * 60 * 24 * 8).await;

            let unsubscribe = unsubscribe_url(recipient);
            match self.email_service.send_html_with_headers(
                recipient,
                &format!("PayRaider - {period} Performance Report"),
                &html,
                &[
                    ("List-Unsubscribe", format!("<{}>", unsubscribe)),
                    (
                        "List-Unsubscribe-Post",
                        "List-Unsubscribe=One-Click".to_string(),
                    ),
                ],
            ) {
                Ok(()) => sent += 1,
                Err(e) => {
                    // Release the idempotency key so the next tick can retry.
                    let _ = self.cache.delete(&key).await;
                    // Log and skip — do NOT abort the whole digest run for a single
                    // bad address or transient SMTP error.  The next scheduled digest
                    // acts as the natural retry; for guaranteed delivery wire up a
                    // persistent retry queue instead.
                    failed += 1;
                    tracing::error!(
                        recipient = %recipient,
                        period = %period,
                        error = %e,
                        "SMTP send failed for digest recipient; skipping"
                    );
                }
            }
        }

        tracing::info!(
            period = %period,
            sent = %sent,
            failed = %failed,
            skipped = %skipped,
            total = %(sent + failed + skipped),
            "Digest send complete"
        );
        Ok(())
    }

    pub async fn generate_daily_digest(&self) -> anyhow::Result<EmailDigest> {
        let cache_key = "daily_digest:latest";

        if let Some(cached) = self.cache.get::<EmailDigest>(cache_key).await? {
            return Ok(cached);
        }

        #[cfg(test)]
        {
            GENERATE_DAILY_DIGEST_CALLS.fetch_add(1, Ordering::Relaxed);
        }

        let digest = self.generate_report("Daily").await?;
        let _ = self.cache.set(cache_key, &digest, 3600).await;
        Ok(digest)
    }

    async fn generate_report(&self, period: &str) -> anyhow::Result<DigestReport> {
        let payments = self
            .rpc_client
            .fetch_payments(500, None)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;

        let mut corridor_map = std::collections::HashMap::new();
        for payment in &payments {
            let key = format!(
                "{}:{}->XLM:native",
                payment.get_asset_code().as_deref().unwrap_or("XLM"),
                payment.get_asset_issuer().as_deref().unwrap_or("native")
            );
            corridor_map
                .entry(key)
                .or_insert_with(Vec::new)
                .push(payment);
        }

        let mut corridors: Vec<CorridorSummary> = corridor_map
            .iter()
            .map(|(id, payments)| {
                let volume: f64 = payments
                    .iter()
                    .filter_map(|p| p.get_amount().parse::<f64>().ok())
                    .sum();
                CorridorSummary {
                    id: id.clone(),
                    success_rate: 100.0,
                    volume_usd: volume,
                    avg_latency_ms: 450.0,
                    change_pct: 5.2,
                }
            })
            .collect();

        corridors.sort_by(|a, b| {
            b.volume_usd
                .partial_cmp(&a.volume_usd)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        corridors.truncate(10);

        let total_volume: f64 = corridors.iter().map(|c| c.volume_usd).sum();
        let avg_success_rate =
            corridors.iter().map(|c| c.success_rate).sum::<f64>() / corridors.len() as f64;

        Ok(DigestReport {
            period: period.to_string(),
            top_corridors: corridors,
            top_anchors: vec![AnchorSummary {
                name: "Circle USDC".to_string(),
                success_rate: 99.5,
                total_transactions: 15420,
                volume_usd: 2_500_000.0,
            }],
            total_volume,
            avg_success_rate,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{CacheConfig, CacheManager};
    use chrono::TimeZone;

    #[test]
    fn test_idempotency_key_scoped_by_user_template_period() {
        let a = idempotency_key("a@example.com", "digest:Weekly", "Weekly:2024-W23");
        let b = idempotency_key("b@example.com", "digest:Weekly", "Weekly:2024-W23");
        let c = idempotency_key("a@example.com", "digest:Weekly", "Weekly:2024-W24");
        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn test_period_window_changes_across_weeks() {
        let w1 = period_window("Weekly", Utc.with_ymd_and_hms(2024, 6, 3, 9, 0, 0).unwrap());
        let w2 = period_window(
            "Weekly",
            Utc.with_ymd_and_hms(2024, 6, 10, 9, 0, 0).unwrap(),
        );
        assert_ne!(w1, w2);
        assert!(w1.starts_with("Weekly:"));
    }

    #[test]
    fn test_unsubscribe_token_roundtrip() {
        let token = sign_unsubscribe_token("user@example.com");
        assert_eq!(
            verify_unsubscribe_token(&token).as_deref(),
            Some("user@example.com")
        );
    }

    #[test]
    fn test_unsubscribe_token_rejects_tampering() {
        let token = sign_unsubscribe_token("user@example.com");
        let tampered = format!("{}0", token);
        assert!(verify_unsubscribe_token(&tampered).is_none());
        assert!(verify_unsubscribe_token("not-a-token").is_none());
    }

    #[tokio::test]
    async fn test_digest_caching() {
        let _guard = crate::lock_env_test();
        GENERATE_DAILY_DIGEST_CALLS.store(0, Ordering::Relaxed);

        let email_service = Arc::new(EmailService::new(
            "localhost".to_string(),
            "user@example.com".to_string(),
            "pass".to_string(),
        ));
        let cache = Arc::new(CacheManager::new_in_memory_for_tests(CacheConfig::default()));
        let rpc_client = Arc::new(StellarRpcClient::new(String::new(), String::new(), true));
        let scheduler = DigestScheduler::new(
            email_service,
            cache,
            rpc_client,
            vec!["recipient@example.com".to_string()],
        );

        let first = scheduler.generate_daily_digest().await.unwrap();
        let second = scheduler.generate_daily_digest().await.unwrap();
        assert_eq!(first.period, second.period);
        assert_eq!(GENERATE_DAILY_DIGEST_CALLS.load(Ordering::Relaxed), 1);
    }
}
