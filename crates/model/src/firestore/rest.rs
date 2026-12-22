//! A value's REST JSON (KC-035, KC-483) and the vector's map (KC-035a, KC-531, FS-025), both
//! ways, over [`crate::json`], whose numbers keep their tokens so that nothing is rounded: the
//! one converter of the Firestore client's requests and answers and of the `structuredQuery` a
//! query JSON holds (FS-303, FS-210).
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
//!
//! # Reading
//!
//! A value is an object of exactly one member of KC-035. `integerValue` is a decimal string or a
//! JSON number without fraction or exponent; `doubleValue` a number or one of `"NaN"`,
//! `"Infinity"`, `"-Infinity"`; `timestampValue` RFC 3339 with zero to nine fraction digits,
//! truncated to the microsecond (KC-483); `bytesValue` standard or URL-safe base64; a
//! `referenceValue` a full document name; `nullValue` `"NULL_VALUE"` or `null`; `arrayValue` and
//! `mapValue` with `values` or `fields` absent when empty, as ProtoJSON omits them; a
//! `geoPointValue` with `latitude` or `longitude` absent when zero, for the same reason. A map of
//! exactly `__type__` = `"__vector__"` and `value`, an array of doubles, is a vector. A value with
//! no member, two members or a member this build does not know is refused ([`WireRule`]), with
//! the place ([`PlaceStep`]) apart from the rule, never the value; so is a value nested deeper
//! than [`MAX_VALUE_DEPTH`] levels of arrays and maps, counted as the model counts them (an
//! array or map of scalars is one level, and a document's fields are the first), at the first
//! container beyond them (SEC-061, JOB-041).
//!
//! # Writing
//!
//! The one form FireCraft sends for each type, pinned by golden files (QA-062): an integer as a
//! decimal string; a double as a number in the shortest form that reads back to it, −0.0 as
//! `-0`, and NaN and the infinities as their strings; a timestamp in UTC with six fraction
//! digits; bytes in standard base64 with padding; a reference as its full name; `nullValue` as
//! `"NULL_VALUE"`; an empty array or map with its `values` or `fields` written empty; a geopoint
//! with both members.

use std::fmt;

use crate::firestore::{
    DatabaseName, Document, DocumentPath, GeoPoint, MAX_VALUE_DEPTH, Map, Reference, Timestamp,
    Value,
};
use crate::json::{self, Number};
use crate::literal::StaticText;
use crate::text;
use crate::typed_json::base64;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod tests;

/// One step from an answer's entry down to a value: remote data, since a field's name is.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum PlaceStep {
    /// The entry of a streamed answer or of a list, from 0.
    Entry(usize),
    /// A field of a document or a map, by its name.
    Field(String),
    /// An element of an array, from 0.
    Element(usize),
}

/// Shows the kind of step only: a field's name is remote data (SEC-091).
impl fmt::Debug for PlaceStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Entry(index) => write!(f, "Entry({index})"),
            Self::Field(_) => f.write_str("Field"),
            Self::Element(index) => write!(f, "Element({index})"),
        }
    }
}

/// The rule a value's JSON breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WireRule {
    /// The value is not a JSON object.
    NotAnObject,
    /// The value object has no member.
    NoMember,
    /// The value object has more than one member.
    TwoMembers,
    /// The value object's member is not one KC-035 names.
    UnknownMember,
    /// `nullValue` is neither `"NULL_VALUE"` nor `null`.
    Null,
    /// `booleanValue` is not `true` or `false`.
    Boolean,
    /// `integerValue` is not a 64-bit integer in decimal.
    Integer,
    /// `doubleValue` is not a finite number or one of the three strings.
    Double,
    /// `timestampValue` is not RFC 3339 within the range of KC-483.
    Timestamp,
    /// `stringValue` is not a string.
    String,
    /// `bytesValue` is not base64.
    Bytes,
    /// `referenceValue` is not the full name of a document.
    Reference,
    /// `geoPointValue` is not an object of `latitude` and `longitude`.
    GeoPoint,
    /// `arrayValue` is not an object whose only member is the array `values`.
    Array,
    /// `mapValue` is not an object whose only member is the object `fields`.
    Map,
    /// A document's `fields` is not an object.
    Fields,
    /// A document's `name` is not the full name of a document of the database asked.
    Name,
    /// A document's `createTime` or `updateTime` is not RFC 3339.
    DocumentTime,
    /// The value is nested deeper than [`MAX_VALUE_DEPTH`] levels of arrays and maps.
    TooDeep,
}

impl WireRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::NotAnObject => text!("value_not_an_object"),
            Self::NoMember => text!("value_no_member"),
            Self::TwoMembers => text!("value_two_members"),
            Self::UnknownMember => text!("value_unknown_member"),
            Self::Null => text!("null_value_invalid"),
            Self::Boolean => text!("boolean_value_invalid"),
            Self::Integer => text!("integer_value_invalid"),
            Self::Double => text!("double_value_invalid"),
            Self::Timestamp => text!("timestamp_value_invalid"),
            Self::String => text!("string_value_invalid"),
            Self::Bytes => text!("bytes_value_invalid"),
            Self::Reference => text!("reference_value_invalid"),
            Self::GeoPoint => text!("geopoint_value_invalid"),
            Self::Array => text!("array_value_invalid"),
            Self::Map => text!("map_value_invalid"),
            Self::Fields => text!("fields_invalid"),
            Self::Name => text!("document_name_invalid"),
            Self::DocumentTime => text!("document_time_invalid"),
            Self::TooDeep => text!("value_too_deep"),
        }
    }
}

/// A value's JSON that was refused: the rule, and where, from the document's fields down.
#[derive(Clone, PartialEq, Eq)]
pub struct WireError {
    /// The rule broken.
    pub rule: WireRule,
    /// Where: remote data, kept apart from any error's facts.
    pub place: Vec<PlaceStep>,
}

impl fmt::Debug for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireError")
            .field("rule", &self.rule)
            .field("place", &self.place)
            .finish()
    }
}

/// The string KC-483 gives the one null value.
const NULL_VALUE: &str = "NULL_VALUE";

/// The `__type__` of a vector's map (KC-035a, KC-531).
const VECTOR_TYPE: &str = "__vector__";

// ----- writing ---------------------------------------------------------------------------------

/// `value` as REST JSON.
#[must_use]
pub fn write_value(value: &Value) -> json::Value {
    let (name, inner) = match value {
        Value::Null => ("nullValue", json::Value::String(NULL_VALUE.to_owned())),
        Value::Boolean(flag) => ("booleanValue", json::Value::Bool(*flag)),
        Value::Integer(integer) => ("integerValue", json::Value::String(integer.to_string())),
        Value::Double(double) => ("doubleValue", write_double(*double)),
        Value::Timestamp(time) => ("timestampValue", write_timestamp(*time)),
        Value::String(text) => ("stringValue", json::Value::String(text.clone())),
        Value::Bytes(bytes) => ("bytesValue", json::Value::String(base64::encode(bytes))),
        Value::Reference(reference) => (
            "referenceValue",
            json::Value::String(reference_name(reference)),
        ),
        Value::GeoPoint(point) => (
            "geoPointValue",
            json::Value::Object(vec![
                ("latitude".to_owned(), write_double(point.latitude)),
                ("longitude".to_owned(), write_double(point.longitude)),
            ]),
        ),
        Value::Array(items) => ("arrayValue", array(items.iter().map(write_value).collect())),
        Value::Map(map) => (
            "mapValue",
            json::Value::Object(vec![("fields".to_owned(), write_fields(map))]),
        ),
        Value::Vector(values) => {
            let elements = values
                .iter()
                .map(|value| member("doubleValue", write_double(*value)))
                .collect();
            let fields = json::Value::Object(vec![
                (
                    "__type__".to_owned(),
                    member("stringValue", json::Value::String(VECTOR_TYPE.to_owned())),
                ),
                ("value".to_owned(), member("arrayValue", array(elements))),
            ]);
            (
                "mapValue",
                json::Value::Object(vec![("fields".to_owned(), fields)]),
            )
        }
    };
    member(name, inner)
}

/// The fields of a document or a map, as the REST object of name to value, in the map's order.
#[must_use]
pub fn write_fields(map: &Map) -> json::Value {
    json::Value::Object(
        map.iter()
            .map(|(name, value)| (name.clone(), write_value(value)))
            .collect(),
    )
}

/// The full name of a reference's document, unencoded (FS-306).
#[must_use]
pub fn reference_name(reference: &Reference) -> String {
    reference.database.resource_name(&reference.path.to_any())
}

/// A double: the shortest number that reads back to it, `-0` for −0.0, and the three strings.
#[must_use]
pub fn write_double(value: f64) -> json::Value {
    if value.is_nan() {
        return json::Value::String("NaN".to_owned());
    }
    if value.is_infinite() {
        let name = if value.is_sign_positive() {
            "Infinity"
        } else {
            "-Infinity"
        };
        return json::Value::String(name.to_owned());
    }
    if value == 0.0
        && value.is_sign_negative()
        && let Some(negative_zero) = Number::parse("-0")
    {
        return json::Value::Number(negative_zero);
    }
    Number::from_f64(value).map_or_else(
        || json::Value::String("NaN".to_owned()),
        json::Value::Number,
    )
}

/// A timestamp in UTC with six fraction digits.
#[must_use]
pub fn write_timestamp(time: Timestamp) -> json::Value {
    json::Value::String(time.format_rfc3339())
}

fn member(name: &str, value: json::Value) -> json::Value {
    json::Value::Object(vec![(name.to_owned(), value)])
}

fn array(values: Vec<json::Value>) -> json::Value {
    json::Value::Object(vec![("values".to_owned(), json::Value::Array(values))])
}

// ----- reading ---------------------------------------------------------------------------------

/// Where a reading stands: the steps from the fields down.
struct Reader {
    place: Vec<PlaceStep>,
}

impl Reader {
    fn fail<T>(&self, rule: WireRule) -> Result<T, WireError> {
        Err(WireError {
            rule,
            place: self.place.clone(),
        })
    }

    /// The value `json`, inside `outer` levels of arrays and maps.
    fn value(&mut self, json: &json::Value, outer: usize) -> Result<Value, WireError> {
        let Some(members) = json.as_object() else {
            return self.fail(WireRule::NotAnObject);
        };
        let (name, inner) = match members {
            [] => return self.fail(WireRule::NoMember),
            [(name, inner)] => (name.as_str(), inner),
            _ => return self.fail(WireRule::TwoMembers),
        };
        match name {
            "nullValue" => match inner {
                json::Value::Null => Ok(Value::Null),
                json::Value::String(text) if text == NULL_VALUE => Ok(Value::Null),
                _ => self.fail(WireRule::Null),
            },
            "booleanValue" => inner.as_bool().map_or_else(
                || self.fail(WireRule::Boolean),
                |flag| Ok(Value::Boolean(flag)),
            ),
            "integerValue" => read_integer(inner).map_or_else(
                || self.fail(WireRule::Integer),
                |value| Ok(Value::Integer(value)),
            ),
            "doubleValue" => read_double(inner).map_or_else(
                || self.fail(WireRule::Double),
                |value| Ok(Value::Double(value)),
            ),
            "timestampValue" => read_timestamp(inner).map_or_else(
                || self.fail(WireRule::Timestamp),
                |time| Ok(Value::Timestamp(time)),
            ),
            "stringValue" => inner.as_str().map_or_else(
                || self.fail(WireRule::String),
                |text| Ok(Value::String(text.to_owned())),
            ),
            "bytesValue" => inner
                .as_str()
                .and_then(base64::decode_standard_or_url_safe)
                .map_or_else(
                    || self.fail(WireRule::Bytes),
                    |bytes| Ok(Value::Bytes(bytes)),
                ),
            "referenceValue" => inner
                .as_str()
                .and_then(DatabaseName::split_document_name)
                .map_or_else(
                    || self.fail(WireRule::Reference),
                    |(database, path)| Ok(Value::Reference(Reference { database, path })),
                ),
            "geoPointValue" => read_geopoint(inner).map_or_else(
                || self.fail(WireRule::GeoPoint),
                |point| Ok(Value::GeoPoint(point)),
            ),
            "arrayValue" => self.array(inner, outer.saturating_add(1)),
            "mapValue" => self.map(inner, outer.saturating_add(1)),
            _ => self.fail(WireRule::UnknownMember),
        }
    }

    /// An array that is the `level`th level of arrays and maps.
    fn array(&mut self, inner: &json::Value, level: usize) -> Result<Value, WireError> {
        if level > MAX_VALUE_DEPTH {
            return self.fail(WireRule::TooDeep);
        }
        let Some(items) = only_member(inner, "values") else {
            return self.fail(WireRule::Array);
        };
        let items = match items {
            None => &[][..],
            Some(json::Value::Array(items)) => items.as_slice(),
            Some(_) => return self.fail(WireRule::Array),
        };
        let mut values = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            self.place.push(PlaceStep::Element(index));
            values.push(self.value(item, level)?);
            self.place.pop();
        }
        Ok(Value::Array(values))
    }

    /// A map that is the `level`th level of arrays and maps.
    fn map(&mut self, inner: &json::Value, level: usize) -> Result<Value, WireError> {
        if level > MAX_VALUE_DEPTH {
            return self.fail(WireRule::TooDeep);
        }
        let Some(fields) = only_member(inner, "fields") else {
            return self.fail(WireRule::Map);
        };
        let map = match fields {
            None => Map::new(),
            Some(fields @ json::Value::Object(_)) => self.fields(fields, level, WireRule::Map)?,
            Some(_) => return self.fail(WireRule::Map),
        };
        Ok(as_vector(&map).map_or(Value::Map(map), Value::Vector))
    }

    /// The object of name to value `json`, a map that is the `level`th level: its values are
    /// inside `level` levels.
    fn fields(
        &mut self,
        json: &json::Value,
        level: usize,
        rule: WireRule,
    ) -> Result<Map, WireError> {
        let Some(members) = json.as_object() else {
            return self.fail(rule);
        };
        let mut map = Map::new();
        for (name, value) in members {
            self.place.push(PlaceStep::Field(name.clone()));
            let value = self.value(value, level)?;
            self.place.pop();
            map.insert(name.clone(), value);
        }
        Ok(map)
    }
}

/// The value of `json`'s one member `name`: `Some(None)` for an empty object (the member
/// omitted, as ProtoJSON omits an empty list), `None` when `json` is not an object or has any
/// other member.
fn only_member<'a>(json: &'a json::Value, name: &str) -> Option<Option<&'a json::Value>> {
    match json.as_object()? {
        [] => Some(None),
        [(member, value)] if member == name => Some(Some(value)),
        _ => None,
    }
}

/// The vector a map stands for (KC-035a, KC-531): exactly `__type__` holding the string
/// `__vector__` and `value` holding an array of doubles. Any other map is a map, which a reserved
/// name makes read-only (FS-094).
fn as_vector(map: &Map) -> Option<Vec<f64>> {
    if map.len() != 2 {
        return None;
    }
    match (map.get("__type__")?, map.get("value")?) {
        (Value::String(kind), Value::Array(items)) if kind == VECTOR_TYPE => items
            .iter()
            .map(|item| match item {
                Value::Double(value) => Some(*value),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// A decimal string of a signed 64-bit integer (an optional `-` and digits, no `+`, no space),
/// or a JSON number token without fraction or exponent.
fn read_integer(json: &json::Value) -> Option<i64> {
    match json {
        json::Value::String(text) => {
            let digits = text.strip_prefix('-').unwrap_or(text);
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            text.parse().ok()
        }
        json::Value::Number(number) => number.as_i64(),
        _ => None,
    }
}

/// A finite JSON number, or one of `"NaN"`, `"Infinity"`, `"-Infinity"`.
#[must_use]
pub fn read_double(json: &json::Value) -> Option<f64> {
    match json {
        json::Value::Number(number) => number.as_f64(),
        json::Value::String(text) => match text.as_str() {
            "NaN" => Some(f64::NAN),
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            _ => None,
        },
        _ => None,
    }
}

/// An RFC 3339 time of zero to nine fraction digits, truncated to the microsecond (KC-483).
#[must_use]
pub fn read_timestamp(json: &json::Value) -> Option<Timestamp> {
    json.as_str()
        .and_then(|text| Timestamp::parse_rfc3339(text).ok())
}

/// `{"latitude", "longitude"}`, either absent when it is zero.
fn read_geopoint(json: &json::Value) -> Option<GeoPoint> {
    let members = json.as_object()?;
    let mut point = GeoPoint {
        latitude: 0.0,
        longitude: 0.0,
    };
    for (name, value) in members {
        let value = read_double(value)?;
        match name.as_str() {
            "latitude" => point.latitude = value,
            "longitude" => point.longitude = value,
            _ => return None,
        }
    }
    Some(point)
}

/// The value of `json`, a value's REST JSON.
///
/// # Errors
///
/// [`WireError`]: the rule broken and where.
pub fn read_value(json: &json::Value) -> Result<Value, WireError> {
    Reader { place: Vec::new() }.value(json, 0)
}

/// The fields of `json`, an object of name to value: a document's `fields`, or a map's, which
/// is the first level of arrays and maps.
///
/// # Errors
///
/// [`WireError`]: the rule broken and where.
pub fn read_fields(json: &json::Value) -> Result<Map, WireError> {
    Reader { place: Vec::new() }.fields(json, 1, WireRule::Fields)
}

/// A document's REST JSON: `name`, `fields` (absent when empty), `createTime`, `updateTime`. The
/// name must be a document of `database`. Any other member is passed over (SEC-061).
///
/// # Errors
///
/// [`WireError`]: the rule broken and where.
pub fn read_document(json: &json::Value, database: &DatabaseName) -> Result<Document, WireError> {
    let mut reader = Reader { place: Vec::new() };
    let Some(members) = json.as_object() else {
        return reader.fail(WireRule::NotAnObject);
    };
    let mut path = None;
    let mut fields = Map::new();
    let mut create_time = None;
    let mut update_time = None;
    for (name, value) in members {
        match name.as_str() {
            "name" => {
                path = Some(document_path(value, database).ok_or(WireError {
                    rule: WireRule::Name,
                    place: Vec::new(),
                })?)
            }
            "fields" => fields = reader.fields(value, 1, WireRule::Fields)?,
            "createTime" => {
                create_time = Some(read_timestamp(value).ok_or(WireError {
                    rule: WireRule::DocumentTime,
                    place: Vec::new(),
                })?);
            }
            "updateTime" => {
                update_time = Some(read_timestamp(value).ok_or(WireError {
                    rule: WireRule::DocumentTime,
                    place: Vec::new(),
                })?);
            }
            // A member Google adds to a document later is passed over; a value stays strict
            // (SEC-061).
            _ => {}
        }
    }
    let Some(path) = path else {
        return reader.fail(WireRule::Name);
    };
    Ok(Document {
        path,
        fields,
        create_time,
        update_time,
    })
}

/// The path of a document's full name in `json`, when it names a document of `database`.
#[must_use]
pub fn document_path(json: &json::Value, database: &DatabaseName) -> Option<DocumentPath> {
    let (named, path) = DatabaseName::split_document_name(json.as_str()?)?;
    (named == *database).then_some(path)
}
