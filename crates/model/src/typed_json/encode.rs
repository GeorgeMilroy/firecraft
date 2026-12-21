//! Firestore values to Typed JSON.

use crate::firestore::{DatabaseName, Document, Map, Value};
use crate::json::{self, Number};

use super::base64;

/// 2⁵³ − 1: the largest integer written as a bare JSON number.
pub(super) const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

pub(super) fn marker(name: &str, inner: json::Value) -> json::Value {
    json::Value::Object(vec![(name.to_owned(), inner)])
}

fn text(value: &str) -> json::Value {
    json::Value::String(value.to_owned())
}

/// The name of a double that JSON has no number for.
fn special_double(value: f64) -> &'static str {
    if value.is_nan() {
        "NaN"
    } else if value.is_sign_negative() {
        "-Infinity"
    } else {
        "Infinity"
    }
}

/// Whether `value` is −0.0.
pub(super) fn is_negative_zero(value: f64) -> bool {
    value == 0.0 && value.is_sign_negative()
}

/// A double as a value: a bare number when it is finite, not whole and so written with a
/// fraction or an exponent; `$double` otherwise.
fn double(value: f64) -> json::Value {
    match Number::from_f64(value) {
        None => marker("$double", text(special_double(value))),
        Some(_) if is_negative_zero(value) => marker("$double", text("-0")),
        Some(number) if value.fract() == 0.0 => marker("$double", json::Value::Number(number)),
        Some(number) => json::Value::Number(number),
    }
}

/// A double inside `$geopoint` or `$vector`, where every number is a double: a bare number,
/// whole or not, except −0.0, NaN and the infinities, which keep their `$double`.
pub(super) fn coordinate(value: f64) -> json::Value {
    match Number::from_f64(value) {
        None => marker("$double", text(special_double(value))),
        Some(_) if is_negative_zero(value) => marker("$double", text("-0")),
        Some(number) => json::Value::Number(number),
    }
}

fn integer(value: i64) -> json::Value {
    if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value) {
        json::Value::Number(Number::from_i64(value))
    } else {
        marker("$int", text(&value.to_string()))
    }
}

/// The Typed JSON of `value`, references relative to `this` database when they point into it.
#[must_use]
pub fn encode(value: &Value, this: &DatabaseName) -> json::Value {
    match value {
        Value::Null => json::Value::Null,
        Value::Boolean(flag) => json::Value::Bool(*flag),
        Value::Integer(number) => integer(*number),
        Value::Double(number) => double(*number),
        Value::Timestamp(time) => marker("$timestamp", text(&time.format_rfc3339())),
        Value::String(string) => text(string),
        Value::Bytes(bytes) => marker("$bytes", text(&base64::encode(bytes))),
        Value::Reference(reference) => {
            let path = text(&reference.path.format());
            if &reference.database == this {
                marker("$reference", path)
            } else {
                marker(
                    "$reference",
                    json::Value::Object(vec![
                        (String::from("database"), text(&reference.database.format())),
                        (String::from("path"), path),
                    ]),
                )
            }
        }
        Value::GeoPoint(point) => marker(
            "$geopoint",
            json::Value::Object(vec![
                (String::from("latitude"), coordinate(point.latitude)),
                (String::from("longitude"), coordinate(point.longitude)),
            ]),
        ),
        Value::Array(items) => {
            // Loops rather than an iterator's adapters, here and below: each level of the
            // recursion then takes one frame of the stack instead of several.
            let mut array = Vec::with_capacity(items.len());
            for item in items {
                array.push(encode(item, this));
            }
            json::Value::Array(array)
        }
        Value::Map(map) => encode_fields(map, this),
        Value::Vector(values) => marker(
            "$vector",
            json::Value::Array(values.iter().map(|value| coordinate(*value)).collect()),
        ),
    }
}

/// The Typed JSON of a map: an object, wrapped in `$map` when a name begins with `$`.
#[must_use]
pub fn encode_fields(map: &Map, this: &DatabaseName) -> json::Value {
    let mut members = Vec::with_capacity(map.len());
    for (name, value) in map {
        members.push((name.clone(), encode(value, this)));
    }
    let object = json::Value::Object(members);
    if map.names().any(|name| name.starts_with('$')) {
        marker("$map", object)
    } else {
        object
    }
}

/// The envelope of `document`: `path` relative to its database, `createTime` and `updateTime`
/// when it has them, and `data`, its fields as a map value.
#[must_use]
pub fn encode_document(document: &Document, this: &DatabaseName) -> json::Value {
    envelope(document, this, true)
}

/// The envelope, with or without its two times.
pub(super) fn envelope(document: &Document, this: &DatabaseName, times: bool) -> json::Value {
    let mut members = vec![(String::from("path"), text(&document.path.format()))];
    if times {
        if let Some(time) = document.create_time {
            members.push((String::from("createTime"), text(&time.format_rfc3339())));
        }
        if let Some(time) = document.update_time {
            members.push((String::from("updateTime"), text(&time.format_rfc3339())));
        }
    }
    members.push((String::from("data"), encode_fields(&document.fields, this)));
    json::Value::Object(members)
}
