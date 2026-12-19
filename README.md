# Stellar Insights

Stellar Insights is a full-stack application for analyzing Stellar network data, including a Rust backend, a Next.js frontend, TypeScript and Python SDKs, and Soroban contracts.

## Repository layout

- `backend/` — Rust API and SQLite persistence
- `frontend/` — Next.js application
- `sdk/typescript/` — TypeScript SDK
- `sdk/python/` — Python SDK
- `contracts/` — Soroban smart contracts
- `.github/workflows/` — CI, including performance budget checks

## Getting started

### Backend

```bash
cd backend
cp .env.example .env
cargo run
cargo test
```

### Frontend

```bash
cd frontend
npm install
npm run dev
```

### SDKs

```bash
cd sdk/typescript
npm install
npm test

cd ../python
pip install -e .[dev]
pytest
```

### Contracts

```bash
cd contracts
cargo test --workspace
```

## Transaction builder signing safety

The transaction builder (`/transactions/builder`) shows a decoded preview of the built transaction before anything is signed. The preview renders the transaction XDR as human-readable operations and highlights the network, fee, and destination so users can verify exactly what they are about to sign. Signing is blocked until the user explicitly confirms the preview matches the intended transaction.

## Performance budgets

Frontend JavaScript bundle sizes are enforced per route in CI by `.github/workflows/performance-budget.yml`. The workflow compares built route bundles against the configured budgets and fails when a route exceeds its limit. Pull requests also receive a bundle-size diff report so regressions are visible during review.

Heavy chart libraries are loaded lazily so they do not inflate the initial JavaScript payload for routes that do not need them.

To check budgets locally, build the frontend and run the same budget check used by CI:

```bash
cd frontend
npm run build
```

If a route exceeds its budget, reduce the route's JavaScript payload or update the budget only when the increase is intentional and justified in the pull request.
