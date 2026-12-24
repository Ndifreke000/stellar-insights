# Runbook — rotating the snapshot submitter key

Applies to the backend signing key (`STELLAR_SOURCE_SECRET_KEY`) that calls
`submit_snapshot` on the payraider contract (`SNAPSHOT_CONTRACT_ID`). The
on-chain rules are in [`contracts/payraider/README.md`](../../../contracts/payraider/README.md#submitter-rotation-policy-2786).

## Which kind of rotation?

| Situation | Reason | Overlap |
|---|---|---|
| Key leaked or suspected leaked | `Compromise` | `0` (enforced) |
| Planned / scheduled rotation | `Scheduled` | up to `17280` ledgers (~1 day) |
| Host decommissioned, other | `Other` | as needed, ≤ `17280` |

## 1. Prepare the new key

1. Generate the new account: `stellar keys generate submitter-new --network mainnet`.
2. Fund it so it can pay fees.
3. It must **not** be the admin key or hold `Role::Admin`. The contract refuses
   (`InvalidRotationTarget`, #33).

## 2. Rotate on-chain (admin + new key both sign)

```bash
stellar contract invoke --id "$SNAPSHOT_CONTRACT_ID" --source admin --network mainnet -- \
  rotate_submitter_with_policy \
  --caller "$ADMIN" --old_submitter "$OLD" --new_submitter "$NEW" \
  --overlap_ledgers 0 --reason '{"Compromise":null}'
```

For a scheduled rotation, pass `--overlap_ledgers 720` (about an hour) and
`Scheduled`. The call returns the ledger at which the old key stops working.
Check `get_outgoing_submitters()` to confirm.

## 3. Switch the backend

1. Put the new secret in the secret store (see `docs/operations/SECRETS_MANAGEMENT.md`) and
   redeploy, all within the overlap window if there is one.
2. If a submission was in flight on the old key and fails with `Unauthorized`
   (#3), resubmit the **same epoch** with the new key. Nothing is half-written,
   because transactions are atomic and epochs are monotonic.
3. Confirm the next `SNAP_SUB` event's `submitter` is the new key.

## 4. Close the window

- Compromise: nothing to do, because the old key was revoked in step 2.
- Scheduled: once the backend runs on the new key, end the window early with
  `remove_submitter --submitter "$OLD"`, or let it expire.

## 5. Verify history is intact

Run the backend chain verifier (`backend/src/services/snapshot_chain.rs`)
against `get_chain_head()`. Rotation never touches stored epochs.
