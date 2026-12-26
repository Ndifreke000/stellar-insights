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
| Mobile app | [`mobile/`](mobile/README.md) | React Native, React Navigation, Zustand | Dashboard, corridors, anchors, API-backed search; network switch in Settings; offline cache per network |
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
    Q[Live queries<br/>cached]
    I[Backfill + monitors]
    DB[(SQLite)]
    S[Snapshot service]
    A[REST / GraphQL / WS]
    N[Alerts, webhooks,<br/>Slack/Telegram opt-in]
  end
  RD[(Redis)]
  H --> Q
  R --> Q
  Q --> A
  R --> I
  I --> DB
  DB --> S -- hash --> C
  C -- chain verify --> A
  DB --> A
  DB --> N
  A <--> RD
  A --> W[Web app]
  A --> M[Mobile app]
  A --> K[SDKs]
  A --> P[MCP server] --> L[Claude / MCP clients]
```

1. Corridor, anchor, liquidity and preflight answers are computed on request from
   Horizon and Soroban RPC (`rpc/`, `services/`) and cached; preflight slippage runs
   a real path simulation. The realtime broadcaster pushes corridor updates over
   `/ws` every 30 s.
2. SQLite stores users, API keys, alert rules and history, webhooks, snapshots and
   indexed contract events. `/admin` triggers the event backfill (Soroban RPC, or a
   Galexie S3 archive when configured). `main.rs` starts the `JobScheduler`
   (anchor metrics sync with corridor cache invalidation every 300 s, anchor cache
   invalidation every 600 s, price feed warm-up every 900 s; on by default,
   `JOB_SCHEDULER_ENABLED`, per job `JOB_<NAME>_ENABLED` / `_INTERVAL_SECONDS`,
   each run behind a per-job Redis lock). `LedgerIngestionService` fills `ledgers`
   and `payments` for health-check freshness, aggregation finality and replay. It
   is off by default (`LEDGER_INGESTION_ENABLED`, `LEDGER_INGESTION_INTERVAL_SECONDS`
   = 5, `LEDGER_INGESTION_BATCH_SIZE` = 100, `LEDGER_INGESTION_SOURCE` = horizon
   or rpc) and runs as a leader-only task.
3. Loops that must run once per cluster (webhook dispatcher, alert rule engine,
   ledger ingestion)
   take a Redis lease via `leader_election.rs`; the corridor performance monitor
   checks user thresholds every 60 s.
4. `snapshot/` builds a canonical JSON snapshot per epoch and `services/contract.rs`
   submits its hash. `GET /api/v1/snapshots/chain/verify` walks the on-chain hash
   chain (up to 500 epochs) so anyone can check published snapshots.
5. Clients read through the API. Sign-in is SEP-10 (wallet challenge) issuing a JWT;
   API keys are supported for programmatic use. Paid plans are paid in USDC to
   `PAYRAIDER_TREASURY_ACCOUNT` (off when unset).
6. Alerts fan out to stored history, user webhooks (delivered directly by the
   dispatcher) and the WebSocket feed.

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
