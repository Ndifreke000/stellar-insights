#[cfg(test)]
#[allow(clippy::needless_raw_string_hashes, clippy::unreadable_literal)]
mod webhook_integration_tests {
    use payraider_backend::services::webhook_event_service::WebhookEventService;
    use payraider_backend::webhooks::events::CorridorMetrics;
    use sqlx::SqlitePool;
    use std::sync::Arc;
    use uuid::Uuid;

    async fn setup_test_db() -> SqlitePool {
        let pool = SqlitePool::connect(":memory:").await.unwrap();

        sqlx::query(
            r#"
            CREATE TABLE webhooks (
                id TEXT PRIMARY KEY,
                user_id TEXT NOT NULL,
                url TEXT NOT NULL,
                event_types TEXT NOT NULL,
                filters TEXT,
                secret TEXT NOT NULL,
                is_active INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                last_fired_at TEXT,
                -- Columns added by migration 064.
                secret_rotation_enabled INTEGER DEFAULT 0,
                secondary_secret TEXT,
                secret_rotation_period_days INTEGER DEFAULT 30,
                next_rotation_date TEXT,
                disabled_reason TEXT,
                disabled_at TEXT,
                enabled_at TEXT,
                last_success_at TEXT,
                consecutive_failures INTEGER DEFAULT 0,
                max_consecutive_failures INTEGER DEFAULT 5
            )
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            r#"
            CREATE TABLE webhook_events (
                id TEXT PRIMARY KEY,
                webhook_id TEXT NOT NULL,
                event_type TEXT NOT NULL,
                payload TEXT NOT NULL,
                status TEXT NOT NULL,
                retries INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                event_version TEXT DEFAULT 'v1',
                signature TEXT
            )
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        pool
    }

    #[tokio::test]
    async fn test_webhook_registration_and_triggering() {
        let pool = setup_test_db().await;
        let webhook_service = Arc::new(WebhookEventService::new(pool.clone()));

        let webhook_id = Uuid::new_v4().to_string();
        let user_id = Uuid::new_v4().to_string();

        sqlx::query(
            r#"
            INSERT INTO webhooks (id, user_id, url, event_types, secret, is_active, created_at)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&webhook_id)
        .bind(&user_id)
        .bind("https://example.com/webhook")
        .bind("anchor.status_changed")
        .bind("test_secret")
        .bind(true)
        .bind("2023-01-01T00:00:00Z")
        .execute(&pool)
        .await
        .unwrap();

        let result = webhook_service
            .trigger_anchor_status_changed(
                &webhook_id,
                "test_anchor",
                "healthy",
                "degraded",
                85.0,
                5,
            )
            .await;

        assert!(result.is_ok(), "{result:?}");

        let events: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, webhook_id, event_type FROM webhook_events WHERE webhook_id = ?",
        )
        .bind(&webhook_id)
        .fetch_all(&pool)
        .await
        .unwrap();

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].1, webhook_id);
        assert_eq!(events[0].2, "anchor.status_changed");
    }

    #[tokio::test]
    async fn test_corridor_health_webhook() {
        let pool = setup_test_db().await;
        let webhook_service = Arc::new(WebhookEventService::new(pool.clone()));

        let webhook_id = Uuid::new_v4().to_string();
        let user_id = Uuid::new_v4().to_string();

        sqlx::query(
            r#"
            INSERT INTO webhooks (id, user_id, url, event_types, secret, is_active, created_at)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&webhook_id)
        .bind(&user_id)
        .bind("https://example.com/webhook")
        .bind("corridor.health_degraded")
        .bind("test_secret")
        .bind(true)
        .bind("2023-01-01T00:00:00Z")
        .execute(&pool)
        .await
        .unwrap();

        let old_metrics = CorridorMetrics {
            success_rate: 0.95,
            avg_latency_ms: 100.0,
            p95_latency_ms: 150.0,
            p99_latency_ms: 200.0,
            liquidity_depth_usd: 1000000.0,
            liquidity_volume_24h_usd: 500000.0,
            total_attempts: 1000,
            successful_payments: 950,
            failed_payments: 50,
        };

        let new_metrics = CorridorMetrics {
            success_rate: 0.84,
            avg_latency_ms: 180.0,
            p95_latency_ms: 250.0,
            p99_latency_ms: 350.0,
            liquidity_depth_usd: 800000.0,
            liquidity_volume_24h_usd: 400000.0,
            total_attempts: 1000,
            successful_payments: 840,
            failed_payments: 160,
        };

        let result = webhook_service
            .trigger_corridor_health_degraded(
                "USDC:GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN->XLM:native",
                &old_metrics,
                &new_metrics,
                "warning",
                vec!["success_rate_dropped: 95.0% -> 84.0%".to_string()],
            )
            .await;

        assert!(result.is_ok(), "{result:?}");

        let events: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, webhook_id, event_type FROM webhook_events WHERE webhook_id = ?",
        )
        .bind(&webhook_id)
        .fetch_all(&pool)
        .await
        .unwrap();

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].2, "corridor.health_degraded");
    }

    #[tokio::test]
    async fn test_payment_created_webhook() {
        let pool = setup_test_db().await;
        let webhook_service = Arc::new(WebhookEventService::new(pool.clone()));

        let webhook_id = Uuid::new_v4().to_string();
        let user_id = Uuid::new_v4().to_string();

        sqlx::query(
            r#"
            INSERT INTO webhooks (id, user_id, url, event_types, secret, is_active, created_at)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&webhook_id)
        .bind(&user_id)
        .bind("https://example.com/webhook")
        .bind("payment.created")
        .bind("test_secret")
        .bind(true)
        .bind("2023-01-01T00:00:00Z")
        .execute(&pool)
        .await
        .unwrap();

        let result = webhook_service
            .trigger_payment_created(
                "payment_123",
                "GABC...",
                "GXYZ...",
                "USDC",
                "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN",
                100.50,
                "2023-01-01T12:00:00Z",
            )
            .await;

        assert!(result.is_ok(), "{result:?}");

        let events: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, webhook_id, event_type FROM webhook_events WHERE webhook_id = ?",
        )
        .bind(&webhook_id)
        .fetch_all(&pool)
        .await
        .unwrap();

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].2, "payment.created");
    }

    #[tokio::test]
    async fn test_webhook_filters() {
        let pool = setup_test_db().await;
        let webhook_service = Arc::new(WebhookEventService::new(pool.clone()));

        let webhook_id = Uuid::new_v4().to_string();
        let user_id = Uuid::new_v4().to_string();

        sqlx::query(
            r#"
            INSERT INTO webhooks (id, user_id, url, event_types, filters, secret, is_active, created_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&webhook_id)
        .bind(&user_id)
        .bind("https://example.com/webhook")
        .bind("corridor.health_degraded")
        .bind(r#"{"severity": "critical"}"#)
        .bind("test_secret")
        .bind(true)
        .bind("2023-01-01T00:00:00Z")
        .execute(&pool)
        .await
        .unwrap();

        let old_metrics = CorridorMetrics {
            success_rate: 0.95,
            avg_latency_ms: 100.0,
            p95_latency_ms: 150.0,
            p99_latency_ms: 200.0,
            liquidity_depth_usd: 1000000.0,
            liquidity_volume_24h_usd: 500000.0,
            total_attempts: 1000,
            successful_payments: 950,
            failed_payments: 50,
        };

        let new_metrics = CorridorMetrics {
            success_rate: 0.84,
            avg_latency_ms: 180.0,
            p95_latency_ms: 250.0,
            p99_latency_ms: 350.0,
            liquidity_depth_usd: 800000.0,
            liquidity_volume_24h_usd: 400000.0,
            total_attempts: 1000,
            successful_payments: 840,
            failed_payments: 160,
        };

        let result = webhook_service
            .trigger_corridor_health_degraded(
                "USDC:GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN->XLM:native",
                &old_metrics,
                &new_metrics,
                "warning",
                vec!["success_rate_dropped: 95.0% -> 84.0%".to_string()],
            )
            .await;

        assert!(result.is_ok(), "{result:?}");

        let events: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, webhook_id, event_type FROM webhook_events WHERE webhook_id = ?",
        )
        .bind(&webhook_id)
        .fetch_all(&pool)
        .await
        .unwrap();

        assert_eq!(events.len(), 0);
    }
}
