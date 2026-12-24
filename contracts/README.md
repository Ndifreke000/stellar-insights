# Contracts

Soroban smart contracts for Stellar Insights.

| Path | Contents |
| --- | --- |
| [`payraider/`](payraider/README.md) | The deployed snapshot-anchoring contract |
| [`benches/`](benches/) | Gas benchmarks and regression thresholds |
| [`tests/`](tests/) | Workspace-level tests |
| [`archive/`](archive/README.md) | Legacy contracts, excluded from the workspace |
| [`docs/`](docs/) | Contract documentation |

## Quick start

```bash
cargo test --workspace
```

## Documentation

- [Two-step submitter rotation](docs/SUBMITTER_ROTATION.md)
- [Gas costs and regression policy](docs/GAS_COSTS.md)
- [Snapshot anchoring](../backend/docs/services/SNAPSHOT_ANCHORING.md)
