//! Firestore values (KC-035, KC-035a) and documents.
//!
//! A [`Value`] is a tree, and every walk of it recurses: its `Clone`, `PartialEq` and `Drop`,
//! [`value_size`](super::value_size), and the writers of Typed JSON, plain JSON and the
//! canonical form. They rely on one bound, [`MAX_VALUE_DEPTH`]: every constructor of a value
//! from outside input keeps it (the readers of Typed JSON refuse a deeper value, and the
//! Firestore client is held to it as well), and the editors stay far below it (FS-083 allows
//! 20 levels).

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::btree_map;
use std::fmt;

use super::field::is_reserved_name;
use super::path::{DatabaseName, DocumentPath};
use super::time::Timestamp;
use crate::literal::StaticText;

/// The most levels of arrays and maps a [`Value`] built from outside input holds: a scalar or a
/// vector has none, an array or map of scalars one. The bound every recursive walk of a value
/// relies on (see the module's documentation); a reader refuses a deeper value.
pub const MAX_VALUE_DEPTH: usize = 64;

/// Whether two doubles are equal in the sense of JOB-040: the same bits, or both NaN. So every
/// NaN equals every NaN, −0.0 differs from +0.0, and otherwise doubles compare by value.
#[must_use]
pub fn same_double(left: f64, right: f64) -> bool {
    left.to_bits() == right.to_bits() || (left.is_nan() && right.is_nan())
}

/// Compares an integer with a double exactly, by value, never by turning the integer into a
/// double: the integer 9007199254740993 is greater than the double 9007199254740992.0, the
/// integer 1 equals the double 1.0, and 0 equals both −0.0 and +0.0. The infinities lie beyond
/// every integer. `None` when the double is NaN, which no integer equals or orders against.
///
/// This is the comparison of a value filter across the two numeric types; it is not JOB-040's
/// equality, under which an integer never equals a double.
#[must_use]
pub fn compare_integer_double(integer: i64, double: f64) -> Option<Ordering> {
    // 2⁶³ as a double, exactly; every double at or above it exceeds every i64, and every double
    // below −2⁶³ is below every i64.
    const TWO_TO_63: f64 = 9_223_372_036_854_775_808.0;
    if double.is_nan() {
        return None;
    }
    if double >= TWO_TO_63 {
        return Some(Ordering::Less);
    }
    if double < -TWO_TO_63 {
        return Some(Ordering::Greater);
    }
    let whole = double.trunc();
    // In [−2⁶³, 2⁶³) and whole, so the conversion is exact.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the double is whole and within the range of i64, checked above"
    )]
    let whole_integer = whole as i64;
    match integer.cmp(&whole_integer) {
        Ordering::Equal => {
            // The integer equals the whole part; the fraction decides. Its sign is the
            // double's when it is not zero.
            let fraction = double - whole;
            Some(if fraction > 0.0 {
                Ordering::Less
            } else if fraction < 0.0 {
                Ordering::Greater
            } else {
                Ordering::Equal
            })
        }
        unequal => Some(unequal),
    }
}

/// A point on the globe (KC-483). The coordinates are held as given; their ranges, latitude
/// from −90 to 90 and longitude from −180 to 180, are checked before a write (FS-081).
#[derive(Clone, Copy)]
pub struct GeoPoint {
    /// Degrees north.
    pub latitude: f64,
    /// Degrees east.
    pub longitude: f64,
}

impl PartialEq for GeoPoint {
    fn eq(&self, other: &Self) -> bool {
        same_double(self.latitude, other.latitude) && same_double(self.longitude, other.longitude)
    }
}

impl Eq for GeoPoint {}

impl fmt::Debug for GeoPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GeoPoint")
    }
}

/// A reference to a document: the database it is in, and its path there.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Reference {
    /// The database of the target.
    pub database: DatabaseName,
    /// The target's path in its database.
    pub path: DocumentPath,
}

impl fmt::Debug for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Reference")
    }
}

/// The fields of a map value or a document, in the order of their names' UTF-8 bytes (which is
/// the order of their code points), whatever order they were inserted in. That order is stable
/// and is the one every view lists fields in before the user sorts them; the canonical form
/// (JOB-262) sorts by UTF-16 code units on its own.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Map {
    fields: BTreeMap<String, Value>,
}

impl fmt::Debug for Map {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Map(<{} fields>)", self.fields.len())
    }
}

impl Map {
    /// An empty map.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The value of `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields.get(name)
    }

    /// The value of `name`, to change it.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        self.fields.get_mut(name)
    }

    /// Sets `name` to `value`, returning the value it replaces.
    pub fn insert(&mut self, name: impl Into<String>, value: Value) -> Option<Value> {
        self.fields.insert(name.into(), value)
    }

    /// Removes `name`, returning its value.
    pub fn remove(&mut self, name: &str) -> Option<Value> {
        self.fields.remove(name)
    }

    /// The number of fields.
    #[must_use]
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    /// Whether the map has no field.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// The fields, in the map's order.
    pub fn iter(&self) -> btree_map::Iter<'_, String, Value> {
        self.fields.iter()
    }

    /// The names, in the map's order.
    pub fn names(&self) -> btree_map::Keys<'_, String, Value> {
        self.fields.keys()
    }

    /// Whether a name of the map matches `__.*__`, which Firestore reserves (KC-482): such a
    /// map is carried unchanged and not edited (FS-094).
    #[must_use]
    pub fn has_reserved_name(&self) -> bool {
        self.fields.keys().any(|name| is_reserved_name(name))
    }
}

impl FromIterator<(String, Value)> for Map {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(fields: I) -> Self {
        Self {
            fields: fields.into_iter().collect(),
        }
    }
}

impl IntoIterator for Map {
    type Item = (String, Value);
    type IntoIter = btree_map::IntoIter<String, Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.fields.into_iter()
    }
}

impl<'a> IntoIterator for &'a Map {
    type Item = (&'a String, &'a Value);
    type IntoIter = btree_map::Iter<'a, String, Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.fields.iter()
    }
}

/// One Firestore value: every type of KC-035, and the vector of KC-035a.
///
/// Equality is that of JOB-040: the same type and the same value, where every NaN equals every
/// NaN and −0.0 differs from +0.0 (see [`same_double`]). It is the only comparison the type
/// offers; an order of values, as queries sort them, is not this, and an integer compared with
/// a double by value is [`compare_integer_double`].
///
/// The `Debug` form names the type and, for text, bytes and containers, their size; never the
/// value (SEC-091).
#[derive(Clone)]
pub enum Value {
    /// `null`.
    Null,
    /// `true` or `false`.
    Boolean(bool),
    /// A signed 64-bit integer.
    Integer(i64),
    /// An IEEE 754 double, NaN and the infinities included.
    Double(f64),
    /// A time at the microsecond.
    Timestamp(Timestamp),
    /// UTF-8 text.
    String(String),
    /// Bytes.
    Bytes(Vec<u8>),
    /// A reference to a document.
    Reference(Reference),
    /// A point on the globe.
    GeoPoint(GeoPoint),
    /// An array. On a Standard database it may not hold an array directly (FS-083), which
    /// [`validate_write`](super::validate_write) checks; the value itself can hold one.
    Array(Vec<Self>),
    /// A map.
    Map(Map),
    /// A vector of doubles: over REST the map of `__type__` = `"__vector__"` and `value`
    /// (KC-035a, FS-025). Carried unchanged and not edited (FS-094).
    Vector(Vec<f64>),
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::Boolean(left), Self::Boolean(right)) => left == right,
            (Self::Integer(left), Self::Integer(right)) => left == right,
            (Self::Double(left), Self::Double(right)) => same_double(*left, *right),
            (Self::Timestamp(left), Self::Timestamp(right)) => left == right,
            (Self::String(left), Self::String(right)) => left == right,
            (Self::Bytes(left), Self::Bytes(right)) => left == right,
            (Self::Reference(left), Self::Reference(right)) => left == right,
            (Self::GeoPoint(left), Self::GeoPoint(right)) => left == right,
            (Self::Array(left), Self::Array(right)) => left == right,
            (Self::Map(left), Self::Map(right)) => left == right,
            (Self::Vector(left), Self::Vector(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(left, right)| same_double(*left, *right))
            }
            _ => false,
        }
    }
}

impl Eq for Value {}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::String(text) => write!(f, "String(<{} bytes>)", text.len()),
            Self::Bytes(bytes) => write!(f, "Bytes(<{} bytes>)", bytes.len()),
            Self::Array(items) => write!(f, "Array(<{} items>)", items.len()),
            Self::Map(map) => write!(f, "Map(<{} fields>)", map.len()),
            Self::Vector(values) => write!(f, "Vector(<{} dimensions>)", values.len()),
            other => f.write_str(other.kind().name().as_str()),
        }
    }
}

/// The type of a value, without the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// [`Value::Null`].
    Null,
    /// [`Value::Boolean`].
    Boolean,
    /// [`Value::Integer`].
    Integer,
    /// [`Value::Double`].
    Double,
    /// [`Value::Timestamp`].
    Timestamp,
    /// [`Value::String`].
    String,
    /// [`Value::Bytes`].
    Bytes,
    /// [`Value::Reference`].
    Reference,
    /// [`Value::GeoPoint`].
    GeoPoint,
    /// [`Value::Array`].
    Array,
    /// [`Value::Map`].
    Map,
    /// [`Value::Vector`].
    Vector,
}

impl Kind {
    /// The type's name, for a fact or a test.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::Null => crate::text!("Null"),
            Self::Boolean => crate::text!("Boolean"),
            Self::Integer => crate::text!("Integer"),
            Self::Double => crate::text!("Double"),
            Self::Timestamp => crate::text!("Timestamp"),
            Self::String => crate::text!("String"),
            Self::Bytes => crate::text!("Bytes"),
            Self::Reference => crate::text!("Reference"),
            Self::GeoPoint => crate::text!("GeoPoint"),
            Self::Array => crate::text!("Array"),
            Self::Map => crate::text!("Map"),
            Self::Vector => crate::text!("Vector"),
        }
    }
}

impl Value {
    /// The value's type.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        match self {
            Self::Null => Kind::Null,
            Self::Boolean(_) => Kind::Boolean,
            Self::Integer(_) => Kind::Integer,
            Self::Double(_) => Kind::Double,
            Self::Timestamp(_) => Kind::Timestamp,
            Self::String(_) => Kind::String,
            Self::Bytes(_) => Kind::Bytes,
            Self::Reference(_) => Kind::Reference,
            Self::GeoPoint(_) => Kind::GeoPoint,
            Self::Array(_) => Kind::Array,
            Self::Map(_) => Kind::Map,
            Self::Vector(_) => Kind::Vector,
        }
    }

    /// Whether FireCraft carries this value unchanged and does not edit it (FS-094): a vector,
    /// or a map with a name matching `__.*__`. A map or array that holds such a value is itself
    /// editable; the value inside it is not.
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        match self {
            Self::Vector(_) => true,
            Self::Map(map) => map.has_reserved_name(),
            _ => false,
        }
    }

    /// Whether this value is, or holds at any depth, a value FireCraft does not edit
    /// ([`Value::is_read_only`], FS-094). This is the one place that decides it: an edit, a paste
    /// or a change of type that would replace such a value, or write one, asks here first.
    #[must_use]
    pub fn holds_read_only(&self) -> bool {
        self.is_read_only()
            || match self {
                Self::Map(map) => map.iter().any(|(_, value)| value.holds_read_only()),
                Self::Array(items) => items.iter().any(Self::holds_read_only),
                _ => false,
            }
    }
}

/// A document: its path in its database, its fields, and its create and update times, both
/// absent for a document not yet written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// The path in the database, which the context of the call names.
    pub path: DocumentPath,
    /// The fields.
    pub fields: Map,
    /// When the document was created.
    pub create_time: Option<Timestamp>,
    /// When the document was last changed: the precondition of an edit (FS-088).
    pub update_time: Option<Timestamp>,
}
