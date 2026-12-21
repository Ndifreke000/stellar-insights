use stellar_insights_backend::api::corridor_insights::{
    compute_wilson_interval, CorridorInsightsResponse, CorridorSuccessRate,
};

#[test]
fn small_sample_has_wide_interval() {
    // 3 payments, all successful: point estimate 1.0 but interval must be wide.
    let interval = compute_wilson_interval(3, 3, 0.95);
    assert!(
        interval.lower < 0.5,
        "lower bound should be low for n=3, got {}",
        interval.lower
    );
    assert!(interval.upper <= 1.0);
    assert!(
        interval.upper - interval.lower > 0.4,
        "interval should be wide for n=3"
    );
}

#[test]
fn large_sample_has_narrow_interval() {
    // 3000 payments, all successful: interval should be tight near 1.0.
    let interval = compute_wilson_interval(3000, 3000, 0.95);
    assert!(
        interval.lower > 0.99,
        "lower bound should be high for n=3000, got {}",
        interval.lower
    );
    assert!(interval.upper <= 1.0);
    assert!(
        interval.upper - interval.lower < 0.02,
        "interval should be narrow for n=3000"
    );
}

#[test]
fn zero_sample_returns_full_uncertainty() {
    let interval = compute_wilson_interval(0, 0, 0.95);
    assert_eq!(interval.lower, 0.0);
    assert_eq!(interval.upper, 1.0);
}

#[test]
fn success_rate_includes_sample_size_and_interval() {
    let rate = CorridorSuccessRate::new(3, 3);
    assert_eq!(rate.sample_size, 3);
    assert!((rate.success_rate - 1.0).abs() < f64::EPSILON);
    assert!(rate.confidence_interval.lower < 0.5);
    assert!(rate.low_confidence, "n=3 should be flagged low confidence");
}

#[test]
fn large_sample_is_not_low_confidence() {
    let rate = CorridorSuccessRate::new(3000, 3000);
    assert_eq!(rate.sample_size, 3000);
    assert!(
        !rate.low_confidence,
        "n=3000 should not be flagged low confidence"
    );
}

#[test]
fn response_serializes_interval_fields() {
    let response = CorridorInsightsResponse {
        corridor: "USDC->NGN".to_string(),
        success_rate: CorridorSuccessRate::new(10, 8),
    };
    let json = serde_json::to_value(&response).expect("serialize");
    assert_eq!(json["success_rate"]["sample_size"], 10);
    assert!(json["success_rate"]["confidence_interval"]["lower"].is_number());
    assert!(json["success_rate"]["confidence_interval"]["upper"].is_number());
    assert!(json["success_rate"]["low_confidence"].is_boolean());
}
