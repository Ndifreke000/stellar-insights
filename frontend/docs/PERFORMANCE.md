# Performance Standards

Performance budgets and targets for the PayRaider frontend.

> **Note on scope:** this file predates issue #2652 and, despite the name,
> only covered frontend bundle/Lighthouse budgets — nothing about the
> backend. The "Backend load test" section below is new; everything above
> it is the pre-existing frontend content, left as-is.

## Backend load test: preflight at 200 RPS

Preflight (`GET /api/v1/preflight`) is the self-serve funnel's
highest-traffic read endpoint (see the smoke-test `curl` in
[`docs/operations/DEPLOY.md`](../../docs/operations/DEPLOY.md)). `backend/load-tests/preflight-load-test.js`
is a k6 scenario that sustains a fixed 200 requests/second against it
(`constant-arrival-rate`, not a VU ramp, so it holds the rate regardless of
response time) and asserts p50 < 200ms, p95 < 500ms, p99 < 1000ms, error
rate < 1%.

### Running it

```bash
# against a locally running backend (cargo run, from backend/)
BASE_URL=http://localhost:8080 k6 run backend/load-tests/preflight-load-test.js

# or via the suite runner, which also starts the health check and saves JSON:
backend/load-tests/run-all-tests.sh
```

Override `TARGET_RPS` and `DURATION` env vars to test at a different rate or
for longer.

### Results

**Not yet captured.** This PR adds the scenario and the thresholds it should
be judged against, but does not include a results run — doing so needs a
backend instance with representative seed data (so corridor checks exercise
real cache/DB paths rather than the empty-corridor fallback) and is better
run by whoever owns that environment than invented here. Run the command
above against a representative environment and replace this section with
the actual p50/p95/p99 and pass/fail against the thresholds, following the
format in
[`backend/docs/testing/LOAD_TEST_REPORT.md`](../../backend/docs/testing/LOAD_TEST_REPORT.md)
(last-updated date + commit, a results table, and any config changes made
in response).

## Budgets

| Metric | Budget | Enforcement |
|---|---|---|
| Main bundle (gzipped) | ≤ 200 KB | `scripts/analyze-bundle.mjs` + CI |
| Per-asset raw size | ≤ 500 KB | webpack `performance.hints` |
| Per-entrypoint raw size | ≤ 500 KB | webpack `performance.hints` |
| Largest Contentful Paint (LCP) | ≤ 2.5 s | Lighthouse / manual |
| First Input Delay (FID) | ≤ 100 ms | Lighthouse / manual |
| Cumulative Layout Shift (CLS) | ≤ 0.1 | Lighthouse / manual |
| Time to Interactive (TTI) | ≤ 3 s | Lighthouse / manual |
| Lighthouse Performance score | ≥ 90 | Manual / CI (optional) |

## CI enforcement

The [performance-budget workflow](../../.github/workflows/performance-budget.yml) runs on every PR that touches `frontend/`. It:

1. Builds the Next.js app (`pnpm build`)
2. Runs `scripts/analyze-bundle.mjs` — fails if the main bundle exceeds 200 KB
3. webpack `performance.hints = 'error'` in CI — fails the build if any asset or entrypoint exceeds 500 KB raw

## Checking budgets locally

```bash
# Full build + bundle size report
cd frontend
npm run analyze

# Build only (webpack will warn on oversized assets)
npm run build
```

## Webpack budget config

`next.config.ts` sets `config.performance` in the webpack callback:

```ts
config.performance = {
  hints: process.env.CI ? 'error' : 'warning',
  maxAssetSize: 500 * 1024,
  maxEntrypointSize: 500 * 1024,
};
```

Locally this prints warnings; in CI it causes a hard build failure.

## Lighthouse

Run against a production build:

```bash
cd frontend
npm run build && npm start &
npx lighthouse http://localhost:3000 --output=json --output-path=lighthouse-report.json
```

Target scores: Performance ≥ 90, Accessibility ≥ 90, Best Practices ≥ 90, SEO ≥ 90.

## Keeping bundles small

- Heavy components (charts, graphs, animations) are lazy-loaded via `src/components/dynamic-imports.ts`.
- `optimizePackageImports` in `next.config.ts` enables tree-shaking for large libraries.
- Run `ANALYZE=true npm run build` to open the bundle visualiser and identify regressions.
- Prefer `lucide-react` named imports over barrel imports.
