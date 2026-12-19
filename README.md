# Stellar Insights

Stellar Insights is a full-stack analytics and operations platform for the Stellar network, with a Rust backend, a React frontend, TypeScript and Python SDKs, and Soroban contracts.

## Repository layout

- `backend/` — Rust API and SQLite persistence
- `frontend/` — React + Vite web application
- `sdk/typescript/` — TypeScript SDK
- `sdk/python/` — Python SDK
- `contracts/` — Soroban smart contracts
- `docs/` — architecture and contributor documentation

## Getting started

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

Try the core endpoint:

```bash
curl -s "http://localhost:8080/api/v1/preflight?source_asset=USDC&destination_asset=NGN&amount_usd=2500"
```

## End-to-end tests

The frontend uses Playwright for end-to-end coverage of the core user flows:

- preflight checks
- corridor detail views
- alert creation

### Running locally

```bash
cd frontend
npx playwright install
npm run test:e2e
```

### Smoke suite

A fast smoke subset runs on pull requests and is expected to complete in under five minutes:

```bash
cd frontend
npm run test:e2e:smoke
```

The full suite continues to run nightly via `.github/workflows/e2e-nightly.yml`.

## Contributing

See `docs/` for architecture notes and contributor guidance. Please run the relevant lint, type-check, and test commands before opening a pull request.
