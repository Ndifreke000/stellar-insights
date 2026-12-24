# Testnet Smoke Tests

Issue: #1843

The `testnet_smoke` test target (`backend/tests/testnet/smoke_test.rs`, gated by the `testnet-smoke` feature) exercises a live, deployed backend over HTTP and WebSocket. It is not run in CI: the `deploy-testnet.yml` workflow that used to deploy and smoke-test testnet was removed (see [REMOVED_CI_WORKFLOWS.md](REMOVED_CI_WORKFLOWS.md)).

## Environment

| Variable | Description |
|----------|-------------|
| `TESTNET_API_URL` | Base URL of the deployed testnet backend |
| `TESTNET_API_KEY` | API key for authenticated endpoints |

If either is unset, the tests skip.

## Run

Deploy the backend to a testnet environment first (see [DEPLOY.md](DEPLOY.md)), then:

```bash
cd backend
export TESTNET_API_URL="https://<your-testnet-backend>"
export TESTNET_API_KEY="<api-key>"
cargo test --features testnet-smoke --test testnet_smoke
```

## Coverage

- `GET /health`
- `POST /api/auth/login`
- `GET /api/transactions/`
- `GET /api/analytics/verification-summary`
- WebSocket connection to `/ws`

The suite has rarely been run against a live instance; treat first-run failures as issues to fix rather than regressions.
