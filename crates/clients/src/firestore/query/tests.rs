//! The query calls against the scripted HTTP client: the request each prepared query becomes, the
//! reading of a page's stream (documents handed on as they are read, a stop between two, an
//! error after some, the counts of FS-140), and the typed results of aggregations (FS-047,
//! FS-142).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the lengths and counts here are small and fixed by the test"
)]

use std::ops::ControlFlow;
use std::time::Duration;

use firecraft_model::Category;
use firecraft_model::MonotonicTime;
use firecraft_model::firestore::query::wire::{RunAggregationQueryRequest, RunQueryRequest};
use firecraft_model::firestore::query::{
    Aggregation, AggregationFunction, Condition, Cursor, Direction, FieldOperator, Filter,
    GroupOperator, Operand, Order, Page, ParentSegment, Query, Target, UnaryOperator,
    prepare_aggregation, prepare_page,
};
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, FieldPath, Reference, Timestamp, Value,
};
use firecraft_ports::Clock;
use firecraft_ports::fakes::{FakeClock, FakeRandom};
use firecraft_testkit::covers;

use super::super::support::{Rig, emulator, google, name};
use super::{
    AGGREGATION_ANSWER_LIMIT, AggregateValue, PARENT_INVALID, run_aggregation,
    run_aggregation_request, run_query, run_query_request, run_query_within,
};
use crate::firestore::{DOCUMENTS_ANSWER_LIMIT, FirestoreDatabase, FirestoreError, PlaceStep};
use crate::refusal::RefusalKind;
use crate::retry::RetryWait;
use crate::retry::support::{Piece, Scripted, Step, retrier, run_advancing};

pub(crate) fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

pub(crate) fn field(text: &str) -> FieldPath {
    FieldPath::parse(text).unwrap()
}

pub(crate) fn reference(path: &str) -> Value {
    Value::Reference(Reference {
        database: this(),
        path: DocumentPath::from_text(path).unwrap(),
    })
}

pub(crate) fn cond(path: &str, op: FieldOperator, value: Value) -> Filter {
    Filter::Condition(Condition::field(field(path), op, value))
}

pub(crate) fn unary(path: &str, op: UnaryOperator) -> Filter {
    Filter::Condition(Condition::Unary {
        field: field(path),
        op,
    })
}

pub(crate) fn order(path: &str, direction: Direction) -> Order {
    Order {
        field: field(path),
        direction,
    }
}

pub(crate) fn cursor(values: Vec<Value>, before: bool) -> Option<Cursor> {
    Some(Cursor {
        values: values.into_iter().map(Operand::Value).collect(),
        before,
    })
}

/// The first page (or the page after `after`) of `query` on `(default)`, of `size`.
pub(crate) fn page_of(query: &Query, size: u32, after: Option<&Document>) -> RunQueryRequest {
    prepare_page(
        query,
        &this(),
        &Page {
            page_size: size,
            loaded: u64::from(after.is_some()),
            after,
        },
    )
    .unwrap()
    .unwrap()
    .request
}

pub(crate) fn aggregation_of(query: &Query) -> RunAggregationQueryRequest {
    prepare_aggregation(query, &this()).unwrap()
}

/// The last document of an earlier page: `c/d1` with `a` = 7.
pub(crate) fn last_loaded() -> Document {
    Document {
        path: DocumentPath::from_text("c/d1").unwrap(),
        fields: std::iter::once(("a".to_owned(), Value::Integer(7))).collect(),
        create_time: None,
        update_time: None,
    }
}

fn body(request: &firecraft_ports::HttpRequest) -> String {
    String::from_utf8(request.body().to_vec()).unwrap()
}

fn document_message(path: &str, time: &str) -> String {
    format!(
        r#"{{"document":{{"name":"{}","fields":{{"a":{{"integerValue":"1"}}}},"createTime":"{time}","updateTime":"{time}"}},"readTime":"{time}"}}"#,
        name(path)
    )
}

/// What the caller is told of `arrival`: the path of a document, or that there is one more.
fn told(arrival: &super::Arrival) -> String {
    match arrival {
        super::Arrival::Document(document) => document.path.format(),
        super::Arrival::Unread => "unread".to_owned(),
    }
}

/// A document at `path` with the field `b` = 2 and one that no version knows, `a`.
fn odd_message(path: &str) -> String {
    format!(
        r#"{{"document":{{"name":"{}","fields":{{"a":{{"oops":"secret-value"}},"b":{{"integerValue":"2"}}}}}}}}"#,
        name(path)
    )
}

fn stream(messages: &[String]) -> String {
    format!("[{}]", messages.join(",\n"))
}

const T1: &str = "2026-12-19T10:00:01Z";
const T2: &str = "2026-12-19T10:00:02Z";

#[test]
fn a_prepared_page_is_sent_to_its_parent_with_its_tree_and_its_read_time() {
    covers!("FS-306", "FS-009");
    let query = Query::new(Target::collection("c").unwrap());
    let request = page_of(&query, 50, None);
    let built = run_query_request(&google(), &request, None).unwrap();
    assert_eq!(
        built.url().path(),
        "/v1/projects/demo-project/databases/(default)/documents:runQuery"
    );
    assert_eq!(
        body(&built),
        r#"{"structuredQuery":{"from":[{"collectionId":"c"}],"orderBy":[{"field":{"fieldPath":"__name__"},"direction":"ASCENDING"}],"limit":50}}"#
    );
    // Under a document, each ID of the parent one encoded segment (FS-306); the time in the
    // body (KC-546).
    let mut query = Query::new(Target::collection("u/x/c").unwrap());
    query.target.parent = vec![
        ParentSegment::Id("u".to_owned()),
        ParentSegment::Id("a b+{c}".to_owned()),
    ];
    let request = page_of(&query, 10, None);
    let time = Timestamp::parse_rfc3339(T1).unwrap();
    let built = run_query_request(&emulator(), &request, Some(time)).unwrap();
    assert_eq!(
        built.url().path(),
        "/v1/projects/demo-project/databases/(default)/documents/u/a%20b%2B%7Bc%7D:runQuery"
    );
    assert!(body(&built).ends_with(r#","readTime":"2026-12-19T10:00:01.000000Z"}"#));
    // A request prepared for another database is never sent to this one.
    let other = FirestoreDatabase::new(
        &crate::request::ProjectId::parse("demo-project").unwrap(),
        "other-db",
        crate::firestore::Destination::Google,
    )
    .unwrap();
    let error = run_query_request(&other, &request, None).unwrap_err();
    assert_eq!(
        (error.category(), error.code()),
        (Category::Internal, PARENT_INVALID)
    );
}

#[test]
fn each_document_is_handed_on_in_the_order_of_the_stream_and_the_page_is_counted() {
    covers!("FS-140", "FS-009");
    let rig = Rig::new();
    let query = Query::new(Target::collection("c").unwrap());
    let request = page_of(&query, 10, None);
    let full: Vec<String> = (0..10)
        .map(|n| document_message(&format!("c/d{n}"), if n == 9 { T2 } else { T1 }))
        .collect();
    rig.answer(200, &stream(&full));
    let mut seen = Vec::new();
    let page = rig
        .drive(run_query(
            &rig.retrier(),
            &google(),
            &request,
            None,
            |arrival| {
                seen.push(told(&arrival));
                ControlFlow::Continue(())
            },
        ))
        .unwrap();
    assert_eq!(seen, (0..10).map(|n| format!("c/d{n}")).collect::<Vec<_>>());
    assert_eq!(page.received, 10);
    // The read time of the page is its last message's (KC-584).
    assert_eq!(page.read_time, Some(Timestamp::parse_rfc3339(T2).unwrap()));
    assert_eq!(page.last.as_ref().unwrap().path.format(), "c/d9");
    // A full page: more may exist.
    assert!(page.more_may_follow);
    assert!(!page.stopped);
    assert_eq!(page.counts.reads, 10);
    // An order on the document name alone is one range field: the count is exact (KC-500).
    assert!(!page.reads_at_least);

    // A page that is not full: no more.
    rig.answer(200, &stream(&[document_message("c/d2", T1)]));
    let page = rig
        .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
            ControlFlow::Continue(())
        }))
        .unwrap();
    assert!(!page.more_may_follow);

    // A query that returns nothing: one message with only a read time, counted one read
    // (KC-501, KC-562).
    rig.answer(200, &format!(r#"[{{"readTime":"{T1}","done":true}}]"#));
    let page = rig
        .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
            ControlFlow::Continue(())
        }))
        .unwrap();
    assert_eq!((page.received, page.counts.reads), (0, 1));
    assert!(page.read_time.is_some() && page.last.is_none());
}

#[test]
fn the_caller_can_stop_between_two_documents_and_keeps_what_arrived() {
    covers!("ARC-037", "FS-140");
    let rig = Rig::new();
    let query = Query::new(Target::collection("c").unwrap());
    let request = page_of(&query, 10, None);
    rig.answer(
        200,
        &stream(&[
            document_message("c/d0", T1),
            document_message("c/d1", T1),
            document_message("c/d2", T1),
        ]),
    );
    let mut seen = 0;
    let page = rig
        .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
            seen += 1;
            if seen == 2 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        }))
        .unwrap();
    // Nothing after the stop is handed on; what was received is counted (FS-140).
    assert_eq!(seen, 2);
    assert!(page.stopped);
    assert_eq!(page.received, 2);
    assert_eq!(page.counts.reads, 2);
    assert_eq!(page.last.as_ref().unwrap().path.format(), "c/d1");
    // Stopped, the page may have more after its last document.
    assert!(page.more_may_follow);
}

#[test]
fn an_error_that_ends_the_stream_keeps_what_arrived_and_reports_it_with_the_count() {
    covers!("FS-140", "ARC-051");
    let rig = Rig::new();
    let query = Query::new(Target::collection("c").unwrap());
    let request = page_of(&query, 10, None);
    rig.answer(
        200,
        &stream(&[
            document_message("c/d0", T1),
            document_message("c/d1", T1),
            r#"{"error":{"code":503,"message":"The service is currently unavailable.","status":"UNAVAILABLE"}}"#.to_owned(),
        ]),
    );
    let mut seen = 0;
    let failure = rig
        .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
            seen += 1;
            ControlFlow::Continue(())
        }))
        .unwrap_err();
    assert_eq!(seen, 2);
    assert_eq!(failure.page.received, 2);
    assert_eq!(failure.page.counts.reads, 2);
    assert_eq!(failure.page.last.as_ref().unwrap().path.format(), "c/d1");
    let FirestoreError::StreamEnded(ended) = &failure.error else {
        panic!("{:?}", failure.error);
    };
    assert_eq!(ended.refusal.kind(), RefusalKind::ServerFailed);
    assert_eq!(failure.error.error().code().as_str(), "google.unavailable");
    // A refusal of the whole query is read by the crate's reader, its message kept apart
    // (FS-051).
    let rig = Rig::new();
    rig.answer(
        400,
        r#"{"error":{"code":400,"message":"The query requires an index.","status":"FAILED_PRECONDITION"}}"#,
    );
    let failure = rig
        .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
            ControlFlow::Continue(())
        }))
        .unwrap_err();
    let refusal = failure.error.refusal().unwrap();
    assert_eq!(refusal.kind(), RefusalKind::PreconditionNotMet);
    assert_eq!(failure.error.error().category(), Category::Unsupported);
    assert_eq!(
        refusal.message().map(|text| text.as_received()),
        Some("The query requires an index.")
    );
    assert_eq!(failure.page.received, 0);
    assert_eq!(rig.sent().len(), 1);
}

/// A document that cannot be read, or of another collection, arrived and was read by Google: it
/// counts, and is not handed on (FS-140, FS-306).
#[test]
fn a_document_of_a_query_that_is_refused_is_counted() {
    covers!("FS-140");
    let query = Query::new(Target::collection("c").unwrap());
    let request = page_of(&query, 10, None);
    let nameless =
        format!(r#"{{"document":{{"fields":{{"a":{{"newKindValue":1}}}}}},"readTime":"{T1}"}}"#);
    for refused in [nameless, document_message("other/d1", T1)] {
        let rig = Rig::new();
        rig.answer(200, &stream(&[document_message("c/d0", T1), refused]));
        let failure = rig
            .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
                ControlFlow::Continue(())
            }))
            .unwrap_err();
        assert_eq!(failure.page.received, 1);
        assert_eq!(failure.page.counts.reads, 2);
    }
}

#[test]
fn skipped_results_are_summed_on_google_and_taken_at_their_largest_on_an_emulator() {
    covers!("FS-140");
    let mut query = Query::new(Target::collection("c").unwrap());
    query.offset = Some(2);
    let request = page_of(&query, 10, None);
    let answer = stream(&[
        format!(r#"{{"readTime":"{T1}","skippedResults":1}}"#),
        format!(r#"{{"readTime":"{T1}","skippedResults":1}}"#),
        document_message("c/d2", T1),
    ]);
    let rig = Rig::new();
    rig.answer(200, &answer);
    let page = rig
        .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
            ControlFlow::Continue(())
        }))
        .unwrap();
    assert_eq!((page.skipped, page.counts.reads), (2, 3));
    // The emulator repeats the whole offset on every message but the last (KC-533).
    let answer = stream(&[
        format!(
            r#"{{"document":{{"name":"{}"}},"readTime":"{T1}","skippedResults":2}}"#,
            name("c/d2")
        ),
        format!(
            r#"{{"document":{{"name":"{}"}},"readTime":"{T1}","skippedResults":2}}"#,
            name("c/d3")
        ),
        document_message("c/d4", T1),
    ]);
    rig.answer(200, &answer);
    let page = rig
        .drive(run_query(
            &rig.retrier(),
            &emulator(),
            &request,
            None,
            |_| ControlFlow::Continue(()),
        ))
        .unwrap();
    assert_eq!((page.skipped, page.counts.reads), (2, 5));
    // Never more than the offset sent.
    rig.answer(
        200,
        &format!(r#"[{{"readTime":"{T1}","skippedResults":9}}]"#),
    );
    let page = rig
        .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
            ControlFlow::Continue(())
        }))
        .unwrap();
    assert_eq!((page.skipped, page.counts.reads), (2, 3));
}

#[test]
fn a_query_of_several_range_fields_counts_its_reads_as_the_least_it_cost() {
    covers!("FS-140");
    let rig = Rig::new();
    let mut query = Query::new(Target::collection("c").unwrap());
    query.filter = Some(cond("a", FieldOperator::GreaterThan, Value::Integer(1)));
    rig.answer(200, &stream(&[document_message("c/d0", T1)]));
    let page = rig
        .drive(run_query(
            &rig.retrier(),
            &google(),
            &page_of(&query, 10, None),
            None,
            |_| ControlFlow::Continue(()),
        ))
        .unwrap();
    // `a` and `__name__` are two range fields (KC-500).
    assert!(page.reads_at_least);
    // An equality with the name order alone is one.
    let mut query = Query::new(Target::collection("c").unwrap());
    query.filter = Some(cond("a", FieldOperator::Equal, Value::Integer(1)));
    rig.answer(200, &stream(&[document_message("c/d0", T1)]));
    let page = rig
        .drive(run_query(
            &rig.retrier(),
            &google(),
            &page_of(&query, 10, None),
            None,
            |_| ControlFlow::Continue(()),
        ))
        .unwrap();
    assert!(!page.reads_at_least);
}

#[test]
fn a_message_the_api_does_not_document_is_refused_with_its_entry_and_never_its_text() {
    covers!("SEC-061", "SEC-091");
    let rig = Rig::new();
    let query = Query::new(Target::collection("c").unwrap());
    let request = page_of(&query, 10, None);
    for (answer, rule) in [
        (
            stream(&[r#"{"skippedResults":"secret"}"#.to_owned()]),
            "skipped_results_invalid",
        ),
        (
            stream(&[format!(
                // Without a name, nothing says which document it is.
                r#"{{"document":{{"nom":"{}","fields":{{"a":{{"oops":"secret"}}}}}}}}"#,
                name("c/d0")
            )]),
            "value_unknown_member",
        ),
    ] {
        rig.answer(200, &answer);
        let failure = rig
            .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
                ControlFlow::Continue(())
            }))
            .unwrap_err();
        let error = failure.error.error();
        assert_eq!(error.code().as_str(), "clients.answer_unexpected");
        assert!(format!("{error:?}").contains(rule), "{rule}: {error:?}");
        assert!(!format!("{failure:?}").contains("secret"));
        let FirestoreError::Unreadable(unreadable) = &failure.error else {
            panic!("{failure:?}");
        };
        assert!(matches!(
            unreadable.place().first(),
            Some(PlaceStep::Entry(_))
        ));
    }
}

/// Reads `messages` as the first page of ten of `query`, and what the caller was told of them.
fn told_of(
    query: &Query,
    messages: &[String],
) -> (
    Result<super::QueryPage, Box<super::QueryFailure>>,
    Vec<String>,
) {
    let rig = Rig::new();
    rig.answer(200, &stream(messages));
    let mut seen = Vec::new();
    let result = rig.drive(run_query(
        &rig.retrier(),
        &google(),
        &page_of(query, 10, None),
        None,
        |arrival| {
            seen.push(told(&arrival));
            ControlFlow::Continue(())
        },
    ));
    (result, seen)
}

#[test]
fn a_document_that_cannot_be_read_is_counted_in_its_place_and_hides_no_other() {
    covers!("SEC-061", "FS-009", "FS-140");
    for at in 0..10 {
        let path = |n: usize| format!("c/d{n}");
        let messages: Vec<String> = (0..10)
            .map(|n| {
                if n == at {
                    odd_message(&path(n))
                } else {
                    document_message(&path(n), T1)
                }
            })
            .collect();
        let (page, seen) = told_of(&all_of_c(), &messages);
        let page = page.unwrap();
        let expected: Vec<String> = (0..10)
            .map(|n| {
                if n == at {
                    "unread".to_owned()
                } else {
                    path(n)
                }
            })
            .collect();
        assert_eq!(seen, expected);
        assert_eq!((page.received, page.unread, page.counts.reads), (10, 1, 10));
        // All that arrived fills the page, and the next one starts after all of it.
        assert!(page.more_may_follow);
        let last = page.last.as_ref().unwrap();
        assert_eq!(last.path.format(), "c/d9");
        assert_eq!(page.last_unread, at == 9);
        // Only what could be read is there to start the next page by.
        assert_eq!(last.fields.get("a").is_none(), at == 9);
        assert_eq!(last.fields.get("b").is_some(), at == 9);
        let shown = format!("{page:?}");
        assert!(
            !shown.contains("secret") && !shown.contains("c/d"),
            "{shown}"
        );
    }
}

/// Only a document of which it is certain that it belongs to the result is counted in place of
/// being shown; any other refuses the answer at its place, as before.
#[test]
fn a_strange_document_that_cannot_be_read_is_refused_and_not_counted() {
    covers!("SEC-061", "FS-306", "FS-140");
    let below = |parent: &str| {
        let segments = parent.split('/').filter(|id| !id.is_empty());
        Query::new(Target {
            parent: segments
                .map(|id| ParentSegment::Id(id.to_owned()))
                .collect(),
            collection_id: "c".to_owned(),
            all_descendants: true,
        })
    };
    let group = below("");
    let named = |name: &str| {
        format!(r#"{{"document":{{"name":{name},"fields":{{"a":{{"oops":"secret-value"}}}}}}}}"#)
    };
    let cases = [
        (all_of_c(), odd_message("other/d1")),
        (all_of_c(), odd_message("c/d1/c/d2")),
        (all_of_c(), named("7")),
        (all_of_c(), named("\"c/d1\"")),
        (
            all_of_c(),
            named("\"projects/demo-other/databases/(default)/documents/c/d1\""),
        ),
        (
            all_of_c(),
            named("\"projects/demo-project/databases/other/documents/c/d1\""),
        ),
        (
            all_of_c(),
            r#"{"document":{"fields":{"a":{"oops":"secret-value"}}}}"#.to_owned(),
        ),
        (all_of_c(), r#"{"document":"secret-value"}"#.to_owned()),
        (group.clone(), odd_message("a/b/other/d1")),
        (below("a/b"), odd_message("a/x/c/d1")),
        (below("a/b"), odd_message("c/d1")),
    ];
    for (at, (query, odd)) in cases.into_iter().enumerate() {
        // The first message is at a place that every one of the queries reads.
        let (result, seen) = told_of(&query, &[odd]);
        let failure = result.unwrap_err();
        assert!(seen.is_empty(), "{at}: {seen:?}");
        let FirestoreError::Unreadable(unreadable) = &failure.error else {
            panic!("{at}: {failure:?}");
        };
        assert_eq!(unreadable.place().first(), Some(&PlaceStep::Entry(0)));
        assert_eq!((failure.page.received, failure.page.unread), (0, 0), "{at}");
        assert_eq!(failure.page.counts.reads, 1, "{at}");
        assert!(!format!("{failure:?}").contains("secret"), "{at}");
    }
    // Where such a query looks, it is counted.
    for (query, path) in [(group, "c/d1"), (below("a/b"), "a/b/x/y/c/d1")] {
        let (result, seen) = told_of(&query, &[odd_message(path)]);
        assert_eq!(
            (result.unwrap().unread, seen),
            (1, vec!["unread".to_owned()])
        );
    }
}

#[test]
fn what_is_kept_of_a_document_that_cannot_be_read_obeys_the_limits_of_a_document() {
    covers!("SEC-061", "FS-044");
    let nested = |levels: usize| {
        let mut value = r#"{"integerValue":"1"}"#.to_owned();
        for _ in 0..levels {
            value = format!(r#"{{"mapValue":{{"fields":{{"m":{value}}}}}}}"#);
        }
        value
    };
    // A document's fields are the first of the 64 levels that are read.
    let message = format!(
        r#"{{"document":{{"name":"{}","fields":{{"deep":{},"deeper":{}}}}}}}"#,
        name("c/d1"),
        nested(63),
        nested(64)
    );
    let (page, seen) = told_of(&all_of_c(), &[message]);
    let page = page.unwrap();
    // A value below the 64th level is one that cannot be read, and hides no other document.
    assert_eq!((page.received, page.unread), (1, 1));
    assert_eq!(seen, ["unread"]);
    let last = page.last.unwrap();
    assert!(page.last_unread);
    assert!(last.fields.get("deep").is_some() && last.fields.get("deeper").is_none());
    // Beyond the 200 levels of an answer nothing of it is read, and it is refused.
    let message = format!(
        r#"{{"document":{{"name":"{}","fields":{{"deep":{}}}}}}}"#,
        name("c/d1"),
        nested(95)
    );
    let (page, seen) = told_of(&all_of_c(), &[message]);
    assert_eq!((page.unwrap_err().page.unread, seen.len()), (0, 0));
}

/// Google may add what a message says at any time: one that says only what is not known here is
/// passed over, and no document of it is judged or counted.
#[test]
fn a_message_that_says_nothing_known_is_passed_over() {
    covers!("SEC-061");
    let later = format!(r#"{{"laterDocument":{{"name":"{}"}}}}"#, name("c/d1"));
    let (page, seen) = told_of(&all_of_c(), &[later, odd_message("c/d2")]);
    let page = page.unwrap();
    assert_eq!((page.received, page.unread, page.counts.reads), (1, 1, 1));
    assert_eq!(seen, ["unread"]);
    let (page, _) = told_of(&all_of_c(), &["7".to_owned()]);
    assert!(page.is_err(), "a message is an object");
}

fn aggregate(alias: Option<&str>, function: AggregationFunction) -> Aggregation {
    Aggregation {
        alias: alias.map(str::to_owned),
        function,
    }
}

#[test]
fn each_aggregation_result_is_typed_by_its_function_and_labelled_by_its_alias() {
    covers!("FS-142");
    let rig = Rig::new();
    let mut query = Query::new(Target::collection("c").unwrap());
    query.aggregations = vec![
        aggregate(Some("n"), AggregationFunction::Count { up_to: None }),
        aggregate(Some("total"), AggregationFunction::Sum(field("a"))),
        aggregate(Some("share"), AggregationFunction::Sum(field("b"))),
        aggregate(Some("mean"), AggregationFunction::Average(field("a"))),
        aggregate(Some("none"), AggregationFunction::Average(field("z"))),
    ];
    let request = aggregation_of(&query);
    rig.answer(
        200,
        &format!(
            r#"[{{"result":{{"aggregateFields":{{"n":{{"integerValue":"2500"}},"total":{{"integerValue":"4"}},"share":{{"doubleValue":6.5}},"mean":{{"doubleValue":2}},"none":{{"nullValue":null}}}}}},"readTime":"{T1}"}}]"#
        ),
    );
    let got = rig
        .drive(run_aggregation(&rig.retrier(), &google(), &request, None))
        .unwrap();
    let results: Vec<(&str, AggregateValue)> = got
        .results
        .iter()
        .map(|result| (result.alias.as_str(), result.value))
        .collect();
    assert_eq!(
        results,
        [
            ("n", AggregateValue::Integer(2500)),
            ("total", AggregateValue::Integer(4)),
            ("share", AggregateValue::Double(6.5)),
            ("mean", AggregateValue::Double(2.0)),
            ("none", AggregateValue::Null),
        ]
    );
    assert!(got.read_time.is_some());
    // One estimated read per 1,000 counted (3), and one per sum or average (4); no exact read.
    assert_eq!((got.counts.reads, got.counts.estimated_reads), (0, 7));
    let sent = rig.sent();
    assert_eq!(
        sent[0].url().path(),
        "/v1/projects/demo-project/databases/(default)/documents:runAggregationQuery"
    );
}

#[test]
fn an_aggregation_without_an_alias_is_read_by_the_name_the_server_gives_it() {
    covers!("FS-142");
    // Answered as the emulator answers, its one message ending with `"done": true`.
    let rig = Rig::new();
    let mut query = Query::new(Target::collection("c").unwrap());
    query.aggregations = vec![
        aggregate(None, AggregationFunction::Count { up_to: None }),
        aggregate(None, AggregationFunction::Sum(field("a"))),
    ];
    rig.answer(
        200,
        &format!(
            r#"[{{"result":{{"aggregateFields":{{"field_1":{{"integerValue":"0"}},"field_2":{{"integerValue":"0"}}}}}},"readTime":"{T1}","done":true}}]"#
        ),
    );
    let got = rig
        .drive(run_aggregation(
            &rig.retrier(),
            &google(),
            &aggregation_of(&query),
            None,
        ))
        .unwrap();
    assert_eq!(got.results[0].alias, "field_1");
    assert_eq!(got.results[1].alias, "field_2");
    // A count of nothing is still one estimated read.
    assert_eq!(got.counts.estimated_reads, 2);
}

#[test]
fn results_without_an_alias_are_numbered_among_themselves_beside_ones_with_an_alias() {
    covers!("FS-142");
    // As the emulator names them: `[c: count, avg(a), sum(a)]` answers `c`, `field_1` and
    // `field_2`.
    let rig = Rig::new();
    let mut query = Query::new(Target::collection("c").unwrap());
    query.aggregations = vec![
        aggregate(Some("c"), AggregationFunction::Count { up_to: None }),
        aggregate(None, AggregationFunction::Average(field("a"))),
        aggregate(None, AggregationFunction::Sum(field("a"))),
    ];
    rig.answer(
        200,
        &format!(
            r#"[{{"result":{{"aggregateFields":{{"c":{{"integerValue":"4"}},"field_1":{{"doubleValue":2.5}},"field_2":{{"integerValue":"10"}}}}}},"readTime":"{T1}","done":true}}]"#
        ),
    );
    let got = rig
        .drive(run_aggregation(
            &rig.retrier(),
            &google(),
            &aggregation_of(&query),
            None,
        ))
        .unwrap();
    let results: Vec<(&str, AggregateValue)> = got
        .results
        .iter()
        .map(|result| (result.alias.as_str(), result.value))
        .collect();
    assert_eq!(
        results,
        [
            ("c", AggregateValue::Integer(4)),
            ("field_1", AggregateValue::Double(2.5)),
            ("field_2", AggregateValue::Integer(10)),
        ]
    );
    // One estimated read for the count of 4, and one each for the average and the sum.
    assert_eq!(got.counts.estimated_reads, 3);
}

#[test]
fn an_aggregation_result_of_the_wrong_type_or_missing_is_refused() {
    covers!("SEC-061");
    let mut query = Query::new(Target::collection("c").unwrap());
    query.aggregations = vec![
        aggregate(Some("n"), AggregationFunction::Count { up_to: None }),
        aggregate(Some("m"), AggregationFunction::Average(field("a"))),
    ];
    let request = aggregation_of(&query);
    for (fields, rule) in [
        // A count that is a double.
        (
            r#"{"n":{"doubleValue":1.0},"m":{"nullValue":null}}"#,
            "result_type",
        ),
        // An average that is an integer.
        (
            r#"{"n":{"integerValue":"1"},"m":{"integerValue":"1"}}"#,
            "result_type",
        ),
        // A negative count.
        (
            r#"{"n":{"integerValue":"-1"},"m":{"nullValue":null}}"#,
            "result_type",
        ),
        // One left out, one not asked.
        (r#"{"n":{"integerValue":"1"}}"#, "result_not_answered"),
        (
            r#"{"n":{"integerValue":"1"},"m":{"nullValue":null},"x":{"nullValue":null}}"#,
            "result_not_asked",
        ),
    ] {
        let rig = Rig::new();
        rig.answer(
            200,
            &format!(r#"[{{"result":{{"aggregateFields":{fields}}},"readTime":"{T1}"}}]"#),
        );
        let error = rig
            .drive(run_aggregation(&rig.retrier(), &google(), &request, None))
            .unwrap_err()
            .error();
        assert_eq!(error.code().as_str(), "clients.answer_unexpected");
        assert!(format!("{error:?}").contains(rule), "{rule}: {error:?}");
    }
    // No result at all.
    let rig = Rig::new();
    rig.answer(200, &format!(r#"[{{"readTime":"{T1}"}}]"#));
    let error = rig
        .drive(run_aggregation(&rig.retrier(), &google(), &request, None))
        .unwrap_err()
        .error();
    assert!(format!("{error:?}").contains("result_missing"));
}

#[test]
fn every_filter_form_is_written_as_the_rest_tree_says() {
    covers!("QA-062");
    let mut query = Query::new(Target::collection("c").unwrap());
    query.filter = Some(Filter::group(
        GroupOperator::Or,
        vec![
            cond("a", FieldOperator::Equal, Value::Integer(1)),
            Filter::group(
                GroupOperator::And,
                vec![
                    unary("b", UnaryOperator::IsNull),
                    cond("__name__", FieldOperator::GreaterThan, reference("c/x")),
                ],
            ),
        ],
    ));
    query.orders = vec![order("a", Direction::Descending)];
    query.end_at = cursor(vec![Value::Integer(9)], true);
    let text = body(&run_query_request(&google(), &page_of(&query, 10, None), None).unwrap());
    assert!(text.contains(r#""where":{"compositeFilter":{"op":"OR","filters":[{"fieldFilter":{"field":{"fieldPath":"a"},"op":"EQUAL","value":{"integerValue":"1"}}},{"compositeFilter":{"op":"AND","filters":[{"unaryFilter":{"op":"IS_NULL","field":{"fieldPath":"b"}}},{"fieldFilter":{"field":{"fieldPath":"__name__"},"op":"GREATER_THAN","value":{"referenceValue":"projects/demo-project/databases/(default)/documents/c/x"}}}]}}]}}"#), "{text}");
    assert!(
        text.contains(r#""endAt":{"values":[{"integerValue":"9"}],"before":true}"#),
        "{text}"
    );
}

// ----- the read time, unknown members, an error inside the answer -------------------------------

#[test]
fn the_read_time_is_written_in_the_body_and_never_in_the_address() {
    covers!("FS-011", "FS-306");
    let time = Timestamp::parse_rfc3339(T1).unwrap();
    let mut query = Query::new(Target::collection("c").unwrap());
    let page = run_query_request(&google(), &page_of(&query, 10, None), Some(time)).unwrap();
    query.aggregations = vec![aggregate(
        Some("n"),
        AggregationFunction::Count { up_to: None },
    )];
    let aggregation =
        run_aggregation_request(&emulator(), &aggregation_of(&query), Some(time)).unwrap();
    for built in [page, aggregation] {
        assert_eq!(built.url().query(), None);
        assert!(!built.url().as_str().contains("2026"));
        assert!(
            body(&built).ends_with(r#","readTime":"2026-12-19T10:00:01.000000Z"}"#),
            "{}",
            body(&built)
        );
    }
}

#[test]
fn a_member_the_api_may_add_later_is_passed_over_and_a_value_stays_strict() {
    covers!("SEC-061");
    let rig = Rig::new();
    let query = Query::new(Target::collection("c").unwrap());
    let request = page_of(&query, 10, None);
    rig.answer(
        200,
        &stream(&[
            format!(
                r#"{{"document":{{"name":"{}","fields":{{"a":{{"integerValue":"1"}}}},"later":{{"x":[1]}}}},"readTime":"{T1}","explainMetrics":{{}},"later":true}}"#,
                name("c/d0")
            ),
            r#"{"later":"only"}"#.to_owned(),
        ]),
    );
    let page = rig
        .drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
            ControlFlow::Continue(())
        }))
        .unwrap();
    assert_eq!(page.received, 1);
    // A document that holds a value with an unknown member is not read, and is counted.
    rig.answer(
        200,
        &stream(&[format!(
            r#"{{"document":{{"name":"{}","fields":{{"a":{{"integerValue":"1","later":1}}}}}}}}"#,
            name("c/d0")
        )]),
    );
    let page = rig
        .drive(run_query(&rig.retrier(), &google(), &request, None, |it| {
            assert_eq!(told(&it), "unread");
            ControlFlow::Continue(())
        }))
        .unwrap();
    assert_eq!((page.received, page.unread), (1, 1));
    // An aggregation's message and result pass over what they do not know.
    let mut query = Query::new(Target::collection("c").unwrap());
    query.aggregations = vec![aggregate(
        Some("n"),
        AggregationFunction::Count { up_to: None },
    )];
    rig.answer(
        200,
        &format!(
            r#"[{{"result":{{"aggregateFields":{{"n":{{"integerValue":"3"}}}},"later":1}},"readTime":"{T1}","later":[]}}]"#
        ),
    );
    let aggregated = rig
        .drive(run_aggregation(
            &rig.retrier(),
            &google(),
            &aggregation_of(&query),
            None,
        ))
        .unwrap();
    assert_eq!(aggregated.results[0].value, AggregateValue::Integer(3));
}

#[test]
fn an_error_inside_an_aggregation_answer_is_read_by_its_status() {
    covers!("ARC-051");
    let rig = Rig::new();
    let mut query = Query::new(Target::collection("c").unwrap());
    query.aggregations = vec![aggregate(
        Some("n"),
        AggregationFunction::Count { up_to: None },
    )];
    rig.answer(
        200,
        r#"[{"error":{"code":403,"message":"secret-message","status":"PERMISSION_DENIED"}}]"#,
    );
    let error = rig
        .drive(run_aggregation(
            &rig.retrier(),
            &google(),
            &aggregation_of(&query),
            None,
        ))
        .unwrap_err();
    let FirestoreError::StreamEnded(ended) = &error else {
        panic!("{error:?}");
    };
    // Read by its status: no permission is named, so none is shown.
    assert_eq!(ended.refusal.kind(), RefusalKind::RefusedUnnamed);
    assert_eq!(error.error().category(), Category::Permission);
    assert!(!format!("{error:?} {}", error.error()).contains("secret"));
}

// ----- a page read as it arrives ----------------------------------------------------------------

/// What a streamed `runQuery` handed on, and when by the fake clock.
struct Arrived {
    result: Result<super::QueryPage, Box<super::QueryFailure>>,
    seen: Vec<(MonotonicTime, String)>,
    ended: MonotonicTime,
    sent: usize,
}

/// Runs the first page of `c` of ten against `steps`, within `limit` bytes, the caller stopping
/// after `stop_after` documents when one is given.
fn run_streamed(steps: Vec<Step>, limit: usize, stop_after: Option<usize>) -> Arrived {
    let clock = FakeClock::default();
    let http = Scripted::new(&clock, steps);
    let random = FakeRandom::with_seed(5);
    let progress = |_: &RetryWait| {};
    let cancelled = || false;
    let runner = retrier(&http, &clock, &random, 5, &progress, &cancelled);
    let query = Query::new(Target::collection("c").unwrap());
    let request = page_of(&query, 10, None);
    let mut seen = Vec::new();
    let result = run_advancing(
        &clock,
        run_query_within(&runner, &google(), &request, None, limit, |arrival| {
            seen.push((clock.monotonic(), told(&arrival)));
            if stop_after.is_some_and(|after| seen.len() >= after) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        }),
    );
    Arrived {
        result,
        seen,
        ended: clock.monotonic(),
        sent: http.sent().len(),
    }
}

fn at(seconds: u64) -> MonotonicTime {
    MonotonicTime::ORIGIN.saturating_add(Duration::from_secs(seconds))
}

/// An answer of documents `c/d0`… arriving one message every five seconds.
fn arriving(count: usize) -> Step {
    let mut pieces = vec![Piece::text("[")];
    for n in 0..count {
        if n > 0 {
            pieces.push(Piece::Wait(Duration::from_secs(5)));
            pieces.push(Piece::text(","));
        }
        // Each message in two pieces, the second only completing it.
        let message = document_message(&format!("c/d{n}"), T1);
        let (head, tail) = message.split_at(message.len() / 2);
        pieces.push(Piece::text(head));
        pieces.push(Piece::text(tail));
    }
    pieces.push(Piece::text("]"));
    Step::Pieces(200, Vec::new(), pieces)
}

#[test]
fn each_document_reaches_the_caller_once_its_message_has_arrived() {
    covers!("FS-052", "SEC-061");
    let arrived = run_streamed(vec![arriving(3)], DOCUMENTS_ANSWER_LIMIT, None);
    let page = arrived.result.unwrap();
    assert_eq!(page.received, 3);
    assert_eq!(
        arrived.seen,
        [
            (at(0), "c/d0".to_owned()),
            (at(5), "c/d1".to_owned()),
            (at(10), "c/d2".to_owned())
        ]
    );
}

#[test]
fn a_stop_ends_the_reading_and_nothing_more_is_awaited() {
    covers!("ARC-037", "FS-052");
    let arrived = run_streamed(vec![arriving(3)], DOCUMENTS_ANSWER_LIMIT, Some(1));
    let page = arrived.result.unwrap();
    assert!(page.stopped);
    assert_eq!(page.received, 1);
    assert_eq!(arrived.seen.len(), 1);
    // The rest of the answer, five seconds away, was never waited for.
    assert_eq!(arrived.ended, at(0));
}

#[test]
fn a_document_stream_is_refused_once_it_passes_its_limit_with_what_arrived_kept() {
    covers!("SEC-061", "FS-140");
    // The 64 MiB of a document stream, lowered for the test: a stand-in that repeats a small
    // document passes it at its third message.
    let message = document_message("c/d0", T1).len();
    let limit = 2 * message + message / 2;
    let arrived = run_streamed(vec![arriving(5)], limit, None);
    let failure = arrived.result.unwrap_err();
    assert_eq!(failure.error.error().code().as_str(), "http.body_too_large");
    assert_eq!(failure.page.received, 2);
    assert_eq!(failure.page.counts.reads, 2);
    assert_eq!(arrived.seen.len(), 2);
    // Refused while it arrives: the rest of the answer was never waited for.
    assert_eq!(arrived.ended, at(10));
    assert_eq!(
        arrived.sent, 1,
        "a read that handed documents on is not retried"
    );
    // A length announced above the limit is refused before a byte is read: the body here would
    // break off at its first byte.
    let arrived = run_streamed(
        vec![Step::Pieces(
            200,
            vec![("content-length", (DOCUMENTS_ANSWER_LIMIT + 1).to_string())],
            vec![Piece::Break],
        )],
        DOCUMENTS_ANSWER_LIMIT,
        None,
    );
    let failure = arrived.result.unwrap_err();
    assert_eq!(failure.error.error().code().as_str(), "http.body_too_large");
    assert!(arrived.seen.is_empty());
    // A body that breaks off after a document ends the read with it, never retried.
    let arrived = run_streamed(
        vec![
            Step::Pieces(
                200,
                Vec::new(),
                vec![
                    Piece::text("["),
                    Piece::text(&document_message("c/d0", T1)),
                    Piece::Break,
                ],
            ),
            arriving(1),
        ],
        DOCUMENTS_ANSWER_LIMIT,
        None,
    );
    let failure = arrived.result.unwrap_err();
    assert_eq!(arrived.sent, 1);
    assert_eq!(
        failure.error.error().code().as_str(),
        "test.connection_broken"
    );
    assert_eq!(failure.page.received, 1);
}

#[test]
fn a_query_that_was_never_answered_counts_no_read() {
    covers!("FS-140");
    // Refused before any answer: nothing was read. An answer that began is counted, one read at
    // the least (KC-501).
    let refused = Step::Answer(
        403,
        Vec::new(),
        r#"{"error":{"code":403,"status":"PERMISSION_DENIED"}}"#.to_owned(),
    );
    let begun = Step::Pieces(200, Vec::new(), vec![Piece::text("["), Piece::Break]);
    for (step, reads) in [(refused, 0), (begun, 1)] {
        let arrived = run_streamed(vec![step], DOCUMENTS_ANSWER_LIMIT, None);
        let failure = arrived.result.unwrap_err();
        assert_eq!(failure.page.received, 0);
        assert_eq!(failure.page.counts.reads, reads);
        assert!(!failure.page.more_may_follow);
    }
}

#[test]
fn an_answer_is_read_to_two_hundred_levels_of_json_and_no_deeper() {
    covers!("SEC-061");
    let nested = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    let rig = Rig::new();
    let query = Query::new(Target::collection("c").unwrap());
    let request = page_of(&query, 10, None);
    // The message is the first level; 199 arrays in a member it does not know make 200.
    for (arrays, read) in [(199, true), (200, false)] {
        rig.answer(
            200,
            &format!(r#"[{{"readTime":"{T1}","later":{}}}]"#, nested(arrays)),
        );
        let result = rig.drive(run_query(&rig.retrier(), &google(), &request, None, |_| {
            ControlFlow::Continue(())
        }));
        assert_eq!(result.is_ok(), read, "{arrays}");
        if let Err(failure) = result {
            assert_eq!(
                failure.error.error().code().as_str(),
                "clients.answer_unexpected"
            );
        }
    }
}

#[test]
fn an_aggregation_answer_is_read_to_one_mebibyte_and_no_more() {
    covers!("SEC-061");
    let mut query = Query::new(Target::collection("c").unwrap());
    query.aggregations = vec![aggregate(
        Some("n"),
        AggregationFunction::Count { up_to: None },
    )];
    let request = aggregation_of(&query);
    assert_eq!(AGGREGATION_ANSWER_LIMIT, 1_048_576);
    let answer = r#"[{"result":{"aggregateFields":{"n":{"integerValue":"3"}}}}]"#;
    for (padding, read) in [
        (AGGREGATION_ANSWER_LIMIT - answer.len(), true),
        (AGGREGATION_ANSWER_LIMIT - answer.len() + 1, false),
    ] {
        let rig = Rig::new();
        rig.answer(200, &format!("{answer}{}", " ".repeat(padding)));
        let result = rig.drive(run_aggregation(&rig.retrier(), &google(), &request, None));
        assert_eq!(result.is_ok(), read, "{padding}");
        if let Err(error) = result {
            assert_eq!(error.error().code().as_str(), "http.body_too_large");
        }
    }
}

// ----- an answer that breaks off, is refused, or names what was not asked ------------------------

fn all_of_c() -> Query {
    Query::new(Target::collection("c").unwrap())
}

/// Reads the first page of ten of `query` from an answer `body`.
fn answered(
    query: &Query,
    status: u16,
    body: &str,
) -> Result<super::QueryPage, Box<super::QueryFailure>> {
    let rig = Rig::new();
    rig.answer(status, body);
    rig.drive(run_query(
        &rig.retrier(),
        &google(),
        &page_of(query, 10, None),
        None,
        |_| ControlFlow::Continue(()),
    ))
}

#[test]
fn a_query_that_breaks_off_before_its_first_document_is_asked_again() {
    covers!("ARC-052", "FS-140");
    let half = document_message("c/d0", T1);
    let half = half.split_at(half.len() / 2).0;
    let broken = Step::Pieces(
        200,
        Vec::new(),
        vec![
            Piece::text("["),
            Piece::text(&format!(r#"{{"readTime":"{T1}"}},{half}"#)),
            Piece::Break,
        ],
    );
    let arrived = run_streamed(vec![broken, arriving(2)], DOCUMENTS_ANSWER_LIMIT, None);
    let page = arrived.result.unwrap();
    assert_eq!(arrived.sent, 2);
    assert_eq!((page.received, arrived.seen.len()), (2, 2));
    // The attempt that broke off ran and returned nothing (KC-501); the next returned two.
    assert_eq!(page.counts.reads, 3);
}

#[test]
fn a_refusal_wrapped_in_the_array_of_the_stream_keeps_its_status_and_its_message() {
    covers!("FS-051", "ARC-051");
    let error = r#"{"error":{"code":400,"message":"The query requires an index.","status":"FAILED_PRECONDITION"}}"#;
    for body in [error.to_owned(), format!("[{error}]")] {
        let failure = answered(&all_of_c(), 400, &body).unwrap_err();
        let refusal = failure.error.refusal().unwrap();
        assert_eq!(refusal.kind(), RefusalKind::PreconditionNotMet);
        assert_eq!(failure.error.error().category(), Category::Unsupported);
        assert_eq!(
            refusal.message().unwrap().as_received(),
            "The query requires an index."
        );
    }
}

#[test]
fn a_query_refused_inside_a_success_counts_no_read() {
    covers!("FS-140");
    let refusal = r#"{"error":{"code":403,"status":"PERMISSION_DENIED"}}"#;
    let failure = answered(&all_of_c(), 200, &format!("[{refusal}]")).unwrap_err();
    assert_eq!(failure.page.counts.reads, 0);
    // A query that had begun to answer ran: it is billed at least one read (KC-501).
    let begun = format!(r#"[{{"readTime":"{T1}"}},{refusal}]"#);
    let failure = answered(&all_of_c(), 200, &begun).unwrap_err();
    assert_eq!(failure.page.counts.reads, 1);
}

#[test]
fn a_query_of_one_collection_refuses_a_document_of_another() {
    covers!("SEC-061");
    let refused = |query: &Query, path: &str| {
        let result = answered(query, 200, &stream(&[document_message(path, T1)]));
        result.err().map(|failure| {
            assert_eq!(failure.page.received, 0);
            let error = failure.error.error();
            assert_eq!(error.code().as_str(), "clients.answer_unexpected");
            error.fact("rule").unwrap().to_string()
        })
    };
    let outside = Some("name_outside_collection".to_owned());
    assert_eq!(refused(&all_of_c(), "c/x"), None);
    assert_eq!(refused(&all_of_c(), "elsewhere/x"), outside);
    // A collection of the same ID under a document is another collection.
    assert_eq!(refused(&all_of_c(), "u/x/c/y"), outside);
    let nested = Query::new(Target::collection("u/x/c").unwrap());
    assert_eq!(refused(&nested, "u/x/c/y"), None);
    assert_eq!(refused(&nested, "u/z/c/y"), outside);
    // A collection group returns documents of many collections (KC-496).
    let group = Query::new(Target::group(Vec::new(), "c").unwrap());
    assert_eq!(refused(&group, "u/x/c/y"), None);
}

#[test]
fn a_document_of_another_database_is_refused() {
    covers!("FS-306");
    let body = r#"[{"document":{"name":"projects/demo-project/databases/other/documents/c/x"}}]"#;
    let failure = answered(&all_of_c(), 200, body).unwrap_err();
    assert_eq!(
        failure.error.error().code().as_str(),
        "clients.answer_unexpected"
    );
}

#[test]
fn more_may_follow_only_a_full_page() {
    covers!("FS-009");
    for (count, more) in [(9, false), (10, true)] {
        let messages: Vec<String> = (0..count)
            .map(|n| document_message(&format!("c/d{n}"), T1))
            .collect();
        let page = answered(&all_of_c(), 200, &stream(&messages)).unwrap();
        assert_eq!(page.more_may_follow, more, "{count}");
    }
}

#[test]
fn a_field_ordered_beside_the_document_name_is_a_second_range_field() {
    covers!("FS-140");
    // `__name__` always counts as a range field, and an ordered field counts beside another
    // (KC-500).
    let mut query = all_of_c();
    query.orders = vec![order("a", Direction::Ascending)];
    let page = answered(&query, 200, &stream(&[document_message("c/d", T1)])).unwrap();
    assert!(page.reads_at_least);
}

#[test]
fn an_error_message_without_a_usable_code_is_a_failure_of_the_server() {
    covers!("ARC-051");
    for code in ["", r#""code":7,"#, r#""code":"403","#] {
        let body = format!(r#"[{{"error":{{{code}"message":"x"}}}}]"#);
        let failure = answered(&all_of_c(), 200, &body).unwrap_err();
        let refusal = failure.error.refusal().unwrap();
        assert_eq!(
            (refusal.status(), refusal.kind()),
            (500, RefusalKind::ServerFailed),
            "{code}"
        );
    }
}

#[test]
fn a_done_that_is_not_a_boolean_is_refused() {
    covers!("SEC-061");
    let rule = |error: &FirestoreError| error.error().fact("rule").unwrap().to_string();
    let failure = answered(&all_of_c(), 200, r#"[{"done":"yes"}]"#).unwrap_err();
    assert_eq!(rule(&failure.error), "done_invalid");
    let rig = Rig::new();
    let mut query = all_of_c();
    query.aggregations = vec![aggregate(
        Some("n"),
        AggregationFunction::Count { up_to: None },
    )];
    rig.answer(
        200,
        r#"[{"result":{"aggregateFields":{"n":{"integerValue":"3"}}},"done":1}]"#,
    );
    let error = rig
        .drive(run_aggregation(
            &rig.retrier(),
            &google(),
            &aggregation_of(&query),
            None,
        ))
        .unwrap_err();
    assert_eq!(rule(&error), "done_invalid");
}

#[test]
fn an_alias_named_like_the_servers_never_labels_another_aggregation() {
    covers!("FS-047");
    let rig = Rig::new();
    let mut query = all_of_c();
    query.aggregations = vec![
        aggregate(Some("field_1"), AggregationFunction::Count { up_to: None }),
        aggregate(None, AggregationFunction::Sum(field("a"))),
    ];
    let mut request = aggregation_of(&query);
    let answer = r#"[{"result":{"aggregateFields":{"field_1":{"integerValue":"3"},"field_2":{"integerValue":"700"}}}}]"#;
    rig.answer(200, answer);
    let got = rig
        .drive(run_aggregation(&rig.retrier(), &google(), &request, None))
        .unwrap();
    let results: Vec<(&str, AggregateValue)> = got
        .results
        .iter()
        .map(|result| (result.alias.as_str(), result.value))
        .collect();
    assert_eq!(
        results,
        [
            ("field_1", AggregateValue::Integer(3)),
            ("field_2", AggregateValue::Integer(700)),
        ]
    );
    // A request made without that care is refused rather than read wrongly.
    request.structured_aggregation_query.aggregations[1].alias = None;
    rig.answer(200, answer);
    let error = rig
        .drive(run_aggregation(&rig.retrier(), &google(), &request, None))
        .unwrap_err();
    assert_eq!(
        error.error().fact("rule").unwrap().to_string(),
        "result_ambiguous"
    );
}
