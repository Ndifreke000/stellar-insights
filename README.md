# Stellar Insights

Stellar Insights (PayRaider) analyses Stellar network data — assets, anchors and payment corridors — and answers one question for payout applications: **is this corridor healthy enough to pay on right now?**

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
| `k8s/`, `terraform/`, `elk/`, `monitoring/` | Infrastructure reference configs | — |
| `scripts/`, `tests/` | Repo-wide scripts and acceptance / chaos / e2e tests | — |

## Quick start

```bash
git clone https://github.com/Ndifreke000/stellar-insights.git
cd stellar-insights

# backend
cd backend && cp .env.example .env && cargo run

# frontend
cd ../frontend && corepack enable && pnpm install && pnpm dev

# contracts
cd ../contracts && cargo test --workspace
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

MIT — see [LICENSE](LICENSE).
