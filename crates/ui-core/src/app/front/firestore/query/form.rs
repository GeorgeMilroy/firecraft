//! A query as it is being written: conditions in groups, orders and the rest, each part with the
//! text the user typed, so that a half-written part stays as it is.
//!
//! Every part has a number of its own, never given twice by one builder, by which the view and
//! the problems name it.

use firecraft_i18n::tr;
use firecraft_model::firestore::query::{
    AggregationFunction, Condition, Cursor, Direction, FieldOperator, Filter, GroupOperator,
    Operand, Order, Parameter, ParentSegment, Query, UnaryOperator, is_document_name,
};
use firecraft_model::firestore::{DatabaseName, FieldPath, Kind, Value};

use crate::data_views::editors::{Draft, blank};
use crate::wire;

/// The number of a part of the form.
pub type PartId = u64;

/// An operator of a condition (FS-040).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Compares(FieldOperator),
    /// A text that begins with the value: written as the range of those texts (FS-206).
    StartsWith,
    /// From one value to another, both included: written as two conditions (FS-206).
    Between,
    Is(UnaryOperator),
}

impl Operator {
    /// Every operator, the most used first.
    pub const ALL: [Self; 16] = [
        Self::Compares(FieldOperator::Equal),
        Self::Compares(FieldOperator::NotEqual),
        Self::Compares(FieldOperator::LessThan),
        Self::Compares(FieldOperator::LessThanOrEqual),
        Self::Compares(FieldOperator::GreaterThan),
        Self::Compares(FieldOperator::GreaterThanOrEqual),
        Self::Between,
        Self::StartsWith,
        Self::Compares(FieldOperator::ArrayContains),
        Self::Compares(FieldOperator::ArrayContainsAny),
        Self::Compares(FieldOperator::In),
        Self::Compares(FieldOperator::NotIn),
        Self::Is(UnaryOperator::IsNull),
        Self::Is(UnaryOperator::IsNotNull),
        Self::Is(UnaryOperator::IsNan),
        Self::Is(UnaryOperator::IsNotNan),
    ];

    /// The operator as the builder writes it: the symbol of the query language, or the words of
    /// one that takes no value.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Compares(op) => op.symbol().as_str().to_owned(),
            Self::StartsWith => tr!("starts with"),
            Self::Between => tr!("between"),
            Self::Is(UnaryOperator::IsNull) => tr!("is null"),
            Self::Is(UnaryOperator::IsNotNull) => tr!("is not null"),
            Self::Is(UnaryOperator::IsNan) => tr!("is NaN"),
            Self::Is(UnaryOperator::IsNotNan) => tr!("is not NaN"),
        }
    }

    #[must_use]
    pub const fn takes_value(self) -> bool {
        !matches!(self, Self::Is(_))
    }

    /// Whether its value can be asked for when the query runs: one that is written as others are
    /// needs its values for that.
    #[must_use]
    pub const fn can_ask(self) -> bool {
        matches!(self, Self::Compares(_))
    }

    #[must_use]
    pub const fn takes_list(self) -> bool {
        matches!(self, Self::Compares(op) if op.takes_list())
    }
}

/// What a condition compares with.
#[derive(Clone, PartialEq)]
pub enum Compared {
    Value(Draft),
    /// A value that is asked for when the query runs, under this name (FS-057).
    Asked {
        name: String,
    },
}

impl Compared {
    #[must_use]
    pub const fn draft(&self) -> Option<&Draft> {
        match self {
            Self::Value(draft) => Some(draft),
            Self::Asked { .. } => None,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct ConditionForm {
    pub id: PartId,
    /// The field path as it is typed; `__name__` is the document's ID (FS-305).
    pub field: String,
    pub operator: Operator,
    pub compared: Compared,
    /// The end of a range; kept, and not used, by any other operator.
    pub until: Draft,
}

/// The value of an order that a cursor starts or ends at.
#[derive(Clone, PartialEq)]
pub struct CursorValue {
    pub id: PartId,
    pub compared: Compared,
}

/// Where the documents start or end (FS-207).
#[derive(Clone, PartialEq)]
pub struct CursorForm {
    /// A value for each of the first orders, in their order.
    pub values: Vec<CursorValue>,
    /// It is just before the document with these values, not just after it.
    pub before: bool,
}

impl ConditionForm {
    /// Whether the condition is on the document's ID.
    #[must_use]
    pub fn is_on_id(&self) -> bool {
        is_name(&self.field)
    }
}

#[derive(Clone, PartialEq)]
pub struct Group {
    pub id: PartId,
    pub op: GroupOperator,
    pub nodes: Vec<Node>,
}

#[derive(Clone, PartialEq)]
pub enum Node {
    Condition(ConditionForm),
    Group(Group),
}

impl Node {
    #[must_use]
    pub const fn id(&self) -> PartId {
        match self {
            Self::Condition(condition) => condition.id,
            Self::Group(group) => group.id,
        }
    }
}

/// A field that is typed: one that is returned, or one that orders.
#[derive(Clone, PartialEq, Eq)]
pub struct FieldForm {
    pub id: PartId,
    pub text: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct OrderForm {
    pub field: FieldForm,
    pub direction: Direction,
}

/// What is calculated of the documents (FS-047).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Count,
    Sum,
    Average,
}

impl Function {
    pub const ALL: [Self; 3] = [Self::Count, Self::Sum, Self::Average];

    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Count => tr!("Count"),
            Self::Sum => tr!("Sum of"),
            Self::Average => tr!("Average of"),
        }
    }
}

/// One count, sum or average.
#[derive(Clone, PartialEq, Eq)]
pub struct AggregationForm {
    /// Its field; a count has none, and keeps what was typed.
    pub field: FieldForm,
    pub function: Function,
    /// What a query that came as JSON says further.
    pub alias: Option<String>,
    pub up_to: Option<i64>,
}

/// Whether `text` names the document's ID.
#[must_use]
pub fn is_name(text: &str) -> bool {
    FieldPath::parse(text.trim()).is_ok_and(|path| is_document_name(&path))
}

/// See the module documentation.
#[derive(Clone, PartialEq)]
pub struct Form {
    /// Every collection with this ID is read, not this one alone (FS-046).
    pub all_named: bool,
    /// The document below which they are read; empty for the whole database.
    pub parent: String,
    root: Group,
    pub orders: Vec<OrderForm>,
    pub limit: String,
    pub offset: String,
    /// The fields that are returned; none for every field (FS-045).
    pub fields: Vec<FieldForm>,
    pub start_at: Option<CursorForm>,
    pub end_at: Option<CursorForm>,
    /// A change of the orders took values of a cursor away (FS-207).
    cursors_cut: bool,
    pub aggregations: Vec<AggregationForm>,
    pub(super) parameters: Vec<Parameter>,
    /// How a condition asked before it was given the name of another one.
    pub(super) asked_before: Vec<(PartId, Parameter)>,
    last: PartId,
}

/// Counts only: what is typed is the project's data (SEC-091).
impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("query"))
            .field(wire!("conditions"), &self.conditions().len())
            .field(wire!("orders"), &self.orders.len())
            .finish_non_exhaustive()
    }
}

/// Finds the group that holds the part `id`, and where in it.
fn holder(group: &mut Group, id: PartId) -> Option<(&mut Group, usize)> {
    if let Some(at) = group.nodes.iter().position(|node| node.id() == id) {
        return Some((group, at));
    }
    group.nodes.iter_mut().find_map(|node| match node {
        Node::Group(inner) => holder(inner, id),
        Node::Condition(_) => None,
    })
}

fn group_mut(group: &mut Group, id: PartId) -> Option<&mut Group> {
    if group.id == id {
        return Some(group);
    }
    group.nodes.iter_mut().find_map(|node| match node {
        Node::Group(inner) => group_mut(inner, id),
        Node::Condition(_) => None,
    })
}

fn condition_mut(group: &mut Group, id: PartId) -> Option<&mut ConditionForm> {
    group.nodes.iter_mut().find_map(|node| match node {
        Node::Condition(condition) => (condition.id == id).then_some(condition),
        Node::Group(inner) => condition_mut(inner, id),
    })
}

fn collect<'a>(group: &'a Group, out: &mut Vec<&'a ConditionForm>) {
    for node in &group.nodes {
        match node {
            Node::Condition(condition) => out.push(condition),
            Node::Group(inner) => collect(inner, out),
        }
    }
}

const fn other(op: GroupOperator) -> GroupOperator {
    match op {
        GroupOperator::And => GroupOperator::Or,
        GroupOperator::Or => GroupOperator::And,
    }
}

impl Default for Form {
    fn default() -> Self {
        Self::after(0)
    }
}

impl Form {
    /// An empty form whose parts are numbered after `last`.
    #[must_use]
    pub fn after(last: PartId) -> Self {
        let id = last.saturating_add(1);
        Self {
            all_named: false,
            parent: String::new(),
            root: Group {
                id,
                op: GroupOperator::And,
                nodes: Vec::new(),
            },
            orders: Vec::new(),
            limit: String::new(),
            offset: String::new(),
            fields: Vec::new(),
            start_at: None,
            end_at: None,
            cursors_cut: false,
            aggregations: Vec::new(),
            parameters: Vec::new(),
            asked_before: Vec::new(),
            last: id,
        }
    }

    /// `query` as a form over `this` database, its parts numbered after `last`.
    #[must_use]
    pub fn of(query: &Query, this: &DatabaseName, last: PartId) -> Self {
        let mut form = Self::after(last);
        form.all_named = query.target.all_descendants;
        if form.all_named {
            form.parent = query.target.parent_text();
        }
        form.parameters.clone_from(&query.parameters);
        let home = (!query.target.all_descendants).then(|| {
            let parent = query.target.parent.iter().map(|segment| match segment {
                ParentSegment::Id(id) | ParentSegment::Wildcard(id) => id.as_str(),
            });
            let ids: Vec<&str> = parent
                .chain([query.target.collection_id.as_str()])
                .collect();
            ids.join("/")
        });
        let reader = Reads {
            this,
            home: home.as_deref(),
        };
        match &query.filter {
            None => {}
            Some(Filter::Group { op, filters }) => {
                form.root.op = *op;
                form.root.nodes = form.nodes_of(filters, &reader);
            }
            Some(one) => form.root.nodes = form.nodes_of(std::slice::from_ref(one), &reader),
        }
        for order in &query.orders {
            let field = form.field_form(order.field.format());
            form.orders.push(OrderForm {
                field,
                direction: order.direction,
            });
        }
        let number = |number: Option<u32>| number.map(|it| it.to_string()).unwrap_or_default();
        form.limit = number(query.limit);
        form.offset = number(query.offset);
        for field in query.projected_fields().unwrap_or_default() {
            let field = form.field_form(field.format());
            form.fields.push(field);
        }
        form.start_at = form.cursor_of(query.start_at.as_ref(), &query.orders, &reader);
        form.end_at = form.cursor_of(query.end_at.as_ref(), &query.orders, &reader);
        for aggregation in &query.aggregations {
            let (function, field, up_to) = match &aggregation.function {
                AggregationFunction::Count { up_to } => (Function::Count, String::new(), *up_to),
                AggregationFunction::Sum(field) => (Function::Sum, field.format(), None),
                AggregationFunction::Average(field) => (Function::Average, field.format(), None),
            };
            let field = form.field_form(field);
            form.aggregations.push(AggregationForm {
                field,
                function,
                alias: aggregation.alias.clone(),
                up_to,
            });
        }
        form
    }

    fn cursor_of(
        &mut self,
        cursor: Option<&Cursor>,
        orders: &[Order],
        reads: &Reads<'_>,
    ) -> Option<CursorForm> {
        let cursor = cursor?;
        let mut orders = orders.iter();
        let values = cursor.values.iter().map(|operand| {
            let order = orders.next();
            let on_id = order.is_some_and(|order| is_document_name(&order.field));
            CursorValue {
                id: self.number(),
                compared: match operand {
                    Operand::Value(value) => Compared::Value(reads.draft(value, on_id)),
                    Operand::Parameter(name) => Compared::Asked { name: name.clone() },
                },
            }
        });
        Some(CursorForm {
            values: values.collect(),
            before: cursor.before,
        })
    }

    fn nodes_of(&mut self, filters: &[Filter], reads: &Reads<'_>) -> Vec<Node> {
        filters
            .iter()
            .map(|filter| match filter {
                Filter::Group { op, filters } => Node::Group(Group {
                    id: self.number(),
                    op: *op,
                    nodes: self.nodes_of(filters, reads),
                }),
                Filter::Condition(condition) => {
                    let field = condition.field_path().format();
                    let on_id = is_document_name(condition.field_path());
                    let (operator, compared) = match condition {
                        Condition::Unary { op, .. } => {
                            (Operator::Is(*op), Compared::Value(text_draft()))
                        }
                        Condition::Field { op, operand, .. } => (
                            Operator::Compares(*op),
                            match operand {
                                Operand::Value(value) => Compared::Value(reads.draft(value, on_id)),
                                Operand::Parameter(name) => Compared::Asked { name: name.clone() },
                            },
                        ),
                    };
                    Node::Condition(ConditionForm {
                        id: self.number(),
                        field,
                        operator,
                        compared,
                        until: text_draft(),
                    })
                }
            })
            .collect()
    }

    fn number(&mut self) -> PartId {
        self.last = self.last.saturating_add(1);
        self.last
    }

    /// Empties every value that is compared with, for the user to fill in: nothing is asked for
    /// with what is left (UX-213).
    pub(super) fn blank_values(&mut self) {
        fn blank_in(group: &mut Group) {
            for node in &mut group.nodes {
                match node {
                    Node::Group(inner) => blank_in(inner),
                    Node::Condition(condition) if condition.operator.takes_value() => {
                        condition.compared = Compared::Value(if condition.operator.takes_list() {
                            Draft::Array(Vec::new())
                        } else if condition.is_on_id() {
                            text_draft()
                        } else {
                            // An empty text is a value; an empty number is none.
                            Draft::Integer(String::new())
                        });
                        condition.until = text_draft();
                    }
                    Node::Condition(_) => {}
                }
            }
        }
        blank_in(&mut self.root);
    }

    /// The highest number given so far.
    #[must_use]
    pub const fn last(&self) -> PartId {
        self.last
    }

    fn field_form(&mut self, text: String) -> FieldForm {
        FieldForm {
            id: self.number(),
            text,
        }
    }

    // ----- looking ------------------------------------------------------------------------------

    /// The group that holds every condition.
    #[must_use]
    pub const fn root(&self) -> &Group {
        &self.root
    }

    /// The conditions, in the order they are written (FS-048).
    #[must_use]
    pub fn conditions(&self) -> Vec<&ConditionForm> {
        let mut all = Vec::new();
        collect(&self.root, &mut all);
        all
    }

    /// Whether nothing is asked but the whole collection.
    #[must_use]
    pub fn is_plain(&self) -> bool {
        self.root.nodes.is_empty()
            && self.orders.is_empty()
            && self.fields.is_empty()
            && self.limit.trim().is_empty()
            && self.offset.trim().is_empty()
            && !self.all_named
            && self.start_at.is_none()
            && self.end_at.is_none()
            && self.aggregations.is_empty()
    }

    #[must_use]
    pub const fn cursors_cut(&self) -> bool {
        self.cursors_cut
    }

    // ----- writing ------------------------------------------------------------------------------

    pub(super) fn condition_mut(&mut self, id: PartId) -> Option<&mut ConditionForm> {
        condition_mut(&mut self.root, id)
    }

    /// Adds an empty condition at the end of the group `to`, and gives its number.
    pub fn add_condition(&mut self, to: PartId) -> Option<PartId> {
        let id = self.number();
        let group = group_mut(&mut self.root, to)?;
        group.nodes.push(Node::Condition(empty_condition(id)));
        Some(id)
    }

    /// Adds a group with one empty condition at the end of the group `to`, and gives the number
    /// of the condition.
    pub fn add_group(&mut self, to: PartId) -> Option<PartId> {
        let (inner, id) = (self.number(), self.number());
        let group = group_mut(&mut self.root, to)?;
        let op = other(group.op);
        group.nodes.push(Node::Group(Group {
            id: inner,
            op,
            nodes: vec![Node::Condition(empty_condition(id))],
        }));
        Some(id)
    }

    pub fn set_group(&mut self, id: PartId, op: GroupOperator) {
        if let Some(group) = group_mut(&mut self.root, id) {
            group.op = op;
        }
    }

    /// Takes the part `id` out, and the groups that it leaves empty. Gives the part that is now
    /// in its place, or before it.
    pub fn remove(&mut self, id: PartId) -> Option<PartId> {
        let (group, at) = holder(&mut self.root, id)?;
        group.nodes.remove(at);
        if group.nodes.is_empty() {
            let emptied = group.id;
            return if emptied == self.root.id {
                None
            } else {
                self.remove(emptied)
            };
        }
        group
            .nodes
            .get(at)
            .or_else(|| group.nodes.last())
            .map(Node::id)
    }

    /// Puts the part `id` into a group of its own, of the other kind than the one it is in.
    pub fn wrap(&mut self, id: PartId) -> Option<PartId> {
        let number = self.number();
        let (group, at) = holder(&mut self.root, id)?;
        let op = other(group.op);
        let node = group.nodes.remove(at);
        group.nodes.insert(
            at,
            Node::Group(Group {
                id: number,
                op,
                nodes: vec![node],
            }),
        );
        Some(number)
    }

    /// Puts what the group `id` holds in its place.
    pub fn unwrap_group(&mut self, id: PartId) {
        let Some((group, at)) = holder(&mut self.root, id) else {
            return;
        };
        match group.nodes.remove(at) {
            Node::Group(inner) => {
                group.nodes.splice(at..at, inner.nodes);
            }
            node @ Node::Condition(_) => group.nodes.insert(at, node),
        }
    }

    /// Moves the part `id` out of its group, to just after it.
    pub fn move_out(&mut self, id: PartId) {
        let outermost = self.root.id;
        let Some((group, at)) = holder(&mut self.root, id) else {
            return;
        };
        let from = group.id;
        if from == outermost {
            return;
        }
        let node = group.nodes.remove(at);
        let empty = group.nodes.is_empty();
        if let Some((outer, place)) = holder(&mut self.root, from) {
            let after = if empty {
                outer.nodes.remove(place);
                place
            } else {
                place.saturating_add(1)
            };
            outer.nodes.insert(after, node);
        }
    }

    /// Moves the part `id` into the group just before it.
    pub fn move_in(&mut self, id: PartId) {
        let Some((group, at)) = holder(&mut self.root, id) else {
            return;
        };
        let before = at.checked_sub(1);
        if before.is_some_and(|it| matches!(group.nodes.get(it), Some(Node::Group(_)))) {
            let node = group.nodes.remove(at);
            if let Some(Node::Group(inner)) = before.and_then(|it| group.nodes.get_mut(it)) {
                inner.nodes.push(node);
            }
        }
    }

    /// Moves the part `id` one place `up` or down among those of its group.
    pub fn shift(&mut self, id: PartId, up: bool) {
        if let Some((group, at)) = holder(&mut self.root, id) {
            shift(&mut group.nodes, at, up);
        }
    }

    /// Where the part `id` is: how many groups are around it, its place in its group, how many
    /// there are, and whether a group is just before it.
    #[must_use]
    pub fn place_of(&self, id: PartId) -> Option<Place> {
        fn find(group: &Group, id: PartId, depth: usize) -> Option<Place> {
            if let Some(at) = group.nodes.iter().position(|node| node.id() == id) {
                let before = at.checked_sub(1).and_then(|it| group.nodes.get(it));
                return Some(Place {
                    depth,
                    at,
                    of: group.nodes.len(),
                    after_group: matches!(before, Some(Node::Group(_))),
                });
            }
            group.nodes.iter().find_map(|node| match node {
                Node::Group(inner) => find(inner, id, depth.saturating_add(1)),
                Node::Condition(_) => None,
            })
        }
        find(&self.root, id, 0)
    }

    pub fn set_field(&mut self, id: PartId, text: &str) {
        if let Some(condition) = condition_mut(&mut self.root, id) {
            let was = condition.is_on_id();
            text.clone_into(&mut condition.field);
            // The document's ID is typed as it is, whatever type was chosen before (FS-305).
            if condition.is_on_id() && !was {
                let list = condition.operator.takes_list();
                if let Compared::Value(draft) = &mut condition.compared {
                    *draft = as_ids(draft, list);
                }
                condition.until = as_ids(&condition.until, false);
            }
        }
        self.suit_asked(id);
    }

    /// Sets the operator of the condition `id`. A list keeps its first value for an operator
    /// that takes one, and one value becomes the first of a list.
    pub fn set_operator(&mut self, id: PartId, operator: Operator) {
        let Some(condition) = condition_mut(&mut self.root, id) else {
            return;
        };
        let (had, has) = (condition.operator.takes_list(), operator.takes_list());
        condition.operator = operator;
        let asks = matches!(condition.compared, Compared::Asked { .. });
        if asks && operator.takes_value() && !operator.can_ask() {
            condition.compared = Compared::Value(text_draft());
            self.forget_unused();
            return;
        }
        let Compared::Value(draft) = &mut condition.compared else {
            self.suit_asked(id);
            return;
        };
        if has && !had {
            let first = std::mem::replace(draft, Draft::Null);
            let untouched = matches!(&first, Draft::String(text) if text.is_empty());
            *draft = Draft::Array(if untouched { Vec::new() } else { vec![first] });
        } else if had && !has && operator.takes_value() {
            let first = match draft {
                Draft::Array(items) if !items.is_empty() => items.remove(0),
                _ => text_draft(),
            };
            *draft = first;
        }
        if operator == Operator::StartsWith && !matches!(draft, Draft::String(_)) {
            *draft = as_ids(draft, false);
        }
        let is_blank = matches!(&condition.until, Draft::String(text) if text.is_empty());
        if operator == Operator::Between && is_blank {
            condition.until = emptied(draft);
        }
    }

    /// Sets the end of the range of the condition `id`.
    pub fn set_until(&mut self, id: PartId, given: Draft) {
        if let Some(condition) = condition_mut(&mut self.root, id) {
            condition.until = given;
        }
    }

    const fn cursor_mut(&mut self, end: bool) -> &mut Option<CursorForm> {
        if end {
            &mut self.end_at
        } else {
            &mut self.start_at
        }
    }

    /// Has the documents start, or `end`, at a value of the next order that has none there yet:
    /// an empty one of the type `kind`. Gives its number.
    pub fn add_cursor_value(
        &mut self,
        end: bool,
        kind: Option<Kind>,
        this: &DatabaseName,
    ) -> Option<PartId> {
        let id = self.number();
        let held = self
            .cursor_mut(end)
            .as_ref()
            .map_or(0, |it| it.values.len());
        let order = self.orders.get(held)?;
        let kind = kind.filter(|kind| *kind != Kind::Null && !is_name(&order.field.text));
        let draft = kind.and_then(|kind| blank(kind, this));
        let cursor = self.cursor_mut(end).get_or_insert_with(|| CursorForm {
            values: Vec::new(),
            before: !end,
        });
        cursor.values.push(CursorValue {
            id,
            compared: Compared::Value(draft.unwrap_or_else(text_draft)),
        });
        self.cursors_cut = false;
        Some(id)
    }

    /// Takes the last value of the start, or of the `end`, away. Gives the one before it.
    pub fn drop_cursor_value(&mut self, end: bool) -> Option<PartId> {
        let cursor = self.cursor_mut(end);
        let held = cursor.as_mut()?;
        held.values.pop();
        let last = held.values.last().map(|it| it.id);
        if last.is_none() {
            *cursor = None;
        }
        self.forget_unused();
        last
    }

    pub fn remove_cursor(&mut self, end: bool) {
        *self.cursor_mut(end) = None;
        self.forget_unused();
    }

    /// Whether the start, or the `end`, is before the document with its values, or after it.
    pub const fn set_before(&mut self, end: bool, before: bool) {
        if let Some(cursor) = self.cursor_mut(end) {
            cursor.before = before;
        }
    }

    /// Sets the value `id` of a cursor.
    pub fn set_cursor_draft(&mut self, id: PartId, given: Draft) {
        let cursors = [&mut self.start_at, &mut self.end_at];
        let mut values = cursors.into_iter().flatten().flat_map(|it| &mut it.values);
        if let Some(value) = values.find(|value| value.id == id) {
            value.compared = Compared::Value(given);
        }
    }

    /// Sets the value of the condition `id`, unless it is asked for when the query runs.
    pub fn set_draft(&mut self, id: PartId, given: Draft) {
        if let Some(condition) = condition_mut(&mut self.root, id)
            && let Compared::Value(draft) = &mut condition.compared
        {
            *draft = given;
        }
    }

    /// Gives the value of the condition `id` the type `kind`, when none was given to it yet:
    /// the type that the field has in the documents that are loaded.
    pub fn suggest_kind(&mut self, id: PartId, kind: Kind, this: &DatabaseName) {
        let Some(condition) = condition_mut(&mut self.root, id) else {
            return;
        };
        let untouched = matches!(
            &condition.compared,
            Compared::Value(Draft::String(text)) if text.is_empty()
        );
        let of_items = Operator::Compares(FieldOperator::ArrayContains);
        let one = ![of_items, Operator::StartsWith].contains(&condition.operator)
            && !condition.operator.takes_list();
        if untouched
            && one
            && kind != Kind::Null
            && let Some(draft) = blank(kind, this)
        {
            let is_blank = matches!(&condition.until, Draft::String(text) if text.is_empty());
            if is_blank && condition.operator == Operator::Between {
                condition.until = draft.clone();
            }
            condition.compared = Compared::Value(draft);
        }
    }

    /// Adds an order by a field to be typed, and gives its number.
    pub fn add_order(&mut self) -> PartId {
        let field = self.field_form(String::new());
        let id = field.id;
        self.orders.push(OrderForm {
            field,
            direction: Direction::Ascending,
        });
        id
    }

    /// Adds a field to be returned, and gives its number.
    pub fn add_field(&mut self) -> PartId {
        let field = self.field_form(String::new());
        let id = field.id;
        self.fields.push(field);
        id
    }

    /// Sets the text of the order or of the returned field `id`.
    pub fn set_text(&mut self, id: PartId, text: &str) {
        if let Some(at) = self.orders.iter().position(|order| order.field.id == id) {
            self.cut_cursors(at);
        }
        let orders = self.orders.iter_mut().map(|order| &mut order.field);
        let calculated = self.aggregations.iter_mut().map(|it| &mut it.field);
        let mut all = orders.chain(&mut self.fields).chain(calculated);
        if let Some(field) = all.find(|field| field.id == id) {
            text.clone_into(&mut field.text);
        }
    }

    pub fn add_aggregation(&mut self) -> PartId {
        let field = self.field_form(String::new());
        let id = field.id;
        self.aggregations.push(AggregationForm {
            field,
            function: Function::Count,
            alias: None,
            up_to: None,
        });
        id
    }

    pub fn set_function(&mut self, id: PartId, function: Function) {
        let mut all = self.aggregations.iter_mut();
        if let Some(aggregation) = all.find(|it| it.field.id == id) {
            aggregation.function = function;
        }
    }

    pub fn set_direction(&mut self, id: PartId, direction: Direction) {
        if let Some(at) = self.orders.iter().position(|order| order.field.id == id) {
            self.cut_cursors(at);
            if let Some(order) = self.orders.get_mut(at) {
                order.direction = direction;
            }
        }
    }

    /// Takes the order or the returned field `id` out, and gives the one that is in its place
    /// now, or before it.
    pub fn remove_field(&mut self, id: PartId) -> Option<PartId> {
        if let Some(at) = self.orders.iter().position(|order| order.field.id == id) {
            self.orders.remove(at);
            self.cut_cursors(at);
            let next = self.orders.get(at).or_else(|| self.orders.last());
            return next.map(|order| order.field.id);
        }
        let calculated = self.aggregations.iter().position(|it| it.field.id == id);
        if let Some(at) = calculated {
            self.aggregations.remove(at);
            let next = self.aggregations.get(at);
            let next = next.or_else(|| self.aggregations.last());
            return next.map(|it| it.field.id);
        }
        let at = self.fields.iter().position(|field| field.id == id)?;
        self.fields.remove(at);
        let next = self.fields.get(at).or_else(|| self.fields.last());
        next.map(|field| field.id)
    }

    pub fn shift_order(&mut self, id: PartId, up: bool) {
        if let Some(at) = self.orders.iter().position(|order| order.field.id == id) {
            shift(&mut self.orders, at, up);
            self.cut_cursors(if up { at.saturating_sub(1) } else { at });
        }
    }

    /// A cursor keeps its values for the orders before `at`, the first that changes (FS-207).
    fn cut_cursors(&mut self, at: usize) {
        for cursor in [&mut self.start_at, &mut self.end_at] {
            if let Some(held) = cursor {
                self.cursors_cut |= held.values.len() > at;
                held.values.truncate(at);
                if held.values.is_empty() {
                    *cursor = None;
                }
            }
        }
    }
}

/// See [`Form::place_of`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub depth: usize,
    pub at: usize,
    pub of: usize,
    pub after_group: bool,
}

fn shift<T>(all: &mut [T], at: usize, up: bool) {
    let to = if up {
        at.checked_sub(1)
    } else {
        at.checked_add(1).filter(|to| *to < all.len())
    };
    if let Some(to) = to {
        all.swap(at, to);
    }
}

const fn text_draft() -> Draft {
    Draft::String(String::new())
}

const fn empty_condition(id: PartId) -> ConditionForm {
    ConditionForm {
        id,
        field: String::new(),
        operator: Operator::Compares(FieldOperator::Equal),
        compared: Compared::Value(text_draft()),
        until: text_draft(),
    }
}

/// An empty value of the type of `draft`, where that is entered as a text.
fn emptied(draft: &Draft) -> Draft {
    match draft {
        Draft::Integer(_) => Draft::Integer(String::new()),
        Draft::Double(_) => Draft::Double(String::new()),
        Draft::Timestamp(_) => Draft::Timestamp(String::new()),
        _ => text_draft(),
    }
}

/// What was typed, as IDs of documents.
fn as_ids(draft: &Draft, list: bool) -> Draft {
    let text = |draft: &Draft| match draft {
        Draft::String(text) | Draft::Integer(text) => text.clone(),
        _ => String::new(),
    };
    match draft {
        Draft::Array(items) if list => {
            Draft::Array(items.iter().map(|it| Draft::String(text(it))).collect())
        }
        other => Draft::String(text(other)),
    }
}

/// Reads the values of a query.
struct Reads<'a> {
    this: &'a DatabaseName,
    /// The collection whose documents are named by their ID alone; none in a collection group.
    home: Option<&'a str>,
}

impl Reads<'_> {
    fn draft(&self, value: &Value, on_id: bool) -> Draft {
        if on_id {
            let name = |value: &Value| match value {
                Value::Reference(reference) => {
                    let path = reference.path.format();
                    match self.home {
                        None => Some(Draft::String(path)),
                        Some(home) => path
                            .strip_prefix(home)
                            .and_then(|rest| rest.strip_prefix('/'))
                            .filter(|id| !id.contains('/'))
                            .map(|id| Draft::String(id.to_owned())),
                    }
                }
                _ => None,
            };
            let named = match value {
                Value::Array(items) => items
                    .iter()
                    .map(name)
                    .collect::<Option<Vec<_>>>()
                    .map(Draft::Array),
                one => name(one),
            };
            if let Some(named) = named {
                return named;
            }
        }
        Draft::of(value, self.this)
    }
}

/// The order `form` stands for, with the field path read from its text.
pub(super) fn order_of(form: &OrderForm) -> Option<Order> {
    let field = FieldPath::parse(form.field.text.trim()).ok()?;
    Some(Order::new(field, form.direction))
}
