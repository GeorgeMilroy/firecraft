//! The wire form: a typed tree that mirrors the REST messages of `runQuery` and
//! `runAggregationQuery` one to one (KC-034, KC-460, KC-496), holding this crate's values and
//! field paths and no JSON; and the conversion from a [`Query`], which decides what is actually
//! sent (FS-044, FS-207, FS-303, FS-305, FS-009).
//!
//! | Node | REST member |
//! | --- | --- |
//! | [`RunQueryRequest`] | the `runQuery` body: `parent` in the path, `structuredQuery` |
//! | [`RunAggregationQueryRequest`] | the `runAggregationQuery` body: `structuredAggregationQuery` |
//! | [`StructuredQuery`] | `StructuredQuery`: `select`, `from`, `where`, `orderBy`, `startAt`, `endAt`, `offset`, `limit` |
//! | [`Projection`] | `select`: `{fields: [FieldReference]}` |
//! | [`CollectionSelector`] | an item of `from`: `collectionId`, `allDescendants` |
//! | [`WireFilter`] | `Filter`: one of `compositeFilter`, `fieldFilter`, `unaryFilter` |
//! | [`CompositeFilter`] | `compositeFilter`: `op` (`AND`, `OR`), `filters` |
//! | [`FieldFilter`] | `fieldFilter`: `field`, `op` (`FieldFilter.Operator`), `value` |
//! | [`UnaryFilter`] | `unaryFilter`: `op` (`UnaryFilter.Operator`), `field` |
//! | [`FieldPath`] in a field | `FieldReference`: `{fieldPath: "<FieldPath::format>"}` |
//! | [`WireOrder`] | an item of `orderBy`: `field`, `direction` (`ASCENDING`, `DESCENDING`) |
//! | [`WireCursor`] | `Cursor`: `values` (REST values), `before` |
//! | `offset`, `limit` | `offset`, `limit` (32-bit integers) |
//! | [`StructuredAggregationQuery`] | `structuredQuery`, `aggregations` |
//! | [`WireAggregation`] | `Aggregation`: `alias`, and one of `count` (`upTo`), `sum` (`field`), `avg` (`field`) |
//!
//! Every [`Value`] is written in the REST form of KC-483 (see [`crate::firestore::rest`]).
//!
//! The `readTime` of a page or an aggregation (FS-011) is not part of the tree: it is a
//! parameter of the client's query calls, which write it into the request body, never into the
//! address (KC-546), so that the same prepared request can be read at any time.

use std::collections::BTreeSet;
use std::fmt;

use crate::error::Error;
use crate::firestore::{DatabaseName, Document, FieldPath, Value};

use super::builder::{
    cursor_values, hidden_additions, invalid, projection_additions, rebase_document_names,
    written_order,
};
use super::model::{
    AggregationFunction, Condition, Cursor, Direction, FieldOperator, Filter, GroupOperator,
    Operand, ParentSegment, Query, UnaryOperator,
};

/// `select`.
#[derive(Clone, PartialEq, Eq)]
pub struct Projection {
    /// `fields`.
    pub fields: Vec<FieldPath>,
}

/// An item of `from`.
#[derive(Clone, PartialEq, Eq)]
pub struct CollectionSelector {
    /// `collectionId`.
    pub collection_id: String,
    /// `allDescendants`.
    pub all_descendants: bool,
}

/// `compositeFilter`.
#[derive(Clone, PartialEq, Eq)]
pub struct CompositeFilter {
    /// `op`.
    pub op: GroupOperator,
    /// `filters`.
    pub filters: Vec<WireFilter>,
}

/// `fieldFilter`.
#[derive(Clone, PartialEq, Eq)]
pub struct FieldFilter {
    /// `field`.
    pub field: FieldPath,
    /// `op`.
    pub op: FieldOperator,
    /// `value`.
    pub value: Value,
}

/// `unaryFilter`.
#[derive(Clone, PartialEq, Eq)]
pub struct UnaryFilter {
    /// `op`.
    pub op: UnaryOperator,
    /// `field`.
    pub field: FieldPath,
}

/// `Filter`: exactly one of its three members.
#[derive(Clone, PartialEq, Eq)]
pub enum WireFilter {
    /// `compositeFilter`.
    Composite(CompositeFilter),
    /// `fieldFilter`.
    Field(FieldFilter),
    /// `unaryFilter`.
    Unary(UnaryFilter),
}

/// An item of `orderBy`.
#[derive(Clone, PartialEq, Eq)]
pub struct WireOrder {
    /// `field`.
    pub field: FieldPath,
    /// `direction`.
    pub direction: Direction,
}

/// `Cursor`.
#[derive(Clone, PartialEq, Eq)]
pub struct WireCursor {
    /// `values`.
    pub values: Vec<Value>,
    /// `before`.
    pub before: bool,
}

/// `StructuredQuery`.
#[derive(Clone, PartialEq, Eq)]
pub struct StructuredQuery {
    /// `select`.
    pub select: Option<Projection>,
    /// `from`.
    pub from: Vec<CollectionSelector>,
    /// `where`.
    pub filter: Option<WireFilter>,
    /// `orderBy`.
    pub order_by: Vec<WireOrder>,
    /// `startAt`.
    pub start_at: Option<WireCursor>,
    /// `endAt`.
    pub end_at: Option<WireCursor>,
    /// `offset`.
    pub offset: Option<u32>,
    /// `limit`.
    pub limit: Option<u32>,
}

/// The function of an `Aggregation`.
#[derive(Clone, PartialEq, Eq)]
pub enum WireAggregationFunction {
    /// `count`, with `upTo`.
    Count {
        /// `upTo`.
        up_to: Option<i64>,
    },
    /// `sum`, with `field`.
    Sum(FieldPath),
    /// `avg`, with `field`.
    Avg(FieldPath),
}

/// `Aggregation`.
#[derive(Clone, PartialEq, Eq)]
pub struct WireAggregation {
    /// `alias`.
    pub alias: Option<String>,
    /// `count`, `sum` or `avg`.
    pub function: WireAggregationFunction,
}

/// `StructuredAggregationQuery`.
#[derive(Clone, PartialEq, Eq)]
pub struct StructuredAggregationQuery {
    /// `structuredQuery`.
    pub structured_query: StructuredQuery,
    /// `aggregations`.
    pub aggregations: Vec<WireAggregation>,
}

/// A `runQuery` request: the `parent` of its path, and its body.
#[derive(Clone, PartialEq, Eq)]
pub struct RunQueryRequest {
    /// `parent`: `projects/{p}/databases/{d}/documents`, or a document's full name.
    pub parent: String,
    /// `structuredQuery`.
    pub structured_query: StructuredQuery,
}

/// A `runAggregationQuery` request.
#[derive(Clone, PartialEq, Eq)]
pub struct RunAggregationQueryRequest {
    /// `parent`, as [`RunQueryRequest::parent`].
    pub parent: String,
    /// `structuredAggregationQuery`.
    pub structured_aggregation_query: StructuredAggregationQuery,
}

macro_rules! opaque_debug {
    ($($name:ident),+) => {
        $(
            impl fmt::Debug for $name {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str(stringify!($name))
                }
            }
        )+
    };
}

opaque_debug!(
    Projection,
    CollectionSelector,
    CompositeFilter,
    FieldFilter,
    UnaryFilter,
    WireFilter,
    WireOrder,
    WireCursor,
    StructuredQuery,
    WireAggregationFunction,
    WireAggregation,
    StructuredAggregationQuery,
    RunQueryRequest,
    RunAggregationQueryRequest
);

/// The smallest page size (FS-009).
pub const MIN_PAGE_SIZE: u32 = 10;

/// The largest page size (FS-009).
pub const MAX_PAGE_SIZE: u32 = 1_000;

/// The page to read (FS-009, FS-044).
#[derive(Clone, Copy)]
pub struct Page<'a> {
    /// The page size of the tab or the setting, 10 to 1,000 (FS-009).
    pub page_size: u32,
    /// How many documents are already loaded.
    pub loaded: u64,
    /// The last loaded document, after which the page starts; `None` for the first page.
    pub after: Option<&'a Document>,
}

impl fmt::Debug for Page<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Page")
            .field("page_size", &self.page_size)
            .field("loaded", &self.loaded)
            .field("after", &self.after.is_some())
            .finish()
    }
}

/// A page's request, and the fields FireCraft added to the projection, which the view does not
/// show (FS-044).
#[derive(Clone, PartialEq, Eq)]
pub struct PreparedPage {
    /// The request.
    pub request: RunQueryRequest,
    /// The fields added to the projection, but any that holds a projected field: what the view
    /// leaves out of each document never holds a field the user asked for.
    pub hidden_fields: Vec<FieldPath>,
}

impl fmt::Debug for PreparedPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "PreparedPage(<{} hidden fields>)",
            self.hidden_fields.len()
        )
    }
}

fn unresolved() -> Error {
    invalid(crate::text!("parameter_unresolved"))
}

fn value_of(operand: &Operand) -> Result<Value, Error> {
    match operand {
        Operand::Value(value) => Ok(value.clone()),
        Operand::Parameter(_) => Err(unresolved()),
    }
}

fn wire_filter(filter: &Filter) -> Result<WireFilter, Error> {
    Ok(match filter {
        Filter::Group { op, filters } => WireFilter::Composite(CompositeFilter {
            op: *op,
            filters: filters.iter().map(wire_filter).collect::<Result<_, _>>()?,
        }),
        Filter::Condition(Condition::Field { field, op, operand }) => {
            WireFilter::Field(FieldFilter {
                field: field.clone(),
                op: *op,
                value: value_of(operand)?,
            })
        }
        Filter::Condition(Condition::Unary { field, op }) => WireFilter::Unary(UnaryFilter {
            op: *op,
            field: field.clone(),
        }),
    })
}

fn wire_cursor(cursor: &Cursor) -> Result<WireCursor, Error> {
    Ok(WireCursor {
        values: cursor
            .values
            .iter()
            .map(value_of)
            .collect::<Result<_, _>>()?,
        before: cursor.before,
    })
}

/// The `parent` of a request on `database`: its documents, or the document the query runs
/// under.
///
/// # Errors
///
/// `firestore.query_invalid` with the rule `parameter_unresolved` while the parent holds a
/// wildcard.
pub fn request_parent(query: &Query, database: &DatabaseName) -> Result<String, Error> {
    let mut parent = format!("{}/documents", database.format());
    for segment in &query.target.parent {
        match segment {
            ParentSegment::Id(id) => {
                parent.push('/');
                parent.push_str(id);
            }
            ParentSegment::Wildcard(_) => return Err(unresolved()),
        }
    }
    Ok(parent)
}

/// The structured query as the user built it, document names moved into `database` (FS-303),
/// with no paging added: the base both conversions start from.
fn as_built(query: &Query, database: &DatabaseName) -> Result<StructuredQuery, Error> {
    if query.needs_answers() {
        return Err(unresolved());
    }
    let query = rebase_document_names(query, database);
    Ok(StructuredQuery {
        select: query.projected_fields().map(|fields| Projection {
            fields: fields.to_vec(),
        }),
        from: vec![CollectionSelector {
            collection_id: query.target.collection_id.clone(),
            all_descendants: query.target.all_descendants,
        }],
        filter: query.filter.as_ref().map(wire_filter).transpose()?,
        order_by: query
            .orders
            .iter()
            .map(|order| WireOrder {
                field: order.field.clone(),
                direction: order.direction,
            })
            .collect(),
        start_at: query.start_at.as_ref().map(wire_cursor).transpose()?,
        end_at: query.end_at.as_ref().map(wire_cursor).transpose()?,
        offset: query.offset,
        limit: query.limit,
    })
}

/// The request of one page of `query` on `database` (FS-044, FS-009, FS-207); `None` once the
/// query's own limit is reached, when no page is asked for.
///
/// - `orderBy` is the full order of [`written_order`], on every page.
/// - `limit` is the page size, or what is left of the query's limit when that is smaller.
/// - `offset` is sent only with the first page, and only when the user set one.
/// - The first page starts at the user's start cursor; each next one at a `startAt` cursor
///   whose `before` is false holding the last loaded document's value of each order, its name
///   last as a reference in `database`, which replaces the user's start cursor. The user's end
///   cursor is sent with every page.
/// - With a projection, every field of the order but `__name__` that it does not cover is added
///   to it, and returned as [`PreparedPage::hidden_fields`], unless it holds a projected field.
/// - Each document name in a condition or a cursor is moved into `database` (FS-303).
///
/// No cursor ever holds more values than `orderBy` has entries.
///
/// # Errors
///
/// `firestore.query_invalid` with the rule `page_size` for a page size outside
/// [`MIN_PAGE_SIZE`] to [`MAX_PAGE_SIZE`] (FS-009), which would otherwise be sent as a limit of
/// 0 or one the server does not page by; `parameter_unresolved` for a query that still has a
/// parameter or a wildcard (run [`super::resolve`] first); or `cursor_field_missing` when the
/// last loaded document lacks a field of the order.
pub fn prepare_page(
    query: &Query,
    database: &DatabaseName,
    page: &Page<'_>,
) -> Result<Option<PreparedPage>, Error> {
    if !(MIN_PAGE_SIZE..=MAX_PAGE_SIZE).contains(&page.page_size) {
        return Err(invalid(crate::text!("page_size"))
            .with_fact(crate::text!("found"), page.page_size)
            .with_fact(crate::text!("minimum"), MIN_PAGE_SIZE)
            .with_fact(crate::text!("maximum"), MAX_PAGE_SIZE));
    }
    let mut limit = page.page_size;
    if let Some(total) = query.limit {
        let left = u64::from(total).saturating_sub(page.loaded);
        if left == 0 {
            return Ok(None);
        }
        limit = limit.min(u32::try_from(left).unwrap_or(u32::MAX));
    }
    let mut structured = as_built(query, database)?;
    let orders = written_order(query);
    structured.order_by = orders
        .iter()
        .map(|order| WireOrder {
            field: order.field.clone(),
            direction: order.direction,
        })
        .collect();
    structured.limit = Some(limit);
    if let Some(after) = page.after {
        structured.offset = None;
        structured.start_at = Some(WireCursor {
            values: cursor_values(&orders, after, database)?,
            before: false,
        });
    }
    if let Some(select) = &mut structured.select {
        select.fields.extend(projection_additions(query));
    }
    Ok(Some(PreparedPage {
        request: RunQueryRequest {
            parent: request_parent(query, database)?,
            structured_query: structured,
        },
        hidden_fields: hidden_additions(query),
    }))
}

/// The aliases the aggregations of `query` are sent with. One without an alias is sent without:
/// the server then names its result `field_1`, `field_2`, … (KC-460). When the user's aliases
/// include such a name, which of two results would carry it is not documented, so each aggregation
/// without an alias is sent with the first such name no other has.
fn sent_aliases(query: &Query) -> Vec<Option<String>> {
    let server_name = |number: usize| format!("field_{number}");
    let given: BTreeSet<&str> = query
        .aggregations
        .iter()
        .filter_map(|aggregation| aggregation.alias.as_deref())
        .collect();
    let clash = (1..=query.aggregations.len().saturating_sub(given.len()))
        .any(|number| given.contains(server_name(number).as_str()));
    let mut free = (1_usize..)
        .map(server_name)
        .filter(|name| !given.contains(name.as_str()));
    query
        .aggregations
        .iter()
        .map(|aggregation| match &aggregation.alias {
            Some(alias) => Some(alias.clone()),
            None if clash => free.next(),
            None => None,
        })
        .collect()
}

/// The request of the aggregations of `query` on `database` (FS-047): the query as the user
/// built it, without the orders and cursors of paging, document names moved into `database`. An
/// aggregation without an alias is given one when another's alias is a name the server could give
/// its result.
///
/// # Errors
///
/// `firestore.query_invalid` with the rule `parameter_unresolved` as [`prepare_page`], or
/// `aggregations` when the query holds none or more than five (KC-460).
pub fn prepare_aggregation(
    query: &Query,
    database: &DatabaseName,
) -> Result<RunAggregationQueryRequest, Error> {
    if query.aggregations.is_empty() || query.aggregations.len() > super::checks::MAX_AGGREGATIONS {
        return Err(invalid(crate::text!("aggregations")));
    }
    Ok(RunAggregationQueryRequest {
        parent: request_parent(query, database)?,
        structured_aggregation_query: StructuredAggregationQuery {
            structured_query: as_built(query, database)?,
            aggregations: query
                .aggregations
                .iter()
                .zip(sent_aliases(query))
                .map(|(aggregation, alias)| WireAggregation {
                    alias,
                    function: match &aggregation.function {
                        AggregationFunction::Count { up_to } => {
                            WireAggregationFunction::Count { up_to: *up_to }
                        }
                        AggregationFunction::Sum(field) => {
                            WireAggregationFunction::Sum(field.clone())
                        }
                        AggregationFunction::Average(field) => {
                            WireAggregationFunction::Avg(field.clone())
                        }
                    },
                })
                .collect(),
        },
    })
}
