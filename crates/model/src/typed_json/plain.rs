//! Plain JSON (JOB-044): each value in its nearest JSON form, without markers. Written only;
//! it does not preserve types, and wherever it is offered it is labeled so.

use crate::firestore::{AnyPath, DatabaseName, Map, Value};
use crate::json::{self, Number, Style};

use super::base64;
use super::encode::{MAX_SAFE_INTEGER, is_negative_zero};

fn text(value: &str) -> json::Value {
    json::Value::String(value.to_owned())
}

/// A double in its nearest JSON form: the shortest number, or `"NaN"`, `"Infinity"`,
/// `"-Infinity"`; −0.0 is the string `"-0"`, which is Typed JSON's `{"$double": "-0"}` without
/// its marker, since JSON tools write the number `-0` as `0`.
fn double(value: f64) -> json::Value {
    match Number::from_f64(value) {
        None if value.is_nan() => text("NaN"),
        None if value.is_sign_negative() => text("-Infinity"),
        None => text("Infinity"),
        Some(_) if is_negative_zero(value) => text("-0"),
        Some(number) => json::Value::Number(number),
    }
}

/// The plain JSON of `value` (JOB-044): a timestamp as RFC 3339 in UTC with six fraction
/// digits; a reference as its path relative to `this` database, or the full name of another
/// database's document; bytes in standard base64 with padding; a geopoint as
/// `{"latitude": …, "longitude": …}`; NaN and the infinities as `"NaN"`, `"Infinity"` and
/// `"-Infinity"`; an integer outside ±(2⁵³−1) as a decimal string; a vector as an array of
/// numbers; every other value as Typed JSON writes it, without a marker (a whole double as a
/// number, a map with a name beginning `$` as a plain object).
#[must_use]
pub fn plain(value: &Value, this: &DatabaseName) -> json::Value {
    match value {
        Value::Null => json::Value::Null,
        Value::Boolean(flag) => json::Value::Bool(*flag),
        Value::Integer(number) => {
            if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(number) {
                json::Value::Number(Number::from_i64(*number))
            } else {
                text(&number.to_string())
            }
        }
        Value::Double(number) => double(*number),
        Value::Timestamp(time) => text(&time.format_rfc3339()),
        Value::String(string) => text(string),
        Value::Bytes(bytes) => text(&base64::encode(bytes)),
        Value::Reference(reference) => {
            if &reference.database == this {
                text(&reference.path.format())
            } else {
                text(
                    &reference
                        .database
                        .resource_name(&AnyPath::Document(reference.path.clone())),
                )
            }
        }
        Value::GeoPoint(point) => json::Value::Object(vec![
            (String::from("latitude"), double(point.latitude)),
            (String::from("longitude"), double(point.longitude)),
        ]),
        Value::Array(items) => {
            json::Value::Array(items.iter().map(|item| plain(item, this)).collect())
        }
        Value::Map(map) => plain_fields(map, this),
        Value::Vector(values) => {
            json::Value::Array(values.iter().map(|value| double(*value)).collect())
        }
    }
}

/// The plain JSON of a map or a document's fields: an object.
#[must_use]
pub fn plain_fields(map: &Map, this: &DatabaseName) -> json::Value {
    json::Value::Object(
        map.iter()
            .map(|(name, value)| (name.clone(), plain(value, this)))
            .collect(),
    )
}

/// The plain JSON of `value` as text.
#[must_use]
pub fn plain_text(value: &Value, this: &DatabaseName, style: Style) -> String {
    json::write(&plain(value, this), style)
}
