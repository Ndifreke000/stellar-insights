# Stellar Insights

Stellar Insights is a platform for monitoring and analyzing the Stellar network, providing real-time insights into transactions, assets, anchors, and network health.

## Features

- Real-time transaction monitoring
- Asset and anchor analytics
- Network health metrics
- Preflight checks for cross-border payments
- Stellar TOML (SEP-1) discovery for anchors

## Getting Started

### Backend

```bash
cd backend
cp .env.example .env
cargo run
```

The SQLite database is created automatically on first start.

### Frontend

```bash
cd frontend
npm install
npm run dev
```

### SDKs

```bash
# TypeScript
cd sdk/typescript && npm install && npm test

# Python
cd python && pip install -e .[dev] && pytest
```

### Contracts

```bash
cd contracts && cargo test --workspace
```

## Stellar TOML Fetching

When resolving anchor metadata from remote `stellar.toml` files, the backend enforces bounded fetches to protect workers from oversized or slow responses:

- **Body size cap:** responses larger than 100 KB are rejected.
- **Timeouts:** short connect and read timeouts are applied to every remote fetch.
- **Caching:** `Cache-Control: max-age` is honored, clamped between a minimum and maximum TTL so stale or overly aggressive caching is avoided.

## API

Try the core preflight endpoint:

```bash
curl -s "http://localhost:8080/api/v1/preflight?source_asset=USDC&destination_asset=NGN&amount_usd=2500"
```

(Port per your `.env`.)

## Contributing

See the issue tracker for open tasks. Run `cargo test` in `backend/` before submitting a PR.

## License

MIT
