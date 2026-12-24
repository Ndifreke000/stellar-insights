# Backend

Rust (Axum) API server for Stellar Insights. Uses SQLite, created on first start (see [ADR 0001](../docs/adr/0001-sqlite-vs-postgres.md)).

## Layout

| Path | Contents |
| --- | --- |
| `src/` | API handlers, services, models, ingestion |
| `migrations/` | SQLx migrations |
| `tests/` | Integration tests |
| `benches/`, `load-tests/` | Criterion benches and k6 load tests |
| `scripts/` | Backend helper scripts |
| `docs/` | Backend documentation |

## Quick start

```bash
cp .env.example .env
cargo run          # start the API
cargo test         # run the test suite
cargo clippy -- -D warnings
```

## Documentation

| Folder | Covers |
| --- | --- |
| [`docs/api/`](docs/api/) | REST API reference, pagination, versioning, signing, webhooks, RPC |
| [`docs/auth/`](docs/auth/) | 2FA, WebAuthn, OAuth, sessions, JWT rotation, IP allowlists |
| [`docs/data/`](docs/data/) | Migrations, seeding, retention, GDPR inventory, data classification |
| [`docs/services/`](docs/services/) | Anchor health, preflight decision model, alerts, snapshots, audit log |
| [`docs/testing/`](docs/testing/) | Property-based, mutation, security and load testing |
| [`docs/architecture/`](docs/architecture/) | Module map and code patterns |
| [`docs/operations/`](docs/operations/) | Vault setup |

Known gaps are tracked in [`docs/INCOMPLETE_FEATURES.md`](docs/INCOMPLETE_FEATURES.md).
