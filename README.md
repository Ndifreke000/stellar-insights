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

## Getting Started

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

Try the core endpoint: `curl -s "http://localhost:8080/api/v1/preflight?source_asset=USDC&destination_asset=NGN&amount_usd=2500"` (port per your `.env`).
