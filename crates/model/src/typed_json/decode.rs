//! Typed JSON to Firestore values, with the reader rule of JOB-040.

use std::fmt;

use crate::error::{Category, Error, ErrorCode};
use crate::firestore::{
    DatabaseName, Document, DocumentPath, GeoPoint, MAX_VALUE_DEPTH, Map, Reference, Timestamp,
    TimestampError, Value,
};
use crate::json::{self, Number};
use crate::literal::StaticText;

use super::base64;

/// The code of Typed JSON that does not decode.
const INVALID: ErrorCode = crate::error_code!("typed_json.invalid");

/// The code of Typed JSON nested too deep.
const TOO_DEEP: ErrorCode = crate::error_code!("typed_json.too_deep");

/// One step of a place in a JSON document: a member of an object, or an item of an array.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Step {
    /// The member of this name.
    Member(String),
    /// The item at this index, from 0.
    Index(usize),
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Member(_) => f.write_str("Member"),
            Self::Index(index) => write!(f, "Index({index})"),
        }
    }
}

/// The rule a Typed JSON text breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecodeRule {
    /// A bare number without fraction or exponent, or a `$int`, outside the 64-bit range.
    IntegerOutOfRange,
    /// `$int` that is not a string of decimal digits with an optional minus sign.
    IntInvalid,
    /// `$double` that is not a number or one of `"NaN"`, `"Infinity"`, `"-Infinity"`, `"-0"`.
    DoubleInvalid,
    /// A number too large for any finite double (`1e400`).
    DoubleOutOfRange,
    /// `$timestamp` that is not RFC 3339 text in UTC (`Z`).
    TimestampInvalid,
    /// `$timestamp` outside 0001-01-01T00:00:00Z to 9999-12-31T23:59:59.999999Z.
    TimestampOutOfRange,
    /// `$geopoint` that is not an object of exactly `latitude` and `longitude`.
    GeoPointInvalid,
    /// `$reference` that is not a document path, or an object of exactly a database's full name
    /// (`database`) and a document path (`path`).
    ReferenceInvalid,
    /// `$bytes` that is not standard base64 with padding.
    BytesInvalid,
    /// `$vector` that is not an array of doubles.
    VectorInvalid,
    /// `$map` that is not an object.
    MapInvalid,
    /// An object of one member whose name begins with `$` but is no marker.
    UnknownMarker,
    /// An object with a name beginning with `$` among other members, which a map with such a
    /// name must not be without `$map`.
    MarkerAmongMembers,
    /// An envelope that is not an object of `path`, `data` and optionally `createTime` and
    /// `updateTime`.
    EnvelopeInvalid,
    /// An envelope's `path` that is not a document path.
    PathInvalid,
    /// An envelope's `data` that is not a map.
    DataInvalid,
    /// An envelope's `createTime` or `updateTime` that is not a timestamp.
    TimeInvalid,
    /// A file that is not an object, or a header member of the wrong type.
    HeaderInvalid,
    /// A header whose `firecraft` is not `"export"`.
    NotExport,
    /// A header whose `service` is not `"firestore"`.
    ServiceUnknown,
    /// A header whose `formatVersion` is not a whole number of at least 1.
    VersionInvalid,
    /// A file's `documents` that is not an array.
    DocumentsInvalid,
    /// Arrays and maps nested deeper than [`MAX_VALUE_DEPTH`] levels, at the first container
    /// beyond them: `typed_json.too_deep`.
    TooDeep,
}

impl DecodeRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::IntegerOutOfRange => crate::text!("integer_out_of_range"),
            Self::IntInvalid => crate::text!("int_invalid"),
            Self::DoubleInvalid => crate::text!("double_invalid"),
            Self::DoubleOutOfRange => crate::text!("double_out_of_range"),
            Self::TimestampInvalid => crate::text!("timestamp_invalid"),
            Self::TimestampOutOfRange => crate::text!("timestamp_out_of_range"),
            Self::GeoPointInvalid => crate::text!("geopoint_invalid"),
            Self::ReferenceInvalid => crate::text!("reference_invalid"),
            Self::BytesInvalid => crate::text!("bytes_invalid"),
            Self::VectorInvalid => crate::text!("vector_invalid"),
            Self::MapInvalid => crate::text!("map_invalid"),
            Self::UnknownMarker => crate::text!("unknown_marker"),
            Self::MarkerAmongMembers => crate::text!("marker_among_members"),
            Self::EnvelopeInvalid => crate::text!("envelope_invalid"),
            Self::PathInvalid => crate::text!("path_invalid"),
            Self::DataInvalid => crate::text!("data_invalid"),
            Self::TimeInvalid => crate::text!("time_invalid"),
            Self::HeaderInvalid => crate::text!("header_invalid"),
            Self::NotExport => crate::text!("not_export"),
            Self::ServiceUnknown => crate::text!("service_unknown"),
            Self::VersionInvalid => crate::text!("version_invalid"),
            Self::DocumentsInvalid => crate::text!("documents_invalid"),
            Self::TooDeep => crate::text!("value_too_deep"),
        }
    }
}

/// Why Typed JSON did not decode: the rule, and the place in the JSON.
///
/// The place is made of member names, which are the document's data: it is for the screen,
/// which shows it as text from outside ([`OutsideText`](crate::OutsideText)); the `Debug` form
/// and [`DecodeError::to_error`] keep only the rule and the depth (SEC-091).
#[derive(Clone, PartialEq, Eq)]
pub struct DecodeError {
    rule: DecodeRule,
    /// The steps, innermost first, as the error travels out of the decoder.
    reversed: Vec<Step>,
}

impl fmt::Debug for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodeError")
            .field("rule", &self.rule)
            .field("depth", &self.reversed.len())
            .finish()
    }
}

impl DecodeError {
    pub(super) const fn new(rule: DecodeRule) -> Self {
        Self {
            rule,
            reversed: Vec::new(),
        }
    }

    pub(super) fn within(mut self, step: Step) -> Self {
        self.reversed.push(step);
        self
    }

    /// The rule broken.
    #[must_use]
    pub const fn rule(&self) -> DecodeRule {
        self.rule
    }

    /// The place, outermost step first.
    #[must_use]
    pub fn path(&self) -> Vec<Step> {
        self.reversed.iter().rev().cloned().collect()
    }

    /// `InvalidInput` with `typed_json.invalid`, or `typed_json.too_deep` for
    /// [`DecodeRule::TooDeep`] (which also has the fact `limit`, [`MAX_VALUE_DEPTH`]), and the
    /// facts `rule` and `depth` (the number of steps to the place).
    #[must_use]
    pub fn to_error(&self) -> Error {
        let error = if self.rule == DecodeRule::TooDeep {
            Error::new(Category::InvalidInput, TOO_DEEP)
                .with_fact(crate::text!("limit"), MAX_VALUE_DEPTH)
        } else {
            Error::new(Category::InvalidInput, INVALID)
        };
        error
            .with_fact(crate::text!("rule"), self.rule.name())
            .with_fact(crate::text!("depth"), self.reversed.len())
    }
}

/// The place as JSONPath text, `$`, `.name` or `["name"]` for a member and `[0]` for an item,
/// for the screen (see [`DecodeError`]).
#[must_use]
pub fn format_json_path(steps: &[Step]) -> String {
    let mut out = String::from("$");
    for step in steps {
        match step {
            Step::Member(name) => {
                let plain = name
                    .bytes()
                    .next()
                    .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
                if plain {
                    out.push('.');
                    out.push_str(name);
                } else {
                    out.push('[');
                    json::write_string(name, &mut out);
                    out.push(']');
                }
            }
            Step::Index(index) => {
                out.push('[');
                out.push_str(&index.to_string());
                out.push(']');
            }
        }
    }
    out
}

pub(super) type Decoded<T> = Result<T, DecodeError>;

pub(super) fn fail<T>(rule: DecodeRule) -> Decoded<T> {
    Err(DecodeError::new(rule))
}

pub(super) fn member(name: &str) -> Step {
    Step::Member(name.to_owned())
}

/// A number by JOB-040's reader rule: a double when its token has a fraction or an exponent,
/// an integer otherwise.
fn bare_number(number: &Number) -> Decoded<Value> {
    if number.has_fraction_or_exponent() {
        number
            .as_f64()
            .map(Value::Double)
            .ok_or_else(|| DecodeError::new(DecodeRule::DoubleOutOfRange))
    } else {
        number
            .as_i64()
            .map(Value::Integer)
            .ok_or_else(|| DecodeError::new(DecodeRule::IntegerOutOfRange))
    }
}

/// The content of `$double`: any number, read as a double, or one of the four names.
fn double_content(content: &json::Value) -> Decoded<f64> {
    match content {
        json::Value::Number(number) => number
            .as_f64()
            .ok_or_else(|| DecodeError::new(DecodeRule::DoubleOutOfRange)),
        json::Value::String(name) => match name.as_str() {
            // Every NaN is read as the one NaN FireCraft writes (JOB-040).
            "NaN" => Ok(f64::NAN),
            "Infinity" => Ok(f64::INFINITY),
            "-Infinity" => Ok(f64::NEG_INFINITY),
            "-0" => Ok(-0.0),
            _ => fail(DecodeRule::DoubleInvalid),
        },
        _ => fail(DecodeRule::DoubleInvalid),
    }
}

/// A coordinate of `$geopoint` or an element of `$vector`: a number, or `{"$double": …}`.
fn coordinate(value: &json::Value, rule: DecodeRule) -> Decoded<f64> {
    match value {
        json::Value::Number(number) => number
            .as_f64()
            .ok_or_else(|| DecodeError::new(DecodeRule::DoubleOutOfRange)),
        json::Value::Object(members) => match members.as_slice() {
            [(name, content)] if name == "$double" => {
                double_content(content).map_err(|error| error.within(member("$double")))
            }
            _ => fail(rule),
        },
        _ => fail(rule),
    }
}

fn int_content(content: &json::Value) -> Decoded<i64> {
    let digits = content
        .as_str()
        .and_then(Number::parse)
        .filter(|number| !number.has_fraction_or_exponent())
        .ok_or_else(|| DecodeError::new(DecodeRule::IntInvalid))?;
    digits
        .as_i64()
        .ok_or_else(|| DecodeError::new(DecodeRule::IntegerOutOfRange))
}

fn timestamp_text(text: &str) -> Decoded<Timestamp> {
    if !Timestamp::is_utc_rfc3339(text) {
        return fail(DecodeRule::TimestampInvalid);
    }
    Timestamp::parse_rfc3339(text).map_err(|error| match error {
        TimestampError::Malformed => DecodeError::new(DecodeRule::TimestampInvalid),
        TimestampError::OutOfRange => DecodeError::new(DecodeRule::TimestampOutOfRange),
    })
}

/// The members of an object, each name exactly once among `names`, in that order; `None` when
/// another member is present or a required one (`required` of them, the first) is missing.
fn exactly<'a, const N: usize>(
    members: &'a [(String, json::Value)],
    names: [&str; N],
    required: usize,
) -> Option<[Option<&'a json::Value>; N]> {
    if members
        .iter()
        .any(|(name, _)| !names.contains(&name.as_str()))
    {
        return None;
    }
    let found = names.map(|wanted| {
        members
            .iter()
            .find(|(name, _)| name == wanted)
            .map(|(_, value)| value)
    });
    found
        .iter()
        .take(required)
        .all(Option::is_some)
        .then_some(found)
}

fn geopoint(content: &json::Value) -> Decoded<GeoPoint> {
    let members = content
        .as_object()
        .ok_or_else(|| DecodeError::new(DecodeRule::GeoPointInvalid))?;
    let [Some(latitude), Some(longitude)] = exactly(members, ["latitude", "longitude"], 2)
        .ok_or_else(|| DecodeError::new(DecodeRule::GeoPointInvalid))?
    else {
        return fail(DecodeRule::GeoPointInvalid);
    };
    Ok(GeoPoint {
        latitude: coordinate(latitude, DecodeRule::GeoPointInvalid)
            .map_err(|error| error.within(member("latitude")))?,
        longitude: coordinate(longitude, DecodeRule::GeoPointInvalid)
            .map_err(|error| error.within(member("longitude")))?,
    })
}

fn reference(content: &json::Value, this: &DatabaseName) -> Decoded<Reference> {
    let invalid = || DecodeError::new(DecodeRule::ReferenceInvalid);
    match content {
        json::Value::String(path) => Ok(Reference {
            database: this.clone(),
            path: DocumentPath::from_text(path).ok_or_else(invalid)?,
        }),
        json::Value::Object(members) => {
            let [Some(database), Some(path)] =
                exactly(members, ["database", "path"], 2).ok_or_else(invalid)?
            else {
                return Err(invalid());
            };
            Ok(Reference {
                database: database
                    .as_str()
                    .and_then(DatabaseName::parse)
                    .ok_or_else(invalid)?,
                path: path
                    .as_str()
                    .and_then(DocumentPath::from_text)
                    .ok_or_else(invalid)?,
            })
        }
        _ => Err(invalid()),
    }
}

fn marked(name: &str, content: &json::Value, this: &DatabaseName, depth: usize) -> Decoded<Value> {
    match name {
        "$int" => int_content(content).map(Value::Integer),
        "$double" => double_content(content).map(Value::Double),
        "$timestamp" => content
            .as_str()
            .ok_or_else(|| DecodeError::new(DecodeRule::TimestampInvalid))
            .and_then(timestamp_text)
            .map(Value::Timestamp),
        "$geopoint" => geopoint(content).map(Value::GeoPoint),
        "$reference" => reference(content, this).map(Value::Reference),
        "$bytes" => content
            .as_str()
            .and_then(base64::decode)
            .map(Value::Bytes)
            .ok_or_else(|| DecodeError::new(DecodeRule::BytesInvalid)),
        "$vector" => content
            .as_array()
            .ok_or_else(|| DecodeError::new(DecodeRule::VectorInvalid))
            .and_then(|items| {
                items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| {
                        coordinate(item, DecodeRule::VectorInvalid)
                            .map_err(|error| error.within(Step::Index(index)))
                    })
                    .collect::<Decoded<Vec<f64>>>()
            })
            .map(Value::Vector),
        "$map" => content
            .as_object()
            .ok_or_else(|| DecodeError::new(DecodeRule::MapInvalid))
            .and_then(|members| members_to_map(members, this, depth))
            .map(Value::Map),
        _ => fail(DecodeRule::UnknownMarker),
    }
    .map_err(|error| error.within(member(name)))
}

/// The members of a map at `depth` levels (the map's own level counted).
fn members_to_map(
    members: &[(String, json::Value)],
    this: &DatabaseName,
    depth: usize,
) -> Decoded<Map> {
    if depth > MAX_VALUE_DEPTH {
        return fail(DecodeRule::TooDeep);
    }
    // A loop rather than an iterator's adapters: each level of the recursion then takes one
    // frame of the stack instead of several.
    let mut map = Map::new();
    for (name, value) in members {
        match decode_at(value, this, depth) {
            Ok(value) => {
                map.insert(name.clone(), value);
            }
            Err(error) => return Err(error.within(member(name))),
        }
    }
    Ok(map)
}

/// The items of an array at `depth` levels (the array's own level counted).
fn items_to_array(items: &[json::Value], this: &DatabaseName, depth: usize) -> Decoded<Value> {
    if depth > MAX_VALUE_DEPTH {
        return fail(DecodeRule::TooDeep);
    }
    let mut array = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        match decode_at(item, this, depth) {
            Ok(value) => array.push(value),
            Err(error) => return Err(error.within(Step::Index(index))),
        }
    }
    Ok(Value::Array(array))
}

/// Decodes Typed JSON into a value, references without a database being in `this` one.
///
/// A bare number with a fraction or an exponent is a double and any other an integer
/// (JOB-040); an object of one member whose name begins with `$` is that marker; an object with
/// such a name among others is refused, since a map with one is written `{"$map": …}`.
///
/// A value nested deeper than [`MAX_VALUE_DEPTH`] levels of arrays and maps is refused at the
/// first container beyond them, before it is built ([`DecodeRule::TooDeep`]).
///
/// # Errors
///
/// [`DecodeError`]: the rule and where.
pub fn decode(json: &json::Value, this: &DatabaseName) -> Result<Value, DecodeError> {
    decode_at(json, this, 0)
}

/// Decodes a value inside `outer` levels of arrays and maps.
pub(super) fn decode_at(json: &json::Value, this: &DatabaseName, outer: usize) -> Decoded<Value> {
    let depth = outer.saturating_add(1);
    match json {
        json::Value::Null => Ok(Value::Null),
        json::Value::Bool(flag) => Ok(Value::Boolean(*flag)),
        json::Value::Number(number) => bare_number(number),
        json::Value::String(text) => Ok(Value::String(text.clone())),
        json::Value::Array(items) => items_to_array(items, this, depth),
        json::Value::Object(members) => match members.as_slice() {
            [(name, content)] if name.starts_with('$') => marked(name, content, this, depth),
            _ if members.iter().any(|(name, _)| name.starts_with('$')) => {
                fail(DecodeRule::MarkerAmongMembers)
            }
            _ => members_to_map(members, this, depth).map(Value::Map),
        },
    }
}

fn envelope_time(value: Option<&json::Value>, name: &str) -> Decoded<Option<Timestamp>> {
    value
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| DecodeError::new(DecodeRule::TimeInvalid))
                .and_then(|text| {
                    timestamp_text(text).map_err(|_| DecodeError::new(DecodeRule::TimeInvalid))
                })
                .map_err(|error| error.within(member(name)))
        })
        .transpose()
}

/// Decodes a document's envelope: `path` (relative to its database, checked for its structure
/// only, since a document read may have any ID), `data` (a map), and optionally `createTime`
/// and `updateTime`. Typed JSON copied without a header is read so, as the current version
/// (JOB-041). The fields are a map, the first of the [`MAX_VALUE_DEPTH`] levels.
///
/// # Errors
///
/// [`DecodeError`]: the rule and where.
pub fn decode_document(json: &json::Value, this: &DatabaseName) -> Result<Document, DecodeError> {
    let members = json
        .as_object()
        .ok_or_else(|| DecodeError::new(DecodeRule::EnvelopeInvalid))?;
    let [Some(path), Some(data), create_time, update_time] =
        exactly(members, ["path", "data", "createTime", "updateTime"], 2)
            .ok_or_else(|| DecodeError::new(DecodeRule::EnvelopeInvalid))?
    else {
        return fail(DecodeRule::EnvelopeInvalid);
    };
    let path = path
        .as_str()
        .and_then(DocumentPath::from_text)
        .ok_or_else(|| DecodeError::new(DecodeRule::PathInvalid).within(member("path")))?;
    let fields = match decode(data, this).map_err(|error| error.within(member("data")))? {
        Value::Map(fields) => fields,
        _ => return Err(DecodeError::new(DecodeRule::DataInvalid).within(member("data"))),
    };
    Ok(Document {
        path,
        fields,
        create_time: envelope_time(create_time, "createTime")?,
        update_time: envelope_time(update_time, "updateTime")?,
    })
}

/// A header time (`exportedAt`, `readTime`).
pub(super) fn header_time(value: &json::Value, name: &str) -> Decoded<Timestamp> {
    value
        .as_str()
        .ok_or_else(|| DecodeError::new(DecodeRule::HeaderInvalid))
        .and_then(|text| {
            timestamp_text(text).map_err(|_| DecodeError::new(DecodeRule::HeaderInvalid))
        })
        .map_err(|error| error.within(member(name)))
}
