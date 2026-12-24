//! Convert node — coerce a value to a target type.
//!
//! Reads `targetType` from node_data and applies the same conversion logic
//! as the executor's inline `convert_value` helper. Supported target types:
//! "string", "number", "integer", "boolean", "json".

use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use twistedflow_engine::node::{Node, NodeCtx, NodeResult};
use twistedflow_macros::node;

#[node(
    name = "Convert",
    type_id = "convert",
    category = "Data",
    description = "Convert a value to a different type"
)]
pub struct ConvertNode;

impl Node for ConvertNode {
    fn execute<'a>(
        &'a self,
        ctx: NodeCtx<'a>,
    ) -> Pin<Box<dyn Future<Output = NodeResult> + Send + 'a>> {
        Box::pin(async move {
            let input = ctx.resolve_input("in:value").await.unwrap_or(Value::Null);

            let target_type = ctx.node_data.get("targetType").and_then(|v| v.as_str());

            let converted = convert_value(input, target_type);
            NodeResult::Data(Some(converted))
        })
    }
}

fn value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        _ => serde_json::to_string(v).unwrap_or_default(),
    }
}

/// Drop the fraction of a number written as text, without rounding.
///
/// Plain decimals never go through f64, which cannot hold every integer above
/// 2^53 and would change long IDs. Text that is not a number, or whose integer
/// does not fit in 64 bits, gives null rather than a different number.
fn text_to_integer(s: &str) -> Value {
    let whole = match s.split_once('.') {
        Some((whole, fraction)) if fraction.bytes().all(|b| b.is_ascii_digit()) => whole,
        _ => s,
    };
    // i128 so that values just outside 64 bits are seen as such, not rounded
    // back into range by the f64 fallback below.
    if let Ok(n) = whole.parse::<i128>() {
        return i64::try_from(n)
            .map(|n| json!(n))
            .or_else(|_| u64::try_from(n).map(|n| json!(n)))
            .unwrap_or(Value::Null);
    }

    // Other notations, such as "1e3" and ".5". The upper bounds are 2^63 and
    // 2^64, because i64::MAX and u64::MAX round up to those as f64.
    match s.parse::<f64>().map(f64::trunc) {
        Ok(n) if n >= i64::MIN as f64 && n < i64::MAX as f64 => json!(n as i64),
        Ok(n) if n >= 0.0 && n < u64::MAX as f64 => json!(n as u64),
        _ => Value::Null,
    }
}

fn convert_value(value: Value, target: Option<&str>) -> Value {
    if value.is_null() {
        return value;
    }
    match target {
        Some("string") => match &value {
            Value::String(_) => value,
            Value::Object(_) | Value::Array(_) => {
                Value::String(serde_json::to_string(&value).unwrap_or_default())
            }
            _ => Value::String(value_to_string(&value)),
        },
        Some("number") => {
            let s = value_to_string(&value);
            match s.parse::<f64>() {
                Ok(n) => json!(n),
                Err(_) => Value::Null,
            }
        }
        Some("integer") => text_to_integer(&value_to_string(&value)),
        Some("boolean") => {
            if let Value::Bool(_) = &value {
                return value;
            }
            let s = value_to_string(&value).to_lowercase();
            match s.trim() {
                "true" | "1" => json!(true),
                "false" | "0" | "" => json!(false),
                _ => json!(!s.is_empty()),
            }
        }
        Some("json") => Value::String(serde_json::to_string(&value).unwrap_or_default()),
        // Unknown or missing target type — pass through unchanged
        _ => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_integer(value: Value) -> Value {
        convert_value(value, Some("integer"))
    }

    #[test]
    fn integer_keeps_every_digit_of_long_ids() {
        // Each value is above 2^53, where f64 can no longer hold every integer.
        for id in [
            json!(1234567890123456789_i64),
            json!(-1234567890123456789_i64),
            json!(9007199254740993_i64),
            json!(i64::MAX),
            json!(i64::MIN),
            json!(u64::MAX),
        ] {
            assert_eq!(to_integer(json!(id.to_string())), id, "from text");
            assert_eq!(to_integer(id.clone()), id, "from a number");
        }
        assert_eq!(
            to_integer(json!("1234567890123456789.7")),
            json!(1234567890123456789_i64)
        );
    }

    #[test]
    fn integer_out_of_range_is_null_instead_of_another_number() {
        for input in [
            json!("18446744073709551616"),
            json!("-9223372036854775809"),
            json!("99999999999999999999999"),
            json!(1e300),
        ] {
            assert_eq!(to_integer(input.clone()), Value::Null, "input {input}");
        }
    }

    #[test]
    fn integer_keeps_short_and_fractional_conversions() {
        for (input, expected) in [
            (json!("42"), json!(42)),
            (json!(42), json!(42)),
            (json!("3.7"), json!(3)),
            (json!(3.7), json!(3)),
            (json!("-3.7"), json!(-3)),
            (json!("-0.5"), json!(0)),
            (json!(".5"), json!(0)),
            (json!("3."), json!(3)),
            (json!("+5"), json!(5)),
            (json!("1e3"), json!(1000)),
            (json!("1.5e3"), json!(1500)),
            (json!(" 42 "), Value::Null),
            (json!("3.x"), Value::Null),
            (json!("x"), Value::Null),
            (json!("."), Value::Null),
            (json!(""), Value::Null),
            (json!("inf"), Value::Null),
            (json!("NaN"), Value::Null),
            (json!(true), Value::Null),
        ] {
            assert_eq!(to_integer(input.clone()), expected, "input {input}");
        }
    }
}
