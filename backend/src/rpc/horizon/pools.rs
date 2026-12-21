//! Horizon liquidity pool, asset and anchor-metric endpoints.

use crate::observability::tracing::inject_trace_context;
use crate::rpc::error::RpcError;
use crate::rpc::metrics;
use crate::rpc::stellar::*;
use std::fmt::Write;
use uuid::Uuid;

impl StellarRpcClient {
    // ============================================================================
    // Liquidity Pool Methods
    // ============================================================================

    /// Fetch liquidity pools from Horizon API
    pub async fn fetch_liquidity_pools(
        &self,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<Vec<HorizonLiquidityPool>, RpcError> {
        if self.mock_mode {
            return Ok(crate::rpc::mock_stellar::mock_liquidity_pools(limit));
        }

        let result = self
            .execute_with_retry(|| self.fetch_liquidity_pools_internal(limit, cursor))
            .await;

        result.inspect_err(|e| {
            metrics::record_rpc_error(e.error_type_label(), "stellar");
        })
    }

    async fn fetch_liquidity_pools_internal(
        &self,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<Vec<HorizonLiquidityPool>, RpcError> {
        let mut url = format!(
            "{}/liquidity_pools?order=desc&limit={}",
            self.horizon_url, limit
        );

        if let Some(c) = cursor {
            let _ = write!(url, "&cursor={c}");
        }
        let response = inject_trace_context(self.client.get(&url))
            .send()
            .await
            .map_err(|e| RpcError::NetworkError(e.to_string()))?;
        if !response.status().is_success() {
            return Err(map_response_error(response).await);
        }
        let horizon_response: HorizonResponse<HorizonLiquidityPool> = response
            .json()
            .await
            .map_err(|e| RpcError::ParseError(e.to_string()))?;
        Ok(horizon_response
            .embedded
            .map(|e| e.records)
            .unwrap_or_default())
    }

    /// Fetch a single liquidity pool by ID
    pub async fn fetch_liquidity_pool(
        &self,
        pool_id: &str,
    ) -> Result<HorizonLiquidityPool, RpcError> {
        if self.mock_mode {
            let pools = crate::rpc::mock_stellar::mock_liquidity_pools(1);
            let mut pool = pools.into_iter().next().ok_or_else(|| {
                RpcError::ParseError("No mock liquidity pool available".to_string())
            })?;
            pool.id = pool_id.to_string();
            return Ok(pool);
        }

        let result = self
            .execute_with_retry(|| self.fetch_liquidity_pool_internal(pool_id))
            .await;

        result.inspect_err(|e| {
            metrics::record_rpc_error(e.error_type_label(), "stellar");
        })
    }

    async fn fetch_liquidity_pool_internal(
        &self,
        pool_id: &str,
    ) -> Result<HorizonLiquidityPool, RpcError> {
        let url = format!("{}/liquidity_pools/{}", self.horizon_url, pool_id);
        let response = inject_trace_context(self.client.get(&url))
            .send()
            .await
            .map_err(|e| RpcError::NetworkError(e.to_string()))?;
        if !response.status().is_success() {
            return Err(map_response_error(response).await);
        }
        response
            .json()
            .await
            .map_err(|e| RpcError::ParseError(e.to_string()))
    }

    /// Fetch trades for a specific liquidity pool
    pub async fn fetch_pool_trades(
        &self,
        pool_id: &str,
        limit: u32,
    ) -> Result<Vec<Trade>, RpcError> {
        if self.mock_mode {
            return Ok(crate::rpc::mock_stellar::mock_trades(limit));
        }

        let result = self
            .execute_with_retry(|| self.fetch_pool_trades_internal(pool_id, limit))
            .await;

        result.inspect_err(|e| {
            metrics::record_rpc_error(e.error_type_label(), "stellar");
        })
    }

    async fn fetch_pool_trades_internal(
        &self,
        pool_id: &str,
        limit: u32,
    ) -> Result<Vec<Trade>, RpcError> {
        let url = format!(
            "{}/liquidity_pools/{}/trades?order=desc&limit={}",
            self.horizon_url, pool_id, limit
        );
        let response = inject_trace_context(self.client.get(&url))
            .send()
            .await
            .map_err(|e| RpcError::NetworkError(e.to_string()))?;
        if !response.status().is_success() {
            return Err(map_response_error(response).await);
        }
        let horizon_response: HorizonResponse<Trade> = response
            .json()
            .await
            .map_err(|e| RpcError::ParseError(e.to_string()))?;
        Ok(horizon_response
            .embedded
            .map(|e| e.records)
            .unwrap_or_default())
    }

    /// Fetch assets from Horizon API, sorted by rating
    pub async fn fetch_assets(
        &self,
        limit: u32,
        rating_sort: bool,
    ) -> Result<Vec<HorizonAsset>, RpcError> {
        if self.mock_mode {
            return Ok(crate::rpc::mock_stellar::mock_assets(limit));
        }

        let result = self
            .execute_with_retry(|| self.fetch_assets_internal(limit, rating_sort))
            .await;

        result.inspect_err(|e| {
            metrics::record_rpc_error(e.error_type_label(), "stellar");
        })
    }

    async fn fetch_assets_internal(
        &self,
        limit: u32,
        rating_sort: bool,
    ) -> Result<Vec<HorizonAsset>, RpcError> {
        let mut url = format!("{}/assets?limit={}", self.horizon_url, limit);
        if rating_sort {
            url.push_str("&order=desc&sort=rating");
        } else {
            url.push_str("&order=desc");
        }
        let response = inject_trace_context(self.client.get(&url))
            .send()
            .await
            .map_err(|e| RpcError::NetworkError(e.to_string()))?;
        if !response.status().is_success() {
            return Err(map_response_error(response).await);
        }
        let horizon_response: HorizonResponse<HorizonAsset> = response
            .json()
            .await
            .map_err(|e| RpcError::ParseError(e.to_string()))?;
        Ok(horizon_response
            .embedded
            .map(|e| e.records)
            .unwrap_or_default())
    }

    // ============================================================================
    // Anchor metrics (issue #2995)
    // ============================================================================

    /// Number of most recent payments aggregated into anchor metrics.
    pub const ANCHOR_METRICS_WINDOW: u32 = 200;

    /// Compute anchor metrics from the anchor account's most recent Horizon
    /// payments (failed transactions included, so the failure rate is real).
    ///
    /// Goes through `execute_with_retry`, i.e. the client's retry/backoff and
    /// provider failover; callers add the shared RPC circuit breaker on top
    /// (see `api::anchors::get_anchor_metrics_with_rpc`). In mock mode the
    /// same aggregation runs over the mock payment fixtures.
    pub async fn fetch_anchor_metrics(
        &self,
        anchor_id: Uuid,
        stellar_account: &str,
    ) -> Result<crate::api::anchors::AnchorMetrics, RpcError> {
        let payments = if self.mock_mode {
            crate::rpc::mock_stellar::mock_payments(Self::ANCHOR_METRICS_WINDOW)
        } else {
            self.execute_with_retry(|| self.fetch_anchor_payments_internal(stellar_account))
                .await
                .inspect_err(|e| metrics::record_rpc_error(e.error_type_label(), "stellar"))?
        };
        Ok(aggregate_anchor_metrics(
            anchor_id,
            stellar_account,
            &payments,
        ))
    }

    async fn fetch_anchor_payments_internal(
        &self,
        stellar_account: &str,
    ) -> Result<Vec<Payment>, RpcError> {
        let url = format!(
            "{}/accounts/{}/payments?order=desc&limit={}&include_failed=true",
            self.horizon_url,
            stellar_account,
            Self::ANCHOR_METRICS_WINDOW
        );
        let response = inject_trace_context(self.client.get(&url))
            .send()
            .await
            .map_err(|e| RpcError::NetworkError(e.to_string()))?;
        if !response.status().is_success() {
            return Err(map_response_error(response).await);
        }
        let horizon_response: HorizonResponse<Payment> = response
            .json()
            .await
            .map_err(|e| RpcError::ParseError(e.to_string()))?;
        Ok(horizon_response
            .embedded
            .map(|e| e.records)
            .unwrap_or_default())
    }
}

/// Aggregate payment records into anchor metrics.
///
/// When any payment moves an asset issued by the anchor account, only those
/// payments count (the anchor's own assets); otherwise every payment touching
/// the account counts. Volume sums successful payments only; unparseable
/// amounts count as zero volume rather than failing the whole aggregation.
#[must_use]
pub fn aggregate_anchor_metrics(
    anchor_id: Uuid,
    stellar_account: &str,
    payments: &[Payment],
) -> crate::api::anchors::AnchorMetrics {
    let issued_by_anchor = |p: &Payment| p.get_asset_issuer().as_deref() == Some(stellar_account);
    let own_assets_only = payments.iter().any(issued_by_anchor);

    let mut total = 0u64;
    let mut successful = 0u64;
    let mut volume = 0.0f64;
    for p in payments
        .iter()
        .filter(|p| !own_assets_only || issued_by_anchor(p))
    {
        total += 1;
        if p.succeeded() {
            successful += 1;
            volume += p.get_amount().parse::<f64>().unwrap_or(0.0);
        }
    }

    crate::api::anchors::AnchorMetrics {
        anchor_id,
        total_payments: total,
        successful_payments: successful,
        failed_payments: total - successful,
        total_volume: volume,
    }
}

#[cfg(test)]
mod anchor_metrics_tests {
    use super::*;

    const ANCHOR: &str = "GANCHORXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX";

    fn payment(issuer: Option<&str>, amount: &str, ok: Option<bool>) -> Payment {
        serde_json::from_value(serde_json::json!({
            "id": "1",
            "paging_token": "1",
            "transaction_hash": "h",
            "source_account": ANCHOR,
            "destination": "GDEST",
            "asset_type": if issuer.is_some() { "credit_alphanum4" } else { "native" },
            "asset_code": issuer.map(|_| "USDC"),
            "asset_issuer": issuer,
            "amount": amount,
            "created_at": "2026-01-01T00:00:00Z",
            "transaction_successful": ok,
        }))
        .expect("fixture payment")
    }

    #[test]
    fn aggregates_fixture_payments_for_anchor_assets() {
        let id = Uuid::new_v4();
        let payments = vec![
            payment(Some(ANCHOR), "100.5", Some(true)),
            payment(Some(ANCHOR), "50", None),
            payment(Some(ANCHOR), "999", Some(false)),
            // Not the anchor's asset: ignored once anchor assets are present.
            payment(Some("GOTHER"), "1000", Some(true)),
            payment(None, "7", Some(true)),
        ];
        let m = aggregate_anchor_metrics(id, ANCHOR, &payments);
        assert_eq!(m.anchor_id, id);
        assert_eq!(m.total_payments, 3);
        assert_eq!(m.successful_payments, 2);
        assert_eq!(m.failed_payments, 1);
        assert!((m.total_volume - 150.5).abs() < 1e-9);
    }

    #[test]
    fn falls_back_to_all_account_payments_without_anchor_assets() {
        let payments = vec![
            payment(None, "2", Some(true)),
            payment(None, "3", Some(false)),
        ];
        let m = aggregate_anchor_metrics(Uuid::new_v4(), ANCHOR, &payments);
        assert_eq!(
            (m.total_payments, m.successful_payments, m.failed_payments),
            (2, 1, 1)
        );
        assert!((m.total_volume - 2.0).abs() < 1e-9);
    }

    #[test]
    fn empty_history_yields_zero_metrics() {
        let m = aggregate_anchor_metrics(Uuid::new_v4(), ANCHOR, &[]);
        assert_eq!((m.total_payments, m.failed_payments), (0, 0));
        assert_eq!(m.total_volume, 0.0);
    }
}
