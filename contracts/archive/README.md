# Archived Contracts

This directory contains legacy Soroban contracts (escrow, multisig, governance, and others) that are **no longer deployed** and are **not part of the active workspace**.

## Status

- **Not deployed** — none of these contracts are used in production.
- **Not built by CI** — `contracts/archive` is excluded from the Cargo workspace, so `cargo test --workspace` only builds live contracts.
- **Retained for reference only** — kept for historical context and potential migration reference.

## Usage

Do not add new contracts here. If you need to inspect or build an archived contract, do so explicitly from within its own directory, e.g.:

```bash
cd contracts/archive/<contract-name>
cargo build
```

For live contracts, see the workspace members in [`contracts/Cargo.toml`](../Cargo.toml).
