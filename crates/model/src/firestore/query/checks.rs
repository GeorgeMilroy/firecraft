//! The checks before sending (FS-048, FS-047, FS-305, FS-042) and the disjunctive normal form
//! they count in (FS-049).
//!
//! The limits are those of KC-034 and KC-492. Google gives them for Standard edition: there a
//! violation is refused, and on Enterprise it is a warning the user may send past. The rules
//! that are not edition limits (a sixth aggregation, KC-460; a document name that is not a
//! reference, FS-305; a list operator without a list; an empty group; a query whose query JSON
//! would nest deeper or be longer than its reader takes, FS-042, FS-303; a parameter of the vector type, FS-303; a
//! limit, offset, `upTo` or cursor the query JSON cannot hold, FS-043, KC-460, KC-469) are
//! refused on every edition, so that a query that passes can always be saved and read again.
//!
//! Each value of an `in` or an `array-contains-any` counts as a disjunction of its own, because
//! Firestore takes these operators as shorthands for an OR of equalities (KC-628), and so the
//! condition counts once for each of them among the conditions of the normal form (KC-629).
//!
//! The checks are linear in the size of the query: the disjunctive normal form is counted
//! without being built, and built only for a query whose count is within its limit and which
//! has no empty group.

use std::collections::BTreeSet;

use crate::error::{Category, Error, ErrorCode};
use crate::firestore::{Edition, FieldPath, Value, check_field_name};
use crate::json::{self, Style};
use crate::literal::StaticText;

use super::builder::written_order;
use super::json::{MAX_LIMIT, MAX_QUERY_BYTES, MAX_QUERY_DEPTH, query_json};
use super::model::{
    AggregationFunction, Condition, FieldOperator, Filter, GroupOperator, Operand, Query,
    is_document_name,
};

/// The code of a query that breaks a rule before sending (FS-048, FS-047).
const QUERY_INVALID: ErrorCode = crate::error_code!("firestore.query_invalid");

/// The most values of `in` (KC-034).
pub const MAX_IN_VALUES: usize = 30;
/// The most values of `array-contains-any` (KC-034).
pub const MAX_ARRAY_CONTAINS_ANY_VALUES: usize = 30;
/// The most values of `not-in` (KC-034, KC-492).
pub const MAX_NOT_IN_VALUES: usize = 10;
/// The most disjunctions in disjunctive normal form (KC-034, KC-492).
pub const MAX_DISJUNCTIONS: u64 = 30;
/// The most fields with a range or inequality condition (KC-111, KC-492).
pub const MAX_INEQUALITY_FIELDS: usize = 10;
/// The most conditions in disjunctive normal form, plus orders as sent, plus the parent's depth
/// (KC-492).
pub const MAX_FILTERS_AND_ORDERS: u64 = 100;
/// The most aggregations of one request (KC-460, FS-047).
pub const MAX_AGGREGATIONS: usize = 5;

/// A rule of FS-048, FS-047 or FS-305.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum QueryRule {
    /// More than 30 values for `in`.
    InValues,
    /// More than 30 values for `array-contains-any`.
    ArrayContainsAnyValues,
    /// More than 10 values for `not-in`.
    NotInValues,
    /// More than 30 disjunctions in disjunctive normal form.
    Disjunctions,
    /// Two `array-contains` in one disjunction.
    ArrayContainsTwice,
    /// `array-contains` with `array-contains-any` in one disjunction.
    ArrayContainsWithAny,
    /// `not-in` with `!=`, `in` or `array-contains-any`.
    NotInCombined,
    /// `not-in` with an OR group.
    NotInWithOr,
    /// More than one `not-in` or `!=`, IS_NOT_NULL and IS_NOT_NAN counting as `!=`.
    NotEqualTwice,
    /// Range or inequality conditions on more than 10 fields.
    InequalityFields,
    /// More than 100 conditions in disjunctive normal form, orders as sent and parent depth.
    FiltersAndOrders,
    /// More than five aggregations (FS-047), on every edition.
    Aggregations,
    /// An alias that is no field name, or one used twice (KC-460), on every edition.
    AliasInvalid,
    /// A condition or a cursor on `__name__` whose value is not a reference (FS-305), on every
    /// edition.
    NameNotReference,
    /// `in`, `not-in` or `array-contains-any` whose value is not a list, on every edition.
    OperandNotList,
    /// A group with no condition, on every edition.
    GroupEmpty,
    /// Groups, or values, nested so deep that the query JSON would be deeper than the 64 levels
    /// its reader takes (FS-042, FS-303), on every edition.
    TooDeep,
    /// A query JSON longer than the 1 MiB its reader takes (FS-303), measured in its longer,
    /// indented form, on every edition.
    TooLarge,
    /// A parameter of the vector type, which FireCraft does not edit (FS-303, FS-094), on
    /// every edition.
    ParameterVector,
    /// A limit outside 1 to 1,000,000 (FS-043), on every edition.
    LimitRange,
    /// An offset beyond 32 bits (KC-469), on every edition.
    OffsetRange,
    /// A count's `upTo` below 1 (KC-460, KC-461), on every edition.
    UpToRange,
    /// A cursor with more values than the query has orders (KC-469, FS-303), on every edition.
    CursorTooLong,
}

impl QueryRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::InValues => crate::text!("in_values"),
            Self::ArrayContainsAnyValues => crate::text!("array_contains_any_values"),
            Self::NotInValues => crate::text!("not_in_values"),
            Self::Disjunctions => crate::text!("disjunctions"),
            Self::ArrayContainsTwice => crate::text!("array_contains_twice"),
            Self::ArrayContainsWithAny => crate::text!("array_contains_with_any"),
            Self::NotInCombined => crate::text!("not_in_combined"),
            Self::NotInWithOr => crate::text!("not_in_with_or"),
            Self::NotEqualTwice => crate::text!("not_equal_twice"),
            Self::InequalityFields => crate::text!("inequality_fields"),
            Self::FiltersAndOrders => crate::text!("filters_and_orders"),
            Self::Aggregations => crate::text!("aggregations"),
            Self::AliasInvalid => crate::text!("alias_invalid"),
            Self::NameNotReference => crate::text!("name_not_reference"),
            Self::OperandNotList => crate::text!("operand_not_list"),
            Self::GroupEmpty => crate::text!("group_empty"),
            Self::TooDeep => crate::text!("too_deep"),
            Self::TooLarge => crate::text!("too_large"),
            Self::ParameterVector => crate::text!("parameter_vector"),
            Self::LimitRange => crate::text!("limit_range"),
            Self::OffsetRange => crate::text!("offset_range"),
            Self::UpToRange => crate::text!("up_to_range"),
            Self::CursorTooLong => crate::text!("cursor_too_long"),
        }
    }

    /// Whether Google gives the rule as a Standard-edition limit (KC-492), which an Enterprise
    /// database shows as a warning (FS-048).
    #[must_use]
    pub const fn is_edition_limit(self) -> bool {
        !matches!(
            self,
            Self::Aggregations
                | Self::AliasInvalid
                | Self::NameNotReference
                | Self::OperandNotList
                | Self::GroupEmpty
                | Self::TooDeep
                | Self::TooLarge
                | Self::ParameterVector
                | Self::LimitRange
                | Self::OffsetRange
                | Self::UpToRange
                | Self::CursorTooLong
        )
    }
}

/// One rule a query breaks: the rule, the condition it is about (from 1, in the order of
/// [`Filter::conditions`]) with its operator, and the count against its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QueryViolation {
    /// The rule.
    pub rule: QueryRule,
    /// The condition, from 1, when the rule is about one.
    pub condition: Option<usize>,
    /// Its operator, when the rule is about a condition.
    pub operator: Option<StaticText>,
    /// What the query has, when the rule counts.
    pub found: Option<u64>,
    /// The limit, when the rule counts.
    pub limit: Option<u64>,
}

impl QueryViolation {
    const fn of(rule: QueryRule) -> Self {
        Self {
            rule,
            condition: None,
            operator: None,
            found: None,
            limit: None,
        }
    }

    const fn counted(rule: QueryRule, found: u64, limit: u64) -> Self {
        Self {
            found: Some(found),
            limit: Some(limit),
            ..Self::of(rule)
        }
    }

    fn at(mut self, index: usize, condition: &Condition) -> Self {
        self.condition = Some(index.saturating_add(1));
        self.operator = Some(condition.symbol());
        self
    }

    /// `InvalidInput` with `firestore.query_invalid`, naming the rule, the condition by its
    /// number and operator, and the count and limit (FS-048). No field and no value (SEC-091).
    #[must_use]
    pub fn to_error(&self) -> Error {
        let mut error = Error::new(Category::InvalidInput, QUERY_INVALID)
            .with_fact(crate::text!("rule"), self.rule.name());
        if let Some(condition) = self.condition {
            error = error.with_fact(crate::text!("condition"), condition);
        }
        if let Some(operator) = self.operator {
            error = error.with_fact(crate::text!("operator"), operator);
        }
        if let Some(found) = self.found {
            error = error.with_fact(crate::text!("found"), found);
        }
        if let Some(limit) = self.limit {
            error = error.with_fact(crate::text!("limit"), limit);
        }
        error
    }
}

fn to_u64(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

// ---------------------------------------------------------------------------------------------
// Disjunctive normal form (FS-049).

/// How many disjunctions `condition` stands for: one for each value of an `in` or an
/// `array-contains-any` (KC-628), at least one; one for any other condition, a `not-in` included,
/// which stands for an AND, and for a list still to be answered.
fn condition_disjunctions(condition: &Condition) -> u64 {
    match condition {
        Condition::Field {
            op: FieldOperator::In | FieldOperator::ArrayContainsAny,
            operand,
            ..
        } => to_u64(list_len(operand).unwrap_or(1)).max(1),
        Condition::Field { .. } | Condition::Unary { .. } => 1,
    }
}

/// The number of disjunctions of `filter` in disjunctive normal form, as Firestore counts them
/// (KC-628), without building it: a condition is one, or one for each value of an `in` or an
/// `array-contains-any`, an OR group the sum of its filters', an AND group the product. Saturates at
/// `u64::MAX`.
#[must_use]
pub fn disjunction_count(filter: &Filter) -> u64 {
    match filter {
        Filter::Condition(condition) => condition_disjunctions(condition),
        Filter::Group {
            op: GroupOperator::Or,
            filters,
        } => filters.iter().fold(0_u64, |sum, filter| {
            sum.saturating_add(disjunction_count(filter))
        }),
        Filter::Group {
            op: GroupOperator::And,
            filters,
        } => filters.iter().fold(1_u64, |product, filter| {
            product.saturating_mul(disjunction_count(filter))
        }),
    }
}

/// The number of conditions of `filter` in disjunctive normal form, summed over its
/// disjunctions as [`disjunction_count`] counts them, without building it. Saturates at `u64::MAX`.
#[must_use]
pub fn dnf_condition_count(filter: &Filter) -> u64 {
    // (disjunctions, conditions) of each filter; for an AND of A and B the conditions are
    // conditions(A)·disjunctions(B) + conditions(B)·disjunctions(A).
    fn walk(filter: &Filter) -> (u64, u64) {
        match filter {
            Filter::Condition(condition) => {
                let count = condition_disjunctions(condition);
                (count, count)
            }
            Filter::Group {
                op: GroupOperator::Or,
                filters,
            } => filters.iter().map(walk).fold((0, 0), |(d, c), (fd, fc)| {
                (d.saturating_add(fd), c.saturating_add(fc))
            }),
            Filter::Group {
                op: GroupOperator::And,
                filters,
            } => filters.iter().map(walk).fold((1, 0), |(d, c), (fd, fc)| {
                (
                    d.saturating_mul(fd),
                    c.saturating_mul(fd).saturating_add(fc.saturating_mul(d)),
                )
            }),
        }
    }
    walk(filter).1
}

/// The number of disjunctions of `filter` in disjunctive normal form with each empty group
/// and each condition counted as one: never below what building the form takes at any step, since no factor of
/// zero can hide the size of the products before it. Saturates at `u64::MAX`.
fn building_bound(filter: &Filter) -> u64 {
    match filter {
        Filter::Condition(_) => 1,
        Filter::Group { filters, .. } if filters.is_empty() => 1,
        Filter::Group {
            op: GroupOperator::Or,
            filters,
        } => filters.iter().fold(0_u64, |sum, filter| {
            sum.saturating_add(building_bound(filter))
        }),
        Filter::Group {
            op: GroupOperator::And,
            filters,
        } => filters.iter().fold(1_u64, |product, filter| {
            product.saturating_mul(building_bound(filter))
        }),
    }
}

#[cfg(test)]
thread_local! {
    /// The disjunctions joined while building normal forms on this thread, for the tests that
    /// show the checks never build a large one.
    pub(super) static JOINED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `filter` in disjunctive normal form: a list of disjunctions, each the conditions that must
/// all hold. An empty list matches nothing (an empty OR); a disjunction with no condition
/// matches every document (an empty AND). An `in` or an `array-contains-any` stays one condition,
/// where [`disjunction_count`] counts its values. It is built in full: use [`disjunction_count`],
/// never below its length unless a group is empty, first to bound it.
#[must_use]
pub fn disjunctive_normal_form(filter: &Filter) -> Vec<Vec<&Condition>> {
    match filter {
        Filter::Condition(condition) => vec![vec![condition]],
        Filter::Group {
            op: GroupOperator::Or,
            filters,
        } => filters.iter().flat_map(disjunctive_normal_form).collect(),
        Filter::Group {
            op: GroupOperator::And,
            filters,
        } => filters.iter().fold(vec![Vec::new()], |product, filter| {
            let terms = disjunctive_normal_form(filter);
            product
                .iter()
                .flat_map(|left| {
                    terms.iter().map(move |right| {
                        #[cfg(test)]
                        JOINED.with(|joined| joined.set(joined.get().saturating_add(1)));
                        let mut joined = left.clone();
                        joined.extend(right.iter().copied());
                        joined
                    })
                })
                .collect()
        }),
    }
}

// ---------------------------------------------------------------------------------------------
// The checks.

fn list_len(operand: &Operand) -> Option<usize> {
    match operand {
        Operand::Value(Value::Array(items)) => Some(items.len()),
        _ => None,
    }
}

fn has_empty_group(filter: &Filter) -> bool {
    match filter {
        Filter::Condition(_) => false,
        Filter::Group { filters, .. } => filters.is_empty() || filters.iter().any(has_empty_group),
    }
}

fn condition_violations(conditions: &[&Condition], out: &mut Vec<QueryViolation>) {
    for (index, condition) in conditions.iter().copied().enumerate() {
        let Condition::Field { field, op, operand } = condition else {
            continue;
        };
        if op.takes_list() {
            match (operand, list_len(operand)) {
                (Operand::Parameter(_), _) => {}
                (_, None) => {
                    out.push(QueryViolation::of(QueryRule::OperandNotList).at(index, condition))
                }
                (_, Some(count)) => {
                    let (rule, limit) = match op {
                        FieldOperator::In => (QueryRule::InValues, MAX_IN_VALUES),
                        FieldOperator::NotIn => (QueryRule::NotInValues, MAX_NOT_IN_VALUES),
                        _ => (
                            QueryRule::ArrayContainsAnyValues,
                            MAX_ARRAY_CONTAINS_ANY_VALUES,
                        ),
                    };
                    if count > limit {
                        out.push(
                            QueryViolation::counted(rule, to_u64(count), to_u64(limit))
                                .at(index, condition),
                        );
                    }
                }
            }
        }
        if is_document_name(field) && !name_operand_is_reference(*op, operand) {
            out.push(QueryViolation::of(QueryRule::NameNotReference).at(index, condition));
        }
    }
}

/// Whether the value of a condition on `__name__` is a reference, or a list of references for
/// a list operator; a parameter is checked once resolved.
fn name_operand_is_reference(op: FieldOperator, operand: &Operand) -> bool {
    match operand {
        Operand::Parameter(_) => true,
        Operand::Value(Value::Reference(_)) => !op.takes_list(),
        Operand::Value(Value::Array(items)) if op.takes_list() => {
            items.iter().all(|item| matches!(item, Value::Reference(_)))
        }
        Operand::Value(_) => false,
    }
}

fn combination_violations(
    filter: &Filter,
    conditions: &[&Condition],
    out: &mut Vec<QueryViolation>,
) {
    let not_in = conditions.iter().position(|condition| {
        matches!(
            condition,
            Condition::Field {
                op: FieldOperator::NotIn,
                ..
            }
        )
    });
    if let Some(at) = not_in
        && let Some(condition) = conditions.get(at)
    {
        let combined = conditions.iter().any(|other| {
            matches!(
                other,
                Condition::Field {
                    op: FieldOperator::NotEqual
                        | FieldOperator::In
                        | FieldOperator::ArrayContainsAny,
                    ..
                }
            )
        });
        if combined {
            out.push(QueryViolation::of(QueryRule::NotInCombined).at(at, condition));
        }
        if filter.has_or() {
            out.push(QueryViolation::of(QueryRule::NotInWithOr).at(at, condition));
        }
    }
    let not_equal: Vec<usize> = conditions
        .iter()
        .enumerate()
        .filter(|(_, condition)| condition.is_not_equal_kind())
        .map(|(index, _)| index)
        .collect();
    if let [_, second, ..] = not_equal.as_slice()
        && let Some(condition) = conditions.get(*second)
    {
        out.push(
            QueryViolation::counted(QueryRule::NotEqualTwice, to_u64(not_equal.len()), 1)
                .at(*second, condition),
        );
    }
    let fields: BTreeSet<&FieldPath> = conditions
        .iter()
        .filter(|condition| condition.is_inequality())
        .map(|condition| condition.field_path())
        .collect();
    if fields.len() > MAX_INEQUALITY_FIELDS {
        out.push(QueryViolation::counted(
            QueryRule::InequalityFields,
            to_u64(fields.len()),
            to_u64(MAX_INEQUALITY_FIELDS),
        ));
    }
}

fn disjunction_violations(
    filter: &Filter,
    conditions: &[&Condition],
    out: &mut Vec<QueryViolation>,
) {
    let count = disjunction_count(filter);
    if count > MAX_DISJUNCTIONS {
        out.push(QueryViolation::counted(
            QueryRule::Disjunctions,
            count,
            MAX_DISJUNCTIONS,
        ));
    }
    // The per-disjunction rules are checked on a form small enough to build (FS-048 stays
    // linear). An empty group, refused on its own, would multiply its size by zero.
    if has_empty_group(filter) || building_bound(filter) > MAX_DISJUNCTIONS {
        return;
    }
    let number = |wanted: &Condition| {
        conditions
            .iter()
            .position(|condition| std::ptr::eq(*condition, wanted))
            .unwrap_or(0)
    };
    let mut seen = BTreeSet::new();
    for disjunction in disjunctive_normal_form(filter) {
        let array_contains: Vec<&Condition> = disjunction
            .iter()
            .copied()
            .filter(|condition| {
                matches!(
                    condition,
                    Condition::Field {
                        op: FieldOperator::ArrayContains,
                        ..
                    }
                )
            })
            .collect();
        let any = disjunction.iter().copied().find(|condition| {
            matches!(
                condition,
                Condition::Field {
                    op: FieldOperator::ArrayContainsAny,
                    ..
                }
            )
        });
        if let [_, second, ..] = array_contains.as_slice() {
            let at = number(second);
            if seen.insert((QueryRule::ArrayContainsTwice, at)) {
                out.push(QueryViolation::of(QueryRule::ArrayContainsTwice).at(at, second));
            }
        }
        if let (false, Some(any)) = (array_contains.is_empty(), any) {
            let at = number(any);
            if seen.insert((QueryRule::ArrayContainsWithAny, at)) {
                out.push(QueryViolation::of(QueryRule::ArrayContainsWithAny).at(at, any));
            }
        }
    }
}

fn aggregation_violations(query: &Query, out: &mut Vec<QueryViolation>) {
    if query.aggregations.len() > MAX_AGGREGATIONS {
        out.push(QueryViolation::counted(
            QueryRule::Aggregations,
            to_u64(query.aggregations.len()),
            to_u64(MAX_AGGREGATIONS),
        ));
    }
    let mut aliases = BTreeSet::new();
    for aggregation in &query.aggregations {
        if let Some(alias) = &aggregation.alias
            && (check_field_name(alias).is_err() || !aliases.insert(alias.as_str()))
        {
            out.push(QueryViolation::of(QueryRule::AliasInvalid));
        }
    }
}

/// The positions of the orders FS-044 sends that are `__name__`, among the user's orders: a
/// cursor value there must be a reference (FS-305).
fn cursor_violations(query: &Query, out: &mut Vec<QueryViolation>) {
    for cursor in [&query.start_at, &query.end_at].into_iter().flatten() {
        let wrong = cursor.values.iter().zip(&query.orders).any(|(value, order)| {
            is_document_name(&order.field)
                && matches!(value, Operand::Value(value) if !matches!(value, Value::Reference(_)))
        });
        if wrong {
            out.push(QueryViolation::of(QueryRule::NameNotReference));
        }
    }
}

/// The deepest nesting of `value` as the JSON reader counts it: an object or an array is one
/// level more than the deepest value it holds, anything else none.
fn json_depth(value: &json::Value) -> usize {
    match value {
        json::Value::Array(items) => items
            .iter()
            .map(json_depth)
            .max()
            .unwrap_or(0)
            .saturating_add(1),
        json::Value::Object(members) => members
            .iter()
            .map(|(_, value)| json_depth(value))
            .max()
            .unwrap_or(0)
            .saturating_add(1),
        _ => 0,
    }
}

/// The rules that keep a query within what its query JSON can hold (FS-042, FS-303, FS-043,
/// KC-460, KC-469), so that whatever passes can be saved and read back as the same query.
fn form_violations(query: &Query, out: &mut Vec<QueryViolation>) {
    if query
        .limit
        .is_some_and(|limit| !(1..=MAX_LIMIT).contains(&limit))
    {
        out.push(QueryViolation::of(QueryRule::LimitRange));
    }
    if query
        .offset
        .is_some_and(|offset| i32::try_from(offset).is_err())
    {
        out.push(QueryViolation::of(QueryRule::OffsetRange));
    }
    let below_one = query.aggregations.iter().any(|aggregation| {
        matches!(
            aggregation.function,
            AggregationFunction::Count { up_to: Some(bound) } if bound < 1
        )
    });
    if below_one {
        out.push(QueryViolation::of(QueryRule::UpToRange));
    }
    let too_long = [&query.start_at, &query.end_at]
        .into_iter()
        .flatten()
        .any(|cursor| cursor.values.len() > query.orders.len());
    if too_long {
        out.push(QueryViolation::of(QueryRule::CursorTooLong));
    }
    if query
        .parameters
        .iter()
        .any(|parameter| parameter.kind == crate::firestore::Kind::Vector)
    {
        out.push(QueryViolation::of(QueryRule::ParameterVector));
    }
    // Measured on the form the query JSON writes, so that a deep value counts as deep groups
    // do (FS-042).
    let written = query_json(query);
    let depth = json_depth(&written);
    if depth > MAX_QUERY_DEPTH {
        out.push(QueryViolation::counted(
            QueryRule::TooDeep,
            to_u64(depth),
            to_u64(MAX_QUERY_DEPTH),
        ));
    }
    // The indented form is the longer of the two that are written (FS-303).
    let length = json::write(&written, Style::Indented).len();
    if length > MAX_QUERY_BYTES {
        out.push(QueryViolation::counted(
            QueryRule::TooLarge,
            to_u64(length),
            to_u64(MAX_QUERY_BYTES),
        ));
    }
}

/// Every rule of FS-048, FS-047, FS-305 and FS-042 that `query` breaks, in the order of the
/// rows.
#[must_use]
pub fn query_violations(query: &Query) -> Vec<QueryViolation> {
    let mut out = Vec::new();
    let conditions = query.conditions();
    if let Some(filter) = &query.filter {
        if has_empty_group(filter) {
            out.push(QueryViolation::of(QueryRule::GroupEmpty));
        }
        condition_violations(&conditions, &mut out);
        disjunction_violations(filter, &conditions, &mut out);
        combination_violations(filter, &conditions, &mut out);
    }
    let total = query
        .filter
        .as_ref()
        .map_or(0, dnf_condition_count)
        .saturating_add(to_u64(written_order(query).len()))
        .saturating_add(to_u64(query.target.parent_depth()));
    if total > MAX_FILTERS_AND_ORDERS {
        out.push(QueryViolation::counted(
            QueryRule::FiltersAndOrders,
            total,
            MAX_FILTERS_AND_ORDERS,
        ));
    }
    cursor_violations(query, &mut out);
    aggregation_violations(query, &mut out);
    form_violations(query, &mut out);
    out
}

/// The check of FS-048 before sending to a database of `edition` (Standard when it is not
/// known): the first violation refused as [`QueryViolation::to_error`]; or, when every
/// violation is an edition limit and the database is Enterprise, the violations to show as
/// warnings, empty when there are none.
///
/// # Errors
///
/// `InvalidInput` with `firestore.query_invalid`, naming the rule and the condition.
pub fn check_query(query: &Query, edition: Edition) -> Result<Vec<QueryViolation>, Error> {
    let violations = query_violations(query);
    let refused = violations
        .iter()
        .find(|violation| edition == Edition::Standard || !violation.rule.is_edition_limit());
    match refused {
        Some(violation) => Err(violation.to_error()),
        None => Ok(violations),
    }
}
