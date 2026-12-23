//! The canonical form of JOB-262 and the hash rules of the activity log.

use crate::error::{Category, Error};
use crate::firestore::{DatabaseName, Document, GeoPoint, Map, Value};
use crate::json::{self, Style};

use super::encode::{encode, envelope};

/// The canonical form of `value` (JOB-262): the text that the JSON Canonicalization Scheme of
/// RFC 8785 makes of its Typed JSON encoding. Members are sorted by their names' UTF-16 code
/// units, there is no white space, numbers are in ECMAScript's shortest form, a timestamp has
/// exactly six fraction digits and `Z`, and bytes are standard base64 with padding. Two values
/// have the same canonical form exactly when they are equal in the sense of JOB-040.
///
/// This crate gives the text to hash; it does not hash it.
#[must_use]
pub fn canonical_value(value: &Value, this: &DatabaseName) -> String {
    json::write(&encode(value, this), Style::Canonical)
}

/// The canonical form of a document: that of its envelope without `createTime` and
/// `updateTime` (JOB-262).
#[must_use]
pub fn canonical_document(document: &Document, this: &DatabaseName) -> String {
    json::write(&envelope(document, this, false), Style::Canonical)
}

/// The rule by which an activity entry's hash of an item is taken (JOB-262, JOB-120), named in
/// the entry's member `hashRule`. An entry is always compared under the rule it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HashRule {
    /// Rule 1: the canonical form with every −0.0 written as +0.0, since whether Firestore keeps
    /// the sign of a zero is not yet recorded (KC-597; the emulator answers −0.0 as `0.0`,
    /// KC-610).
    One,
}

impl HashRule {
    /// The rule this build records for new entries.
    pub const CURRENT: Self = Self::One;

    /// The rule's number, as `hashRule` holds it.
    #[must_use]
    pub const fn number(self) -> u64 {
        match self {
            Self::One => 1,
        }
    }

    /// The rule of `number`, as an entry's `hashRule` names it.
    ///
    /// # Errors
    ///
    /// A rule this build does not know: `Unsupported` with `activity.undo_rule_unknown`, whose
    /// facts are `rule` (the number named) and `newest` (the newest rule known); the entry is
    /// not classified and its undo is refused, saying that a newer FireCraft wrote it.
    pub fn from_number(number: u64) -> Result<Self, Error> {
        match number {
            1 => Ok(Self::One),
            other => Err(Error::new(
                Category::Unsupported,
                crate::error_code!("activity.undo_rule_unknown"),
            )
            .with_fact(crate::text!("rule"), other)
            .with_fact(crate::text!("newest"), Self::CURRENT.number())),
        }
    }

    /// Whether the fields are the same under this rule: what is typed and what is read back of it,
    /// where nobody changed it between.
    #[must_use]
    pub fn same_fields(self, one: &Map, other: &Map) -> bool {
        match self {
            Self::One => positive_zero_fields(one) == positive_zero_fields(other),
        }
    }

    /// [`Self::same_fields`] of one value, or of a field that is not there.
    #[must_use]
    pub fn same_value(self, one: Option<&Value>, other: Option<&Value>) -> bool {
        match self {
            Self::One => one.map(positive_zeros) == other.map(positive_zeros),
        }
    }

    /// The bytes to hash for `value` under this rule.
    #[must_use]
    pub fn value_bytes(self, value: &Value, this: &DatabaseName) -> Vec<u8> {
        match self {
            Self::One => canonical_value(&positive_zeros(value), this).into_bytes(),
        }
    }

    /// The bytes to hash for `document` under this rule: its envelope without its two times.
    #[must_use]
    pub fn document_bytes(self, document: &Document, this: &DatabaseName) -> Vec<u8> {
        match self {
            Self::One => {
                let document = Document {
                    path: document.path.clone(),
                    fields: positive_zero_fields(&document.fields),
                    create_time: None,
                    update_time: None,
                };
                canonical_document(&document, this).into_bytes()
            }
        }
    }
}

/// `value` with +0.0 for −0.0.
fn positive_zero(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn positive_zero_fields(map: &Map) -> Map {
    let mut fields = Map::new();
    for (name, value) in map {
        fields.insert(name.clone(), positive_zeros(value));
    }
    fields
}

/// `value` with every −0.0 in it, in doubles, geopoints and vectors, replaced by +0.0.
fn positive_zeros(value: &Value) -> Value {
    match value {
        Value::Double(number) => Value::Double(positive_zero(*number)),
        Value::GeoPoint(point) => Value::GeoPoint(GeoPoint {
            latitude: positive_zero(point.latitude),
            longitude: positive_zero(point.longitude),
        }),
        Value::Vector(values) => Value::Vector(values.iter().copied().map(positive_zero).collect()),
        Value::Array(items) => {
            let mut array = Vec::with_capacity(items.len());
            for item in items {
                array.push(positive_zeros(item));
            }
            Value::Array(array)
        }
        Value::Map(map) => Value::Map(positive_zero_fields(map)),
        other => other.clone(),
    }
}
