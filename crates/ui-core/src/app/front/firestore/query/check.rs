//! What a written query asks, and what is still wrong with it, each problem at its part
//! (FS-048). Nothing is sent to find out.

use std::collections::BTreeSet;

use firecraft_i18n::tr;
use firecraft_model::firestore::query::{
    Aggregation, AggregationFunction, Condition, Cursor, FieldOperator, Filter, GroupOperator,
    MAX_LIMIT, Operand, ParentSegment, Query, QueryRule, QueryViolation, Target, added_orders,
    between, document_name_value, fields_that_must_exist, is_parameter_name, query_violations,
    starts_with,
};
use firecraft_model::firestore::{DatabaseName, Edition, FieldPath, Kind, Value};

use super::form::{
    Compared, ConditionForm, CursorForm, Form, Function, Group, Node, Operator, PartId, is_name,
    order_of,
};
use crate::app::front::firestore::spot::Spot;
use crate::data_views::editors::Draft;
use crate::data_views::rows::path_error;
use crate::data_views::value::inert;
use crate::wire;

/// The part a problem is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    /// The collection, or the document below which a group is read.
    Source,
    /// The field of a condition or an order, or a field that is returned.
    Field(PartId),
    Value(PartId),
    Group(PartId),
    Limit,
    Offset,
    /// The JSON text, at the byte that is meant when there is one.
    Text(Option<usize>),
    /// The query as a whole.
    Whole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// A part that is still to be filled in.
    Missing,
    Wrong,
    /// The database may refuse it: it can be sent all the same (FS-048, on Enterprise).
    Warning,
}

/// One thing that is wrong, in words that name no value.
#[derive(Clone, PartialEq, Eq)]
pub struct Problem {
    pub at: At,
    pub severity: Severity,
    pub message: String,
}

impl std::fmt::Debug for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("problem"))
            .field(wire!("at"), &self.at)
            .field(wire!("severity"), &self.severity)
            .finish_non_exhaustive()
    }
}

/// What a form or a text stands for.
#[derive(Clone, Default)]
pub struct Checked {
    /// The query; none while a part is missing or wrong.
    pub query: Option<Query>,
    pub problems: Vec<Problem>,
    /// The place the query reads, when it is not the one of the tab.
    pub elsewhere: Option<Spot>,
}

impl std::fmt::Debug for Checked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("checked"))
            .field(wire!("query"), &self.query)
            .field(wire!("problems"), &self.problems)
            .finish_non_exhaustive()
    }
}

impl Checked {
    /// The query, when it can be sent from the tab it is written in.
    #[must_use]
    pub fn runnable(&self) -> Option<&Query> {
        self.query.as_ref().filter(|_| self.refusal().is_none())
    }

    /// The first reason why the query cannot be sent.
    #[must_use]
    pub fn refusal(&self) -> Option<&Problem> {
        let mut all = self.problems.iter();
        all.find(|problem| problem.severity != Severity::Warning)
    }

    pub fn at(&self, at: At) -> impl Iterator<Item = &Problem> {
        self.problems.iter().filter(move |problem| problem.at == at)
    }

    /// What the user should know of the query before running it, in sentences.
    #[must_use]
    pub fn notes(&self, edition: Edition) -> Vec<String> {
        let Some(query) = &self.query else {
            return Vec::new();
        };
        let names = |fields: Vec<FieldPath>| {
            let names: Vec<String> = fields.iter().map(|it| inert(&it.format()).0).collect();
            names.join(", ")
        };
        let mut notes = Vec::new();
        let must_exist = fields_that_must_exist(query);
        if !must_exist.is_empty() {
            notes.push(tr!(
                one: "Documents without the field {fields} are not returned.",
                other: "Documents without one of the fields {fields} are not returned.",
                count = must_exist.len(),
                fields = names(must_exist)
            ));
        }
        if query.conditions().iter().any(|it| it.is_inequality()) {
            let added = added_orders(query);
            if !added.is_empty() {
                let descending = added
                    .first()
                    .is_some_and(|it| it.direction != Default::default());
                let fields = names(added.into_iter().map(|order| order.field).collect());
                notes.push(if descending {
                    tr!("Then ordered by {fields}, descending.", fields = fields)
                } else {
                    tr!("Then ordered by {fields}, ascending.", fields = fields)
                });
                if edition == Edition::Enterprise {
                    notes.push(tr!(
                        "The order of an Enterprise database is not stable without the document \
                         ID, so FireCraft always sends it."
                    ));
                }
            }
        }
        if query.offset.is_some_and(|offset| offset > 0) {
            notes.push(tr!("Each document skipped is billed as a read."));
        }
        notes
    }
}

/// The number that `text` writes; none when it is empty.
fn number(text: &str) -> Option<Result<u32, ()>> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.parse().map_err(|_| ()))
}

struct Reads<'a> {
    this: &'a DatabaseName,
    edition: Edition,
    target: Option<Target>,
    out: Checked,
    /// The conditions, in the order the model counts them.
    conditions: Vec<PartId>,
}

impl Reads<'_> {
    fn add(&mut self, at: At, severity: Severity, message: String) {
        let problem = Problem {
            at,
            severity,
            message,
        };
        // Both ends of a range can lack the same.
        if !self.out.problems.contains(&problem) {
            self.out.problems.push(problem);
        }
    }

    fn field(&mut self, id: PartId, text: &str) -> Option<FieldPath> {
        let text = text.trim();
        if text.is_empty() {
            self.add(At::Field(id), Severity::Missing, tr!("Enter a field."));
            return None;
        }
        match FieldPath::parse(text) {
            Ok(path) => Some(path),
            Err(error) => {
                let message = path_error(error.rule, error.at);
                self.add(At::Field(id), Severity::Wrong, message);
                None
            }
        }
    }

    fn filter(&mut self, group: &Group, outermost: bool) -> Option<Filter> {
        if group.nodes.is_empty() {
            if !outermost {
                let message = tr!("Add a condition, or remove the group.");
                self.add(At::Group(group.id), Severity::Missing, message);
            }
            return None;
        }
        let mut filters = Vec::with_capacity(group.nodes.len());
        for node in &group.nodes {
            let filter = match node {
                Node::Group(inner) => self.filter(inner, false),
                Node::Condition(condition) => {
                    let of = self.condition(condition).unwrap_or_default();
                    let mut of: Vec<Filter> = of.into_iter().map(Filter::Condition).collect();
                    // The model counts each, and all of them are of this one.
                    self.conditions.extend(of.iter().map(|_| condition.id));
                    if of.len() > 1 && group.op == GroupOperator::And {
                        filters.append(&mut of);
                        continue;
                    }
                    if of.len() > 1 {
                        Some(Filter::group(GroupOperator::And, of))
                    } else {
                        of.pop()
                    }
                }
            };
            filters.extend(filter);
        }
        if outermost && filters.len() == 1 {
            return filters.pop();
        }
        Some(Filter::group(group.op, filters))
    }

    /// What `form` is written as: one condition, or for a range the two of it (FS-206).
    fn condition(&mut self, form: &ConditionForm) -> Option<Vec<Condition>> {
        let field = self.field(form.id, &form.field);
        let op = match form.operator {
            Operator::Is(op) => return Some(vec![Condition::Unary { field: field?, op }]),
            Operator::Compares(op) => op,
            Operator::StartsWith if form.is_on_id() => {
                let message = tr!(
                    "Only a text can be compared by its start. Use between for the document ID."
                );
                self.add(At::Value(form.id), Severity::Wrong, message);
                return None;
            }
            Operator::StartsWith => {
                let Some(Draft::String(text)) = form.compared.draft() else {
                    let message = tr!("Only a text can be compared by its start.");
                    self.add(At::Value(form.id), Severity::Wrong, message);
                    return None;
                };
                return Some(starts_with(&field?, text));
            }
            Operator::Between => {
                let low = form.compared.draft().and_then(|it| self.value(form, it));
                let high = self.value(form, &form.until);
                return Some(between(&field?, low?.into(), high?.into()).into());
            }
        };
        let operand = match &form.compared {
            Compared::Value(draft) => Operand::Value(self.value(form, draft)?),
            Compared::Asked { name } => {
                if !is_parameter_name(name) {
                    let message = tr!(
                        "Name the value with letters, digits and _, not beginning with a digit."
                    );
                    self.add(At::Value(form.id), Severity::Wrong, message);
                }
                Operand::Parameter(name.clone())
            }
        };
        Some(vec![Condition::Field {
            field: field?,
            op,
            operand,
        }])
    }

    /// The start or the end of `form`, each value with its order (FS-207).
    fn cursor(&mut self, form: &Form, cursor: Option<&CursorForm>) -> Option<Cursor> {
        let cursor = cursor?;
        let mut orders = form.orders.iter();
        let values = cursor.values.iter().map(|value| {
            let on_id = orders.next().is_some_and(|it| is_name(&it.field.text));
            match &value.compared {
                Compared::Value(draft) => self
                    .read(At::Value(value.id), draft, on_id)
                    .map(Operand::Value),
                Compared::Asked { name } => Some(Operand::Parameter(name.clone())),
            }
        });
        // Each says what is wrong with it.
        let values: Vec<Option<Operand>> = values.collect();
        let values: Option<Vec<Operand>> = values.into_iter().collect();
        Some(Cursor {
            values: values?,
            before: cursor.before,
        })
    }

    fn value(&mut self, form: &ConditionForm, draft: &Draft) -> Option<Value> {
        let at = At::Value(form.id);
        if form.operator.takes_list() && matches!(draft, Draft::Array(items) if items.is_empty()) {
            let message = tr!("Add at least one value to the list.");
            self.add(at, Severity::Missing, message);
            return None;
        }
        self.read(at, draft, form.is_on_id())
    }

    fn read(&mut self, at: At, draft: &Draft, on_id: bool) -> Option<Value> {
        if on_id {
            return match draft {
                Draft::Array(items) => {
                    let ids: Option<Vec<Value>> =
                        items.iter().map(|item| self.name(at, item)).collect();
                    ids.map(Value::Array)
                }
                one => self.name(at, one),
            };
        }
        if is_unfilled(draft) {
            self.add(at, Severity::Missing, tr!("Enter a value."));
            return None;
        }
        match draft.value(self.this, self.edition) {
            Ok(value) => Some(value),
            Err(error) => {
                let place = error.path.text();
                let message = if place.is_empty() {
                    error.message
                } else {
                    let place = inert(&place).0;
                    tr!("{place}: {message}", place = place, message = error.message)
                };
                self.add(at, Severity::Wrong, message);
                None
            }
        }
    }

    /// The document that `draft` names by its ID, or by its path in a collection group (FS-305).
    fn name(&mut self, at: At, draft: &Draft) -> Option<Value> {
        let group = self.target.as_ref().is_some_and(|it| it.all_descendants);
        let text = match draft {
            // A space at its start or end is a part of an ID.
            Draft::String(text) => text.as_str(),
            Draft::Reference { .. } => return draft.value(self.this, self.edition).ok(),
            _ => "",
        };
        if text.trim().is_empty() {
            let message = if group {
                tr!("Enter the path of a document, such as users/ada.")
            } else {
                tr!("Enter the ID of a document.")
            };
            self.add(at, Severity::Missing, message);
            return None;
        }
        let value = document_name_value(self.this, self.target.as_ref()?, text).ok();
        if value.is_none() {
            let message = if group {
                tr!("A collection group needs the path of a document, such as users/ada.")
            } else {
                tr!("This cannot be the ID of a document in this collection.")
            };
            self.add(at, Severity::Wrong, message);
        } else if text.trim() != text {
            let message = tr!("There is a space at the start or the end.");
            self.add(at, Severity::Warning, message);
        }
        value
    }

    fn violation(&mut self, violation: &QueryViolation) {
        let severity = if self.edition == Edition::Enterprise && violation.rule.is_edition_limit() {
            Severity::Warning
        } else {
            Severity::Wrong
        };
        let of = violation
            .condition
            .and_then(|at| self.conditions.get(at.checked_sub(1)?).copied());
        let at = match (violation.rule, of) {
            (QueryRule::LimitRange, _) => At::Limit,
            (QueryRule::OffsetRange, _) => At::Offset,
            (_, Some(id)) => At::Value(id),
            _ => At::Whole,
        };
        self.add(at, severity, rule_words(violation));
    }
}

/// Whether nothing was typed where a value cannot be without text.
pub(in crate::app::front::firestore) fn is_unfilled(draft: &Draft) -> bool {
    match draft {
        Draft::Integer(text) | Draft::Double(text) | Draft::Timestamp(text) => {
            text.trim().is_empty()
        }
        Draft::Reference { path, .. } => path.trim().is_empty(),
        Draft::GeoPoint {
            latitude,
            longitude,
        } => latitude.trim().is_empty() || longitude.trim().is_empty(),
        _ => false,
    }
}

/// What a broken rule means, in words (FS-048).
#[must_use]
pub fn rule_words(violation: &QueryViolation) -> String {
    let found = violation.found.unwrap_or_default().to_string();
    let limit = violation.limit.unwrap_or_default().to_string();
    let too_many = |operator: FieldOperator| {
        tr!(
            "The list has {found} values; {operator} takes at most {limit}.",
            found = found,
            operator = operator.symbol().as_str(),
            limit = limit
        )
    };
    match violation.rule {
        QueryRule::InValues => too_many(FieldOperator::In),
        QueryRule::ArrayContainsAnyValues => too_many(FieldOperator::ArrayContainsAny),
        QueryRule::NotInValues => too_many(FieldOperator::NotIn),
        QueryRule::Disjunctions => tr!(
            "The query comes to {found} alternatives; Firestore takes at most {limit}. Each \
             value of in and array-contains-any counts as one.",
            found = found,
            limit = limit
        ),
        QueryRule::ArrayContainsTwice => {
            tr!("Only one array-contains can apply at a time. Join them with OR.")
        }
        QueryRule::ArrayContainsWithAny => {
            tr!("array-contains and array-contains-any cannot apply together. Join them with OR.")
        }
        QueryRule::NotInCombined => {
            tr!("not-in cannot be used with !=, in or array-contains-any.")
        }
        QueryRule::NotInWithOr => tr!("not-in cannot be used in a query with an OR group."),
        QueryRule::NotEqualTwice => {
            tr!("A query takes one not-in or != at most; is not null and is not NaN count as !=.")
        }
        QueryRule::InequalityFields => tr!(
            "{found} fields have a range or an inequality; Firestore takes at most {limit}.",
            found = found,
            limit = limit
        ),
        QueryRule::FiltersAndOrders => tr!(
            "The conditions of all alternatives and the orders come to {found}; Firestore takes \
             at most {limit}.",
            found = found,
            limit = limit
        ),
        QueryRule::Aggregations => tr!("At most five calculations can run at once."),
        QueryRule::AliasInvalid => tr!("The name of a calculation is not valid or used twice."),
        QueryRule::NameNotReference => tr!("The document ID is compared with an ID only."),
        QueryRule::OperandNotList => tr!("This operator takes a list."),
        QueryRule::GroupEmpty => tr!("Add a condition, or remove the group."),
        QueryRule::TooDeep => tr!("The groups or a value are nested too deep."),
        QueryRule::TooLarge => tr!("The query is larger than 1 MiB."),
        QueryRule::ParameterVector => tr!("A vector cannot be asked for."),
        QueryRule::LimitRange => tr!("Enter a whole number from 1 to 1,000,000."),
        QueryRule::OffsetRange => tr!("Enter a whole number."),
        QueryRule::UpToRange => tr!("A count goes up to 1 document at least."),
        QueryRule::CursorTooLong => tr!("The start or the end names more values than orders."),
    }
}

/// What `form` asks at `spot`, checked against the limits of `edition`, unless it is `local`:
/// asked of the loaded documents alone.
#[must_use]
pub fn check(
    form: &Form,
    spot: &Spot,
    this: &DatabaseName,
    edition: Edition,
    local: bool,
) -> Checked {
    let mut reads = Reads {
        this,
        edition,
        target: None,
        out: Checked::default(),
        conditions: Vec::new(),
    };
    reads.target = if form.all_named {
        let parent = form.parent.as_str();
        let segments: Option<Vec<ParentSegment>> = if parent.trim().is_empty() {
            Some(Vec::new())
        } else {
            parent.split('/').map(ParentSegment::parse).collect()
        };
        segments.and_then(|parent| Target::group(parent, spot.id()))
    } else {
        collection_at(spot)
    };
    if form.all_named && !form.parent.trim().is_empty() && form.parent.trim() != form.parent {
        let message = tr!("There is a space at the start or the end.");
        reads.add(At::Source, Severity::Warning, message);
    }
    if reads.target.is_none() {
        let message = tr!("Enter the path of a document, such as users/ada, or nothing.");
        reads.add(At::Source, Severity::Wrong, message);
    }
    let filter = reads.filter(form.root(), true);
    let mut orders = Vec::with_capacity(form.orders.len());
    for order in &form.orders {
        if reads.field(order.field.id, &order.field.text).is_some() {
            orders.extend(order_of(order));
        }
    }
    let mut fields = Vec::with_capacity(form.fields.len());
    for field in &form.fields {
        fields.extend(reads.field(field.id, &field.text));
    }
    let mut aggregations = Vec::with_capacity(form.aggregations.len());
    for aggregation in &form.aggregations {
        let id = aggregation.field.id;
        let mut field = || reads.field(id, &aggregation.field.text);
        let function = match aggregation.function {
            Function::Count => Some(AggregationFunction::Count {
                up_to: aggregation.up_to,
            }),
            Function::Sum => field().map(AggregationFunction::Sum),
            Function::Average => field().map(AggregationFunction::Average),
        };
        aggregations.extend(function.map(|function| Aggregation {
            alias: aggregation.alias.clone(),
            function,
        }));
    }
    let start_at = reads.cursor(form, form.start_at.as_ref());
    let end_at = reads.cursor(form, form.end_at.as_ref());
    let limit = number(&form.limit);
    if limit.is_some_and(|it| !it.is_ok_and(|it| (1..=MAX_LIMIT).contains(&it))) {
        let message = tr!("Enter a whole number from 1 to 1,000,000.");
        reads.add(At::Limit, Severity::Wrong, message);
    }
    let offset = number(&form.offset);
    if offset.is_some_and(|it| it.is_err()) {
        reads.add(At::Offset, Severity::Wrong, tr!("Enter a whole number."));
    }
    let query = reads.target.clone().map(|target| Query {
        filter,
        orders,
        start_at,
        end_at,
        offset: offset.and_then(Result::ok),
        limit: limit.and_then(Result::ok),
        projection: (!fields.is_empty()).then_some(fields),
        parameters: form.parameters.clone(),
        aggregations,
        ..Query::new(target)
    });
    let query = query.map(without_unused);
    if let Some(query) = query.filter(|_| reads.out.refusal().is_none()) {
        if !local {
            for violation in query_violations(&query) {
                reads.violation(&violation);
            }
        }
        reads.out.query = Some(query);
    }
    reads.out
}

/// `query` without the declarations that nothing in it uses: one that declares more than it asks
/// for is refused (FS-057).
pub(super) fn without_unused(mut query: Query) -> Query {
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut note = |operand: &Operand| {
        if let Operand::Parameter(name) = operand {
            used.insert(name.clone());
        }
    };
    for condition in query.conditions() {
        if let Condition::Field { operand, .. } = condition {
            note(operand);
        }
    }
    for cursor in [&query.start_at, &query.end_at].into_iter().flatten() {
        cursor.values.iter().for_each(&mut note);
    }
    query.parameters.retain(|it| used.contains(&it.name));
    query
}

/// Whether `query` reads one collection whose place is asked for when it runs. The parts of a
/// tab stand for the tab's own collection, so such a query is written as JSON.
#[must_use]
pub fn asks_where(query: &Query) -> bool {
    !query.target.all_descendants && !query.target.wildcards().is_empty()
}

/// The collection at `spot`, whose IDs are what they are and never a wildcard.
pub(in crate::app::front::firestore) fn collection_at(spot: &Spot) -> Option<Target> {
    let mut segments: Vec<ParentSegment> = spot
        .path()?
        .split('/')
        .map(|id| ParentSegment::Id(id.to_owned()))
        .collect();
    let ParentSegment::Id(collection_id) = segments.pop()? else {
        return None;
    };
    let target = Target {
        parent: segments,
        collection_id,
        all_descendants: false,
    };
    target.is_well_formed().then_some(target)
}

/// The place whose tab `query` belongs to, when that is not `spot`.
#[must_use]
pub fn elsewhere(query: &Query, spot: &Spot) -> Option<Spot> {
    let database = query.database.as_ref();
    let database = database.filter(|database| **database != spot.database);
    let id = &query.target.collection_id;
    let path = if query.target.all_descendants {
        (spot.id() != id).then(|| id.clone())
    } else {
        let mut path: Vec<String> = Vec::new();
        for segment in &query.target.parent {
            path.push(match segment {
                ParentSegment::Id(id) => id.clone(),
                // Asked for when the query runs: no tab stands for it.
                ParentSegment::Wildcard(_) => return None,
            });
        }
        path.push(id.clone());
        Some(path.join("/")).filter(|path| spot.path() != Some(path))
    };
    if database.is_none() && path.is_none() {
        return None;
    }
    let mut there = spot.clone();
    if let Some(database) = database {
        there.database.clone_from(database);
    }
    Some(match path {
        Some(path) => there.at(path),
        None => there,
    })
}

/// The types a value of a condition can be given here (FS-041); a vector is not one.
pub const KINDS: [Kind; 11] = [
    Kind::String,
    Kind::Integer,
    Kind::Double,
    Kind::Boolean,
    Kind::Timestamp,
    Kind::Reference,
    Kind::GeoPoint,
    Kind::Bytes,
    Kind::Null,
    Kind::Array,
    Kind::Map,
];
