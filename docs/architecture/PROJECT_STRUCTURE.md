# PayRaider - Project Structure

This document outlines the organized structure of the PayRaider monorepo.

## 📁 Root Structure

```
payraider/
├── 📱 mobile/           # React Native mobile app
├── 🌐 frontend/         # Next.js web application
├── ⚙️  backend/          # Rust API server
├── 📜 contracts/        # Soroban smart contracts
├── 📦 sdk/              # TypeScript + Python client SDKs, and the MCP server
├── 🔌 plugins/          # Claude plugin (bundled MCP server, skill, command)
├── 📚 docs/             # Project-wide documentation (each app also has its own docs/)
├── 🔧 scripts/          # Build, deployment, and maintenance scripts
├── ☁️  k8s/              # Kubernetes configs
├── 🐳 terraform/        # Infrastructure as code — not used by the actual deployment (Render + SQLite, see docs/operations/DEPLOY.md); reference only, see issue #2650
├── 📊 elk/              # ELK stack configs (centralized logging) — not used by the actual deployment; reference only, see issue #2650
├── 📈 monitoring/       # Prometheus alert rules, Alertmanager config
├── 🧪 tests/            # Repo-root acceptance, chaos, and e2e tests (Playwright)
├── 📋 README.md         # Main project documentation
└── 📋 package.json      # Repo-root tooling only (Playwright + commitlint)
```

Placement rules:

- Markdown at the repo root is limited to `README`, `CHANGELOG`, `CONTRIBUTING`,
  `CODE_OF_CONDUCT`, `SECURITY` and `LICENSE`. App-specific docs live in the
  app's own `docs/` folder (`backend/docs/`, `frontend/docs/`, `mobile/docs/`,
  `contracts/docs/`, `sdk/docs/`); project-wide docs live in `docs/`
  (`docs/guides/`, `docs/architecture/`, `docs/operations/`, `docs/security/`,
  `docs/issues/`, ...). Notes for completed issues go in `docs/issues/`.
- `.github/` holds only workflows, issue/PR templates and `dependabot.yml`.
  Workflows must be in the root `.github/workflows/`; GitHub ignores nested ones.
- Backend helper scripts live in `backend/scripts/`; repo-wide ones in `scripts/`
  (issue generators in `scripts/issue-generation/`).
- k6 load tests live in `backend/load-tests/`.
- Root tooling uses npm (`package-lock.json`); the frontend uses pnpm.

Note: the repo root used to also have a second, disconnected Vite/React app
(`src/`, `index.html`, `vite.config.ts`, package name `"awpwrate"`) from a
single auto-generated commit, unrelated to the real Next.js app in
`frontend/`. It has been removed; the root `package.json` above is
repo-root tooling only, not an application.

## 🏗️ Component Details

### 📱 Mobile App (`mobile/`)
React Native application with:
- TypeScript configuration
- Navigation (Auth + Main tabs)
- State management (Zustand)
- Offline-first architecture
- iOS/Android support

### 🌐 Frontend (`frontend/`)
Next.js web application with:
- Server-side rendering
- TypeScript support
- Responsive design
- PWA capabilities
- Chart visualizations

### ⚙️ Backend (`backend/`)
Rust API server with:
- Axum web framework
- SQLx database integration (SQLite)
- Job scheduling
- Observability/metrics
- Multi-network support

### 📜 Contracts (`contracts/`)
Soroban smart contracts. Only [`payraider/`](../../contracts/payraider/README.md),
which anchors analytics snapshot hashes on-chain, is part of the product and
built in CI. Benchmarks are in `benches/` and fuzz tests in `tests/`. Every
other contract has been moved to [`archive/`](../../contracts/archive/README.md)
and is excluded from the Cargo workspace.

### 📦 SDK (`sdk/`)
Client SDKs providing:
- API client (TypeScript, Python)
- Type definitions
- React Native compatibility
- Authentication helpers

### 📚 Documentation (`docs/`)
Project documentation organized by:
- Architecture decisions
- Development guides (e.g. [testnet quickstart](../guides/testnet-quickstart.md))
- Deployment instructions and runbooks
- Issue tracking
- API references

Note: `docs/` previously contained ~475 vendored third-party markdown/JSON
files (Next.js, undici, Recharts, and other unrelated projects' own docs,
accidentally committed verbatim). Those have been removed; everything
remaining here is project-specific.

## 🚀 Getting Started

1. **Prerequisites**: Node.js, Rust, Docker
2. **Setup**: Run setup scripts in each component
3. **Development**: Use component-specific dev commands
4. **Deployment**: Follow deployment guides in docs/

## 🔗 Quick Links

- [Mobile status & setup](../../mobile/docs/GUIDE.md#current-status)
- [Testnet quickstart](../guides/testnet-quickstart.md)
- [Full documentation index](../README.md)
- [Root README](../../README.md)

Note: this document previously linked to `backend/README.md`,
`frontend/README.md`, and a root-level `CONTRIBUTING.md` — none of those
files exist in the repo. Removed rather than left dangling; if/when those
are written, re-add the links here.
