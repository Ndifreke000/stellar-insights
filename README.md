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
cd contracts
cargo test --workspace
```

## Transaction builder signing safety

The transaction builder (`/transactions/builder`) shows a decoded preview of the built transaction before anything is signed. The preview renders the transaction XDR as human-readable operations and highlights the network, fee, and destination so users can verify exactly what they are about to sign. Signing is blocked until the user explicitly confirms the preview matches the intended transaction.

## Performance budgets

Frontend JavaScript bundle sizes are enforced per route in CI by `.github/workflows/performance-budget.yml`. The workflow compares built route bundles against the configured budgets and fails when a route exceeds its limit. Pull requests also receive a bundle-size diff report so regressions are visible during review.

Heavy chart libraries are loaded lazily so they do not inflate the initial JavaScript payload for routes that do not need them.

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

### Smoke suite

A fast smoke subset runs on pull requests and is expected to complete in under five minutes:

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

The full suite continues to run nightly via `.github/workflows/e2e-nightly.yml`.

## Continuous integration

Pull requests are gated by the following workflows:

- **Backend CI** (`.github/workflows/backend-ci.yml`): runs `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` in `backend/` on every PR. Cargo dependencies are cached between runs, and the job is configured as a required status check so a failing backend test or lint blocks merge.
- **SDK CI** (`.github/workflows/sdk-ci.yml`): runs the TypeScript and Python SDK test suites on PRs. SDK releases (`.github/workflows/sdk-release.yml`) are gated on this workflow, so a failing SDK test blocks a release.
- **Mobile CI** (`.github/workflows/mobile-ci.yml`): runs lint, type-check, and Jest tests for `mobile/` on PRs.

## Kubernetes resilience

The backend deployment (`k8s/backend/deployment.yaml`) is protected against node drains and single-node failures:

- **PodDisruptionBudget:** `k8s/backend/pdb.yaml` keeps at least one backend pod running during voluntary disruptions such as node drains or cluster upgrades.
- **Anti-affinity:** backend pods use pod anti-affinity so replicas are spread across nodes and zones rather than co-located on a single host.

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
