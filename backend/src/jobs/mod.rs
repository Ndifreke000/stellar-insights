pub mod api;
pub mod asset_revalidation;
pub mod backfill;
pub mod config;
pub mod contract_event_listener;
pub mod persistence;
pub mod scheduler;

pub use api::{routes, RunsQuery, RunsResponse};
pub use asset_revalidation::{AssetRevalidationJob, RevalidationConfig, RevalidationStats};
pub use backfill::{
    BackfillJob, BackfillRequest, BackfillState, BackfillStateRef, BackfillStatus, LedgerGap,
};
pub use config::{
    JobConfigResponse, ScheduleRunRequest, ScheduleRunResponse, UpdateJobConfigRequest,
};
pub use contract_event_listener::{
    start_contract_event_listener_job, ContractEventListenerConfig, ContractEventListenerJob,
    ContractEventListenerStats,
};
pub use persistence::{CatchUpPolicy, JobPersistence, JobRun};
pub use scheduler::{JobConfig, JobScheduler};

/// Read a boolean feature flag from the environment: `1/true/yes/on` and
/// `0/false/no/off` (any case); anything else, or unset, yields `default`.
#[must_use]
pub fn env_flag(name: &str, default: bool) -> bool {
    parse_flag(std::env::var(name).ok().as_deref(), default)
}

fn parse_flag(value: Option<&str>, default: bool) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if matches!(v.as_str(), "1" | "true" | "yes" | "on") => true,
        Some(v) if matches!(v.as_str(), "0" | "false" | "no" | "off") => false,
        _ => default,
    }
}

#[cfg(test)]
mod flag_tests {
    use super::parse_flag;

    #[test]
    fn parses_common_spellings_and_falls_back_to_default() {
        assert!(parse_flag(Some("TRUE"), false));
        assert!(parse_flag(Some(" on "), false));
        assert!(!parse_flag(Some("0"), true));
        assert!(!parse_flag(Some("Off"), true));
        assert!(parse_flag(None, true));
        assert!(!parse_flag(Some("maybe"), false));
    }
}
