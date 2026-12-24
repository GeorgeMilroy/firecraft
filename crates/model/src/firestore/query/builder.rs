//! The builder's rules that are logic: `starts with` and `between` (FS-206), the order a query
//! is sent and shown with (FS-044, FS-209), the fields a result must hold (FS-043), cursors
//! (FS-207), the document name as a value (FS-305, FS-303), parameters and asked values
//! (FS-057, FS-208) and when two runs are the same (FS-055).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::error::{Category, Error, ErrorCode};
use crate::firestore::{DatabaseName, Document, DocumentPath, FieldPath, Reference, Value};
use crate::json::Style;
use crate::literal::StaticText;

use super::json::write_query;
use super::local::field_value;
use super::model::{
    Condition, Cursor, Direction, FieldOperator, Filter, Operand, Order, ParentSegment, Query,
    Target, WhenEmpty, document_name_field, is_document_name, is_id_segment,
};

/// The code of a query that cannot be built or run as asked (FS-048's code, the one the rows
/// give a query refused before sending).
const QUERY_INVALID: ErrorCode = crate::error_code!("firestore.query_invalid");

pub(super) fn invalid(rule: StaticText) -> Error {
    Error::new(Category::InvalidInput, QUERY_INVALID).with_fact(crate::text!("rule"), rule)
}

// ---------------------------------------------------------------------------------------------
// FS-206.

/// The next code point after `character` that is not a surrogate; `None` after U+10FFFF.
fn next_code_point(character: char) -> Option<char> {
    let mut code = u32::from(character).checked_add(1)?;
    if (0xd800..0xe000).contains(&code) {
        code = 0xe000;
    }
    char::from_u32(code)
}

/// `s(p)` of FS-206: `prefix` with its last code point below U+10FFFF replaced by the next code
/// point that is not a surrogate, and the code points after it dropped; `None` when `prefix` is
/// empty or holds only U+10FFFF. Every string that starts with `prefix` is at least `prefix`
/// and below `s(prefix)` in UTF-8 byte order (KC-489), and no other is.
#[must_use]
pub fn prefix_successor(prefix: &str) -> Option<String> {
    let (index, character) = prefix
        .char_indices()
        .rev()
        .find(|(_, character)| *character != char::MAX)?;
    let mut out = prefix.get(..index)?.to_owned();
    out.push(next_code_point(character)?);
    Some(out)
}

/// **starts with** `prefix` on `field` (FS-206): `field >= prefix` and `field < s(prefix)`, or
/// only the first when there is no `s(prefix)`.
#[must_use]
pub fn starts_with(field: &FieldPath, prefix: &str) -> Vec<Condition> {
    let mut conditions = vec![Condition::field(
        field.clone(),
        FieldOperator::GreaterThanOrEqual,
        Value::String(prefix.to_owned()),
    )];
    if let Some(successor) = prefix_successor(prefix) {
        conditions.push(Condition::field(
            field.clone(),
            FieldOperator::LessThan,
            Value::String(successor),
        ));
    }
    conditions
}

/// **between** `low` and `high`, inclusive, on `field` (FS-206): `field >= low` and
/// `field <= high`.
#[must_use]
pub fn between(field: &FieldPath, low: Operand, high: Operand) -> [Condition; 2] {
    [
        Condition::field(field.clone(), FieldOperator::GreaterThanOrEqual, low),
        Condition::field(field.clone(), FieldOperator::LessThanOrEqual, high),
    ]
}

// ---------------------------------------------------------------------------------------------
// FS-044, FS-209, FS-043.

/// The order FireCraft sends with every page and the builder shows (FS-044, FS-209, KC-111):
/// the user's orders; then each field with an inequality condition (`<`, `<=`, `>`, `>=`,
/// `!=`, `not-in`, IS_NOT_NULL, IS_NOT_NAN) that they do not name, in lexicographic order of
/// the field path, segment by segment; then `__name__` unless already named; each added entry in
/// the direction of the last user order, or ascending when there is none.
#[must_use]
pub fn written_order(query: &Query) -> Vec<Order> {
    let mut orders = query.orders.clone();
    let direction = orders
        .last()
        .map_or(Direction::Ascending, |order| order.direction);
    let mut named: BTreeSet<FieldPath> = orders.iter().map(|order| order.field.clone()).collect();
    let inequalities: BTreeSet<&FieldPath> = query
        .conditions()
        .into_iter()
        .filter(|condition| condition.is_inequality())
        .map(Condition::field_path)
        .collect();
    for field in inequalities {
        // `__name__` comes last, after every inequality field, even when it has an inequality
        // of its own (FS-044, KC-111): it is added below.
        if !is_document_name(field) && named.insert(field.clone()) {
            orders.push(Order::new(field.clone(), direction));
        }
    }
    if let Some(name) = document_name_field()
        && !named.contains(&name)
    {
        orders.push(Order::new(name, direction));
    }
    orders
}

/// The orders FireCraft adds to the user's (FS-209 shows them; FS-207 makes them the user's).
#[must_use]
pub fn added_orders(query: &Query) -> Vec<Order> {
    written_order(query)
        .into_iter()
        .skip(query.orders.len())
        .collect()
}

/// The fields without which a document is not returned, which the builder states (FS-043,
/// KC-490): each field the user orders by, and each with a `!=` or `not-in` condition, in that
/// order, once each; the document name, which every document has, left out.
#[must_use]
pub fn fields_that_must_exist(query: &Query) -> Vec<FieldPath> {
    let mut out: Vec<FieldPath> = Vec::new();
    let ordered = query.orders.iter().map(|order| &order.field);
    let excluding = query
        .conditions()
        .into_iter()
        .filter_map(|condition| match condition {
            Condition::Field {
                field,
                op: FieldOperator::NotEqual | FieldOperator::NotIn,
                ..
            } => Some(field),
            _ => None,
        });
    for field in ordered.chain(excluding) {
        if !is_document_name(field) && !out.contains(field) {
            out.push(field.clone());
        }
    }
    out
}

/// The fields FS-044 adds to a projection so that each loaded document holds the values of
/// its cursor: every field of the written order the projection does not cover, but `__name__`. A
/// field inside a projected map is covered by it. Empty for a query without a projection.
#[must_use]
pub fn projection_additions(query: &Query) -> Vec<FieldPath> {
    let Some(fields) = query.projected_fields() else {
        return Vec::new();
    };
    let mut out: Vec<FieldPath> = Vec::new();
    for order in written_order(query) {
        if !is_document_name(&order.field)
            && !fields.iter().any(|field| holds(field, &order.field))
            && !out.contains(&order.field)
        {
            out.push(order.field);
        }
    }
    out
}

/// Whether `field` is `outer` or lies inside it.
fn holds(outer: &FieldPath, field: &FieldPath) -> bool {
    field.segments().starts_with(outer.segments())
}

/// The fields of [`projection_additions`] the view leaves out (FS-044, FS-045): each but one that
/// holds a projected field, since leaving that out would hide what the user asked for.
pub(super) fn hidden_additions(query: &Query) -> Vec<FieldPath> {
    let projected = query.projected_fields().unwrap_or_default();
    projection_additions(query)
        .into_iter()
        .filter(|added| !projected.iter().any(|field| holds(added, field)))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// FS-207.

/// The values of `document` for each of `orders`, the document name as a reference in `this`
/// database (FS-305).
///
/// # Errors
///
/// `firestore.query_invalid` with the rule `cursor_field_missing` when the document lacks one,
/// which a document the query returned never does (KC-490).
pub fn cursor_values(
    orders: &[Order],
    document: &Document,
    this: &DatabaseName,
) -> Result<Vec<Value>, Error> {
    orders
        .iter()
        .map(|order| {
            field_value(document, &order.field, this)
                .map(std::borrow::Cow::into_owned)
                .ok_or_else(|| invalid(crate::text!("cursor_field_missing")))
        })
        .collect()
}

/// **Start after this document** (FS-207): writes into the user's orders those FS-044 would
/// add, then sets a start-after cursor of the document's value of each order, its name last.
///
/// # Errors
///
/// As [`cursor_values`].
pub fn start_after_document(
    query: &mut Query,
    document: &Document,
    this: &DatabaseName,
) -> Result<(), Error> {
    let orders = written_order(query);
    let values = cursor_values(&orders, document, this)?;
    query.orders = orders;
    query.start_at = Some(Cursor {
        values: values.into_iter().map(Operand::Value).collect(),
        before: false,
    });
    Ok(())
}

/// What a change of the orders did to a cursor (FS-207), for the view to say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorChange {
    /// It kept every value, or there was none.
    #[default]
    Unchanged,
    /// It lost the values for the orders from the first one changed.
    Shortened,
    /// It lost every value and was removed.
    Removed,
}

/// What a change of the orders did to the start and the end cursor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CursorChanges {
    /// The start cursor.
    pub start: CursorChange,
    /// The end cursor.
    pub end: CursorChange,
}

fn trim_cursor(cursor: &mut Option<Cursor>, keep: usize) -> CursorChange {
    let Some(current) = cursor else {
        return CursorChange::Unchanged;
    };
    if current.values.len() <= keep {
        return CursorChange::Unchanged;
    }
    if keep == 0 {
        *cursor = None;
        return CursorChange::Removed;
    }
    current.values.truncate(keep);
    CursorChange::Shortened
}

/// Replaces the user's orders by `orders` (FS-207): each cursor keeps its values for the
/// orders before the first one changed (a field or a direction) and loses the rest, and a
/// cursor left with no value is removed.
pub fn set_orders(query: &mut Query, orders: Vec<Order>) -> CursorChanges {
    let keep = query
        .orders
        .iter()
        .zip(&orders)
        .take_while(|(old, new)| old == new)
        .count();
    let keep = if keep == query.orders.len() {
        usize::MAX
    } else {
        keep
    };
    query.orders = orders;
    CursorChanges {
        start: trim_cursor(&mut query.start_at, keep),
        end: trim_cursor(&mut query.end_at, keep),
    }
}

// ---------------------------------------------------------------------------------------------
// FS-305, FS-303.

/// The value of the document name the user entered (FS-305): in a collection query a document
/// ID, named under the query's collection; in a collection-group query the document's full
/// path below the database. Either becomes a reference in `this` database, never a string.
///
/// # Errors
///
/// `firestore.query_invalid` with the rule `document_name_invalid` for an ID that is empty or
/// holds `/`, a path that is not a document's, or a parent that still holds a wildcard.
pub fn document_name_value(
    this: &DatabaseName,
    target: &Target,
    entered: &str,
) -> Result<Value, Error> {
    let refused = || invalid(crate::text!("document_name_invalid"));
    let path = if target.all_descendants {
        DocumentPath::from_text(entered).ok_or_else(refused)?
    } else {
        if entered.is_empty() || entered.contains('/') {
            return Err(refused());
        }
        let mut segments = target
            .parent
            .iter()
            .map(|segment| match segment {
                ParentSegment::Id(id) => Some(id.clone()),
                ParentSegment::Wildcard(_) => None,
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(refused)?;
        segments.push(target.collection_id.clone());
        segments.push(entered.to_owned());
        DocumentPath::from_segments(segments).ok_or_else(refused)?
    };
    Ok(Value::Reference(Reference {
        database: this.clone(),
        path,
    }))
}

/// `value`, a document name or a list of them, moved into `database` (FS-303).
pub(super) fn rebase_value(value: &mut Value, database: &DatabaseName) {
    match value {
        Value::Reference(reference) => reference.database = database.clone(),
        Value::Array(items) => {
            for item in items {
                if let Value::Reference(reference) = item {
                    reference.database = database.clone();
                }
            }
        }
        _ => {}
    }
}

fn rebase_filter(filter: &mut Filter, database: &DatabaseName) {
    match filter {
        Filter::Condition(Condition::Field {
            field,
            operand: Operand::Value(value),
            ..
        }) if is_document_name(field) => rebase_value(value, database),
        Filter::Condition(_) => {}
        Filter::Group { filters, .. } => {
            for filter in filters {
                rebase_filter(filter, database);
            }
        }
    }
}

/// Whether `query` holds the name of a document: a condition on `__name__`, or a cursor with a value
/// at an order on it. In another database it means the document at the same path there (FS-303); of
/// another collection it means none.
#[must_use]
pub fn names_documents(query: &Query) -> bool {
    fn names(filter: &Filter) -> bool {
        match filter {
            Filter::Condition(condition) => is_document_name(condition.field_path()),
            Filter::Group { filters, .. } => filters.iter().any(names),
        }
    }
    let mut cursors = [&query.start_at, &query.end_at].into_iter().flatten();
    let by_name = |cursor: &Cursor| {
        let mut orders = query.orders.iter().take(cursor.values.len());
        orders.any(|order| is_document_name(&order.field))
    };
    query.filter.as_ref().is_some_and(names) || cursors.any(by_name)
}

/// `query` with each document name it holds, a reference in a condition on `__name__` or in a
/// cursor at an order on `__name__`, moved into `database`, every other reference left as it is
/// (FS-303), before it is sent to `database`.
#[must_use]
pub fn rebase_document_names(query: &Query, database: &DatabaseName) -> Query {
    let mut query = query.clone();
    if let Some(filter) = &mut query.filter {
        rebase_filter(filter, database);
    }
    let orders = query.orders.clone();
    for cursor in [&mut query.start_at, &mut query.end_at]
        .into_iter()
        .flatten()
    {
        for (value, order) in cursor.values.iter_mut().zip(&orders) {
            if let Operand::Value(Value::Reference(reference)) = value
                && is_document_name(&order.field)
            {
                reference.database = database.clone();
            }
        }
    }
    query
}

// ---------------------------------------------------------------------------------------------
// FS-057, FS-208, FS-055.

/// The values given when a query runs (FS-057): a value for each parameter, by name (one not
/// given is an empty answer), and an ID for each wildcard of the parent.
///
/// The values are a project's data: the `Debug` form gives counts only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Answers {
    /// The parameters' values.
    pub values: BTreeMap<String, Value>,
    /// The wildcards' IDs.
    pub wildcards: BTreeMap<String, String>,
}

impl fmt::Debug for Answers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Answers(<{} values>, <{} wildcards>)",
            self.values.len(),
            self.wildcards.len()
        )
    }
}

/// What to put in place of each parameter: its value, or nothing to drop what uses it.
type Resolved = BTreeMap<String, Option<Value>>;

/// A filter with its parameters replaced; `None` when every condition was dropped.
fn resolve_filter(filter: &Filter, resolved: &Resolved) -> Option<Filter> {
    match filter {
        Filter::Condition(Condition::Field {
            field,
            op,
            operand: Operand::Parameter(name),
        }) => resolved.get(name).cloned().flatten().map(|value| {
            Filter::Condition(Condition::Field {
                field: field.clone(),
                op: *op,
                operand: Operand::Value(value),
            })
        }),
        Filter::Condition(condition) => Some(Filter::Condition(condition.clone())),
        Filter::Group { op, filters } => {
            let kept: Vec<Filter> = filters
                .iter()
                .filter_map(|filter| resolve_filter(filter, resolved))
                .collect();
            (!kept.is_empty()).then_some(Filter::Group {
                op: *op,
                filters: kept,
            })
        }
    }
}

/// A cursor with its parameters replaced, cut before the first dropped one; `None` when no
/// value is left.
fn resolve_cursor(cursor: &Cursor, resolved: &Resolved) -> Option<Cursor> {
    let mut values = Vec::new();
    for value in &cursor.values {
        match value {
            Operand::Value(value) => values.push(Operand::Value(value.clone())),
            Operand::Parameter(name) => match resolved.get(name).cloned().flatten() {
                Some(value) => values.push(Operand::Value(value)),
                None => break,
            },
        }
    }
    (!values.is_empty()).then_some(Cursor {
        values,
        before: cursor.before,
    })
}

/// The runnable query of `query` with `answers` (FS-057, FS-208): each wildcard of the parent
/// replaced by its ID, each parameter by its value; a parameter left empty either refuses the
/// run or drops each condition that uses it (a group left empty goes too, and a cursor is cut
/// before it), as the parameter says. The result declares no parameter.
///
/// # Errors
///
/// `firestore.query_invalid` with the rule `wildcard_empty` (a wildcard without an ID, or one
/// that is not a segment), `parameter_empty` (an empty answer that is an error),
/// `parameter_unknown` (a parameter used but not declared, numbered among the parameters used)
/// or `parameter_type` (a value not of the parameter's type), with the fact `position`, the
/// parameter's or wildcard's number from 1. No name and no value.
pub fn resolve(query: &Query, answers: &Answers) -> Result<Query, Error> {
    let mut parent = Vec::with_capacity(query.target.parent.len());
    let mut wildcard_number: usize = 0;
    for segment in &query.target.parent {
        match segment {
            ParentSegment::Id(id) => parent.push(ParentSegment::Id(id.clone())),
            ParentSegment::Wildcard(name) => {
                wildcard_number = wildcard_number.saturating_add(1);
                let id = answers
                    .wildcards
                    .get(name)
                    // The ID as the user entered it, never the text of a parent.
                    .filter(|id| is_id_segment(id))
                    .cloned()
                    .ok_or_else(|| {
                        invalid(crate::text!("wildcard_empty"))
                            .with_fact(crate::text!("position"), wildcard_number)
                    })?;
                parent.push(ParentSegment::Id(id));
            }
        }
    }
    // A parameter used but not declared has no place among the declared ones: its position is
    // its number among the parameters the query uses, in the order they first appear,
    // conditions before cursors (FS-057).
    if let Some(index) = used_parameters(query)
        .iter()
        .position(|name| query.parameter(name).is_none())
    {
        return Err(invalid(crate::text!("parameter_unknown"))
            .with_fact(crate::text!("position"), index.saturating_add(1)));
    }
    let mut resolved = Resolved::new();
    for (index, parameter) in query.parameters.iter().enumerate() {
        let position = index.saturating_add(1);
        match answers.values.get(&parameter.name) {
            Some(value) if value.kind() == parameter.kind => {
                resolved.insert(parameter.name.clone(), Some(value.clone()));
            }
            Some(_) => {
                return Err(invalid(crate::text!("parameter_type"))
                    .with_fact(crate::text!("position"), position));
            }
            None if parameter.when_empty == WhenEmpty::DropCondition => {
                resolved.insert(parameter.name.clone(), None);
            }
            None => {
                return Err(invalid(crate::text!("parameter_empty"))
                    .with_fact(crate::text!("position"), position));
            }
        }
    }
    let mut out = query.clone();
    out.target.parent = parent;
    out.filter = query
        .filter
        .as_ref()
        .and_then(|filter| resolve_filter(filter, &resolved));
    out.start_at = query
        .start_at
        .as_ref()
        .and_then(|cursor| resolve_cursor(cursor, &resolved));
    out.end_at = query
        .end_at
        .as_ref()
        .and_then(|cursor| resolve_cursor(cursor, &resolved));
    out.parameters = Vec::new();
    Ok(out)
}

/// The names of the parameters `query` uses, each once, in the order they first appear in its
/// conditions and then its cursors.
fn used_parameters(query: &Query) -> Vec<&str> {
    let in_conditions = query
        .conditions()
        .into_iter()
        .filter_map(|condition| match condition {
            Condition::Field {
                operand: Operand::Parameter(name),
                ..
            } => Some(name.as_str()),
            _ => None,
        });
    let in_cursors = [&query.start_at, &query.end_at]
        .into_iter()
        .flatten()
        .flat_map(|cursor| &cursor.values)
        .filter_map(|value| match value {
            Operand::Parameter(name) => Some(name.as_str()),
            Operand::Value(_) => None,
        });
    let mut used: Vec<&str> = Vec::new();
    for name in in_conditions.chain(in_cursors) {
        if !used.contains(&name) {
            used.push(name);
        }
    }
    used
}

/// Whether two runs are the same for the history (FS-055): their query JSON, their parameter
/// values and their wildcard values are equal.
#[must_use]
pub fn same_run(
    left: &Query,
    left_answers: &Answers,
    right: &Query,
    right_answers: &Answers,
) -> bool {
    write_query(left, Style::Compact) == write_query(right, Style::Compact)
        && left_answers == right_answers
}
