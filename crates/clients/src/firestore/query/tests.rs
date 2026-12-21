//! The query calls against the scripted HTTP client: the request each prepared query becomes, the
//! reading of a page's stream (documents handed on as they are read, a stop between two, an
//! error after some, the counts of FS-140), and the typed results of aggregations (FS-047,
//! FS-142).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the lengths and counts here are small and fixed by the test"
)]

use std::ops::ControlFlow;

use firecraft_model::Category;
use firecraft_model::firestore::query::wire::{RunAggregationQueryRequest, RunQueryRequest};
use firecraft_model::firestore::query::{
    Aggregation, AggregationFunction, Condition, Cursor, Direction, FieldOperator, Filter,
    GroupOperator, Operand, Order, Page, ParentSegment, Query, Target, UnaryOperator,
    prepare_aggregation, prepare_page,
};
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, FieldPath, Reference, Timestamp, Value,
};
use firecraft_testkit::covers;

use super::super::support::{Rig, emulator, google, name};
use super::{AggregateValue, PARENT_INVALID, run_aggregation, run_query, run_query_request};
use crate::firestore::{FirestoreDatabase, FirestoreError, PlaceStep};
use crate::refusal::RefusalKind;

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
    let request = page_of(&query, 2, None);
    rig.answer(
        200,
        &stream(&[document_message("c/d0", T1), document_message("c/d1", T2)]),
    );
    let mut seen = Vec::new();
    let page = rig
        .drive(run_query(
            &rig.retrier(),
            &google(),
            &request,
            None,
            |document| {
                seen.push(document.path.format());
                ControlFlow::Continue(())
            },
        ))
        .unwrap();
    assert_eq!(seen, ["c/d0", "c/d1"]);
    assert_eq!(page.received, 2);
    // The read time of the page is its last message's (KC-584).
    assert_eq!(page.read_time, Some(Timestamp::parse_rfc3339(T2).unwrap()));
    assert_eq!(page.last.as_ref().unwrap().path.format(), "c/d1");
    // A full page: more may exist.
    assert!(page.more_may_follow);
    assert!(!page.stopped);
    assert_eq!(page.counts.reads, 2);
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
    let FirestoreError::StreamEnded(refusal) = &failure.error else {
        panic!("{:?}", failure.error);
    };
    assert_eq!(refusal.kind(), RefusalKind::ServerFailed);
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
            stream(&[
                document_message("c/d0", T1),
                r#"{"secret-member":1}"#.to_owned(),
            ]),
            "member_unknown",
        ),
        (
            stream(&[r#"{"skippedResults":"secret"}"#.to_owned()]),
            "skipped_results_invalid",
        ),
        (
            stream(&[format!(
                r#"{{"document":{{"name":"{}","fields":{{"a":{{"oops":"secret"}}}}}}}}"#,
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
