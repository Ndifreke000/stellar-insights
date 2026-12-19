use crate::alerts::{AlertManager, AlertType};
use crate::database::Database;
use crate::models::corridor_alerts::{CorridorAlertConfig, CorridorPerformanceSnapshot};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::broadcast;

/// Configurable evaluation windows and status thresholds for [`CorridorPerformanceMonitor`].
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorWindowConfig {
    /// Polling interval in seconds when spawned with default schedule.
    pub evaluation_interval_secs: u64,
    /// Maximum age difference (in seconds) between current and previous snapshots
    /// for relative delta comparisons. Snapshots older than this window are ignored
    /// for relative change checks.
    pub snapshot_window_secs: i64,
    /// Success rate below this value is classified as `"warning"` (default: `0.90`).
    pub warning_success_rate: f64,
    /// Success rate below this value is classified as `"critical"` (default: `0.80`).
    pub critical_success_rate: f64,
    /// Relative success rate drop percentage above which severity escalates to `"critical"`.
    pub critical_success_rate_drop_pct: f64,
    /// Relative liquidity drop percentage above which severity escalates to `"critical"`.
    pub critical_liquidity_drop_pct: f64,
}

impl Default for MonitorWindowConfig {
    fn default() -> Self {
        Self {
            evaluation_interval_secs: 60,
            snapshot_window_secs: 3600,
            warning_success_rate: 0.9,
            critical_success_rate: 0.8,
            critical_success_rate_drop_pct: 25.0,
            critical_liquidity_drop_pct: 50.0,
        }
    }
}

impl MonitorWindowConfig {
    /// Load window configuration from environment variables, falling back to defaults.
    #[must_use]
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(v) = std::env::var("CORRIDOR_MONITOR_INTERVAL_SECS") {
            if let Ok(parsed) = v.parse::<u64>() {
                if parsed > 0 {
                    cfg.evaluation_interval_secs = parsed;
                }
            }
        }
        if let Ok(v) = std::env::var("CORRIDOR_MONITOR_WINDOW_SECS") {
            if let Ok(parsed) = v.parse::<i64>() {
                if parsed > 0 {
                    cfg.snapshot_window_secs = parsed;
                }
            }
        }
        if let Ok(v) = std::env::var("CORRIDOR_MONITOR_WARNING_RATE") {
            if let Ok(parsed) = v.parse::<f64>() {
                if (0.0..=1.0).contains(&parsed) {
                    cfg.warning_success_rate = parsed;
                }
            }
        }
        if let Ok(v) = std::env::var("CORRIDOR_MONITOR_CRITICAL_RATE") {
            if let Ok(parsed) = v.parse::<f64>() {
                if (0.0..=1.0).contains(&parsed) {
                    cfg.critical_success_rate = parsed;
                }
            }
        }
        cfg
    }
}

/// Pure alert candidate produced by [`evaluate_snapshots`].
#[derive(Debug, Clone, PartialEq)]
pub struct TriggeredAlert {
    pub alert_type: String,
    pub severity: String,
    pub message: String,
    pub old_value: Option<f64>,
    pub new_value: Option<f64>,
    pub threshold_value: Option<f64>,
}

/// Classify a corridor's health status from its success rate using the configured thresholds.
#[must_use]
pub fn classify_corridor_status(success_rate: f64, window: &MonitorWindowConfig) -> &'static str {
    if success_rate < window.critical_success_rate {
        "critical"
    } else if success_rate < window.warning_success_rate {
        "warning"
    } else {
        "healthy"
    }
}

/// Pure evaluation of a corridor's current and optional previous snapshot against an alert config
/// and configurable monitoring window.
#[must_use]
pub fn evaluate_snapshots(
    corridor_key: &str,
    current: &CorridorPerformanceSnapshot,
    previous: Option<&CorridorPerformanceSnapshot>,
    config: &CorridorAlertConfig,
    window: &MonitorWindowConfig,
) -> Vec<TriggeredAlert> {
    let mut triggered_alerts = Vec::new();

    // Only use previous snapshot for relative comparisons if it falls within the configured window.
    let prev_in_window = previous.filter(|prev| {
        let delta = current
            .snapshot_time
            .signed_duration_since(prev.snapshot_time)
            .num_seconds();
        delta >= 0 && delta <= window.snapshot_window_secs
    });

    // Check absolute thresholds
    if let Some(threshold) = config.success_rate_threshold {
        if current.success_rate < threshold {
            triggered_alerts.push(TriggeredAlert {
                alert_type: "success_rate_below".to_string(),
                severity: "critical".to_string(),
                message: format!(
                    "Corridor {} success rate {:.1}% dropped below threshold {:.1}%",
                    corridor_key,
                    current.success_rate * 100.0,
                    threshold * 100.0
                ),
                old_value: prev_in_window.map(|p| p.success_rate),
                new_value: Some(current.success_rate),
                threshold_value: Some(threshold),
            });
        }
    }

    if let Some(threshold) = config.latency_threshold_ms {
        if current.avg_settlement_latency_ms > threshold {
            triggered_alerts.push(TriggeredAlert {
                alert_type: "latency_above".to_string(),
                severity: "warning".to_string(),
                message: format!(
                    "Corridor {} latency {:.0}ms exceeded threshold {:.0}ms",
                    corridor_key, current.avg_settlement_latency_ms, threshold
                ),
                old_value: prev_in_window.map(|p| p.avg_settlement_latency_ms),
                new_value: Some(current.avg_settlement_latency_ms),
                threshold_value: Some(threshold),
            });
        }
    }

    if let Some(threshold) = config.liquidity_threshold_usd {
        if current.liquidity_depth_usd < threshold {
            triggered_alerts.push(TriggeredAlert {
                alert_type: "liquidity_below".to_string(),
                severity: "critical".to_string(),
                message: format!(
                    "Corridor {} liquidity ${:.0} dropped below threshold ${:.0}",
                    corridor_key, current.liquidity_depth_usd, threshold
                ),
                old_value: prev_in_window.map(|p| p.liquidity_depth_usd),
                new_value: Some(current.liquidity_depth_usd),
                threshold_value: Some(threshold),
            });
        }
    }

    // Check relative thresholds (percentage changes) within the configured window
    if let Some(prev) = prev_in_window {
        // Success rate drop
        if prev.success_rate > 0.0 {
            let drop_pct =
                ((prev.success_rate - current.success_rate) / prev.success_rate) * 100.0;
            if drop_pct > config.success_rate_drop_pct {
                triggered_alerts.push(TriggeredAlert {
                    alert_type: "success_rate_drop".to_string(),
                    severity: if drop_pct > window.critical_success_rate_drop_pct {
                        "critical"
                    } else {
                        "warning"
                    }
                    .to_string(),
                    message: format!(
                        "Corridor {} success rate dropped {:.1}% (from {:.1}% to {:.1}%)",
                        corridor_key,
                        drop_pct,
                        prev.success_rate * 100.0,
                        current.success_rate * 100.0
                    ),
                    old_value: Some(prev.success_rate),
                    new_value: Some(current.success_rate),
                    threshold_value: Some(config.success_rate_drop_pct),
                });
            }
        }

        // Latency increase
        if prev.avg_settlement_latency_ms > 0.0 {
            let increase_pct = ((current.avg_settlement_latency_ms
                - prev.avg_settlement_latency_ms)
                / prev.avg_settlement_latency_ms)
                * 100.0;
            if increase_pct > config.latency_increase_pct {
                triggered_alerts.push(TriggeredAlert {
                    alert_type: "latency_increase".to_string(),
                    severity: "warning".to_string(),
                    message: format!(
                        "Corridor {} latency increased {:.1}% (from {:.0}ms to {:.0}ms)",
                        corridor_key,
                        increase_pct,
                        prev.avg_settlement_latency_ms,
                        current.avg_settlement_latency_ms
                    ),
                    old_value: Some(prev.avg_settlement_latency_ms),
                    new_value: Some(current.avg_settlement_latency_ms),
                    threshold_value: Some(config.latency_increase_pct),
                });
            }
        }

        // Liquidity drop
        if prev.liquidity_depth_usd > 0.0 {
            let drop_pct = ((prev.liquidity_depth_usd - current.liquidity_depth_usd)
                / prev.liquidity_depth_usd)
                * 100.0;
            if drop_pct > config.liquidity_drop_pct {
                triggered_alerts.push(TriggeredAlert {
                    alert_type: "liquidity_drop".to_string(),
                    severity: if drop_pct > window.critical_liquidity_drop_pct {
                        "critical"
                    } else {
                        "warning"
                    }
                    .to_string(),
                    message: format!(
                        "Corridor {} liquidity dropped {:.1}% (from ${:.0} to ${:.0})",
                        corridor_key,
                        drop_pct,
                        prev.liquidity_depth_usd,
                        current.liquidity_depth_usd
                    ),
                    old_value: Some(prev.liquidity_depth_usd),
                    new_value: Some(current.liquidity_depth_usd),
                    threshold_value: Some(config.liquidity_drop_pct),
                });
            }
        }

        // Status transition detection (e.g. Healthy <-> Warning <-> Critical)
        let current_status = classify_corridor_status(current.success_rate, window);
        let prev_status = classify_corridor_status(prev.success_rate, window);

        if prev_status != current_status {
            let severity = if current_status == "critical" {
                "critical"
            } else if current_status == "warning" {
                "warning"
            } else {
                "info"
            };

            triggered_alerts.push(TriggeredAlert {
                alert_type: "status_transition".to_string(),
                severity: severity.to_string(),
                message: format!(
                    "Corridor {} status transitioned from {} to {}",
                    corridor_key, prev_status, current_status
                ),
                old_value: Some(prev.success_rate),
                new_value: Some(current.success_rate),
                threshold_value: None,
            });
        }
    }

    triggered_alerts
}

/// Background service that monitors corridor performance and triggers alerts.
pub struct CorridorPerformanceMonitor {
    db: Arc<Database>,
    alert_manager: Arc<AlertManager>,
    tx: broadcast::Sender<CorridorPerformanceAlert>,
    window_config: MonitorWindowConfig,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CorridorPerformanceAlert {
    pub config_id: String,
    pub corridor_key: String,
    pub alert_type: String,
    pub severity: String,
    pub message: String,
    pub old_value: Option<f64>,
    pub new_value: Option<f64>,
    pub threshold_value: Option<f64>,
    pub timestamp: String,
}

impl CorridorPerformanceMonitor {
    pub fn new(
        db: Arc<Database>,
        alert_manager: Arc<AlertManager>,
    ) -> (Self, broadcast::Receiver<CorridorPerformanceAlert>) {
        Self::with_config(db, alert_manager, MonitorWindowConfig::from_env())
    }

    pub fn with_config(
        db: Arc<Database>,
        alert_manager: Arc<AlertManager>,
        window_config: MonitorWindowConfig,
    ) -> (Self, broadcast::Receiver<CorridorPerformanceAlert>) {
        let (tx, rx) = broadcast::channel(256);
        (
            Self {
                db,
                alert_manager,
                tx,
                window_config,
            },
            rx,
        )
    }

    /// Return the active window configuration.
    #[must_use]
    pub fn window_config(&self) -> &MonitorWindowConfig {
        &self.window_config
    }

    /// Spawn the background monitoring loop.
    pub fn spawn(self: &Arc<Self>, interval_secs: u64) -> tokio::task::JoinHandle<()> {
        let effective_interval = if interval_secs > 0 {
            interval_secs
        } else {
            self.window_config.evaluation_interval_secs
        };
        let monitor = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker =
                tokio::time::interval(tokio::time::Duration::from_secs(effective_interval));
            loop {
                ticker.tick().await;
                if let Err(e) = monitor.evaluate_all_corridors().await {
                    tracing::error!(error = %e, "Corridor performance monitor evaluation failed");
                }
            }
        })
    }

    /// Evaluate all corridors against active alert configs.
    async fn evaluate_all_corridors(&self) -> anyhow::Result<()> {
        let configs = self.db.get_all_active_corridor_alert_configs().await?;
        if configs.is_empty() {
            return Ok(());
        }

        // Group configs by corridor_key (None = global monitoring)
        let mut corridor_configs: HashMap<Option<String>, Vec<&CorridorAlertConfig>> =
            HashMap::new();
        for config in &configs {
            corridor_configs
                .entry(config.corridor_key.clone())
                .or_default()
                .push(config);
        }

        // For corridor-specific configs, check each corridor
        for (corridor_key_opt, configs_for_corridor) in &corridor_configs {
            if let Some(corridor_key) = corridor_key_opt {
                self.evaluate_corridor(corridor_key, configs_for_corridor)
                    .await?;
            }
        }

        Ok(())
    }

    /// Evaluate a single corridor against its alert configs.
    async fn evaluate_corridor(
        &self,
        corridor_key: &str,
        configs: &[&CorridorAlertConfig],
    ) -> anyhow::Result<()> {
        let current = match self
            .db
            .get_latest_snapshot_for_corridor(corridor_key)
            .await?
        {
            Some(s) => s,
            None => return Ok(()),
        };

        let previous = self
            .db
            .get_previous_snapshot_for_corridor(corridor_key)
            .await?;

        for config in configs {
            // Check cooldown
            if let Some(last_triggered) = config.last_triggered_at {
                let elapsed = chrono::Utc::now()
                    .signed_duration_since(last_triggered)
                    .num_seconds();
                if elapsed < config.cooldown_seconds as i64 {
                    continue;
                }
            }

            let triggered_alerts = evaluate_snapshots(
                corridor_key,
                &current,
                previous.as_ref(),
                config,
                &self.window_config,
            );

            // Process triggered alerts
            for alert_item in triggered_alerts {
                let TriggeredAlert {
                    alert_type,
                    severity,
                    message,
                    old_value: old_val,
                    new_value: new_val,
                    threshold_value: threshold,
                } = alert_item;
                let event = self
                    .db
                    .insert_corridor_alert_event(
                        &config.id,
                        &config.user_id,
                        corridor_key,
                        &alert_type,
                        &severity,
                        &message,
                        old_val,
                        new_val,
                        threshold,
                    )
                    .await?;

                self.db.update_last_triggered(&config.id).await?;

                // Broadcast to WebSocket subscribers
                let alert = CorridorPerformanceAlert {
                    config_id: config.id.clone(),
                    corridor_key: corridor_key.to_string(),
                    alert_type: event.alert_type.clone(),
                    severity: event.severity.clone(),
                    message: event.message.clone(),
                    old_value: event.old_value,
                    new_value: event.new_value,
                    threshold_value: event.threshold_value,
                    timestamp: event.triggered_at.to_rfc3339(),
                };
                let _ = self.tx.send(alert);

                // Also send through the core alert manager for webhook/email delivery
                let alert_type_enum = match alert_type.as_str() {
                    "success_rate_below" | "success_rate_drop" | "status_transition" => {
                        AlertType::SuccessRateDrop
                    }
                    "latency_above" | "latency_increase" => AlertType::LatencyIncrease,
                    "liquidity_below" | "liquidity_drop" => AlertType::LiquidityDecrease,
                    _ => AlertType::SuccessRateDrop,
                };

                self.alert_manager.send_anchor_alert(
                    alert_type_enum,
                    corridor_key,
                    corridor_key,
                    current.failed_transactions,
                    message,
                    old_val.unwrap_or(0.0),
                    new_val.unwrap_or(0.0),
                );

                tracing::info!(
                    corridor_key,
                    alert_type = %event.alert_type,
                    severity = %event.severity,
                    "Corridor performance alert triggered"
                );
            }
        }

        Ok(())
    }

    /// Subscribe to performance alerts.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<CorridorPerformanceAlert> {
        self.tx.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};

    fn make_snapshot(
        corridor_key: &str,
        success_rate: f64,
        latency_ms: f64,
        liquidity_usd: f64,
        age_secs: i64,
    ) -> CorridorPerformanceSnapshot {
        let now = Utc::now() - Duration::seconds(age_secs);
        CorridorPerformanceSnapshot {
            id: format!("snap-{age_secs}"),
            corridor_key: corridor_key.to_string(),
            source_asset_code: "USDC".to_string(),
            source_asset_issuer: "GISSUER1".to_string(),
            destination_asset_code: "NGN".to_string(),
            destination_asset_issuer: "GISSUER2".to_string(),
            success_rate,
            avg_settlement_latency_ms: latency_ms,
            liquidity_depth_usd: liquidity_usd,
            volume_usd: 100_000.0,
            total_transactions: 100,
            successful_transactions: (success_rate * 100.0) as i64,
            failed_transactions: ((1.0 - success_rate) * 100.0) as i64,
            snapshot_time: now,
            created_at: now,
        }
    }

    fn make_config() -> CorridorAlertConfig {
        let now = Utc::now();
        CorridorAlertConfig {
            id: "cfg-1".to_string(),
            user_id: "user-1".to_string(),
            corridor_key: Some("USDC:NGN".to_string()),
            name: "USDC-NGN Monitor".to_string(),
            success_rate_threshold: Some(0.85),
            latency_threshold_ms: Some(5000.0),
            liquidity_threshold_usd: Some(50_000.0),
            success_rate_drop_pct: 10.0,
            latency_increase_pct: 25.0,
            liquidity_drop_pct: 20.0,
            cooldown_seconds: 300,
            notify_email: false,
            notify_webhook: false,
            notify_in_app: true,
            notify_slack: false,
            notify_telegram: false,
            is_active: true,
            last_triggered_at: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn detects_degradation_within_one_window() {
        let window = MonitorWindowConfig {
            snapshot_window_secs: 600,
            ..MonitorWindowConfig::default()
        };
        let config = make_config();
        let prev = make_snapshot("USDC:NGN", 0.96, 2000.0, 100_000.0, 300);
        let curr = make_snapshot("USDC:NGN", 0.70, 6000.0, 40_000.0, 0);

        let alerts = evaluate_snapshots("USDC:NGN", &curr, Some(&prev), &config, &window);
        let types: Vec<&str> = alerts.iter().map(|a| a.alert_type.as_str()).collect();

        assert!(types.contains(&"success_rate_below"));
        assert!(types.contains(&"latency_above"));
        assert!(types.contains(&"liquidity_below"));
        assert!(types.contains(&"success_rate_drop"));
        assert!(types.contains(&"latency_increase"));
        assert!(types.contains(&"liquidity_drop"));
        assert!(types.contains(&"status_transition"));

        let transition = alerts
            .iter()
            .find(|a| a.alert_type == "status_transition")
            .unwrap();
        assert_eq!(transition.severity, "critical");
        assert!(transition.message.contains("from healthy to critical"));
    }

    #[test]
    fn detects_recovery_from_critical_to_healthy() {
        let window = MonitorWindowConfig::default();
        let config = make_config();
        let prev = make_snapshot("USDC:NGN", 0.72, 4000.0, 80_000.0, 120);
        let curr = make_snapshot("USDC:NGN", 0.95, 1800.0, 120_000.0, 0);

        let alerts = evaluate_snapshots("USDC:NGN", &curr, Some(&prev), &config, &window);

        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].alert_type, "status_transition");
        assert_eq!(alerts[0].severity, "info");
        assert!(alerts[0].message.contains("from critical to healthy"));
    }

    #[test]
    fn ignores_previous_snapshot_outside_configured_window() {
        let window = MonitorWindowConfig {
            snapshot_window_secs: 300,
            ..MonitorWindowConfig::default()
        };
        let mut config = make_config();
        config.success_rate_threshold = None;
        config.latency_threshold_ms = None;
        config.liquidity_threshold_usd = None;

        // Previous snapshot is 900s old (> 300s window), so relative checks must be skipped.
        let prev = make_snapshot("USDC:NGN", 0.98, 1000.0, 200_000.0, 900);
        let curr = make_snapshot("USDC:NGN", 0.75, 4000.0, 50_000.0, 0);

        let alerts = evaluate_snapshots("USDC:NGN", &curr, Some(&prev), &config, &window);
        assert!(alerts.is_empty());
    }

    #[test]
    fn respects_custom_window_status_thresholds() {
        let window = MonitorWindowConfig {
            warning_success_rate: 0.98,
            critical_success_rate: 0.95,
            ..MonitorWindowConfig::default()
        };
        assert_eq!(classify_corridor_status(0.99, &window), "healthy");
        assert_eq!(classify_corridor_status(0.96, &window), "warning");
        assert_eq!(classify_corridor_status(0.92, &window), "critical");
    }

    #[test]
    fn no_alerts_when_corridor_is_healthy_and_stable() {
        let window = MonitorWindowConfig::default();
        let config = make_config();
        let prev = make_snapshot("USDC:NGN", 0.98, 1500.0, 100_000.0, 60);
        let curr = make_snapshot("USDC:NGN", 0.97, 1550.0, 99_000.0, 0);

        let alerts = evaluate_snapshots("USDC:NGN", &curr, Some(&prev), &config, &window);
        assert!(alerts.is_empty());
    }
}
