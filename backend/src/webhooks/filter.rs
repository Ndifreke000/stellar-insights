//! Webhook payload filters (issue #2988).
//!
//! Grammar: a JSON object mapping a field path to a condition.
//!
//! ```json
//! {
//!   "severity": "critical",                         // bare value = eq
//!   "metrics.success_rate": { "lt": 95 },           // dotted path
//!   "corridor_key": { "in": ["USDC->XLM", "EURC->XLM"] },
//!   "asset_code": { "contains": "USD" },
//!   "volume_usd": { "gte": 1000, "lt": 50000 }      // several ops are ANDed
//! }
//! ```
//!
//! Operators: `eq, ne, gt, gte, lt, lte, in, contains`.
//! * `gt/gte/lt/lte` compare numbers (numeric strings are accepted on the
//!   payload side); any non-numeric operand fails the condition.
//! * `in` requires an array operand; matches when the value equals any element.
//! * `contains` matches substrings of strings, or elements of arrays.
//! * An object whose keys are not all operators is treated as a literal
//!   value for equality, so existing filters keep working unchanged.
//! * Every field condition must hold (AND). A missing field fails, except
//!   for `ne`, which a missing field satisfies.

use serde_json::{Map, Value};

pub const OPERATORS: [&str; 8] = ["eq", "ne", "gt", "gte", "lt", "lte", "in", "contains"];

/// Maximum dotted-path depth accepted at creation time.
pub const MAX_PATH_DEPTH: usize = 8;
/// Maximum number of field conditions in one filter.
pub const MAX_CONDITIONS: usize = 32;

fn is_operator_object(map: &Map<String, Value>) -> bool {
    !map.is_empty() && map.keys().all(|k| OPERATORS.contains(&k.as_str()))
}

/// Resolve a dotted path (`a.b.c`) inside `payload`. Numeric segments index arrays.
pub fn resolve_path<'a>(payload: &'a Value, path: &str) -> Option<&'a Value> {
    // Exact top-level key wins, so keys that contain dots still match.
    if let Some(v) = payload.get(path) {
        return Some(v);
    }
    let mut cur = payload;
    for seg in path.split('.') {
        cur = match cur {
            Value::Object(m) => m.get(seg)?,
            Value::Array(a) => a.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

fn as_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn values_equal(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    // 95 == 95.0, "95" vs 95 is intentionally not equal.
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => false,
    }
}

fn eval_op(op: &str, actual: Option<&Value>, operand: &Value) -> bool {
    let Some(actual) = actual else {
        return op == "ne";
    };
    match op {
        "eq" => values_equal(actual, operand),
        "ne" => !values_equal(actual, operand),
        "gt" | "gte" | "lt" | "lte" => match (as_number(actual), as_number(operand)) {
            (Some(a), Some(b)) => match op {
                "gt" => a > b,
                "gte" => a >= b,
                "lt" => a < b,
                _ => a <= b,
            },
            _ => false,
        },
        "in" => operand
            .as_array()
            .is_some_and(|arr| arr.iter().any(|v| values_equal(actual, v))),
        "contains" => match (actual, operand) {
            (Value::String(s), Value::String(needle)) => s.contains(needle.as_str()),
            (Value::Array(arr), needle) => arr.iter().any(|v| values_equal(v, needle)),
            _ => false,
        },
        _ => false,
    }
}

/// Whether `payload` satisfies every condition in `filters`.
/// A non-object (e.g. `null`) filter matches everything.
#[must_use]
pub fn matches(payload: &Value, filters: &Value) -> bool {
    let Some(conditions) = filters.as_object() else {
        return true;
    };
    conditions.iter().all(|(path, cond)| {
        let actual = resolve_path(payload, path);
        match cond {
            Value::Object(ops) if is_operator_object(ops) => {
                ops.iter().all(|(op, operand)| eval_op(op, actual, operand))
            }
            literal => actual.is_some_and(|a| values_equal(a, literal)),
        }
    })
}

/// Validate a filter at webhook creation. Rejects unknown operators (an
/// object mixing operator and non-operator keys, or using an unknown
/// `$`-free key alongside operators), wrong operand types and oversized filters.
pub fn validate(filters: &Value) -> Result<(), String> {
    let conditions = match filters {
        Value::Null => return Ok(()),
        Value::Object(m) => m,
        _ => return Err("filters must be a JSON object".to_string()),
    };
    if conditions.len() > MAX_CONDITIONS {
        return Err(format!(
            "filters may contain at most {MAX_CONDITIONS} conditions"
        ));
    }
    for (path, cond) in conditions {
        if path.is_empty() || path.split('.').any(str::is_empty) {
            return Err(format!("invalid filter path '{path}'"));
        }
        if path.split('.').count() > MAX_PATH_DEPTH {
            return Err(format!(
                "filter path '{path}' is deeper than {MAX_PATH_DEPTH} levels"
            ));
        }
        let Value::Object(ops) = cond else { continue };
        let known = ops
            .keys()
            .filter(|k| OPERATORS.contains(&k.as_str()))
            .count();
        if known == 0 {
            // Literal object compared for equality (backward compatible).
            continue;
        }
        if known != ops.len() {
            let unknown: Vec<&str> = ops
                .keys()
                .map(String::as_str)
                .filter(|k| !OPERATORS.contains(k))
                .collect();
            return Err(format!(
                "unknown filter operator(s) {unknown:?} for '{path}'; allowed: {}",
                OPERATORS.join(", ")
            ));
        }
        for (op, operand) in ops {
            match op.as_str() {
                "gt" | "gte" | "lt" | "lte" if as_number(operand).is_none() => {
                    return Err(format!("operator '{op}' for '{path}' needs a number"));
                }
                "in" if !operand.is_array() => {
                    return Err(format!("operator 'in' for '{path}' needs an array"));
                }
                "contains" if operand.is_object() || operand.is_array() => {
                    return Err(format!("operator 'contains' for '{path}' needs a scalar"));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload() -> Value {
        json!({
            "corridor_key": "USDC->XLM",
            "severity": "warning",
            "metrics": { "success_rate": 93.5, "volume_usd": "12000" },
            "tags": ["anchor", "sep24"]
        })
    }

    #[test]
    fn bare_value_means_eq() {
        assert!(matches(&payload(), &json!({ "severity": "warning" })));
        assert!(!matches(&payload(), &json!({ "severity": "critical" })));
        assert!(!matches(&payload(), &json!({ "missing": "x" })));
    }

    #[test]
    fn numeric_thresholds_and_dotted_paths() {
        assert!(matches(
            &payload(),
            &json!({ "metrics.success_rate": { "lt": 95 } })
        ));
        assert!(!matches(
            &payload(),
            &json!({ "metrics.success_rate": { "gte": 95 } })
        ));
        assert!(matches(
            &payload(),
            &json!({ "metrics.volume_usd": { "gt": 10000, "lte": 12000 } })
        ));
        assert!(!matches(&payload(), &json!({ "severity": { "gt": 1 } })));
    }

    #[test]
    fn in_ne_and_contains() {
        assert!(matches(
            &payload(),
            &json!({ "corridor_key": { "in": ["EURC->XLM", "USDC->XLM"] } })
        ));
        assert!(!matches(
            &payload(),
            &json!({ "corridor_key": { "in": ["EURC->XLM"] } })
        ));
        assert!(matches(
            &payload(),
            &json!({ "severity": { "ne": "critical" } })
        ));
        assert!(matches(&payload(), &json!({ "missing": { "ne": "x" } })));
        assert!(matches(
            &payload(),
            &json!({ "corridor_key": { "contains": "USDC" } })
        ));
        assert!(matches(
            &payload(),
            &json!({ "tags": { "contains": "sep24" } })
        ));
        assert!(!matches(
            &payload(),
            &json!({ "tags": { "contains": "sep31" } })
        ));
    }

    #[test]
    fn all_conditions_must_hold() {
        let f = json!({ "severity": "warning", "metrics.success_rate": { "lt": 90 } });
        assert!(!matches(&payload(), &f));
    }

    #[test]
    fn literal_object_is_equality() {
        let p = json!({ "asset": { "code": "USDC", "issuer": "G1" } });
        assert!(matches(
            &p,
            &json!({ "asset": { "code": "USDC", "issuer": "G1" } })
        ));
        assert!(validate(&json!({ "asset": { "code": "USDC" } })).is_ok());
    }

    #[test]
    fn validation_rejects_unknown_operators_and_bad_operands() {
        assert!(validate(&json!({ "x": { "lt": 5, "between": [1, 2] } })).is_err());
        assert!(validate(&json!({ "x": { "lt": "abc" } })).is_err());
        assert!(validate(&json!({ "x": { "in": "abc" } })).is_err());
        assert!(validate(&json!({ "x": { "contains": [1] } })).is_err());
        assert!(validate(&json!({ "a..b": 1 })).is_err());
        assert!(validate(&json!([1, 2])).is_err());
        assert!(validate(&Value::Null).is_ok());
        assert!(
            validate(&json!({ "metrics.success_rate": { "lt": 95 }, "severity": "critical" }))
                .is_ok()
        );
    }
}
