# Testnet Quickstart Guide

This guide describes how to connect the entire PayRaider stack (backend, frontend, mobile, contracts, and SDK examples) to the Stellar Testnet.

## Prerequisites

1. **Rust with the `wasm32v1-none` target.**
   Soroban contracts in this workspace build for `wasm32v1-none`, **not** `wasm32-unknown-unknown`. Building without installing this target first fails. Install it explicitly:
   ```bash
   rustup target add wasm32v1-none
   ```

2. **Stellar CLI.**
   ```bash
   cargo install --locked stellar-cli
   ```
   If `cargo install` can't reach crates.io (blocked registries, restricted sandboxes, etc.), install a prebuilt binary from the [stellar-cli GitHub releases](https://github.com/stellar/stellar-cli/releases/latest) instead — this is a documented working fallback. For example, on Linux x86_64:
   ```bash
   VERSION=27.0.0   # check the releases page for the current version
   curl -LO "https://github.com/stellar/stellar-cli/releases/download/v${VERSION}/stellar-cli-${VERSION}-x86_64-unknown-linux-gnu.tar.gz"
   tar -xzf "stellar-cli-${VERSION}-x86_64-unknown-linux-gnu.tar.gz"
   sudo mv stellar /usr/local/bin/
   ```
   macOS (`aarch64-apple-darwin` / `x86_64-apple-darwin`), Windows (`x86_64-pc-windows-msvc`, `.tar.gz` or an `.exe` installer), and `.deb` packages are published under the same release.
   Verify with `stellar --version`.

---

## Fund a testnet account with Friendbot

Before deploying contracts or making transactions, you need a funded Stellar account on the testnet.

1. **Generate a new keypair**:
   Using the Stellar CLI:
   ```bash
   stellar keys generate --network testnet my-identity
   ```
   Or using standard tools to obtain a Public Key (starting with `G`) and a Secret Key (starting with `S`).

2. **Fund the account with Friendbot**:
   You can fund your new account via the Stellar CLI:
   ```bash
   stellar keys fund my-identity --network testnet
   ```
   Alternatively, trigger Friendbot using `curl`:
   ```bash
   curl "https://friendbot.stellar.org/?addr=YOUR_STELLAR_PUBLIC_KEY"
   ```

---

## Configure backend .env for testnet

To configure the backend to read from the testnet:

1. Copy `backend/.env.example` to `backend/.env` and replace `ENCRYPTION_KEY` and `JWT_SECRET` as shown in the [README](../../README.md#quick-start).
2. Update the network environment variables:
   ```ini
   # Set network to testnet
   STELLAR_NETWORK=testnet
   STELLAR_NETWORK_PASSPHRASE="Test SDF Network ; September 2015"

   # Optional: SEP-10 server key for wallet sign-in (must start with G and be 56 characters)
   SEP10_SERVER_PUBLIC_KEY=YOUR_TESTNET_PUBLIC_KEY
   SEP10_HOME_DOMAIN=localhost:8080
   ```
3. Verify that the testnet RPC/Horizon endpoints are set correctly:
   ```ini
   STELLAR_RPC_URL_TESTNET=https://soroban-testnet.stellar.org
   STELLAR_HORIZON_URL_TESTNET=https://horizon-testnet.stellar.org
   ```

---

## Deploy the contract to testnet

Only the `payraider` contract is built and deployed. The others are in [`contracts/archive/`](../../contracts/archive/README.md) and are not used by the backend.

1. **Make sure prerequisites are installed** (see above): `rustup target add wasm32v1-none` and the Stellar CLI.

2. **Run the deploy script** from the repo root:
   ```bash
   ./scripts/deploy-contracts-testnet.sh --source my-identity
   ```
   (`my-identity` is the identity created in [Fund a testnet account](#fund-a-testnet-account-with-friendbot) above. You can also set `STELLAR_ACCOUNT=my-identity` instead of passing `--source`, and override the transaction fee with `--fee <stroops>`, default `100`.)

   This builds the contract for release (`cargo build --release --target wasm32v1-none`) and deploys it.

3. **The contract ID is written to `contracts/.env.testnet`** as `PAYRAIDER_CONTRACT_ID`. The script overwrites that file, so keep a copy if you still need the IDs in it. Set the new ID as `SNAPSHOT_CONTRACT_ID` in `backend/.env`.

   The committed `contracts/.env.testnet` lists IDs from an earlier deployment that also included the archived contracts. Testnet is reset from time to time, so check an ID on a testnet explorer before relying on it.

### Deploying manually

```bash
cd contracts
cargo build --target wasm32v1-none --release
stellar contract deploy \
  --wasm target/wasm32v1-none/release/payraider.wasm \
  --source my-identity \
  --network testnet
```
The command prints the new Contract ID on success: a 56-character StrKey string starting with `C` (not a hex string), e.g. `CAPHQZ4BBT43HU5EUSJAOPKWB66HGLTN4AKJUALV3R2RXS4A6IOXWUTL`.

---

## Run frontend against testnet API

To point the Next.js frontend to the testnet backend API:

1. Create a `frontend/.env.local` file.
2. Set the backend API URL:
   ```ini
   NEXT_PUBLIC_API_URL=http://localhost:8080/api/v1
   NEXT_PUBLIC_WS_URL=ws://localhost:8080/ws
   ```
3. Run the development server:
   ```bash
   cd frontend
   pnpm install
   pnpm dev
   ```

---

## Run mobile app against testnet

To run the React Native mobile app pointing to the testnet:

1. Copy `mobile/.env.example` to `mobile/.env`.
2. Configure the backend API URL and the Stellar network settings:
   ```ini
   # API Configuration pointing to local backend (or deployed staging backend)
   # For Android emulator, use 10.0.2.2 instead of localhost
   API_BASE_URL=http://localhost:8080/api/v1

   # Stellar Network Configuration
   STELLAR_NETWORK=testnet
   STELLAR_HORIZON_URL=https://horizon-testnet.stellar.org
   ```
3. Run the mobile application:
   ```bash
   cd mobile
   npm run android  # or npm run ios
   ```

---

## Use the TypeScript SDK against your backend

The SDK talks to the backend, not to Stellar directly, so point `baseUrl` at the backend you started above. It is not on npm yet; see the [integration guide](INTEGRATION_GUIDE.md#typescript-sdk-quick-start).

```typescript
import { PayRaider } from "@payraider/sdk";

const client = new PayRaider({ baseUrl: "http://localhost:8080" });
const check = await client.preflight.check({
  source_asset: "XLM",
  destination_asset: "USDC",
  amount_usd: 100,
});
console.log(check.decision, check.summary);
```

---

## Continuous integration

There is currently no testnet deploy workflow: `deploy-testnet.yml` was removed (see [REMOVED_CI_WORKFLOWS.md](../operations/REMOVED_CI_WORKFLOWS.md)). Contract deployment is the manual `scripts/deploy-contracts-testnet.sh` flow above, and no CI job redeploys contracts.

To run the backend SEP integration tests locally against testnet config, enable the feature that gates them:

```bash
cd backend
cargo test --features sep-integration
```
