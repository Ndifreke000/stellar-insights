# Stellar Insights

Stellar Insights (PayRaider) analyses Stellar network data (assets, anchors and payment corridors) and answers one question for payout applications: **is this corridor healthy enough to pay on right now?**

A corridor is a pair of assets, such as USDC to NGN. `GET /api/v1/preflight` checks the recent payments on it and returns a decision, the checks behind it, and healthier corridors to the same asset:

| Decision | What to do |
| --- | --- |
| `proceed` | Pay |
| `caution` | Pay with care, or use a listed alternative |
| `hold` | Use a listed alternative; if there is none, wait |
| `unknown` | No recent payments seen, so no recommendation |

The web app shows the same answer at `/en/prediction`.

## Limits

- The success rate comes from the last 1,000 payments on the network, successful and failed. On mainnet that covers a short window, so a quiet corridor may have few payments or none.
- Failed payments include failed bot trades between two assets, not only people sending money.
- Settlement time and slippage history are not measured. The API returns latency as 0 and the apps show "not measured".
- There is no public hosted API, and the SDKs are not on npm or PyPI yet. Run the backend yourself and use the SDKs from `sdk/`.

## Repository structure

| Path | What it is | Docs |
| --- | --- | --- |
| [`backend/`](backend/) | Rust API server (SQLite, created on first start) | [`backend/docs/`](backend/docs/) |
| [`frontend/`](frontend/) | Next.js web application | [`frontend/docs/`](frontend/docs/) |
| [`mobile/`](mobile/) | React Native app | [`mobile/docs/`](mobile/docs/) |
| [`contracts/`](contracts/) | Soroban smart contracts | [`contracts/docs/`](contracts/docs/) |
| [`sdk/`](sdk/) | TypeScript, React and Python SDKs, MCP server | [`sdk/docs/`](sdk/docs/) |
| [`plugins/`](plugins/) | Claude plugin (MCP server, skill, command) | [`plugins/payraider/`](plugins/payraider/README.md) |
| [`docs/`](docs/) | Project-wide docs: guides, architecture, operations, security, issue notes | [`docs/README.md`](docs/README.md) |
| `k8s/`, `terraform/`, `elk/`, `monitoring/` | Infrastructure reference configs | |
| `scripts/`, `tests/` | Repo-wide scripts and acceptance / chaos / e2e tests | |

## Quick start

You need Rust, Node.js (version in `.nvmrc`) and pnpm (through corepack). Redis is optional for local use.

```bash
git clone https://github.com/Ndifreke000/stellar-insights.git
cd stellar-insights/backend
cp .env.example .env
# replace the two placeholder secrets
sed -i "s|^ENCRYPTION_KEY=.*|ENCRYPTION_KEY=$(openssl rand -hex 32)|" .env
sed -i "s|^JWT_SECRET=.*|JWT_SECRET=$(openssl rand -base64 48)|" .env
cargo run                       # http://localhost:8080
```

On macOS use `sed -i ''` instead of `sed -i`. To run without network access, set `RPC_MOCK_MODE=true` in `.env`; every figure is then sample data.

Ask for a decision:

```bash
curl "http://localhost:8080/api/v1/preflight?source_asset=XLM&destination_asset=USDC&amount_usd=100"
```

In a second terminal, start the web app:

```bash
cd stellar-insights/frontend
cp .env.example .env.local
corepack enable && pnpm install && pnpm dev    # http://localhost:3000
```

Run the tests:

```bash
(cd backend && cargo test)
(cd frontend && pnpm test --run)
(cd contracts && cargo test --workspace)
```

See [`docs/guides/testnet-quickstart.md`](docs/guides/testnet-quickstart.md) for a full testnet walkthrough and [`docs/operations/DEPLOY.md`](docs/operations/DEPLOY.md) for deployment.

## Documentation

- [Architecture overview](ARCHITECTURE.md) (components, data flow, deploy topology)
- [Documentation index](docs/README.md)
- [Integration guide](docs/guides/INTEGRATION_GUIDE.md) and [plugin / SDK reference](docs/guides/PLUGIN.md)
- [REST API reference](backend/docs/api/API_DOCUMENTATION.md)
- [Project structure](docs/architecture/PROJECT_STRUCTURE.md) and [feature notes](docs/architecture/FEATURE_NOTES.md)
- [Issue and QA notes](docs/issues/)

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Report vulnerabilities as described in [SECURITY.md](SECURITY.md).

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
