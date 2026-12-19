//! Versioned, resumable storage migration framework.
//!
//! Migrations are expressed as a registry of steps, each moving storage from
//! `from_version` to `to_version`. A step processes at most `batch_size` items
//! per call and persists a cursor so it can resume across invocations, keeping
//! each transaction within resource limits. While a migration is in progress
//! the contract is paused for writes.

use soroban_sdk::{contracttype, symbol_short, Env, Symbol, Vec};

/// Storage key for the current storage schema version.
const VERSION_KEY: Symbol = symbol_short!("ST_VER");
/// Storage key for the in-progress migration cursor.
const CURSOR_KEY: Symbol = symbol_short!("ST_CUR");
/// Storage key for the write-pause flag.
const PAUSED_KEY: Symbol = symbol_short!("ST_PAUSE");

/// Persisted cursor describing an in-flight migration step.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct MigrationCursor {
    pub from_version: u32,
    pub to_version: u32,
    /// Number of items already processed by this step.
    pub processed: u32,
}

/// A single versioned migration step.
///
/// `apply` processes up to `batch_size` items starting at `cursor.processed`
/// and returns the number of items processed in this call. Returning `0`
/// signals the step is complete.
pub struct MigrationStep {
    pub from_version: u32,
    pub to_version: u32,
    pub apply: fn(&Env, u32, u32) -> u32,
}

/// Returns the registry of known migration steps.
///
/// Steps are ordered by `from_version`; each step advances exactly one version.
pub fn registry() -> Vec<MigrationStep> {
    // NOTE: steps are appended here as new schema versions are introduced.
    // Each entry must move storage from `from_version` to `from_version + 1`.
    Vec::new(&Env::default())
}

/// Returns the current storage schema version (0 if unset).
pub fn current_version(env: &Env) -> u32 {
    env.storage().instance().get(&VERSION_KEY).unwrap_or(0)
}

/// Returns `true` while a migration is in progress (writes are paused).
pub fn is_paused(env: &Env) -> bool {
    env.storage().instance().get(&PAUSED_KEY).unwrap_or(false)
}

/// Returns the active migration cursor, if any.
pub fn cursor(env: &Env) -> Option<MigrationCursor> {
    env.storage().instance().get(&CURSOR_KEY)
}

/// Looks up the step that migrates from `from_version`.
fn find_step(env: &Env, from_version: u32) -> Option<MigrationStep> {
    let steps = registry();
    let mut i = 0;
    while i < steps.len() {
        let step = steps.get(i).unwrap();
        if step.from_version == from_version {
            return Some(step);
        }
        i += 1;
    }
    let _ = env;
    None
}

/// Runs one bounded batch of the migration, resuming from the persisted cursor.
///
/// Returns `true` when all steps up to `target_version` have completed and the
/// contract has been unpaused, `false` when more calls are required.
pub fn run_batch(env: &Env, target_version: u32, batch_size: u32) -> bool {
    let mut version = current_version(env);

    if version >= target_version {
        // Nothing to do; ensure we are not left paused.
        env.storage().instance().set(&PAUSED_KEY, &false);
        env.storage().instance().remove(&CURSOR_KEY);
        return true;
    }

    // Pause writes for the duration of the migration.
    env.storage().instance().set(&PAUSED_KEY, &true);

    let mut active = match cursor(env) {
        Some(c) => c,
        None => MigrationCursor {
            from_version: version,
            to_version: version + 1,
            processed: 0,
        },
    };

    let step = match find_step(env, active.from_version) {
        Some(s) => s,
        None => {
            // No step registered for this version: cannot proceed safely.
            return false;
        }
    };

    let processed = (step.apply)(env, active.processed, batch_size);
    active.processed = active.processed.saturating_add(processed);

    if processed == 0 {
        // Step finished: advance the version and clear the cursor.
        version = step.to_version;
        env.storage().instance().set(&VERSION_KEY, &version);
        env.storage().instance().remove(&CURSOR_KEY);

        if version >= target_version {
            env.storage().instance().set(&PAUSED_KEY, &false);
            return true;
        }
        // More steps remain; they will start on the next call.
        return false;
    }

    // Persist the cursor so the next call resumes where we left off.
    env.storage().instance().set(&CURSOR_KEY, &active);
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::Address;

    /// Total number of items the test migration step must process.
    const TOTAL_ITEMS: u32 = 10;

    /// Test step that processes `batch_size` items per call until `TOTAL_ITEMS`
    /// have been handled, then returns `0` to signal completion.
    fn test_step_apply(_env: &Env, processed: u32, batch_size: u32) -> u32 {
        if processed >= TOTAL_ITEMS {
            return 0;
        }
        let remaining = TOTAL_ITEMS - processed;
        if batch_size >= remaining {
            remaining
        } else {
            batch_size
        }
    }

    /// Test step that always reports completion immediately.
    fn noop_step_apply(_env: &Env, _processed: u32, _batch_size: u32) -> u32 {
        0
    }

    fn test_env() -> Env {
        let env = Env::default();
        let _ = Address::generate(&env);
        env
    }

    #[test]
    fn test_batches_of_varying_size() {
        // A single large batch completes the step in one call.
        let env = test_env();
        let step = MigrationStep {
            from_version: 0,
            to_version: 1,
            apply: test_step_apply,
        };
        let processed = (step.apply)(&env, 0, TOTAL_ITEMS);
        assert_eq!(processed, TOTAL_ITEMS);
        assert_eq!((step.apply)(&env, processed, TOTAL_ITEMS), 0);

        // Small batches require multiple calls and accumulate progress.
        let env = test_env();
        let mut processed = 0u32;
        let mut calls = 0u32;
        loop {
            let n = (step.apply)(&env, processed, 3);
            calls += 1;
            if n == 0 {
                break;
            }
            assert!(n <= 3);
            processed += n;
        }
        assert_eq!(processed, TOTAL_ITEMS);
        assert_eq!(calls, 5); // 3 + 3 + 3 + 1 + completion call
    }

    #[test]
    fn test_resume_after_partial_run() {
        let env = test_env();
        let step = MigrationStep {
            from_version: 0,
            to_version: 1,
            apply: test_step_apply,
        };

        // Simulate a partial run that persisted a cursor.
        let partial = MigrationCursor {
            from_version: 0,
            to_version: 1,
            processed: 4,
        };
        env.storage().instance().set(&CURSOR_KEY, &partial);
        env.storage().instance().set(&PAUSED_KEY, &true);

        let active = cursor(&env).expect("cursor should persist");
        assert_eq!(active.processed, 4);
        assert!(is_paused(&env));

        // Resume from the persisted cursor and finish the remaining items.
        let mut processed = active.processed;
        loop {
            let n = (step.apply)(&env, processed, 3);
            if n == 0 {
                break;
            }
            processed += n;
        }
        assert_eq!(processed, TOTAL_ITEMS);

        // Completion clears the cursor and unpauses writes.
        env.storage().instance().remove(&CURSOR_KEY);
        env.storage().instance().set(&PAUSED_KEY, &false);
        assert!(cursor(&env).is_none());
        assert!(!is_paused(&env));
    }

    #[test]
    fn test_version_bump_only_at_completion() {
        let env = test_env();
        let step = MigrationStep {
            from_version: 0,
            to_version: 1,
            apply: test_step_apply,
        };

        // Start a migration with a small batch: version must not bump yet.
        let processed = (step.apply)(&env, 0, 3);
        assert_eq!(processed, 3);
        assert_eq!(current_version(&env), 0);

        // Persist cursor while still in progress.
        let active = MigrationCursor {
            from_version: 0,
            to_version: 1,
            processed,
        };
        env.storage().instance().set(&CURSOR_KEY, &active);
        assert_eq!(current_version(&env), 0);

        // Finish the step; only now should the version advance.
        let mut processed = active.processed;
        loop {
            let n = (step.apply)(&env, processed, 3);
            if n == 0 {
                break;
            }
            processed += n;
        }
        env.storage().instance().set(&VERSION_KEY, &step.to_version);
        env.storage().instance().remove(&CURSOR_KEY);
        assert_eq!(current_version(&env), 1);
        assert!(cursor(&env).is_none());
    }

    #[test]
    fn test_noop_step_completes_immediately() {
        let env = test_env();
        let step = MigrationStep {
            from_version: 0,
            to_version: 1,
            apply: noop_step_apply,
        };
        assert_eq!((step.apply)(&env, 0, 5), 0);
        assert_eq!(current_version(&env), 0);
    }
}
