//! Query-plan regression guard for hot database queries.
//!
//! Runs `EXPLAIN QUERY PLAN` against the live migrated SQLite schema to ensure
//! hot queries continue to use indexes rather than silently regressing to full
//! table scans.

use sqlx::{Row, SqlitePool};

struct HotQuery {
    name: &'static str,
    sql: &'static str,
}

/// Hot queries executed on critical request and background paths.
const HOT_QUERIES: &[HotQuery] = &[
    HotQuery {
        name: "api_key_lookup_by_hash",
        sql: "SELECT id, wallet_address, status FROM api_keys WHERE key_hash = 'sha256_placeholder'",
    },
    HotQuery {
        name: "latest_corridor_snapshot",
        sql: "SELECT id, success_rate FROM corridor_performance_snapshots \
              WHERE corridor_key = 'USDC:NGN' ORDER BY snapshot_time DESC LIMIT 1",
    },
    HotQuery {
        name: "active_corridor_alert_configs",
        sql: "SELECT id, corridor_key FROM corridor_alert_configs WHERE is_active = 1",
    },
    HotQuery {
        name: "unacknowledged_corridor_alert_events",
        sql: "SELECT id, message FROM corridor_alert_events WHERE user_id = 'user-1' AND acknowledged = 0",
    },
    HotQuery {
        name: "contract_events_by_contract_id",
        sql: "SELECT id, event_type FROM contract_events WHERE contract_id = 'C123456'",
    },
    HotQuery {
        name: "ledger_payments_by_source_account",
        sql: "SELECT id, amount FROM ledger_payments WHERE source_account = 'GABC123'",
    },
    HotQuery {
        name: "ledger_payments_by_destination",
        sql: "SELECT id, amount FROM ledger_payments WHERE destination = 'GDEF456'",
    },
    HotQuery {
        name: "admin_audit_log_by_action",
        sql: "SELECT id, user_id FROM admin_audit_log WHERE action = 'update_config'",
    },
];

async fn migrated_pool() -> SqlitePool {
    // One connection: every in-memory connection is its own database, so a
    // DROP INDEX must run on the same connection the EXPLAIN uses.
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect to in-memory SQLite");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");
    pool
}

/// Fetch the `detail` lines from `EXPLAIN QUERY PLAN <sql>`.
async fn explain_query_plan(pool: &SqlitePool, sql: &str) -> Result<Vec<String>, sqlx::Error> {
    let explain_sql = format!("EXPLAIN QUERY PLAN {sql}");
    // Test-only: `sql` is a fixed query string from this file.
    // Not cached: a cached EXPLAIN keeps the plan from before a schema change.
    let rows = sqlx::query(sqlx::AssertSqlSafe(explain_sql))
        .persistent(false)
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| row.get::<String, _>("detail"))
        .collect())
}

/// Assert that a query plan uses an index (and does not fall back to a full table scan).
fn assert_plan_uses_index(name: &str, plan_lines: &[String]) -> Result<(), String> {
    if plan_lines.is_empty() {
        return Err(format!("Hot query '{name}' returned an empty query plan"));
    }

    let uses_index = plan_lines.iter().any(|line| {
        let upper = line.to_ascii_uppercase();
        upper.contains("USING INDEX")
            || upper.contains("USING COVERING INDEX")
            || upper.contains("USING INTEGER PRIMARY KEY")
    });

    if !uses_index {
        return Err(format!(
            "Hot query '{name}' does not use an index! Plan:\n  {}",
            plan_lines.join("\n  ")
        ));
    }

    Ok(())
}

#[tokio::test]
async fn hot_queries_use_indexes() {
    let pool = migrated_pool().await;

    let mut failures = Vec::new();
    for query in HOT_QUERIES {
        match explain_query_plan(&pool, query.sql).await {
            Ok(plan) => {
                if let Err(msg) = assert_plan_uses_index(query.name, &plan) {
                    failures.push(msg);
                }
            }
            Err(err) => {
                failures.push(format!(
                    "Hot query '{}' failed to EXPLAIN: {err}",
                    query.name
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "Query-plan guard detected unindexed hot queries:\n{}",
        failures.join("\n")
    );
}

#[tokio::test]
async fn dropping_index_causes_query_plan_guard_to_fail() {
    let pool = migrated_pool().await;

    // admin_audit_log_by_action: backed only by idx_admin_audit_action. (The
    // api_keys lookup also has key_hash's UNIQUE autoindex, so dropping its
    // explicit index does not change the plan.)
    let query = HOT_QUERIES
        .iter()
        .find(|q| q.name == "admin_audit_log_by_action")
        .expect("hot query present");
    let plan_before = explain_query_plan(&pool, query.sql)
        .await
        .expect("explain before dropping index");
    assert!(
        assert_plan_uses_index(query.name, &plan_before).is_ok(),
        "expected index usage before dropping index, got: {plan_before:?}"
    );

    sqlx::query("DROP INDEX idx_admin_audit_action")
        .execute(&pool)
        .await
        .expect("drop idx_admin_audit_action");

    let plan_after = explain_query_plan(&pool, query.sql)
        .await
        .expect("explain after dropping index");
    assert!(
        assert_plan_uses_index(query.name, &plan_after).is_err(),
        "expected query-plan guard to fail after dropping index, got: {plan_after:?}"
    );
}
