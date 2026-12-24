# TypeScript SDK: Source Layout

**GitHub Issue**: [#2585](https://github.com/Ndifreke000/stellar-insights/issues/2585)
**Status**: implemented in #3150.

## What changed

`sdk/typescript/src/` used to contain three non-runtime modules that were compiled along with the SDK: `npm_publishing_setup.ts`, `sdk_unit_tests.ts` and `react_native_compatibility.ts`. They were removed (and their re-exports dropped from `src/index.ts`), so `src/` now holds runtime code and colocated `*.test.ts` files only.

## Layout

| Path | Purpose | Published |
|---|---|---|
| `src/` | Runtime source, built by `tsup src/index.ts` into `dist/` | via `dist/` |
| `src/*.test.ts` | Vitest unit tests, colocated with the module they test | no |
| `src/types/generated.ts` | Generated from `docs/openapi.json` (`npm run generate:types`); do not edit | via `dist/` |
| `src/types/index.ts` | All other public types; re-exports the generated ones | via `dist/` |
| `tests/` | Testnet integration tests (`npm run test:testnet`) | no |
| `scripts/generate-bindings.sh` | Contract binding generation (`npm run generate`) | no |
| `generated/` | Generated contract bindings | no |

`package.json` sets `"files": ["dist"]`, so only the build output ships.

## Checks

```bash
cd sdk/typescript
npm run pack:check   # npm pack --dry-run: tarball must contain only dist/
npm run build
npm test
npm run check:types  # generated types match docs/openapi.json
```
