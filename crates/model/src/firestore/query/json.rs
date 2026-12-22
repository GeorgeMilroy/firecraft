//! FireCraft's query JSON (FS-303), and the pasted forms of FS-210.
//!
//! ```json
//! {
//!   "firecraft": "query",
//!   "formatVersion": 1,
//!   "database": "(default)",
//!   "parent": "users/{uid}",
//!   "structuredQuery": { "from": [{"collectionId": "orders"}], "where": … },
//!   "parameters": [{"name": "since", "type": "timestampValue", "whenEmpty": "error"}],
//!   "aggregations": [{"alias": "n", "count": {}}]
//! }
//! ```
//!
//! `structuredQuery` is the REST form (KC-034, KC-035, KC-496), values in the REST JSON of
//! [`crate::firestore::rest`], a parameter in place of a value as `{"$parameter": "<name>"}`. The members
//! are written in the order above; `database`, `parameters` and `aggregations` only when they
//! have a value. Reading refuses text above 1 MiB or nested deeper than 64 (SEC-061), a newer
//! `formatVersion`, and every member it cannot represent, of which it lists the first
//! [`MAX_REFUSED_PARTS`] and counts the rest.

use std::collections::BTreeSet;
use std::fmt;

use crate::error::{Category, Error, ErrorCode};
use crate::firestore::{DatabaseName, FieldPath, check_database_id};
use crate::json::{self, Limits, Number, ReadError, Style};
use crate::literal::StaticText;
use crate::typed_json::Step;

use super::model::{
    Aggregation, AggregationFunction, Condition, Cursor, Direction, FieldOperator, Filter,
    GroupOperator, Operand, Order, Parameter, ParentSegment, Query, Target, UnaryOperator,
    WhenEmpty, is_id_segment, is_parameter_name, kind_from_rest_name, kind_rest_name,
};
use crate::firestore::rest::{PlaceStep, read_value, write_value};

/// The version of the query JSON this build writes, and the newest it reads (FS-303).
pub const QUERY_FORMAT_VERSION: u64 = 1;

/// The largest query text read: 1 MiB (FS-303, FS-210, SEC-061).
pub const MAX_QUERY_BYTES: usize = 1 << 20;

/// The deepest nesting read: 64 (FS-303, FS-210, SEC-061).
pub const MAX_QUERY_DEPTH: usize = 64;

/// The limits of every query text (FS-303, FS-210, FS-214).
pub const QUERY_LIMITS: Limits = Limits {
    max_bytes: MAX_QUERY_BYTES,
    max_depth: MAX_QUERY_DEPTH,
};

/// The largest limit (FS-043).
pub const MAX_LIMIT: u32 = 1_000_000;

/// The most parts of a refused text that are listed; the rest are counted (FS-210, SEC-061).
pub const MAX_REFUSED_PARTS: usize = 100;

/// The most characters of the member names in the place of such a part. A longer place ends with
/// the name that passes it, cut there with an ellipsis.
pub const MAX_PLACE_CHARACTERS: usize = 1_000;

/// The code of a query text refused (FS-210, UX-343).
const PASTE_INVALID: ErrorCode = crate::error_code!("queries.paste_invalid");

/// The code of a query text of a newer `formatVersion` than this build reads (FS-303).
const VERSION_NEWER: ErrorCode = crate::error_code!("queries.version_newer");

/// The rule a part of a query text breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PartRule {
    /// Not an object where one is expected.
    NotObject,
    /// A member FireCraft cannot represent, or does not know.
    Unsupported,
    /// A member that must be there is not.
    Missing,
    /// A member of the wrong JSON type.
    WrongType,
    /// `firecraft` is not `"query"`.
    NotQuery,
    /// `formatVersion` is not a whole number of at least 1.
    VersionInvalid,
    /// `database` is not a database ID (KC-522).
    DatabaseInvalid,
    /// `parent` is not a document path, with wildcards only in place of document IDs.
    ParentInvalid,
    /// `from` does not hold exactly one collection selector, or its `collectionId` is not one.
    FromInvalid,
    /// A `fieldPath` that is not a field path (KC-480).
    FieldPathInvalid,
    /// An operator or a direction that is not one of KC-034.
    OperatorInvalid,
    /// A value that is not REST JSON (KC-483).
    ValueInvalid,
    /// `{"$parameter": …}` naming no declared parameter.
    ParameterUnknown,
    /// A parameter whose name, type or `whenEmpty` is not valid, or a name declared twice.
    ParameterInvalid,
    /// `{"$parameter": …}` inside a list or a map, where only a whole value may be one.
    ParameterNested,
    /// A composite filter with no filter.
    GroupEmpty,
    /// A `limit` outside 1 to 1,000,000 (FS-043).
    LimitRange,
    /// An `offset` that is negative or beyond 32 bits.
    OffsetRange,
    /// A cursor with more values than `orderBy` has entries (KC-469, FS-303).
    CursorTooLong,
    /// `aggregations` empty, or an aggregation that is not one count, sum or average.
    AggregationInvalid,
}

impl PartRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::NotObject => crate::text!("not_object"),
            Self::Unsupported => crate::text!("unsupported"),
            Self::Missing => crate::text!("missing"),
            Self::WrongType => crate::text!("wrong_type"),
            Self::NotQuery => crate::text!("not_query"),
            Self::VersionInvalid => crate::text!("version_invalid"),
            Self::DatabaseInvalid => crate::text!("database_invalid"),
            Self::ParentInvalid => crate::text!("parent_invalid"),
            Self::FromInvalid => crate::text!("from_invalid"),
            Self::FieldPathInvalid => crate::text!("field_path_invalid"),
            Self::OperatorInvalid => crate::text!("operator_invalid"),
            Self::ValueInvalid => crate::text!("value_invalid"),
            Self::ParameterUnknown => crate::text!("parameter_unknown"),
            Self::ParameterInvalid => crate::text!("parameter_invalid"),
            Self::ParameterNested => crate::text!("parameter_nested"),
            Self::GroupEmpty => crate::text!("group_empty"),
            Self::LimitRange => crate::text!("limit_range"),
            Self::OffsetRange => crate::text!("offset_range"),
            Self::CursorTooLong => crate::text!("cursor_too_long"),
            Self::AggregationInvalid => crate::text!("aggregation_invalid"),
        }
    }
}

/// One part of a query text that cannot be represented: its place, and the rule.
///
/// The place is made of member names of the text, which may be a project's data: it is for the
/// screen; the `Debug` form keeps its depth only.
#[derive(Clone, PartialEq, Eq)]
pub struct Part {
    /// Where, outermost step first; cut at [`MAX_PLACE_CHARACTERS`].
    pub place: Vec<Step>,
    /// Which rule.
    pub rule: PartRule,
}

impl fmt::Debug for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Part")
            .field("rule", &self.rule)
            .field("depth", &self.place.len())
            .finish()
    }
}

/// Why a query text was refused.
#[derive(Clone, PartialEq, Eq)]
pub enum QueryTextError {
    /// Not JSON, above 1 MiB, nested deeper than 64, or naming a member twice.
    Read(ReadError),
    /// A `formatVersion` newer than this build reads.
    NewerVersion {
        /// The version the text names.
        found: u64,
    },
    /// Parts that cannot be represented (FS-210, UX-343): the first [`MAX_REFUSED_PARTS`], and
    /// how many more there are, so that a refusal never takes much more memory than its text
    /// (SEC-061).
    Parts {
        /// The first ones.
        parts: Vec<Part>,
        /// How many more there are.
        more: usize,
    },
    /// A `parent` naming another project than the connection's (FS-210). The project is for
    /// the screen, which names it; it is in no fact and no `Debug` form.
    OtherProject {
        /// The project the text names.
        project: String,
    },
    /// A Firebase or Google Cloud console address, which M2 does not read (FS-210, FS-304).
    ConsoleAddress,
}

impl fmt::Debug for QueryTextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => f.debug_tuple("Read").field(error).finish(),
            Self::NewerVersion { found } => f
                .debug_struct("NewerVersion")
                .field("found", found)
                .finish(),
            Self::Parts { parts, more } => f
                .debug_struct("Parts")
                .field("parts", parts)
                .field("more", more)
                .finish(),
            Self::OtherProject { .. } => f.write_str("OtherProject"),
            Self::ConsoleAddress => f.write_str("ConsoleAddress"),
        }
    }
}

impl QueryTextError {
    /// A newer `formatVersion` is `Unsupported` with `queries.version_newer` and the facts
    /// `found` and `supported` (FS-303). Every other text is `InvalidInput` with
    /// `queries.paste_invalid` (FS-210, UX-343) and the fact `rule`: `too_large`, `too_deep`,
    /// `not_json` or `repeated_name` (with `line` and `column`), `parts` (with `count` and the
    /// `first` part's rule), `other_project` or `console_address`. No name and no value.
    #[must_use]
    pub fn to_error(&self) -> Error {
        let error = Error::new(Category::InvalidInput, PASTE_INVALID);
        let at = |error: Error, place: json::Location| {
            error
                .with_fact(crate::text!("line"), place.line)
                .with_fact(crate::text!("column"), place.column)
        };
        match self {
            Self::Read(ReadError::TooLarge) => error
                .with_fact(crate::text!("rule"), crate::text!("too_large"))
                .with_fact(crate::text!("limit"), MAX_QUERY_BYTES),
            Self::Read(ReadError::TooDeep(place)) => at(
                error
                    .with_fact(crate::text!("rule"), crate::text!("too_deep"))
                    .with_fact(crate::text!("limit"), MAX_QUERY_DEPTH),
                *place,
            ),
            Self::Read(ReadError::NotJson(place)) => at(
                error.with_fact(crate::text!("rule"), crate::text!("not_json")),
                *place,
            ),
            Self::Read(ReadError::RepeatedName(place)) => at(
                error.with_fact(crate::text!("rule"), crate::text!("repeated_name")),
                *place,
            ),
            Self::NewerVersion { found } => Error::new(Category::Unsupported, VERSION_NEWER)
                .with_fact(crate::text!("found"), *found)
                .with_fact(crate::text!("supported"), QUERY_FORMAT_VERSION),
            Self::Parts { parts, more } => {
                let error = error
                    .with_fact(crate::text!("rule"), crate::text!("parts"))
                    .with_fact(crate::text!("count"), parts.len().saturating_add(*more));
                match parts.first() {
                    Some(part) => error.with_fact(crate::text!("first"), part.rule.name()),
                    None => error,
                }
            }
            Self::OtherProject { .. } => {
                error.with_fact(crate::text!("rule"), crate::text!("other_project"))
            }
            Self::ConsoleAddress => {
                error.with_fact(crate::text!("rule"), crate::text!("console_address"))
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Writing.

fn object(members: Vec<(&str, json::Value)>) -> json::Value {
    json::Value::Object(
        members
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn string(text: &str) -> json::Value {
    json::Value::String(text.to_owned())
}

fn field_reference(field: &FieldPath) -> json::Value {
    object(vec![("fieldPath", string(&field.format()))])
}

fn operand_json(operand: &Operand) -> json::Value {
    match operand {
        Operand::Value(value) => write_value(value),
        Operand::Parameter(name) => object(vec![("$parameter", string(name))]),
    }
}

fn filter_json(filter: &Filter) -> json::Value {
    match filter {
        Filter::Group { op, filters } => object(vec![(
            "compositeFilter",
            object(vec![
                ("op", string(op.rest_name())),
                (
                    "filters",
                    json::Value::Array(filters.iter().map(filter_json).collect()),
                ),
            ]),
        )]),
        Filter::Condition(Condition::Field { field, op, operand }) => object(vec![(
            "fieldFilter",
            object(vec![
                ("field", field_reference(field)),
                ("op", string(op.rest_name())),
                ("value", operand_json(operand)),
            ]),
        )]),
        Filter::Condition(Condition::Unary { field, op }) => object(vec![(
            "unaryFilter",
            object(vec![
                ("op", string(op.rest_name())),
                ("field", field_reference(field)),
            ]),
        )]),
    }
}

fn cursor_json(cursor: &Cursor) -> json::Value {
    object(vec![
        (
            "values",
            json::Value::Array(cursor.values.iter().map(operand_json).collect()),
        ),
        ("before", json::Value::Bool(cursor.before)),
    ])
}

/// The REST `structuredQuery` of `query` as the user built it (FS-303): `select`, `from`,
/// `where`, `orderBy`, `startAt`, `endAt`, `offset`, `limit`, each when set, in that order.
#[must_use]
pub fn structured_query_json(query: &Query) -> json::Value {
    let mut members = Vec::new();
    if let Some(fields) = query.projected_fields() {
        members.push((
            "select",
            object(vec![(
                "fields",
                json::Value::Array(fields.iter().map(field_reference).collect()),
            )]),
        ));
    }
    let mut selector = vec![("collectionId", string(&query.target.collection_id))];
    if query.target.all_descendants {
        selector.push(("allDescendants", json::Value::Bool(true)));
    }
    members.push(("from", json::Value::Array(vec![object(selector)])));
    if let Some(filter) = &query.filter {
        members.push(("where", filter_json(filter)));
    }
    if !query.orders.is_empty() {
        members.push((
            "orderBy",
            json::Value::Array(
                query
                    .orders
                    .iter()
                    .map(|order| {
                        object(vec![
                            ("field", field_reference(&order.field)),
                            ("direction", string(order.direction.rest_name())),
                        ])
                    })
                    .collect(),
            ),
        ));
    }
    if let Some(cursor) = &query.start_at {
        members.push(("startAt", cursor_json(cursor)));
    }
    if let Some(cursor) = &query.end_at {
        members.push(("endAt", cursor_json(cursor)));
    }
    if let Some(offset) = query.offset {
        members.push((
            "offset",
            json::Value::Number(Number::from_u64(offset.into())),
        ));
    }
    if let Some(limit) = query.limit {
        members.push(("limit", json::Value::Number(Number::from_u64(limit.into()))));
    }
    object(members)
}

fn aggregation_json(aggregation: &Aggregation) -> json::Value {
    let mut members = Vec::new();
    if let Some(alias) = &aggregation.alias {
        members.push(("alias", string(alias)));
    }
    match &aggregation.function {
        AggregationFunction::Count { up_to } => members.push((
            "count",
            object(
                up_to
                    .iter()
                    .map(|bound| ("upTo", string(&bound.to_string())))
                    .collect(),
            ),
        )),
        AggregationFunction::Sum(field) => {
            members.push(("sum", object(vec![("field", field_reference(field))])));
        }
        AggregationFunction::Average(field) => {
            members.push(("avg", object(vec![("field", field_reference(field))])));
        }
    }
    object(members)
}

/// The query JSON of `query` (FS-303).
#[must_use]
pub fn query_json(query: &Query) -> json::Value {
    let mut members = vec![
        ("firecraft", string("query")),
        (
            "formatVersion",
            json::Value::Number(Number::from_u64(QUERY_FORMAT_VERSION)),
        ),
    ];
    if let Some(database) = &query.database {
        members.push(("database", string(database)));
    }
    members.push(("parent", string(&query.target.parent_text())));
    members.push(("structuredQuery", structured_query_json(query)));
    if !query.parameters.is_empty() {
        members.push((
            "parameters",
            json::Value::Array(
                query
                    .parameters
                    .iter()
                    .map(|parameter| {
                        object(vec![
                            ("name", string(&parameter.name)),
                            (
                                "type",
                                // A vector parameter is refused before a query is saved
                                // (FS-303); one written anyway is never passed off as a map,
                                // and its reader refuses it as a parameter of no known type.
                                string(kind_rest_name(parameter.kind).unwrap_or("vectorValue")),
                            ),
                            ("whenEmpty", string(parameter.when_empty.json_name())),
                        ])
                    })
                    .collect(),
            ),
        ));
    }
    if !query.aggregations.is_empty() {
        members.push((
            "aggregations",
            json::Value::Array(query.aggregations.iter().map(aggregation_json).collect()),
        ));
    }
    object(members)
}

/// The query JSON of `query` as text.
#[must_use]
pub fn write_query(query: &Query, style: Style) -> String {
    json::write(&query_json(query), style)
}

// ---------------------------------------------------------------------------------------------
// Reading.

/// `place`, cut at [`MAX_PLACE_CHARACTERS`]: the text gives the names, and one may be as long as
/// the text itself.
fn bounded(place: &[Step]) -> Vec<Step> {
    let mut left = MAX_PLACE_CHARACTERS;
    let mut kept = Vec::with_capacity(place.len());
    for step in place {
        match step {
            Step::Index(index) => kept.push(Step::Index(*index)),
            Step::Member(name) => match name.char_indices().nth(left) {
                None => {
                    left = left.saturating_sub(name.chars().count());
                    kept.push(Step::Member(name.clone()));
                }
                Some((end, _)) => {
                    let mut cut = name.get(..end).unwrap_or_default().to_owned();
                    cut.push('…');
                    kept.push(Step::Member(cut));
                    break;
                }
            },
        }
    }
    kept
}

/// Reads a query text, gathering the parts it cannot represent instead of stopping at the first.
struct Reader {
    place: Vec<Step>,
    /// The first [`MAX_REFUSED_PARTS`] of them.
    parts: Vec<Part>,
    /// How many more there are.
    more: usize,
    /// The parameters declared, once read.
    declared: BTreeSet<String>,
}

impl Reader {
    const fn new() -> Self {
        Self {
            place: Vec::new(),
            parts: Vec::new(),
            more: 0,
            declared: BTreeSet::new(),
        }
    }

    fn fail<T>(&mut self, rule: PartRule) -> Option<T> {
        if self.parts.len() < MAX_REFUSED_PARTS {
            self.parts.push(Part {
                place: bounded(&self.place),
                rule,
            });
        } else {
            self.more = self.more.saturating_add(1);
        }
        None
    }

    fn fail_at<T>(&mut self, step: Step, rule: PartRule) -> Option<T> {
        self.place.push(step);
        self.fail::<()>(rule);
        self.place.pop();
        None
    }

    fn within<T>(&mut self, step: Step, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.place.push(step);
        let result = read(self);
        self.place.pop();
        result
    }

    /// Reads every item of a list, so that each refused one is reported; what was read is
    /// dropped at the first refusal.
    fn each<T>(
        &mut self,
        items: &[json::Value],
        mut read: impl FnMut(&mut Self, &json::Value) -> Option<T>,
    ) -> Option<Vec<T>> {
        let mut kept = Some(Vec::new());
        for (index, item) in items.iter().enumerate() {
            let item = self.within(Step::Index(index), |reader| read(reader, item));
            match (item, &mut kept) {
                (Some(item), Some(list)) => list.push(item),
                _ => kept = None,
            }
        }
        kept
    }

    /// The members of an object, refusing each one not in `known`.
    fn object<'a>(
        &mut self,
        json: &'a json::Value,
        known: &[&str],
    ) -> Option<&'a [(String, json::Value)]> {
        let Some(members) = json.as_object() else {
            return self.fail(PartRule::NotObject);
        };
        for (name, _) in members {
            if !known.contains(&name.as_str()) {
                self.fail_at::<()>(Step::Member(name.clone()), PartRule::Unsupported);
            }
        }
        Some(members)
    }

    fn required<'a>(&mut self, json: &'a json::Value, name: &str) -> Option<&'a json::Value> {
        let found = json.get(name);
        if found.is_none() {
            self.fail_at::<()>(Step::Member(name.to_owned()), PartRule::Missing);
        }
        found
    }

    fn text<'a>(&mut self, json: &'a json::Value) -> Option<&'a str> {
        match json.as_str() {
            Some(text) => Some(text),
            None => self.fail(PartRule::WrongType),
        }
    }

    fn field_reference(&mut self, json: &json::Value) -> Option<FieldPath> {
        self.object(json, &["fieldPath"])?;
        let path = self.required(json, "fieldPath")?;
        self.within(Step::Member("fieldPath".to_owned()), |reader| {
            let text = reader.text(path)?;
            match FieldPath::parse(text) {
                Ok(field) => Some(field),
                Err(_) => reader.fail(PartRule::FieldPathInvalid),
            }
        })
    }

    fn member_field(&mut self, json: &json::Value, name: &str) -> Option<FieldPath> {
        let value = self.required(json, name)?;
        self.within(Step::Member(name.to_owned()), |reader| {
            reader.field_reference(value)
        })
    }

    /// An operand: `{"$parameter": name}` or a REST value. A parameter nested in a list or a
    /// map is refused.
    fn operand(&mut self, json: &json::Value) -> Option<Operand> {
        if let Some([(name, inner)]) = json.as_object()
            && name == "$parameter"
        {
            return self.within(Step::Member(name.clone()), |reader| {
                let name = reader.text(inner)?;
                if reader.declared.contains(name) {
                    Some(Operand::Parameter(name.to_owned()))
                } else {
                    reader.fail(PartRule::ParameterUnknown)
                }
            });
        }
        if contains_parameter(json) {
            return self.fail(PartRule::ParameterNested);
        }
        match read_value(json) {
            Ok(value) => Some(Operand::Value(value)),
            Err(error) => {
                // The place of the refused value inside the text: each step of the converter
                // into a member of the REST form.
                let depth = self.place.len();
                self.place.extend(text_steps(&error.place));
                self.fail::<()>(PartRule::ValueInvalid);
                self.place.truncate(depth);
                None
            }
        }
    }

    fn filter(&mut self, json: &json::Value) -> Option<Filter> {
        let members = self.object(json, &["compositeFilter", "fieldFilter", "unaryFilter"])?;
        let [(kind, inner)] = members else {
            return self.fail(PartRule::NotObject);
        };
        self.within(Step::Member(kind.clone()), |reader| match kind.as_str() {
            "compositeFilter" => reader.composite(inner),
            "fieldFilter" => reader.field_filter(inner),
            "unaryFilter" => reader.unary_filter(inner),
            _ => None,
        })
    }

    fn operator<T>(&mut self, json: &json::Value, parse: impl Fn(&str) -> Option<T>) -> Option<T> {
        let op = self.required(json, "op")?;
        self.within(Step::Member("op".to_owned()), |reader| {
            let name = reader.text(op)?;
            match parse(name) {
                Some(op) => Some(op),
                None => reader.fail(PartRule::OperatorInvalid),
            }
        })
    }

    fn composite(&mut self, json: &json::Value) -> Option<Filter> {
        self.object(json, &["op", "filters"])?;
        let op = self.operator(json, GroupOperator::from_rest_name);
        let filters = self.required(json, "filters")?;
        let filters = self.within(Step::Member("filters".to_owned()), |reader| {
            let Some(items) = filters.as_array() else {
                return reader.fail(PartRule::WrongType);
            };
            if items.is_empty() {
                return reader.fail(PartRule::GroupEmpty);
            }
            reader.each(items, Self::filter)
        });
        Some(Filter::Group {
            op: op?,
            filters: filters?,
        })
    }

    fn field_filter(&mut self, json: &json::Value) -> Option<Filter> {
        self.object(json, &["field", "op", "value"])?;
        let field = self.member_field(json, "field");
        let op = self.operator(json, FieldOperator::from_rest_name);
        let value = self.required(json, "value");
        let operand = value.and_then(|value| {
            self.within(Step::Member("value".to_owned()), |reader| {
                reader.operand(value)
            })
        });
        Some(Filter::Condition(Condition::Field {
            field: field?,
            op: op?,
            operand: operand?,
        }))
    }

    fn unary_filter(&mut self, json: &json::Value) -> Option<Filter> {
        self.object(json, &["field", "op"])?;
        let field = self.member_field(json, "field");
        let op = self.operator(json, UnaryOperator::from_rest_name);
        Some(Filter::Condition(Condition::Unary {
            field: field?,
            op: op?,
        }))
    }

    fn orders(&mut self, json: &json::Value) -> Option<Vec<Order>> {
        let Some(items) = json.as_array() else {
            return self.fail(PartRule::WrongType);
        };
        self.each(items, |reader, item| {
            reader.object(item, &["field", "direction"])?;
            let field = reader.member_field(item, "field");
            // An absent direction is ascending, as the REST API reads it.
            let direction = match item.get("direction") {
                None => Some(Direction::Ascending),
                Some(name) => reader.within(Step::Member("direction".to_owned()), |r| {
                    let name = r.text(name)?;
                    match Direction::from_rest_name(name) {
                        Some(direction) => Some(direction),
                        None => r.fail(PartRule::OperatorInvalid),
                    }
                }),
            };
            Some(Order {
                field: field?,
                direction: direction?,
            })
        })
    }

    fn cursor(&mut self, json: &json::Value) -> Option<Cursor> {
        self.object(json, &["values", "before"])?;
        let before = match json.get("before") {
            None => Some(false),
            Some(flag) => self.within(Step::Member("before".to_owned()), |reader| {
                match flag.as_bool() {
                    Some(flag) => Some(flag),
                    None => reader.fail(PartRule::WrongType),
                }
            }),
        };
        let values = match json.get("values") {
            None => Some(Vec::new()),
            Some(values) => self.within(Step::Member("values".to_owned()), |reader| {
                let Some(items) = values.as_array() else {
                    return reader.fail(PartRule::WrongType);
                };
                reader.each(items, Self::operand)
            }),
        };
        Some(Cursor {
            values: values?,
            before: before?,
        })
    }

    fn count(&mut self, json: &json::Value, rule: PartRule, range: (u64, u64)) -> Option<u32> {
        match json.as_u64() {
            Some(number) if (range.0..=range.1).contains(&number) => u32::try_from(number).ok(),
            _ => self.fail(rule),
        }
    }

    fn from(&mut self, json: &json::Value) -> Option<(String, bool)> {
        let Some([selector]) = json.as_array() else {
            return self.fail(PartRule::FromInvalid);
        };
        self.within(Step::Index(0), |reader| {
            reader.object(selector, &["collectionId", "allDescendants"])?;
            let all = match selector.get("allDescendants") {
                None => Some(false),
                Some(flag) => match flag.as_bool() {
                    Some(flag) => Some(flag),
                    None => reader.fail_at(
                        Step::Member("allDescendants".to_owned()),
                        PartRule::WrongType,
                    ),
                },
            };
            let id = reader.required(selector, "collectionId")?;
            let id = reader.within(Step::Member("collectionId".to_owned()), |r| {
                // An ID as the REST form holds it, never the text of a parent.
                let id = r.text(id)?;
                if is_id_segment(id) {
                    Some(id.to_owned())
                } else {
                    r.fail(PartRule::FromInvalid)
                }
            });
            Some((id?, all?))
        })
    }

    /// The REST `structuredQuery`, into a query of the root with no parameters declared but
    /// those already in `self.declared`.
    fn structured_query(
        &mut self,
        json: &json::Value,
        parent: Vec<ParentSegment>,
    ) -> Option<Query> {
        self.object(
            json,
            &[
                "select", "from", "where", "orderBy", "startAt", "endAt", "offset", "limit",
            ],
        )?;
        // A `select` that names no field returns every field, as none does (KC-626).
        let projection = match json.get("select") {
            None => Some(None),
            Some(select) => self.within(Step::Member("select".to_owned()), |reader| {
                reader.object(select, &["fields"])?;
                let Some(fields) = select.get("fields") else {
                    return Some(None);
                };
                reader.within(Step::Member("fields".to_owned()), |r| {
                    let Some(items) = fields.as_array() else {
                        return r.fail(PartRule::WrongType);
                    };
                    r.each(items, Self::field_reference)
                        .map(|fields| (!fields.is_empty()).then_some(fields))
                })
            }),
        };
        let from = match json.get("from") {
            None => self.fail_at(Step::Member("from".to_owned()), PartRule::Missing),
            Some(from) => self.within(Step::Member("from".to_owned()), |r| r.from(from)),
        };
        let filter = match json.get("where") {
            None => Some(None),
            Some(filter) => self
                .within(Step::Member("where".to_owned()), |r| r.filter(filter))
                .map(Some),
        };
        let orders = match json.get("orderBy") {
            None => Some(Vec::new()),
            Some(orders) => self.within(Step::Member("orderBy".to_owned()), |r| r.orders(orders)),
        };
        let cursor = |name: &str, reader: &mut Self| match json.get(name) {
            None => Some(None),
            Some(cursor) => reader
                .within(Step::Member(name.to_owned()), |r| r.cursor(cursor))
                .map(Some),
        };
        let start_at = cursor("startAt", self);
        let end_at = cursor("endAt", self);
        let offset = match json.get("offset") {
            None => Some(None),
            Some(offset) => self
                .within(Step::Member("offset".to_owned()), |r| {
                    r.count(offset, PartRule::OffsetRange, (0, i32::MAX as u64))
                })
                .map(Some),
        };
        let limit = match json.get("limit") {
            None => Some(None),
            Some(limit) => self
                .within(Step::Member("limit".to_owned()), |r| {
                    r.count(limit, PartRule::LimitRange, (1, MAX_LIMIT.into()))
                })
                .map(Some),
        };
        let orders = orders?;
        for (name, cursor) in [("startAt", &start_at), ("endAt", &end_at)] {
            if let Some(Some(cursor)) = cursor
                && cursor.values.len() > orders.len()
            {
                self.fail_at::<()>(Step::Member(name.to_owned()), PartRule::CursorTooLong);
                return None;
            }
        }
        let (collection_id, all_descendants) = from?;
        Some(Query {
            database: None,
            target: Target {
                parent,
                collection_id,
                all_descendants,
            },
            filter: filter?,
            orders,
            start_at: start_at?,
            end_at: end_at?,
            offset: offset?,
            limit: limit?,
            projection: projection?,
            parameters: Vec::new(),
            aggregations: Vec::new(),
        })
    }

    fn parameters(&mut self, json: &json::Value) -> Option<Vec<Parameter>> {
        let Some(items) = json.as_array() else {
            return self.fail(PartRule::WrongType);
        };
        self.each(items, |reader, item| {
            reader.object(item, &["name", "type", "whenEmpty"])?;
            let name = reader
                .required(item, "name")
                .and_then(|name| name.as_str())
                .filter(|name| is_parameter_name(name));
            let kind = reader
                .required(item, "type")
                .and_then(|kind| kind.as_str())
                .and_then(kind_from_rest_name);
            let when_empty = match item.get("whenEmpty") {
                None => Some(WhenEmpty::Error),
                Some(word) => word.as_str().and_then(WhenEmpty::from_json_name),
            };
            match (name, kind, when_empty) {
                (Some(name), Some(kind), Some(when_empty)) if !reader.declared.contains(name) => {
                    reader.declared.insert(name.to_owned());
                    Some(Parameter {
                        name: name.to_owned(),
                        kind,
                        when_empty,
                    })
                }
                _ => reader.fail(PartRule::ParameterInvalid),
            }
        })
    }

    fn aggregations(&mut self, json: &json::Value) -> Option<Vec<Aggregation>> {
        let Some(items) = json.as_array() else {
            return self.fail(PartRule::WrongType);
        };
        if items.is_empty() {
            return self.fail(PartRule::AggregationInvalid);
        }
        self.each(items, Self::aggregation)
    }

    fn aggregation(&mut self, json: &json::Value) -> Option<Aggregation> {
        let members = self.object(json, &["alias", "count", "sum", "avg"])?;
        let alias = match json.get("alias") {
            None => Some(None),
            Some(alias) => self
                .within(Step::Member("alias".to_owned()), |r| r.text(alias))
                .map(|alias| Some(alias.to_owned())),
        };
        let functions: Vec<&(String, json::Value)> =
            members.iter().filter(|(name, _)| name != "alias").collect();
        let [(name, inner)] = functions.as_slice() else {
            return self.fail(PartRule::AggregationInvalid);
        };
        let function = self.within(Step::Member(name.clone()), |reader| match name.as_str() {
            "count" => {
                reader.object(inner, &["upTo"])?;
                match inner.get("upTo") {
                    None => Some(AggregationFunction::Count { up_to: None }),
                    Some(bound) => {
                        let bound = match bound {
                            json::Value::String(digits) => digits.parse::<i64>().ok(),
                            json::Value::Number(number) => number.as_i64(),
                            _ => None,
                        };
                        match bound {
                            Some(bound) if bound >= 1 => {
                                Some(AggregationFunction::Count { up_to: Some(bound) })
                            }
                            _ => reader.fail(PartRule::AggregationInvalid),
                        }
                    }
                }
            }
            "sum" | "avg" => {
                reader.object(inner, &["field"])?;
                let field = reader.member_field(inner, "field")?;
                Some(if name == "sum" {
                    AggregationFunction::Sum(field)
                } else {
                    AggregationFunction::Average(field)
                })
            }
            _ => None,
        });
        Some(Aggregation {
            alias: alias?,
            function: function?,
        })
    }

    fn finish<T>(self, result: Option<T>) -> Result<T, QueryTextError> {
        match result {
            Some(value) if self.parts.is_empty() => Ok(value),
            _ => Err(QueryTextError::Parts {
                parts: self.parts,
                more: self.more,
            }),
        }
    }
}

/// The steps of the text that lead from a value to the place the converter names: an element
/// of an array is `arrayValue`, `values` and its index, a field of a map `mapValue`, `fields`
/// and its name.
fn text_steps(place: &[PlaceStep]) -> Vec<Step> {
    let mut steps = Vec::with_capacity(place.len().saturating_mul(3));
    for step in place {
        match step {
            PlaceStep::Element(index) => {
                steps.push(Step::Member("arrayValue".to_owned()));
                steps.push(Step::Member("values".to_owned()));
                steps.push(Step::Index(*index));
            }
            PlaceStep::Field(name) => {
                steps.push(Step::Member("mapValue".to_owned()));
                steps.push(Step::Member("fields".to_owned()));
                steps.push(Step::Member(name.clone()));
            }
            PlaceStep::Entry(index) => steps.push(Step::Index(*index)),
        }
    }
    steps
}

/// Whether a REST value holds `{"$parameter": …}` in place of an element of a list or a value
/// of a map; a map's field names are its data and are not looked at.
fn contains_parameter(json: &json::Value) -> bool {
    let Some([(name, inner)]) = json.as_object() else {
        return false;
    };
    match name.as_str() {
        "$parameter" => true,
        "arrayValue" => inner
            .get("values")
            .and_then(json::Value::as_array)
            .is_some_and(|items| items.iter().any(contains_parameter)),
        "mapValue" => inner
            .get("fields")
            .and_then(json::Value::as_object)
            .is_some_and(|fields| fields.iter().any(|(_, value)| contains_parameter(value))),
        _ => false,
    }
}

/// Reads `parent` as FS-303 writes it.
fn parent_segments(text: &str) -> Option<Vec<ParentSegment>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    let segments = text
        .split('/')
        .map(ParentSegment::parse)
        .collect::<Option<Vec<_>>>()?;
    let probe = Target {
        parent: segments,
        collection_id: "c".to_owned(),
        all_descendants: false,
    };
    probe.is_well_formed().then_some(probe.parent)
}

/// Reads the query JSON of FS-303 from its JSON value.
fn read_query_value(json: &json::Value) -> Result<Query, QueryTextError> {
    let mut reader = Reader::new();
    let result = read_firecraft(&mut reader, json)?;
    reader.finish(result)
}

fn read_firecraft(
    reader: &mut Reader,
    json: &json::Value,
) -> Result<Option<Query>, QueryTextError> {
    let Some(_) = reader.object(
        json,
        &[
            "firecraft",
            "formatVersion",
            "database",
            "parent",
            "structuredQuery",
            "parameters",
            "aggregations",
        ],
    ) else {
        return Ok(None);
    };
    if let Some(version) = json.get("formatVersion") {
        match version.as_u64() {
            Some(found) if found > QUERY_FORMAT_VERSION => {
                return Err(QueryTextError::NewerVersion { found });
            }
            Some(found) if found >= 1 => {}
            _ => {
                reader.fail_at::<()>(
                    Step::Member("formatVersion".to_owned()),
                    PartRule::VersionInvalid,
                );
            }
        }
    } else {
        reader.fail_at::<()>(Step::Member("formatVersion".to_owned()), PartRule::Missing);
    }
    match json.get("firecraft") {
        Some(json::Value::String(word)) if word == "query" => {}
        Some(_) => {
            reader.fail_at::<()>(Step::Member("firecraft".to_owned()), PartRule::NotQuery);
        }
        None => {
            reader.fail_at::<()>(Step::Member("firecraft".to_owned()), PartRule::Missing);
        }
    }
    let database = match json.get("database") {
        None => Some(None),
        Some(database) => match database.as_str() {
            Some(id) if check_database_id(id).is_ok() => Some(Some(id.to_owned())),
            _ => reader.fail_at(
                Step::Member("database".to_owned()),
                PartRule::DatabaseInvalid,
            ),
        },
    };
    let parent = match reader.required(json, "parent") {
        None => None,
        Some(parent) => match parent.as_str().and_then(parent_segments) {
            Some(segments) => Some(segments),
            None => reader.fail_at(Step::Member("parent".to_owned()), PartRule::ParentInvalid),
        },
    };
    // Parameters first, so that the operands that name them can be checked.
    let parameters = match json.get("parameters") {
        None => Some(Vec::new()),
        Some(parameters) => reader.within(Step::Member("parameters".to_owned()), |r| {
            r.parameters(parameters)
        }),
    };
    let aggregations = match json.get("aggregations") {
        None => Some(Vec::new()),
        Some(aggregations) => reader.within(Step::Member("aggregations".to_owned()), |r| {
            r.aggregations(aggregations)
        }),
    };
    let query = match reader.required(json, "structuredQuery") {
        None => None,
        Some(structured) => reader.within(Step::Member("structuredQuery".to_owned()), |r| {
            r.structured_query(structured, parent.clone().unwrap_or_default())
        }),
    };
    let (Some(mut query), Some(database), Some(_), Some(parameters), Some(aggregations)) =
        (query, database, parent, parameters, aggregations)
    else {
        return Ok(None);
    };
    query.database = database;
    query.parameters = parameters;
    query.aggregations = aggregations;
    Ok(Some(query))
}

/// Reads FireCraft's query JSON (FS-303) within [`QUERY_LIMITS`]: every older version, a newer
/// one refused.
///
/// # Errors
///
/// [`QueryTextError`]: the text is not JSON or beyond its limits, newer, or has parts that
/// cannot be represented.
pub fn read_query(input: &[u8]) -> Result<Query, QueryTextError> {
    let json = json::read(input, QUERY_LIMITS).map_err(QueryTextError::Read)?;
    read_query_value(&json)
}

/// Whether `text` is the address of a Firebase or Google Cloud console page, written with its
/// scheme or without it, as a browser's address bar often copies it (FS-210).
fn is_console_address(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|scheme| lower.strip_prefix(scheme))
        .unwrap_or(lower.as_str());
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    ["console.firebase.google.com", "console.cloud.google.com"]
        .iter()
        .any(|host| {
            rest.strip_prefix(host)
                .is_some_and(|after| after.is_empty() || after.starts_with(['/', '?', '#', ':']))
        })
}

/// Reads a query the user pasted (FS-210, UX-343): FireCraft's query JSON, a REST
/// `structuredQuery` alone, or a `runQuery` body (`structuredQuery`, and `parent`, the full
/// name of the database's documents or of a document under it). `connection` is the database
/// of the tab, whose project a `parent` must name: one naming another database of that project
/// sets the query's `database`.
///
/// # Errors
///
/// [`QueryTextError`]: a console address, text that is not JSON or beyond 1 MiB or a depth of
/// 64, a newer version, a `parent` of another project, or every part that cannot be
/// represented (a `runQuery` member other than these two, a `structuredAggregationQuery`).
pub fn read_pasted(input: &[u8], connection: &DatabaseName) -> Result<Query, QueryTextError> {
    if input.len() <= MAX_QUERY_BYTES && std::str::from_utf8(input).is_ok_and(is_console_address) {
        return Err(QueryTextError::ConsoleAddress);
    }
    let json = json::read(input, QUERY_LIMITS).map_err(QueryTextError::Read)?;
    if json.get("firecraft").is_some() {
        return read_query_value(&json);
    }
    let mut reader = Reader::new();
    if let Some(structured) = json.get("structuredQuery") {
        reader.object(&json, &["structuredQuery", "parent"]);
        let (database, parent) = match json.get("parent") {
            None => (None, Some(Vec::new())),
            Some(parent) => match parent.as_str().and_then(split_parent) {
                Some((project, _, _)) if project != connection.project() => {
                    return Err(QueryTextError::OtherProject {
                        project: project.to_owned(),
                    });
                }
                // The database becomes the query JSON's `database`, which must be an ID the
                // reader of the query JSON reads back (KC-522).
                Some((_, database, _)) if check_database_id(database).is_err() => (
                    None,
                    reader.fail_at(Step::Member("parent".to_owned()), PartRule::DatabaseInvalid),
                ),
                Some((_, database, segments)) => (
                    (database != connection.database()).then(|| database.to_owned()),
                    Some(segments),
                ),
                None => (
                    None,
                    reader.fail_at(Step::Member("parent".to_owned()), PartRule::ParentInvalid),
                ),
            },
        };
        let query = reader.within(Step::Member("structuredQuery".to_owned()), |r| {
            r.structured_query(structured, parent.clone().unwrap_or_default())
        });
        let query = parent.and(query).map(|mut query| {
            query.database = database;
            query
        });
        return reader.finish(query);
    }
    let query = reader.structured_query(&json, Vec::new());
    reader.finish(query)
}

/// Splits a `runQuery` parent, `projects/{p}/databases/{d}/documents` or a document's full
/// name, into the project, the database and the parent's segments.
fn split_parent(text: &str) -> Option<(&str, &str, Vec<ParentSegment>)> {
    let rest = text.strip_prefix("projects/")?;
    let (project, rest) = rest.split_once("/databases/")?;
    let (database, path) = match rest.split_once('/') {
        Some((database, path)) => (database, path),
        None => return None,
    };
    if project.is_empty() || project.contains('/') || database.is_empty() {
        return None;
    }
    // A REST parent is a resource name: every segment of it is an ID as it is, never a
    // wildcard and never written with doubled braces (KC-496).
    let segments = if path == "documents" {
        Vec::new()
    } else {
        let segments: Vec<ParentSegment> = path
            .strip_prefix("documents/")?
            .split('/')
            .map(|id| is_id_segment(id).then(|| ParentSegment::Id(id.to_owned())))
            .collect::<Option<_>>()?;
        segments.len().is_multiple_of(2).then_some(segments)?
    };
    Some((project, database, segments))
}
