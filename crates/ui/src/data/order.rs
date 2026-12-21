//! The order of the local sort (UX-202): values as the server orders them (KC-489), a field the
//! row lacks before every value, and identifiers of digits only before the others, by numeric
//! value. The two last are FireCraft's own, and the view says so when a sort involves them.
//!
//! `firecraft_model::firestore` offers no order of values yet; this one is written here, pure,
//! and is to be joined with the model's when that arrives.

use std::cmp::Ordering;

use firecraft_model::firestore::{Kind, Map, Reference, Value, compare_integer_double};

/// The rank of a value's type in the order of KC-489: null, boolean, number (integers and
/// doubles together), timestamp, string, bytes, reference, geopoint, array, vector, map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rank {
    Null,
    Boolean,
    Number,
    Timestamp,
    String,
    Bytes,
    Reference,
    GeoPoint,
    Array,
    Vector,
    Map,
}

/// The rank of `kind`.
#[must_use]
pub const fn type_rank(kind: Kind) -> Rank {
    match kind {
        Kind::Null => Rank::Null,
        Kind::Boolean => Rank::Boolean,
        Kind::Integer | Kind::Double => Rank::Number,
        Kind::Timestamp => Rank::Timestamp,
        Kind::String => Rank::String,
        Kind::Bytes => Rank::Bytes,
        Kind::Reference => Rank::Reference,
        Kind::GeoPoint => Rank::GeoPoint,
        Kind::Array => Rank::Array,
        Kind::Vector => Rank::Vector,
        Kind::Map => Rank::Map,
    }
}

/// Two doubles by value, NaN equal to NaN and below every other number, −0.0 equal to +0.0.
fn compare_doubles(left: f64, right: f64) -> Ordering {
    match (left.is_nan(), right.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => left.partial_cmp(&right).unwrap_or(Ordering::Equal),
    }
}

/// An integer and a double by value, exactly (KC-617); NaN below every integer.
fn compare_integer_with_double(integer: i64, double: f64) -> Ordering {
    compare_integer_double(integer, double).unwrap_or(Ordering::Greater)
}

/// Two references: by project, database, then path element by element.
fn compare_references(left: &Reference, right: &Reference) -> Ordering {
    left.database
        .project()
        .cmp(right.database.project())
        .then_with(|| left.database.database().cmp(right.database.database()))
        .then_with(|| left.path.segments().cmp(right.path.segments()))
}

/// Two maps: by key, then value, pair by pair, then length (KC-489). Keys compare by their
/// UTF-8 bytes, the order a map keeps them in.
fn compare_maps(left: &Map, right: &Map) -> Ordering {
    for ((left_name, left_value), (right_name, right_value)) in left.iter().zip(right.iter()) {
        let order = left_name
            .as_bytes()
            .cmp(right_name.as_bytes())
            .then_with(|| compare_values(left_value, right_value));
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

/// Two arrays element by element, a shorter prefix first.
fn compare_arrays(left: &[Value], right: &[Value]) -> Ordering {
    for (left, right) in left.iter().zip(right) {
        let order = compare_values(left, right);
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

/// Two values in the order of KC-489.
#[must_use]
pub fn compare_values(left: &Value, right: &Value) -> Ordering {
    let by_type = type_rank(left.kind()).cmp(&type_rank(right.kind()));
    if by_type != Ordering::Equal {
        return by_type;
    }
    match (left, right) {
        (Value::Boolean(left), Value::Boolean(right)) => left.cmp(right),
        (Value::Integer(left), Value::Integer(right)) => left.cmp(right),
        (Value::Double(left), Value::Double(right)) => compare_doubles(*left, *right),
        (Value::Integer(left), Value::Double(right)) => compare_integer_with_double(*left, *right),
        (Value::Double(left), Value::Integer(right)) => {
            compare_integer_with_double(*right, *left).reverse()
        }
        (Value::Timestamp(left), Value::Timestamp(right)) => left.cmp(right),
        (Value::String(left), Value::String(right)) => left.as_bytes().cmp(right.as_bytes()),
        (Value::Bytes(left), Value::Bytes(right)) => left.cmp(right),
        (Value::Reference(left), Value::Reference(right)) => compare_references(left, right),
        (Value::GeoPoint(left), Value::GeoPoint(right)) => {
            compare_doubles(left.latitude, right.latitude)
                .then_with(|| compare_doubles(left.longitude, right.longitude))
        }
        (Value::Array(left), Value::Array(right)) => compare_arrays(left, right),
        (Value::Vector(left), Value::Vector(right)) => {
            left.len().cmp(&right.len()).then_with(|| {
                left.iter()
                    .zip(right)
                    .map(|(left, right)| compare_doubles(*left, *right))
                    .find(|order| *order != Ordering::Equal)
                    .unwrap_or(Ordering::Equal)
            })
        }
        (Value::Map(left), Value::Map(right)) => compare_maps(left, right),
        // Null against null, and nothing else reaches here: the types are of one rank.
        _ => Ordering::Equal,
    }
}

/// Two fields that a row may lack: a field the row lacks comes before every value (UX-202).
#[must_use]
pub fn compare_fields(left: Option<&Value>, right: Option<&Value>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => compare_values(left, right),
    }
}

/// Whether an identifier holds only digits.
#[must_use]
pub fn is_numeric_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())
}

/// Two identifiers: those of digits only first, by numeric value (of any length), then the
/// others by their UTF-8 bytes (UX-202).
#[must_use]
pub fn compare_ids(left: &str, right: &str) -> Ordering {
    match (is_numeric_id(left), is_numeric_id(right)) {
        (true, true) => {
            let left_digits = left.trim_start_matches('0');
            let right_digits = right.trim_start_matches('0');
            left_digits
                .len()
                .cmp(&right_digits.len())
                .then_with(|| left_digits.cmp(right_digits))
                .then_with(|| left.cmp(right))
        }
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => left.as_bytes().cmp(right.as_bytes()),
    }
}
