//! Evaluates users' alert rules (`alert_rules`) against the stored hourly
//! corridor aggregates and delivers what fires.
//!
//! Before this engine nothing ever evaluated those rules: users could create
//! them through `/api/alerts/rules`, but no alert was ever produced.
//!
//! Each tick (run on one replica via leader election):
//! 1. builds the latest metrics per corridor from the most recent hour with
//!    data (looking back at most `FRESHNESS_HOURS`), plus a health score;
//! 2. checks every active, un-snoozed rule against its corridor (or every
//!    corridor for a rule without one), with a per rule+corridor cooldown;
//! 3. records the alert in `alert_history` (the in-app inbox), sends it to
//!    the owner's webhooks subscribed to `alert.triggered` when the rule asks
//!    for webhook delivery, and logs email requests;
//! 4. broadcasts new adverse corridor anomalies to WebSocket clients as
//!    `health_alert` messages (public corridor data, no user information).

use chrono::{DateTime, Duration, Utc};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::corridor_anomalies::{detect_all, DetectionConfig};
use super::corridor_health::score_corridor;
use super::corridor_series::{current_hour_end, load_hourly, summarize, HourlyRow};
use crate::database::Database;
use crate::models::alerts::AlertRule;
use crate::websocket::{WsMessage, WsState};

/// Metrics a rule may reference, with accepted aliases.
pub const SUPPORTED_METRICS: &[&str] = &[
    "success_rate",
    "failure_rate",
    "volume_usd",
    "transactions",
    "latency",
    "liquidity",
    "health_score",
];
/// Conditions a rule may use.
pub const SUPPORTED_CONDITIONS: &[&str] = &["above", "below", "equals"];

/// Map a rule's metric name (including legacy aliases) to its canonical name.
#[must_use]
pub fn canonical_metric(metric: &str) -> Option<&'static str> {
    match metric.trim().to_ascii_lowercase().as_str() {
        "success_rate" => Some("success_rate"),
        "failure_rate" | "error_rate" => Some("failure_rate"),
        "volume" | "volume_usd" => Some("volume_usd"),
        "transactions" | "total_transactions" => Some("transactions"),
        "latency" | "avg_latency_ms" | "latency_ms" => Some("latency"),
        "liquidity" | "liquidity_depth_usd" => Some("liquidity"),
        "health_score" | "health" => Some("health_score"),
        _ => None,
    }
}

/// Only hours this recent count as "current" for rule evaluation.
const FRESHNESS_HOURS: i64 = 3;
/// A rule fires at most once per corridor within this period.
const DEFAULT_COOLDOWN_MINUTES: i64 = 60;

/// Latest metrics for one corridor.
#[derive(Debug, Clone, PartialEq)]
pub struct CorridorSnapshot {
    pub corridor_key: String,
    pub hour: DateTime<Utc>,
    pub values: HashMap<&'static str, f64>,
}

/// Build snapshots from rows covering (at least) the last 24 hours.
#[must_use]
pub fn snapshots(rows: &[HourlyRow], now: DateTime<Utc>) -> Vec<CorridorSnapshot> {
    let fresh_after = current_hour_end(now) - Duration::hours(FRESHNESS_HOURS);
    let mut by_corridor: HashMap<&str, Vec<&HourlyRow>> = HashMap::new();
    for r in rows {
        by_corridor
            .entry(r.corridor_key.as_str())
            .or_default()
            .push(r);
    }
    let mut out: Vec<CorridorSnapshot> = by_corridor
        .into_iter()
        .filter_map(|(key, mut rs)| {
            rs.sort_by_key(|r| r.hour);
            let latest = rs
                .iter()
                .rev()
                .find(|r| r.hour >= fresh_after && r.total_transactions > 0)?;
            let s = summarize(std::slice::from_ref(*latest));
            let mut values = HashMap::new();
            if let Some(sr) = s.success_rate {
                values.insert("success_rate", sr);
                values.insert("failure_rate", ((100.0 - sr) * 100.0).round() / 100.0);
            }
            values.insert("volume_usd", s.volume_usd);
            values.insert("transactions", s.total_transactions as f64);
            if let Some(l) = s.avg_latency_ms {
                values.insert("latency", l);
            }
            values.insert("liquidity", s.avg_liquidity_depth_usd);
            let day_start = current_hour_end(now) - Duration::hours(24);
            let day: Vec<HourlyRow> = rs
                .iter()
                .filter(|r| r.hour >= day_start)
                .map(|r| (*r).clone())
                .collect();
            values.insert("health_score", score_corridor(&day, 24, &[]).score);
            Some(CorridorSnapshot {
                corridor_key: key.to_string(),
                hour: latest.hour,
                values,
            })
        })
        .collect();
    out.sort_by(|a, b| a.corridor_key.cmp(&b.corridor_key));
    out
}

/// Whether `value` meets the rule's condition.
#[must_use]
pub fn condition_met(condition: &str, value: f64, threshold: f64) -> bool {
    match condition {
        "above" => value > threshold,
        "below" => value < threshold,
        "equals" => (value - threshold).abs() < 1e-9,
        _ => false,
    }
}

/// A rule that fired for a corridor.
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub rule_id: String,
    pub user_id: String,
    pub corridor_key: String,
    pub metric: &'static str,
    pub value: f64,
    pub threshold: f64,
    pub condition: String,
    pub hour: DateTime<Utc>,
    pub message: String,
}

/// Evaluate rules against snapshots (pure: no cooldown, no I/O).
#[must_use]
pub fn evaluate(
    rules: &[AlertRule],
    snaps: &[CorridorSnapshot],
    now: DateTime<Utc>,
) -> Vec<Trigger> {
    let mut out = Vec::new();
    for rule in rules {
        if !rule.is_active || rule.snoozed_until.is_some_and(|t| t > now) {
            continue;
        }
        let Some(metric) = canonical_metric(&rule.metric_type) else {
            continue;
        };
        for snap in snaps {
            if rule
                .corridor_id
                .as_deref()
                .is_some_and(|c| !c.is_empty() && c != snap.corridor_key)
            {
                continue;
            }
            let Some(&value) = snap.values.get(metric) else {
                continue;
            };
            if condition_met(&rule.condition, value, rule.threshold) {
                out.push(Trigger {
                    rule_id: rule.id.clone(),
                    user_id: rule.user_id.clone(),
                    corridor_key: snap.corridor_key.clone(),
                    metric,
                    value,
                    threshold: rule.threshold,
                    condition: rule.condition.clone(),
                    hour: snap.hour,
                    message: format!(
                        "{} on {} is {:.2}, {} your threshold of {:.2} (hour starting {})",
                        metric,
                        snap.corridor_key,
                        value,
                        rule.condition,
                        rule.threshold,
                        snap.hour.format("%Y-%m-%d %H:00 UTC")
                    ),
                });
            }
        }
    }
    out
}

/// Statistics from one engine tick.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TickReport {
    pub corridors: usize,
    pub rules: usize,
    pub fired: usize,
    pub suppressed_by_cooldown: usize,
    pub webhooks_queued: usize,
    pub anomalies_broadcast: usize,
}

pub struct AlertRuleEngine {
    db: Arc<Database>,
    ws: Option<Arc<WsState>>,
    cooldown: Duration,
    announced: tokio::sync::Mutex<HashSet<String>>,
}

impl AlertRuleEngine {
    #[must_use]
    pub fn new(db: Arc<Database>, ws: Option<Arc<WsState>>) -> Self {
        let minutes = std::env::var("ALERT_RULE_COOLDOWN_MINUTES")
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|m| (1..=10_080).contains(m))
            .unwrap_or(DEFAULT_COOLDOWN_MINUTES);
        Self {
            db,
            ws,
            cooldown: Duration::minutes(minutes),
            announced: tokio::sync::Mutex::new(HashSet::new()),
        }
    }

    async fn in_cooldown(&self, t: &Trigger, now: DateTime<Utc>) -> anyhow::Result<bool> {
        // triggered_at is stored as SQLite datetime() text.
        let since = (now - self.cooldown)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let recent: Option<String> = sqlx::query_scalar(
            "SELECT id FROM alert_history
             WHERE rule_id = ? AND corridor_id = ? AND triggered_at >= ? LIMIT 1",
        )
        .bind(&t.rule_id)
        .bind(&t.corridor_key)
        .bind(since)
        .fetch_optional(self.db.pool())
        .await?;
        Ok(recent.is_some())
    }

    /// Queue an `alert.triggered` event for the rule owner's own webhooks.
    async fn queue_webhooks(&self, t: &Trigger, history_id: &str) -> anyhow::Result<usize> {
        let hooks: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, event_types FROM webhooks WHERE user_id = ? AND is_active = 1",
        )
        .bind(&t.user_id)
        .fetch_all(self.db.pool())
        .await?;
        let service = crate::webhooks::WebhookService::new(self.db.pool().clone());
        let payload = serde_json::json!({
            "alert_id": history_id,
            "rule_id": t.rule_id,
            "corridor_key": t.corridor_key,
            "metric": t.metric,
            "value": t.value,
            "condition": t.condition,
            "threshold": t.threshold,
            "hour": t.hour,
            "message": t.message,
        });
        let mut queued = 0;
        for (id, types) in hooks {
            let event = crate::webhooks::WebhookEventType::AlertTriggered.as_str();
            if types.split(',').any(|e| e.trim() == event) {
                service
                    .create_webhook_event(&id, event, payload.clone())
                    .await?;
                queued += 1;
            }
        }
        Ok(queued)
    }

    /// Run one evaluation pass.
    pub async fn tick(&self, now: DateTime<Utc>) -> anyhow::Result<TickReport> {
        let to = current_hour_end(now);
        let rows = load_hourly(self.db.pool(), None, to - Duration::days(7), to).await?;
        let snaps = snapshots(&rows, now);
        let rules = self.db.get_all_active_alert_rules().await?;
        let mut report = TickReport {
            corridors: snaps.len(),
            rules: rules.len(),
            ..TickReport::default()
        };

        for rule in rules
            .iter()
            .filter(|r| canonical_metric(&r.metric_type).is_none())
        {
            tracing::debug!(rule_id = %rule.id, metric = %rule.metric_type, "alert rule uses an unknown metric; skipped");
        }

        for t in evaluate(&rules, &snaps, now) {
            if self.in_cooldown(&t, now).await? {
                report.suppressed_by_cooldown += 1;
                continue;
            }
            let history = self
                .db
                .insert_alert_history(
                    &t.rule_id,
                    &t.user_id,
                    Some(t.corridor_key.clone()),
                    t.metric,
                    t.value,
                    t.threshold,
                    &t.condition,
                    &t.message,
                )
                .await?;
            report.fired += 1;
            let rule = rules.iter().find(|r| r.id == t.rule_id);
            if rule.is_some_and(|r| r.notify_webhook) {
                match self.queue_webhooks(&t, &history.id).await {
                    Ok(n) => report.webhooks_queued += n,
                    Err(e) => {
                        tracing::warn!(rule_id = %t.rule_id, "alert webhook queueing failed: {e}")
                    }
                }
            }
            if rule.is_some_and(|r| r.notify_email) {
                tracing::info!(
                    user_id = crate::logging::redaction::redact_user_id(&t.user_id),
                    "alert email requested (no SMTP delivery configured for alerts)"
                );
            }
        }

        // Public anomaly broadcast: new adverse anomalies in the last 2 hours.
        if let Some(ws) = &self.ws {
            let anomalies = detect_all(
                rows,
                DetectionConfig {
                    detect_hours: 2,
                    ..DetectionConfig::default()
                },
            );
            let mut announced = self.announced.lock().await;
            for a in anomalies.into_iter().filter(|a| a.adverse) {
                let key = format!("{}|{:?}|{}", a.corridor_key, a.metric, a.hour.to_rfc3339());
                if !announced.insert(key) {
                    continue;
                }
                ws.broadcast(WsMessage::HealthAlert {
                    corridor_id: a.corridor_key.clone(),
                    severity: format!("{:?}", a.severity).to_lowercase(),
                    message: a.explanation.clone(),
                    timestamp: a.hour.to_rfc3339(),
                });
                report.anomalies_broadcast += 1;
            }
            // Forget anything older than the detection horizon.
            let horizon = (to - Duration::hours(3)).to_rfc3339();
            announced.retain(|k| k.rsplit('|').next().is_some_and(|h| h >= horizon.as_str()));
        }
        Ok(report)
    }

    /// Run `tick` forever every `interval_secs`.
    pub async fn run(self: Arc<Self>, interval_secs: u64) {
        let mut interval =
            tokio::time::interval(std::time::Duration::from_secs(interval_secs.max(30)));
        loop {
            interval.tick().await;
            match self.tick(Utc::now()).await {
                Ok(r) if r.fired > 0 || r.anomalies_broadcast > 0 => {
                    tracing::info!(?r, "alert rule engine tick");
                }
                Ok(_) => {}
                Err(e) => tracing::error!("alert rule engine tick failed: {e}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::corridor_series::tests::row;
    use chrono::{DurationRound, TimeZone};

    fn rule(
        id: &str,
        corridor: Option<&str>,
        metric: &str,
        cond: &str,
        threshold: f64,
    ) -> AlertRule {
        AlertRule {
            id: id.into(),
            user_id: "u1".into(),
            corridor_id: corridor.map(Into::into),
            metric_type: metric.into(),
            condition: cond.into(),
            threshold,
            notify_email: false,
            notify_webhook: false,
            notify_in_app: true,
            is_active: true,
            snoozed_until: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 2, 12, 30, 0).unwrap()
    }

    fn rows() -> Vec<HourlyRow> {
        let base = now().duration_trunc(Duration::hours(1)).unwrap();
        let mut a = row(base, 100, 20, 5_000.0);
        a.corridor_key = "A:GA->XLM:native".into();
        let mut b = row(base - Duration::hours(1), 100, 1, 9_000.0);
        b.corridor_key = "B:GB->XLM:native".into();
        // Stale corridor: last data 10 hours ago.
        let mut c = row(base - Duration::hours(10), 100, 50, 1.0);
        c.corridor_key = "C:GC->XLM:native".into();
        vec![a, b, c]
    }

    #[test]
    fn snapshots_use_fresh_latest_hours_only() {
        let snaps = snapshots(&rows(), now());
        assert_eq!(snaps.len(), 2);
        assert_eq!(snaps[0].corridor_key, "A:GA->XLM:native");
        assert_eq!(snaps[0].values["success_rate"], 80.0);
        assert_eq!(snaps[0].values["failure_rate"], 20.0);
        assert_eq!(snaps[0].values["latency"], 1000.0);
        assert!(snaps[0].values.contains_key("health_score"));
    }

    #[test]
    fn evaluates_corridor_and_global_rules() {
        let snaps = snapshots(&rows(), now());
        let rules = vec![
            rule(
                "r1",
                Some("A:GA->XLM:native"),
                "success_rate",
                "below",
                95.0,
            ),
            rule("r2", None, "volume", "above", 4_000.0),
            rule(
                "r3",
                Some("B:GB->XLM:native"),
                "success_rate",
                "below",
                95.0,
            ),
            rule("r4", None, "made_up_metric", "above", 0.0),
        ];
        let fired = evaluate(&rules, &snaps, now());
        let ids: Vec<(&str, &str)> = fired
            .iter()
            .map(|t| (t.rule_id.as_str(), t.corridor_key.as_str()))
            .collect();
        assert_eq!(
            ids,
            vec![
                ("r1", "A:GA->XLM:native"),
                ("r2", "A:GA->XLM:native"),
                ("r2", "B:GB->XLM:native"),
            ]
        );
        assert!(fired[0].message.contains("below your threshold of 95.00"));
    }

    #[test]
    fn snoozed_and_inactive_rules_do_not_fire() {
        let snaps = snapshots(&rows(), now());
        let mut snoozed = rule("s", None, "transactions", "above", 1.0);
        snoozed.snoozed_until = Some(now() + Duration::hours(1));
        let mut inactive = rule("i", None, "transactions", "above", 1.0);
        inactive.is_active = false;
        let mut expired_snooze = rule("e", None, "transactions", "above", 1.0);
        expired_snooze.snoozed_until = Some(now() - Duration::hours(1));
        let fired = evaluate(&[snoozed, inactive, expired_snooze], &snaps, now());
        assert!(fired.iter().all(|t| t.rule_id == "e"));
        assert_eq!(fired.len(), 2);
    }

    #[test]
    fn metric_aliases() {
        assert_eq!(canonical_metric("latency_ms"), Some("latency"));
        assert_eq!(canonical_metric("Liquidity"), Some("liquidity"));
        assert_eq!(canonical_metric("nope"), None);
        for m in SUPPORTED_METRICS {
            assert_eq!(canonical_metric(m), Some(*m));
        }
    }
}
