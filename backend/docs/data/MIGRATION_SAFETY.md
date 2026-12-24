# Migration Safety

## Reversibility requirement

Every migration in `backend/migrations/` MUST have a matching `.down.sql` script.

- Up migration: `NNN_description.sql`
- Down migration: `NNN_description.down.sql`

The down script must reverse the up script so that `up -> down -> up` succeeds on a fresh SQLite database.

## CI enforcement

The migration safety workflow fails when any up migration is missing its corresponding `.down.sql` file. This prevents unreversible migrations from being merged.

## Round-trip testing

Migrations are tested by applying all up scripts, then all down scripts, then all up scripts again on a fresh SQLite database. The round-trip test must pass before merge.

## Writing a down script

- Drop any tables, indexes, or triggers created by the up script.
- Remove any columns or constraints added by the up script.
- Restore any data or schema state that the up script replaced.
- Keep the down script idempotent where practical (e.g. `DROP TABLE IF EXISTS`).
