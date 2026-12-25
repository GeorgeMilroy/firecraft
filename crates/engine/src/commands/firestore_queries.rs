//! The Firestore query commands of M2 (spec 007, section 9; FS-160): `firestore.documents.query`,
//! `firestore.documents.aggregate` and `firestore.queries.run_many`.
//!
//! Each reaches its connection through [`crate::firestore::reach`] and runs a query in the query
//! JSON of FS-303, read by the query model's reader, in the same steps: the answers to its
//! parameters and wildcards resolve it (FS-057), the checks of FS-048 run with the edition the last
//! listing of the session told (FS-004), and the model prepares the request (FS-044, FS-045,
//! FS-046, FS-047, FS-209). Nothing is sent before each step has passed.
//!
//! **Paging** (FS-009, FS-011, FS-044). `firestore.documents.query` reads one page per call, so
//! that the interface and the CLI page the same way. The first call gives no `loaded`, `after` or
//! `read_time`; each later call gives back what the previous result named: `loaded` as `loaded`,
//! `next` as `after`, and `first_read_time` as `read_time`. `next` is opaque: it is the last
//! document of the page, which the next page starts after.
//!
//! **The stream** (FS-052, ARC-036). Each document is delivered as a partial result
//! `{"document": <Typed JSON>, "partial": <projected>}` (with `"target"` in a run on several
//! targets) in the order the answer gave them, as soon as its message has arrived and the
//! invocation has room for it; the result holds the page's facts. A document that names itself and
//! cannot be read (SEC-061) is delivered as `{"unread": 1}` in its place, and the page's `unread`
//! counts them; where the next page would start after one whose order value cannot be read, there is
//! no `next`, and `error` is [`NEXT_PAGE_UNKNOWN`]. A stream that ends with an error after some documents delivers them and finishes with the error in the
//! result (KC-468). A refusal that FS-051 shows with the server's message and the index the query
//! may need is delivered as one partial result `{"refusal": …}` before the invocation fails.
//!
//! **The meter** (FS-140, FS-142). Each page's counts, under the collection path or the collection
//! ID of a collection group (PRD-052), the documents received before a cancellation included.
//!
//! What these commands return is remote data: it goes into the results only, never into an error,
//! a log line or a fact (SEC-091).

use std::collections::{BTreeMap, VecDeque};
use std::future::{Future, poll_fn};
use std::num::NonZeroU32;
use std::ops::ControlFlow;
use std::pin::{Pin, pin};
use std::sync::{Mutex, PoisonError};
use std::task::Poll;

use firecraft_clients::firestore::{
    AggregateValue, Arrival, Counts, FirestoreDatabase, FirestoreError, run_aggregation, run_query,
};
use firecraft_i18n::key;
use firecraft_model::firestore::query::{
    AggregationFunction, Answers, MIN_PAGE_SIZE, Page, Query, QueryViolation,
    fields_that_must_exist, prepare_aggregation, prepare_page, read_query, resolve,
};
use firecraft_model::firestore::{
    DatabaseName, Document, FieldPath, Map, Timestamp, Value as FirestoreValue, rest,
};
use firecraft_model::json::{self, Limits};
use firecraft_model::{Category, Error, ErrorCode, FactItem, FactValue, Scope, error_code, text};
use firecraft_ports::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::command::{Command, Confirmation, Context};
use crate::commands::firestore::{read_meta, to_serde, typed};
use crate::connections::view::Shown;
use crate::firestore::index::{IndexNeeded, index_needed};
use crate::firestore::queries::{
    MAX_TARGETS, ReadAsk, Retarget, check_violations, cursor_after_unread, large_read_allowed,
    large_read_asked, ordered_part, query_path_key, read_cursor, read_time_usable, retarget,
    targets_invalid, write_cursor,
};
use crate::firestore::{Reach, collection_path, document_path, page_size, reach, record_query_run};
use crate::invocation::PartialResult;
use crate::meter::{Figures, PathKey};
use crate::recorded::RunRecord;
use crate::spec::{CommandMeta, StoreNeed};

/// A query that cannot run as asked (FS-048, FS-057): as the query model names it.
const QUERY_INVALID: ErrorCode = error_code!("firestore.query_invalid");

/// The deepest answer value read, as a page of documents may be deep.
pub(crate) const MAX_ANSWER_DEPTH: usize = 3 * firecraft_clients::firestore::MAX_VALUE_DEPTH + 8;

/// The largest answer value read: a value of a query text, whose whole text is bounded so
/// (FS-303).
const MAX_ANSWER_BYTES: usize = firecraft_model::firestore::query::MAX_QUERY_BYTES;

// ----- the parameters shared by the three commands ---------------------------------------------

/// The answers to a query's parameters and wildcards (FS-057).
#[derive(Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswersParams {
    /// Each parameter's value by its name, in the REST JSON of a value (KC-483), such as
    /// `{"integerValue": "3"}`, or as the text of it, as `firestore.history.get` gives it. A
    /// parameter not given has an empty answer.
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
    /// Each wildcard's document ID by its name.
    #[serde(default)]
    pub wildcards: BTreeMap<String, String>,
}

/// The answers are the project's data: not in a `Debug` form (SEC-091).
impl std::fmt::Debug for AnswersParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "AnswersParams(<{} values>, <{} wildcards>)",
            self.values.len(),
            self.wildcards.len()
        )
    }
}

/// Where a query runs instead of its own target (FS-046, FS-211): a collection, or a collection
/// group below a document or the database's root.
#[derive(Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceParams {
    /// A collection, as a path such as `users` or `users/alice/orders`.
    #[serde(default)]
    pub collection: Option<String>,
    /// The ID of the collections a collection-group query reads.
    #[serde(default)]
    pub collection_group: Option<String>,
    /// The document below which the collection group is read, as a path such as `users/alice`;
    /// the database's root when not given.
    #[serde(default)]
    pub parent: Option<String>,
}

impl std::fmt::Debug for PlaceParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaceParams")
            .field("collection", &self.collection.is_some())
            .field("collection_group", &self.collection_group.is_some())
            .field("parent", &self.parent.is_some())
            .finish()
    }
}

/// The place `place` names, if it names one.
fn place_of(place: &PlaceParams) -> Result<Option<Retarget>, Error> {
    match (&place.collection, &place.collection_group, &place.parent) {
        (None, None, None) => Ok(None),
        (Some(_), Some(_), _) => Err(targets_invalid(text!("collection_and_group"))),
        (Some(_), None, Some(_)) | (None, None, Some(_)) => {
            Err(targets_invalid(text!("parent_without_group")))
        }
        (Some(collection), None, None) => {
            Ok(Some(Retarget::Collection(collection_path(collection)?)))
        }
        (None, Some(group), parent) => Ok(Some(Retarget::Group {
            collection_id: group.clone(),
            parent: parent.as_deref().map(document_path).transpose()?,
        })),
    }
}

/// The query of `text`, the query JSON of FS-303, read by the model's reader: as an object, or as
/// its text, which keeps every number exactly as it is written.
pub(crate) fn read_query_param(text: &Value) -> Result<Query, Error> {
    let read = match text {
        Value::String(text) => read_query(text.as_bytes()),
        object => read_query(&serde_json::to_vec(object).unwrap_or_default()),
    };
    read.map_err(|error| error.to_error())
}

/// `answers` as the model takes them: each value read from its REST JSON (KC-483). A value that
/// cannot be read is refused as an answer of another type, naming the parameter's position and
/// never the answer (FS-057).
fn answers_of(query: &Query, answers: &AnswersParams) -> Result<Answers, Error> {
    let mut values = BTreeMap::new();
    for (name, value) in &answers.values {
        let text = match value {
            Value::String(text) => Some(text.clone().into_bytes()),
            object => serde_json::to_vec(object).ok(),
        };
        let read = text
            .and_then(|bytes| {
                json::read(
                    &bytes,
                    Limits {
                        max_bytes: MAX_ANSWER_BYTES,
                        max_depth: MAX_ANSWER_DEPTH,
                    },
                )
                .ok()
            })
            .and_then(|json| rest::read_value(&json).ok());
        let Some(read) = read else {
            let mut error = Error::new(Category::InvalidInput, QUERY_INVALID)
                .with_fact(text!("rule"), text!("parameter_type"));
            if let Some(position) = query
                .parameters
                .iter()
                .position(|parameter| parameter.name == *name)
            {
                error = error.with_fact(text!("position"), position.saturating_add(1));
            }
            return Err(error);
        };
        values.insert(name.clone(), read);
    }
    Ok(Answers {
        values,
        wildcards: answers.wildcards.clone(),
    })
}

/// The query as it is asked: moved to `place` when one is given, its parameters and wildcards
/// still in it, as the history keeps it (FS-055).
fn moved(query: Query, place: Option<&Retarget>) -> Result<Query, Error> {
    match place {
        Some(place) => retarget(&query, place),
        None => Ok(query),
    }
}

/// A query JSON that holds aggregations is run by `firestore.documents.aggregate`; one without,
/// by `firestore.documents.query`.
fn refuse_aggregations(query: &Query) -> Result<(), Error> {
    if query.aggregations.is_empty() {
        Ok(())
    } else {
        Err(Error::new(Category::InvalidInput, QUERY_INVALID)
            .with_fact(text!("rule"), text!("aggregation_query")))
    }
}

fn read_time_param(text: Option<&String>) -> Result<Option<Timestamp>, Error> {
    text.map(|text| {
        Timestamp::parse_rfc3339(text).map_err(|_| {
            Error::new(
                Category::InvalidInput,
                crate::firestore::queries::CURSOR_INVALID,
            )
            .with_fact(text!("rule"), text!("read_time_invalid"))
        })
    })
    .transpose()
}

// ----- what the results show --------------------------------------------------------------------

/// One fact of an error, as the CLI prints facts.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct FactView {
    /// The fact's name.
    pub name: &'static str,
    /// Its value: a text fixed in the source, a number, a flag, or a list of texts and numbers.
    pub value: Value,
}

/// A failure: its category, code and facts, and, for a refused query (FS-051), the server's
/// message as inert text and the index the query may need. This is all that a result holds of it.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct FailureSaid {
    /// The category (ARC-050).
    pub category: &'static str,
    /// The stable code.
    pub code: &'static str,
    /// The facts, in order.
    pub facts: Vec<FactView>,
    /// The server's message, cleaned, shown as inert text (FS-051, SEC-030); only for a refusal
    /// in a category FS-051 names.
    pub message: Option<Shown>,
    /// **Index this query may need** (FS-051), derived from the query by FireCraft (KC-606);
    /// only for a query sent to a real database and refused in a category FS-051 names.
    pub index: Option<IndexNeeded>,
}

/// A failure, with the error itself for an interface in this process, which says it in its own
/// words: the error is not a part of the result as it is written.
#[derive(Clone, Debug, PartialEq)]
pub struct FailureView {
    said: FailureSaid,
    /// The error.
    pub source: Error,
}

impl std::ops::Deref for FailureView {
    type Target = FailureSaid;

    fn deref(&self) -> &FailureSaid {
        &self.said
    }
}

impl Serialize for FailureView {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.said.serialize(serializer)
    }
}

impl JsonSchema for FailureView {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        FailureSaid::schema_name()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        FailureSaid::json_schema(generator)
    }
}

impl FailureView {
    fn of(error: &Error, message: Option<Shown>, index: Option<IndexNeeded>) -> Self {
        let said = FailureSaid {
            category: error.category().as_str(),
            code: error.code().as_str(),
            facts: error
                .facts()
                .iter()
                .map(|fact| FactView {
                    name: fact.name.as_str(),
                    value: match &fact.value {
                        FactValue::Static(text) => Value::from(text.as_str()),
                        FactValue::Declared(name) => Value::from(name.as_str()),
                        FactValue::Unsigned(number) => Value::from(*number),
                        FactValue::Signed(number) => Value::from(*number),
                        FactValue::Flag(flag) => Value::from(*flag),
                        FactValue::List(items) => items
                            .iter()
                            .map(|item| match item {
                                FactItem::Static(text) => Value::from(text.as_str()),
                                FactItem::Unsigned(number) => Value::from(*number),
                            })
                            .collect(),
                    },
                })
                .collect(),
            message,
            index,
        };
        Self {
            said,
            source: error.clone(),
        }
    }
}

/// A rule the query breaks that an Enterprise database is sent anyway, shown as a warning
/// (FS-048).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WarningView {
    /// The rule.
    pub rule: &'static str,
    /// The condition it is about, from 1.
    pub condition: Option<usize>,
    /// Its operator.
    pub operator: Option<&'static str>,
    /// What the query has, when the rule counts.
    pub found: Option<u64>,
    /// The limit, when the rule counts.
    pub limit: Option<u64>,
}

impl From<&QueryViolation> for WarningView {
    fn from(violation: &QueryViolation) -> Self {
        Self {
            rule: violation.rule.name().as_str(),
            condition: violation.condition,
            operator: violation.operator.map(|operator| operator.as_str()),
            found: violation.found,
            limit: violation.limit,
        }
    }
}

fn warnings(violations: &[QueryViolation]) -> Vec<WarningView> {
    violations
        .iter()
        .take(crate::firestore::queries::MAX_VIOLATIONS_LISTED)
        .map(WarningView::from)
        .collect()
}

fn warnings_more(violations: &[QueryViolation]) -> usize {
    violations
        .len()
        .saturating_sub(crate::firestore::queries::MAX_VIOLATIONS_LISTED)
}

/// What one page of a query gave.
#[derive(Clone, PartialEq, Serialize, JsonSchema)]
pub struct PageOutput {
    /// How many documents this page holds: those delivered, and those of `unread`.
    pub received: u64,
    /// How many of them this version cannot read (SEC-061): each was delivered as
    /// `{"unread": 1}` in place of the document. While it is not 0 the result is not all of the
    /// page.
    pub unread: u64,
    /// How many documents are loaded with this page: give it back as `loaded` for the next page.
    pub loaded: u64,
    /// How many pages were read to their end: one, or more where a target is read further
    /// (FS-012). One that broke off, or was refused, is none.
    pub pages: u32,
    /// More may exist (FS-009, UX-161): the page came back full and the query's limit is not
    /// reached, or the stream ended with an error, or the read stopped at the number of a
    /// confirmed large read (PRD-015).
    pub more_may_follow: bool,
    /// What the next page starts after: give it back as `after`, unchanged. `None` when no more
    /// may follow, and when more may but the last document received cannot be read as far as the
    /// next page needs, which `error` then says ([`NEXT_PAGE_UNKNOWN`]).
    pub next: Option<String>,
    /// The read time of the query's first page (FS-011): give it back as `read_time`.
    pub first_read_time: Option<String>,
    /// The time this page was read at, which the view shows as "as of" (FS-011).
    pub read_time: Option<String>,
    /// The first page's read time was 55 minutes old or more, so this page was read at the
    /// current time: the result spans two points in time, `first_read_time` and `read_time`
    /// (FS-011).
    pub spans_two_times: bool,
    /// The query has a projection: each document is partial (FS-045).
    pub projected: bool,
    /// The documents skipped by the offset (FS-140).
    pub skipped: u64,
    /// The reads counted for this page (FS-140).
    pub reads: u64,
    /// Google also bills the index entries the query read, which FireCraft cannot see: `reads`
    /// is the least the page cost (KC-500, FS-140).
    pub reads_at_least: bool,
    /// The read stopped at the number of items a large read was confirmed for (PRD-015): more
    /// may exist, and reading them needs a larger confirmation.
    pub confirmed_items_reached: bool,
    /// Rules an Enterprise database was sent the query with, as warnings (FS-048).
    pub warnings: Vec<WarningView>,
    /// How many more warnings there were than those listed.
    pub warnings_more: usize,
    /// The stream ended with this error after the documents delivered (KC-468, FS-052), or the
    /// next page cannot be asked for: the result is incomplete.
    pub error: Option<FailureView>,
}

/// Counts and times only: the cursor holds the name and values of a document (SEC-091).
impl std::fmt::Debug for PageOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageOutput")
            .field("received", &self.received)
            .field("unread", &self.unread)
            .field("loaded", &self.loaded)
            .field("more_may_follow", &self.more_may_follow)
            .field("next", &self.next.is_some())
            .field("reads", &self.reads)
            .field("error", &self.error.as_ref().map(|error| error.code))
            .finish_non_exhaustive()
    }
}

/// The next page of a query cannot be asked for (FS-044): the last document received cannot be
/// read, and what cannot be read of it is a value the query orders by. `Unsupported`.
pub const NEXT_PAGE_UNKNOWN: ErrorCode = error_code!("firestore.next_page_unknown");

/// A document delivered as a partial result.
#[derive(Serialize)]
struct Delivered<'a> {
    /// The target it came from, in a run on several targets.
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<usize>,
    /// The document in Typed JSON.
    document: &'a Value,
    /// It is projected (FS-045).
    partial: bool,
}

/// A document that cannot be read, delivered in the place of its document (SEC-061).
#[derive(Serialize)]
struct DeliveredUnread {
    /// The target it came from, in a run on several targets.
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<usize>,
    /// How many: one.
    unread: u64,
}

/// A refusal delivered as a partial result before the invocation fails (FS-051).
#[derive(Serialize)]
struct Refused<'a> {
    refusal: &'a FailureView,
}

// ----- one page ---------------------------------------------------------------------------------

/// Why a page was not read.
enum PageError {
    /// The invocation ends with this error: a cancellation, or a partial result that could not
    /// be delivered.
    Stop(Error),
    /// The page failed with this error and what is shown of it, after this many reads (FS-140); a
    /// run on several targets goes on with the others.
    Failed(Error, Box<FailureView>, u64),
}

impl PageError {
    fn failed(error: Error) -> Self {
        let view = FailureView::of(&error, None, None);
        Self::Failed(error, Box::new(view), 0)
    }
}

/// The categories in which a refused query is shown with neither the server's message nor an
/// index (FS-051).
const fn plain_category(category: Category) -> bool {
    matches!(
        category,
        Category::Auth
            | Category::Permission
            | Category::NotFound
            | Category::Quota
            | Category::Network
            | Category::Cancelled
    )
}

/// The error of a failed request of `query`, with the server's message and the index the query
/// may need when FS-051 shows them: a refusal in another category than those it names, the index
/// only on a real database.
fn failure_of(error: &FirestoreError, query: &Query, emulator: bool) -> (Error, FailureView) {
    let failed = Reach::failed(error);
    let shown = error
        .refusal()
        .filter(|_| !plain_category(failed.category()));
    let message = shown
        .and_then(|refusal| refusal.message())
        .map(|text| text.cleaned().into());
    let index = shown.filter(|_| !emulator).map(|_| index_needed(query));
    let view = FailureView::of(&failed, message, index);
    (failed, view)
}

/// `path` removed from `fields`, and a map left empty by it.
fn remove_field(fields: &mut Map, path: &[String]) {
    match path {
        [] => {}
        [name] => {
            fields.remove(name);
        }
        [name, rest @ ..] => {
            let emptied = match fields.get_mut(name) {
                Some(FirestoreValue::Map(inner)) => {
                    remove_field(inner, rest);
                    inner.is_empty()
                }
                _ => false,
            };
            if emptied {
                fields.remove(name);
            }
        }
    }
}

/// What a page reads.
struct PageAsk<'a> {
    context: &'a Context,
    reach: &'a Reach,
    database: &'a FirestoreDatabase,
    query: &'a Query,
    /// The target's number, in a run on several targets.
    target: Option<usize>,
    loaded: u64,
    after: Option<&'a Document>,
    /// The most documents the page asks for, at least one: below the smallest page size when a
    /// confirmed large read has less than a page left.
    page: u32,
    /// The first page's read time, given back by the caller.
    first_read_time: Option<Timestamp>,
    warnings: &'a [QueryViolation],
}

/// The empty result of a page that sends nothing: the query's own limit is reached (FS-009).
fn nothing_read(ask: &PageAsk<'_>) -> PageOutput {
    PageOutput {
        received: 0,
        unread: 0,
        loaded: ask.loaded,
        pages: 0,
        more_may_follow: false,
        next: None,
        first_read_time: ask.first_read_time.map(Timestamp::format_rfc3339),
        read_time: None,
        spans_two_times: false,
        projected: ask.query.projected_fields().is_some(),
        skipped: 0,
        reads: 0,
        reads_at_least: false,
        confirmed_items_reached: false,
        warnings: warnings(ask.warnings),
        warnings_more: warnings_more(ask.warnings),
        error: None,
    }
}

/// The documents of a page that have arrived and wait to be delivered, at most a page of them.
#[derive(Default)]
struct Arrived {
    waiting: VecDeque<Arrival>,
    received: u64,
}

/// Counts a page whose reading is cut short: a cancelled command is dropped where it waits, and
/// the documents received until then are counted all the same (FS-140), as the least the query
/// cost, since the answer had not told all of its cost yet.
struct CutShort<'a> {
    ask: &'a PageAsk<'a>,
    arrived: &'a Mutex<Arrived>,
    /// The answer has ended, and its own counts are reported.
    ended: bool,
}

impl Drop for CutShort<'_> {
    fn drop(&mut self) {
        let reads = lock(self.arrived).received;
        if self.ended || reads == 0 {
            return;
        }
        let counts = Counts {
            reads,
            ..Counts::default()
        };
        self.ask.report(&counts, true);
    }
}

fn lock(arrived: &Mutex<Arrived>) -> std::sync::MutexGuard<'_, Arrived> {
    arrived.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PageAsk<'_> {
    /// Reports what the page read to the meter, under the query's own path.
    fn report(&self, counts: &Counts, at_least: bool) {
        let figures = Figures {
            at_least,
            ..Figures::of_counts(counts)
        };
        self.reach.report_figures(
            self.database.name().database(),
            query_path_key(&self.query.target),
            &figures,
        );
    }

    /// Delivers a document without the fields its projection does not show, or that there is one
    /// that cannot be read.
    fn deliver(&self, arrival: Arrival, hidden_fields: &[FieldPath]) -> PartialResult {
        let mut document = match arrival {
            Arrival::Document(document) => document,
            Arrival::Unread => {
                return self.context.partial_result(&DeliveredUnread {
                    target: self.target,
                    unread: 1,
                });
            }
        };
        for hidden in hidden_fields {
            remove_field(&mut document.fields, hidden.segments());
        }
        self.context.partial_result(&Delivered {
            target: self.target,
            document: &typed(&document, self.database.name()),
            partial: self.query.projected_fields().is_some(),
        })
    }
}

/// Reads one page of `ask.query`: sends it, delivers each document as it arrives, reports the
/// page's counts and gives its facts.
async fn read_page(ask: &PageAsk<'_>) -> Result<PageOutput, PageError> {
    let name = ask.database.name();
    let prepared = prepare_page(
        ask.query,
        name,
        &Page {
            page_size: ask.page.max(MIN_PAGE_SIZE),
            loaded: ask.loaded,
            after: ask.after,
        },
    )
    .map_err(PageError::failed)?;
    // The query's own limit is reached: nothing more is asked (FS-009).
    let Some(mut prepared) = prepared else {
        return Ok(nothing_read(ask));
    };
    if let Some(limit) = &mut prepared.request.structured_query.limit {
        *limit = ask.page.min(*limit);
    }
    let now = ask.context.ports().clock.now_utc();
    let sent_at = ask
        .first_read_time
        .filter(|time| read_time_usable(*time, now));
    let context = ask.context;
    let arrived = Mutex::new(Arrived::default());
    let mut cut_short = CutShort {
        ask,
        arrived: &arrived,
        ended: false,
    };
    let retrier = ask.reach.retrier();
    let mut reading = pin!(run_query(
        &retrier,
        ask.database,
        &prepared.request,
        sent_at,
        |arrival| {
            let mut arrived = lock(&arrived);
            arrived.received = arrived.received.saturating_add(1);
            arrived.waiting.push_back(arrival);
            // A cancel stops the reading between two documents (ARC-037).
            if context.is_cancelled() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    ));
    // The answer is read while its documents are delivered: a slow consumer holds back the
    // delivery, not the request, whose answer is one page at most.
    let mut outcome = None;
    let mut delivering: Option<PartialResult> = None;
    let delivered = poll_fn(|task| {
        if outcome.is_none()
            && let Poll::Ready(ended) = reading.as_mut().poll(task)
        {
            // From here the answer's own counts are the page's (FS-140).
            cut_short.ended = true;
            let (page, failed) = match &ended {
                Ok(page) => (page, false),
                Err(failure) => (&failure.page, true),
            };
            if !failed || page.counts.reads > 0 {
                ask.report(&page.counts, page.reads_at_least);
            }
            outcome = Some(ended);
        }
        loop {
            if let Some(delivery) = &mut delivering {
                match Pin::new(delivery).poll(task) {
                    Poll::Ready(Ok(())) => delivering = None,
                    Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                    Poll::Pending => return Poll::Pending,
                }
            }
            let next = lock(&arrived).waiting.pop_front();
            match next {
                Some(arrival) => {
                    delivering = Some(ask.deliver(arrival, &prepared.hidden_fields));
                }
                None if outcome.is_some() => return Poll::Ready(Ok(())),
                None => return Poll::Pending,
            }
        }
    })
    .await;
    delivered.map_err(PageError::Stop)?;
    let Some(outcome) = outcome else {
        return Err(PageError::Stop(Error::new(
            Category::Internal,
            error_code!("firestore.page_without_end"),
        )));
    };
    let (page, failure) = match outcome {
        Ok(page) => (page, None),
        Err(failure) => {
            let failure = *failure;
            (failure.page, Some(failure.error))
        }
    };
    if context.is_cancelled() {
        return Err(PageError::Stop(Error::new(
            Category::Cancelled,
            crate::CANCELLED,
        )));
    }
    let error = match failure {
        Some(error) if page.received == 0 => {
            let (error, view) = failure_of(&error, ask.query, ask.reach.is_emulator());
            return Err(PageError::Failed(error, Box::new(view), page.counts.reads));
        }
        Some(error) => Some(failure_of(&error, ask.query, ask.reach.is_emulator()).1),
        None => None,
    };
    let projected = ask.query.projected_fields().is_some();
    let loaded = ask.loaded.saturating_add(page.received);
    let within_limit = ask
        .query
        .limit
        .is_none_or(|limit| loaded < u64::from(limit));
    let more = within_limit && (page.more_may_follow || (error.is_some() && page.received > 0));
    let first = ask.first_read_time.or(page.read_time);
    let next = match page.last.as_ref().filter(|_| more) {
        Some(last) if page.last_unread => cursor_after_unread(last, ask.query, name),
        Some(last) => Some(write_cursor(&ordered_part(last, ask.query), name)),
        None => None,
    };
    let pages = u32::from(error.is_none());
    // Why there is no next page, unless the answer ended in an error that says more.
    let error = error.or_else(|| {
        (more && next.is_none()).then(|| {
            FailureView::of(
                &Error::new(Category::Unsupported, NEXT_PAGE_UNKNOWN),
                None,
                None,
            )
        })
    });
    Ok(PageOutput {
        received: page.received,
        unread: page.unread,
        loaded,
        pages,
        more_may_follow: more,
        next,
        first_read_time: first.map(Timestamp::format_rfc3339),
        read_time: sent_at.or(page.read_time).map(Timestamp::format_rfc3339),
        spans_two_times: ask.first_read_time.is_some() && sent_at.is_none(),
        projected,
        skipped: page.skipped,
        reads: page.counts.reads,
        reads_at_least: page.reads_at_least,
        confirmed_items_reached: false,
        warnings: warnings(ask.warnings),
        warnings_more: warnings_more(ask.warnings),
        error,
    })
}

// ----- the large read --------------------------------------------------------------------------

/// The settings, read from the store.
pub(crate) async fn settings_of(context: &Context) -> Result<crate::settings::Settings, Error> {
    let mut slot = context.hold(StoreNeed::Open).await?;
    Ok(crate::commands::settings::load_or_unread(slot.store()?)
        .await?
        .0)
}

/// The query of documents in `text`, the query JSON of FS-303.
fn documents_query(text: &Value) -> Result<Query, Error> {
    let query = read_query_param(text)?;
    refuse_aggregations(&query)?;
    Ok(query)
}

/// The confirmation the next page of `query` after `loaded` documents, on each of `targets`
/// targets, needs (PRD-015).
async fn query_read_asked(
    context: &Context,
    query: &Value,
    page_size_given: Option<u32>,
    targets: &[TargetParams],
    loaded: u64,
) -> Result<Option<Confirmation>, Error> {
    let query = documents_query(query)?;
    let settings = settings_of(context).await?;
    let size = page_size(page_size_given, settings.firestore_page_size)?;
    let size = u64::from(size.get());
    let ask = if targets.is_empty() {
        ReadAsk::of_query(&query, loaded, size, 1)
    } else {
        targets_ask(&query, size, targets)
    };
    Ok(large_read_asked(&ask, settings.large_read_threshold()))
}

// ----- firestore.documents.query ---------------------------------------------------------------

/// `firestore.documents.query`: one page of a query.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryParams {
    /// The connection.
    pub connection: String,
    /// The database ID; the query's `database`, or the connection's default database, when not
    /// given.
    #[serde(default)]
    pub database: Option<String>,
    /// The query, in FireCraft's query JSON (FS-303), as a JSON object or as its text.
    pub query: Value,
    /// The answers to its parameters and wildcards (FS-057).
    #[serde(default)]
    pub answers: AnswersParams,
    /// Where it runs instead of its own collection (FS-046, FS-211).
    #[serde(default)]
    pub place: PlaceParams,
    /// How many documents a page asks for, from 10 to 1,000; the setting
    /// `behavior.firestore_page_size` when not given (FS-009).
    #[serde(default)]
    pub page_size: Option<u32>,
    /// How many documents are loaded already: the previous result's `loaded`; 0 for the first
    /// page.
    #[serde(default)]
    pub loaded: u64,
    /// What the page starts after: the previous result's `next`, unchanged; none for the first
    /// page.
    #[serde(default)]
    pub after: Option<String>,
    /// The first page's read time: the previous result's `first_read_time` (FS-011); none for
    /// the first page.
    #[serde(default)]
    pub read_time: Option<String>,
    /// The call is a run of the query, which the query history records (FS-055).
    #[serde(default, rename = "recordHistory")]
    pub record_history: bool,
}

impl std::fmt::Debug for QueryParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueryParams")
            .field("page_size", &self.page_size)
            .field("loaded", &self.loaded)
            .field("after", &self.after.is_some())
            .field("record_history", &self.record_history)
            .finish_non_exhaustive()
    }
}

/// `firestore.documents.query` (FS-009, FS-011, FS-043 to FS-048, FS-051, FS-052, FS-057,
/// FS-140, FS-209, PRD-015).
#[derive(Clone, Copy, Debug, Default)]
pub struct RunQuery;

impl Command for RunQuery {
    type Params = QueryParams;
    type Output = PageOutput;

    const META: CommandMeta = read_meta(
        text!("firestore.documents.query"),
        key!("Query documents"),
        key!("Reads one page of a query's documents."),
        Scope::Resource,
    );

    fn connection(params: &QueryParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a QueryParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(query_read_asked(
            context,
            &params.query,
            params.page_size,
            &[],
            params.loaded,
        ))
    }

    fn run<'a>(
        &'a self,
        params: QueryParams,
        context: Context,
    ) -> BoxFuture<'a, Result<PageOutput, Error>> {
        Box::pin(async move {
            let reach = reach(&context, &params.connection).await?;
            let size = page_size(params.page_size, reach.settings().firestore_page_size)?;
            let query = documents_query(&params.query)?;
            let place = place_of(&params.place)?;
            let database =
                reach.database(params.database.as_deref().or(query.database.as_deref()))?;
            let answers = answers_of(&query, &params.answers)?;
            let asked = moved(query, place.as_ref())?;
            let query = resolve(&asked, &answers)?;
            let edition = context
                .local()
                .net()
                .firestore
                .edition(&reach.listings(), database.name().database());
            let warned = check_violations(&query, edition)?;
            let after = match (&params.after, params.loaded) {
                (None, 0) => None,
                (Some(cursor), loaded) if loaded > 0 => Some(read_cursor(cursor, database.name())?),
                (Some(_), _) => return Err(cursor_rule(text!("cursor_without_loaded"))),
                (None, _) => return Err(cursor_rule(text!("loaded_without_cursor"))),
            };
            let first_read_time = read_time_param(params.read_time.as_ref())?;
            if first_read_time.is_some() && after.is_none() {
                return Err(cursor_rule(text!("read_time_without_cursor")));
            }
            let read = ReadAsk::of_query(&query, params.loaded, u64::from(size.get()), 1);
            let confirmed = large_read_allowed(
                &read,
                reach.settings().large_read_threshold(),
                context.confirmed_items(),
            )?;
            // A page after the first is never a run (FS-055).
            if params.record_history && after.is_none() {
                record_query_run(
                    &context,
                    Some(context.history()),
                    reach.connection(),
                    database.name().database(),
                    context.ports().clock.now_utc(),
                    &asked,
                    &answers,
                );
            }
            let ask = PageAsk {
                context: &context,
                reach: &reach,
                database: &database,
                query: &query,
                target: None,
                loaded: params.loaded,
                after: after.as_ref(),
                page: u32::try_from(read.page_within(confirmed)).unwrap_or(u32::MAX),
                first_read_time,
                warnings: &warned,
            };
            match read_page(&ask).await {
                Ok(mut output) => {
                    output.confirmed_items_reached = output.more_may_follow
                        && confirmed.is_some_and(|number| {
                            output.loaded.saturating_add(read.skipped) >= number
                        });
                    Ok(output)
                }
                Err(PageError::Stop(error)) => Err(error),
                Err(PageError::Failed(error, view, _)) => {
                    if view.message.is_some() || view.index.is_some() {
                        context.partial_result(&Refused { refusal: &view }).await?;
                    }
                    Err(error)
                }
            }
        })
    }
}

fn cursor_rule(rule: firecraft_model::StaticText) -> Error {
    Error::new(
        Category::InvalidInput,
        crate::firestore::queries::CURSOR_INVALID,
    )
    .with_fact(text!("rule"), rule)
}

// ----- firestore.documents.aggregate -----------------------------------------------------------

/// `firestore.documents.aggregate`: one to five aggregations of a query in one request.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AggregateParams {
    /// The connection.
    pub connection: String,
    /// The database ID; the query's `database`, or the connection's default database, when not
    /// given.
    #[serde(default)]
    pub database: Option<String>,
    /// The query with its `aggregations`, in FireCraft's query JSON (FS-303), as a JSON object or as its text.
    pub query: Value,
    /// The answers to its parameters and wildcards (FS-057).
    #[serde(default)]
    pub answers: AnswersParams,
    /// Where it runs instead of its own collection (FS-046, FS-211).
    #[serde(default)]
    pub place: PlaceParams,
    /// The read time of the pages of the same query being read, so that a count taken with them
    /// is taken at their time (FS-011, KC-568); used while less than 55 minutes old.
    #[serde(default)]
    pub read_time: Option<String>,
    /// The call is a run of the aggregation, which the query history records (FS-055).
    #[serde(default, rename = "recordHistory")]
    pub record_history: bool,
}

impl std::fmt::Debug for AggregateParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AggregateParams")
            .field("record_history", &self.record_history)
            .finish_non_exhaustive()
    }
}

/// An aggregation's function (KC-460).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FunctionName {
    /// A count.
    Count,
    /// A sum.
    Sum,
    /// An average.
    Avg,
}

/// One aggregation's result, labelled by alias, function and field (FS-047).
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct AggregateView {
    /// The alias: the query's, or the name the server gives one without (KC-460, KC-534).
    pub alias: String,
    /// The function.
    pub function: FunctionName,
    /// The field summed or averaged, as the query JSON writes it; none for a count.
    pub field: Option<String>,
    /// The value in Typed JSON: an integer for a count, an integer or a double for a sum
    /// (KC-462), a double or null for an average (KC-463).
    pub value: Value,
}

/// What `firestore.documents.aggregate` returns.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct AggregateOutput {
    /// The results, in the order of the query's aggregations.
    pub results: Vec<AggregateView>,
    /// The time they were taken at.
    pub read_time: Option<String>,
    /// The read time given was 55 minutes old or more, so the aggregation was taken at the
    /// current time (FS-011).
    pub spans_two_times: bool,
    /// The results cover only the documents that hold each of these fields (KC-530, KC-490):
    /// the fields of several aggregations combined, those the query orders by, and those of its
    /// `!=` and `not-in` conditions (FS-047).
    pub covers_documents_with: Vec<String>,
    /// The reads the meter estimated for it (FS-142).
    pub estimated_reads: u64,
    /// Rules an Enterprise database was sent the query with, as warnings (FS-048).
    pub warnings: Vec<WarningView>,
    /// How many more warnings there were than those listed.
    pub warnings_more: usize,
}

/// `firestore.documents.aggregate` (FS-010, FS-047, FS-142).
#[derive(Clone, Copy, Debug, Default)]
pub struct Aggregate;

/// The fields the results of `query`'s aggregations cover (FS-047): those it orders by or holds
/// an inequality on, and, when the aggregations name more than one field, each of them.
fn covered_fields(query: &Query) -> Vec<String> {
    let mut fields: Vec<FieldPath> = fields_that_must_exist(query);
    let aggregated: Vec<&FieldPath> = query
        .aggregations
        .iter()
        .filter_map(|aggregation| match &aggregation.function {
            AggregationFunction::Count { .. } => None,
            AggregationFunction::Sum(field) | AggregationFunction::Average(field) => Some(field),
        })
        .collect();
    let mut distinct: Vec<&FieldPath> = aggregated.clone();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() > 1 {
        for field in aggregated {
            if !fields.contains(field) {
                fields.push(field.clone());
            }
        }
    }
    fields.iter().map(FieldPath::format).collect()
}

impl Command for Aggregate {
    type Params = AggregateParams;
    type Output = AggregateOutput;

    const META: CommandMeta = read_meta(
        text!("firestore.documents.aggregate"),
        key!("Aggregate documents"),
        key!("Counts, sums or averages the documents of a query in one request."),
        Scope::Resource,
    );

    fn connection(params: &AggregateParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn run<'a>(
        &'a self,
        params: AggregateParams,
        context: Context,
    ) -> BoxFuture<'a, Result<AggregateOutput, Error>> {
        Box::pin(async move {
            let reach = reach(&context, &params.connection).await?;
            let query = read_query_param(&params.query)?;
            let place = place_of(&params.place)?;
            let database =
                reach.database(params.database.as_deref().or(query.database.as_deref()))?;
            let answers = answers_of(&query, &params.answers)?;
            let asked = moved(query, place.as_ref())?;
            let query = resolve(&asked, &answers)?;
            let edition = context
                .local()
                .net()
                .firestore
                .edition(&reach.listings(), database.name().database());
            let warned = check_violations(&query, edition)?;
            let request = prepare_aggregation(&query, database.name())?;
            let given = read_time_param(params.read_time.as_ref())?;
            let now = context.ports().clock.now_utc();
            let sent_at = given.filter(|time| read_time_usable(*time, now));
            if params.record_history {
                record_query_run(
                    &context,
                    Some(context.history()),
                    reach.connection(),
                    database.name().database(),
                    now,
                    &asked,
                    &answers,
                );
            }
            let aggregated =
                match run_aggregation(&reach.retrier(), &database, &request, sent_at).await {
                    Ok(aggregated) => aggregated,
                    Err(error) => {
                        let (error, view) = failure_of(&error, &query, reach.is_emulator());
                        if view.message.is_some() || view.index.is_some() {
                            context.partial_result(&Refused { refusal: &view }).await?;
                        }
                        return Err(error);
                    }
                };
            // One request, its reads estimated (FS-142).
            reach.report(
                database.name().database(),
                query_path_key(&query.target),
                &aggregated.counts,
            );
            let name = database.name();
            let results = query
                .aggregations
                .iter()
                .zip(&aggregated.results)
                .map(|(aggregation, result)| {
                    let (function, field) = match &aggregation.function {
                        AggregationFunction::Count { .. } => (FunctionName::Count, None),
                        AggregationFunction::Sum(field) => {
                            (FunctionName::Sum, Some(field.format()))
                        }
                        AggregationFunction::Average(field) => {
                            (FunctionName::Avg, Some(field.format()))
                        }
                    };
                    AggregateView {
                        alias: result.alias.clone(),
                        function,
                        field,
                        value: aggregate_value(result.value, name),
                    }
                })
                .collect();
            Ok(AggregateOutput {
                results,
                read_time: aggregated.read_time.map(Timestamp::format_rfc3339),
                spans_two_times: given.is_some() && sent_at.is_none(),
                covers_documents_with: covered_fields(&query),
                estimated_reads: aggregated.counts.estimated_reads,
                warnings: warnings(&warned),
                warnings_more: warnings_more(&warned),
            })
        })
    }
}

/// An aggregation's value in Typed JSON, as its function types it.
fn aggregate_value(value: AggregateValue, database: &DatabaseName) -> Value {
    let value = match value {
        AggregateValue::Integer(number) => FirestoreValue::Integer(number),
        AggregateValue::Double(number) => FirestoreValue::Double(number),
        AggregateValue::Null => FirestoreValue::Null,
    };
    to_serde(&firecraft_model::typed_json::encode(&value, database))
}

// ----- firestore.queries.run_many --------------------------------------------------------------

/// One target of a run on several targets (FS-211): a connection, a database and, when the query
/// runs elsewhere than its own collection, the collection or collection group.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetParams {
    /// The connection.
    pub connection: String,
    /// The database ID; the query's `database`, or the connection's default database, when not
    /// given.
    #[serde(default)]
    pub database: Option<String>,
    /// A collection, as a path such as `users` or `users/alice/orders`.
    #[serde(default)]
    pub collection: Option<String>,
    /// The ID of the collections a collection-group query reads.
    #[serde(default)]
    pub collection_group: Option<String>,
    /// The document below which the collection group is read; the database's root when not
    /// given.
    #[serde(default)]
    pub parent: Option<String>,
    /// How many pages of it are read, one after the other; 1 when not given. A result that is
    /// read again gives as many as it holds (FS-012).
    #[serde(default)]
    pub pages: Option<NonZeroU32>,
    /// Whether the run on this target is recorded, where that differs from the `recordHistory` of
    /// all: a target whose first run was stopped or declined runs when the others are only read
    /// again (FS-055).
    #[serde(default, rename = "recordHistory")]
    pub record_history: Option<bool>,
}

impl std::fmt::Debug for TargetParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TargetParams").finish_non_exhaustive()
    }
}

/// `firestore.queries.run_many`: one query against up to 20 targets.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunManyParams {
    /// The query, in FireCraft's query JSON (FS-303), as a JSON object or as its text.
    pub query: Value,
    /// The answers to its parameters and wildcards (FS-057), the same for every target.
    #[serde(default)]
    pub answers: AnswersParams,
    /// The targets, 1 to 20.
    pub targets: Vec<TargetParams>,
    /// How many documents each target's first page asks for, from 10 to 1,000; the setting
    /// `behavior.firestore_page_size` when not given (FS-009).
    #[serde(default)]
    pub page_size: Option<u32>,
    /// The call is a run of the query, which the query history records for each target's
    /// connection and database (FS-055).
    #[serde(default, rename = "recordHistory")]
    pub record_history: bool,
}

impl std::fmt::Debug for RunManyParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunManyParams")
            .field("targets", &self.targets.len())
            .field("page_size", &self.page_size)
            .field("record_history", &self.record_history)
            .finish_non_exhaustive()
    }
}

/// One target's outcome (FS-211, PRD-014).
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct TargetOutput {
    /// The target's number, from 0, in the order given: the partial results name it.
    pub target: usize,
    /// The connection.
    pub connection: String,
    /// The database ID, once known.
    pub database: Option<String>,
    /// The collection path, or the collection ID of a collection group, once known.
    pub path: Option<String>,
    /// `path` is the collection ID of a collection group.
    pub collection_group: bool,
    /// Its first page, when it was read: page it further with `firestore.documents.query`.
    pub page: Option<PageOutput>,
    /// Why it failed, when it failed; the other targets ran on.
    pub error: Option<FailureView>,
    /// It was not read: the number of a confirmed large read was reached before it (PRD-015).
    pub not_read: bool,
    /// The query history was given this run (FS-055): it was asked for, and nothing refused the
    /// query before it was sent.
    pub recorded: bool,
}

/// What a run of `query` on `targets` reads at most, in pages of `size` documents.
fn targets_ask(query: &Query, size: u64, targets: &[TargetParams]) -> ReadAsk {
    let times = u64::try_from(targets.len()).unwrap_or(u64::MAX);
    let pages = targets.iter().map(|target| u64::from(target.pages()));
    ReadAsk::of_query(query, 0, size, times).with_pages(query, size, pages)
}

/// What `firestore.queries.run_many` returns.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct RunManyOutput {
    /// Each target, in the order given.
    pub targets: Vec<TargetOutput>,
    /// How many targets were read.
    pub read: usize,
    /// How many failed.
    pub failed: usize,
    /// How many were not read (PRD-015).
    pub not_read: usize,
    /// How many documents were delivered in all.
    pub documents: u64,
    /// How many more were read in all that this version cannot read (SEC-061).
    pub unread: u64,
}

/// `firestore.queries.run_many` (FS-211).
#[derive(Clone, Copy, Debug, Default)]
pub struct RunMany;

/// Where a target's query runs, once known.
struct TargetPlace {
    database: Option<String>,
    path: Option<PathKey>,
    /// The run was given to the history.
    recorded: bool,
}

impl TargetParams {
    fn pages(&self) -> u32 {
        self.pages.map_or(1, NonZeroU32::get)
    }
}

/// What `first` and the page after it, `next`, hold together.
fn joined(first: PageOutput, next: PageOutput) -> PageOutput {
    PageOutput {
        received: first.received.saturating_add(next.received),
        unread: first.unread.saturating_add(next.unread),
        pages: first.pages.saturating_add(next.pages),
        first_read_time: first.first_read_time,
        spans_two_times: first.spans_two_times || next.spans_two_times,
        skipped: first.skipped,
        reads: first.reads.saturating_add(next.reads),
        reads_at_least: first.reads_at_least || next.reads_at_least,
        warnings: first.warnings,
        warnings_more: first.warnings_more,
        ..next
    }
}

/// Reads the pages after `first`, which `ask` read: `pages` in all, of `size` documents each and
/// together no more than are `left` of a confirmed number. What fails leaves what was read, with
/// the error (PRD-014).
async fn read_further(
    ask: &PageAsk<'_>,
    first: PageOutput,
    (pages, size): (u32, u64),
    mut left: Option<u64>,
) -> Result<PageOutput, PageError> {
    let mut all = first;
    for _ in 1..pages {
        let Some(next) = all.next.as_ref().filter(|_| all.error.is_none()) else {
            break;
        };
        let after = read_cursor(next, ask.database.name()).map_err(PageError::failed)?;
        let asked = ReadAsk::of_query(ask.query, all.loaded, size, 1).page;
        let page = left.map_or(asked, |left| left.min(asked));
        if page == 0 {
            break;
        }
        let first_read_time =
            read_time_param(all.first_read_time.as_ref()).map_err(PageError::failed)?;
        let ask = PageAsk {
            loaded: all.loaded,
            after: Some(&after),
            page: u32::try_from(page).unwrap_or(u32::MAX),
            first_read_time,
            ..*ask
        };
        match read_page(&ask).await {
            Ok(next) => {
                left = left.map(|left| left.saturating_sub(next.received));
                all = joined(all, next);
            }
            Err(PageError::Failed(_, view, reads)) => {
                all.reads = all.reads.saturating_add(reads);
                all.error = Some(*view);
            }
            Err(stop) => return Err(stop),
        }
    }
    Ok(all)
}

/// Runs `query` on `target`, whose number is `number`: its first page, of `page` documents, and
/// those after it that it asks for, while anything is `left` of a confirmed number. The first run
/// that is recorded tells `told` its entry.
async fn run_target(
    context: &Context,
    query: &Query,
    params: &RunManyParams,
    target: &TargetParams,
    (number, page, left): (usize, u64, Option<u64>),
    place: &mut TargetPlace,
    told: &mut Option<RunRecord>,
) -> Result<PageOutput, PageError> {
    let reach = reach(context, &target.connection)
        .await
        .map_err(PageError::failed)?;
    let size = page_size(params.page_size, reach.settings().firestore_page_size)
        .map_err(PageError::failed)?;
    let place_moved = place_of(&PlaceParams {
        collection: target.collection.clone(),
        collection_group: target.collection_group.clone(),
        parent: target.parent.clone(),
    })
    .map_err(PageError::failed)?;
    let database = reach
        .database(target.database.as_deref().or(query.database.as_deref()))
        .map_err(PageError::failed)?;
    place.database = Some(database.name().database().to_owned());
    let answers = answers_of(query, &params.answers).map_err(PageError::failed)?;
    let asked = moved(query.clone(), place_moved.as_ref()).map_err(PageError::failed)?;
    let resolved = resolve(&asked, &answers).map_err(PageError::failed)?;
    place.path = Some(query_path_key(&resolved.target));
    let edition = context
        .local()
        .net()
        .firestore
        .edition(&reach.listings(), database.name().database());
    let warned = check_violations(&resolved, edition).map_err(PageError::failed)?;
    if target.record_history.unwrap_or(params.record_history) {
        place.recorded = true;
        record_query_run(
            context,
            // It is an entry for each target. The first stands for the run: it holds the query and
            // the answers that every other one has.
            told.take().as_ref(),
            reach.connection(),
            database.name().database(),
            context.ports().clock.now_utc(),
            &asked,
            &answers,
        );
    }
    let ask = PageAsk {
        context,
        reach: &reach,
        database: &database,
        query: &resolved,
        target: Some(number),
        loaded: 0,
        after: None,
        page: u32::try_from(page.min(u64::from(size.get()))).unwrap_or(u32::MAX),
        first_read_time: None,
        warnings: &warned,
    };
    let first = read_page(&ask).await?;
    let spent = first.received.saturating_add(first.skipped);
    let left = left.map(|left| left.saturating_sub(spent));
    let pages = (target.pages(), u64::from(size.get()));
    let mut all = read_further(&ask, first, pages, left).await?;
    // Nothing else ends it before its pages are read or the query has no more.
    let read = all.received.saturating_add(all.skipped);
    all.confirmed_items_reached = all.error.is_none()
        && all.more_may_follow
        && left.is_some_and(|left| left.saturating_add(spent) <= read);
    Ok(all)
}

impl Command for RunMany {
    type Params = RunManyParams;
    type Output = RunManyOutput;

    const META: CommandMeta = read_meta(
        text!("firestore.queries.run_many"),
        key!("Run a query on several targets"),
        key!("Runs one query against up to 20 collections, collection groups or databases."),
        Scope::Resource,
    );

    fn confirmation<'a>(
        &'a self,
        params: &'a RunManyParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        // A count out of range is refused by the run itself, before anything is asked or read.
        if params.targets.is_empty() || params.targets.len() > MAX_TARGETS {
            return Box::pin(async { Ok(None) });
        }
        Box::pin(query_read_asked(
            context,
            &params.query,
            params.page_size,
            &params.targets,
            0,
        ))
    }

    fn run<'a>(
        &'a self,
        params: RunManyParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RunManyOutput, Error>> {
        Box::pin(async move {
            let count = params.targets.len();
            if count == 0 || count > MAX_TARGETS {
                return Err(targets_invalid(text!("count"))
                    .with_fact(text!("found"), count)
                    .with_fact(text!("limit"), MAX_TARGETS));
            }
            let query = documents_query(&params.query)?;
            let settings = settings_of(&context).await?;
            let size = u64::from(page_size(params.page_size, settings.firestore_page_size)?.get());
            let ask = targets_ask(&query, size, &params.targets);
            // The items all targets may still read, when their number was confirmed.
            let mut left = large_read_allowed(
                &ask,
                settings.large_read_threshold(),
                context.confirmed_items(),
            )?;
            let mut output = RunManyOutput {
                targets: Vec::with_capacity(count),
                read: 0,
                failed: 0,
                not_read: 0,
                documents: 0,
                unread: 0,
            };
            let mut told = Some(context.history().clone());
            for (number, target) in params.targets.iter().enumerate() {
                let mut place = TargetPlace {
                    database: target.database.clone(),
                    path: None,
                    recorded: false,
                };
                let mut shown = TargetOutput {
                    target: number,
                    connection: target.connection.clone(),
                    database: None,
                    path: None,
                    collection_group: false,
                    page: None,
                    error: None,
                    not_read: false,
                    recorded: false,
                };
                let page = ask.page_within(left);
                if page == 0 && ask.page > 0 {
                    shown.not_read = true;
                    shown.database = place.database;
                    output.not_read = output.not_read.saturating_add(1);
                    output.targets.push(shown);
                    continue;
                }
                let read = run_target(
                    &context,
                    &query,
                    &params,
                    target,
                    (number, page, left),
                    &mut place,
                    &mut told,
                )
                .await;
                let spent;
                shown.database = place.database;
                shown.recorded = place.recorded;
                match place.path {
                    Some(PathKey::Path(path)) => shown.path = Some(path),
                    Some(PathKey::Group(id)) => {
                        shown.path = Some(id);
                        shown.collection_group = true;
                    }
                    Some(PathKey::None | PathKey::Other) | None => {}
                }
                match read {
                    Ok(read) => {
                        spent = read.received.saturating_add(read.skipped);
                        output.documents = output
                            .documents
                            .saturating_add(read.received.saturating_sub(read.unread));
                        output.unread = output.unread.saturating_add(read.unread);
                        output.read = output.read.saturating_add(1);
                        shown.page = Some(read);
                    }
                    Err(PageError::Stop(error)) => return Err(error),
                    Err(PageError::Failed(_, view, reads)) => {
                        spent = reads;
                        output.failed = output.failed.saturating_add(1);
                        shown.error = Some(*view);
                    }
                }
                left = left.map(|left| left.saturating_sub(spent));
                output.targets.push(shown);
            }
            Ok(output)
        })
    }
}

#[cfg(test)]
mod tests {
    use firecraft_model::firestore::{FieldPath, Map, Value};
    use firecraft_testkit::covers;

    use super::remove_field;

    /// The fields FireCraft added to a projection are taken out of what is shown, and a map left
    /// empty by them goes with them (FS-044, FS-045).
    #[test]
    fn the_fields_added_to_a_projection_are_not_shown() {
        covers!("FS-044");
        let mut inner = Map::new();
        inner.insert("b", Value::Integer(1));
        let mut kept = Map::new();
        kept.insert("c", Value::Integer(2));
        kept.insert("d", Value::Integer(3));
        let mut fields = Map::new();
        fields.insert("a", Value::Map(inner));
        fields.insert("k", Value::Map(kept));
        fields.insert("x", Value::Integer(4));
        for hidden in ["a.b", "k.c", "x", "absent.y"] {
            remove_field(&mut fields, FieldPath::parse(hidden).unwrap().segments());
        }
        let mut expected_kept = Map::new();
        expected_kept.insert("d", Value::Integer(3));
        let mut expected = Map::new();
        expected.insert("k", Value::Map(expected_kept));
        assert_eq!(fields, expected);
    }
}
