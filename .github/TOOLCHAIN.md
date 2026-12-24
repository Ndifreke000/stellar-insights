# Toolchain versions

Same versions across Stellar-Global-Wallet, stellar-insights and
stellar-creator-portfolio. Change them in every place listed below, in one commit.

| Tool | Version | Pinned in |
|------|---------|-----------|
| Node.js | 22 LTS | `.nvmrc` (CI reads it via `node-version-file: .nvmrc`), `engines.node` in the root, frontend and mobile `package.json`, `sdk/mcp-server/Dockerfile` base image |
| npm | 10.9.x (ships with Node 22) | `packageManager` in the root `package.json` (root tooling, mobile, SDKs) |
| pnpm | 10.33.0 | `packageManager` in `frontend/package.json` (`pnpm/action-setup` reads it via `package_json_file`) |
| stellar-cli | 30.1.0 target | No CI job installs it yet. `deploy-mainnet.yml` still uses a `stellar/stellar-cli:22.0.0` image with a placeholder digest; it needs a real digest and the move to 30.x before mainnet deploys. When a job needs the CLI, copy `.github/actions/setup-stellar-cli` from the sibling repos. |

Notes:
- The SDK matrices in `sdk-ci.yml` deliberately test more than one Node version, because the SDK is a published library.
- GitHub Actions are pinned to commit SHAs, with the tag in a trailing comment.
  Docker base images are pinned to digests.
- Dependency updates come from Dependabot only (`.github/dependabot.yml`). It
  bumps SHAs and digests, but it ignores Node major bumps on the Docker image so
  that Node versions move together.
