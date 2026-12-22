//! The conversions of a field's type (FS-085): what a value becomes in another type, and
//! whether that is exact, loses something the user confirms first, or is refused.

use crate::error::{Category, Error, ErrorCode};
use crate::json::{self, Limits, Number, Style};
use crate::typed_json::{self, MAX_JSON_DEPTH, text};

use super::path::DatabaseName;
use super::value::{Kind, Value};

/// The code of a conversion FS-085 refuses: bytes that are not UTF-8 to string, and NaN, an
/// infinity or a double beyond the 64-bit range to integer.
const CONVERSION_REFUSED: ErrorCode = crate::error_code!("firestore.conversion_refused");

/// 2⁵³, the largest magnitude below which every integer is a double exactly.
const TWO_TO_53: i64 = 9_007_199_254_740_992;

/// 2⁶³ as a double, exactly: the first double above every integer.
const TWO_TO_63: f64 = 9_223_372_036_854_775_808.0;

/// What a value becomes in another type (FS-085).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conversion {
    /// The converted value, which reads back to the same value where the row says so.
    Exact(Value),
    /// The converted value, which loses something: applied only after the user confirms the
    /// loss.
    Lossy(Value),
    /// FS-085 offers no conversion from this value to that type; a menu does not list it.
    NotOffered,
}

/// `InvalidInput` with `firestore.conversion_refused`, naming the two types and never the
/// value.
fn refused(from: Kind, to: Kind) -> Error {
    Error::new(Category::InvalidInput, CONVERSION_REFUSED)
        .with_fact(crate::text!("from"), from.name())
        .with_fact(crate::text!("to"), to.name())
}

/// A double as an integer: exact when it is whole and within −2⁶³ to 2⁶³−1, truncated toward
/// zero (lossy) when it has a fraction, refused when it is NaN, an infinity or out of range.
fn double_to_integer(double: f64) -> Result<Conversion, Error> {
    if !double.is_finite() || !(-TWO_TO_63..TWO_TO_63).contains(&double) {
        return Err(refused(Kind::Double, Kind::Integer));
    }
    let whole = double.trunc();
    // Finite and within [−2⁶³, 2⁶³): the truncated value is an integer of that range exactly.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the double is whole and within the range of i64, checked above"
    )]
    let integer = Value::Integer(whole as i64);
    Ok(if whole == double {
        Conversion::Exact(integer)
    } else {
        Conversion::Lossy(integer)
    })
}

/// An integer as a double: exact within ±2⁵³, lossy beyond, where it is rounded to the
/// nearest double.
fn integer_to_double(integer: i64) -> Conversion {
    #[expect(
        clippy::cast_precision_loss,
        reason = "beyond ±2⁵³ the conversion is offered as lossy, which is the loss named"
    )]
    let double = Value::Double(integer as f64);
    if (-TWO_TO_53..=TWO_TO_53).contains(&integer) {
        Conversion::Exact(double)
    } else {
        Conversion::Lossy(double)
    }
}

/// A value as the text its typed editor reads back (FS-085); `None` for a type that has none.
fn to_text(value: &Value, this: &DatabaseName) -> Option<String> {
    match value {
        Value::Boolean(flag) => Some(text::format_boolean(*flag)),
        Value::Integer(integer) => Some(text::format_integer(*integer)),
        Value::Double(double) => Some(text::format_double(*double)),
        Value::Timestamp(time) => Some(text::format_timestamp(*time)),
        Value::Reference(reference) => Some(text::format_reference(reference, this)),
        Value::GeoPoint(point) => Some(text::format_geopoint(*point)),
        Value::Array(_) | Value::Map(_) => {
            Some(typed_json::write_value(value, this, Style::Compact))
        }
        Value::Null | Value::String(_) | Value::Bytes(_) | Value::Vector(_) => None,
    }
}

/// Text read with the typed editor of `target` (FS-085), and whether the value is the one the
/// text names, no number of it rounded; `None` for a type a string is not converted to by its
/// editor.
fn from_text(source: &str, target: Kind, this: &DatabaseName) -> Option<Result<Conversion, Error>> {
    let read = |result: Result<Value, text::TextError>| {
        Some(match result {
            Ok(value) if names(source, &value) => Ok(Conversion::Exact(value)),
            Ok(value) => Ok(Conversion::Lossy(value)),
            Err(error) => Err(error.to_error()),
        })
    };
    match target {
        Kind::Boolean => read(text::parse_boolean(source).map(Value::Boolean)),
        Kind::Integer => read(text::parse_integer(source).map(Value::Integer)),
        Kind::Double => read(text::parse_double(source).map(Value::Double)),
        Kind::Timestamp => read(text::parse_timestamp(source).map(Value::Timestamp)),
        Kind::Reference => read(text::parse_reference(source, this).map(Value::Reference)),
        Kind::GeoPoint => read(text::parse_geopoint(source).map(Value::GeoPoint)),
        Kind::Array | Kind::Map => {
            let value = typed_json::read_value(source.as_bytes(), limits(source), this)
                .ok()
                .filter(|value| value.kind() == target);
            read(value.ok_or(text::TextError::Malformed(target)))
        }
        Kind::Null | Kind::String | Kind::Bytes | Kind::Vector => None,
    }
}

fn limits(source: &str) -> Limits {
    Limits {
        max_bytes: source.len(),
        max_depth: MAX_JSON_DEPTH,
    }
}

/// Whether `source`, which was read as `value`, names that value: no number of it is rounded,
/// and no `-0` becomes the integer 0, inside Typed JSON as well. How the text writes the value
/// (`1.50`, a time in another zone, white space) does not matter.
fn names(source: &str, value: &Value) -> bool {
    let double = |text: &str, value| Number::parse(text).is_none_or(|number| number.names(value));
    match value {
        Value::Integer(integer) => *integer != 0 || !source.starts_with('-'),
        Value::Double(number) => double(source, *number),
        Value::GeoPoint(point) => source.split_once(',').is_some_and(|(latitude, longitude)| {
            double(latitude, point.latitude)
                && double(longitude.trim_start_matches(' '), point.longitude)
        }),
        Value::Array(_) | Value::Map(_) => json::read(source.as_bytes(), limits(source))
            .is_ok_and(|json| typed_json::is_exact(&json)),
        _ => true,
    }
}

/// `value` as the type `source` again, when it can be: the way back of an exact conversion.
fn back(value: &Value, source: Kind, this: &DatabaseName) -> Option<Value> {
    let read = match (value, source) {
        (Value::Double(double), Kind::Integer) => double_to_integer(*double).ok()?,
        (Value::Integer(integer), Kind::Double) => integer_to_double(*integer),
        (Value::Bytes(bytes), Kind::String) => {
            Conversion::Exact(Value::String(String::from_utf8(bytes.clone()).ok()?))
        }
        (Value::String(text), Kind::Bytes) => {
            Conversion::Exact(Value::Bytes(text.as_bytes().to_vec()))
        }
        (Value::String(text), _) => from_text(text, source, this)?.ok()?,
        _ => return None,
    };
    match read {
        Conversion::Exact(value) | Conversion::Lossy(value) => Some(value),
        Conversion::NotOffered => None,
    }
}

/// `conversion` of `value`, held to what is promised of it. One whose result holds a value
/// FireCraft does not edit (FS-094) is not offered: no change of type writes one. One marked
/// exact converts back to `value`, or else it loses something. A string is judged by what it
/// names instead ([`names`]), since a value does not keep how its text was written.
fn held_to(conversion: Conversion, value: &Value, this: &DatabaseName) -> Conversion {
    match conversion {
        Conversion::Exact(after) | Conversion::Lossy(after) if after.holds_read_only() => {
            Conversion::NotOffered
        }
        Conversion::Exact(after)
            if value.kind() != Kind::String
                && back(&after, value.kind(), this).as_ref() != Some(value) =>
        {
            Conversion::Lossy(after)
        }
        settled => settled,
    }
}

/// Converts `value` to the type `target` as FS-085 says, references read and written relative
/// to `this` database:
///
/// - exact: integer to double within ±2⁵³; double to integer when it is whole and within the
///   64-bit range; boolean, integer, double, timestamp, reference and geopoint to string as
///   the text its typed editor reads back to the same value ([`crate::typed_json::text`]); map
///   and array to string as Typed JSON; string to any type but bytes and null when the text
///   parses exactly with that type's editor (to map or array, as Typed JSON); string to bytes
///   as the UTF-8 of the text; bytes to string when they are UTF-8;
/// - lossy: any value to null; integer to double beyond ±2⁵³; a double with a fraction to
///   integer, truncated toward zero; −0.0 to integer, which has no −0; a string that names a
///   number no double is, which is rounded;
/// - [`Conversion::NotOffered`]: every other pair, a value to its own type, and any conversion
///   that would replace or write a value FireCraft does not edit (FS-094), a vector or a map
///   holding a name matching `__.*__`, at any depth ([`Value::holds_read_only`]).
///
/// # Errors
///
/// `InvalidInput`: `firestore.value_text_invalid` with the fact `type` for a string that does
/// not parse with the editor of `target` (`firestore.value_out_of_range` naming the range for
/// one that parses to a value outside it, as the editor says); `firestore.conversion_refused`
/// with the facts `from` and `to` (the two types' names, never the value) for bytes that are
/// not UTF-8, and for NaN, an infinity or a double beyond the 64-bit range to integer.
pub fn convert(value: &Value, target: Kind, this: &DatabaseName) -> Result<Conversion, Error> {
    let source = value.kind();
    if source == target || value.holds_read_only() {
        return Ok(Conversion::NotOffered);
    }
    let conversion = match (value, target) {
        (_, Kind::Null) => Ok(Conversion::Lossy(Value::Null)),
        (Value::Integer(integer), Kind::Double) => Ok(integer_to_double(*integer)),
        (Value::Double(double), Kind::Integer) => double_to_integer(*double),
        (Value::String(text), Kind::Bytes) => {
            Ok(Conversion::Exact(Value::Bytes(text.as_bytes().to_vec())))
        }
        (Value::Bytes(bytes), Kind::String) => String::from_utf8(bytes.clone())
            .map(|text| Conversion::Exact(Value::String(text)))
            .map_err(|_| refused(Kind::Bytes, Kind::String)),
        (Value::String(text), _) => {
            from_text(text, target, this).unwrap_or(Ok(Conversion::NotOffered))
        }
        (_, Kind::String) => Ok(to_text(value, this).map_or(Conversion::NotOffered, |text| {
            Conversion::Exact(Value::String(text))
        })),
        _ => Ok(Conversion::NotOffered),
    };
    conversion.map(|conversion| held_to(conversion, value, this))
}
