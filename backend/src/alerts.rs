use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AlertType {
    SuccessRateDrop,
    LatencyIncrease,
    LiquidityDecrease,
    AnchorStatusChange,
    AnchorMetricChange,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alert {
    pub alert_type: AlertType,
    pub corridor_id: Option<String>,
    pub anchor_id: Option<String>,
    pub message: String,
    pub old_value: f64,
    pub new_value: f64,
    pub timestamp: String,
}

pub struct AlertManager {
    tx: broadcast::Sender<Alert>,
    webhook_event_service: Option<Arc<crate::services::webhook_event_service::WebhookEventService>>,
}

impl AlertManager {
    #[must_use]
    pub fn new() -> (Self, broadcast::Receiver<Alert>) {
        let (tx, rx) = broadcast::channel(100);
        (
            Self {
                tx,
                webhook_event_service: None,
            },
            rx,
        )
    }

    #[must_use]
    pub fn new_with_webhooks(
        webhook_event_service: Arc<crate::services::webhook_event_service::WebhookEventService>,
    ) -> (Self, broadcast::Receiver<Alert>) {
        let (tx, rx) = broadcast::channel(100);
        (
            Self {
                tx,
                webhook_event_service: Some(webhook_event_service),
            },
            rx,
        )
    }

    pub fn check_and_alert(
        &self,
        corridor_id: &str,
        old_success: f64,
        new_success: f64,
        old_latency: f64,
        new_latency: f64,
        old_liquidity: f64,
        new_liquidity: f64,
    ) {
        if new_success < old_success - 10.0 {
            let _ = self.tx.send(Alert {
                alert_type: AlertType::SuccessRateDrop,
                corridor_id: Some(corridor_id.to_string()),
                anchor_id: None,
                message: format!(
                    "Success rate dropped from {old_success:.1}% to {new_success:.1}%"
                ),
                old_value: old_success,
                new_value: new_success,
                timestamp: chrono::Utc::now().to_rfc3339(),
            });
        }

        if new_latency > old_latency * 1.5 {
            let _ = self.tx.send(Alert {
                alert_type: AlertType::LatencyIncrease,
                corridor_id: Some(corridor_id.to_string()),
                anchor_id: None,
                message: format!("Latency increased from {old_latency:.0}ms to {new_latency:.0}ms"),
                old_value: old_latency,
                new_value: new_latency,
                timestamp: chrono::Utc::now().to_rfc3339(),
            });
        }

        if new_liquidity < old_liquidity * 0.7 {
            let _ = self.tx.send(Alert {
                alert_type: AlertType::LiquidityDecrease,
                corridor_id: Some(corridor_id.to_string()),
                anchor_id: None,
                message: format!(
                    "Liquidity decreased from ${old_liquidity:.0} to ${new_liquidity:.0}"
                ),
                old_value: old_liquidity,
                new_value: new_liquidity,
                timestamp: chrono::Utc::now().to_rfc3339(),
            });
        }
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Alert> {
        self.tx.subscribe()
    }

    /// Emit an anchor alert and fan it out to webhooks.
    ///
    /// `anchor_name` is the anchor's display name from the anchors table
    /// (an empty string falls back to `anchor_id`), and `failed_txn_count` is
    /// the number of failed transactions in the monitoring window (#2992).
    #[allow(clippy::too_many_arguments)]
    pub fn send_anchor_alert(
        &self,
        alert_type: AlertType,
        anchor_id: &str,
        anchor_name: &str,
        failed_txn_count: i64,
        message: String,
        old_value: f64,
        new_value: f64,
    ) {
        let alert = Alert {
            alert_type,
            corridor_id: None,
            anchor_id: Some(anchor_id.to_string()),
            message: message.clone(),
            old_value,
            new_value,
            timestamp: chrono::Utc::now().to_rfc3339(),
        };

        let _ = self.tx.send(alert);

        // Trigger webhook event for anchor status change
        if let Some(webhook_service) = &self.webhook_event_service {
            let event = anchor_status_event(
                anchor_id,
                anchor_name,
                failed_txn_count,
                old_value,
                new_value,
            );

            tokio::spawn({
                let webhook_service = webhook_service.clone();
                let message_clone = message.clone();
                async move {
                    if let Err(e) = webhook_service
                        .trigger_anchor_status_changed(
                            &event.anchor_id,
                            &event.name,
                            &event.old_status,
                            &event.new_status,
                            event.reliability_score,
                            event.failed_txn_count,
                        )
                        .await
                    {
                        tracing::error!(
                            error = %e,
                            alert_message = %message_clone,
                            "Failed to trigger anchor status webhook"
                        );
                    }
                }
            });
        }
    }
}

/// Build the `anchor_status_changed` webhook payload for an anchor alert.
/// An empty display name falls back to the anchor id (#2992).
#[must_use]
pub fn anchor_status_event(
    anchor_id: &str,
    anchor_name: &str,
    failed_txn_count: i64,
    old_value: f64,
    new_value: f64,
) -> crate::webhooks::events::AnchorStatusChangedEvent {
    let status = |v: f64| if v > 90.0 { "healthy" } else { "degraded" };
    let name = if anchor_name.trim().is_empty() {
        anchor_id
    } else {
        anchor_name
    };
    crate::webhooks::events::AnchorStatusChangedEvent {
        anchor_id: anchor_id.to_string(),
        name: name.to_string(),
        old_status: status(old_value).to_string(),
        new_status: status(new_value).to_string(),
        reliability_score: new_value,
        failed_txn_count,
    }
}

#[cfg(test)]
mod anchor_webhook_tests {
    use super::anchor_status_event;

    #[test]
    fn payload_carries_name_and_failure_count() {
        let e = anchor_status_event("anchor-1", "MoneyGram", 7, 99.0, 80.0);
        assert_eq!(e.name, "MoneyGram");
        assert_eq!(e.failed_txn_count, 7);
        assert_eq!(e.old_status, "healthy");
        assert_eq!(e.new_status, "degraded");
    }

    #[test]
    fn unknown_anchor_name_falls_back_to_id() {
        let e = anchor_status_event("anchor-1", "", 0, 99.0, 99.0);
        assert_eq!(e.name, "anchor-1");
    }
}
