//! The query commands through the engine, on the rig of the read commands: Firestore and its
//! emulator played by the fake, the refusals and the broken stream from the stand-in's recorded
//! answers (QA-057), the device clock the rig's.

use std::time::Duration;

use firecraft_model::text;
use firecraft_testkit::standins::firestore::{FirestoreAnswer, FirestoreRequest, recorded};

use super::*;
use crate::{Event, Options};

mod unread;

/// The read time the answers carry: one second after the rig's clock starts.
const T: &str = "2025-12-19T00:00:01Z";
const T_SHOWN: &str = "2025-12-19T00:00:01.000000Z";

/// What an invocation delivered: its partial results and its end.
pub(super) struct Streamed {
    pub(super) partials: Vec<Value>,
    pub(super) outcome: Result<Value, Error>,
}

impl Streamed {
    pub(super) fn ok(&self) -> &Value {
        self.outcome
            .as_ref()
            .unwrap_or_else(|error| panic!("{error:?}"))
    }

    pub(super) fn error(&self) -> &Error {
        self.outcome.as_ref().unwrap_err()
    }

    /// The paths of the documents delivered.
    fn paths(&self) -> Vec<String> {
        self.partials
            .iter()
            .filter_map(|partial| partial["document"]["path"].as_str())
            .map(str::to_owned)
            .collect()
    }
}

impl Rig {
    /// Runs `id` and reads every event as it comes, as the interface does.
    pub(super) fn stream(&self, id: &str, params: &Value, options: Options) -> Streamed {
        let mut invocation = self.invoker().invoke_with(id, params, options);
        let mut partials = Vec::new();
        for _ in 0..10_000 {
            self.spawner.run_until_stalled();
            while let Some(event) = invocation.try_next() {
                let end = match event {
                    Event::PartialResult(value) => {
                        partials.push(value);
                        continue;
                    }
                    Event::Finished(value) => Ok(value),
                    Event::Failed(error) => Err(error),
                    Event::Cancelled => Err(Error::new(Category::Cancelled, crate::CANCELLED)),
                    Event::Started | Event::Progress(_) => continue,
                };
                return Streamed {
                    partials,
                    outcome: end,
                };
            }
        }
        panic!("{id} never ended");
    }

    fn query(&self, params: &Value) -> Streamed {
        self.stream("firestore.documents.query", params, Options::default())
    }

    /// The bodies of the requests sent to `at`, as JSON.
    fn bodies(&self, at: &str) -> Vec<Value> {
        self.firestore
            .data_sent()
            .into_iter()
            .filter(|sent| sent.place == at)
            .map(|sent| serde_json::from_str(&sent.body).unwrap())
            .collect()
    }
}

/// One message of a query's answer holding `path` of `database` with the field `n`.
fn found_in(database: &str, path: &str, n: i64) -> String {
    format!(
        r#"{{"document":{{"name":"projects/demo-project/databases/{database}/documents/{path}","fields":{{"n":{{"integerValue":"{n}"}},"m":{{"stringValue":"hidden {n}"}}}},"createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}},"readTime":"{T}"}}"#
    )
}

pub(super) fn found(path: &str, n: i64) -> String {
    found_in("(default)", path, n)
}

/// A query's answer of `messages`, or of its read time alone when there are none.
pub(super) fn answer(messages: &[String]) -> String {
    if messages.is_empty() {
        format!(r#"[{{"readTime":"{T}"}}]"#)
    } else {
        format!("[{}]", messages.join(","))
    }
}

/// `count` documents `users/u00`… with `n` from `first`.
fn users(first: i64, count: i64) -> Vec<String> {
    (first..first.saturating_add(count))
        .map(|n| found(&format!("users/u{n:02}"), n))
        .collect()
}

/// `users` ordered by `n`, in the query JSON of FS-303, with `extra` members of its
/// `structuredQuery`.
pub(super) fn users_query(extra: &Value) -> Value {
    let mut structured = json!({
        "from": [{"collectionId": "users"}],
        "orderBy": [{"field": {"fieldPath": "n"}, "direction": "ASCENDING"}],
    });
    for (name, value) in extra.as_object().unwrap() {
        structured[name] = value.clone();
    }
    json!({"firecraft": "query", "formatVersion": 1, "parent": "", "structuredQuery": structured})
}

pub(super) fn run_query_at(host: &str, database: &str, under: &str) -> String {
    place(
        "POST",
        host,
        &format!("/v1/projects/demo-project/databases/{database}/documents{under}:runQuery"),
    )
}

/// The figures of the meter's first connection and database, by path.
fn paths_metered(rig: &Rig) -> Value {
    rig.meter()["connections"][0]["resources"][0]["paths"].clone()
}

// ----- paging -----------------------------------------------------------------------------------

/// A query is read one page per call: the first page asks for the page size with the full order
/// written out and no read time; its documents arrive as partial results in Typed JSON, and its
/// result says how many are loaded, that more may follow, what the next page starts after and
/// its read time. The next page sends a cursor after the last document and that read time; the
/// last page, which comes back short, says no more may follow, and an empty one is counted as a
/// read (KC-501).
#[test]
fn a_query_is_paged_with_a_cursor_after_the_last_document_at_the_first_pages_read_time() {
    covers!(C: "FS-009", "FS-011", "FS-044", "FS-052", "FS-140", "FS-209");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    rig.firestore.answer(&at, 200, &answer(&users(0, 10)));
    let first = rig.query(&json!({
        "connection": id, "query": users_query(&json!({})), "page_size": 10,
    }));
    let page = first.ok();
    assert_eq!(page["received"], 10);
    assert_eq!(page["loaded"], 10);
    assert_eq!(page["more_may_follow"], true);
    assert_eq!(page["first_read_time"], T_SHOWN);
    assert_eq!(page["read_time"], T_SHOWN);
    assert_eq!(page["spans_two_times"], false);
    assert_eq!(page["projected"], false);
    assert_eq!(page["reads"], 10);
    assert_eq!(page["reads_at_least"], true);
    assert_eq!(page["error"], Value::Null);
    let next = page["next"].as_str().unwrap().to_owned();
    assert_eq!(first.partials.len(), 10);
    assert_eq!(first.paths()[0], "users/u00");
    assert_eq!(first.partials[3]["document"]["data"]["n"], 3);
    assert_eq!(first.partials[3]["partial"], false);
    assert!(first.partials[3].get("target").is_none());

    rig.firestore.answer(&at, 200, &answer(&users(10, 3)));
    let second = rig.query(&json!({
        "connection": id, "query": users_query(&json!({})), "page_size": 10,
        "loaded": 10, "after": next, "read_time": page["first_read_time"],
    }));
    let last = second.ok();
    assert_eq!(last["received"], 3);
    assert_eq!(last["loaded"], 13);
    assert_eq!(last["more_may_follow"], false);
    assert_eq!(last["next"], Value::Null);
    assert_eq!(last["first_read_time"], T_SHOWN);
    assert_eq!(second.paths(), ["users/u10", "users/u11", "users/u12"]);

    let bodies = rig.bodies(&at);
    assert_eq!(bodies.len(), 2);
    let order = json!([
        {"field": {"fieldPath": "n"}, "direction": "ASCENDING"},
        {"field": {"fieldPath": "__name__"}, "direction": "ASCENDING"},
    ]);
    assert_eq!(bodies[0]["structuredQuery"]["orderBy"], order);
    assert_eq!(bodies[0]["structuredQuery"]["limit"], 10);
    assert_eq!(bodies[0].get("readTime"), None);
    assert_eq!(bodies[0]["structuredQuery"].get("startAt"), None);
    assert_eq!(bodies[1]["structuredQuery"]["orderBy"], order);
    assert_eq!(
        bodies[1]["structuredQuery"]["startAt"],
        json!({"values": [
            {"integerValue": "9"},
            {"referenceValue": "projects/demo-project/databases/(default)/documents/users/u09"},
        ], "before": false})
    );
    assert_eq!(bodies[1]["readTime"], T_SHOWN);

    // A last page that holds nothing is still a request Google bills one read for.
    rig.firestore.answer(&at, 200, &answer(&[]));
    let empty = rig.query(&json!({
        "connection": id, "query": users_query(&json!({})), "page_size": 10,
        "loaded": 10, "after": page["next"], "read_time": page["first_read_time"],
    }));
    assert_eq!(empty.ok()["received"], 0);
    assert_eq!(empty.ok()["reads"], 1);
    assert_eq!(empty.ok()["more_may_follow"], false);
    assert_eq!(
        paths_metered(&rig),
        json!([{"path": "users", "other_paths": false, "collection_group": false,
                "figures": at_least(14)}])
    );
}

/// FS-011: once the first page's read time is 55 minutes old by the device clock, the next page
/// is read at the current time, and the result says it spans two points in time; until then it
/// is read at the first page's time.
#[test]
fn a_page_after_fifty_five_minutes_is_read_at_the_current_time_and_says_so() {
    covers!(C: "FS-011");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    rig.firestore.answer(&at, 200, &answer(&users(0, 10)));
    let first = rig.query(&json!({
        "connection": id, "query": users_query(&json!({})), "page_size": 10,
    }));
    let page = first.ok().clone();
    let next = |rig: &Rig| {
        rig.query(&json!({
            "connection": id, "query": users_query(&json!({})), "page_size": 10,
            "loaded": 10, "after": page["next"], "read_time": page["first_read_time"],
        }))
    };
    // The answer's time is a second after the clock's start: 54 minutes on, it is younger than 55.
    rig.clock.advance(Duration::from_secs(54 * 60));
    let young = next(&rig);
    assert_eq!(young.ok()["spans_two_times"], false);
    rig.clock.advance(Duration::from_secs(2 * 60));
    let old = next(&rig);
    assert_eq!(old.ok()["spans_two_times"], true);
    assert_eq!(old.ok()["first_read_time"], T_SHOWN);
    let bodies = rig.bodies(&at);
    assert_eq!(bodies[1]["readTime"], T_SHOWN);
    assert_eq!(bodies[2].get("readTime"), None);
    assert!(bodies[2]["structuredQuery"].get("startAt").is_some());
}

/// A cursor after `users/u09`, as a page's result gives it.
const CURSOR: &str = r#"{"name":"projects/demo-project/databases/(default)/documents/users/u09","fields":{"n":{"integerValue":"9"}}}"#;

/// The figures of `reads` exact reads that are the least the query cost: an ordered query has
/// `__name__` and its own order as range fields (KC-500).
fn at_least(reads: u64) -> Value {
    let mut counted = figures(reads, 0);
    counted["at_least"] = json!(true);
    counted
}

/// A cursor or a read time given out of turn is refused before anything is sent.
#[test]
fn a_cursor_or_a_read_time_out_of_turn_is_refused_before_anything_is_sent() {
    covers!(C: "FS-044");
    let rig = rig();
    let id = rig.real();
    let query = users_query(&json!({}));
    for (params, rule) in [
        (json!({"loaded": 10}), "loaded_without_cursor"),
        (json!({"after": "{}"}), "cursor_without_loaded"),
        (
            json!({"loaded": 10, "after": "not a cursor"}),
            "not_readable",
        ),
        (json!({"read_time": T}), "read_time_without_cursor"),
        (
            json!({"loaded": 1, "after": CURSOR, "read_time": "yesterday"}),
            "read_time_invalid",
        ),
    ] {
        let mut all = params.clone();
        all["connection"] = json!(id);
        all["query"] = query.clone();
        let refused = rig.query(&all);
        assert_eq!(
            refused.error().code().as_str(),
            "firestore.cursor_invalid",
            "{params}"
        );
        assert_eq!(
            refused.error().fact("rule").map(|rule| rule.to_string()),
            Some(rule.to_owned()),
            "{params}"
        );
    }
    assert!(rig.firestore.data_sent().is_empty());
}

// ----- before sending ----------------------------------------------------------------------------

/// FS-057: answers that do not resolve the query are refused before anything is sent, naming the
/// rule and the position of the parameter or wildcard, never the answer.
#[test]
fn a_query_whose_answers_do_not_resolve_it_is_refused_with_the_position_of_what_is_missing() {
    covers!("FS-057");
    let rig = rig();
    let id = rig.real();
    let query = json!({
        "firecraft": "query", "formatVersion": 1, "parent": "users/{uid}",
        "structuredQuery": {
            "from": [{"collectionId": "orders"}],
            "where": {"fieldFilter": {
                "field": {"fieldPath": "total"}, "op": "GREATER_THAN",
                "value": {"$parameter": "least"},
            }},
        },
        "parameters": [
            {"name": "since", "type": "timestampValue", "whenEmpty": "dropCondition"},
            {"name": "least", "type": "integerValue"},
        ],
    });
    for (answers, rule, position) in [
        (
            json!({"values": {"least": {"integerValue": "3"}}}),
            "wildcard_empty",
            1,
        ),
        (json!({"wildcards": {"uid": "alice"}}), "parameter_empty", 2),
        (
            json!({"wildcards": {"uid": "alice"}, "values": {"least": {"stringValue": "3"}}}),
            "parameter_type",
            2,
        ),
        (
            json!({"wildcards": {"uid": "alice"}, "values": {"least": {"notAValue": "3"}}}),
            "parameter_type",
            2,
        ),
    ] {
        let refused = rig.query(&json!({"connection": id, "query": query, "answers": answers}));
        let error = refused.error();
        assert_eq!(
            error.code().as_str(),
            "firestore.query_invalid",
            "{answers}"
        );
        assert_eq!(
            error.fact("rule").map(|rule| rule.to_string()),
            Some(rule.to_owned())
        );
        assert_eq!(
            error.fact("position").map(|found| found.to_string()),
            Some(position.to_string()),
            "{answers}"
        );
        assert!(!format!("{error:?}").contains('3'), "{error:?}");
    }
    assert!(rig.firestore.data_sent().is_empty());

    // Resolved: sent under the document the wildcard named.
    let at = run_query_at(GOOGLE, "(default)", "/users/alice");
    rig.firestore.answer(&at, 200, &answer(&[]));
    rig.query(&json!({
        "connection": id, "query": query,
        "answers": {"wildcards": {"uid": "alice"}, "values": {"least": {"integerValue": "3"}}},
    }))
    .ok();
    let bodies = rig.bodies(&at);
    assert_eq!(
        bodies[0]["structuredQuery"]["where"]["fieldFilter"]["value"],
        json!({"integerValue": "3"})
    );
}

/// FS-048, FS-047: each kind of violation is refused before anything is sent, every violation in
/// the one refusal, on a database whose edition no listing told (read as Standard).
#[test]
fn each_kind_of_violation_is_refused_before_anything_is_sent() {
    covers!("FS-048");
    let rig = rig();
    let id = rig.real();
    let values = |count: i64| json!({"arrayValue": {"values": (0..count).map(|n| json!({"integerValue": n.to_string()})).collect::<Vec<_>>()}});
    let condition = |field: &str, op: &str, value: Value| json!({"fieldFilter": {"field": {"fieldPath": field}, "op": op, "value": value}});
    let cases = [
        (
            json!({"where": condition("a", "IN", values(31))}),
            "in_values",
        ),
        (
            json!({"where": condition("a", "NOT_IN", values(11))}),
            "not_in_values",
        ),
        (
            json!({"where": {"compositeFilter": {"op": "OR", "filters": [
                condition("a", "NOT_IN", values(2)),
                condition("b", "EQUAL", json!({"integerValue": "1"})),
            ]}}}),
            "not_in_with_or",
        ),
        (
            json!({"where": {"compositeFilter": {"op": "AND", "filters": [
                condition("a", "NOT_EQUAL", json!({"integerValue": "1"})),
                condition("b", "NOT_EQUAL", json!({"integerValue": "1"})),
            ]}}}),
            "not_equal_twice",
        ),
        (
            json!({"where": {"compositeFilter": {"op": "AND", "filters": [
                condition("a", "ARRAY_CONTAINS", json!({"integerValue": "1"})),
                condition("b", "ARRAY_CONTAINS", json!({"integerValue": "1"})),
            ]}}}),
            "array_contains_twice",
        ),
    ];
    for (structured, rule) in cases {
        let refused = rig.query(&json!({"connection": id, "query": users_query(&structured)}));
        let error = refused.error();
        assert_eq!(error.category(), Category::InvalidInput, "{rule}");
        assert_eq!(error.code().as_str(), "firestore.query_invalid", "{rule}");
        assert_eq!(
            error.fact("rule").map(|found| found.to_string()),
            Some(rule.to_owned())
        );
    }
    // Six aggregations, on every edition (FS-047).
    let mut six = users_query(&json!({}));
    six["aggregations"] = json!(
        (0..6)
            .map(|n| json!({"alias": format!("c{n}"), "count": {}}))
            .collect::<Vec<_>>()
    );
    let refused = rig.stream(
        "firestore.documents.aggregate",
        &json!({"connection": id, "query": six}),
        Options::default(),
    );
    assert_eq!(
        refused.error().fact("rule").map(|found| found.to_string()),
        Some("aggregations".to_owned())
    );
    assert!(rig.firestore.data_sent().is_empty());
}

// ----- the stream -------------------------------------------------------------------------------

/// FS-052, KC-468: a stream that ends with an error after two documents delivers both, and the
/// result says it is incomplete, with the error; both are counted, and the next page may start
/// after the second.
#[test]
fn a_stream_that_ends_with_an_error_keeps_what_it_delivered() {
    covers!(C: "FS-052", "FS-140", "QA-057");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    rig.firestore.recorded(
        &at,
        &recorded::answer(FirestoreRequest::RunQuery, FirestoreAnswer::StreamError),
    );
    let query = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
                       "structuredQuery": {"from": [{"collectionId": "users"}]}});
    let streamed = rig.query(&json!({"connection": id, "query": query}));
    let page = streamed.ok();
    assert_eq!(streamed.paths(), ["users/u0", "users/u1"]);
    assert_eq!(page["received"], 2);
    assert_eq!(page["reads"], 2);
    assert_eq!(page["error"]["category"], "network");
    assert_eq!(page["more_may_follow"], true);
    assert!(page["next"].is_string());
    assert_eq!(
        rig.meter()["connections"][0]["figures"]["exact"]["reads"],
        2
    );
}

/// ARC-037: a cancel while the answer has not come stops the query, and nothing is counted; a
/// cancel while documents wait to be delivered ends the invocation as cancelled, and every
/// document received is counted (FS-140).
#[test]
fn a_cancelled_query_stops_and_counts_what_it_received() {
    covers!(C: "ARC-037", "FS-140");
    let rig = rig();
    let id = rig.emulator();
    let at = run_query_at(EMULATOR, "(default)", "");
    rig.firestore.hang(&at);
    let params = json!({"connection": id, "query": users_query(&json!({})), "page_size": 100});
    let mut waiting = rig.invoker().invoke("firestore.documents.query", &params);
    rig.spawner.run_until_stalled();
    waiting.cancel();
    rig.spawner.run_until_stalled();
    assert_eq!(
        block_on(waiting.outcome()).unwrap().unwrap_err().category(),
        Category::Cancelled
    );
    assert_eq!(rig.meter()["connections"], json!([]));

    // Seventy documents, more than the invocation holds unread: the command waits for room.
    rig.firestore.answer(&at, 200, &answer(&users(0, 70)));
    let mut full = rig.invoker().invoke("firestore.documents.query", &params);
    rig.spawner.run_until_stalled();
    full.cancel();
    rig.spawner.run_until_stalled();
    assert_eq!(
        block_on(full.outcome()).unwrap().unwrap_err().category(),
        Category::Cancelled
    );
    let meter = rig.meter();
    assert_eq!(meter["connections"][0]["emulator"], true);
    assert_eq!(meter["connections"][0]["figures"]["exact"]["reads"], 70);
}

/// FS-052, ARC-036: each document is delivered while the rest of the answer is still to come; a
/// cancel in the middle of the answer ends the query at once, and the documents received until
/// then are counted once, as the least it cost (FS-140).
#[test]
fn documents_are_delivered_while_the_answer_arrives_and_counted_when_it_is_cut_short() {
    covers!(C: "FS-052", "ARC-037", "FS-140");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    let begun = format!("[{},{},{{\"docu", users(0, 1)[0], users(1, 1)[0]);
    rig.firestore.stall(&at, &begun);
    let params = json!({"connection": id, "query": users_query(&json!({})), "page_size": 10});
    let mut running = rig.invoker().invoke("firestore.documents.query", &params);
    rig.spawner.run_until_stalled();
    let mut seen = Vec::new();
    while let Some(event) = running.try_next() {
        match event {
            Event::PartialResult(part) => seen.push(part["document"]["path"].clone()),
            Event::Started => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(seen, ["users/u00", "users/u01"]);
    assert!(!running.is_ended());
    running.cancel();
    rig.spawner.run_until_stalled();
    assert_eq!(
        block_on(running.outcome()).unwrap().unwrap_err().category(),
        Category::Cancelled
    );
    assert_eq!(
        paths_metered(&rig),
        json!([{"path": "users", "other_paths": false, "collection_group": false,
                "figures": at_least(2)}])
    );
}

// ----- the large read ---------------------------------------------------------------------------

/// PRD-015 through FS-009's pages: a page that would take the total loaded above
/// `safety.large_read_items` is refused until confirmed with the threshold, naming it and the
/// total; confirmed, it reads no more than the threshold in all and says more may exist, and once
/// that many are loaded it asks again, for a number that reads on.
#[test]
fn a_page_above_the_large_read_threshold_waits_for_its_confirmation() {
    covers!(C: "FS-009");
    let rig = rig();
    let id = rig.real();
    rig.ok(
        "settings.set",
        &json!({"key": "safety.large_read_items", "value": 15}),
    );
    let at = run_query_at(GOOGLE, "(default)", "");
    rig.firestore.answer(&at, 200, &answer(&users(0, 10)));
    let query = users_query(&json!({}));
    let first = rig.query(&json!({"connection": id, "query": query, "page_size": 10}));
    let next = first.ok()["next"].clone();
    rig.firestore.forget_sent();
    let second = json!({"connection": id, "query": query, "page_size": 10, "loaded": 10,
                        "after": next, "read_time": first.ok()["first_read_time"]});
    let refused = rig.query(&second);
    let error = refused.error();
    assert_eq!(error.code().as_str(), "command.confirmation_required");
    assert_eq!(error.fact("confirm").unwrap().to_string(), "[15]");
    assert_eq!(error.fact("items"), Some(20_u64.into()));
    assert!(refused.partials.is_empty());
    assert!(rig.firestore.data_sent().is_empty());

    rig.firestore.answer(&at, 200, &answer(&users(10, 5)));
    let confirmed = rig.stream(
        "firestore.documents.query",
        &second,
        Options::default().confirmed("15"),
    );
    assert_eq!(confirmed.ok()["received"], 5);
    assert_eq!(confirmed.ok()["loaded"], 15);
    assert_eq!(confirmed.ok()["more_may_follow"], true);
    assert_eq!(confirmed.ok()["confirmed_items_reached"], true);
    assert_eq!(rig.bodies(&at)[0]["structuredQuery"]["limit"], 5);

    rig.firestore.forget_sent();
    let third = json!({"connection": id, "query": query, "page_size": 10, "loaded": 15,
                       "after": confirmed.ok()["next"], "read_time": T});
    let past = rig.stream(
        "firestore.documents.query",
        &third,
        Options::default().confirmed("15"),
    );
    assert_eq!(
        past.error().code().as_str(),
        "command.confirmation_required"
    );
    assert_eq!(past.error().fact("confirm").unwrap().to_string(), "[16]");
    assert!(rig.firestore.data_sent().is_empty());
}

// ----- refusals ---------------------------------------------------------------------------------

/// FS-051: a query a real database refuses for a missing index fails with the refusal's category
/// and code, after one partial result that holds the server's message as inert text and the index
/// the query may need; the emulator's refusal has the message but no index section.
#[test]
fn a_refused_query_is_shown_with_the_servers_message_and_the_index_it_may_need() {
    covers!(C: "FS-051", "QA-057");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    let refusal = recorded::answer(FirestoreRequest::RunQuery, FirestoreAnswer::IndexMissing);
    rig.firestore.recorded(&at, &refusal);
    let query = users_query(&json!({"where": {"fieldFilter": {
        "field": {"fieldPath": "status"}, "op": "EQUAL", "value": {"stringValue": "open"},
    }}}));
    let refused = rig.query(&json!({"connection": id, "query": query}));
    let error = refused.error();
    assert_eq!(error.category(), Category::Unsupported);
    assert_eq!(error.code().as_str(), "google.precondition_not_met");
    assert_eq!(refused.partials.len(), 1);
    let shown = &refused.partials[0]["refusal"];
    assert_eq!(shown["code"], "google.precondition_not_met");
    assert!(
        shown["message"]["details"]
            .as_str()
            .unwrap()
            .starts_with("The query requires an index.")
    );
    assert_eq!(
        shown["index"],
        json!({"collection_id": "users", "scope": "collection", "fields": [
            {"field": "status", "mode": "ascending"},
            {"field": "n", "mode": "ascending"},
        ]})
    );
    // Nothing read: nothing counted.
    assert_eq!(rig.meter()["connections"], json!([]));

    let emulator = rig.emulator();
    rig.firestore
        .recorded(&run_query_at(EMULATOR, "(default)", ""), &refusal);
    let refused = rig.query(&json!({"connection": emulator, "query": query}));
    assert_eq!(refused.partials[0]["refusal"]["index"], Value::Null);
    assert!(refused.partials[0]["refusal"]["message"].is_object());
}

// ----- projection and collection groups ---------------------------------------------------------

/// FS-045, FS-046: a collection-group query below a document is sent to that document with its
/// projection and the field its order needs; each document is shown without that field and
/// marked partial, and the meter counts it under the group's collection ID (PRD-052).
#[test]
fn a_projected_collection_group_query_shows_partial_documents_without_the_fields_it_added() {
    covers!(C: "FS-045", "FS-046", "FS-140");
    let rig = rig();
    let id = rig.emulator();
    let at = run_query_at(EMULATOR, "(default)", "/users/alice");
    rig.firestore.answer(
        &at,
        200,
        &answer(&[
            found("users/alice/orders/o1", 1),
            found("users/alice/x/y/orders/o2", 2),
        ]),
    );
    let query = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
    "structuredQuery": {
        "select": {"fields": [{"fieldPath": "n"}]},
        "from": [{"collectionId": "users"}],
        "orderBy": [{"field": {"fieldPath": "m"}, "direction": "DESCENDING"}],
    }});
    let streamed = rig.query(&json!({
        "connection": id, "query": query,
        "place": {"collection_group": "orders", "parent": "users/alice"},
    }));
    assert_eq!(streamed.ok()["projected"], true);
    assert_eq!(
        streamed.paths(),
        ["users/alice/orders/o1", "users/alice/x/y/orders/o2"]
    );
    assert_eq!(streamed.partials[0]["partial"], true);
    assert_eq!(streamed.partials[0]["document"]["data"], json!({"n": 1}));
    let body = &rig.bodies(&at)[0]["structuredQuery"];
    assert_eq!(
        body["from"],
        json!([{"collectionId": "orders", "allDescendants": true}])
    );
    assert_eq!(
        body["select"],
        json!({"fields": [{"fieldPath": "n"}, {"fieldPath": "m"}]})
    );
    assert_eq!(
        paths_metered(&rig),
        json!([{"path": "orders", "other_paths": false, "collection_group": true,
                "figures": at_least(2)}])
    );
    // The cursor of the next page holds the hidden field it orders by.
    let next = streamed.ok()["next"].as_str();
    assert!(next.is_none_or(|next| next.contains("hidden 2")));
}

// ----- firestore.documents.aggregate --------------------------------------------------------------

/// FS-047, FS-142: up to five aggregations in one request, labelled by alias, function and field
/// and typed as the server gave them; the documents they cover are named; the meter counts the
/// request's estimate.
#[test]
fn aggregations_run_in_one_request_and_are_counted_as_an_estimate() {
    covers!(C: "FS-047", "FS-010");
    let rig = rig();
    let id = rig.real();
    let at = place("POST", GOOGLE, &format!("{ROOT}:runAggregationQuery"));
    rig.firestore.answer(
        &at,
        200,
        &format!(
            r#"[{{"result":{{"aggregateFields":{{"c":{{"integerValue":"2500"}},"field_1":{{"integerValue":"10"}},"field_2":{{"doubleValue":2.5}}}}}},"readTime":"{T}"}}]"#
        ),
    );
    let mut query = users_query(&json!({}));
    query["aggregations"] = json!([
        {"alias": "c", "count": {}},
        {"sum": {"field": {"fieldPath": "n"}}},
        {"avg": {"field": {"fieldPath": "m"}}},
    ]);
    let aggregated = rig.stream(
        "firestore.documents.aggregate",
        &json!({"connection": id, "query": query, "recordHistory": true}),
        Options::default(),
    );
    let output = aggregated.ok();
    assert_eq!(
        output["results"],
        json!([
            {"alias": "c", "function": "count", "field": null, "value": 2500},
            {"alias": "field_1", "function": "sum", "field": "n", "value": 10},
            {"alias": "field_2", "function": "avg", "field": "m", "value": 2.5},
        ])
    );
    assert_eq!(output["read_time"], T_SHOWN);
    assert_eq!(output["covers_documents_with"], json!(["n", "m"]));
    assert_eq!(output["estimated_reads"], 5);
    let body = &rig.bodies(&at)[0]["structuredAggregationQuery"];
    assert_eq!(body["aggregations"].as_array().unwrap().len(), 3);
    assert_eq!(
        body["structuredQuery"]["orderBy"],
        json!([{"field": {"fieldPath": "n"}, "direction": "ASCENDING"}])
    );
    assert_eq!(
        paths_metered(&rig),
        json!([{"path": "users", "other_paths": false, "collection_group": false,
                "figures": figures(0, 5)}])
    );
}

// ----- firestore.queries.run_many ---------------------------------------------------------------

/// FS-211: one query on several targets, each validated and run on its own with its first page:
/// a target that fails, here for a missing index or a connection that does not exist, says why in
/// its own line and the others are read; each target's reads are counted for its own connection.
#[test]
fn a_query_runs_on_several_targets_and_one_failing_does_not_stop_the_others() {
    covers!(C: "FS-211", "FS-140");
    let rig = rig();
    let real = rig.real();
    let emulator = rig.emulator();
    rig.firestore.answer(
        &run_query_at(GOOGLE, "(default)", ""),
        200,
        &answer(&users(0, 2)),
    );
    rig.firestore.recorded(
        &run_query_at(GOOGLE, "other", ""),
        &recorded::answer(FirestoreRequest::RunQuery, FirestoreAnswer::IndexMissing),
    );
    rig.firestore.answer(
        &run_query_at(EMULATOR, "(default)", ""),
        200,
        &answer(&[found("a/b/orders/o1", 7)]),
    );
    let ran = rig.stream(
        "firestore.queries.run_many",
        &json!({
            "query": users_query(&json!({})),
            "page_size": 10,
            "recordHistory": true,
            "targets": [
                {"connection": real},
                {"connection": real, "database": "other"},
                {"connection": "00000000-0000-4000-8000-000000000000"},
                {"connection": emulator, "collection_group": "orders"},
            ],
        }),
        Options::default(),
    );
    let output = ran.ok();
    assert_eq!(output["read"], 2);
    assert_eq!(output["failed"], 2);
    assert_eq!(output["not_read"], 0);
    assert_eq!(output["documents"], 3);
    let targets = output["targets"].as_array().unwrap();
    assert_eq!(targets[0]["page"]["received"], 2);
    assert_eq!(targets[0]["path"], "users");
    assert_eq!(targets[1]["error"]["code"], "google.precondition_not_met");
    assert_eq!(targets[1]["error"]["index"]["collection_id"], "users");
    assert_eq!(targets[1]["database"], "other");
    assert_eq!(targets[2]["error"]["category"], "not_found");
    assert_eq!(targets[3]["path"], "orders");
    assert_eq!(targets[3]["collection_group"], true);
    assert_eq!(targets[3]["page"]["received"], 1);
    let delivered: Vec<(u64, String)> = ran
        .partials
        .iter()
        .map(|partial| {
            (
                partial["target"].as_u64().unwrap(),
                partial["document"]["path"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        delivered,
        [
            (0, "users/u00".to_owned()),
            (0, "users/u01".to_owned()),
            (3, "a/b/orders/o1".to_owned()),
        ]
    );
    let meter = rig.meter();
    let connections = meter["connections"].as_array().unwrap();
    assert_eq!(connections.len(), 2);
    for connection in connections {
        let reads = connection["figures"]["exact"]["reads"].as_u64().unwrap();
        if connection["connection"] == real.as_str() {
            assert_eq!(reads, 2);
        } else {
            assert_eq!(connection["connection"], emulator.as_str());
            assert_eq!(reads, 1);
        }
    }
}

/// A target that names both a collection and a group, or a document to read below without the
/// group to read, is refused by its rule, and an aggregation is not run as a query (FS-047,
/// ARC-050).
#[test]
fn a_place_of_two_kinds_and_an_aggregation_run_as_a_query_are_refused() {
    covers!("FS-047", "ARC-050");
    let rig = rig();
    let id = rig.real();
    let run = |query: &Value, place: Value| {
        rig.run(
            "firestore.documents.query",
            &json!({"connection": id, "query": query, "place": place}),
        )
        .unwrap_err()
    };
    let users = users_query(&json!({}));
    let below = json!({"parent": "users/alice"});
    let mut both = below.clone();
    both["collection"] = json!("users");
    for (place, wrong) in [
        (
            json!({"collection": "users", "collection_group": "orders"}),
            text!("collection_and_group"),
        ),
        (below, text!("parent_without_group")),
        (both, text!("parent_without_group")),
    ] {
        let refused = run(&users, place);
        assert_eq!(refused.code().as_str(), "firestore.targets_invalid");
        assert_eq!(refused.fact("rule"), Some(wrong.into()));
    }
    let mut counted = users;
    counted["aggregations"] = json!([{"alias": "c", "count": {}}]);
    let refused = run(&counted, json!({}));
    assert_eq!(
        refused.fact("rule"),
        Some(text!("aggregation_query").into())
    );
    assert!(rig.firestore.data_sent().is_empty());
}

/// FS-211: no target, or more than twenty, is refused before anything is sent.
#[test]
fn a_run_takes_one_to_twenty_targets() {
    covers!(C: "FS-211");
    let rig = rig();
    let id = rig.real();
    for count in [0, 21] {
        let targets: Vec<Value> = (0..count).map(|_| json!({"connection": id})).collect();
        let refused = rig.stream(
            "firestore.queries.run_many",
            &json!({"query": users_query(&json!({})), "targets": targets}),
            Options::default(),
        );
        assert_eq!(
            refused.error().code().as_str(),
            "firestore.targets_invalid",
            "{count}"
        );
    }
    assert!(rig.firestore.data_sent().is_empty());
}
