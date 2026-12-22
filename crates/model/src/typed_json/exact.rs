//! Whether Typed JSON names its values exactly (FS-085).

use crate::firestore::Timestamp;
use crate::json;

/// Whether every number and time of `json`, Typed JSON that decodes, is the value it decodes to:
/// no double is rounded (`9007199254740993.0`), no integer loses the sign of `-0`, and no
/// timestamp has a digit beyond the microsecond. A vector is not judged: FireCraft does not edit
/// one (FS-094).
#[must_use]
pub fn is_exact(json: &json::Value) -> bool {
    match json {
        json::Value::Number(number) if number.has_fraction_or_exponent() => double(json),
        json::Value::Number(number) => number.as_text() != "-0",
        json::Value::Array(items) => items.iter().all(is_exact),
        json::Value::Object(members) => match members.as_slice() {
            [(name, content)] if name == "$double" => double(content),
            [(name, content)] if name == "$int" => content.as_str() != Some("-0"),
            [(name, content)] if name == "$timestamp" => {
                content.as_str().is_none_or(Timestamp::is_exact_rfc3339)
            }
            [(name, content)] if name == "$geopoint" => {
                content.as_object().is_none_or(|coordinates| {
                    coordinates.iter().all(|(_, coordinate)| match coordinate {
                        json::Value::Number(_) => double(coordinate),
                        marked => is_exact(marked),
                    })
                })
            }
            _ => members.iter().all(|(_, value)| is_exact(value)),
        },
        json::Value::Null | json::Value::Bool(_) | json::Value::String(_) => true,
    }
}

/// Whether a number read as a double is that double; the names of `$double` are.
fn double(content: &json::Value) -> bool {
    match content {
        json::Value::Number(number) => number.as_f64().is_some_and(|value| number.names(value)),
        _ => true,
    }
}
