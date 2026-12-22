//! The query as the builder edits it (spec 007, section 5) and the query JSON stores it
//! (FS-303): its target, conditions in AND and OR groups, orders, cursors, offset, limit,
//! projection, parameters and aggregations.
//!
//! Every type here may hold a project's data (a collection ID, a field path, a value): its
//! `Debug` form names kinds and counts only (SEC-091).

use std::fmt;

use crate::firestore::{FieldPath, Kind, Value};
use crate::literal::StaticText;

/// The field that stands for the document name (KC-034, FS-305).
pub const DOCUMENT_NAME: &str = "__name__";

/// The field path `__name__`. `FieldPath::of` refuses only an empty name, so this is always
/// `Some`; it is an `Option` only because the crate allows no `unwrap`.
#[must_use]
pub fn document_name_field() -> Option<FieldPath> {
    FieldPath::of(DOCUMENT_NAME)
}

/// Whether `field` is `__name__`, the document name.
#[must_use]
pub fn is_document_name(field: &FieldPath) -> bool {
    matches!(field.segments(), [only] if only == DOCUMENT_NAME)
}

/// The direction of an order (KC-034).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Smallest first.
    #[default]
    Ascending,
    /// Largest first.
    Descending,
}

impl Direction {
    /// The REST name, `ASCENDING` or `DESCENDING`.
    #[must_use]
    pub const fn rest_name(self) -> &'static str {
        match self {
            Self::Ascending => "ASCENDING",
            Self::Descending => "DESCENDING",
        }
    }

    /// The direction of a REST name.
    #[must_use]
    pub fn from_rest_name(name: &str) -> Option<Self> {
        match name {
            "ASCENDING" => Some(Self::Ascending),
            "DESCENDING" => Some(Self::Descending),
            _ => None,
        }
    }
}

/// An operator that compares a field with a value (FS-040, KC-034).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldOperator {
    /// `<`.
    LessThan,
    /// `<=`.
    LessThanOrEqual,
    /// `>`.
    GreaterThan,
    /// `>=`.
    GreaterThanOrEqual,
    /// `==`.
    Equal,
    /// `!=`.
    NotEqual,
    /// `array-contains`.
    ArrayContains,
    /// `in`.
    In,
    /// `array-contains-any`.
    ArrayContainsAny,
    /// `not-in`.
    NotIn,
}

impl FieldOperator {
    /// Every operator, in the order of FS-040.
    pub const ALL: [Self; 10] = [
        Self::LessThan,
        Self::LessThanOrEqual,
        Self::GreaterThan,
        Self::GreaterThanOrEqual,
        Self::Equal,
        Self::NotEqual,
        Self::ArrayContains,
        Self::In,
        Self::ArrayContainsAny,
        Self::NotIn,
    ];

    /// The REST name (`FieldFilter.Operator`).
    #[must_use]
    pub const fn rest_name(self) -> &'static str {
        match self {
            Self::LessThan => "LESS_THAN",
            Self::LessThanOrEqual => "LESS_THAN_OR_EQUAL",
            Self::GreaterThan => "GREATER_THAN",
            Self::GreaterThanOrEqual => "GREATER_THAN_OR_EQUAL",
            Self::Equal => "EQUAL",
            Self::NotEqual => "NOT_EQUAL",
            Self::ArrayContains => "ARRAY_CONTAINS",
            Self::In => "IN",
            Self::ArrayContainsAny => "ARRAY_CONTAINS_ANY",
            Self::NotIn => "NOT_IN",
        }
    }

    /// The operator of a REST name.
    #[must_use]
    pub fn from_rest_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.rest_name() == name)
    }

    /// The operator as the builder writes it (`<`, `array-contains`), for a fact or a label.
    #[must_use]
    pub const fn symbol(self) -> StaticText {
        match self {
            Self::LessThan => crate::text!("<"),
            Self::LessThanOrEqual => crate::text!("<="),
            Self::GreaterThan => crate::text!(">"),
            Self::GreaterThanOrEqual => crate::text!(">="),
            Self::Equal => crate::text!("=="),
            Self::NotEqual => crate::text!("!="),
            Self::ArrayContains => crate::text!("array-contains"),
            Self::In => crate::text!("in"),
            Self::ArrayContainsAny => crate::text!("array-contains-any"),
            Self::NotIn => crate::text!("not-in"),
        }
    }

    /// `<`, `<=`, `>` or `>=`: a range condition (FS-053).
    #[must_use]
    pub const fn is_range(self) -> bool {
        matches!(
            self,
            Self::LessThan | Self::LessThanOrEqual | Self::GreaterThan | Self::GreaterThanOrEqual
        )
    }

    /// A range condition, `!=` or `not-in`: an inequality (KC-111, FS-044).
    #[must_use]
    pub const fn is_inequality(self) -> bool {
        self.is_range() || matches!(self, Self::NotEqual | Self::NotIn)
    }

    /// `in`, `not-in` or `array-contains-any`, which take a list (FS-041).
    #[must_use]
    pub const fn takes_list(self) -> bool {
        matches!(self, Self::In | Self::NotIn | Self::ArrayContainsAny)
    }
}

/// An operator on a field alone (FS-040, KC-034).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnaryOperator {
    /// IS_NAN.
    IsNan,
    /// IS_NULL.
    IsNull,
    /// IS_NOT_NAN, which counts as `!=` (KC-492).
    IsNotNan,
    /// IS_NOT_NULL, which counts as `!=` (KC-492).
    IsNotNull,
}

impl UnaryOperator {
    /// Every operator.
    pub const ALL: [Self; 4] = [Self::IsNan, Self::IsNull, Self::IsNotNan, Self::IsNotNull];

    /// The REST name (`UnaryFilter.Operator`).
    #[must_use]
    pub const fn rest_name(self) -> &'static str {
        match self {
            Self::IsNan => "IS_NAN",
            Self::IsNull => "IS_NULL",
            Self::IsNotNan => "IS_NOT_NAN",
            Self::IsNotNull => "IS_NOT_NULL",
        }
    }

    /// The operator of a REST name.
    #[must_use]
    pub fn from_rest_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.rest_name() == name)
    }

    /// The REST name, for a fact.
    #[must_use]
    pub const fn symbol(self) -> StaticText {
        match self {
            Self::IsNan => crate::text!("IS_NAN"),
            Self::IsNull => crate::text!("IS_NULL"),
            Self::IsNotNan => crate::text!("IS_NOT_NAN"),
            Self::IsNotNull => crate::text!("IS_NOT_NULL"),
        }
    }

    /// IS_NOT_NAN and IS_NOT_NULL, which count as `!=` (KC-492) and so as inequalities (FS-044).
    #[must_use]
    pub const fn is_inequality(self) -> bool {
        matches!(self, Self::IsNotNan | Self::IsNotNull)
    }
}

/// How the conditions of a group combine (FS-042).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupOperator {
    /// Every condition holds.
    And,
    /// At least one condition holds.
    Or,
}

impl GroupOperator {
    /// The REST name (`CompositeFilter.Operator`).
    #[must_use]
    pub const fn rest_name(self) -> &'static str {
        match self {
            Self::And => "AND",
            Self::Or => "OR",
        }
    }

    /// The operator of a REST name.
    #[must_use]
    pub fn from_rest_name(name: &str) -> Option<Self> {
        match name {
            "AND" => Some(Self::And),
            "OR" => Some(Self::Or),
            _ => None,
        }
    }
}

/// A value of a condition or a cursor: a value, or a parameter asked for when the query runs
/// (FS-057, FS-208), which the query JSON writes `{"$parameter": "<name>"}` (FS-303).
#[derive(Clone, PartialEq, Eq)]
pub enum Operand {
    /// A value.
    Value(Value),
    /// The parameter of this name.
    Parameter(String),
}

impl fmt::Debug for Operand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(value) => write!(f, "Value({value:?})"),
            Self::Parameter(_) => f.write_str("Parameter"),
        }
    }
}

impl Operand {
    /// The value, when it is one.
    #[must_use]
    pub const fn value(&self) -> Option<&Value> {
        match self {
            Self::Value(value) => Some(value),
            Self::Parameter(_) => None,
        }
    }
}

impl From<Value> for Operand {
    fn from(value: Value) -> Self {
        Self::Value(value)
    }
}

/// One condition (FS-040): a field, an operator and, except for a unary operator, a value.
#[derive(Clone, PartialEq, Eq)]
pub enum Condition {
    /// A field compared with a value.
    Field {
        /// The field.
        field: FieldPath,
        /// The operator.
        op: FieldOperator,
        /// The value.
        operand: Operand,
    },
    /// A unary operator on a field.
    Unary {
        /// The field.
        field: FieldPath,
        /// The operator.
        op: UnaryOperator,
    },
}

impl fmt::Debug for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Field { op, operand, .. } => f
                .debug_struct("Field")
                .field("op", op)
                .field("operand", operand)
                .finish_non_exhaustive(),
            Self::Unary { op, .. } => f
                .debug_struct("Unary")
                .field("op", op)
                .finish_non_exhaustive(),
        }
    }
}

impl Condition {
    /// The condition `field op value`.
    #[must_use]
    pub fn field(field: FieldPath, op: FieldOperator, operand: impl Into<Operand>) -> Self {
        Self::Field {
            field,
            op,
            operand: operand.into(),
        }
    }

    /// The field the condition is on.
    #[must_use]
    pub const fn field_path(&self) -> &FieldPath {
        match self {
            Self::Field { field, .. } | Self::Unary { field, .. } => field,
        }
    }

    /// Whether it is an inequality: `<`, `<=`, `>`, `>=`, `!=`, `not-in`, IS_NOT_NULL or
    /// IS_NOT_NAN (KC-111, KC-492, FS-044).
    #[must_use]
    pub const fn is_inequality(&self) -> bool {
        match self {
            Self::Field { op, .. } => op.is_inequality(),
            Self::Unary { op, .. } => op.is_inequality(),
        }
    }

    /// Whether it counts as `!=` or `not-in` for the rule "at most one" of FS-048.
    #[must_use]
    pub const fn is_not_equal_kind(&self) -> bool {
        matches!(
            self,
            Self::Field {
                op: FieldOperator::NotEqual | FieldOperator::NotIn,
                ..
            } | Self::Unary {
                op: UnaryOperator::IsNotNan | UnaryOperator::IsNotNull,
                ..
            }
        )
    }

    /// The operator as a fact.
    #[must_use]
    pub const fn symbol(&self) -> StaticText {
        match self {
            Self::Field { op, .. } => op.symbol(),
            Self::Unary { op, .. } => op.symbol(),
        }
    }
}

/// A filter: a condition, or a group of filters combined by AND or OR (FS-042).
#[derive(Clone, PartialEq, Eq)]
pub enum Filter {
    /// One condition.
    Condition(Condition),
    /// A group.
    Group {
        /// How its filters combine.
        op: GroupOperator,
        /// Its filters; a query that holds an empty group is refused (FS-048).
        filters: Vec<Filter>,
    },
}

impl fmt::Debug for Filter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Condition(condition) => condition.fmt(f),
            Self::Group { op, filters } => f
                .debug_struct("Group")
                .field("op", op)
                .field("filters", filters)
                .finish(),
        }
    }
}

impl Filter {
    /// The group `op` of `filters`.
    #[must_use]
    pub const fn group(op: GroupOperator, filters: Vec<Self>) -> Self {
        Self::Group { op, filters }
    }

    /// The conditions, depth first, in the order they are written: the order in which an error
    /// numbers them, from 1 (FS-048).
    #[must_use]
    pub fn conditions(&self) -> Vec<&Condition> {
        let mut out = Vec::new();
        self.collect_conditions(&mut out);
        out
    }

    fn collect_conditions<'a>(&'a self, out: &mut Vec<&'a Condition>) {
        match self {
            Self::Condition(condition) => out.push(condition),
            Self::Group { filters, .. } => {
                for filter in filters {
                    filter.collect_conditions(out);
                }
            }
        }
    }

    /// Whether the filter holds an OR group.
    #[must_use]
    pub fn has_or(&self) -> bool {
        match self {
            Self::Condition(_) => false,
            Self::Group { op, filters } => {
                *op == GroupOperator::Or || filters.iter().any(Self::has_or)
            }
        }
    }

    /// How deep groups nest: 0 for a condition, 1 for a group of conditions (FS-042).
    #[must_use]
    pub fn depth(&self) -> usize {
        match self {
            Self::Condition(_) => 0,
            Self::Group { filters, .. } => filters
                .iter()
                .map(Self::depth)
                .max()
                .unwrap_or(0)
                .saturating_add(1),
        }
    }
}

/// One order (FS-043).
#[derive(Clone, PartialEq, Eq)]
pub struct Order {
    /// The field.
    pub field: FieldPath,
    /// The direction.
    pub direction: Direction,
}

impl fmt::Debug for Order {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Order")
            .field("direction", &self.direction)
            .finish_non_exhaustive()
    }
}

impl Order {
    /// `field` in `direction`.
    #[must_use]
    pub const fn new(field: FieldPath, direction: Direction) -> Self {
        Self { field, direction }
    }
}

/// A cursor (KC-469, FS-207): values for the orders, in their order, and whether the position
/// is just before them (`before`: start-at, end-before) or just after (start-after, end-at).
#[derive(Clone, PartialEq, Eq)]
pub struct Cursor {
    /// The values, one per order from the first, never more than there are orders.
    pub values: Vec<Operand>,
    /// Just before the values (`true`) or just after (`false`).
    pub before: bool,
}

impl fmt::Debug for Cursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Cursor(<{} values>, before: {})",
            self.values.len(),
            self.before
        )
    }
}

/// One segment of the parent path: a document or collection ID, or a wildcard `{name}` that
/// matches one document ID and is asked for when the query runs (FS-056, FS-057).
///
/// In the text of a parent (FS-303, FS-056) an ID that begins with `{` and ends with `}` is
/// written with one more brace at each end, and read back without it, so that it is never
/// taken for a wildcard: the ID `{uid}` is written `{{uid}}`, while `{uid}` is the wildcard.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum ParentSegment {
    /// An ID.
    Id(String),
    /// A wildcard, by its name (without the braces).
    Wildcard(String),
}

impl fmt::Debug for ParentSegment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Id(_) => "Id",
            Self::Wildcard(_) => "Wildcard",
        })
    }
}

/// Whether `name` may name a parameter or a wildcard: `[A-Za-z_][A-Za-z0-9_]*`, at most 64
/// bytes. This is FireCraft's own rule; no row spells one.
#[must_use]
pub fn is_parameter_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 64
        && bytes
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Whether `text` can be one ID of a path: an ID KC-517 allows (not empty, no `/`, not `.` or
/// `..`, not `__.*__`, at most 1,500 bytes), so that no ID can make an address name another
/// path.
pub(crate) fn is_id_segment(text: &str) -> bool {
    crate::firestore::check_id(text).is_ok()
}

/// Whether the ID `id` is written with one more brace at each end in the text of a parent.
fn needs_braces(id: &str) -> bool {
    id.len() >= 2 && id.starts_with('{') && id.ends_with('}')
}

impl ParentSegment {
    /// Reads one segment as FS-056 and FS-303 write it: `{{…}}` is the ID `{…}`, one brace
    /// fewer at each end; `{name}` is a wildcard; any other text an ID. `None` for an ID that
    /// KC-517 refuses (empty, holding `/`, `.`, `..`, `__.*__`, above 1,500 bytes), or single
    /// braces around a name that is not a parameter name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() || text.contains('/') {
            return None;
        }
        if text.len() >= 4
            && let Some(inner) = text
                .strip_prefix('{')
                .and_then(|rest| rest.strip_suffix('}'))
            && needs_braces(inner)
        {
            return is_id_segment(inner).then(|| Self::Id(inner.to_owned()));
        }
        if let Some(inner) = text
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            return is_parameter_name(inner).then(|| Self::Wildcard(inner.to_owned()));
        }
        if text.starts_with('{') && text.ends_with('}') {
            return None;
        }
        is_id_segment(text).then(|| Self::Id(text.to_owned()))
    }

    /// The segment as FS-056 and FS-303 write it: an ID that begins with `{` and ends with `}`
    /// with one more brace at each end.
    #[must_use]
    pub fn format(&self) -> String {
        match self {
            Self::Id(id) if needs_braces(id) => format!("{{{id}}}"),
            Self::Id(id) => id.clone(),
            Self::Wildcard(name) => format!("{{{name}}}"),
        }
    }
}

/// What the query reads (FS-046, KC-496): the collections with one ID that are direct children
/// of `parent` (a collection query) or anywhere below it (a collection-group query).
#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    /// The document under which the query runs, relative to the database; empty for the
    /// database root. Always an even number of segments; a wildcard only in place of a document
    /// ID.
    pub parent: Vec<ParentSegment>,
    /// The collection ID.
    pub collection_id: String,
    /// Whether the query reads every collection with that ID below `parent` (`allDescendants`).
    pub all_descendants: bool,
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Target")
            .field("parent_segments", &self.parent.len())
            .field("all_descendants", &self.all_descendants)
            .finish_non_exhaustive()
    }
}

impl Target {
    /// The collection at `path` (an odd number of segments, wildcards allowed in place of
    /// document IDs). `None` for an even number, an empty segment, or a wildcard in place of a
    /// collection ID.
    #[must_use]
    pub fn collection(path: &str) -> Option<Self> {
        let mut segments = path
            .split('/')
            .map(ParentSegment::parse)
            .collect::<Option<Vec<_>>>()?;
        let ParentSegment::Id(collection_id) = segments.pop()? else {
            return None;
        };
        let target = Self {
            parent: segments,
            collection_id,
            all_descendants: false,
        };
        target.is_well_formed().then_some(target)
    }

    /// Every collection named `collection_id` below the document `parent` (empty for the
    /// database root).
    #[must_use]
    pub fn group(parent: Vec<ParentSegment>, collection_id: &str) -> Option<Self> {
        let target = Self {
            parent,
            collection_id: collection_id.to_owned(),
            all_descendants: true,
        };
        target.is_well_formed().then_some(target)
    }

    /// The parent has an even number of segments, wildcards only in place of document IDs, and
    /// the collection ID is a segment.
    #[must_use]
    pub fn is_well_formed(&self) -> bool {
        self.parent.len().is_multiple_of(2)
            && self
                .parent
                .iter()
                .enumerate()
                .all(|(index, segment)| match segment {
                    ParentSegment::Id(id) => is_id_segment(id),
                    ParentSegment::Wildcard(name) => index % 2 == 1 && is_parameter_name(name),
                })
            && is_id_segment(&self.collection_id)
    }

    /// The parent as FS-303 writes it: its segments joined by `/`, empty for the root.
    #[must_use]
    pub fn parent_text(&self) -> String {
        self.parent
            .iter()
            .map(ParentSegment::format)
            .collect::<Vec<_>>()
            .join("/")
    }

    /// The depth of the parent as FS-048 counts it: the number of documents in its path, 1 for
    /// a subcollection, 0 for the root.
    #[must_use]
    pub fn parent_depth(&self) -> usize {
        self.parent.len() / 2
    }

    /// The names of the wildcards, in order.
    #[must_use]
    pub fn wildcards(&self) -> Vec<&str> {
        self.parent
            .iter()
            .filter_map(|segment| match segment {
                ParentSegment::Wildcard(name) => Some(name.as_str()),
                ParentSegment::Id(_) => None,
            })
            .collect()
    }
}

/// What an empty answer to a parameter does (FS-208).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WhenEmpty {
    /// The query does not run.
    #[default]
    Error,
    /// The conditions that use the parameter are dropped.
    DropCondition,
}

impl WhenEmpty {
    /// The name the query JSON writes: `error` or `dropCondition`.
    #[must_use]
    pub const fn json_name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::DropCondition => "dropCondition",
        }
    }

    /// The value of a name the query JSON writes.
    #[must_use]
    pub fn from_json_name(name: &str) -> Option<Self> {
        match name {
            "error" => Some(Self::Error),
            "dropCondition" => Some(Self::DropCondition),
            _ => None,
        }
    }
}

/// The REST name of a type of KC-035 (`integerValue`), which the query JSON writes as a
/// parameter's type; `None` for the vector, which KC-035 does not list.
#[must_use]
pub const fn kind_rest_name(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Null => "nullValue",
        Kind::Boolean => "booleanValue",
        Kind::Integer => "integerValue",
        Kind::Double => "doubleValue",
        Kind::Timestamp => "timestampValue",
        Kind::String => "stringValue",
        Kind::Bytes => "bytesValue",
        Kind::Reference => "referenceValue",
        Kind::GeoPoint => "geoPointValue",
        Kind::Array => "arrayValue",
        Kind::Map => "mapValue",
        Kind::Vector => return None,
    })
}

/// The type of KC-035 of a REST name.
#[must_use]
pub fn kind_from_rest_name(name: &str) -> Option<Kind> {
    [
        Kind::Null,
        Kind::Boolean,
        Kind::Integer,
        Kind::Double,
        Kind::Timestamp,
        Kind::String,
        Kind::Bytes,
        Kind::Reference,
        Kind::GeoPoint,
        Kind::Array,
        Kind::Map,
    ]
    .into_iter()
    .find(|kind| kind_rest_name(*kind) == Some(name))
}

/// A typed parameter (FS-057, FS-208).
#[derive(Clone, PartialEq, Eq)]
pub struct Parameter {
    /// Its name, without `$` ([`is_parameter_name`]).
    pub name: String,
    /// Its type, one of KC-035.
    pub kind: Kind,
    /// What an empty answer does.
    pub when_empty: WhenEmpty,
}

impl fmt::Debug for Parameter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Parameter")
            .field("kind", &self.kind)
            .field("when_empty", &self.when_empty)
            .finish_non_exhaustive()
    }
}

/// The function of an aggregation (FS-047, KC-460).
#[derive(Clone, PartialEq, Eq)]
pub enum AggregationFunction {
    /// The number of documents, optionally counted up to a bound (`upTo`).
    Count {
        /// The bound, at least 1.
        up_to: Option<i64>,
    },
    /// The sum of a field.
    Sum(FieldPath),
    /// The average of a field.
    Average(FieldPath),
}

impl fmt::Debug for AggregationFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Count { .. } => "Count",
            Self::Sum(_) => "Sum",
            Self::Average(_) => "Average",
        })
    }
}

/// One aggregation (FS-047, KC-460): a function and an optional alias.
#[derive(Clone, PartialEq, Eq)]
pub struct Aggregation {
    /// The name the result is given; the server's `field_N` when absent.
    pub alias: Option<String>,
    /// The function.
    pub function: AggregationFunction,
}

impl fmt::Debug for Aggregation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Aggregation")
            .field("function", &self.function)
            .finish_non_exhaustive()
    }
}

/// A query as the builder edits it and FS-303 stores it: everything the user set, and nothing
/// FireCraft adds to read pages (FS-044, FS-050).
#[derive(Clone, PartialEq, Eq)]
pub struct Query {
    /// The database ID, or `None` for the database of the tab it is used in.
    pub database: Option<String>,
    /// What it reads.
    pub target: Target,
    /// The conditions.
    pub filter: Option<Filter>,
    /// The user's orders.
    pub orders: Vec<Order>,
    /// The user's start cursor (FS-207).
    pub start_at: Option<Cursor>,
    /// The user's end cursor (FS-207).
    pub end_at: Option<Cursor>,
    /// The documents skipped before the first (FS-044), sent with the first page only.
    pub offset: Option<u32>,
    /// The most documents read, 1 to 1,000,000 (FS-043).
    pub limit: Option<u32>,
    /// The fields returned (FS-045); `None` for every field, as an empty list is too (KC-626):
    /// read it with [`Query::projected_fields`].
    pub projection: Option<Vec<FieldPath>>,
    /// The parameters (FS-057, FS-208).
    pub parameters: Vec<Parameter>,
    /// The aggregations, one to five, for an aggregation; empty for a query of documents.
    pub aggregations: Vec<Aggregation>,
}

impl fmt::Debug for Query {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Query")
            .field("database", &self.database.as_ref().map(|_| "set"))
            .field("target", &self.target)
            .field("filter", &self.filter)
            .field("orders", &self.orders)
            .field("start_at", &self.start_at)
            .field("end_at", &self.end_at)
            .field("offset", &self.offset)
            .field("limit", &self.limit)
            .field("projection", &self.projection.as_ref().map(Vec::len))
            .field("parameters", &self.parameters)
            .field("aggregations", &self.aggregations)
            .finish()
    }
}

impl Query {
    /// A query of every document of `target`.
    #[must_use]
    pub const fn new(target: Target) -> Self {
        Self {
            database: None,
            target,
            filter: None,
            orders: Vec::new(),
            start_at: None,
            end_at: None,
            offset: None,
            limit: None,
            projection: None,
            parameters: Vec::new(),
            aggregations: Vec::new(),
        }
    }

    /// The conditions, depth first (see [`Filter::conditions`]).
    #[must_use]
    pub fn conditions(&self) -> Vec<&Condition> {
        self.filter
            .as_ref()
            .map(Filter::conditions)
            .unwrap_or_default()
    }

    /// The fields the query is limited to; `None` when it returns whole documents, which a
    /// projection that names no field does too (KC-626).
    #[must_use]
    pub fn projected_fields(&self) -> Option<&[FieldPath]> {
        self.projection
            .as_deref()
            .filter(|fields| !fields.is_empty())
    }

    /// The parameter named `name`.
    #[must_use]
    pub fn parameter(&self, name: &str) -> Option<&Parameter> {
        self.parameters
            .iter()
            .find(|parameter| parameter.name == name)
    }

    /// Whether any operand is a parameter or the parent holds a wildcard: such a query must be
    /// resolved before it runs (FS-057).
    #[must_use]
    pub fn needs_answers(&self) -> bool {
        let in_cursor = |cursor: &Option<Cursor>| {
            cursor.as_ref().is_some_and(|cursor| {
                cursor
                    .values
                    .iter()
                    .any(|value| matches!(value, Operand::Parameter(_)))
            })
        };
        self.conditions().iter().any(|condition| {
            matches!(
                condition,
                Condition::Field {
                    operand: Operand::Parameter(_),
                    ..
                }
            )
        }) || in_cursor(&self.start_at)
            || in_cursor(&self.end_at)
            || !self.target.wildcards().is_empty()
    }
}
