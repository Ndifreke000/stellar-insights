# Incomplete Features

Tracking document for issue #2326: backend features that were stubbed or hard-coded. Re-checked against the code; update this table as items close.

## Status

| # | Feature | File | Status |
|---|---------|------|--------|
| 1 | Transaction signing and submission | `backend/src/api/transactions.rs`, `backend/src/multisig.rs` | **Done.** Signatures are verified against the network-bound transaction hash, attached to the envelope and submitted to Horizon (see [MULTISIG_COORDINATION_SERVICE.md](services/MULTISIG_COORDINATION_SERVICE.md)) |
| 2 | SEP-10 challenge generation | `backend/src/auth/sep10_simple.rs` (`generate_challenge`) | **Done** |
| 3 | SEP-10 signature verification | `backend/src/auth/sep10_simple.rs` (`verify_challenge`, `verify_client_signatures`) | **Done** |
| 4 | Slippage from market data | `backend/src/api/cost_calculator.rs` | **Done.** Slippage comes from Horizon `/paths/strict-send`, with a short-lived cache |
| 5 | Configurable anchor alert thresholds | `backend/src/services/anchor_monitor.rs` | **Partial.** Success-rate drop is configurable via `ANCHOR_ALERT_SUCCESS_RATE_DROP_THRESHOLD` (default 10 points). The latency threshold is still hard-coded (alert when settlement time exceeds 1.5x the previous value); no per-anchor overrides |
| 6 | Premium rate-limit tier | `backend/src/rate_limit.rs` | **Open.** `ClientTier::Premium` exists and has a limit (1000), but `ClientIdentifier::tier()` only returns `Anonymous` or `Authenticated`, so no client is ever classified as premium |
| 7 | ML training data | `backend/src/ml.rs` | **Removed.** The synthetic-data ML module was deleted; payment predictions are based on observed corridor data |
| 8 | ML corridor liquidity features | `backend/src/ml.rs` | **Removed** (as above) |
| 9 | Analytics dashboard time series | `backend/src/api/analytics_dashboard.rs` | **Done.** Built from observed hourly volume in the database |
| 10 | Alert delivery retry and persistence | `backend/src/services/alert_service.rs` | **Open.** Delivery is still fire-and-forget (log, Slack webhook); failed deliveries are not stored or retried |

## Open work

### 5. Anchor alert thresholds

- Make the latency multiplier configurable alongside `ANCHOR_ALERT_SUCCESS_RATE_DROP_THRESHOLD`.
- Optional: per-anchor overrides stored in the database.

### 6. Premium tier

- Decide how a client becomes premium (API key scope or subscription record), then return `ClientTier::Premium` from tier resolution.
- If a database lookup is needed, cache the result with a TTL so the rate limiter does not query on every request, and fall back to `Authenticated` on error.

### 10. Alert delivery

- Persist alerts before delivery and retry failed channels with exponential backoff.
- Record delivery attempts and alert when a critical alert cannot be delivered.
