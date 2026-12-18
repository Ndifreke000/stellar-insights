use anyhow::Result;
use chrono::Utc;
use rust_decimal::prelude::*;
use rust_decimal::Decimal;
use sqlx::{Pool, Sqlite};
use std::str::FromStr;
use std::sync::Arc;
use tracing::info;

use crate::models::{
    LiquidityPool, LiquidityPoolSnapshot, LiquidityPoolStats, LpReturnsAnalytics, LpSnapshotReturn,
};
use crate::rpc::StellarRpcClientTrait;
use crate::services::price_feed::PriceFeedClient;

pub struct LiquidityPoolAnalyzer {
    pool: Pool<Sqlite>,
    rpc_client: Arc<dyn StellarRpcClientTrait>,
    price_feed: Option<Arc<PriceFeedClient>>,
}

impl LiquidityPoolAnalyzer {
    #[must_use]
    pub fn new(pool: Pool<Sqlite>, rpc_client: Arc<dyn StellarRpcClientTrait>) -> Self {
        Self {
            pool,
            rpc_client,
            price_feed: None,
        }
    }

    #[must_use]
    pub fn with_price_feed(
        pool: Pool<Sqlite>,
        rpc_client: Arc<dyn StellarRpcClientTrait>,
        price_feed: Arc<PriceFeedClient>,
    ) -> Self {
        Self {
            pool,
            rpc_client,
            price_feed: Some(price_feed),
        }
    }

    // ========================================================================
    // Sync from Horizon
    // ========================================================================

    /// Fetch liquidity pools from Horizon and upsert into the database.
    /// Returns the number of pools synced.
    ///
    /// Earliest snapshot reserves for IL are loaded once up front (#1868)
    /// instead of one DB query per pool inside the sync loop. Horizon still
    /// requires per-pool trade fetches (no bulk trades endpoint).
    pub async fn sync_pools(&self) -> Result<u64> {
        let horizon_pools = self
            .rpc_client
            .fetch_liquidity_pools(50, None)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut count = 0u64;

        let initial_reserves = self.load_earliest_snapshot_reserves().await?;

        for hp in &horizon_pools {
            // Defensive guard: Horizon has been observed returning pools with fewer
            // than 2 reserves on mainnet (regression: issue_reserve_offbyone).
            // Skip rather than panic with an out-of-bounds index.
            if hp.reserves.len() < 2 {
                tracing::warn!(
                    pool_id = %hp.id,
                    reserve_count = hp.reserves.len(),
                    "Skipping pool with insufficient reserves (expected >= 2)"
                );
                continue;
            }

            let (primary_reserve_code, primary_reserve_issuer) =
                Self::parse_asset(&hp.reserves[0].asset);
            let (secondary_reserve_code, secondary_reserve_issuer) =
                Self::parse_asset(&hp.reserves[1].asset);
            let primary_reserve =
                Decimal::from_str(&hp.reserves[0].amount).unwrap_or(Decimal::ZERO);
            let secondary_reserve =
                Decimal::from_str(&hp.reserves[1].amount).unwrap_or(Decimal::ZERO);
            // Convert to f64 for storage/compatibility (still used in DB columns)
            let primary_reserve_f64 = primary_reserve.to_f64().unwrap_or(0.0);
            let secondary_reserve_f64 = secondary_reserve.to_f64().unwrap_or(0.0);

            // Value reserves using price feed, falling back to implied pool price when one side is unpriced.
            let (price_a_usd, price_b_usd) = if let Some(ref feed) = self.price_feed {
                let asset_a_key = Self::asset_price_key(
                    &primary_reserve_code,
                    primary_reserve_issuer.as_deref(),
                );
                let asset_b_key = Self::asset_price_key(
                    &secondary_reserve_code,
                    secondary_reserve_issuer.as_deref(),
                );
                (
                    feed.get_price_opt(&asset_a_key).await,
                    feed.get_price_opt(&asset_b_key).await,
                )
            } else {
                (None, None)
            };

            let total_value_usd_f64 = compute_pool_tvl_usd(
                primary_reserve_f64,
                price_a_usd,
                secondary_reserve_f64,
                price_b_usd,
            );

            // Compute volume from recent trades
            let trades = self
                .rpc_client
                .fetch_pool_trades(&hp.id, 100)
                .await
                .unwrap_or_default();
            let volume_24h_usd: f64 = trades
                .iter()
                .map(|t| {
                    t.base_amount.parse::<f64>().unwrap_or(0.0)
                        + t.counter_amount.parse::<f64>().unwrap_or(0.0)
                })
                .sum();

            let trade_count_24h = trades.len() as i32;

            // Compute fees earned (fee_bp basis points applied to volume)
            let fee_rate = f64::from(hp.fee_bp) / 10_000.0;
            let fees_earned_24h = volume_24h_usd * fee_rate;

            // Compute APY: annualize daily fees relative to TVL
            let apy = if total_value_usd_f64 > 0.0 {
                (fees_earned_24h / total_value_usd_f64) * 365.0 * 100.0
            } else {
                0.0
            };

            let il = match initial_reserves.get(&hp.id) {
                Some((initial_base, initial_quote)) => Self::compute_impermanent_loss(
                    *initial_base,
                    *initial_quote,
                    primary_reserve_f64,
                    secondary_reserve_f64,
                ),
                None => 0.0,
            };

            let now = Utc::now();

            sqlx::query(
                r"
                INSERT INTO liquidity_pools (
                    pool_id, pool_type, fee_bp, total_trustlines, total_shares,
                    reserve_a_asset_code, reserve_a_asset_issuer, reserve_a_amount,
                    reserve_b_asset_code, reserve_b_asset_issuer, reserve_b_amount,
                    total_value_usd, volume_24h_usd, fees_earned_24h_usd, apy,
                    impermanent_loss_pct, trade_count_24h, last_synced_at, created_at, updated_at
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20)
                ON CONFLICT (pool_id) DO UPDATE SET
                    total_trustlines = excluded.total_trustlines,
                    total_shares = excluded.total_shares,
                    reserve_a_amount = excluded.reserve_a_amount,
                    reserve_b_amount = excluded.reserve_b_amount,
                    total_value_usd = excluded.total_value_usd,
                    volume_24h_usd = excluded.volume_24h_usd,
                    fees_earned_24h_usd = excluded.fees_earned_24h_usd,
                    apy = excluded.apy,
                    impermanent_loss_pct = excluded.impermanent_loss_pct,
                    trade_count_24h = excluded.trade_count_24h,
                    last_synced_at = excluded.last_synced_at,
                    updated_at = excluded.updated_at
                ",
            )
            .bind(&hp.id)
            .bind(&hp.pool_type)
            .bind(hp.fee_bp as i32)
            .bind(hp.total_trustlines as i32)
            .bind(&hp.total_shares)
            .bind(&primary_reserve_code)
            .bind(&primary_reserve_issuer)
            .bind(primary_reserve_f64)
            .bind(&secondary_reserve_code)
            .bind(&secondary_reserve_issuer)
            .bind(secondary_reserve_f64)
            .bind(total_value_usd_f64)
            .bind(volume_24h_usd)
            .bind(fees_earned_24h)
            .bind(apy)
            .bind(il)
            .bind(trade_count_24h)
            .bind(now)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await?;

            count += 1;
        }

        if count > 0 {
            info!("Synced {} liquidity pools from Horizon", count);
        }

        Ok(count)
    }

    /// Take a snapshot of all current pools for historical tracking.
    ///
    /// Uses a single multi-row `INSERT` so query count does not scale with
    /// the number of pools (#1868).
    pub async fn take_snapshots(&self) -> Result<u64> {
        let pools = self.get_all_pools().await?;
        if pools.is_empty() {
            return Ok(0);
        }

        let now = Utc::now();
        let mut query_builder = sqlx::QueryBuilder::new(
            r"
            INSERT INTO liquidity_pool_snapshots (
                pool_id, reserve_a_amount, reserve_b_amount, total_value_usd,
                volume_usd, fees_usd, apy, impermanent_loss_pct, trade_count, snapshot_at
            )
            ",
        );

        query_builder.push_values(&pools, |mut b, pool| {
            b.push_bind(&pool.pool_id)
                .push_bind(pool.reserve_a_amount)
                .push_bind(pool.reserve_b_amount)
                .push_bind(pool.total_value_usd)
                .push_bind(pool.volume_24h_usd)
                .push_bind(pool.fees_earned_24h_usd)
                .push_bind(pool.apy)
                .push_bind(pool.impermanent_loss_pct)
                .push_bind(pool.trade_count_24h)
                .push_bind(now);
        });

        let result = query_builder.build().execute(&self.pool).await?;
        let count = result.rows_affected();

        if count > 0 {
            info!("Created {} liquidity pool snapshots", count);
        }
        Ok(count)
    }

    // ========================================================================
    // Query Methods
    // ========================================================================

    /// Get all pools from the database
    pub async fn get_all_pools(&self) -> Result<Vec<LiquidityPool>> {
        let pools = sqlx::query_as::<_, LiquidityPool>(
            "SELECT * FROM liquidity_pools ORDER BY total_value_usd DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(pools)
    }

    /// Get a single pool by ID with its historical snapshots
    pub async fn get_pool_detail(
        &self,
        pool_id: &str,
    ) -> Result<(LiquidityPool, Vec<LiquidityPoolSnapshot>)> {
        let pool =
            sqlx::query_as::<_, LiquidityPool>("SELECT * FROM liquidity_pools WHERE pool_id = $1")
                .bind(pool_id)
                .fetch_one(&self.pool)
                .await?;

        let snapshots = self.get_pool_snapshots(pool_id, 100).await?;

        Ok((pool, snapshots))
    }

    /// Compute detailed LP return analytics (fee APR, IL, and net APR) for a pool (#2820).
    pub async fn get_lp_returns_analytics(&self, pool_id: &str) -> Result<LpReturnsAnalytics> {
        let (pool, snapshots) = self.get_pool_detail(pool_id).await?;

        let fee_income_24h_usd = pool.fees_earned_24h_usd;
        let fee_apr = pool.apy;
        let il_pct = pool.impermanent_loss_pct;
        let net_apr = fee_apr - il_pct;

        // Earliest reserves for price ratio comparison
        let (initial_reserve_a, initial_reserve_b) = if let Some(earliest) = snapshots.last() {
            (earliest.reserve_a_amount, earliest.reserve_b_amount)
        } else {
            (pool.reserve_a_amount, pool.reserve_b_amount)
        };

        let initial_price_ratio = if initial_reserve_a > 0.0 {
            initial_reserve_b / initial_reserve_a
        } else {
            1.0
        };

        let current_price_ratio = if pool.reserve_a_amount > 0.0 {
            pool.reserve_b_amount / pool.reserve_a_amount
        } else {
            1.0
        };

        // Estimate 7d and 30d fees from historical snapshots if available
        let mut fee_income_7d_usd = 0.0;
        let mut fee_income_30d_usd = 0.0;
        let now = Utc::now();

        for s in &snapshots {
            let days_ago = (now - s.snapshot_at).num_days();
            if days_ago <= 7 {
                fee_income_7d_usd += s.fees_usd;
            }
            if days_ago <= 30 {
                fee_income_30d_usd += s.fees_usd;
            }
        }

        if fee_income_7d_usd == 0.0 {
            fee_income_7d_usd = fee_income_24h_usd * 7.0;
        }
        if fee_income_30d_usd == 0.0 {
            fee_income_30d_usd = fee_income_24h_usd * 30.0;
        }

        // HODL value vs LP value: LP value / (1 - IL/100)
        let pool_value_usd = pool.total_value_usd;
        let hodl_factor = if il_pct < 99.0 {
            1.0 - (il_pct / 100.0)
        } else {
            0.01
        };
        let hodl_value_usd = if hodl_factor > 0.0 {
            pool_value_usd / hodl_factor
        } else {
            pool_value_usd
        };

        // Historical snapshot returns
        let mut cumulative_fees = 0.0;
        let mut historical_returns: Vec<LpSnapshotReturn> = Vec::new();

        // Traverse chronological (reverse order from desc)
        for s in snapshots.iter().rev() {
            cumulative_fees += s.fees_usd;
            let snap_net_apr = s.apy - s.impermanent_loss_pct;
            historical_returns.push(LpSnapshotReturn {
                snapshot_at: s.snapshot_at,
                fee_apr: s.apy,
                impermanent_loss_pct: s.impermanent_loss_pct,
                net_apr: snap_net_apr,
                cumulative_fees_usd: cumulative_fees,
            });
        }

        Ok(LpReturnsAnalytics {
            pool_id: pool.pool_id,
            fee_apr,
            impermanent_loss_pct: il_pct,
            net_apr,
            fee_income_24h_usd,
            fee_income_7d_usd,
            fee_income_30d_usd,
            price_source: "horizon_dex_reserves".to_string(),
            initial_price_ratio,
            current_price_ratio,
            hodl_value_usd,
            pool_value_usd,
            historical_returns,
        })
    }

    /// Get pool snapshots for historical charts
    pub async fn get_pool_snapshots(
        &self,
        pool_id: &str,
        limit: i64,
    ) -> Result<Vec<LiquidityPoolSnapshot>> {
        let snapshots = sqlx::query_as::<_, LiquidityPoolSnapshot>(
            r"
            SELECT * FROM liquidity_pool_snapshots
            WHERE pool_id = $1
            ORDER BY snapshot_at DESC
            LIMIT $2
            ",
        )
        .bind(pool_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(snapshots)
    }

    /// Get pools ranked by a specific metric
    pub async fn get_pool_rankings(&self, sort_by: &str, limit: i64) -> Result<Vec<LiquidityPool>> {
        // Map sort_by to safe column names and sort direction
        // This avoids dynamic SQL string building while allowing flexible sorting
        let order_clause = match sort_by {
            "apy" => "apy DESC",
            "volume" => "volume_24h_usd DESC",
            "fees" => "fees_earned_24h_usd DESC",
            "tvl" => "total_value_usd DESC",
            "il" => "impermanent_loss_pct ASC",
            _ => "apy DESC",
        };

        // Use a prepared statement with bound parameter for the LIMIT
        // The order_clause is a controlled enum-like pattern, not user input
        let query = "SELECT * FROM liquidity_pools ORDER BY {order_clause} LIMIT $1";

        // Replace {order_clause} in the query string (safe because order_clause is controlled)
        let query = query.replace("{order_clause}", order_clause);

        let pools = sqlx::query_as::<_, LiquidityPool>(sqlx::AssertSqlSafe(query.as_str()))
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;

        Ok(pools)
    }

    /// Get aggregate pool statistics
    pub async fn get_pool_stats(&self) -> Result<LiquidityPoolStats> {
        let row: (i64, f64, f64, f64, f64, f64) = sqlx::query_as(
            r"
            SELECT
                COUNT(*) as total_pools,
                COALESCE(SUM(total_value_usd), 0.0) as total_tvl,
                COALESCE(SUM(volume_24h_usd), 0.0) as total_volume,
                COALESCE(SUM(fees_earned_24h_usd), 0.0) as total_fees,
                COALESCE(AVG(apy), 0.0) as avg_apy,
                COALESCE(AVG(impermanent_loss_pct), 0.0) as avg_il
            FROM liquidity_pools
            ",
        )
        .fetch_one(&self.pool)
        .await?;

        Ok(LiquidityPoolStats {
            total_pools: row.0,
            total_liquidity_usd: row.1,
            avg_pool_size_usd: row.1 / row.0.max(1) as f64,
            total_value_locked_usd: row.1,
            total_volume_24h_usd: row.2,
            total_fees_24h_usd: row.3,
            avg_apy: row.4,
            avg_impermanent_loss: row.5,
        })
    }

    // ========================================================================
    // Computation Helpers
    // ========================================================================

    /// Compute impermanent loss given initial and current reserves.
    /// IL = 2 * `sqrt(price_ratio)` / (1 + `price_ratio`) - 1
    /// where `price_ratio` = (`current_base_reserve/current_quote_reserve`) / (`initial_base_reserve/initial_quote_reserve`)
    ///
    /// Uses `Decimal` for precision to avoid off-by-one flooring on low-liquidity pools.
    #[must_use]
    pub fn compute_impermanent_loss(
        initial_base_reserve: f64,
        initial_quote_reserve: f64,
        current_base_reserve: f64,
        current_quote_reserve: f64,
    ) -> f64 {
        // Use Decimal for precision arithmetic
        let init_base = Decimal::from_f64(initial_base_reserve).unwrap_or(Decimal::ZERO);
        let init_quote = Decimal::from_f64(initial_quote_reserve).unwrap_or(Decimal::ZERO);
        let curr_base = Decimal::from_f64(current_base_reserve).unwrap_or(Decimal::ZERO);
        let curr_quote = Decimal::from_f64(current_quote_reserve).unwrap_or(Decimal::ZERO);

        if init_base.is_zero()
            || init_quote.is_zero()
            || curr_base.is_zero()
            || curr_quote.is_zero()
        {
            return 0.0;
        }

        // Compute ratios using Decimal
        let initial_ratio = init_base / init_quote;
        let current_ratio = curr_base / curr_quote;
        let price_ratio = current_ratio / initial_ratio;

        // Convert back to f64 for sqrt (rust_decimal math ops require "maths" feature)
        let price_ratio_f64 = price_ratio.to_f64().unwrap_or(0.0);
        if price_ratio_f64 <= 0.0 {
            return 0.0;
        }

        let sqrt_ratio = price_ratio_f64.sqrt();
        let il = 2.0 * sqrt_ratio / (1.0 + price_ratio_f64) - 1.0;

        // IL is typically negative (representing loss), return as positive percentage
        (il.abs()) * 100.0
    }

    /// Look up the earliest snapshot for a pool to use as "initial" reserves.
    #[allow(dead_code)] // retained for single-pool callers; sync uses batch load
    async fn compute_impermanent_loss_for_pool(
        &self,
        pool_id: &str,
        current_base_reserve: f64,
        current_quote_reserve: f64,
    ) -> f64 {
        let initial = sqlx::query_as::<_, (f64, f64)>(
            r"
            SELECT reserve_a_amount, reserve_b_amount
            FROM liquidity_pool_snapshots
            WHERE pool_id = $1
            ORDER BY snapshot_at ASC
            LIMIT 1
            ",
        )
        .bind(pool_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();

        match initial {
            Some((initial_base_reserve, initial_quote_reserve)) => Self::compute_impermanent_loss(
                initial_base_reserve,
                initial_quote_reserve,
                current_base_reserve,
                current_quote_reserve,
            ),
            None => 0.0, // No historical data yet
        }
    }

    /// Batch-load earliest snapshot reserves for all pools (avoids N+1 in sync).
    async fn load_earliest_snapshot_reserves(
        &self,
    ) -> Result<std::collections::HashMap<String, (f64, f64)>> {
        let rows = sqlx::query_as::<_, (String, f64, f64)>(
            r"
            SELECT s.pool_id, s.reserve_a_amount, s.reserve_b_amount
            FROM liquidity_pool_snapshots s
            INNER JOIN (
                SELECT pool_id, MIN(snapshot_at) AS min_at
                FROM liquidity_pool_snapshots
                GROUP BY pool_id
            ) earliest
              ON s.pool_id = earliest.pool_id
             AND s.snapshot_at = earliest.min_at
            ",
        )
        .fetch_all(&self.pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|(pool_id, a, b)| (pool_id, (a, b)))
            .collect())
    }

    /// Parse a Horizon asset string ("native" or "CODE:ISSUER")
    fn parse_asset(asset_str: &str) -> (String, Option<String>) {
        if asset_str == "native" {
            ("XLM".to_string(), None)
        } else if let Some((code, issuer)) = asset_str.split_once(':') {
            (code.to_string(), Some(issuer.to_string()))
        } else {
            (asset_str.to_string(), None)
        }
    }

    fn asset_price_key(code: &str, issuer: Option<&str>) -> String {
        match issuer {
            Some(iss) if !iss.is_empty() => format!("{code}:{iss}"),
            _ => code.to_string(),
        }
    }
}

/// Compute a liquidity pool's TVL in USD from reserve amounts and optional USD prices.
///
/// - When both sides have positive USD prices, TVL is `reserve_a * price_a + reserve_b * price_b`.
/// - When only one side is priced, falls back to the constant-product AMM implied price for the
///   other side (`2.0 * priced_reserve * price`).
/// - When neither side is priced (or reserves are non-positive), returns `0.0`.
#[must_use]
pub fn compute_pool_tvl_usd(
    reserve_a: f64,
    price_a_usd: Option<f64>,
    reserve_b: f64,
    price_b_usd: Option<f64>,
) -> f64 {
    let valid_a = price_a_usd.filter(|p| p.is_finite() && *p > 0.0);
    let valid_b = price_b_usd.filter(|p| p.is_finite() && *p > 0.0);
    let res_a = if reserve_a.is_finite() && reserve_a > 0.0 {
        reserve_a
    } else {
        0.0
    };
    let res_b = if reserve_b.is_finite() && reserve_b > 0.0 {
        reserve_b
    } else {
        0.0
    };

    match (valid_a, valid_b) {
        (Some(pa), Some(pb)) => res_a * pa + res_b * pb,
        (Some(pa), None) => {
            if res_b > 0.0 {
                2.0 * res_a * pa
            } else {
                res_a * pa
            }
        }
        (None, Some(pb)) => {
            if res_a > 0.0 {
                2.0 * res_b * pb
            } else {
                res_b * pb
            }
        }
        (None, None) => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tvl_uses_both_prices_when_available() {
        // 10,000 XLM @ $0.12 + 1,200 USDC @ $1.00 = $2,400.00
        let tvl = compute_pool_tvl_usd(10_000.0, Some(0.12), 1_200.0, Some(1.0));
        assert!((tvl - 2_400.0).abs() < 1e-6);
    }

    #[test]
    fn tvl_falls_back_to_implied_price_when_side_b_unpriced() {
        // 5,000 USDC @ $1.00 paired with unpriced token => implied TVL = $10,000.00
        let tvl = compute_pool_tvl_usd(5_000.0, Some(1.0), 250_000.0, None);
        assert!((tvl - 10_000.0).abs() < 1e-6);
    }

    #[test]
    fn tvl_falls_back_to_implied_price_when_side_a_unpriced() {
        // Unpriced token paired with 2,500 XLM @ $0.20 => implied TVL = $1,000.00
        let tvl = compute_pool_tvl_usd(1_000_000.0, None, 2_500.0, Some(0.20));
        assert!((tvl - 1_000.0).abs() < 1e-6);
    }

    #[test]
    fn tvl_returns_zero_when_neither_side_is_priced() {
        let tvl = compute_pool_tvl_usd(10_000.0, None, 10_000.0, None);
        assert!((tvl - 0.0).abs() < 1e-6);
    }

    #[test]
    fn tvl_handles_zero_and_negative_inputs_safely() {
        assert!((compute_pool_tvl_usd(0.0, Some(1.0), 0.0, Some(1.0)) - 0.0).abs() < 1e-6);
        assert!((compute_pool_tvl_usd(-100.0, Some(1.0), 500.0, Some(2.0)) - 1_000.0).abs() < 1e-6);
        assert!((compute_pool_tvl_usd(100.0, Some(-1.0), 500.0, Some(0.0)) - 0.0).abs() < 1e-6);
    }
}
