use sqlx::SqlitePool;
use uuid::Uuid;

pub struct SubscriptionService {
    pool: SqlitePool,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TelegramSubscription {
    pub id: String,
    pub chat_id: i64,
    pub chat_type: String,
    pub chat_title: Option<String>,
    pub username: Option<String>,
    pub subscribed_at: String,
    pub is_active: i64,
    pub alert_types: String,
    pub last_alert_sent_at: Option<String>,
}

/// A pending subscription challenge issued to a chat.
///
/// Before a chat is fully subscribed it must prove ownership of a Stellar
/// account by signing (or presenting) a one-time token.  The challenge is
/// valid for [`CHALLENGE_TTL_SECS`] seconds.  After verification the row is
/// removed and the subscription is activated.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SubscriptionChallenge {
    pub id: String,
    pub chat_id: i64,
    pub stellar_account: String,
    pub token: String,
    pub created_at: String,
}

/// Challenges expire after 10 minutes.
const CHALLENGE_TTL_SECS: i64 = 600;

impl SubscriptionService {
    #[must_use]
    pub const fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Issue a one-time challenge token that the caller must present back via
    /// [`verify_and_subscribe`].  The token is a random UUID; callers should
    /// prompt the user to include it in a Stellar transaction memo or return
    /// it via a linked web flow.
    pub async fn issue_challenge(
        &self,
        chat_id: i64,
        stellar_account: &str,
    ) -> anyhow::Result<String> {
        // Clean up any stale challenges for this chat first.
        sqlx::query(
            "DELETE FROM telegram_subscription_challenges \
             WHERE chat_id = ? OR \
             (CAST(strftime('%s', 'now') AS INTEGER) - CAST(strftime('%s', created_at) AS INTEGER)) > ?",
        )
        .bind(chat_id)
        .bind(CHALLENGE_TTL_SECS)
        .execute(&self.pool)
        .await?;

        let token = Uuid::new_v4().to_string();
        let id = Uuid::new_v4().to_string();

        sqlx::query(
            "INSERT INTO telegram_subscription_challenges \
             (id, chat_id, stellar_account, token, created_at) \
             VALUES (?, ?, ?, ?, datetime('now'))",
        )
        .bind(&id)
        .bind(chat_id)
        .bind(stellar_account)
        .bind(&token)
        .execute(&self.pool)
        .await?;

        tracing::info!(
            chat_id = chat_id,
            account = %crate::logging::redaction::redact_account(stellar_account),
            "Issued Telegram subscription challenge"
        );
        Ok(token)
    }

    /// Verify a challenge token and, on success, activate the subscription.
    ///
    /// Returns `Ok(true)` when the token is correct and the subscription is
    /// now active, `Ok(false)` when the token is wrong or expired.
    pub async fn verify_and_subscribe(
        &self,
        chat_id: i64,
        token: &str,
        chat_type: &str,
        chat_title: Option<&str>,
        username: Option<&str>,
    ) -> anyhow::Result<bool> {
        // Fetch a valid, unexpired challenge for this chat.
        let challenge: Option<SubscriptionChallenge> = sqlx::query_as(
            "SELECT * FROM telegram_subscription_challenges \
             WHERE chat_id = ? AND token = ? \
             AND (CAST(strftime('%s', 'now') AS INTEGER) - CAST(strftime('%s', created_at) AS INTEGER)) <= ?",
        )
        .bind(chat_id)
        .bind(token)
        .bind(CHALLENGE_TTL_SECS)
        .fetch_optional(&self.pool)
        .await?;

        let Some(challenge) = challenge else {
            tracing::warn!(
                chat_id = chat_id,
                "Telegram subscription verification failed: bad or expired token"
            );
            return Ok(false);
        };

        // Remove the consumed challenge so it cannot be replayed.
        sqlx::query("DELETE FROM telegram_subscription_challenges WHERE id = ?")
            .bind(&challenge.id)
            .execute(&self.pool)
            .await?;

        // Activate (or re-activate) the subscription, binding it to the
        // verified Stellar account.
        self.subscribe_verified(
            chat_id,
            chat_type,
            chat_title,
            username,
            &challenge.stellar_account,
        )
        .await?;

        tracing::info!(
            chat_id = chat_id,
            account = %crate::logging::redaction::redact_account(&challenge.stellar_account),
            "Telegram subscription verified and activated"
        );
        Ok(true)
    }

    /// Activate a subscription that has already passed account verification.
    async fn subscribe_verified(
        &self,
        chat_id: i64,
        chat_type: &str,
        chat_title: Option<&str>,
        username: Option<&str>,
        stellar_account: &str,
    ) -> anyhow::Result<()> {
        let existing: Option<TelegramSubscription> =
            sqlx::query_as("SELECT * FROM telegram_subscriptions WHERE chat_id = ?")
                .bind(chat_id)
                .fetch_optional(&self.pool)
                .await?;

        if existing.is_some() {
            sqlx::query(
                "UPDATE telegram_subscriptions \
                 SET is_active = 1, subscribed_at = datetime('now'), stellar_account = ? \
                 WHERE chat_id = ?",
            )
            .bind(stellar_account)
            .bind(chat_id)
            .execute(&self.pool)
            .await?;
        } else {
            let id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO telegram_subscriptions \
                 (id, chat_id, chat_type, chat_title, username, stellar_account) \
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(chat_id)
            .bind(chat_type)
            .bind(chat_title)
            .bind(username)
            .bind(stellar_account)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    pub async fn subscribe(
        &self,
        chat_id: i64,
        chat_type: &str,
        chat_title: Option<&str>,
        username: Option<&str>,
    ) -> anyhow::Result<bool> {
        let existing: Option<TelegramSubscription> =
            sqlx::query_as("SELECT * FROM telegram_subscriptions WHERE chat_id = ?")
                .bind(chat_id)
                .fetch_optional(&self.pool)
                .await?;

        if let Some(sub) = existing {
            if sub.is_active == 1 {
                return Ok(false); // already subscribed
            }
            // Re-activate
            sqlx::query("UPDATE telegram_subscriptions SET is_active = 1, subscribed_at = datetime('now') WHERE chat_id = ?")
                .bind(chat_id)
                .execute(&self.pool)
                .await?;
            return Ok(true);
        }

        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO telegram_subscriptions (id, chat_id, chat_type, chat_title, username) VALUES (?, ?, ?, ?, ?)"
        )
            .bind(&id)
            .bind(chat_id)
            .bind(chat_type)
            .bind(chat_title)
            .bind(username)
            .execute(&self.pool)
            .await?;

        Ok(true)
    }

    pub async fn unsubscribe(&self, chat_id: i64) -> anyhow::Result<bool> {
        let result = sqlx::query(
            "UPDATE telegram_subscriptions SET is_active = 0 WHERE chat_id = ? AND is_active = 1",
        )
        .bind(chat_id)
        .execute(&self.pool)
        .await?;

        Ok(result.rows_affected() > 0)
    }

    pub async fn get_active_chat_ids(&self) -> anyhow::Result<Vec<i64>> {
        let rows: Vec<(i64,)> =
            sqlx::query_as("SELECT chat_id FROM telegram_subscriptions WHERE is_active = 1")
                .fetch_all(&self.pool)
                .await?;

        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    pub async fn is_subscribed(&self, chat_id: i64) -> anyhow::Result<bool> {
        let row: Option<(i64,)> = sqlx::query_as(
            "SELECT COUNT(*) FROM telegram_subscriptions WHERE chat_id = ? AND is_active = 1",
        )
        .bind(chat_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.is_some_and(|(c,)| c > 0))
    }

    pub async fn update_last_alert_sent(&self, chat_id: i64) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE telegram_subscriptions SET last_alert_sent_at = datetime('now') WHERE chat_id = ?",
        )
        .bind(chat_id)
        .execute(&self.pool)
        .await?;

        Ok(())
    }
}
