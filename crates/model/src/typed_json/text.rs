//! The text each typed editor reads back (FS-085): one pair of functions per type, `format_…`
//! and `parse_…`, such that `parse(format(v))` is `v` for every value of the type. The editors
//! and the conversions of a field's type (FS-085) call them.

use crate::error::{Category, Error};
use crate::firestore::{
    DatabaseName, DocumentPath, GeoPoint, Kind, RangeRule, Reference, Timestamp, TimestampError,
    check_database_id, out_of_range,
};
use crate::json::Number;

use super::base64;

/// Why a text is not a value of the type asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextError {
    /// The text does not parse as this type.
    Malformed(Kind),
    /// The text parses, but its value is outside the type's range (FS-081).
    OutOfRange(RangeRule),
}

impl TextError {
    /// `InvalidInput`: `firestore.value_text_invalid` with the fact `type` for text that does
    /// not parse, `firestore.value_out_of_range` naming the range for a value outside it.
    #[must_use]
    pub fn to_error(self) -> Error {
        match self {
            Self::Malformed(kind) => Error::new(
                Category::InvalidInput,
                crate::error_code!("firestore.value_text_invalid"),
            )
            .with_fact(crate::text!("type"), kind.name()),
            Self::OutOfRange(rule) => out_of_range(rule),
        }
    }
}

/// `true` or `false`.
#[must_use]
pub fn format_boolean(value: bool) -> String {
    String::from(if value { "true" } else { "false" })
}

/// Reads `true` or `false`, exactly.
///
/// # Errors
///
/// [`TextError::Malformed`] for any other text.
pub fn parse_boolean(text: &str) -> Result<bool, TextError> {
    match text {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(TextError::Malformed(Kind::Boolean)),
    }
}

/// The integer in decimal.
#[must_use]
pub fn format_integer(value: i64) -> String {
    value.to_string()
}

/// Reads an integer in decimal: an optional `-` and one or more digits, nothing else.
///
/// # Errors
///
/// [`TextError::Malformed`] for other text, [`TextError::OutOfRange`] with
/// [`RangeRule::Integer`] beyond −2⁶³ to 2⁶³−1.
pub fn parse_integer(text: &str) -> Result<i64, TextError> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(TextError::Malformed(Kind::Integer));
    }
    text.parse()
        .map_err(|_| TextError::OutOfRange(RangeRule::Integer))
}

/// The shortest text that reads back to the same double, with no mark: ECMAScript's form
/// (`0.1`, `42`, `1e+21`, `5e-324`), `-0` for −0.0, and `NaN`, `Infinity` and `-Infinity`.
#[must_use]
pub fn format_double(value: f64) -> String {
    if value.is_nan() {
        String::from("NaN")
    } else if value == 0.0 && value.is_sign_negative() {
        String::from("-0")
    } else {
        Number::from_f64(value).map_or_else(
            || String::from(if value > 0.0 { "Infinity" } else { "-Infinity" }),
            |number| number.as_text().to_owned(),
        )
    }
}

/// Reads a double: a JSON number (`42` is the double 42.0, FS-082), or `NaN`, `Infinity` or
/// `-Infinity`.
///
/// # Errors
///
/// [`TextError::Malformed`] for other text and for a number too large for any finite double.
pub fn parse_double(text: &str) -> Result<f64, TextError> {
    match text {
        "NaN" => Ok(f64::NAN),
        "Infinity" => Ok(f64::INFINITY),
        "-Infinity" => Ok(f64::NEG_INFINITY),
        _ => Number::parse(text)
            .and_then(|number| number.as_f64())
            .ok_or(TextError::Malformed(Kind::Double)),
    }
}

/// RFC 3339 in UTC with six fraction digits.
#[must_use]
pub fn format_timestamp(value: Timestamp) -> String {
    value.format_rfc3339()
}

/// Reads RFC 3339 text in any time zone (`Z` or `±HH:MM`), with up to six fraction digits that
/// matter: a seventh to ninth digit must be zero, so that the text names the time exactly.
///
/// # Errors
///
/// [`TextError::Malformed`], or [`TextError::OutOfRange`] with [`RangeRule::Timestamp`].
pub fn parse_timestamp(text: &str) -> Result<Timestamp, TextError> {
    if !Timestamp::is_exact_rfc3339(text) {
        return Err(TextError::Malformed(Kind::Timestamp));
    }
    Timestamp::parse_rfc3339(text).map_err(|error| match error {
        TimestampError::Malformed => TextError::Malformed(Kind::Timestamp),
        TimestampError::OutOfRange => TextError::OutOfRange(RangeRule::Timestamp),
    })
}

/// A reference as its path when it is in `this` database; preceded by its database ID and a
/// `/` when it is in another database of the same project, as Go to path reads a database
/// before a path (FS-007); and as its full resource name when it is in another project. The
/// full name is written for another database of this project as well when the shorter text
/// would read otherwise: when the database ID is not one KC-522 allows, or when the text would
/// itself be a full resource name (a database `projects` holding a path through `databases`
/// and `documents`).
#[must_use]
pub fn format_reference(value: &Reference, this: &DatabaseName) -> String {
    let full = || {
        format!(
            "{}/documents/{}",
            value.database.format(),
            value.path.format()
        )
    };
    if &value.database == this {
        value.path.format()
    } else if value.database.project() == this.project()
        && check_database_id(value.database.database()).is_ok()
    {
        let short = format!("{}/{}", value.database.database(), value.path.format());
        if DatabaseName::split_document_name(&short).is_some() {
            full()
        } else {
            short
        }
    } else {
        full()
    }
}

/// Reads what [`format_reference`] writes: a full resource name; an even number of segments, a
/// document in `this` database; or an odd number, a database ID of this project (KC-522)
/// followed by a document path. Each segment of the path must pass FS-080's rules (FS-081).
///
/// A text that begins with `projects/` is read as a full name only when it is one: a full name
/// has an odd number of segments, `databases` third and `documents` fifth. Any other such text
/// is a path, whose first collection or database is named `projects`.
///
/// # Errors
///
/// [`TextError::Malformed`] for any other text.
pub fn parse_reference(text: &str, this: &DatabaseName) -> Result<Reference, TextError> {
    let malformed = || TextError::Malformed(Kind::Reference);
    if let Some((database, path)) = DatabaseName::split_document_name(text) {
        let path = DocumentPath::parse(&path.format()).map_err(|_| malformed())?;
        return Ok(Reference { database, path });
    }
    if text.split('/').count().is_multiple_of(2) {
        let path = DocumentPath::parse(text).map_err(|_| malformed())?;
        return Ok(Reference {
            database: this.clone(),
            path,
        });
    }
    let (database, path) = text.split_once('/').ok_or_else(malformed)?;
    check_database_id(database).map_err(|_| malformed())?;
    Ok(Reference {
        database: DatabaseName::new(this.project(), database).ok_or_else(malformed)?,
        path: DocumentPath::parse(path).map_err(|_| malformed())?,
    })
}

/// The latitude, a comma, a space and the longitude, each as [`format_double`] writes it.
#[must_use]
pub fn format_geopoint(value: GeoPoint) -> String {
    format!(
        "{}, {}",
        format_double(value.latitude),
        format_double(value.longitude)
    )
}

/// Reads a latitude, a comma, any spaces and a longitude, each as [`parse_double`] reads it,
/// and checks their ranges (FS-081).
///
/// # Errors
///
/// [`TextError::Malformed`], or [`TextError::OutOfRange`] naming the coordinate's range.
pub fn parse_geopoint(text: &str) -> Result<GeoPoint, TextError> {
    let malformed = || TextError::Malformed(Kind::GeoPoint);
    let (latitude, longitude) = text.split_once(',').ok_or_else(malformed)?;
    let point = GeoPoint {
        latitude: parse_double(latitude).map_err(|_| malformed())?,
        longitude: parse_double(longitude.trim_start_matches(' ')).map_err(|_| malformed())?,
    };
    crate::firestore::check_geopoint(point).map_err(TextError::OutOfRange)?;
    Ok(point)
}

/// Bytes in standard base64 with padding.
#[must_use]
pub fn format_bytes(value: &[u8]) -> String {
    base64::encode(value)
}

/// Reads standard base64 with padding.
///
/// # Errors
///
/// [`TextError::Malformed`] for other text.
pub fn parse_bytes(text: &str) -> Result<Vec<u8>, TextError> {
    base64::decode(text).ok_or(TextError::Malformed(Kind::Bytes))
}

/// Bytes in lower-case hexadecimal, two digits a byte.
#[must_use]
pub fn format_bytes_hex(value: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(value.len().saturating_mul(2));
    for byte in value {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Reads hexadecimal, two digits a byte, in either case.
///
/// # Errors
///
/// [`TextError::Malformed`] for other text.
pub fn parse_bytes_hex(text: &str) -> Result<Vec<u8>, TextError> {
    let malformed = || TextError::Malformed(Kind::Bytes);
    if !text.len().is_multiple_of(2) {
        return Err(malformed());
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .and_then(|digits| u8::from_str_radix(digits, 16).ok())
                .ok_or_else(malformed)
        })
        .collect()
}
