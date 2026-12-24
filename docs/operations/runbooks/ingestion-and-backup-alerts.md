# Runbook: Ingestion, Listener, Job and Backup Alerts

Covers the alerts in the `payraider.rules`, `payraider.jobs` and `payraider.backups`
groups of `k8s/monitoring/prometheus-rules.yaml`. Each section is linked from the
alert's `runbook_url` annotation.

Silent data gaps are the main failure mode here: nothing errors, data just stops
arriving. Treat every alert in this file as "data may be missing until proven otherwise".

## Quick checks

```bash
# Ingestion lag and batch size (ledgers behind the network head)
curl -s http://payraider-backend:8080/metrics | grep -E '^(ingestion_lag_ledgers|ingestion_batch_size) '

# Contract event listener heartbeat (unix seconds of last successful poll)
curl -s http://payraider-backend:8080/metrics | grep '^job_last_success_timestamp{job_name="contract-event-listener"}'

# Backup outcomes
curl -s http://payraider-backend:8080/metrics | grep -E '^(backup_runs_total|backup_verifications_total|backup_last_success_timestamp_seconds)'
```

## LedgerIngestionLag

**Meaning:** `ingestion_lag_ledgers` is above 60 for 5 minutes. Ingestion is more than
about 5 minutes behind the network head.

**Check**
1. Logs for `getLedgers failed`: the RPC is erroring or rate-limiting.
2. `ingestion_batch_size`: if it is at the floor, the batch controller is backing off.
3. Whether `/health` reports ingestion lag as unhealthy (`DEFAULT_MAX_INGESTION_LAG_SECONDS`, 120s).

**Fix**
- RPC errors: switch to the backup RPC endpoint, then confirm lag drops.
- Batch controller stuck at a low size with no errors: restart the backend. Ingestion resumes from the stored cursor.

**Known gap:** `ingestion_lag_ledgers` is only written after a `getLedgers` call returns. If
ingestion hangs or stops completely, the gauge freezes at its last value and this alert
can stay silent. A frozen gauge at a high value still fires. A true heartbeat would
need an `ingestion_last_success_timestamp_seconds` gauge in the backend. That is not in
this change.

## ContractEventListenerStalled

**Meaning:** `job_last_success_timestamp{job_name="contract-event-listener"}` is more than 10
minutes old. The listener has not completed a successful poll, so contract events may be missing.

**Check**
1. `kubectl logs deploy/payraider-backend --since=30m | grep -i "contract event listener\|missed contract events"`
2. `job_consecutive_failures{job_name="contract-event-listener"}`: a non-zero value means polls are
   failing. A flat value with no failures means a poll is hanging.
3. `SOROBAN_RPC_URL` and `SNAPSHOT_CONTRACT_ID` are set and the RPC is reachable.

**Fix**
- RPC failing: fix the endpoint, then restart the backend if polls do not resume.
- Poll hanging: restart the backend. Missed events are picked up by `check_for_missed_events` on the next run.

**Note:** if the listener has never succeeded since deploy, the series does not exist and this alert stays silent.

## BackgroundJobConsecutiveFailures

**Meaning:** a background job has failed 3 or more runs in a row (`job_consecutive_failures >= 3`).

**Check:** the `job_name` label on the alert. Then check `job_failures_total{job_name="<job>"}` by
`error_type` (`timeout` means the job ran past its time limit) and the job logs.

**Fix:** fix the underlying error (RPC rate limit, database quota, bad config). Once one run succeeds,
the counter resets to 0 and the alert clears.

## BackupRunFailed

**Meaning:** a scheduled backup returned an error (`result="failure"`) or panicked (`result="panic"`)
in the last hour.

**Check**
1. `kubectl logs deploy/payraider-backend --since=24h | grep "Scheduled backup failed"`
2. `backup_alerts_total{kind="backup_failed"}` confirms the failure alert was sent.
3. Disk space in `BACKUP_DIR` and write permission on it.

**Fix:** resolve the cause, then wait for the next scheduled run or trigger one manually.
Do not restore from a backup until a verification has passed (see below).

## BackupVerificationFailed

**Meaning:** a snapshot failed checksum or integrity verification in the last 24 hours
(`backup_verifications_total{result!="success"}`). The `result` label gives the reason.

**Check:** the `result` label. `checksum_mismatch` points to the `.sha256` sidecar or a bad copy.
`integrity_check_failed` points to a corrupted SQLite file.

**Fix:** treat the snapshot as unusable. Take a new backup and confirm it verifies. For restore
steps, see [backup-restore.md](backup-restore.md).

## BackupStale

**Meaning:** no backup has passed verification in more than 26 hours
(`backup_last_success_timestamp_seconds`).

**Check:** whether `BackupRunFailed` or `BackupVerificationFailed` is also firing. Those usually explain
the stale backup. If neither fires, check that `BACKUP_ENABLED=true` and that the scheduler is running.

**Fix:** same as the failure runbooks above. Take a manual backup and confirm it verifies.

**Known gap:** the rule is guarded by `> 0`, so a deployment that has never produced a verified
backup is not alerted here. Watch `backup_runs_total` for that case.
