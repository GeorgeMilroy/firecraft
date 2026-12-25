//! The local filter and sort over loaded documents (FS-053, UX-103, UX-202): the order of
//! values of KC-489, the evaluation of every condition of FS-040 by FS-053's rules, and a
//! stable sort of several columns.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::firestore::{
    DatabaseName, Document, FieldPath, GeoPoint, Map, Reference, Value, compare_integer_double,
};

use super::builder::{fields_that_must_exist, rebase_document_names, rebase_value, written_order};
use super::model::{
    Condition, Cursor, Direction, FieldOperator, Filter, GroupOperator, Operand, Query,
    UnaryOperator, is_document_name,
};

/// The place of a value's type in the order of KC-489: null, boolean, number (integers and
/// doubles together), timestamp, string, bytes, reference, geopoint, array, vector, map.
#[must_use]
pub const fn type_order(value: &Value) -> u8 {
    match value {
        Value::Null => 0,
        Value::Boolean(_) => 1,
        Value::Integer(_) | Value::Double(_) => 2,
        Value::Timestamp(_) => 3,
        Value::String(_) => 4,
        Value::Bytes(_) => 5,
        Value::Reference(_) => 6,
        Value::GeoPoint(_) => 7,
        Value::Array(_) => 8,
        Value::Vector(_) => 9,
        Value::Map(_) => 10,
    }
}

/// Two doubles in the order of KC-489: NaN equal to NaN and below every other, −0.0 equal to
/// +0.0.
fn compare_doubles(left: f64, right: f64) -> Ordering {
    match (left.is_nan(), right.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => left.partial_cmp(&right).unwrap_or(Ordering::Equal),
    }
}

/// An integer and a double exactly, by value (KC-489, KC-617), NaN below every integer.
fn compare_mixed(integer: i64, double: f64) -> Ordering {
    compare_integer_double(integer, double).unwrap_or(Ordering::Greater)
}

fn compare_geopoints(left: GeoPoint, right: GeoPoint) -> Ordering {
    compare_doubles(left.latitude, right.latitude)
        .then_with(|| compare_doubles(left.longitude, right.longitude))
}

/// References by their path elements (KC-489): the project, the database, then each segment of
/// the path, a shorter path first when it is a prefix of the other.
fn compare_references(left: &Reference, right: &Reference) -> Ordering {
    left.database
        .project()
        .cmp(right.database.project())
        .then_with(|| left.database.database().cmp(right.database.database()))
        .then_with(|| left.path.segments().cmp(right.path.segments()))
}

fn compare_arrays(left: &[Value], right: &[Value]) -> Ordering {
    for (left, right) in left.iter().zip(right) {
        let order = compare_values(left, right);
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

/// Maps by key, then value, pair by pair, then length (KC-489); keys in UTF-8 byte order.
fn compare_maps(left: &Map, right: &Map) -> Ordering {
    for ((left_key, left_value), (right_key, right_value)) in left.iter().zip(right.iter()) {
        let order = left_key
            .as_bytes()
            .cmp(right_key.as_bytes())
            .then_with(|| compare_values(left_value, right_value));
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

/// The order of values of KC-489, which the local filter and the local sort use (FS-053,
/// UX-202): by type first; numbers by value, integers and doubles interleaved and compared
/// exactly, NaN equal to NaN and below −∞, −0.0 equal to +0.0; strings by their UTF-8 bytes;
/// bytes by byte; references by path elements; geopoints by latitude then longitude; arrays
/// element by element, a shorter prefix first; vectors by dimension, then elements; maps by key,
/// then value, then length.
///
/// It is total, and two values compare equal exactly when the local filter takes them as
/// equal (KC-616): the integer 1 and the double 1.0 are; 2⁵³+1 and the double 2⁵³ are not. The
/// one exception is null and NaN, which sort as equal to themselves but which no condition takes
/// as equal to anything ([`condition_matches`]).
#[must_use]
pub fn compare_values(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Boolean(left), Value::Boolean(right)) => left.cmp(right),
        (Value::Integer(left), Value::Integer(right)) => left.cmp(right),
        (Value::Double(left), Value::Double(right)) => compare_doubles(*left, *right),
        (Value::Integer(left), Value::Double(right)) => compare_mixed(*left, *right),
        (Value::Double(left), Value::Integer(right)) => compare_mixed(*right, *left).reverse(),
        (Value::Timestamp(left), Value::Timestamp(right)) => left.micros().cmp(&right.micros()),
        (Value::String(left), Value::String(right)) => left.as_bytes().cmp(right.as_bytes()),
        (Value::Bytes(left), Value::Bytes(right)) => left.cmp(right),
        (Value::Reference(left), Value::Reference(right)) => compare_references(left, right),
        (Value::GeoPoint(left), Value::GeoPoint(right)) => compare_geopoints(*left, *right),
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
        _ => type_order(left).cmp(&type_order(right)),
    }
}

/// Whether the local filter takes two values as equal (FS-053, KC-616): they compare equal in
/// [`compare_values`].
#[must_use]
pub fn values_equal(left: &Value, right: &Value) -> bool {
    compare_values(left, right) == Ordering::Equal
}

/// The value of `field` in `document`, through maps; `__name__` is the document's name, a
/// reference in `this` database (FS-305). `None` when a step is missing or not a map.
#[must_use]
pub fn field_value<'a>(
    document: &'a Document,
    field: &FieldPath,
    this: &DatabaseName,
) -> Option<Cow<'a, Value>> {
    if is_document_name(field) {
        return Some(Cow::Owned(Value::Reference(Reference {
            database: this.clone(),
            path: document.path.clone(),
        })));
    }
    let mut segments = field.segments().iter();
    let mut value = document.fields.get(segments.next()?)?;
    for segment in segments {
        match value {
            Value::Map(map) => value = map.get(segment)?,
            _ => return None,
        }
    }
    Some(Cow::Borrowed(value))
}

fn is_nan(value: &Value) -> bool {
    matches!(value, Value::Double(number) if number.is_nan())
}

fn is_null(value: &Value) -> bool {
    matches!(value, Value::Null)
}

/// Whether `value`, as an operand or an element of a list operand, is equal to nothing in a
/// condition: null and NaN, which the emulator's equality filters never match (KC-490 for null;
/// for NaN as IEEE 754 has it). Only IS_NULL and IS_NAN find them.
fn equals_nothing(value: &Value) -> bool {
    is_null(value) || is_nan(value)
}

/// Whether `value` equals `operand` in a condition: as [`values_equal`], but null and NaN equal
/// to nothing.
fn condition_equal(value: &Value, operand: &Value) -> bool {
    !equals_nothing(operand) && values_equal(value, operand)
}

fn field_condition_matches(value: &Value, op: FieldOperator, operand: &Value) -> bool {
    let order = || compare_values(value, operand);
    let in_list = |list: &Value| match list {
        Value::Array(items) => items.iter().any(|item| condition_equal(value, item)),
        _ => false,
    };
    match op {
        FieldOperator::LessThan
        | FieldOperator::LessThanOrEqual
        | FieldOperator::GreaterThan
        | FieldOperator::GreaterThanOrEqual => {
            // A range condition matches only values of its operand's type (KC-545), never NaN,
            // and nothing when its operand is null or NaN.
            !equals_nothing(operand)
                && !is_nan(value)
                && type_order(value) == type_order(operand)
                && match op {
                    FieldOperator::LessThan => order() == Ordering::Less,
                    FieldOperator::LessThanOrEqual => order() != Ordering::Greater,
                    FieldOperator::GreaterThan => order() == Ordering::Greater,
                    _ => order() != Ordering::Less,
                }
        }
        FieldOperator::Equal => condition_equal(value, operand),
        // `!=` never matches null (KC-490) and matches nothing when its operand is null; NaN is
        // unequal to every operand, NaN included.
        FieldOperator::NotEqual => {
            !is_null(value) && !is_null(operand) && !condition_equal(value, operand)
        }
        FieldOperator::In => in_list(operand),
        // `not-in` as `!=` of each element: never null, and nothing when the list holds null.
        FieldOperator::NotIn => match operand {
            Value::Array(items) => {
                !is_null(value) && !items.iter().any(is_null) && !in_list(operand)
            }
            _ => false,
        },
        FieldOperator::ArrayContains => match value {
            Value::Array(items) => items.iter().any(|item| condition_equal(item, operand)),
            _ => false,
        },
        FieldOperator::ArrayContainsAny => match (value, operand) {
            (Value::Array(items), Value::Array(wanted)) => items
                .iter()
                .any(|item| wanted.iter().any(|want| condition_equal(item, want))),
            _ => false,
        },
    }
}

/// Whether `condition` holds for `document` by the rules of FS-053: a document without the
/// field matches no condition on it (KC-490); a condition whose value is still a parameter
/// matches nothing; IS_NOT_NULL and IS_NOT_NAN count as `!=` and so never match null (KC-492,
/// KC-490).
///
/// Null and NaN are equal to nothing, as the emulator's filters treat them: `==`, `in` and the
/// array conditions never match through a null or NaN operand or list element; `!=` and
/// `not-in` never match null, match nothing when the operand or the list holds null, and match
/// NaN; a range condition never matches NaN and matches nothing when its operand is null or NaN.
/// Only IS_NULL and IS_NAN find null and NaN.
#[must_use]
pub fn condition_matches(condition: &Condition, document: &Document, this: &DatabaseName) -> bool {
    let Some(value) = field_value(document, condition.field_path(), this) else {
        return false;
    };
    let value = value.as_ref();
    match condition {
        Condition::Unary { op, .. } => match op {
            UnaryOperator::IsNan => is_nan(value),
            UnaryOperator::IsNull => matches!(value, Value::Null),
            UnaryOperator::IsNotNan => !is_nan(value) && !matches!(value, Value::Null),
            UnaryOperator::IsNotNull => !matches!(value, Value::Null),
        },
        // A document name stored with another database (FS-303) is moved into `this` before it
        // is compared, as it is before it is sent, so that it can match a loaded document.
        Condition::Field { field, op, operand } => match operand {
            Operand::Value(operand) if is_document_name(field) => {
                let mut operand = operand.clone();
                rebase_value(&mut operand, this);
                field_condition_matches(value, *op, &operand)
            }
            Operand::Value(operand) => field_condition_matches(value, *op, operand),
            Operand::Parameter(_) => false,
        },
    }
}

/// Whether `filter` holds for `document` (FS-053): an AND group when each of its filters
/// holds, an OR group when one does.
#[must_use]
pub fn filter_matches(filter: &Filter, document: &Document, this: &DatabaseName) -> bool {
    match filter {
        Filter::Condition(condition) => condition_matches(condition, document, this),
        Filter::Group {
            op: GroupOperator::And,
            filters,
        } => filters
            .iter()
            .all(|filter| filter_matches(filter, document, this)),
        Filter::Group {
            op: GroupOperator::Or,
            filters,
        } => filters
            .iter()
            .any(|filter| filter_matches(filter, document, this)),
    }
}

/// A column of the local sort (UX-202).
#[derive(Clone, PartialEq, Eq)]
pub enum SortColumn {
    /// A field's value.
    Field(FieldPath),
    /// The document ID.
    Id,
}

impl std::fmt::Debug for SortColumn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Field(_) => "Field",
            Self::Id => "Id",
        })
    }
}

/// One column of a sort, with its direction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortKey {
    /// The column.
    pub column: SortColumn,
    /// The direction.
    pub direction: Direction,
}

/// Whether `query`, whose parameters are answered, finds `document` in its collections, as far as
/// the document alone says (FS-205): its filter, the fields that must exist (FS-043) and its
/// cursors. What a limit or an offset leaves out is a matter of the other documents and is not
/// judged.
#[must_use]
pub fn query_finds(query: &Query, document: &Document, this: &DatabaseName) -> bool {
    let query = rebase_document_names(query, this);
    let there = |field: &FieldPath| field_value(document, field, this).is_some();
    if !fields_that_must_exist(&query).iter().all(there) {
        return false;
    }
    if let Some(filter) = &query.filter
        && !filter_matches(filter, document, this)
    {
        return false;
    }
    let orders = written_order(&query);
    // Where it stands to a cursor; none where the values do not say it.
    let against = |cursor: &Cursor| {
        for (value, order) in cursor.values.iter().zip(&orders) {
            let held = field_value(document, &order.field, this)?;
            let Operand::Value(value) = value else {
                return None;
            };
            let stands = directed(compare_values(&held, value), order.direction);
            if stands != Ordering::Equal {
                return Some(stands);
            }
        }
        Some(Ordering::Equal)
    };
    let within = |cursor: &Option<Cursor>, outside: Ordering, before: bool| {
        let stands = cursor
            .as_ref()
            .and_then(|it| Some((against(it)?, it.before)));
        stands.is_none_or(|(stands, is_before)| {
            stands != outside && (stands != Ordering::Equal || is_before == before)
        })
    };
    within(&query.start_at, Ordering::Less, true) && within(&query.end_at, Ordering::Greater, false)
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Document IDs in the order of UX-202: IDs of digits only first, by numeric value (of any
/// length; equal values by their text), then the others by their UTF-8 bytes.
#[must_use]
pub fn compare_ids(left: &str, right: &str) -> Ordering {
    match (is_digits(left), is_digits(right)) {
        (true, true) => {
            let left_value = left.trim_start_matches('0');
            let right_value = right.trim_start_matches('0');
            left_value
                .len()
                .cmp(&right_value.len())
                .then_with(|| left_value.cmp(right_value))
                .then_with(|| left.cmp(right))
        }
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => left.as_bytes().cmp(right.as_bytes()),
    }
}

fn directed(order: Ordering, direction: Direction) -> Ordering {
    match direction {
        Direction::Ascending => order,
        Direction::Descending => order.reverse(),
    }
}

/// Two documents by `keys`, the first key first (UX-202). A document that lacks a field comes
/// before every one that holds it, null included, in either direction: FireCraft's own rule,
/// which the view states. Values compare as [`compare_values`], IDs as [`compare_ids`].
#[must_use]
pub fn compare_documents(
    left: &Document,
    right: &Document,
    keys: &[SortKey],
    this: &DatabaseName,
) -> Ordering {
    for key in keys {
        let order = match &key.column {
            SortColumn::Id => directed(compare_ids(left.path.id(), right.path.id()), key.direction),
            SortColumn::Field(field) => {
                match (
                    field_value(left, field, this),
                    field_value(right, field, this),
                ) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Less,
                    (Some(_), None) => Ordering::Greater,
                    (Some(left), Some(right)) => {
                        directed(compare_values(&left, &right), key.direction)
                    }
                }
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

/// Sorts loaded documents by `keys` (UX-202, UX-103): stable, so documents equal under every key
/// keep the order they were loaded in.
pub fn sort_documents(documents: &mut [Document], keys: &[SortKey], this: &DatabaseName) {
    documents.sort_by(|left, right| compare_documents(left, right, keys, this));
}

/// The documents of `documents` that `filter` matches, in their order (FS-053).
#[must_use]
pub fn filter_documents<'a>(
    documents: &'a [Document],
    filter: &Filter,
    this: &DatabaseName,
) -> Vec<&'a Document> {
    documents
        .iter()
        .filter(|document| filter_matches(filter, document, this))
        .collect()
}
