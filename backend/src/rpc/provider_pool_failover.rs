//! `StellarRpcClientTrait` for [`FailoverRpcClient`]: every call is routed
//! through the provider pool. Split out of `provider_pool.rs` (#2775 size cap).

use super::*;

#[async_trait::async_trait]
impl StellarRpcClientTrait for FailoverRpcClient {
    fn network_config(&self) -> &NetworkConfig {
        &self.network_config
    }
    async fn check_health(&self) -> Result<HealthResponse, RpcError> {
        self.pool
            .execute(|i| {
                let c = self.clients[i].clone();
                let pool = self.pool.clone();
                async move {
                    let h = c.check_health().await?;
                    pool.record_latest_ledger(i, h.latest_ledger);
                    Ok(h)
                }
            })
            .await
    }
    async fn fetch_latest_ledger(&self) -> Result<LedgerInfo, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_latest_ledger())
            .await
    }
    async fn fetch_ledger_by_sequence(&self, sequence: u64) -> Result<LedgerInfo, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_ledger_by_sequence(sequence))
            .await
    }
    async fn fetch_ledgers(
        &self,
        start_ledger: Option<u64>,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<GetLedgersResult, RpcError> {
        self.pool
            .execute(|i| {
                let c = self.clients[i].clone();
                let pool = self.pool.clone();
                async move {
                    let r = c.fetch_ledgers(start_ledger, limit, cursor).await?;
                    pool.record_latest_ledger(i, r.latest_ledger);
                    Ok(r)
                }
            })
            .await
    }
    async fn fetch_transactions_for_ledger(
        &self,
        ledger_sequence: u64,
    ) -> Result<Vec<HorizonTransaction>, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_transactions_for_ledger(ledger_sequence))
            .await
    }
    async fn fetch_payments_for_ledger(
        &self,
        ledger_sequence: u64,
    ) -> Result<Vec<Payment>, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_payments_for_ledger(ledger_sequence))
            .await
    }
    async fn fetch_account_payments(
        &self,
        account_id: &str,
        limit: u32,
    ) -> Result<Vec<Payment>, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_account_payments(account_id, limit))
            .await
    }
    async fn fetch_all_account_payments(
        &self,
        account_id: &str,
        limit: Option<u32>,
    ) -> Result<Vec<Payment>, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_all_account_payments(account_id, limit))
            .await
    }
    async fn fetch_operations_for_ledger(
        &self,
        ledger_sequence: u64,
    ) -> Result<Vec<HorizonOperation>, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_operations_for_ledger(ledger_sequence))
            .await
    }
    async fn fetch_trades(&self, limit: u32, cursor: Option<&str>) -> Result<Vec<Trade>, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_trades(limit, cursor))
            .await
    }
    async fn fetch_order_book(
        &self,
        selling_asset: &crate::rpc::stellar::Asset,
        buying_asset: &crate::rpc::stellar::Asset,
        limit: u32,
    ) -> Result<OrderBook, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_order_book(selling_asset, buying_asset, limit))
            .await
    }
    async fn fetch_liquidity_pools(
        &self,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<Vec<HorizonLiquidityPool>, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_liquidity_pools(limit, cursor))
            .await
    }
    async fn fetch_pool_trades(&self, pool_id: &str, limit: u32) -> Result<Vec<Trade>, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_pool_trades(pool_id, limit))
            .await
    }
    async fn fetch_assets(
        &self,
        limit: u32,
        sponsored: bool,
    ) -> Result<Vec<HorizonAsset>, RpcError> {
        self.pool
            .execute(|i| self.clients[i].fetch_assets(limit, sponsored))
            .await
    }
}
