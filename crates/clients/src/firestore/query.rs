//! Queries: one page of `runQuery` (KC-033, KC-468) and the aggregations of
//! `runAggregationQuery` (KC-193, KC-460, KC-530), each sent as the query model prepared it.
//!
//! The client never builds a query of its own. It takes the request of
//! `firecraft_model::firestore::query::prepare_page` or `prepare_aggregation`, writes its tree
//! as the REST JSON it mirrors member for member, and puts its `parent` into the address
//! (FS-306): `…/documents:runQuery` for the database root, `…/documents/{path}:runQuery` under a
//! document. A read time the caller gives is sent in the body (FS-011, KC-546, KC-569); the
//! caller decides when one is still young enough.
//!
//! # A page of a query
//!
//! The answer is a stream of messages (a JSON array, KC-033). It is read one message at a time,
//! and each document is handed on as soon as its message is read, so that the caller can show it
//! and stop between two documents (ARC-037, FS-052). A message that carries an error ends the
//! stream (KC-468): what arrived before it is kept, and the page reports the error with the
//! count. An answer whose body breaks off before its first document is asked again (ARC-052);
//! after one arrived, never. A document that this version cannot read, but whose name it can, hides
//! no other (SEC-061): it is told as [`Arrival::Unread`] and counted, and the reading goes on. The
//! page's read time is that of its last message that carries one (FS-011, KC-584),
//! and the next page starts after its last document (FS-044).
//!
//! The meter's reads (FS-140): one per document received, those received before the caller
//! stopped included; one per result skipped by an offset, from `skippedResults`, summed over the
//! messages on a real database (KC-112) and the largest value on an emulator, which repeats the
//! whole offset on every message (KC-533), never more than the offset sent; and one for a query
//! that ran and returned no document (KC-501), which a refused one did not, whether it was refused
//! by the HTTP status or by the first message of a success. An attempt that broke off and was
//! retried is counted too. A query with more than one range field is also billed
//! for the index entries it read (KC-500), which FireCraft cannot see: the page says so, and its
//! reads are then the least it cost.
//!
//! # Aggregations
//!
//! One to five aggregations in one request (KC-460). Each result is typed by its function: a
//! count is an integer, a sum an integer or a double (KC-462), an average a double or null
//! (KC-463); anything else is refused as an answer that is not what the API documents. A result
//! is labelled by its alias, or by the name the server gives one without (`field_1`, …, KC-460,
//! KC-534); an answer in which two results would carry one name is refused. The meter's reads are estimates (FS-142): one per 1,000 documents a count returned,
//! at least one, and one per sum or average.

use std::collections::BTreeSet;
use std::fmt;
use std::ops::ControlFlow;

use firecraft_model::firestore::query::is_document_name;
use firecraft_model::firestore::query::wire::{
    RunAggregationQueryRequest, RunQueryRequest, StructuredQuery, WireAggregation,
    WireAggregationFunction, WireCursor, WireFilter,
};
use firecraft_model::firestore::{
    CollectionPath, DatabaseName, Document, DocumentPath, FieldPath, Map, Timestamp, Value,
};
use firecraft_model::json::{self, Limits, Number, Style};
use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_ports::{HttpRequest, Method};

use super::address::{Target, address};
use super::stream::{MessageStream, StreamError, for_each_message};
use super::wire::{
    document_path, read_document, read_fields, read_timestamp, read_value, write_timestamp,
    write_value,
};
use super::{
    Counts, DOCUMENTS_ANSWER_LIMIT, FirestoreDatabase, FirestoreError, MAX_JSON_DEPTH, PlaceStep,
    StreamEnd, unreadable, unreadable_text, unreadable_value,
};
use crate::refusal::Refusal;
use crate::request::Request;
use crate::retry::{ChunkSink, Retrier};

#[cfg(test)]
pub(crate) mod tests;

/// The most bytes of an aggregation's answer: SEC-061's limit of `runAggregationQuery`.
pub const AGGREGATION_ANSWER_LIMIT: usize = 1024 * 1024;

/// The code of a prepared request whose `parent` is not a document of the database it is sent
/// to, or not the database's root: the request was prepared for another database.
pub const PARENT_INVALID: ErrorCode = error_code!("firestore.parent_invalid");

/// How many documents a count covers per estimated read (FS-142).
const COUNT_PER_READ: u64 = 1000;

// ----- the address and the body ----------------------------------------------------------------

/// Where `parent` points in `database`: the root, or a document under it.
fn parent_path(database: &FirestoreDatabase, parent: &str) -> Result<Option<DocumentPath>, Error> {
    let root = format!("{}/documents", database.name().format());
    let invalid = || Error::new(Category::Internal, PARENT_INVALID);
    let Some(rest) = parent.strip_prefix(root.as_str()) else {
        return Err(invalid());
    };
    if rest.is_empty() {
        return Ok(None);
    }
    let path = rest
        .strip_prefix('/')
        .and_then(DocumentPath::from_text)
        .ok_or_else(invalid)?;
    Ok(Some(path))
}

/// The POST of `verb` to `parent` in `database`, with `body`.
fn request_to(
    database: &FirestoreDatabase,
    parent: &str,
    verb: &'static str,
    body: Vec<(String, json::Value)>,
) -> Result<HttpRequest, Error> {
    let path = parent_path(database, parent)?;
    let target = match &path {
        None => Target::Root(database, verb),
        Some(document) => Target::Document(database, document, verb),
    };
    Ok(address(Method::Post, target, &[])?
        .with_header("content-type", "application/json")?
        .with_body(json::write(&json::Value::Object(body), Style::Compact).into_bytes()))
}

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

fn filter_json(filter: &WireFilter) -> json::Value {
    match filter {
        WireFilter::Composite(composite) => object(vec![(
            "compositeFilter",
            object(vec![
                ("op", string(composite.op.rest_name())),
                (
                    "filters",
                    json::Value::Array(composite.filters.iter().map(filter_json).collect()),
                ),
            ]),
        )]),
        WireFilter::Field(field) => object(vec![(
            "fieldFilter",
            object(vec![
                ("field", field_reference(&field.field)),
                ("op", string(field.op.rest_name())),
                ("value", write_value(&field.value)),
            ]),
        )]),
        WireFilter::Unary(unary) => object(vec![(
            "unaryFilter",
            object(vec![
                ("op", string(unary.op.rest_name())),
                ("field", field_reference(&unary.field)),
            ]),
        )]),
    }
}

fn cursor_json(cursor: &WireCursor) -> json::Value {
    object(vec![
        (
            "values",
            json::Value::Array(cursor.values.iter().map(write_value).collect()),
        ),
        ("before", json::Value::Bool(cursor.before)),
    ])
}

/// The REST `StructuredQuery` of `query`: `select`, `from`, `where`, `orderBy`, `startAt`,
/// `endAt`, `offset`, `limit`, each when set, in that order (the order of the query JSON).
#[must_use]
pub fn structured_query_json(query: &StructuredQuery) -> json::Value {
    let mut members = Vec::new();
    if let Some(select) = &query.select {
        members.push((
            "select",
            object(vec![(
                "fields",
                json::Value::Array(select.fields.iter().map(field_reference).collect()),
            )]),
        ));
    }
    members.push((
        "from",
        json::Value::Array(
            query
                .from
                .iter()
                .map(|selector| {
                    let mut members = vec![("collectionId", string(&selector.collection_id))];
                    if selector.all_descendants {
                        members.push(("allDescendants", json::Value::Bool(true)));
                    }
                    object(members)
                })
                .collect(),
        ),
    ));
    if let Some(filter) = &query.filter {
        members.push(("where", filter_json(filter)));
    }
    if !query.order_by.is_empty() {
        members.push((
            "orderBy",
            json::Value::Array(
                query
                    .order_by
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

fn aggregation_json(aggregation: &WireAggregation) -> json::Value {
    let mut members = Vec::new();
    if let Some(alias) = &aggregation.alias {
        members.push(("alias", string(alias)));
    }
    match &aggregation.function {
        WireAggregationFunction::Count { up_to } => members.push((
            "count",
            object(
                up_to
                    .iter()
                    .map(|bound| ("upTo", string(&bound.to_string())))
                    .collect(),
            ),
        )),
        WireAggregationFunction::Sum(field) => {
            members.push(("sum", object(vec![("field", field_reference(field))])));
        }
        WireAggregationFunction::Avg(field) => {
            members.push(("avg", object(vec![("field", field_reference(field))])));
        }
    }
    object(members)
}

fn with_read_time(
    mut body: Vec<(String, json::Value)>,
    read_time: Option<Timestamp>,
) -> Vec<(String, json::Value)> {
    if let Some(time) = read_time {
        body.push(("readTime".to_owned(), write_timestamp(time)));
    }
    body
}

/// The `runQuery` request of one page, prepared by the query model, read at `read_time` when one
/// is given (FS-011).
///
/// # Errors
///
/// The address's ([`super::address`]); [`PARENT_INVALID`] for a request prepared for another
/// database.
pub fn run_query_request(
    database: &FirestoreDatabase,
    request: &RunQueryRequest,
    read_time: Option<Timestamp>,
) -> Result<HttpRequest, Error> {
    let body = vec![(
        "structuredQuery".to_owned(),
        structured_query_json(&request.structured_query),
    )];
    request_to(
        database,
        &request.parent,
        ":runQuery",
        with_read_time(body, read_time),
    )
}

/// The `runAggregationQuery` request of `request`, prepared by the query model, read at
/// `read_time` when one is given (FS-011, KC-568).
///
/// # Errors
///
/// As [`run_query_request`].
pub fn run_aggregation_request(
    database: &FirestoreDatabase,
    request: &RunAggregationQueryRequest,
    read_time: Option<Timestamp>,
) -> Result<HttpRequest, Error> {
    let query = &request.structured_aggregation_query;
    let body = vec![(
        "structuredAggregationQuery".to_owned(),
        object(vec![
            (
                "structuredQuery",
                structured_query_json(&query.structured_query),
            ),
            (
                "aggregations",
                json::Value::Array(query.aggregations.iter().map(aggregation_json).collect()),
            ),
        ]),
    )];
    request_to(
        database,
        &request.parent,
        ":runAggregationQuery",
        with_read_time(body, read_time),
    )
}

// ----- a page of a query -----------------------------------------------------------------------

/// What a message of the answer brought, as the caller is handed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// A document.
    Document(Document),
    /// One more document that this version cannot read. Nothing of it is told but that it is there.
    Unread,
}

/// What one page of a query gave, as far as its answer went.
#[derive(Clone, PartialEq, Eq)]
pub struct QueryPage {
    /// How many documents the page holds, those that could not be read included.
    pub received: u64,
    /// How many of them this version cannot read (SEC-061): the others are handed on.
    pub unread: u64,
    /// The read time of the page: that of the last message that carried one (FS-011, KC-584).
    pub read_time: Option<Timestamp>,
    /// Whether more may follow (FS-009): the page came back with as many documents as its
    /// `limit` asked, or the caller stopped it. Whether the query's own limit is reached is the
    /// query model's to say, by preparing no next page.
    pub more_may_follow: bool,
    /// The last document received: the next page starts after it (FS-044). When `last_unread` is
    /// set, it holds only those of its fields that could be read, and is never to be shown.
    pub last: Option<Document>,
    /// The last document received is one of those that could not be read.
    pub last_unread: bool,
    /// The results skipped by the offset, as FS-140 counts them.
    pub skipped: u64,
    /// Whether the caller stopped reading before the answer's end.
    pub stopped: bool,
    /// Whether the query has more than one range field, so that Google also bills the index
    /// entries it read (KC-500): `counts.reads` is then the least it cost (`~`).
    pub reads_at_least: bool,
    /// The reads for the meter (FS-140).
    pub counts: Counts,
}

/// Shows counts only: a document is remote data.
impl fmt::Debug for QueryPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueryPage")
            .field("received", &self.received)
            .field("unread", &self.unread)
            .field("read_time", &self.read_time.is_some())
            .field("more_may_follow", &self.more_may_follow)
            .field("last", &self.last.is_some())
            .field("last_unread", &self.last_unread)
            .field("skipped", &self.skipped)
            .field("stopped", &self.stopped)
            .field("reads_at_least", &self.reads_at_least)
            .field("counts", &self.counts)
            .finish()
    }
}

/// A page of a query that ended in an error: the error, and what arrived before it (KC-468).
#[derive(Clone, PartialEq, Eq)]
pub struct QueryFailure {
    /// The error.
    pub error: FirestoreError,
    /// What arrived before it: the documents handed on stay shown, and are counted (FS-052).
    pub page: QueryPage,
}

impl fmt::Debug for QueryFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueryFailure")
            .field("error", &self.error)
            .field("page", &self.page)
            .finish()
    }
}

/// Whether `query` has more than one range field as KC-500 counts them: each field of an
/// inequality (KC-492 counting IS_NOT_NULL and IS_NOT_NAN as `!=`), `__name__` when it is
/// ordered on, and each ordered field when another range field exists.
fn has_several_range_fields(query: &StructuredQuery) -> bool {
    fn inequalities<'a>(filter: &'a WireFilter, into: &mut BTreeSet<&'a FieldPath>) {
        match filter {
            WireFilter::Composite(composite) => {
                for each in &composite.filters {
                    inequalities(each, into);
                }
            }
            WireFilter::Field(field) if field.op.is_inequality() => {
                into.insert(&field.field);
            }
            WireFilter::Unary(unary) if unary.op.is_inequality() => {
                into.insert(&unary.field);
            }
            WireFilter::Field(_) | WireFilter::Unary(_) => {}
        }
    }
    let mut range = BTreeSet::new();
    if let Some(filter) = &query.filter {
        inequalities(filter, &mut range);
    }
    for order in &query.order_by {
        if is_document_name(&order.field) {
            range.insert(&order.field);
        }
    }
    let base = range.clone();
    for order in &query.order_by {
        if base.iter().any(|field| **field != order.field) {
            range.insert(&order.field);
        }
    }
    range.len() > 1
}

/// Reads one page of a query, as `request` (from `query::prepare_page`) asks, at `read_time`
/// when one is given, handing each [`Arrival`] to `each` as its message is read. `each` returns
/// [`ControlFlow::Break`] to stop between two documents; what arrived until then is kept.
///
/// # Errors
///
/// [`QueryFailure`]: the error and what arrived before it. A refusal of the whole query is read
/// by [`crate::refusal`] (FS-051); an error message inside the stream ends it as
/// [`FirestoreError::StreamEnded`] (KC-468).
pub async fn run_query(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    request: &RunQueryRequest,
    read_time: Option<Timestamp>,
    each: impl FnMut(Arrival) -> ControlFlow<()>,
) -> Result<QueryPage, Box<QueryFailure>> {
    run_query_within(
        runner,
        database,
        request,
        read_time,
        DOCUMENTS_ANSWER_LIMIT,
        each,
    )
    .await
}

/// [`run_query`], refusing the answer once it passes `limit` bytes: the limit is a parameter so
/// that its tests need not send 64 MiB.
pub(crate) async fn run_query_within(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    request: &RunQueryRequest,
    read_time: Option<Timestamp>,
    limit: usize,
    mut each: impl FnMut(Arrival) -> ControlFlow<()>,
) -> Result<QueryPage, Box<QueryFailure>> {
    let query = &request.structured_query;
    let empty = QueryPage {
        received: 0,
        unread: 0,
        read_time: None,
        more_may_follow: false,
        last: None,
        last_unread: false,
        skipped: 0,
        stopped: false,
        reads_at_least: has_several_range_fields(query),
        counts: Counts::default(),
    };
    let built = match run_query_request(database, request, read_time) {
        Ok(built) => built,
        Err(error) => {
            return Err(Box::new(QueryFailure {
                error: FirestoreError::NotSent(error),
                page: empty,
            }));
        }
    };
    let mut sink = PageSink {
        reading: PageReading::new(database, request, empty, limit),
        each: &mut each,
        failed: None,
    };
    let streamed = runner
        .read_streamed(Request::FirestoreRunQuery, built, limit, &mut sink)
        .await;
    let PageSink {
        mut reading,
        failed,
        ..
    } = sink;
    let limit_of_page = query.limit;
    if let Some(error) = failed {
        return Err(Box::new(QueryFailure {
            error,
            page: reading.counted(limit_of_page),
        }));
    }
    match streamed {
        Ok(_) if reading.page.stopped => Ok(reading.counted(limit_of_page)),
        Ok(_) => match reading.finish() {
            Ok(()) => Ok(reading.counted(limit_of_page)),
            Err(error) => Err(Box::new(QueryFailure {
                error,
                page: reading.counted(limit_of_page),
            })),
        },
        Err(failure) => Err(Box::new(QueryFailure {
            error: FirestoreError::Failed(failure),
            page: reading.counted(limit_of_page),
        })),
    }
}

/// The reading of a query's answer and the caller its documents are handed to.
///
/// Each document is handed on as soon as the last byte of its message has arrived, and a stop
/// ends the reading there: the rest of the answer is not read and the connection is dropped
/// (FS-052, ARC-037). The answer is refused while it is read, once it passes its limit.
struct PageSink<'e, F> {
    reading: PageReading,
    each: &'e mut F,
    /// Why the reading stopped before the answer's end.
    failed: Option<FirestoreError>,
}

impl<F: FnMut(Arrival) -> ControlFlow<()>> ChunkSink for PageSink<'_, F> {
    fn chunk(&mut self, chunk: &[u8]) -> ControlFlow<()> {
        match self.reading.feed(chunk, self.each) {
            Ok(()) if self.reading.page.stopped => ControlFlow::Break(()),
            Ok(()) => ControlFlow::Continue(()),
            Err(error) => {
                self.failed = Some(error);
                ControlFlow::Break(())
            }
        }
    }

    fn restart(&mut self) -> bool {
        self.reading.restart()
    }
}

/// Where the reading of a query's answer stands.
struct PageReading {
    /// The page so far. Its `counts.reads` holds the documents that arrived, one that is then
    /// refused included, until [`PageReading::counted`] adds the rest.
    page: QueryPage,
    database: DatabaseName,
    looked: Looked,
    emulator: bool,
    offset: u64,
    limit: usize,
    /// The reads of the attempts that broke off.
    before: u64,
    /// A byte of the answer arrived.
    begun: bool,
    /// The first message of the answer was an error: the query was refused.
    refused: bool,
    stream: MessageStream,
}

fn new_stream(limit: usize) -> MessageStream {
    MessageStream::new(Limits {
        max_bytes: limit,
        max_depth: MAX_JSON_DEPTH,
    })
}

/// Where a query looks for documents (KC-496, FS-306).
enum Looked {
    /// In one collection: every document of the answer is in it.
    In(CollectionPath),
    /// In every collection with this ID below `parent`, the database's root when `None`.
    Group {
        id: String,
        parent: Option<DocumentPath>,
    },
    /// The request does not say it in a form FireCraft writes.
    Unknown,
}

impl Looked {
    fn of(database: &FirestoreDatabase, request: &RunQueryRequest) -> Self {
        let [selector] = request.structured_query.from.as_slice() else {
            return Self::Unknown;
        };
        let Ok(parent) = parent_path(database, &request.parent) else {
            return Self::Unknown;
        };
        let id = &selector.collection_id;
        if selector.all_descendants {
            return Self::Group {
                id: id.clone(),
                parent,
            };
        }
        let collection = match parent {
            None => CollectionPath::root(id),
            Some(document) => document.collection(id),
        };
        collection.map_or(Self::Unknown, Self::In)
    }

    /// Whether a document at `path` may be shown: one of another collection than the one asked
    /// would be shown, and later written, in the wrong place.
    fn takes(&self, path: &DocumentPath) -> bool {
        match self {
            Self::In(collection) => path.parent() == *collection,
            Self::Group { .. } | Self::Unknown => true,
        }
    }

    /// Whether a document at `path` certainly lies where the query looked. One that cannot be read
    /// is counted only then: nothing else of it tells that it belongs to the result (SEC-061).
    fn holds(&self, path: &DocumentPath) -> bool {
        match self {
            Self::In(_) => self.takes(path),
            Self::Group { id, parent } => {
                let (segments, collection) = (path.segments(), path.parent());
                collection.segments().last() == Some(id)
                    && parent
                        .as_ref()
                        .is_none_or(|parent| segments.starts_with(parent.segments()))
            }
            Self::Unknown => false,
        }
    }
}

impl PageReading {
    fn new(
        database: &FirestoreDatabase,
        request: &RunQueryRequest,
        page: QueryPage,
        limit: usize,
    ) -> Self {
        Self {
            page,
            database: database.name().clone(),
            emulator: database.destination().is_emulator(),
            looked: Looked::of(database, request),
            offset: request.structured_query.offset.map_or(0, u64::from),
            limit,
            before: 0,
            begun: false,
            refused: false,
            stream: new_stream(limit),
        }
    }

    /// The reads of this attempt (FS-140): the documents that arrived, the results skipped, and one for a
    /// query that ran and returned no document (KC-501), which one refused, or lost before its
    /// answer began, did not.
    fn reads(&self) -> u64 {
        let arrived = self.page.counts.reads;
        let empty = arrived == 0 && self.begun && !self.refused;
        arrived
            .saturating_add(self.page.skipped.min(self.offset))
            .saturating_add(u64::from(empty))
    }

    /// Starts the reading again for the next attempt, keeping only the count of what this one
    /// read; false once a document arrived, which must not be handed on, or counted, twice.
    fn restart(&mut self) -> bool {
        if self.page.received > 0 {
            return false;
        }
        self.before = self.before.saturating_add(self.reads());
        self.page.skipped = 0;
        self.page.read_time = None;
        self.begun = false;
        self.refused = false;
        self.stream = new_stream(self.limit);
        true
    }

    /// The page as counted so far (FS-140).
    fn counted(&self, limit: Option<u32>) -> QueryPage {
        let mut page = self.page.clone();
        page.skipped = page.skipped.min(self.offset);
        page.counts.reads = self.before.saturating_add(self.reads());
        page.more_may_follow =
            page.stopped || limit.is_some_and(|limit| page.received >= u64::from(limit));
        page
    }

    /// Reads the next bytes of the answer, handing each document to `each` as its message
    /// completes; a stop of `each` sets the page's `stopped` and reads no further message.
    fn feed(
        &mut self,
        chunk: &[u8],
        each: &mut impl FnMut(Arrival) -> ControlFlow<()>,
    ) -> Result<(), FirestoreError> {
        let request = Request::FirestoreRunQuery;
        let Self {
            page,
            database,
            looked,
            emulator,
            begun,
            refused,
            stream,
            ..
        } = self;
        *begun = true;
        let emulator = *emulator;
        let mut handle = |index: usize, message: json::Value| {
            *refused = index == 0 && message.get("error").is_some();
            read_message(index, &message, page, database, looked, emulator, each)
        };
        match stream.feed(chunk, &mut handle) {
            Ok(()) | Err(StreamError::Each(StopReading::Stopped)) => Ok(()),
            Err(StreamError::Each(StopReading::Failed(error))) => Err(*error),
            Err(StreamError::Read(entry, read)) => Err(unreadable_text(request, entry, read)),
        }
    }

    /// The end of the answer: the array must be closed.
    fn finish(&mut self) -> Result<(), FirestoreError> {
        match self.stream.finish::<StopReading>() {
            Ok(()) | Err(StreamError::Each(_)) => Ok(()),
            Err(StreamError::Read(entry, read)) => {
                Err(unreadable_text(Request::FirestoreRunQuery, entry, read))
            }
        }
    }
}

/// The path of a document that could not be read, with those of its fields that can, each whole
/// and under the rules of a document's: enough for the next page to start after it (FS-044), and
/// never shown as the document. `None` when it does not say which document of `database` it is.
fn read_in_part(value: &json::Value, database: &DatabaseName) -> Option<Document> {
    let path = document_path(value.get("name")?, database)?;
    let members = value.get("fields").and_then(json::Value::as_object);
    let mut fields = Map::new();
    for (name, value) in members.into_iter().flatten() {
        let alone = json::Value::Object(vec![(name.clone(), value.clone())]);
        if let Some(value) = read_fields(&alone)
            .ok()
            .and_then(|read| read.get(name).cloned())
        {
            fields.insert(name.clone(), value);
        }
    }
    Some(Document {
        path,
        fields,
        create_time: None,
        update_time: None,
    })
}

/// One message of a query's answer (KC-468): a document, a read time, the results skipped, the
/// end; an `error` ends the answer as a refusal read by its status; a member FireCraft does not
/// know is passed over (SEC-061).
fn read_message(
    index: usize,
    message: &json::Value,
    page: &mut QueryPage,
    database: &DatabaseName,
    looked: &Looked,
    emulator: bool,
    each: &mut impl FnMut(Arrival) -> ControlFlow<()>,
) -> Result<(), StopReading> {
    let request = Request::FirestoreRunQuery;
    let place = || vec![PlaceStep::Entry(index)];
    let Some(members) = message.as_object() else {
        return Err(unreadable(request, text!("message_invalid"), place()).into());
    };
    if let Some(error) = message.get("error") {
        return Err(stream_ended(request, error).into());
    }
    let mut document = None;
    let mut readable = true;
    for (name, value) in members {
        match name.as_str() {
            "document" => {
                // It arrived, so it counts, even when it is then refused (FS-140).
                page.counts.reads = page.counts.reads.saturating_add(1);
                document = Some(match read_document(value, database) {
                    Ok(document) => document,
                    // One that names itself hides no other (SEC-061).
                    Err(error) => {
                        readable = false;
                        read_in_part(value, database)
                            .ok_or_else(|| unreadable_value(request, Some(index), error))?
                    }
                });
            }
            "readTime" => {
                let time = read_timestamp(value)
                    .ok_or_else(|| unreadable(request, text!("read_time_invalid"), place()))?;
                page.read_time = Some(time);
            }
            "skippedResults" => {
                let skipped = value.as_u64().ok_or_else(|| {
                    unreadable(request, text!("skipped_results_invalid"), place())
                })?;
                page.skipped = if emulator {
                    // The emulator repeats the whole offset on every message but the last
                    // (KC-533).
                    page.skipped.max(skipped)
                } else {
                    page.skipped.saturating_add(skipped)
                };
            }
            "done" if value.as_bool().is_none() => {
                return Err(unreadable(request, text!("done_invalid"), place()).into());
            }
            // A transaction's, which a query without one never receives, and any member Google
            // adds later.
            _ => {}
        }
    }
    if let Some(document) = document {
        let belongs = if readable {
            looked.takes(&document.path)
        } else {
            looked.holds(&document.path)
        };
        if !belongs {
            return Err(unreadable(request, text!("name_outside_collection"), place()).into());
        }
        page.received = page.received.saturating_add(1);
        page.last = Some(document.clone());
        page.last_unread = !readable;
        let arrival = if readable {
            Arrival::Document(document)
        } else {
            page.unread = page.unread.saturating_add(1);
            Arrival::Unread
        };
        if each(arrival).is_break() {
            page.stopped = true;
            return Err(StopReading::Stopped);
        }
    }
    Ok(())
}

/// Why the reading of a stream stopped before its end.
enum StopReading {
    /// The caller stopped it.
    Stopped,
    /// The answer failed.
    Failed(Box<FirestoreError>),
}

impl From<FirestoreError> for StopReading {
    fn from(error: FirestoreError) -> Self {
        Self::Failed(Box::new(error))
    }
}

/// The error a message of the stream carries (KC-468), read as a refusal: its `code` is the HTTP
/// status Google gives the same error, its `status` the `google.rpc.Code` name. What arrived
/// before it is the caller's to add.
pub(super) fn stream_ended(request: Request, error: &json::Value) -> FirestoreError {
    let status = error
        .get("code")
        .and_then(json::Value::as_u64)
        .and_then(|code| u16::try_from(code).ok())
        .filter(|code| (400..=599).contains(code))
        .unwrap_or(500);
    let body = json::write(
        &json::Value::Object(vec![("error".to_owned(), error.clone())]),
        Style::Compact,
    );
    FirestoreError::StreamEnded(Box::new(StreamEnd {
        refusal: Refusal::read(request, status, body.as_bytes()),
        received: Vec::new(),
        counts: Counts::default(),
    }))
}

// ----- aggregations ----------------------------------------------------------------------------

/// The value of one aggregation, typed by its function.
#[derive(Clone, Copy, PartialEq)]
pub enum AggregateValue {
    /// A count, or a sum of integers that fits in 64 bits (KC-462).
    Integer(i64),
    /// A sum that is not an integer's, or an average (KC-462, KC-463).
    Double(f64),
    /// An average over no numeric value (KC-463).
    Null,
}

/// Shows the kind only: the value is remote data.
impl fmt::Debug for AggregateValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Integer(_) => "Integer",
            Self::Double(_) => "Double",
            Self::Null => "Null",
        })
    }
}

/// One aggregation's result, in the order the request listed it.
#[derive(Clone, PartialEq)]
pub struct AggregateResult {
    /// The alias the result is labelled by: the request's, or the server's `field_N`.
    pub alias: String,
    /// The value.
    pub value: AggregateValue,
}

impl fmt::Debug for AggregateResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AggregateResult")
            .field("value", &self.value)
            .finish_non_exhaustive()
    }
}

/// What an aggregation request gave.
#[derive(Clone, Debug, PartialEq)]
pub struct Aggregated {
    /// One result per aggregation, in the request's order.
    pub results: Vec<AggregateResult>,
    /// The time the aggregation was taken at.
    pub read_time: Option<Timestamp>,
    /// The estimated reads for the meter (FS-142).
    pub counts: Counts,
}

/// The name the result of `aggregation` carries: its alias, or the name the server gives one
/// without, `field_1`, `field_2`, … numbered among those without an alias only, `unnamed` being
/// how many came before it (KC-460, KC-534; the emulator names `[c: count, avg]` `c` and
/// `field_1`).
fn result_name(aggregation: &WireAggregation, unnamed: usize) -> String {
    aggregation
        .alias
        .clone()
        .unwrap_or_else(|| format!("field_{}", unnamed.saturating_add(1)))
}

/// Runs the aggregations of `request` (from `query::prepare_aggregation`), at `read_time` when
/// one is given.
///
/// # Errors
///
/// [`FirestoreError`]. A count the server does not finish in its 60 seconds is refused by it
/// (KC-193), and read by [`crate::refusal`] as any refusal.
pub async fn run_aggregation(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    request: &RunAggregationQueryRequest,
    read_time: Option<Timestamp>,
) -> Result<Aggregated, FirestoreError> {
    let built =
        run_aggregation_request(database, request, read_time).map_err(FirestoreError::NotSent)?;
    let answered = runner
        .read(
            Request::FirestoreRunAggregationQuery,
            built,
            AGGREGATION_ANSWER_LIMIT,
        )
        .await
        .map_err(FirestoreError::Failed)?;
    read_aggregation_answer(
        &answered.body,
        &request.structured_aggregation_query.aggregations,
    )
}

/// Reads the answer `body` of `aggregations`.
pub(crate) fn read_aggregation_answer(
    body: &[u8],
    aggregations: &[WireAggregation],
) -> Result<Aggregated, FirestoreError> {
    let request = Request::FirestoreRunAggregationQuery;
    let mut fields: Option<Vec<(String, json::Value)>> = None;
    let mut read_time = None;
    let limits = Limits {
        max_bytes: AGGREGATION_ANSWER_LIMIT,
        max_depth: MAX_JSON_DEPTH,
    };
    let read =
        for_each_message(body, limits, |index, message| {
            let place = || vec![PlaceStep::Entry(index)];
            let Some(members) = message.as_object() else {
                return Err(unreadable(request, text!("message_invalid"), place()));
            };
            if let Some(error) = message.get("error") {
                return Err(stream_ended(request, error));
            }
            for (name, value) in members {
                match name.as_str() {
                    "result" => {
                        if fields.is_some() {
                            return Err(unreadable(request, text!("result_repeated"), place()));
                        }
                        // An empty result holds no `aggregateFields`; a member Google adds
                        // beside it is passed over (SEC-061).
                        let found =
                            value
                                .as_object()
                                .and_then(|_| match value.get("aggregateFields") {
                                    None => Some(Vec::new()),
                                    Some(inner) => inner.as_object().map(<[_]>::to_vec),
                                });
                        fields = Some(found.ok_or_else(|| {
                            unreadable(request, text!("result_invalid"), place())
                        })?);
                    }
                    "readTime" => {
                        read_time = Some(read_timestamp(value).ok_or_else(|| {
                            unreadable(request, text!("read_time_invalid"), place())
                        })?);
                    }
                    // The emulator ends its answer with `"done": true`, as it does a query's.
                    "done" if value.as_bool().is_none() => {
                        return Err(unreadable(request, text!("done_invalid"), place()));
                    }
                    // A transaction's, and any member Google adds later (SEC-061).
                    _ => {}
                }
            }
            Ok(())
        });
    match read {
        Ok(()) => {}
        Err(StreamError::Each(error)) => return Err(error),
        Err(StreamError::Read(entry, read)) => return Err(unreadable_text(request, entry, read)),
    }
    let fields = fields.ok_or_else(|| unreadable(request, text!("result_missing"), Vec::new()))?;
    let mut results = Vec::with_capacity(aggregations.len());
    let mut counts = Counts::default();
    let mut unnamed = 0_usize;
    for aggregation in aggregations {
        let name = result_name(aggregation, unnamed);
        if aggregation.alias.is_none() {
            unnamed = unnamed.saturating_add(1);
        }
        let place = || vec![PlaceStep::Field(name.clone())];
        // A name that stands for two aggregations would give one of them the other's value; the
        // query model prepares no such request.
        if results
            .iter()
            .any(|earlier: &AggregateResult| earlier.alias == name)
        {
            return Err(unreadable(request, text!("result_ambiguous"), place()));
        }
        let json = fields
            .iter()
            .find(|(member, _)| *member == name)
            .map(|(_, value)| value)
            .ok_or_else(|| unreadable(request, text!("result_not_answered"), place()))?;
        let value = read_value(json).map_err(|error| {
            let mut error = error;
            error.place.insert(0, PlaceStep::Field(name.clone()));
            unreadable_value(request, None, error)
        })?;
        let typed = match (&aggregation.function, value) {
            (WireAggregationFunction::Count { .. }, Value::Integer(count)) if count >= 0 => {
                let count = count.unsigned_abs();
                let reads = count.div_ceil(COUNT_PER_READ).max(1);
                counts.estimated_reads = counts.estimated_reads.saturating_add(reads);
                AggregateValue::Integer(count.try_into().unwrap_or(i64::MAX))
            }
            (WireAggregationFunction::Sum(_), Value::Integer(sum)) => {
                counts.estimated_reads = counts.estimated_reads.saturating_add(1);
                AggregateValue::Integer(sum)
            }
            (
                WireAggregationFunction::Sum(_) | WireAggregationFunction::Avg(_),
                Value::Double(x),
            ) => {
                counts.estimated_reads = counts.estimated_reads.saturating_add(1);
                AggregateValue::Double(x)
            }
            (WireAggregationFunction::Avg(_), Value::Null) => {
                counts.estimated_reads = counts.estimated_reads.saturating_add(1);
                AggregateValue::Null
            }
            _ => return Err(unreadable(request, text!("result_type"), place())),
        };
        results.push(AggregateResult {
            alias: name,
            value: typed,
        });
    }
    if fields.len() != results.len() {
        return Err(unreadable(request, text!("result_not_asked"), Vec::new()));
    }
    Ok(Aggregated {
        results,
        read_time,
        counts,
    })
}
