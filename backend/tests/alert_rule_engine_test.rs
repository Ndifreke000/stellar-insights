//! End-to-end test of the alert rule engine on the real migrations: a rule
//! fires once into alert_history and the owner's webhook queue, the cooldown
//! suppresses a repeat, and a failure spike is broadcast over WebSocket.

use chrono::{Duration, DurationRound, Utc};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use std::sync::Arc;

use payraider_backend::database::Database;
use payraider_backend::services::alert_rule_engine::AlertRuleEngine;
use payraider_backend::websocket::WsState;

const KEY: &str = "USDC:GAUSDC->XLM:native";

async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

async fn hour(pool: &SqlitePool, hours_ago: i64, total: i64, failed: i64) {
    let h = Utc::now().duration_trunc(Duration::hours(1)).unwrap() - Duration::hours(hours_ago);
    sqlx::query(
        "INSERT INTO corridor_metrics_hourly (id, corridor_key, asset_a_code, asset_a_issuer,
            asset_b_code, asset_b_issuer, hour_bucket, total_transactions, successful_transactions,
            failed_transactions, volume_usd, avg_settlement_latency_ms, liquidity_depth_usd)
         VALUES (?, ?, 'USDC', 'GAUSDC', 'XLM', 'native', ?, ?, ?, ?, ?, 900, 100000)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(KEY)
    .bind(h.to_rfc3339())
    .bind(total)
    .bind(total - failed)
    .bind(failed)
    .bind(1_000.0 + ((hours_ago * 7) % 5) as f64 * 20.0)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn rule_fires_once_and_reaches_inbox_webhook_and_websocket() {
    let pool = pool().await;
    sqlx::query("INSERT INTO users (id, username) VALUES ('u1', 'alice'), ('u2', 'bob')")
        .execute(&pool)
        .await
        .unwrap();
    // Steady week, then a failure spike in the current hour.
    for h in 1..(24 * 7) {
        hour(&pool, h, 100, 2 + (h % 2)).await;
    }
    hour(&pool, 0, 100, 40).await;

    sqlx::query(
        "INSERT INTO alert_rules (id, user_id, corridor_id, metric_type, condition, threshold, notify_webhook)
         VALUES ('r1', 'u1', ?, 'success_rate', 'below', 95, 1),
                ('r2', 'u2', NULL, 'success_rate', 'below', 10, 1)",
    )
    .bind(KEY)
    .execute(&pool)
    .await
    .unwrap();
    // u1's webhook subscribes to alerts; u2's webhook must never receive u1's alert.
    sqlx::query(
        "INSERT INTO webhooks (id, user_id, url, event_types, secret)
         VALUES ('w1', 'u1', 'https://example.com/a', 'alert.triggered', 's'),
                ('w2', 'u2', 'https://example.com/b', 'alert.triggered', 's'),
                ('w3', 'u1', 'https://example.com/c', 'payment.created', 's')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let ws = Arc::new(WsState::new());
    let mut rx = ws.tx.subscribe();
    let engine = AlertRuleEngine::new(Arc::new(Database::new(pool.clone())), Some(ws));

    let report = engine.tick(Utc::now()).await.unwrap();
    assert_eq!(report.corridors, 1);
    assert_eq!(report.rules, 2);
    assert_eq!(report.fired, 1, "{report:?}");
    assert_eq!(report.webhooks_queued, 1);
    assert!(report.anomalies_broadcast >= 1);

    let (rule_id, user_id, value): (String, String, f64) =
        sqlx::query_as("SELECT rule_id, user_id, trigger_value FROM alert_history")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (rule_id.as_str(), user_id.as_str(), value),
        ("r1", "u1", 60.0)
    );

    let events: Vec<(String, String)> =
        sqlx::query_as("SELECT webhook_id, event_type FROM webhook_events")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        events,
        vec![("w1".to_string(), "alert.triggered".to_string())]
    );

    let msg = rx.try_recv().expect("anomaly broadcast");
    let json = serde_json::to_value(&msg).unwrap();
    assert!(json.to_string().contains(KEY), "{json}");

    // Second tick: cooldown suppresses the repeat, the anomaly is not re-sent.
    let again = engine.tick(Utc::now()).await.unwrap();
    assert_eq!(again.fired, 0);
    assert_eq!(again.suppressed_by_cooldown, 1);
    assert_eq!(again.anomalies_broadcast, 0);
}
