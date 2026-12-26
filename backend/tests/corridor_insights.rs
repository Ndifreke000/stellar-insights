use payraider_backend::api::corridor_insights::{wilson_interval, SuccessRateConfidence};

#[test]
fn small_sample_has_wide_interval() {
    // 3 payments, all successful: point estimate 1.0 but interval must be wide.
    let (lower, upper) = wilson_interval(3, 3);
    assert!(
        lower < 0.5,
        "lower bound should be low for n=3, got {lower}"
    );
    assert!(upper <= 1.0);
    assert!(upper - lower > 0.4, "interval should be wide for n=3");
}

#[test]
fn large_sample_has_narrow_interval() {
    // 3000 payments, all successful: interval should be tight near 1.0.
    let (lower, upper) = wilson_interval(3000, 3000);
    assert!(
        lower > 0.99,
        "lower bound should be high for n=3000, got {lower}"
    );
    assert!(upper <= 1.0);
    assert!(upper - lower < 0.02, "interval should be narrow for n=3000");
}

#[test]
fn zero_sample_returns_full_uncertainty() {
    assert_eq!(wilson_interval(0, 0), (0.0, 1.0));
}

#[test]
fn confidence_serializes_interval_fields() {
    let (ci_lower, ci_upper) = wilson_interval(8, 10);
    let confidence = SuccessRateConfidence {
        success_rate: Some(0.8),
        sample_size: 10,
        ci_lower,
        ci_upper,
        low_confidence: true,
    };
    let json = serde_json::to_value(&confidence).expect("serialize");
    assert_eq!(json["sample_size"], 10);
    assert!(json["ci_lower"].is_number());
    assert!(json["ci_upper"].is_number());
    assert!(json["low_confidence"].is_boolean());
}
