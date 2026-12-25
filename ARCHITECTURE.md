# Architecture

PayRaider (Stellar Insights) ingests Stellar network data, turns it into corridor,
anchor and asset metrics, and serves them to a web app, a mobile app, SDKs and an
MCP plugin. Daily analytics snapshots are hashed and anchored on-chain so anyone
can check that published numbers were not changed later.

## Components

| Component | Path | Stack | Role |
| --- | --- | --- | --- |
| API server | [`backend/`](backend/README.md) | Rust, Axum 0.8, SQLx (SQLite, WAL mode) | REST (`/api/v1`, `/api/v2`), GraphQL (`/graphql`, `/graphql/ws`), WebSocket (`/ws`), admin routes, background jobs |
| Web app | [`frontend/`](frontend/README.md) | Next.js 16, pnpm, Zustand, Recharts | Dashboards, corridors, anchors, alerts, developer portal; locale-prefixed routes under `src/app/[locale]` |
| Mobile app | [`mobile/`](mobile/README.md) | React Native, React Navigation, Zustand | Dashboard, anchor and corridor views of the same API, with offline caching |
| Contract | [`contracts/payraider/`](contracts/payraider/README.md) | Soroban | Stores the SHA-256 hash of each analytics snapshot (hash-chained, `verify_range`). Other contracts are in `contracts/archive/` and not built |
| SDKs | [`sdk/`](sdk/docs/README.md) | TypeScript, React, Python | Typed API clients |
| MCP server | `sdk/mcp-server/` | Node | Exposes the API as MCP tools; bundled by the Claude plugin in [`plugins/payraider/`](plugins/payraider/README.md) |
| Redis | external | Redis | SEP-10 wallet sign-in sessions, rate limits, cluster lock (leader election), WebSocket fan-out between replicas |

`k8s/`, `terraform/`, `elk/` and `monitoring/` are reference configs; the real
deployment is the Render Blueprint below.

## Data flow

```mermaid
flowchart LR
  subgraph Stellar
    H[Horizon]
    R[Soroban RPC]
    C[(payraider contract)]
  end
  subgraph API["backend (Axum)"]
    I[Ingestion + jobs]
    DB[(SQLite)]
    S[Snapshot service]
    A[REST / GraphQL / WS]
    N[Alerts, webhooks,<br/>Slack/Telegram opt-in]
  end
  RD[(Redis)]
  H --> I
  R --> I
  I --> DB
  DB --> S -- hash --> C
  DB --> A
  DB --> N
  A <--> RD
  A --> W[Web app]
  A --> M[Mobile app]
  A --> K[SDKs]
  A --> P[MCP server] --> L[Claude / MCP clients]
```

1. `ingestion/` and `jobs/` pull ledgers, payments, anchors and pools from Horizon
   and Soroban RPC and write raw and aggregated rows to SQLite. Loops that must
   run once per cluster (webhook dispatcher, alert rule engine) take a Redis
   lease via `leader_election.rs`.
2. `services/` compute corridor health, anchor reliability, liquidity and
   preflight answers ("is this corridor healthy enough to pay on now?").
3. `snapshot/` builds a canonical JSON snapshot per epoch; `services/contract.rs`
   submits its hash to the contract, and `/api/snapshots` serves snapshots for verification.
4. Clients read through the API. Sign-in is SEP-10 (wallet challenge) issuing a JWT;
   API keys are supported for programmatic use. Paid plans are paid in USDC to
   `PAYRAIDER_TREASURY_ACCOUNT` (off when unset).
5. Alerts fan out to stored history, user webhooks and the WebSocket feed.

## Deploy topology

[`render.yaml`](render.yaml) (Render Blueprint, region Frankfurt), detailed in
[docs/operations/DEPLOY.md](docs/operations/DEPLOY.md):

| Service | Type | Notes |
| --- | --- | --- |
| `payraider-api` | Docker web, Starter | 1 GB disk at `/data` holds `payraider.db`; migrations run on boot; `/health` |
| `payraider-redis` | Key Value, free | `REDIS_URL` for the API |
| `payraider-mcp` | Docker web, free | Calls the API at `PAYRAIDER_BASE_URL`; bearer-token auth; `/healthz` |
| `payraider-web` | Node web, free | `NEXT_PUBLIC_API_URL` is baked in at build time |

[`fly.toml`](fly.toml) is an alternative for the API only. CI is in
`.github/workflows/` (see [CI_PIPELINE.md](docs/operations/CI_PIPELINE.md)); actions are
pinned to SHAs, Docker base images to digests, and toolchain versions are in
[.github/TOOLCHAIN.md](.github/TOOLCHAIN.md).

## Further reading

- [Project structure](docs/architecture/PROJECT_STRUCTURE.md) and [feature notes](docs/architecture/FEATURE_NOTES.md)
- [REST API reference](backend/docs/api/API_DOCUMENTATION.md), [OpenAPI spec](docs/openapi.json)
- [Security docs](docs/security/), [backups](docs/operations/backup-system.md)
