# Contracts

This directory contains the Soroban smart contracts for Stellar Insights.

## Payraider contract

### Two-step submitter rotation

The payraider contract supports rotating the snapshot submitter using
`rotate_submitter_with_policy`. Rotation is two-step: the current submitter
remains valid during an overlap window while the incoming submitter is
activated, after which the outgoing submitter is rejected.

#### Procedure

1. **Initiate rotation** — call `rotate_submitter_with_policy` with the new
   submitter and the desired overlap window. The outgoing submitter stays
   authorized until the overlap window expires.
2. **Verify overlap** — confirm the incoming submitter can submit snapshots
   while the outgoing submitter is still accepted.
3. **Wait for expiry** — once the overlap window elapses, the outgoing
   submitter is rejected and only the incoming submitter is accepted.

#### Overlap behavior

- **Overlap expiry:** after the overlap window expires, submissions from the
  outgoing submitter are rejected.
- **Removal during overlap:** an outgoing submitter can be removed before the
  overlap window expires; once removed it is rejected immediately.

#### Failure modes

- Submitting with an expired outgoing submitter fails authorization.
- Submitting with a removed outgoing submitter fails authorization.
- Rotating to an invalid or already-active submitter is rejected.

#### Tests

Run the contract test suite from the repository root:

```bash
cd contracts && cargo test --workspace
```

The rotation tests cover overlap expiry and removal of an outgoing submitter
during the overlap window.
