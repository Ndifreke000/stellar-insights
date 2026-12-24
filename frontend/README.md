# Frontend

Next.js web application for Stellar Insights.

## Quick start

```bash
pnpm install
pnpm dev        # http://localhost:3000
pnpm test       # vitest
pnpm build
```

The API spec used by `/api-docs` is read from [`../docs/openapi.json`](../docs/openapi.json).

## Routes

- GDPR settings are served from the localized route: `/[locale]/settings/gdpr` (for example `/en/settings/gdpr`).
- The legacy `/settings/gdpr` path redirects to the localized GDPR settings route.

## Documentation

See [`docs/`](docs/): components, bundle optimisation, chart rendering, end-to-end type safety, i18n/RTL, offline-first PWA, realtime client, virtualised tables and performance budgets.
