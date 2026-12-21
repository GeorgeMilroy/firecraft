//! The REST JSON form of a value (KC-035, KC-483), which a query's `structuredQuery` holds
//! (FS-303, FS-050) and a pasted REST query carries (FS-210).
//!
//! | Value | REST JSON |
//! | --- | --- |
//! | null | `{"nullValue": "NULL_VALUE"}` (`null` read too) |
//! | boolean | `{"booleanValue": true}` |
//! | integer | `{"integerValue": "42"}` (a whole JSON number read too) |
//! | double | `{"doubleValue": 2.5}`; `"NaN"`, `"Infinity"`, `"-Infinity"`; −0.0 as `-0` |
//! | timestamp | `{"timestampValue": "2026-12-19T10:15:30.123456Z"}` |
//! | string | `{"stringValue": "…"}` |
//! | bytes | `{"bytesValue": "<base64>"}` (URL-safe read too) |
//! | reference | `{"referenceValue": "projects/{p}/databases/{d}/documents/{path}"}` |
//! | geopoint | `{"geoPointValue": {"latitude": …, "longitude": …}}` (an absent one read as 0) |
//! | array | `{"arrayValue": {"values": […]}}` (`values` absent read as empty) |
//! | map | `{"mapValue": {"fields": {…}}}` (`fields` absent read as empty) |
//! | vector | the map of `__type__` = `"__vector__"` and `value`, an array of doubles (FS-025) |

use crate::firestore::{DatabaseName, GeoPoint, Map, Reference, Timestamp, Value};
use crate::json::{self, Number};
use crate::typed_json::base64;

fn member(name: &str, value: json::Value) -> json::Value {
    json::Value::Object(vec![(name.to_owned(), value)])
}

fn text(value: &str) -> json::Value {
    json::Value::String(value.to_owned())
}

/// A double as REST JSON writes it: a number, `-0` for −0.0, or the name of NaN or an infinity.
fn double(value: f64) -> json::Value {
    if value.is_nan() {
        return text("NaN");
    }
    if value.is_infinite() {
        return text(if value < 0.0 { "-Infinity" } else { "Infinity" });
    }
    if value == 0.0 && value.is_sign_negative() {
        return Number::parse("-0").map_or_else(|| text("-0"), json::Value::Number);
    }
    Number::from_f64(value).map_or_else(|| text("NaN"), json::Value::Number)
}

/// `value` in REST JSON (KC-483).
#[must_use]
pub fn value_to_rest(value: &Value) -> json::Value {
    match value {
        Value::Null => member("nullValue", text("NULL_VALUE")),
        Value::Boolean(flag) => member("booleanValue", json::Value::Bool(*flag)),
        Value::Integer(number) => member("integerValue", text(&number.to_string())),
        Value::Double(number) => member("doubleValue", double(*number)),
        Value::Timestamp(time) => member("timestampValue", text(&time.format_rfc3339())),
        Value::String(content) => member("stringValue", text(content)),
        Value::Bytes(bytes) => member("bytesValue", text(&base64::encode(bytes))),
        Value::Reference(reference) => member(
            "referenceValue",
            text(&reference.database.resource_name(&reference.path.to_any())),
        ),
        Value::GeoPoint(point) => member(
            "geoPointValue",
            json::Value::Object(vec![
                ("latitude".to_owned(), double(point.latitude)),
                ("longitude".to_owned(), double(point.longitude)),
            ]),
        ),
        Value::Array(items) => member(
            "arrayValue",
            json::Value::Object(vec![(
                "values".to_owned(),
                json::Value::Array(items.iter().map(value_to_rest).collect()),
            )]),
        ),
        Value::Map(map) => member("mapValue", fields_to_rest(map)),
        Value::Vector(values) => member(
            "mapValue",
            json::Value::Object(vec![(
                "fields".to_owned(),
                json::Value::Object(vec![
                    (
                        "__type__".to_owned(),
                        member("stringValue", text("__vector__")),
                    ),
                    (
                        "value".to_owned(),
                        member(
                            "arrayValue",
                            json::Value::Object(vec![(
                                "values".to_owned(),
                                json::Value::Array(
                                    values
                                        .iter()
                                        .map(|number| member("doubleValue", double(*number)))
                                        .collect(),
                                ),
                            )]),
                        ),
                    ),
                ]),
            )]),
        ),
    }
}

fn fields_to_rest(map: &Map) -> json::Value {
    json::Value::Object(vec![(
        "fields".to_owned(),
        json::Value::Object(
            map.iter()
                .map(|(name, value)| (name.clone(), value_to_rest(value)))
                .collect(),
        ),
    )])
}

/// Whether `text` is an optional `-` and one or more decimal digits.
fn is_decimal(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn read_double(json: &json::Value) -> Option<f64> {
    match json {
        json::Value::Number(number) => number.as_f64(),
        json::Value::String(name) => match name.as_str() {
            "NaN" => Some(f64::NAN),
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            _ => None,
        },
        _ => None,
    }
}

fn read_integer(json: &json::Value) -> Option<i64> {
    match json {
        json::Value::String(digits) if is_decimal(digits) => digits.parse().ok(),
        json::Value::Number(number) => number.as_i64(),
        _ => None,
    }
}

/// The members of an object, each name at most once, none outside `allowed`.
fn members<'a>(json: &'a json::Value, allowed: &[&str]) -> Option<&'a [(String, json::Value)]> {
    let members = json.as_object()?;
    members
        .iter()
        .all(|(name, _)| allowed.contains(&name.as_str()))
        .then_some(members)
}

fn read_geopoint(json: &json::Value) -> Option<GeoPoint> {
    members(json, &["latitude", "longitude"])?;
    let coordinate = |name| json.get(name).map_or(Some(0.0), read_double);
    Some(GeoPoint {
        latitude: coordinate("latitude")?,
        longitude: coordinate("longitude")?,
    })
}

fn read_fields(json: &json::Value) -> Option<Map> {
    members(json, &["fields"])?;
    let Some(fields) = json.get("fields") else {
        return Some(Map::new());
    };
    fields
        .as_object()?
        .iter()
        .map(|(name, value)| value_from_rest(value).map(|value| (name.clone(), value)))
        .collect()
}

/// A map that is the REST form of a vector (FS-025): exactly `__type__` = `"__vector__"` and
/// `value`, an array of doubles.
fn as_vector(map: &Map) -> Option<Vec<f64>> {
    if map.len() != 2 || map.get("__type__") != Some(&Value::String("__vector__".to_owned())) {
        return None;
    }
    let Some(Value::Array(items)) = map.get("value") else {
        return None;
    };
    items
        .iter()
        .map(|item| match item {
            Value::Double(number) => Some(*number),
            _ => None,
        })
        .collect()
}

/// Reads a value in REST JSON (KC-483): an object of exactly one of the members of the table
/// above. `None` for anything else, for an integer outside 64 bits, a timestamp outside its
/// range, a reference that is not a document's full name, or a double too large for any.
#[must_use]
pub fn value_from_rest(json: &json::Value) -> Option<Value> {
    let [(name, content)] = json.as_object()? else {
        return None;
    };
    Some(match name.as_str() {
        "nullValue" => match content {
            json::Value::Null => Value::Null,
            json::Value::String(word) if word == "NULL_VALUE" => Value::Null,
            _ => return None,
        },
        "booleanValue" => Value::Boolean(content.as_bool()?),
        "integerValue" => Value::Integer(read_integer(content)?),
        "doubleValue" => Value::Double(read_double(content)?),
        "timestampValue" => Value::Timestamp(Timestamp::parse_rfc3339(content.as_str()?).ok()?),
        "stringValue" => Value::String(content.as_str()?.to_owned()),
        "bytesValue" => Value::Bytes(base64::decode_standard_or_url_safe(content.as_str()?)?),
        "referenceValue" => {
            let (database, path) = DatabaseName::split_document_name(content.as_str()?)?;
            Value::Reference(Reference { database, path })
        }
        "geoPointValue" => Value::GeoPoint(read_geopoint(content)?),
        "arrayValue" => {
            members(content, &["values"])?;
            match content.get("values") {
                None => Value::Array(Vec::new()),
                Some(values) => Value::Array(
                    values
                        .as_array()?
                        .iter()
                        .map(value_from_rest)
                        .collect::<Option<Vec<_>>>()?,
                ),
            }
        }
        "mapValue" => {
            let map = read_fields(content)?;
            as_vector(&map).map_or(Value::Map(map), Value::Vector)
        }
        _ => return None,
    })
}
