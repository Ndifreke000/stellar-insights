use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{Pool, Sqlite};
use std::sync::Arc;
use tracing::{info, warn};

use crate::rpc::{circuit_breaker::rpc_circuit_breaker, HorizonOperation, StellarRpcClient};
use crate::services::account_lineage::{AccountLineage, LineageEdge, LineageResolution};

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AccountMergeEvent {
    pub operation_id: String,
    pub transaction_hash: String,
    pub ledger_sequence: i64,
    pub source_account: String,
    pub destination_account: String,
    pub merged_balance: f64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountMergeStats {
    pub total_merges: i64,
    pub total_merged_balance: f64,
    pub unique_sources: i64,
    pub unique_destinations: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DestinationAccountPattern {
    pub destination_account: String,
    pub merge_count: i64,
    pub total_merged_balance: f64,
}

pub struct AccountMergeDetector {
    pool: Pool<Sqlite>,
    rpc_client: Arc<StellarRpcClient>,
    lineage: AccountLineage,
}

impl AccountMergeDetector {
    #[must_use]
    pub fn new(pool: Pool<Sqlite>, rpc_client: Arc<StellarRpcClient>) -> Self {
        let lineage = AccountLineage::new(pool.clone());
        Self {
            pool,
            rpc_client,
            lineage,
        }
    }

    /// Lineage store backed by the same pool.
    #[must_use]
    pub const fn lineage(&self) -> &AccountLineage {
        &self.lineage
    }

    /// Resolve an account to the account that survives its merges.
    pub async fn resolve_lineage(&self, account: &str) -> Result<LineageResolution> {
        self.lineage.resolve(account).await
    }

    /// Accounts merged (directly or indirectly) into `account`.
    pub async fn merged_into(&self, account: &str) -> Result<Vec<LineageEdge>> {
        self.lineage.merged_into(account).await
    }

    /// Fetches operations for a ledger, extracts account merges, and persists merge events.
    pub async fn process_ledger_operations(&self, ledger_sequence: u64) -> Result<u64> {
        let circuit_breaker = rpc_circuit_breaker();
        let operations: Vec<HorizonOperation> = circuit_breaker
            .call(async {
                self.rpc_client
                    .fetch_operations_for_ledger(ledger_sequence)
                    .await
                    .map_err(|e| anyhow::anyhow!(e.to_string()))
            })
            .await
            .map_err(crate::rpc::CallError::into_anyhow)?;

        self.process_operations(ledger_sequence, &operations).await
    }

    /// Extracts account merges from a slice of Horizon operations and persists them.
    pub async fn process_operations(
        &self,
        ledger_sequence: u64,
        operations: &[HorizonOperation],
    ) -> Result<u64> {
        let mut inserted = 0_u64;

        for operation in operations
            .iter()
            .filter(|op| op.operation_type == "account_merge")
        {
            if self
                .persist_merge_from_operation(ledger_sequence, operation)
                .await?
            {
                inserted += 1;
            }
        }

        if inserted > 0 {
            info!(
                "Detected and stored {} account merge operations for ledger {}",
                inserted, ledger_sequence
            );
        }

        Ok(inserted)
    }

    async fn persist_merge_from_operation(
        &self,
        ledger_sequence: u64,
        operation: &HorizonOperation,
    ) -> Result<bool> {
        let destination_account = if let Some(account) = operation.into.clone() {
            account
        } else {
            warn!(
                "Skipping account_merge operation {} without destination account",
                operation.id
            );
            return Ok(false);
        };

        let source_account = operation
            .account
            .clone()
            .unwrap_or_else(|| operation.source_account.clone());

        let merged_balance = self
            .resolve_merged_balance(&operation.id, &destination_account)
            .await;

        let created_at = DateTime::parse_from_rfc3339(&operation.created_at)
            .map_or_else(|_| Utc::now(), |dt| dt.with_timezone(&Utc));

        let event = AccountMergeEvent {
            operation_id: operation.id.clone(),
            transaction_hash: operation.transaction_hash.clone(),
            ledger_sequence: ledger_sequence as i64,
            source_account,
            destination_account,
            merged_balance,
            created_at,
        };

        let inserted = self.persist_merge_event(&event).await?;
        if inserted {
            // Record the lineage edge; this also queues a corridor-metrics
            // recompute so the new merge is reflected (#2773).
            if let Err(e) = self
                .lineage
                .record_merge(
                    &event.source_account,
                    &event.destination_account,
                    event.ledger_sequence,
                    Some(&event.operation_id),
                )
                .await
            {
                warn!(
                    "Failed to record lineage for merge {}: {}",
                    event.operation_id, e
                );
            }
        }
        Ok(inserted)
    }

    async fn resolve_merged_balance(&self, operation_id: &str, destination: &str) -> f64 {
        let circuit_breaker = rpc_circuit_breaker();
        match circuit_breaker
            .call(async {
                self.rpc_client
                    .fetch_operation_effects(operation_id)
                    .await
                    .map_err(|e| anyhow::anyhow!(e.to_string()))
            })
            .await
        {
            Ok(effects) => {
                let credited_amount: f64 = effects
                    .into_iter()
                    .filter(|effect| effect.effect_type == "account_credited")
                    .filter(|effect| effect.account.as_deref() == Some(destination))
                    .filter_map(|effect| effect.amount.and_then(|value| value.parse::<f64>().ok()))
                    .sum();

                if credited_amount > 0.0 {
                    return credited_amount;
                }
            }
            Err(error) => {
                warn!(
                    "Failed to fetch effects for operation {} while resolving merge amount: {}",
                    operation_id, error
                );
            }
        }

        0.0
    }

    async fn persist_merge_event(&self, event: &AccountMergeEvent) -> Result<bool> {
        let result = sqlx::query(
            r"
            INSERT INTO account_merges (
                operation_id,
                transaction_hash,
                ledger_sequence,
                source_account,
                destination_account,
                merged_balance,
                created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ON CONFLICT (operation_id) DO NOTHING
            ",
        )
        .bind(&event.operation_id)
        .bind(&event.transaction_hash)
        .bind(event.ledger_sequence)
        .bind(&event.source_account)
        .bind(&event.destination_account)
        .bind(event.merged_balance)
        .bind(event.created_at)
        .execute(&self.pool)
        .await
        .context("Failed to persist account merge event")?;

        Ok(result.rows_affected() > 0)
    }

    pub async fn get_recent_merges(&self, limit: i64) -> Result<Vec<AccountMergeEvent>> {
        let rows = sqlx::query_as::<_, AccountMergeEvent>(
            r"
            SELECT operation_id, transaction_hash, ledger_sequence, source_account, destination_account, merged_balance, created_at
            FROM account_merges
            ORDER BY created_at DESC
            LIMIT $1
            ",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .context("Failed to fetch recent account merge events")?;

        Ok(rows)
    }

    pub async fn get_merge_stats(&self) -> Result<AccountMergeStats> {
        let row: (i64, f64, i64, i64) = sqlx::query_as(
            r"
            SELECT
                COUNT(*) AS total_merges,
                COALESCE(SUM(merged_balance), 0.0) AS total_merged_balance,
                COUNT(DISTINCT source_account) AS unique_sources,
                COUNT(DISTINCT destination_account) AS unique_destinations
            FROM account_merges
            ",
        )
        .fetch_one(&self.pool)
        .await
        .context("Failed to fetch account merge statistics")?;

        Ok(AccountMergeStats {
            total_merges: row.0,
            total_merged_balance: row.1,
            unique_sources: row.2,
            unique_destinations: row.3,
        })
    }

    /// Returns every account that has ever appeared as a `source_account` or
    /// `destination_account` on an `account_merges` row.
    ///
    /// Used to exclude payments touching a merged account from corridor
    /// success-rate/volume stats (#2664) — see
    /// `crate::services::analytics::filter_merged_accounts`.
    pub async fn get_merged_account_set(&self) -> Result<std::collections::HashSet<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            r"
            SELECT source_account FROM account_merges
            UNION
            SELECT destination_account FROM account_merges
            ",
        )
        .fetch_all(&self.pool)
        .await
        .context("Failed to fetch merged account set")?;

        Ok(rows.into_iter().map(|(account,)| account).collect())
    }

    pub async fn get_destination_patterns(
        &self,
        limit: i64,
    ) -> Result<Vec<DestinationAccountPattern>> {
        let rows = sqlx::query_as::<_, DestinationAccountPattern>(
            r"
            SELECT
                destination_account,
                COUNT(*) AS merge_count,
                COALESCE(SUM(merged_balance), 0.0) AS total_merged_balance
            FROM account_merges
            GROUP BY destination_account
            ORDER BY merge_count DESC, total_merged_balance DESC
            LIMIT $1
            ",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .context("Failed to fetch destination account patterns")?;

        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::SqlitePool;

    async fn setup_detector() -> AccountMergeDetector {
        let pool = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("in-memory SQLite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("run migrations");
        // account_merges.ledger_sequence references ledgers(sequence).
        for seq in [100_i64, 200, 201] {
            sqlx::query("INSERT INTO ledgers (sequence, hash, close_time) VALUES (?, ?, ?)")
                .bind(seq)
                .bind(format!("hash-{seq}"))
                .bind("2026-01-01T00:00:00Z")
                .execute(&pool)
                .await
                .expect("seed ledger");
        }
        let rpc_client = Arc::new(StellarRpcClient::new_with_defaults(true));
        AccountMergeDetector::new(pool, rpc_client)
    }

    fn merge_op(id: &str, source: &str, into: Option<&str>) -> HorizonOperation {
        HorizonOperation {
            id: id.to_string(),
            paging_token: id.to_string(),
            transaction_hash: format!("tx_{id}"),
            source_account: source.to_string(),
            operation_type: "account_merge".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            account: Some(source.to_string()),
            into: into.map(ToString::to_string),
            amount: None,
        }
    }

    fn payment_op(id: &str, source: &str) -> HorizonOperation {
        HorizonOperation {
            id: id.to_string(),
            paging_token: id.to_string(),
            transaction_hash: format!("tx_{id}"),
            source_account: source.to_string(),
            operation_type: "payment".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            account: None,
            into: None,
            amount: Some("100.0".to_string()),
        }
    }

    #[tokio::test]
    async fn detects_and_persists_account_merge_from_fixture_operations() {
        let detector = setup_detector().await;

        let ops = vec![
            payment_op("op-1", "GACCOUNT_A"),
            merge_op("op-2", "GACCOUNT_A", Some("GACCOUNT_B")),
            merge_op("op-3", "GACCOUNT_X", None), // missing destination, should be skipped
        ];

        let inserted = detector
            .process_operations(100, &ops)
            .await
            .expect("process fixture ops");
        assert_eq!(inserted, 1);

        // Reprocessing the same operations should be idempotent.
        let inserted_again = detector
            .process_operations(100, &ops)
            .await
            .expect("reprocess fixture ops");
        assert_eq!(inserted_again, 0);

        let resolution = detector
            .resolve_lineage("GACCOUNT_A")
            .await
            .expect("resolve lineage");
        assert_eq!(resolution.surviving_account, "GACCOUNT_B");
        assert_eq!(resolution.chain, vec!["GACCOUNT_A", "GACCOUNT_B"]);
    }

    #[tokio::test]
    async fn resolves_chained_merges_a_to_b_to_c() {
        let detector = setup_detector().await;

        let ledger1_ops = vec![merge_op("op-10", "GACCOUNT_A", Some("GACCOUNT_B"))];
        let ledger2_ops = vec![merge_op("op-20", "GACCOUNT_B", Some("GACCOUNT_C"))];

        assert_eq!(
            detector
                .process_operations(200, &ledger1_ops)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            detector
                .process_operations(201, &ledger2_ops)
                .await
                .unwrap(),
            1
        );

        let res_a = detector.resolve_lineage("GACCOUNT_A").await.unwrap();
        assert_eq!(res_a.surviving_account, "GACCOUNT_C");
        assert_eq!(res_a.chain, vec!["GACCOUNT_A", "GACCOUNT_B", "GACCOUNT_C"]);
        assert!(!res_a.cycle_detected);

        let res_b = detector.resolve_lineage("GACCOUNT_B").await.unwrap();
        assert_eq!(res_b.surviving_account, "GACCOUNT_C");

        let merged_into_c = detector.merged_into("GACCOUNT_C").await.unwrap();
        let sources: Vec<&str> = merged_into_c
            .iter()
            .map(|e| e.merged_from.as_str())
            .collect();
        assert!(sources.contains(&"GACCOUNT_A"));
        assert!(sources.contains(&"GACCOUNT_B"));
    }
}
