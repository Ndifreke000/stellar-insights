# Frontend End-to-End Type Safety

This document describes how the frontend stays type-safe against the backend API.

## Overview

The frontend consumes the backend REST API. To prevent type drift between the
backend and the frontend, API types are **generated from the OpenAPI schema**
instead of being written by hand.

- Source of truth: [`docs/openapi.json`](../../docs/openapi.json)
- Generated output: `frontend/src/lib/api/openapi.gen.ts`
- Generator: [`openapi-typescript`](https://github.com/openapi-ts/openapi-typescript)

## Generating types

From the `frontend/` directory:

```bash
npm run generate:api-types
```

This runs `openapi-typescript` against `../docs/openapi.json` and writes the
result to `src/lib/api/openapi.gen.ts`. The generated file is committed to the
repository so that type-checking works without running the generator first.

Do **not** edit `frontend/src/lib/api/openapi.gen.ts` by hand. Any manual change will
be overwritten the next time types are regenerated and will fail the drift
check in CI.

## Drift check in CI

The `frontend-lint.yml` workflow regenerates the types and fails if the committed
`frontend/src/lib/api/openapi.gen.ts` differs from what the generator produces from
`docs/openapi.json`. This guarantees that:

- A backend field change that is reflected in `docs/openapi.json` forces a
  corresponding update to the committed frontend types.
- The frontend type-check breaks when the API contract changes, catching
  mismatches at compile time instead of at runtime.

To fix a drift failure locally, run `npm run generate:api-types` and commit the
updated `frontend/src/lib/api/openapi.gen.ts`.

## Consuming the generated types

Hand-written app types live in `@/lib/api/types` (unchanged imports).
The raw OpenAPI-derived `paths` / `components` types live in
`@/lib/api/openapi.gen.ts`; import schema types from there
(`components["schemas"]["..."]`) when wiring new endpoints.

## Test plan

- Changing a field in the backend schema (and regenerating `docs/openapi.json`)
  causes `npx tsc --noEmit` (the type-check step in `frontend-lint.yml`) to fail until the frontend is updated.
- CI fails when `frontend/src/lib/api/openapi.gen.ts` is out of sync with
  `docs/openapi.json`.
