# CI Pipeline

> Tracking issue: [#2849](https://github.com/Ndifreke000/stellar-insights/issues/2849)
> Status: the inventory below is the **current** state of `.github/workflows/`. The consolidation at the end is still a **proposal**; nothing in that section is implemented.

Workflows that were deleted because they were failing on `main` (rust-lint, coverage, an older CodeQL setup, OpenAPI checks, contract fuzzing, testnet deploy, Vault tests, terraform validation, commitlint, and others) are listed with their failure causes in [REMOVED_CI_WORKFLOWS.md](REMOVED_CI_WORKFLOWS.md).

## Current inventory (28 workflows)

### Pull request checks

| Workflow | Triggers on | Jobs |
| --- | --- | --- |
| `backend-ci.yml` | `backend/**` (also on push to `main`) | `backend`: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` |
| `migration-safety.yml` | `backend/migrations/**`, `backend/src/database.rs` | `lint-migrations`, `test-schema-compatibility`, `check-no-destructive-without-marker` |
| `rate-limit-redis.yml` | `backend/src/rate_limit.rs` and its tests | `redis-rate-limit` (Redis service container) |
| `frontend-build.yml` | `frontend/**` | `build` |
| `frontend-lint.yml` | `frontend/**`, `docs/openapi.json` | `lint` |
| `accessibility.yml` | `frontend/**` | `a11y`, `playwright-a11y` |
| `performance-budget.yml` | `frontend/**` | `bundle-budget` |
| `e2e-nightly.yml` | `frontend/**`, `tests/e2e/**` (plus nightly cron) | `e2e` |
| `gas-regression.yml` | every PR / push to `main` | `gas-regression` (Soroban contract budgets) |
| `sdk-ci.yml` | `sdk/**` | `typescript-sdk`, `python-sdk`, `react-sdk` |
| `sdk-conformance.yml` | `sdk/conformance/**`, SDK sources | `conformance` |
| `sdk-release.yml` | `sdk/**` (PR = dry run) | `check`, `release`, `python` |
| `plugin.yml` | `sdk/typescript/**`, `sdk/mcp-server/**`, `plugins/**` | `test`, `docker`, `publish-plugin` |
| `mobile-ci.yml` | `mobile/**` | `mobile`: lint, type-check, Jest |
| `dependency-policy.yml` | manifests and `docs/architecture/DEPENDENCIES.md` (plus weekly cron) | `policy` |
| `secret-scanning.yml` | every PR / push to `main` | `trufflehog`, `tracked-credentials` |
| `enforce-folder-size.yml` | every push and PR | `policy_check` |
| `pr-malware-guard.yml` | `pull_request_target` | `scan` (comments "DO NOT MERGE" and adds a `malware` label when a PR looks malicious) |
| `codeql.yml` | every PR / push to `main` (plus weekly cron) | `analyze` |
| `dependency-review.yml` | every PR | dependency review |

### Deploy, scheduled and manual

| Workflow | Trigger | Purpose |
| --- | --- | --- |
| `deploy.yml` | push to `main` (`backend/**`), dispatch | Blue-green backend deploy |
| `deploy-mainnet.yml` | `v*` tag, dispatch | Contract build, pre-mainnet checklist, deploy |
| `rollback.yml` | dispatch | Dry run, then rollback |
| `changelog.yml` | `v*` tag, dispatch | Regenerates `CHANGELOG.md` with git-cliff |
| `backup-database.yml` | daily and weekly cron, dispatch | Backup verification |
| `load-tests.yml` | weekly cron, release, dispatch | k6 load tests |
| `zap-scan.yml` | nightly cron, dispatch | OWASP ZAP baseline scan of staging |
| `scorecard.yml` | push to `main`, weekly cron, dispatch | OpenSSF Scorecard |

## Known overlaps

1. Three frontend PR workflows (`frontend-build`, `accessibility`, `performance-budget`) each install dependencies and build separately.
2. `enforce-folder-size.yml` runs on both `push` and `pull_request`, so each PR commit runs it twice.
3. `gas-regression.yml` has no path filter and runs for frontend-only PRs.
4. Backend tests, coverage and OpenAPI drift checks used to live in separate workflows; only `backend-ci.yml` remains, so CI has no coverage check. `frontend-lint.yml` checks that the frontend types match `docs/openapi.json`, but nothing checks that file against the backend.

## Proposed consolidation (not implemented)

- One `ci.yml` entry point using `dorny/paths-filter` to decide which packages changed (backend, contracts, frontend, sdk, mobile).
- Reusable `_rust.yml`, `_node.yml` and `_python.yml` (`workflow_call`) that install once and run lint, test and build as steps of one job, with `Swatinem/rust-cache` / `setup-node` caching.
- A final `ci-ok` job that passes when every needed job is `success` or `skipped`, so branch protection only needs that one check.
- Deploy workflows stay separate because they carry their own environments and approvals.
- Re-add the removed checks (coverage, OpenAPI drift, `cargo audit`) inside the new layout once the causes in [REMOVED_CI_WORKFLOWS.md](REMOVED_CI_WORKFLOWS.md) are fixed.

Measure the change with the median PR wall-clock time and billable minutes for 50 PRs before and after:

```bash
gh run list --event pull_request --limit 200 \
  --json databaseId,createdAt,updatedAt,conclusion,headBranch > runs.json
```
