use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

/// Registers the authentication schemes referenced by `security(...)` on endpoints.
pub struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearer_auth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("JWT")
                    .description(Some(
                        "JWT access token from `POST /api/auth/login`. \
                         Example: `Authorization: Bearer eyJhbGciOi...`",
                    ))
                    .build(),
            ),
        );
        components.add_security_scheme(
            "api_key",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .description(Some(
                        "API key created via `POST /api/api-keys`. \
                         Example: `Authorization: Bearer si_live_...`",
                    ))
                    .build(),
            ),
        );
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "PayRaider API",
        version = "1.0.0",
        description = "API for Stellar network analytics, anchor monitoring, and payment corridor insights",
        contact(
            name = "PayRaider Team",
            email = "support@payraider.io"
        ),
        license(
            name = "Apache-2.0",
            url = "https://www.apache.org/licenses/LICENSE-2.0"
        )
    ),
    modifiers(&SecurityAddon),
    servers(
        (url = "http://localhost:8080", description = "Local development server")
    ),
    paths(
        // Anchors
        crate::api::anchors::get_anchor,
        crate::api::anchors::get_anchor_by_account,
        crate::api::anchors::get_anchors,
        crate::api::anchors::get_muxed_analytics,
        crate::api::anchors::create_anchor,
        crate::api::anchors::update_anchor_metrics,
        crate::api::anchors::get_anchor_assets,
        crate::api::anchors::create_anchor_asset,
        crate::api::anchors::get_anchor_health_score,
        crate::api::anchors::get_anchor_settlement_stages,
        crate::api::anchors::validate_toml_content,
        crate::api::anchors::validate_toml_domain,
        // Corridors
        crate::api::corridors::list_corridors,
        crate::api::corridors::get_corridor_detail,
        crate::api::corridors::get_corridor_failures,
        crate::api::corridors::create_corridor,
        crate::api::corridors::update_corridor_metrics_from_transactions,
        // Export
        crate::api::export::export_corridors,
        crate::api::export::export_anchors,
        crate::api::export::export_payments,
        // Database performance
        crate::handlers::slow_queries,
        crate::handlers::index_report,
        // Frontend RUM
        crate::observability::frontend_metrics::ingest_frontend_metrics,
        crate::observability::frontend_metrics::frontend_metrics_summary,
        // Price Feed
        crate::api::price_feed::get_price,
        crate::api::price_feed::get_prices,
        crate::api::price_feed::convert_to_usd,
        crate::api::price_feed::get_cache_stats,
        // Cost Calculator
        crate::api::cost_calculator::estimate_costs,
        crate::api::preflight::preflight_get,
        crate::api::billing::get_plan,
        crate::api::billing::create_invoice,
        crate::api::billing::get_invoice,
        crate::api::billing::confirm_invoice,
        crate::api::billing::get_subscription,
        crate::api::preflight::preflight_post,
        crate::api::preflight::preflight_batch,
        // Alerts
        crate::api::alerts::list_rules,
        crate::api::alerts::create_rule,
        crate::api::alerts::update_rule,
        crate::api::alerts::delete_rule,
        crate::api::alerts::list_history,
        crate::api::alerts::mark_history_read,
        crate::api::alerts::dismiss_history,
        crate::api::alerts::snooze_rule_from_history,
        // API Analytics
        crate::api::api_analytics::get_analytics_overview,
        // API Keys
        crate::api::api_keys::create_api_key,
        crate::api::api_keys::list_api_keys,
        crate::api::api_keys::get_api_key,
        crate::api::api_keys::rotate_api_key,
        crate::api::api_keys::revoke_api_key,
        // Contract Events
        crate::api::contract_events::get_verification_summary,
        crate::api::contract_events::list_contract_events,
        crate::api::contract_events::get_contract_event,
        crate::api::contract_events::get_events_for_epoch,
        crate::api::contract_events::get_event_stats,
        // Fee Bumps
        crate::api::fee_bump::get_fee_bump_stats,
        crate::api::fee_bump::get_recent_fee_bumps,
        // Liquidity Pools
        crate::api::liquidity_pools::list_pools,
        crate::api::liquidity_pools::get_pool_stats,
        crate::api::liquidity_pools::get_pool_rankings,
        crate::api::liquidity_pools::get_pool_detail,
        crate::api::liquidity_pools::get_pool_snapshots,
        crate::api::liquidity_pools::get_lp_analytics,
        // Metrics
        crate::api::metrics::metrics_overview,
        // Network
        crate::api::network::get_network_info,
        crate::api::network::get_available_networks,
        // RPC
        crate::api::rpc::rpc_health_check,
        crate::api::rpc::get_latest_ledger,
        crate::api::rpc::get_payments,
        crate::api::rpc::get_account_payments,
        crate::api::rpc::get_trades,
        crate::api::rpc::get_order_book,
        // SEP-31
        crate::api::sep31_proxy::get_info,
        crate::api::sep31_proxy::post_quote,
        crate::api::sep31_proxy::post_transaction,
        crate::api::sep31_proxy::get_transactions,
        crate::api::sep31_proxy::get_transaction,
        crate::api::sep31_proxy::get_customer,
        crate::api::sep31_proxy::put_customer,
        crate::api::sep31_proxy::list_anchors,
        // Transactions
        crate::api::transactions::create_transaction,
        crate::api::transactions::get_transaction,
        crate::api::transactions::add_signature,
        crate::api::transactions::submit_transaction,
        // Trustlines
        crate::api::trustlines::get_trustline_metrics,
        crate::api::trustlines::get_trustline_rankings,
        crate::api::trustlines::get_trustline_history,
        crate::api::trustlines::get_trustline_cohorts,
        // Webhooks
        crate::api::webhooks::register_webhook,
        crate::api::webhooks::list_webhooks,
        crate::api::webhooks::get_webhook,
        crate::api::webhooks::delete_webhook,
        crate::api::webhooks::test_webhook,
        // Account Merges
        crate::api::account_merges::get_account_merge_stats,
        crate::api::account_merges::get_recent_account_merges,
        crate::api::account_merges::get_destination_patterns,
        // Achievements (quests) — feature-gated; see AchievementsApiDoc below
        // and `full_openapi()`.
        // Asset Verification
        crate::api::asset_verification::verify_asset,
        crate::api::asset_verification::get_verification,
        crate::api::asset_verification::list_verified_assets,
        crate::api::asset_verification::report_suspicious_asset,
        // Auth
        crate::api::auth::login,
        crate::api::auth::verify_2fa,
        crate::api::auth::refresh,
        crate::api::auth::logout,
        crate::api::auth::list_sessions,
        crate::api::auth::revoke_session,
        crate::api::auth::revoke_other_sessions,
        // 2FA
        crate::api::twofa::initiate_enrollment,
        crate::api::twofa::confirm_enrollment,
        crate::api::twofa::disable_2fa,
        crate::api::twofa::regenerate_backup_codes,
        // Admin
        crate::api::admin_ip_whitelist::list_whitelist,
        crate::api::admin_ip_whitelist::add_to_whitelist,
        crate::api::admin_ip_whitelist::remove_from_whitelist,
        crate::api::admin_ip_whitelist::check_whitelist,
        crate::api::audit_log::query_audit_log,
        crate::api::audit_log::verify_audit_log_integrity,
        // Cache
        crate::api::cache_stats::get_cache_stats,
        crate::api::cache_stats::reset_cache_stats,
        // Governance — feature-gated; see GovernanceApiDoc below and
        // `full_openapi()`.
        // OAuth
        crate::api::oauth::authorize,
        crate::api::oauth::token,
        crate::api::oauth::revoke,
        crate::api::oauth::list_apps,
        // SEP-10
        crate::api::sep10::get_info,
        crate::api::sep10::request_challenge,
        crate::api::sep10::verify_challenge,
        crate::api::sep10::logout,
        // SEP-24
        crate::api::sep24_proxy::get_info,
        crate::api::sep24_proxy::post_deposit_interactive,
        crate::api::sep24_proxy::post_withdraw_interactive,
        crate::api::sep24_proxy::get_transactions,
        crate::api::sep24_proxy::get_transaction,
        crate::api::sep24_proxy::list_anchors,
        // Verification Rewards
        crate::api::verification_rewards::verify_snapshot,
        crate::api::verification_rewards::get_user_stats,
        crate::api::verification_rewards::get_leaderboard,
        crate::api::verification_rewards::get_user_verifications,
        crate::api::verification_rewards::get_public_user_stats,
        crate::api::verification_rewards::get_review_queue,
        crate::api::verification_rewards::approve_review,
        crate::api::verification_rewards::reject_review,
        crate::api::verification_rewards::get_cluster_info,
        // Snapshots
        crate::api::snapshots::generate_snapshot,
        crate::api::snapshots::contract_health_check,
        crate::api::snapshots::get_snapshot_data,
        crate::api::snapshots::verify_snapshot,
        crate::api::snapshots::verify_snapshot_chain,
        // Search
        crate::api::search::search,
        // Corridor insights
        crate::api::corridor_insights::get_corridor_trends,
        crate::api::corridor_insights::get_corridor_anomalies,
        crate::api::corridor_insights::get_anomaly_feed,
        crate::api::corridor_insights::get_corridor_health_score,
        crate::api::corridor_report::export_corridor_report,
        // User preferences
        crate::api::user_preferences::get_preferences,
        crate::api::user_preferences::put_preferences,
        // API key usage
        crate::api::api_key_usage::get_api_key_usage,
    ),
    components(
        schemas(
            crate::api::anchors::AnchorsResponse,
            crate::api::anchors::AnchorMetricsResponse,
            crate::api::corridors::CorridorResponse,
            crate::api::preflight::PreflightRequest,
            crate::api::billing::PlanResponse,
            crate::api::billing::CreateInvoiceRequest,
            crate::api::billing::ConfirmInvoiceRequest,
            crate::api::billing::ConfirmInvoiceResponse,
            crate::billing::Invoice,
            crate::billing::Subscription,
            crate::api::preflight::PreflightResponse,
            crate::api::preflight::PreflightCheck,
            crate::api::preflight::PreflightDecision,
            crate::api::preflight::CheckStatus,
            crate::api::preflight::PreflightBatchRequest,
            crate::api::preflight::PreflightBatchResponse,
            crate::api::preflight::PreflightBatchItem,
            crate::api::preflight::PreflightItemError,
            crate::api::corridors::CorridorDetailResponse,
            crate::api::corridors::CorridorFailedPayment,
            crate::api::corridors::PaginatedCorridorFailures,
            crate::api::corridors::SuccessRateDataPoint,
            crate::api::corridors::LatencyDataPoint,
            crate::api::corridors::LiquidityDataPoint,
            crate::api::corridors::VolumeDataPoint,
            crate::api::price_feed::PriceResponse,
            crate::api::price_feed::PricesResponse,
            crate::api::price_feed::ConvertResponse,
            crate::api::price_feed::CacheStatsResponse,
            crate::api::cost_calculator::PaymentRoute,
            crate::api::cost_calculator::CostCalculationRequest,
            crate::api::cost_calculator::RouteCostBreakdown,
            crate::api::cost_calculator::RouteEstimate,
            crate::api::cost_calculator::CostCalculationResponse,
            crate::api::cost_calculator::FeeModel,
            crate::api::snapshots::SnapshotResponse,
            crate::api::snapshots::SubmissionInfo,
            crate::api::snapshots::GenerateSnapshotRequest,
            crate::api::snapshots::ContractHealthResponse,
            crate::models::TrustlineCohortMatrix,
            crate::models::TrustlineCohortRetention,
            crate::models::CohortWeekRetention,
            crate::models::LpReturnsAnalytics,
            crate::models::LpSnapshotReturn,
            crate::services::verification_rewards::ReviewQueueItem,
            crate::services::verification_rewards::ClusterInfo,
            crate::snapshot::verify::VerificationReport,
            crate::api::snapshots::ChainVerificationReport,
            crate::snapshot::verify::VerificationStatus,
            crate::snapshot::verify::VerificationChecks,
            crate::snapshot::verify::OnChainRecord,
            crate::api::anchors::UpdateMetricsRequest,
            crate::api::anchors::CreateAssetRequest,
            crate::api::corridors::UpdateCorridorMetricsFromTxns,
            crate::api::corridors::CorridorPaymentDto,
            crate::models::Anchor,
            crate::models::SortBy,
            crate::models::Asset,
            crate::models::CreateAnchorRequest,
            crate::models::CreateCorridorRequest,
            crate::models::corridor::Corridor,
            crate::observability::frontend_metrics::FrontendMetric,
            crate::observability::frontend_metrics::FrontendError,
            crate::observability::frontend_metrics::FrontendMetricsBatch,
            crate::observability::frontend_metrics::FrontendMetricsSummary,
            crate::observability::frontend_metrics::FrontendMetricSummary,
            crate::observability::frontend_metrics::PageSummary,
            crate::models::ScoreComponentDetail,
            crate::models::AnchorHealthScoreExplanation,
            crate::models::StageLatencyStat,
            crate::models::AnchorSettlementStagesResponse,
            crate::services::stellar_toml::TomlDiagnostic,
            crate::services::stellar_toml::TomlValidationReport,
            crate::api::anchors::ValidateTomlRequest,
            // Pagination envelope (see crate::pagination)
            crate::pagination::PageMeta,
            crate::pagination::PageLinks,
            crate::api::search::SearchResponse,
            crate::api::search::SearchResult,
            crate::api::search::SearchResultType,
            crate::api::search::SearchCounts,
            crate::api::corridor_insights::CorridorTrendsResponse,
            crate::api::corridor_insights::PeriodChange,
            crate::services::corridor_series::SeriesPoint,
            crate::services::corridor_series::PeriodSummary,
            crate::services::corridor_series::Window,
            crate::services::corridor_series::Bucket,
            crate::api::corridor_insights::AnomalyReport,
            crate::api::corridor_insights::CorridorHealthResponse,
            crate::api::corridor_report::CorridorReport,
            crate::api::user_preferences::UserPreferences,
            crate::api::user_preferences::UserPreferencesResponse,
            crate::api::user_preferences::DashboardWidget,
            crate::api::api_key_usage::ApiKeyUsageResponse,
            crate::api::api_key_usage::UsageByDay,
            crate::api::api_key_usage::UsageByRoute,
            crate::api::api_key_usage::UsageByStatus,
            crate::api::api_key_usage::RecentRequest,
            crate::services::corridor_anomalies::Anomaly,
            crate::services::corridor_anomalies::AnomalyMetric,
            crate::services::corridor_anomalies::Direction,
            crate::services::corridor_anomalies::Severity,
            crate::services::corridor_health::HealthScore,
            crate::services::corridor_health::HealthComponent,
            crate::services::corridor_health::HealthPenalty,
            crate::services::corridor_health::HealthStatus,
        )
    ),
    tags(
        (name = "Alerts", description = "Alert management and notification endpoints"),
        (name = "Analytics", description = "API analytics endpoints"),
        (name = "Anchors", description = "Anchor management and metrics endpoints"),
        (name = "API Keys", description = "API key management endpoints"),
        (name = "Contract Events", description = "Smart contract event tracking"),
        (name = "Corridors", description = "Payment corridor analytics endpoints"),
        (name = "Database", description = "Database query performance monitoring"),
        (name = "Export", description = "Data export endpoints (CSV, JSON, Excel)"),
        (name = "Fee Bumps", description = "Fee bump transaction tracking"),
        (name = "Liquidity Pools", description = "Liquidity pool analytics"),
        (name = "Metrics", description = "System metrics and monitoring"),
        (name = "Billing", description = "Paid API key plan, settled in USDC on Stellar"),
        (name = "Preflight", description = "Pre-payment corridor check for off-ramp and payout apps"),
        (name = "Network", description = "Stellar network configuration"),
        (name = "Prices", description = "Real-time asset price feed endpoints"),
        (name = "Cost Calculator", description = "Cross-border payment cost estimation and route comparison"),
        (name = "Search", description = "Unified search across anchors, assets and corridors"),
        (name = "RPC", description = "Stellar RPC integration endpoints"),
        (name = "SEP-31", description = "SEP-31 cross-border payment endpoints"),
        (name = "Transactions", description = "Transaction management endpoints"),
        (name = "Trustlines", description = "Trustline analytics endpoints"),
        (name = "Webhooks", description = "Webhook management endpoints"),
        (name = "Account Merges", description = "Account merge tracking endpoints"),
        (name = "Asset Verification", description = "Asset verification and reporting"),
        (name = "Auth", description = "Authentication, session, and 2FA endpoints"),
        (name = "Admin", description = "Admin-only endpoints (IP whitelist, audit log) -- require an admin account (is_admin)"),
        (name = "Cache", description = "Cache management endpoints"),
        (name = "OAuth", description = "OAuth integration endpoints"),
        (name = "SEP-10", description = "SEP-10 authentication endpoints"),
        (name = "SEP-24", description = "SEP-24 hosted deposit/withdrawal endpoints"),
        (name = "Verification Rewards", description = "Snapshot verification reward endpoints"),
        (name = "Snapshots", description = "Snapshot generation and submission endpoints"),
    )
)]
pub struct ApiDoc;

/// Quests/achievements paths — split out because the `achievements` module
/// is feature-gated (off by default, see issue #2659). A derive macro's
/// `paths(...)` list can't reference a function that may not exist, so
/// these live in their own `OpenApi` doc that only exists when the feature
/// does, merged into the full spec by `full_openapi()`.
#[cfg(feature = "quests")]
#[derive(OpenApi)]
#[openapi(
    paths(
        crate::api::achievements::get_quests,
        crate::api::achievements::get_achievements,
    ),
    tags((name = "Achievements", description = "Quest and achievement definitions"))
)]
pub struct AchievementsApiDoc;

/// Governance paths — split out for the same reason as `AchievementsApiDoc`
/// (the `governance` module is feature-gated, off by default, see #2659).
#[cfg(feature = "governance")]
#[derive(OpenApi)]
#[openapi(
    paths(
        crate::api::governance::create_proposal,
        crate::api::governance::activate_proposal,
        crate::api::governance::list_proposals,
        crate::api::governance::get_proposal,
        crate::api::governance::cast_vote,
        crate::api::governance::get_votes,
        crate::api::governance::has_voted,
        crate::api::governance::add_comment,
        crate::api::governance::get_comments,
        crate::api::governance::refresh_tally,
        crate::api::governance::get_reconciliation_discrepancies,
        crate::api::governance::reconcile_proposal,
    ),
    components(
        schemas(
            crate::services::governance::GovernanceDiscrepancy,
            crate::services::governance::ReconciliationReport,
        )
    ),
    tags((name = "Governance", description = "Governance proposal and voting endpoints"))
)]
pub struct GovernanceApiDoc;

/// The full OpenAPI spec: the always-on `ApiDoc`, plus the feature-gated
/// quests/governance docs when those features are enabled. Use this
/// (instead of `ApiDoc::openapi()` directly) wherever the spec is served
/// or exported, so toggling `--features quests,governance` doesn't drift
/// the generated docs away from what's actually mounted in
/// `crate::api::v1::routes`.
#[must_use]
pub fn full_openapi() -> utoipa::openapi::OpenApi {
    #[allow(unused_mut)]
    let mut spec = ApiDoc::openapi();
    #[cfg(feature = "quests")]
    {
        spec = spec.merge_from(AchievementsApiDoc::openapi());
    }
    #[cfg(feature = "governance")]
    {
        spec = spec.merge_from(GovernanceApiDoc::openapi());
    }
    spec
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use std::path::Path;

    #[test]
    fn generate_openapi_json() {
        let json = full_openapi()
            .to_pretty_json()
            .expect("Failed to serialize OpenAPI spec");

        let path = if Path::new("../docs").exists() {
            "../docs/openapi.json"
        } else {
            "docs/openapi.json"
        };

        let mut file = File::create(path).expect("Failed to create docs/openapi.json");
        file.write_all(json.as_bytes())
            .expect("Failed to write to docs/openapi.json");
    }
}
