# Stellar Insights

Stellar Insights is a platform for analyzing Stellar network data, providing insights into assets, anchors, and payment corridors.

## Repository Structure

- `backend/` — Rust API server (SQLite created on first start)
- `frontend/` — Next.js web application
- `sdk/` — TypeScript and Python SDKs
- `contracts/` — Soroban smart contracts

## Contracts

The `contracts/` workspace builds and tests only the live, deployed contracts. Legacy contracts that are no longer deployed are kept for reference under `contracts/archive/` and are excluded from the Cargo workspace, so `cargo test --workspace` does not build or test them. See [`contracts/archive/README.md`](contracts/archive/README.md) for details.

```bash
cd contracts && cargo test --workspace
```

## Stellar TOML Fetching

When resolving anchor metadata from remote `stellar.toml` files, the backend enforces bounded fetches to protect workers from oversized or slow responses:

- **Body size cap:** responses larger than 100 KB are rejected.
- **Timeouts:** short connect and read timeouts are applied to every remote fetch.
- **Caching:** `Cache-Control: max-age` is honored, clamped between a minimum and maximum TTL so stale or overly aggressive caching is avoided.

## RPC Provider Selection

The backend's RPC provider pool scores providers by health instead of selecting them round-robin:

- **EWMA metrics:** each provider tracks an exponentially weighted moving average of latency and error rate.
- **Weighted selection:** healthy, low-latency providers receive proportionally more traffic; slow or failing providers are deprioritized.
- **Observability:** per-provider health metrics (latency, error rate, weight) are exposed for monitoring.

## Cost Calculator

Cost estimates are derived from live Horizon `fee_stats` rather than fixed fee assumptions:

- **Live fee stats:** the calculator fetches `fee_stats` from Horizon and uses the reported base fee and surge-pricing percentiles.
- **Surge pricing:** fee percentiles (p50/p90/p99) are modeled so estimates rise when network fees spike.
- **Fallback:** if Horizon is unavailable, the calculator falls back to conservative defaults.

## Search API

Asset search ranks results instead of returning raw substring matches:

- **Ranking:** results are ordered by verification status, trading volume, and exact-match quality, so a verified asset like `USDC` ranks first.
- **Issuer and domain search:** queries can match an issuer prefix or an asset's home domain in addition to the asset code.
- **Match reason:** each result includes the reason it matched (e.g. exact code, issuer prefix, home domain) so clients can explain and filter results.

## Corridor Insights

Corridor success rates are reported with their sample size and a Wilson score confidence interval:

- **Sample size:** each corridor includes the number of payments the success rate is based on, so a 99% rate from 3 payments is distinguishable from one based on 3,000.
- **Wilson interval:** success rates include a Wilson score confidence interval (`success_rate_ci_low` / `success_rate_ci_high`), which stays within 0–100% and widens for small samples.
- **Low-confidence badge:** the UI flags corridors with small samples or wide intervals so users can judge reliability at a glance.

## API

Try the core preflight endpoint:

```bash
git clone https://github.com/Ndifreke000/stellar-insights.git
cd stellar-insights
# backend (Rust, SQLite created on first start)
cd backend && cp .env.example .env && cargo run
cargo test
# frontend
cd ../frontend && npm install && npm run dev
# SDKs
cd ../sdk/typescript && npm install && npm test
cd ../python && pip install -e .[dev] && pytest
# contracts
cd ../../contracts && cargo test --workspace
```

(Port per your `.env`.)

## Contributing

See the issue tracker for open tasks. Run `cargo test` in `backend/` before submitting a PR.

## License

MIT — see [`LICENSE`](LICENSE) for details.

## Handsoff notes

<!-- handsoff-issue-2883 -->
- #2883: Notification center: unified inbox across alerts, digests and system notices

<!-- handsoff-issue-3040 -->
- #3040: GraphQL: query depth and complexity limits

<!-- handsoff-issue-3057 -->
- #3057: Contract: bound `verify_range` to avoid exceeding resource limits

<!-- handsoff-issue-3058 -->
- #3058: Contract: two-step submitter rotation tests and docs
