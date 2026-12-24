//! The saved queries, the query history and the format of a query file, on the rig of the query
//! commands (FS-055 to FS-057, FS-208, FS-210, FS-212, FS-214, FS-303).

use std::collections::BTreeSet;
use std::time::Duration;

use firecraft_model::firestore::query::read_query;
use firecraft_model::text;
use firecraft_ports::KvStore as _;
use firecraft_ports::fakes::FakeKvStore;
use firecraft_store::Family;
use firecraft_store::queries::{QueryHistory, QueryScope, QueryTarget, SavedQueries, SavedQuery};
use firecraft_store::retention::Place;

use super::super::query_schema::{FILE_SCHEMA_PATH, file_schema};
use super::queries::{answer, found, run_query_at, users_query};
use super::*;
use crate::Options;
use crate::commands::firestore_queries as queries;
use crate::commands::query_history;
use crate::commands::saved_queries as saved;
use crate::recorded::Recorded;

const SECRET: &str = "s3cret-value";
const GONE: &str = "99999999-9999-4999-8999-999999999999";

impl Rig {
    fn confirmed(&self, id: &str, params: &Value, confirm: &str) -> Result<Value, Error> {
        let mut invocation =
            self.invoker()
                .invoke_with(id, params, Options::default().confirmed(confirm));
        self.spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    }

    fn refused(&self, id: &str, params: &Value) -> Error {
        self.run(id, params).unwrap_err()
    }

    /// Saves `query` and gives its ID.
    pub(super) fn save(&self, name: &str, folder: &str, scope: &Value, query: &Value) -> String {
        let saved = self.ok(
            "firestore.queries.save",
            &json!({"name": name, "folder": folder, "scope": scope, "query": query}),
        );
        saved["id"].as_str().unwrap().to_owned()
    }

    fn listed(&self, params: &Value) -> Vec<String> {
        names(&self.ok("firestore.queries.list", params))
    }

    fn history(&self, params: &Value) -> Value {
        self.ok("firestore.history.list", params)
    }

    /// Records a run of a query of `users` whose limit is `limit`.
    fn ran(&self, connection: &str, database: &str, limit: u32) {
        self.firestore
            .answer(&run_query_at(GOOGLE, database, ""), 200, &answer(&[]));
        self.ok(
            "firestore.documents.query",
            &json!({
                "connection": connection, "database": database,
                "query": users_query(&json!({"limit": limit})), "recordHistory": true,
            }),
        );
    }

    fn stored(&self, family: &str) -> usize {
        let summary = self.ok("data.summary", &json!({}));
        summary["families"]
            .as_array()
            .unwrap()
            .iter()
            .find(|found| found["family"] == family)
            .map_or(0, |found| {
                usize::try_from(found["records"].as_u64().unwrap()).unwrap()
            })
    }
}

fn names(listed: &Value) -> Vec<String> {
    listed["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|query| query["name"].as_str().unwrap().to_owned())
        .collect()
}

fn numbers(listed: &Value) -> Vec<u64> {
    listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["entry"].as_u64().unwrap())
        .collect()
}

fn rule(error: &Error) -> Option<firecraft_model::FactValue> {
    error.fact("rule")
}

/// The orders of one user, above a value asked for, with a status that is a value.
fn orders_of_a_user() -> Value {
    json!({
        "firecraft": "query", "formatVersion": 1, "parent": "users/{uid}",
        "structuredQuery": {
            "from": [{"collectionId": "orders"}],
            "where": {"compositeFilter": {"op": "AND", "filters": [
                {"fieldFilter": {"field": {"fieldPath": "total"}, "op": "GREATER_THAN",
                                 "value": {"$parameter": "least"}}},
                {"fieldFilter": {"field": {"fieldPath": "status"}, "op": "EQUAL",
                                 "value": {"stringValue": SECRET}}},
            ]}},
        },
        "parameters": [{"name": "least", "type": "integerValue"}],
    })
}

fn answers(least: &str) -> Value {
    json!({
        "values": {"least": {"integerValue": least}},
        "wildcards": {"uid": "alice"},
    })
}

// ----- the history -----------------------------------------------------------------------------

/// A run is recorded with its connection, database and time, the query as it was asked and the
/// values given, and no result; the same run again updates that entry; a page after the first
/// and a call that does not say it is a run are not recorded (FS-055, FS-057, FS-208).
#[test]
fn a_run_is_recorded_as_it_was_asked_with_the_values_given() {
    covers!("FS-055", "FS-057", "FS-208");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "/users/alice");
    rig.firestore
        .answer(&at, 200, &answer(&[found("users/alice/orders/o1", 7)]));
    let mut params = json!({"connection": id, "query": orders_of_a_user(), "answers": answers("9007199254740993")});
    rig.ok("firestore.documents.query", &params);
    assert_eq!(rig.history(&json!({}))["total"], 0, "not said to be a run");
    params["recordHistory"] = json!(true);
    rig.ok("firestore.documents.query", &params);
    let listed = rig.history(&json!({}));
    assert_eq!(numbers(&listed), [1]);
    let entry = &listed["entries"][0];
    assert_eq!(entry["connection"], id);
    assert_eq!(entry["connection_saved"], true);
    assert_eq!(entry["database"], "(default)");
    assert_eq!(entry["query"]["target"]["path"], "users/{uid}/orders");
    assert_eq!(entry["query"]["wildcards"], json!(["uid"]));
    assert_eq!(entry["query"]["needs_answers"], true);
    let got = rig.ok("firestore.history.get", &json!({"entry": 1}));
    let text = got["text"].as_str().unwrap();
    assert_eq!(
        read_query(text.as_bytes()).unwrap(),
        read_query(orders_of_a_user().to_string().as_bytes()).unwrap(),
        "the parameter and the wildcard are still in it"
    );
    assert_eq!(
        got["answers"],
        json!({
            "values": {"least": r#"{"integerValue":"9007199254740993"}"#},
            "wildcards": {"uid": "alice"},
        })
    );
    assert!(!got.to_string().contains("hidden 7"), "no result");

    // Run again from what the entry gives: the same run, whose time moves.
    rig.clock.advance(Duration::from_secs(60));
    let again = json!({
        "connection": id, "query": got["text"], "answers": got["answers"], "recordHistory": true,
    });
    rig.ok("firestore.documents.query", &again);
    let after = rig.history(&json!({}));
    assert_eq!(numbers(&after), [1]);
    assert!(after["entries"][0]["time"].as_str() > entry["time"].as_str());

    // Another value is another run.
    params["answers"] = answers("10");
    rig.ok("firestore.documents.query", &params);
    assert_eq!(numbers(&rig.history(&json!({}))), [2, 1]);
    assert!(!rig.logged().contains(SECRET));
}

/// A run says itself which entry of the history it became, whatever became of its answer and of
/// its handle; what is no run, was refused before it ran or has no saved entry says so (FS-055,
/// UX-024).
#[test]
fn a_run_says_which_entry_of_the_history_it_became() {
    covers!("FS-055", "UX-024");
    let source = new_source();
    let rig = rig_with(&source);
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "/users/alice");
    rig.firestore.answer(&at, 200, &answer(&[]));
    let begin = |params: &Value| rig.invoker().invoke("firestore.documents.query", params);
    let said = |params: &Value| {
        let invocation = begin(params);
        rig.spawner.run_until_stalled();
        assert!(invocation.is_ended());
        invocation.history().now()
    };
    let asked = |least: &str, record: bool| {
        json!({"connection": id, "query": orders_of_a_user(), "answers": answers(least),
               "recordHistory": record})
    };
    assert_eq!(said(&asked("3", true)), Recorded::As(1));
    assert_eq!(said(&asked("4", true)), Recorded::As(2), "other values");
    assert_eq!(said(&asked("4", true)), Recorded::As(2), "the same again");
    assert_eq!(said(&asked("3", true)), Recorded::As(3), "after another");
    assert_eq!(said(&asked("5", false)), Recorded::NotRun);
    let mut unread = asked("5", true);
    unread["answers"] = json!({});
    assert_eq!(said(&unread), Recorded::NotRun, "it was refused");
    // It ran, though Google refused it.
    rig.firestore.answer(&at, 400, "{}");
    assert_eq!(said(&asked("6", true)), Recorded::As(4));
    // Nothing is said before, and what is said outlives the handle.
    let invocation = begin(&asked("7", true));
    let record = invocation.history();
    assert_eq!(record.now(), Recorded::NotYet);
    rig.spawner.run_until_stalled();
    drop(invocation);
    assert_eq!(record.now(), Recorded::As(5));
    assert_eq!(format!("{record:?}"), "RunRecord(As(5))");

    // It ran, and no entry of the store holds it.
    source.kv.faults().fail_next(
        FakeKvStore::WRITE,
        Error::new(Category::Internal, error_code!("test.write_failed")),
    );
    assert_eq!(said(&asked("8", true)), Recorded::NotKept);
    rig.engine.set_place(Place::BelowRoot);
    assert_eq!(said(&asked("9", true)), Recorded::NotKept, "of the session");
}

/// The pages after the first are part of the run that read the first (FS-055).
#[test]
fn a_page_after_the_first_is_not_a_run() {
    covers!("FS-055");
    let rig = rig();
    let id = rig.real();
    let ten: Vec<String> = (0..10).map(|n| found(&format!("users/u{n}"), n)).collect();
    rig.firestore
        .answer(&run_query_at(GOOGLE, "(default)", ""), 200, &answer(&ten));
    let mut params = json!({
        "connection": id, "query": users_query(&json!({})), "page_size": 10, "recordHistory": true,
    });
    let first = rig.ok("firestore.documents.query", &params);
    rig.confirmed("firestore.history.delete", &json!({"entry": 1}), "1")
        .unwrap();
    params["loaded"] = first["loaded"].clone();
    params["after"] = first["next"].clone();
    params["read_time"] = first["first_read_time"].clone();
    rig.ok("firestore.documents.query", &params);
    assert_eq!(rig.history(&json!({}))["total"], 0);
}

/// UX-024: a run on several targets says the entry of the first target that ran, which holds the
/// query and the answers of all of them. One that was refused before has none.
#[test]
fn a_run_on_several_targets_says_the_entry_of_the_first_that_ran() {
    covers!("UX-024", "FS-055");
    let rig = rig();
    let real = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    rig.firestore.answer(&at, 200, &answer(&[]));
    let gone = json!({"connection": "00000000-0000-4000-8000-000000000000"});
    let said = |targets: Value| {
        let params = json!({
            "query": users_query(&json!({})), "recordHistory": true, "targets": targets,
        });
        let running = rig.invoker().invoke("firestore.queries.run_many", &params);
        rig.spawner.run_until_stalled();
        running.history().now()
    };
    let there = |path: &str| json!({"connection": real, "collection": path});
    let targets = json!([gone, there("users"), there("people")]);
    assert_eq!(said(targets), Recorded::As(1));
    let entry = rig.ok("firestore.history.get", &json!({"entry": 1}));
    assert_eq!(entry["run"]["query"]["target"]["path"], "users");
    assert_eq!(said(json!([gone])), Recorded::NotRun);
}

/// A run on several targets is one entry for each target's connection and database, with the
/// query as it was moved there; an aggregation is a run too (FS-055).
#[test]
fn a_run_on_several_targets_is_recorded_for_each() {
    covers!("FS-055");
    let rig = rig();
    let (real, emulator) = (rig.real(), rig.emulator());
    rig.firestore
        .answer(&run_query_at(GOOGLE, "(default)", ""), 200, &answer(&[]));
    rig.firestore
        .answer(&run_query_at(EMULATOR, "other", ""), 200, &answer(&[]));
    rig.ok(
        "firestore.queries.run_many",
        &json!({
            "query": users_query(&json!({})), "recordHistory": true,
            "targets": [
                {"connection": real},
                {"connection": emulator, "database": "other", "collection": "people"},
            ],
        }),
    );
    let first = rig.history(&json!({"connection": real}));
    assert_eq!(first["entries"][0]["query"]["target"]["path"], "users");
    let second = rig.history(&json!({"connection": emulator, "database": "other"}));
    assert_eq!(second["entries"][0]["query"]["target"]["path"], "people");
    assert_eq!(rig.history(&json!({}))["total"], 2);

    rig.firestore.answer(
        &place("POST", GOOGLE, &format!("{ROOT}:runAggregationQuery")),
        403,
        "{}",
    );
    let mut counted = users_query(&json!({}));
    counted["aggregations"] = json!([{"alias": "c", "count": {}}]);
    rig.run(
        "firestore.documents.aggregate",
        &json!({"connection": real, "query": counted, "recordHistory": true}),
    )
    .unwrap_err();
    let newest = &rig.history(&json!({"connection": real}))["entries"][0];
    assert_eq!(
        newest["query"]["aggregation"], true,
        "a run that fails is a run"
    );
}

/// A run that cannot be recorded is logged without the query, and the query answers all the same
/// (FS-055).
#[test]
fn a_run_that_cannot_be_recorded_fails_nothing() {
    covers!("FS-055");
    let source = new_source();
    let rig = rig_with(&source);
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "/users/alice");
    rig.firestore.answer(&at, 200, &answer(&[]));
    source.kv.faults().fail_next(
        FakeKvStore::WRITE,
        Error::new(Category::Internal, error_code!("test.write_failed")),
    );
    let output = rig.ok(
        "firestore.documents.query",
        &json!({
            "connection": id, "query": orders_of_a_user(), "answers": answers("3"),
            "recordHistory": true,
        }),
    );
    assert_eq!(output["received"], 0);
    assert_eq!(rig.history(&json!({}))["total"], 0);
    let logged = rig.logged();
    assert!(logged.contains("query run not recorded"), "{logged}");
    assert!(!logged.contains(SECRET) && !logged.contains("alice"));
}

/// The history is listed newest first and page by page, by connection, database and search; one
/// entry is deleted, a connection's or all of it cleared, each once confirmed, and no number is
/// given twice (FS-055, SEC-124, LOC-072).
#[test]
fn the_history_is_paged_searched_and_cleared() {
    covers!("FS-055", "SEC-124", "LOC-072");
    let rig = rig();
    let (one, two) = (rig.real(), rig.real());
    for limit in 1..=3 {
        rig.ran(&one, "(default)", limit);
    }
    rig.ran(&two, "other", 4);
    let first = rig.history(&json!({"limit": 3}));
    assert_eq!(numbers(&first), [4, 3, 2]);
    assert_eq!(first["next"], 2);
    let last = rig.history(&json!({"limit": 3, "before": first["next"]}));
    assert_eq!((numbers(&last), &last["next"]), (vec![1], &Value::Null));
    assert_eq!(numbers(&rig.history(&json!({"connection": two}))), [4]);
    assert_eq!(numbers(&rig.history(&json!({"search": " OTHER "}))), [4]);
    assert_eq!(rig.history(&json!({"search": "nothing"}))["total"], 0);
    for (params, wrong) in [
        (json!({"limit": 0}), text!("limit")),
        (json!({"limit": 201}), text!("limit")),
        (json!({"search": "x".repeat(257)}), text!("search")),
        (
            json!({"database": "other"}),
            text!("database_without_connection"),
        ),
    ] {
        let refused = rig.refused("firestore.history.list", &params);
        assert_eq!(refused.code(), saved::LIST_INVALID);
        assert_eq!(rule(&refused), Some(wrong.into()));
    }

    let one_entry = json!({"entry": 2});
    let refused = rig.refused("firestore.history.delete", &one_entry);
    assert_eq!(
        refused.fact("confirm_with").unwrap().to_string(),
        "[history_entry]"
    );
    rig.confirmed("firestore.history.delete", &one_entry, "3")
        .unwrap_err();
    rig.confirmed("firestore.history.delete", &one_entry, "2")
        .unwrap();
    let gone = rig.refused("firestore.history.get", &one_entry);
    assert_eq!(gone.code(), query_history::NOT_FOUND);

    let of_one = json!({"connection": one});
    let refused = rig.refused("firestore.history.clear", &of_one);
    assert_eq!(refused.fact("entries"), Some(2_u64.into()));
    let name = rig.ok("connections.list", &json!({}))["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|shown| shown["id"] == one.as_str())
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let cleared = rig
        .confirmed("firestore.history.clear", &of_one, &name)
        .unwrap();
    assert_eq!(cleared["removed"], 2);
    assert_eq!(numbers(&rig.history(&json!({}))), [4]);
    rig.refused("firestore.history.clear", &json!({}));
    rig.confirmed("firestore.history.clear", &json!({}), "query_history")
        .unwrap();
    assert_eq!(rig.history(&json!({}))["total"], 0);
    rig.ran(&one, "(default)", 1);
    assert_eq!(numbers(&rig.history(&json!({}))), [5]);
}

/// An entry of the history is saved as a query on its connection and database, without the values given when
/// it ran, and stays when the history goes (FS-055, FS-056).
#[test]
fn an_entry_of_the_history_becomes_a_saved_query() {
    covers!("FS-055", "FS-056");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "/users/alice");
    rig.firestore.answer(&at, 200, &answer(&[]));
    rig.ok(
        "firestore.documents.query",
        &json!({
            "connection": id, "query": orders_of_a_user(), "answers": answers("3"),
            "recordHistory": true,
        }),
    );
    let unknown = rig.refused(
        "firestore.queries.save",
        &json!({"name": "Orders", "history": 9}),
    );
    assert_eq!(unknown.code(), query_history::NOT_FOUND);
    let kept = rig.ok(
        "firestore.queries.save",
        &json!({"name": "Orders", "history": 1}),
    );
    rig.confirmed("firestore.history.clear", &json!({}), "query_history")
        .unwrap();
    let got = rig.ok("firestore.queries.get", &json!({"id": kept["id"]}));
    assert_eq!(got["saved"]["scope"]["databases"][0]["connection"], id);
    assert_eq!(got["saved"]["query"]["parameters"][0]["name"], "least");
    assert!(!got.to_string().contains("alice"));
}

// ----- the saved queries -----------------------------------------------------------------------

/// A query is saved under a name unique in its scope; what is saved is renamed, moved, given
/// another scope or query, duplicated and deleted, and another run of the program finds it
/// (FS-056, SEC-124).
#[test]
fn a_query_is_saved_changed_duplicated_and_deleted() {
    covers!("FS-056", "SEC-124");
    let source = new_source();
    let rig = rig_with(&source);
    let id = rig.real();
    let here = json!({"connection": id});
    let users = users_query(&json!({}));
    let first = rig.save("  Active  ", " Reports / Daily ", &here, &users);
    let again = json!({"name": "Active", "scope": here, "query": orders_of_a_user()});
    assert_eq!(
        rig.refused("firestore.queries.save", &again).code(),
        saved::NAME_EXISTS
    );
    // The same name in another scope is another query.
    let everywhere = rig.save("Active", "", &json!("all"), &users);
    let mut replacing = again.clone();
    replacing["replace"] = json!(true);
    let replaced = rig.ok("firestore.queries.save", &replacing);
    assert_eq!(replaced["replaced"], true);
    assert_eq!(replaced["id"], first);
    assert_eq!(replaced["folder"], "Reports/Daily");

    let changed = rig.ok(
        "firestore.queries.save",
        &json!({"id": first, "name": "Orders", "folder": ""}),
    );
    assert_eq!(changed["name"], "Orders");
    let copy = rig.ok(
        "firestore.queries.duplicate",
        &json!({"id": first, "name": "Orders 2"}),
    );
    assert_ne!(copy["id"], first);
    let taken = rig.refused(
        "firestore.queries.save",
        &json!({"id": copy["id"], "name": "Orders"}),
    );
    assert_eq!(taken.code(), saved::NAME_EXISTS);
    let taken = rig.refused(
        "firestore.queries.duplicate",
        &json!({"id": first, "name": "Orders"}),
    );
    assert_eq!(taken.code(), saved::NAME_EXISTS);
    // A new scope in which the name is taken.
    rig.ok(
        "firestore.queries.save",
        &json!({"id": everywhere, "name": "Orders"}),
    );
    let taken = rig.refused(
        "firestore.queries.save",
        &json!({"id": everywhere, "scope": here}),
    );
    assert_eq!(taken.code(), saved::NAME_EXISTS);

    drop(rig);
    let rig = rig_with(&source);
    let got = rig.ok("firestore.queries.get", &json!({"id": first}));
    assert_eq!(got["saved"]["name"], "Orders");
    assert_eq!(
        got["saved"]["query"]["target"]["path"],
        "users/{uid}/orders"
    );
    let one = json!({"id": first});
    let refused = rig.refused("firestore.queries.delete", &one);
    assert_eq!(
        refused.fact("confirm_with").unwrap().to_string(),
        "[query_name]"
    );
    rig.confirmed("firestore.queries.delete", &one, "orders")
        .unwrap_err();
    rig.confirmed("firestore.queries.delete", &one, "Orders")
        .unwrap();
    assert_eq!(rig.listed(&json!({})), ["Orders", "Orders 2"]);
    assert_eq!(
        rig.refused("firestore.queries.get", &one).code(),
        saved::NOT_FOUND
    );
}

/// What does not make a saved query is refused by its rule, and nothing is saved (FS-056,
/// FS-212).
#[test]
fn a_save_that_cannot_be_one_is_refused_by_its_rule() {
    covers!("FS-056", "FS-212");
    let rig = rig();
    let id = rig.real();
    let query = users_query(&json!({}));
    let save = |params: Value| rig.refused("firestore.queries.save", &params);
    for (params, code, wrong) in [
        (
            json!({"name": "a", "scope": "all"}),
            saved::SAVE_INVALID,
            Some(text!("query_missing")),
        ),
        (
            json!({"scope": "all", "query": query}),
            saved::SAVE_INVALID,
            Some(text!("name_missing")),
        ),
        (
            json!({"name": "a", "query": query}),
            saved::SAVE_INVALID,
            Some(text!("scope_missing")),
        ),
        (
            json!({"name": "a", "scope": "all", "query": query, "history": 1}),
            saved::SAVE_INVALID,
            Some(text!("query_and_history")),
        ),
        (
            json!({"name": "a", "scope": {"databases": []}, "query": query}),
            saved::SAVE_INVALID,
            Some(text!("scope_count")),
        ),
        (
            json!({"name": "a", "query": query,
                   "scope": {"databases": [{"connection": id, "database": "Not An ID"}]}}),
            saved::SAVE_INVALID,
            Some(text!("scope_database")),
        ),
        (
            json!({"name": " ", "scope": "all", "query": query}),
            saved::NAME_INVALID,
            None,
        ),
        (
            json!({"name": "x".repeat(121), "scope": "all", "query": query}),
            saved::NAME_INVALID,
            None,
        ),
        (
            json!({"name": "a", "folder": "a//b", "scope": "all", "query": query}),
            saved::FOLDER_INVALID,
            Some(text!("empty_name")),
        ),
        (
            json!({"name": "a", "folder": "a/b/c/d/e/f/g/h/i", "scope": "all", "query": query}),
            saved::FOLDER_INVALID,
            Some(text!("too_deep")),
        ),
    ] {
        let refused = save(params);
        assert_eq!(refused.code(), code);
        assert_eq!(rule(&refused), wrong.map(Into::into));
    }
    let unknown = save(json!({"name": "a", "scope": {"connection": GONE}, "query": query}));
    assert_eq!(unknown.code(), crate::connections::view::UNKNOWN);
    assert_eq!(rig.listed(&json!({})), Vec::<String>::new());
}

/// A folder is moved into another or out of every one with all it holds, and deleted with it once
/// confirmed; a folder beside it whose name begins the same is left alone (FS-056, SEC-124).
#[test]
fn a_folder_is_moved_and_deleted_with_what_it_holds() {
    covers!("FS-056", "SEC-124");
    let rig = rig();
    let query = users_query(&json!({}));
    let all = json!("all");
    rig.save("a", "Reports", &all, &query);
    rig.save("b", "Reports/Daily", &all, &query);
    rig.save("c", "Reports 2", &all, &query);
    let into_itself = rig.refused(
        "firestore.query_folders.move",
        &json!({"folder": "Reports", "to": "Reports/Daily"}),
    );
    assert_eq!(into_itself.code(), saved::FOLDER_INVALID);
    let moved = rig.ok(
        "firestore.query_folders.move",
        &json!({"folder": "Reports", "to": "Old/Reports"}),
    );
    assert_eq!(moved["moved"], 2);
    let folders = rig.ok("firestore.queries.list", &json!({}))["folders"].clone();
    assert_eq!(
        folders,
        json!([
            {"folder": "Old/Reports", "queries": 1},
            {"folder": "Old/Reports/Daily", "queries": 1},
            {"folder": "Reports 2", "queries": 1},
        ])
    );
    assert_eq!(rig.listed(&json!({"folder": "Old"})), ["a", "b"]);
    rig.ok(
        "firestore.query_folders.move",
        &json!({"folder": "Old/Reports", "to": ""}),
    );
    assert_eq!(rig.listed(&json!({"folder": "Daily"})), ["b"]);
    let unknown = rig.refused(
        "firestore.query_folders.move",
        &json!({"folder": "Old", "to": "New"}),
    );
    assert_eq!(unknown.code(), saved::FOLDER_NOT_FOUND);

    rig.save("d", "Reports 2/Deep", &all, &query);
    let folder = json!({"folder": "Reports 2"});
    let refused = rig.refused("firestore.query_folders.delete", &folder);
    assert_eq!(refused.fact("queries"), Some(2_u64.into()));
    rig.confirmed("firestore.query_folders.delete", &folder, "Reports 2")
        .unwrap();
    assert_eq!(rig.listed(&json!({})), ["a", "b"]);
}

/// The listing is paged within its bounds, by connection, database and search, a value of the
/// query included, and says what each query asks for (FS-056, FS-057).
#[test]
fn saved_queries_are_paged_and_searched() {
    covers!("FS-056", "FS-057");
    let rig = rig();
    let (one, two) = (rig.real(), rig.real());
    let users = users_query(&json!({}));
    rig.save("one", "", &json!({"connection": one}), &users);
    rig.save("two", "", &json!({"connection": two}), &orders_of_a_user());
    rig.save(
        "set",
        "",
        &json!({"databases": [{"connection": one, "database": "other"}]}),
        &users,
    );
    rig.save("all", "", &json!("all"), &users);
    let first = rig.ok("firestore.queries.list", &json!({"limit": 3}));
    assert_eq!(names(&first), ["all", "one", "set"]);
    assert_eq!((&first["next"], &first["total"]), (&json!(3), &json!(4)));
    let last = rig.ok(
        "firestore.queries.list",
        &json!({"limit": 3, "offset": first["next"]}),
    );
    assert_eq!(
        (names(&last), &last["next"]),
        (vec!["two".to_owned()], &Value::Null)
    );
    assert_eq!(
        last["queries"][0]["query"]["parameters"],
        json!([{"name": "least", "type": "integerValue", "when_empty": "error"}])
    );
    assert_eq!(
        rig.listed(&json!({"connection": one})),
        ["all", "one", "set"]
    );
    assert_eq!(
        rig.listed(&json!({"connection": one, "database": "(default)"})),
        ["all", "one"]
    );
    assert_eq!(rig.listed(&json!({"search": "S3CRET"})), ["two"]);
    assert_eq!(
        rig.listed(&json!({"search": "stringValue"})),
        Vec::<String>::new()
    );
}

/// A page ends before the item that would take it above its bytes, and always holds one item.
#[test]
fn a_page_is_bounded_by_its_bytes_too() {
    covers!("FS-056");
    let half = "x".repeat(saved::MAX_PAGE_BYTES / 2);
    let (page, more) = saved::page_of([&half, &half, &half].into_iter(), 10);
    assert_eq!((page.len(), more), (1, true));
    let whole = "x".repeat(saved::MAX_PAGE_BYTES * 2);
    let (page, more) = saved::page_of([&whole].into_iter(), 10);
    assert_eq!((page.len(), more), (1, false));
}

/// A saved query runs where its scope says and nowhere else, asks for its values, passes over a
/// database whose connection is gone or another project's, and records its run (FS-056, FS-057,
/// FS-212, FS-055).
#[test]
fn a_saved_query_runs_within_its_scope() {
    covers!("FS-055", "FS-056", "FS-057", "FS-212");
    let rig = rig();
    let (one, two) = (rig.real(), rig.emulator());
    rig.firestore.answer(
        &run_query_at(GOOGLE, "(default)", "/users/alice"),
        200,
        &answer(&[found("users/alice/orders/o1", 7)]),
    );
    let asks = rig.save("asks", "", &json!({"connection": one}), &orders_of_a_user());
    let refused = rig.refused("firestore.queries.run", &json!({"id": asks}));
    assert_eq!(refused.code().as_str(), "firestore.query_invalid");
    let ran = rig.ok(
        "firestore.queries.run",
        &json!({"id": asks, "answers": answers("3"), "recordHistory": true}),
    );
    assert_eq!(ran["page"]["received"], 1);
    assert_eq!(ran["connection"], one);
    assert_eq!(rig.history(&json!({"connection": one}))["total"], 1);
    let outside = rig.refused(
        "firestore.queries.run",
        &json!({"id": asks, "connection": two, "answers": answers("3")}),
    );
    assert_eq!(outside.code(), saved::OUT_OF_SCOPE);
    assert_eq!(outside.fact("scope"), Some(text!("connection").into()));

    let users = users_query(&json!({}));
    let everywhere = rig.save("everywhere", "", &json!("all"), &users);
    let refused = rig.refused("firestore.queries.run", &json!({"id": everywhere}));
    assert_eq!(refused.code(), saved::TARGET_MISSING);

    for (host, database) in [(GOOGLE, "(default)"), (EMULATOR, "other")] {
        rig.firestore
            .answer(&run_query_at(host, database, ""), 200, &answer(&[]));
    }
    let set = rig.save(
        "set",
        "",
        &json!({"databases": [
            {"connection": one, "database": "(default)"},
            {"connection": two, "database": "other"},
        ]}),
        &users,
    );
    let ran = rig.ok("firestore.queries.run", &json!({"id": set}));
    assert_eq!(ran["targets"]["read"], 2);
    let outside = rig.refused(
        "firestore.queries.run",
        &json!({"id": set, "connection": one, "database": "other"}),
    );
    assert_eq!(outside.fact("scope"), Some(text!("databases").into()));

    // The emulator's connection becomes another project's, then goes.
    rig.set_project(&two, "demo-another");
    rig.firestore.forget_sent();
    let ran = rig.ok("firestore.queries.run", &json!({"id": set}));
    assert_eq!(ran["connection"], one);
    assert_eq!(ran["page"]["received"], 0);
    assert_eq!(ran["skipped"][0]["unresolved"], "project_changed");
    let refused = rig.refused(
        "firestore.queries.run",
        &json!({"id": set, "connection": two}),
    );
    assert_eq!(rule(&refused), Some(text!("project_changed").into()));
    assert!(
        rig.firestore
            .data_sent()
            .iter()
            .all(|sent| sent.place.contains(GOOGLE))
    );
}

impl Rig {
    /// Makes the held `connection` one of `project`.
    fn set_project(&self, connection: &str, project: &str) {
        let local = self.engine.local();
        block_on(async {
            let mut slot = local.hold(StoreNeed::Open).await.unwrap();
            let (_, _, book) = slot.connections().unwrap();
            let id = RecordId::parse(connection).unwrap();
            let held = book.entries.get_mut(&id).unwrap();
            held.record.project_id = project.to_owned();
        });
    }

    fn remove(&self, connection: &str) {
        let name = self.ok("connections.list", &json!({}))["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|shown| shown["id"] == connection)
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        self.confirmed(
            "connections.remove",
            &json!({"connection": connection}),
            &name,
        )
        .unwrap();
    }
}

/// A saved aggregation runs as one, and has no pages (FS-056).
#[test]
fn a_saved_aggregation_runs_as_an_aggregation() {
    covers!("FS-056");
    let rig = rig();
    let id = rig.real();
    rig.firestore.answer(
        &place("POST", GOOGLE, &format!("{ROOT}:runAggregationQuery")),
        200,
        r#"[{"result":{"aggregateFields":{"c":{"integerValue":"5"}}},"readTime":"2025-12-19T00:00:01Z"}]"#,
    );
    let mut query = users_query(&json!({}));
    query["aggregations"] = json!([{"alias": "c", "count": {}}]);
    let count = rig.save("count", "", &json!({"connection": id}), &query);
    let ran = rig.ok("firestore.queries.run", &json!({"id": count}));
    assert_eq!(ran["aggregate"]["results"][0]["value"], 5);
    let refused = rig.refused(
        "firestore.queries.run",
        &json!({"id": count, "loaded": 10, "after": "{}"}),
    );
    assert_eq!(rule(&refused), Some(text!("aggregation").into()));
}

/// A large read of a saved query is confirmed as any other (FS-056).
#[test]
fn a_large_run_of_a_saved_query_is_confirmed() {
    covers!("FS-056");
    let rig = rig();
    let id = rig.real();
    rig.ok(
        "settings.set",
        &json!({"key": "safety.large_read_items", "value": 15}),
    );
    let users = rig.save(
        "u",
        "",
        &json!({"connection": id}),
        &users_query(&json!({})),
    );
    let refused = rig.refused(
        "firestore.queries.run",
        &json!({"id": users, "page_size": 20}),
    );
    assert_eq!(refused.fact("confirm").unwrap().to_string(), "[15]");
    assert!(rig.firestore.data_sent().is_empty());
}

/// A removed connection takes its history with it; its saved queries stay and say that they are
/// unresolved (CON-136, FS-212).
#[test]
fn a_removed_connection_takes_its_history_and_leaves_its_saved_queries() {
    covers!("CON-136", "FS-212");
    let rig = rig();
    let (gone, kept) = (rig.real(), rig.real());
    rig.ran(&gone, "(default)", 1);
    rig.ran(&kept, "(default)", 1);
    let query = users_query(&json!({}));
    let mine = rig.save("mine", "", &json!({"connection": gone}), &query);
    rig.save(
        "set",
        "",
        &json!({"databases": [{"connection": gone, "database": "(default)"}]}),
        &query,
    );
    rig.remove(&gone);
    assert_eq!(numbers(&rig.history(&json!({}))), [2]);
    let listed = rig.ok("firestore.queries.list", &json!({}));
    assert_eq!(names(&listed), ["mine", "set"]);
    let scope = &listed["queries"][0]["scope"];
    assert_eq!(scope["connection"]["unresolved"], "connection_unknown");
    let entry = &listed["queries"][1]["scope"]["databases"][0];
    assert_eq!(entry["unresolved"], "connection_unknown");
    assert_eq!(entry["project"], "demo-project");
    let refused = rig.refused("firestore.queries.run", &json!({"id": mine}));
    assert_eq!(refused.code(), saved::TARGET_MISSING);
}

/// A run that ends after its connection was removed leaves nothing in the history (CON-136).
#[test]
fn a_late_run_of_a_removed_connection_is_not_recorded() {
    covers!("CON-136");
    let rig = rig();
    let id = rig.real();
    rig.ran(&id, "(default)", 1);
    let entry = block_on(async {
        let mut slot = rig.engine.local().hold(StoreNeed::Open).await.unwrap();
        firecraft_store::queries::history_entry(slot.store().unwrap(), 1)
            .await
            .unwrap()
            .unwrap()
    })
    .unwrap();
    rig.remove(&id);
    rig.engine.local().background.record_run(None, entry, None);
    rig.spawner.run_until_stalled();
    assert_eq!(rig.history(&json!({}))["total"], 0);
}

/// Below the root of a web origin both are kept for the session only: what the app at the root
/// saved is neither shown nor changed, and clearing the history here leaves it (FS-055, FS-056).
#[test]
fn below_the_root_queries_and_history_last_for_the_session() {
    covers!("FS-055", "FS-056");
    let source = new_source();
    let rig = rig_with(&source);
    let id = rig.real();
    rig.save("Kept", "", &json!("all"), &users_query(&json!({})));
    rig.ran(&id, "(default)", 1);
    rig.engine.set_place(Place::BelowRoot);
    assert_eq!(rig.listed(&json!({})), Vec::<String>::new());
    assert_eq!(rig.history(&json!({}))["total"], 0);
    let here = rig.save("Here", "", &json!("all"), &users_query(&json!({})));
    rig.ran(&id, "(default)", 2);
    rig.ran(&id, "(default)", 2);
    rig.ran(&id, "(default)", 3);
    let listed = rig.history(&json!({}));
    assert_eq!(numbers(&listed), [2, 1]);
    assert_eq!(listed["session_only"], true);
    rig.ok(
        "firestore.queries.run",
        &json!({"id": here, "connection": id}),
    );
    let cleared = rig
        .confirmed("firestore.history.clear", &json!({}), "query_history")
        .unwrap();
    assert_eq!(cleared["removed"], 2);
    rig.confirmed("firestore.queries.delete", &json!({"id": here}), "Here")
        .unwrap();
    assert_eq!(rig.listed(&json!({})), Vec::<String>::new());
    assert_eq!(rig.stored(SavedQueries::SPEC.id()), 1);
    assert_eq!(rig.stored(QueryHistory::SPEC.id()), 1);
    drop(rig);
    let rig = rig_with(&source);
    assert_eq!(rig.listed(&json!({})), ["Kept"]);
    assert_eq!(numbers(&rig.history(&json!({}))), [1]);
}

/// The session's history keeps the newest runs of each connection and database, as many as the
/// setting says, and a removed connection takes its own (FS-055, LOC-032).
#[test]
fn the_session_s_history_is_bounded_as_the_stored_one() {
    covers!("FS-055", "LOC-032");
    let rig = rig();
    let (one, two) = (rig.real(), rig.real());
    rig.engine.set_place(Place::BelowRoot);
    rig.confirmed(
        "settings.set",
        &json!({"key": "retention.query_history_items", "value": 10}),
        "retention.query_history_items",
    )
    .unwrap();
    rig.ran(&two, "(default)", 1);
    for limit in 1..=12 {
        rig.ran(&one, "(default)", limit);
    }
    let kept = numbers(&rig.history(&json!({"connection": one})));
    assert_eq!(kept, (4..=13).rev().collect::<Vec<u64>>());
    assert_eq!(numbers(&rig.history(&json!({"connection": two}))), [1]);
    rig.engine
        .local()
        .queries
        .forget(&RecordId::parse(&one).unwrap());
    assert_eq!(rig.history(&json!({}))["total"], 1);
}

/// Clearing a family from Settings clears what the session keeps of it too (LOC-042).
#[test]
fn clearing_a_family_clears_the_session_s_copy() {
    covers!("LOC-042");
    let rig = rig();
    let id = rig.real();
    rig.engine.set_place(Place::BelowRoot);
    rig.save("Here", "", &json!("all"), &users_query(&json!({})));
    rig.ran(&id, "(default)", 1);
    for family in ["saved_queries", "query_history"] {
        rig.confirmed("data.clear", &json!({"family": family}), family)
            .unwrap();
    }
    assert_eq!(rig.listed(&json!({})), Vec::<String>::new());
    assert_eq!(rig.history(&json!({}))["total"], 0);
}

/// Erasing all data leaves nothing of what the session keeps either (SEC-092).
#[test]
fn erasing_all_data_clears_the_session_s_copy() {
    covers!("SEC-092");
    let rig = rig();
    let id = rig.real();
    rig.engine.set_place(Place::BelowRoot);
    rig.save("Here", "", &json!("all"), &users_query(&json!({})));
    rig.ran(&id, "(default)", 1);
    rig.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert_eq!(rig.listed(&json!({})), Vec::<String>::new());
    assert_eq!(rig.history(&json!({}))["total"], 0);
}

/// Each deletion of saved queries or of the history takes the copy kept before a migration with
/// it, which its confirmation says beforehand (LOC-073).
#[test]
fn a_deletion_takes_the_copy_kept_before_a_migration() {
    covers!("LOC-073");
    let source = new_source();
    let rig = rig_with(&source);
    let id = rig.real();
    let query = users_query(&json!({}));
    let one = rig.save("one", "", &json!("all"), &query);
    rig.save("two", "In", &json!("all"), &query);
    for limit in 1..=3 {
        rig.ran(&id, "(default)", limit);
    }
    for (command, params, confirm) in [
        ("firestore.queries.delete", json!({"id": one}), "one"),
        (
            "firestore.query_folders.delete",
            json!({"folder": "In"}),
            "In",
        ),
        ("firestore.history.delete", json!({"entry": 1}), "1"),
        ("firestore.history.clear", json!({}), "query_history"),
    ] {
        block_on(source.kv.make_backup(None)).unwrap().unwrap();
        let refused = rig.refused(command, &params);
        assert_eq!(
            refused.fact("deletes_premigration_copy"),
            Some(true.into()),
            "{command}"
        );
        assert!(block_on(source.kv.has_backup()).unwrap().unwrap());
        rig.confirmed(command, &params, confirm).unwrap();
        assert!(
            !block_on(source.kv.has_backup()).unwrap().unwrap(),
            "{command}"
        );
    }
}

// ----- the query JSON in a file ----------------------------------------------------------------

/// A saved query leaves as a file and comes back the same, every digit of its numbers kept; a
/// REST body comes in too, on the one database it can belong to (FS-210, FS-214, FS-303).
#[test]
fn a_query_leaves_as_a_file_and_comes_back_the_same() {
    covers!("FS-210", "FS-214", "FS-303");
    let rig = rig();
    let id = rig.real();
    let text = r#"{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{"from":[{"collectionId":"users"}],"where":{"fieldFilter":{"field":{"fieldPath":"n"},"op":"EQUAL","value":{"integerValue":9007199254740993}}}}}"#;
    let kept = rig.save("Big", "", &json!({"connection": id}), &json!(text));
    let file = rig.ok("firestore.queries.export", &json!({"id": kept}))["contents"].clone();
    let contents = file.as_str().unwrap();
    assert!(contents.contains("9007199254740993"));
    assert_eq!(
        read_query(contents.as_bytes()).unwrap(),
        read_query(text.as_bytes()).unwrap()
    );
    assert_eq!(problems(&serde_json::from_str(contents).unwrap()), 0);
    let back = rig.ok(
        "firestore.queries.import",
        &json!({"contents": file, "name": "Back", "folder": "In", "scope": "all"}),
    );
    let text_of = |id: &Value| rig.ok("firestore.queries.get", &json!({"id": id}))["text"].clone();
    assert_eq!(text_of(&back["id"]), text_of(&json!(kept)));

    let body = json!({
        "parent": "projects/demo-project/databases/other/documents/users/alice",
        "structuredQuery": {"from": [{"collectionId": "orders"}]},
    })
    .to_string();
    let pasted = rig.ok(
        "firestore.queries.import",
        &json!({"contents": body, "name": "Pasted", "scope": {"connection": id}}),
    );
    let text = text_of(&pasted["id"]);
    let query = read_query(text.as_str().unwrap().as_bytes()).unwrap();
    assert_eq!(query.database.as_deref(), Some("other"));
    // It belongs to no one database when it is for every connection.
    let refused = rig.refused(
        "firestore.queries.import",
        &json!({"contents": body, "name": "Again", "scope": "all"}),
    );
    assert_eq!(refused.code().as_str(), "queries.paste_invalid");
}

/// A text that is refused saves nothing: each part is named by its place, and another project by
/// its name, for the screen, and neither is in the error (FS-210, FS-303).
#[test]
fn a_refused_text_names_its_parts_for_the_screen_only() {
    covers!("FS-210", "FS-303");
    let rig = rig();
    let id = rig.real();
    let import = |contents: String| {
        rig.stream(
            "firestore.queries.import",
            &json!({"contents": contents, "name": "x", "scope": {"connection": id}}),
            Options::default(),
        )
    };
    let mut query = users_query(&json!({}));
    query["structuredQuery"]["limit"] = json!(0);
    query["structuredQuery"]["orderBy"][0]["direction"] = json!(SECRET);
    let refused = import(query.to_string());
    assert_eq!(refused.error().code().as_str(), "queries.paste_invalid");
    assert_eq!(
        refused.partials[0]["refusal"]["parts"],
        json!([
            {"place": "structuredQuery.orderBy[0].direction", "rule": "operator_invalid"},
            {"place": "structuredQuery.limit", "rule": "limit_range"},
        ])
    );
    assert!(!format!("{:?}{:?}", refused.partials, refused.error()).contains(SECRET));
    let other = import(
        json!({
            "parent": "projects/demo-elsewhere/databases/(default)/documents",
            "structuredQuery": {"from": [{"collectionId": "users"}]},
        })
        .to_string(),
    );
    assert_eq!(
        other.partials[0]["refusal"]["project"]["shown"],
        "demo-elsewhere"
    );
    assert!(!format!("{:?}", other.error()).contains("demo-elsewhere"));
    let mut newer = users_query(&json!({}));
    newer["formatVersion"] = json!(2);
    let refused = import(newer.to_string());
    assert_eq!(refused.error().code().as_str(), "queries.version_newer");
    let too_large = import(" ".repeat((1 << 20) + 1));
    assert_eq!(rule(too_large.error()), Some(text!("too_large").into()));
    assert_eq!(rig.listed(&json!({})), Vec::<String>::new());
    assert!(!rig.logged().contains("demo-elsewhere"));
}

const KEPT_SCHEMA: &str = include_str!("../../../../../docs/formats/query-v1.schema.json");

/// The JSON Schema kept at `docs/formats/query-v1.schema.json` is the one the code generates.
/// When the format changes, write the file again from the text this test prints.
#[test]
fn the_kept_schema_of_the_query_json_is_the_one_the_code_generates() {
    covers!("FS-303");
    let generated = format!(
        "{}\n",
        serde_json::to_string_pretty(&file_schema()).unwrap()
    );
    assert!(
        KEPT_SCHEMA.replace("\r\n", "\n") == generated,
        "{FILE_SCHEMA_PATH} differs from what the code generates; it should read:\n{generated}"
    );
}

/// How many rules of the schema `value` breaks, by the keywords the schema uses; one it does not
/// know fails the test.
fn problems(value: &Value) -> usize {
    broken(&file_schema(), &file_schema(), value)
}

fn broken(root: &Value, schema: &Value, value: &Value) -> usize {
    let bound = |keyword: &Value| keyword.as_u64().unwrap();
    let count = |length: usize| u64::try_from(length).unwrap();
    schema
        .as_object()
        .unwrap()
        .iter()
        .map(|(keyword, rule)| {
            let refused = match keyword.as_str() {
                "$schema" | "$defs" | "title" | "description" => false,
                "$ref" => {
                    let name = rule.as_str().unwrap().strip_prefix("#/$defs/").unwrap();
                    return broken(root, &root["$defs"][name], value);
                }
                "type" => match rule.as_str().unwrap() {
                    "object" => !value.is_object(),
                    "array" => !value.is_array(),
                    "string" => !value.is_string(),
                    "boolean" => !value.is_boolean(),
                    "number" => !value.is_number(),
                    "integer" => !(value.is_i64() || value.is_u64()),
                    other => panic!("type {other}"),
                },
                "const" => value != rule,
                "enum" => !rule.as_array().unwrap().contains(value),
                "required" => rule
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|name| value.get(name.as_str().unwrap()).is_none()),
                "properties" => {
                    return value.as_object().map_or(0, |members| {
                        members
                            .iter()
                            .filter_map(|(name, member)| rule.get(name).map(|rule| (rule, member)))
                            .map(|(rule, member)| broken(root, rule, member))
                            .sum()
                    });
                }
                "additionalProperties" => {
                    let known = schema.get("properties");
                    let others = value.as_object().into_iter().flatten().filter(|(name, _)| {
                        known.is_none_or(|known| known.get(name.as_str()).is_none())
                    });
                    return if rule == &json!(false) {
                        others.count()
                    } else {
                        others.map(|(_, member)| broken(root, rule, member)).sum()
                    };
                }
                "items" => {
                    return value.as_array().map_or(0, |items| {
                        items.iter().map(|item| broken(root, rule, item)).sum()
                    });
                }
                "minItems" => value
                    .as_array()
                    .is_some_and(|v| count(v.len()) < bound(rule)),
                "maxItems" => value
                    .as_array()
                    .is_some_and(|v| count(v.len()) > bound(rule)),
                "minProperties" => value
                    .as_object()
                    .is_some_and(|v| count(v.len()) < bound(rule)),
                "maxProperties" => value
                    .as_object()
                    .is_some_and(|v| count(v.len()) > bound(rule)),
                "minLength" => value.as_str().is_some_and(|v| count(v.len()) < bound(rule)),
                "maxLength" => value.as_str().is_some_and(|v| count(v.len()) > bound(rule)),
                "minimum" => value.as_i64().is_some_and(|v| v < rule.as_i64().unwrap()),
                "maximum" => value.as_u64().is_some_and(|v| v > bound(rule)),
                "pattern" => value
                    .as_str()
                    .is_some_and(|text| !matches(rule.as_str().unwrap(), text)),
                "anyOf" => rule
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|way| broken(root, way, value) > 0),
                "oneOf" => {
                    rule.as_array()
                        .unwrap()
                        .iter()
                        .filter(|way| broken(root, way, value) == 0)
                        .count()
                        != 1
                }
                other => panic!("the schema uses {other}, which this test does not check"),
            };
            usize::from(refused)
        })
        .sum()
}

/// The three patterns of the schema.
fn matches(pattern: &str, text: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    match pattern {
        "^-?[0-9]+$" => digits(text.strip_prefix('-').unwrap_or(text)),
        "^\\+?0*[1-9][0-9]*$" => {
            let text = text.strip_prefix('+').unwrap_or(text);
            digits(text) && text.bytes().any(|b| b != b'0')
        }
        "^[A-Za-z_][A-Za-z0-9_]*$" => {
            !text.starts_with(|c: char| c.is_ascii_digit())
                && !text.is_empty()
                && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }
        other => panic!("the schema uses the pattern {other}, which this test does not check"),
    }
}

/// A query that uses every part of the format, with every type of value.
fn every_part() -> Value {
    let field = |name: &str| json!({"fieldPath": name});
    let is =
        |value: Value| json!({"fieldFilter": {"field": field("f"), "op": "EQUAL", "value": value}});
    json!({
        "firecraft": "query", "formatVersion": 1, "database": "other", "parent": "users/{uid}",
        "structuredQuery": {
            "select": {"fields": [field("a.b"), field("n")]},
            "from": [{"collectionId": "orders", "allDescendants": true}],
            "where": {"compositeFilter": {"op": "OR", "filters": [
                is(json!({"nullValue": null})),
                is(json!({"booleanValue": true})),
                is(json!({"integerValue": "-3"})),
                is(json!({"integerValue": 3})),
                is(json!({"doubleValue": "NaN"})),
                is(json!({"doubleValue": 1.5})),
                is(json!({"timestampValue": "2026-01-31T12:00:00Z"})),
                is(json!({"stringValue": "x"})),
                is(json!({"bytesValue": "AAE="})),
                is(json!({"referenceValue": "projects/p/databases/(default)/documents/a/b"})),
                is(json!({"geoPointValue": {"latitude": 1.5}})),
                is(json!({"arrayValue": {"values": [{"stringValue": "x"}]}})),
                is(json!({"mapValue": {"fields": {"k": {"booleanValue": false}}}})),
                is(json!({"$parameter": "since"})),
                {"unaryFilter": {"field": field("f"), "op": "IS_NOT_NULL"}},
            ]}},
            "orderBy": [{"field": field("n"), "direction": "DESCENDING"}],
            "startAt": {"values": [{"$parameter": "since"}], "before": true},
            "endAt": {"values": [{"integerValue": "9"}]},
            "offset": 5,
            "limit": 100,
        },
        "parameters": [
            {"name": "since", "type": "timestampValue", "whenEmpty": "dropCondition"},
        ],
        "aggregations": [
            {"alias": "c", "count": {"upTo": "10"}},
            {"sum": {"field": field("n")}},
            {"alias": "m", "avg": {"field": field("n")}},
        ],
    })
}

/// The schema and the reader agree: a text with every part of the format is taken by both, and
/// each change that breaks a rule of the shape is refused by both (FS-303).
#[test]
fn the_schema_admits_what_the_reader_reads_and_nothing_else_of_its_shape() {
    covers!("FS-303");
    let read = |value: &Value| read_query(value.to_string().as_bytes()).is_ok();
    let whole = every_part();
    assert!(read(&whole));
    assert_eq!(problems(&whole), 0);
    let filters = "/structuredQuery/where/compositeFilter/filters";
    let breaks = [
        ("/firecraft", json!("settings")),
        ("/formatVersion", json!(2)),
        ("/parent", json!(null)),
        ("/structuredQuery/select", json!({"names": []})),
        ("/structuredQuery/from", json!([])),
        ("/structuredQuery/from/0", json!({"collectionId": ""})),
        ("/structuredQuery/from/0", json!({"allDescendants": true})),
        ("/structuredQuery/where", json!({})),
        (filters, json!([])),
        ("/structuredQuery/where/compositeFilter/op", json!("NOT")),
        (
            "/structuredQuery/orderBy/0",
            json!({"direction": "ASCENDING"}),
        ),
        ("/structuredQuery/orderBy/0/direction", json!("UP")),
        ("/structuredQuery/startAt/before", json!("true")),
        ("/structuredQuery/endAt/values/0", json!({"$parameter": 1})),
        ("/structuredQuery/offset", json!(-1)),
        ("/structuredQuery/offset", json!(2_147_483_648_u64)),
        ("/structuredQuery/limit", json!(0)),
        ("/structuredQuery/limit", json!(1_000_001)),
        ("/parameters/0/type", json!("vectorValue")),
        ("/parameters/0/name", json!("1a")),
        ("/parameters/0/name", json!("a".repeat(65))),
        ("/parameters/0/whenEmpty", json!("skip")),
        ("/aggregations", json!([])),
        ("/aggregations/0", json!({"alias": "c"})),
        (
            "/aggregations/0",
            json!({"count": {}, "sum": {"field": {"fieldPath": "n"}}}),
        ),
        ("/aggregations/0/count/upTo", json!("0")),
        ("/aggregations/0/count/upTo", json!(0)),
        ("/aggregations/1/sum", json!({})),
    ];
    for (at, with) in breaks {
        let mut broken = whole.clone();
        *broken.pointer_mut(at).unwrap() = with;
        assert!(problems(&broken) > 0, "the schema admits a change at {at}");
        assert!(!read(&broken), "the reader takes a change at {at}");
    }
    // Every value refused as one, in a condition.
    for value in [
        json!({}),
        json!({"nullValue": 0}),
        json!({"booleanValue": "true"}),
        json!({"integerValue": "1.5"}),
        json!({"integerValue": 1.5}),
        json!({"doubleValue": "1.5"}),
        json!({"stringValue": 1}),
        json!({"geoPointValue": {"height": 1}}),
        json!({"arrayValue": {"values": [{"stringValue": 1}]}}),
        json!({"mapValue": {"fields": {"k": {"numberValue": 1}}}}),
        json!({"stringValue": "x", "integerValue": "1"}),
    ] {
        let mut broken = whole.clone();
        *broken
            .pointer_mut(&format!("{filters}/0/fieldFilter/value"))
            .unwrap() = value.clone();
        assert!(problems(&broken) > 0, "the schema admits {value}");
        assert!(!read(&broken), "the reader takes {value}");
    }
    // A member the format does not have, in each object of it.
    for at in [
        "",
        "/structuredQuery",
        "/structuredQuery/select",
        "/structuredQuery/select/fields/0",
        "/structuredQuery/from/0",
        "/structuredQuery/where/compositeFilter",
        "/structuredQuery/orderBy/0",
        "/structuredQuery/startAt",
        "/parameters/0",
        "/aggregations/0",
        "/aggregations/0/count",
    ] {
        let mut broken = whole.clone();
        broken.pointer_mut(at).unwrap()["extra"] = json!(1);
        assert!(problems(&broken) > 0, "the schema admits a member at {at}");
        assert!(!read(&broken), "the reader takes a member at {at}");
    }
}

/// What the format states and the reader leaves to the checks before sending, more than five
/// aggregations, is not saved (FS-303).
#[test]
fn a_query_the_schema_refuses_is_not_saved() {
    covers!("FS-303");
    let rig = rig();
    let mut query = users_query(&json!({}));
    query["aggregations"] = json!(vec![json!({"count": {}}); 6]);
    assert!(problems(&query) > 0);
    let refused = rig.refused(
        "firestore.queries.save",
        &json!({"name": "six", "scope": "all", "query": query}),
    );
    assert_eq!(refused.code().as_str(), "queries.paste_invalid");
}

/// The commands are declared as their rows say: the listings and the changes are local, a
/// deletion asks for its confirmation and is the user's alone, and none changes a project
/// (FS-160).
#[test]
fn the_commands_of_saved_queries_are_declared_as_their_rows_say() {
    covers!("FS-160");
    let rig = rig();
    let registry = rig.engine.registry();
    let ours: Vec<_> = registry
        .specs()
        .filter(|spec| {
            let id = spec.id().as_str();
            [
                "firestore.history.",
                "firestore.queries.",
                "firestore.query_folders.",
            ]
            .iter()
            .any(|ours| id.starts_with(ours))
        })
        .collect();
    assert_eq!(ours.len(), 15);
    let deletions: BTreeSet<&str> = ours
        .iter()
        .filter(|spec| spec.meta().confirm == firecraft_model::Confirm::Required)
        .map(|spec| {
            assert!(spec.meta().interactive_only, "{}", spec.id().as_str());
            spec.id().as_str()
        })
        .collect();
    assert_eq!(
        deletions,
        BTreeSet::from([
            "firestore.history.clear",
            "firestore.history.delete",
            "firestore.queries.delete",
            "firestore.query_folders.delete",
        ])
    );
    for spec in ours {
        let id = spec.id().as_str();
        let expected = if id == "firestore.queries.run" || id == "firestore.queries.run_many" {
            firecraft_model::Effect::Read
        } else {
            firecraft_model::Effect::Local
        };
        assert_eq!(spec.meta().effect, expected, "{id}");
    }
}

/// No name, folder, text or value of a saved query or a run is in a `Debug` form (SEC-091).
#[test]
fn no_debug_form_shows_the_user_s_text() {
    covers!("SEC-091");
    let query = orders_of_a_user();
    let shown = [
        format!(
            "{:?}",
            serde_json::from_value::<saved::SaveParams>(
                json!({"name": SECRET, "folder": SECRET, "query": query})
            )
            .unwrap()
        ),
        format!(
            "{:?}",
            serde_json::from_value::<saved::ImportParams>(
                json!({"contents": SECRET, "name": SECRET, "scope": "all"})
            )
            .unwrap()
        ),
        format!(
            "{:?}",
            serde_json::from_value::<saved::RunParams>(
                json!({"id": GONE, "after": SECRET, "answers": {"wildcards": {"uid": SECRET}}})
            )
            .unwrap()
        ),
        format!(
            "{:?}",
            serde_json::from_value::<saved::ListParams>(json!({"search": SECRET})).unwrap()
        ),
        format!(
            "{:?}",
            serde_json::from_value::<query_history::ListParams>(json!({"search": SECRET})).unwrap()
        ),
    ];
    for shown in shown {
        assert!(!shown.contains(SECRET), "{shown}");
    }
}

/// `value`, read as the parameters `T`, in its `Debug` form.
fn debug_of<T: serde::de::DeserializeOwned + std::fmt::Debug>(value: Value) -> String {
    format!("{:?}", serde_json::from_value::<T>(value).unwrap())
}

/// The `Debug` forms of what the commands take say how much there is and of which kind, and hold
/// no name, path or value of it (SEC-091).
#[test]
fn the_debug_forms_of_parameters_count_what_they_do_not_show() {
    covers!("SEC-091");
    let scope = |scope: Value| debug_of::<saved::ScopeParams>(scope);
    assert_eq!(scope(json!({"connection": SECRET})), "Connection");
    assert_eq!(scope(one_database(SECRET, SECRET)), "Databases(1)");
    let answers = json!({"values": {SECRET: {"stringValue": SECRET}}, "wildcards": {}});
    for (shown, expected) in [
        (
            debug_of::<queries::PlaceParams>(json!({"collection_group": SECRET, "parent": SECRET})),
            "PlaceParams { collection: false, collection_group: true, parent: true }",
        ),
        (
            debug_of::<queries::QueryParams>(json!({
                "connection": SECRET, "query": SECRET, "answers": answers,
                "loaded": 50, "after": SECRET,
            })),
            "QueryParams { page_size: None, loaded: 50, after: true, record_history: false, .. }",
        ),
        (
            debug_of::<queries::AggregateParams>(
                json!({"connection": SECRET, "query": SECRET, "recordHistory": true}),
            ),
            "AggregateParams { record_history: true, .. }",
        ),
        (
            debug_of::<queries::TargetParams>(json!({"connection": SECRET, "collection": SECRET})),
            "TargetParams { .. }",
        ),
        (
            debug_of::<queries::RunManyParams>(json!({
                "query": SECRET, "targets": [{"connection": SECRET}], "page_size": 20,
            })),
            "RunManyParams { targets: 1, page_size: Some(20), record_history: false, .. }",
        ),
        (
            debug_of::<queries::AnswersParams>(answers.clone()),
            "AnswersParams(<1 values>, <0 wildcards>)",
        ),
        (
            debug_of::<saved::DuplicateParams>(json!({"id": GONE, "name": SECRET})),
            &format!("DuplicateParams {{ id: {GONE:?}, .. }}"),
        ),
        (
            debug_of::<saved::MoveFolderParams>(json!({"folder": SECRET, "to": SECRET})),
            "MoveFolderParams { .. }",
        ),
        (
            debug_of::<saved::DeleteFolderParams>(json!({"folder": SECRET})),
            "DeleteFolderParams { .. }",
        ),
    ] {
        assert_eq!(shown, expected);
    }
}

/// The `Debug` forms of what the commands answer hold none of it either (SEC-091).
#[test]
fn the_debug_forms_of_answers_hold_no_name_path_or_value() {
    covers!("SEC-091");
    let text = || SECRET.to_owned();
    let query = || saved::QueryView {
        database: Some(text()),
        target: Some(saved::TargetView {
            path: text(),
            collection_group: false,
            parent: Some(text()),
        }),
        wildcards: vec![text()],
        ..saved::QueryView::default()
    };
    let shown_query = "QueryView { aggregation: false, parameters: 0, wildcards: 1, \
                       problem: None, .. }";
    let databases = || saved::DatabaseUse {
        runs_on: vec![saved::RunsOn {
            connection: Some(text()),
            database: Some(text()),
        }],
        overridden: Some(text()),
        needs_choice: true,
    };
    let shown_databases = "DatabaseUse { runs_on: 1, overridden: true, needs_choice: true }";
    let view = saved::SavedQueryView {
        id: GONE.to_owned(),
        name: text(),
        folder: text(),
        scope: saved::ScopeView::Databases(vec![saved::DatabaseView {
            connection: text(),
            project: Some(text()),
            database: text(),
            unresolved: None,
        }]),
        databases: databases(),
        query: query(),
    };
    assert_eq!(
        format!("{:?}", view.scope),
        "Databases([DatabaseView { unresolved: None, .. }])"
    );
    let shown_view = format!("SavedQueryView {{ id: {GONE:?}, query: {shown_query}, .. }}");
    let run = query_history::EntryView {
        entry: 3,
        connection: text(),
        connection_saved: true,
        database: text(),
        time: text(),
        query: query(),
        text: Some(text()),
    };
    let shown_run = format!("EntryView {{ entry: 3, query: {shown_query}, .. }}");
    let mut answers = query_history::AnswersView::default();
    answers.values.insert(text(), text());
    for (shown, expected) in [
        (
            format!(
                "{:?}",
                saved::GetOutput {
                    saved: view,
                    text: text(),
                    session_only: false,
                }
            ),
            format!("GetOutput {{ saved: {shown_view}, .. }}"),
        ),
        (
            format!(
                "{:?}",
                saved::SaveOutput {
                    id: GONE.to_owned(),
                    name: text(),
                    folder: text(),
                    databases: databases(),
                    replaced: true,
                    session_only: false,
                }
            ),
            format!(
                "SaveOutput {{ id: {GONE:?}, databases: {shown_databases}, replaced: true, \
                 session_only: false, .. }}"
            ),
        ),
        (
            format!(
                "{:?}",
                saved::FolderView {
                    folder: text(),
                    queries: 4,
                }
            ),
            "FolderView { queries: 4, .. }".to_owned(),
        ),
        (
            format!("{:?}", saved::ExportOutput { contents: text() }),
            "ExportOutput { .. }".to_owned(),
        ),
        (
            format!(
                "{:?}",
                query_history::GetOutput {
                    run,
                    text: text(),
                    answers,
                }
            ),
            format!("GetOutput {{ run: {shown_run}, .. }}"),
        ),
    ] {
        assert_eq!(shown, expected);
    }
}

// ----- what a search finds, and what a scope refuses -------------------------------------------

/// A search finds a query by each part the user sees of it, whatever its case: its values of
/// every type, a map's own fields, its cursors, orders, projection, aggregations and the document
/// a group is read below; not by the names of the REST form around them (FS-056).
#[test]
fn a_search_finds_a_query_by_each_part_the_user_sees() {
    covers!("FS-056");
    let rig = rig();
    let field = |name: &str| json!({"fieldPath": name});
    let equal =
        |value: Value| json!({"fieldFilter": {"field": field("f"), "op": "EQUAL", "value": value}});
    let all = json!("all");
    for (name, value) in [
        ("yes", json!({"booleanValue": true})),
        ("no", json!({"booleanValue": false})),
        ("ratio", json!({"doubleValue": 2.75})),
        (
            "list",
            json!({"arrayValue": {"values": [{"nullValue": null}, {"stringValue": "Blue"}]}}),
        ),
        (
            "map",
            json!({"mapValue": {"fields": {"Shade": {"integerValue": "41"}}}}),
        ),
    ] {
        let query = users_query(&json!({"where": equal(value)}));
        rig.save(name, "", &all, &query);
    }
    let group = json!({
        "firecraft": "query", "formatVersion": 1, "parent": "regions/north",
        "structuredQuery": {
            "from": [{"collectionId": "orders", "allDescendants": true}],
            "select": {"fields": [field("Total")]},
            "orderBy": [{"field": field("placed"), "direction": "DESCENDING"}],
            "startAt": {"values": [{"stringValue": "Harbour"}]},
        },
    });
    rig.save("group", "", &all, &group);
    let mut summed = users_query(&json!({}));
    summed["aggregations"] = json!([{"alias": "a", "sum": {"field": field("Weight")}}]);
    rig.save("sum", "", &all, &summed);
    for (search, found) in [
        ("TRUE", "yes"),
        ("false", "no"),
        ("2.75", "ratio"),
        ("blue", "list"),
        ("shade", "map"),
        ("41", "map"),
        ("regions/NORTH", "group"),
        ("placed", "group"),
        ("harbour", "group"),
        ("total", "group"),
        ("weight", "sum"),
    ] {
        assert_eq!(rig.listed(&json!({"search": search})), [found], "{search}");
    }
    for of_the_form in ["fieldPath", "mapValue", "values", "DESCENDING"] {
        assert_eq!(
            rig.listed(&json!({"search": of_the_form})),
            Vec::<String>::new(),
            "{of_the_form}"
        );
    }
    let listed = rig.ok("firestore.queries.list", &json!({"search": "harbour"}));
    assert_eq!(
        listed["queries"][0]["query"]["target"],
        json!({"path": "orders", "collection_group": true, "parent": "regions/north"})
    );
}

/// The history is searched by the values and the document IDs a run was given, which are not in
/// its query (FS-055).
#[test]
fn a_run_is_found_by_the_answers_it_was_given() {
    covers!("FS-055");
    let rig = rig();
    let id = rig.real();
    rig.firestore.answer(
        &run_query_at(GOOGLE, "(default)", "/users/alice"),
        200,
        &answer(&[]),
    );
    for least in ["1234", "5678"] {
        rig.ok(
            "firestore.documents.query",
            &json!({
                "connection": id, "query": orders_of_a_user(), "answers": answers(least),
                "recordHistory": true,
            }),
        );
    }
    let found = |search: &str| numbers(&rig.history(&json!({"search": search})));
    assert_eq!(found("5678"), [2]);
    assert_eq!(found("ALICE"), [2, 1]);
    assert_eq!(found("integerValue"), Vec::<u64>::new());
}

/// A saved query for every connection, as a later build may have kept it.
fn of_a_later_build(number: usize, target: QueryTarget) -> SavedQuery {
    SavedQuery {
        id: RecordId::parse(&format!("00000000-0000-4000-8000-{number:012}")).unwrap(),
        name: format!("later {number}"),
        folder: String::new(),
        scope: QueryScope::All,
        target,
        query: r#"{"firecraft":"query","formatVersion":2}"#.to_owned(),
    }
}

impl Rig {
    /// Keeps `queries` as they are, without the command that saves one.
    fn keep(&self, queries: Vec<SavedQuery>) {
        let local = self.engine.local();
        block_on(async {
            let mut slot = local.hold(StoreNeed::Open).await.unwrap();
            let store = Some(slot.store().unwrap());
            local.queries.save(store, queries).await.unwrap();
        });
    }
}

/// A saved query whose text only a later build reads is listed with what it is for and why it
/// cannot be read, is found by its target, and is renamed with its text left as it is; it is
/// neither run nor exported (FS-056, FS-303).
#[test]
fn a_saved_query_of_a_later_build_is_shown_and_left_as_it_is() {
    covers!("FS-056", "FS-303");
    let rig = rig();
    let connection = rig.real();
    let pattern = of_a_later_build(1, QueryTarget::Pattern("users/{uid}/orders".to_owned()));
    let group = of_a_later_build(2, QueryTarget::CollectionGroup("invoices".to_owned()));
    let (id, text) = (pattern.id.as_str().to_owned(), pattern.query.clone());
    rig.keep(vec![pattern, group]);
    let listed = rig.ok("firestore.queries.list", &json!({}));
    for (at, path, collection_group) in [(0, "users/{uid}/orders", false), (1, "invoices", true)] {
        let query = &listed["queries"][at]["query"];
        assert_eq!(query["problem"], "queries.version_newer");
        assert_eq!(query["target"]["path"], path);
        assert_eq!(query["target"]["collection_group"], collection_group);
    }
    assert_eq!(rig.listed(&json!({"search": "Invoices"})), ["later 2"]);
    rig.ok(
        "firestore.queries.save",
        &json!({"id": id, "name": "renamed"}),
    );
    let got = rig.ok("firestore.queries.get", &json!({"id": id}));
    assert_eq!(got["saved"]["name"], "renamed");
    assert_eq!(got["text"], text);
    for (command, params) in [
        ("firestore.queries.export", json!({"id": id})),
        (
            "firestore.queries.run",
            json!({"id": id, "connection": connection}),
        ),
    ] {
        let refused = rig.refused(command, &params);
        assert_eq!(refused.code().as_str(), "queries.version_newer");
    }
    assert!(rig.firestore.data_sent().is_empty());
}

/// At the most saved queries kept, another is refused with that bound, while one of them is still
/// replaced (FS-056).
#[test]
fn a_saved_query_beyond_the_most_kept_is_refused() {
    covers!("FS-056");
    let rig = rig();
    let target = || QueryTarget::Pattern("users".to_owned());
    rig.keep(
        (0..saved::MAX_QUERIES)
            .map(|number| of_a_later_build(number, target()))
            .collect(),
    );
    let mut params = json!({"name": "one more", "scope": "all", "query": users_query(&json!({}))});
    let refused = rig.refused("firestore.queries.save", &params);
    assert_eq!(refused.code(), saved::TOO_MANY);
    assert_eq!(refused.fact("limit"), Some(1_000_u64.into()));
    params["name"] = json!("later 7");
    params["replace"] = json!(true);
    let output = rig.ok("firestore.queries.save", &params);
    assert_eq!(output["replaced"], true);
}

/// A set of databases is the same scope in any order and each of its databases is held once, so
/// that one name is one query of it (FS-056, FS-212).
#[test]
fn a_set_of_databases_is_one_scope_in_any_order() {
    covers!("FS-056", "FS-212");
    let rig = rig();
    let (one, two) = (rig.real(), rig.emulator());
    let entry =
        |connection: &str, database: &str| json!({"connection": connection, "database": database});
    let query = users_query(&json!({}));
    let set = json!({"databases": [entry(&one, "first-db"), entry(&two, "second-db"), entry(&one, "first-db")]});
    let id = rig.save("Daily", "", &set, &query);
    let got = rig.ok("firestore.queries.get", &json!({"id": id}));
    let held = got["saved"]["scope"]["databases"].as_array().unwrap();
    assert_eq!(held.len(), 2);
    let turned = json!({"databases": [entry(&two, "second-db"), entry(&one, "first-db")]});
    let mut params = json!({"name": "Daily", "scope": turned, "query": query});
    let taken = rig.refused("firestore.queries.save", &params);
    assert_eq!(taken.code(), saved::NAME_EXISTS);
    params["scope"] = json!({"databases": [entry(&two, "second-db")]});
    rig.ok("firestore.queries.save", &params);
    assert_eq!(rig.listed(&json!({})), ["Daily", "Daily"]);
}

/// A change that changes nothing, a replacement of a query named by its ID, a folder without a
/// name or with one too long, and a database of no connection are each refused by their rule
/// (FS-056).
#[test]
fn a_change_or_a_listing_without_sense_is_refused_by_its_rule() {
    covers!("FS-056");
    let rig = rig();
    let id = rig.save("a", "", &json!("all"), &users_query(&json!({})));
    for (command, params, code, wrong) in [
        (
            "firestore.queries.save",
            json!({"id": id}),
            saved::SAVE_INVALID,
            text!("nothing_to_change"),
        ),
        (
            "firestore.queries.save",
            json!({"id": id, "name": "b", "replace": true}),
            saved::SAVE_INVALID,
            text!("replace_with_id"),
        ),
        (
            "firestore.queries.save",
            json!({"id": id, "folder": "x".repeat(121)}),
            saved::FOLDER_INVALID,
            text!("name_too_long"),
        ),
        (
            "firestore.query_folders.move",
            json!({"folder": " ", "to": "New"}),
            saved::FOLDER_INVALID,
            text!("empty_name"),
        ),
        (
            "firestore.queries.list",
            json!({"database": "other"}),
            saved::LIST_INVALID,
            text!("database_without_connection"),
        ),
    ] {
        let refused = rig.refused(command, &params);
        assert_eq!(refused.code(), code);
        assert_eq!(rule(&refused), Some(wrong.into()));
    }
    assert_eq!(rig.listed(&json!({})), ["a"]);
}

/// A run that names a database without its connection, pages a run on several targets, or is left
/// with no target because every connection of the set is gone, is refused and sends nothing
/// (FS-212).
#[test]
fn a_run_without_a_target_it_can_use_is_refused_by_its_rule() {
    covers!("FS-212");
    let rig = rig();
    let (one, two) = (rig.real(), rig.real());
    let set = rig.save(
        "set",
        "",
        &json!({"databases": [
            {"connection": one, "database": "(default)"},
            {"connection": two, "database": "(default)"},
        ]}),
        &users_query(&json!({})),
    );
    let refused = |extra: Value| {
        let mut params = json!({"id": set});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        rig.refused("firestore.queries.run", &params)
    };
    let error = refused(json!({"database": "(default)"}));
    assert_eq!(error.code(), saved::TARGET_MISSING);
    assert_eq!(rule(&error), Some(text!("connection_missing").into()));
    let error = refused(json!({"loaded": 10, "after": "{}"}));
    assert_eq!(rule(&error), Some(text!("several_targets").into()));
    rig.remove(&one);
    rig.remove(&two);
    let error = refused(json!({}));
    assert_eq!(error.code(), saved::TARGET_MISSING);
    assert_eq!(rule(&error), Some(text!("unresolved").into()));
    assert_eq!(error.fact("databases"), Some(2_u64.into()));
    let error = refused(json!({"connection": one}));
    assert_eq!(rule(&error), Some(text!("connection_unknown").into()));
    assert!(rig.firestore.data_sent().is_empty());
}

// ----- the database of a saved query -----------------------------------------------------------

/// The database of the only request sent since the last look.
fn asked_database(rig: &Rig) -> String {
    let sent = rig.firestore.data_sent();
    assert_eq!(sent.len(), 1);
    rig.firestore.forget_sent();
    let (_, rest) = sent[0].place.split_once("/databases/").unwrap();
    rest.split_once('/').unwrap().0.to_owned()
}

fn users_of(database: &str) -> Value {
    let mut query = users_query(&json!({}));
    query["database"] = json!(database);
    query
}

fn one_database(connection: &str, database: &str) -> Value {
    json!({"databases": [{"connection": connection, "database": database}]})
}

impl Rig {
    fn answer_users(&self, databases: &[&str]) {
        for database in databases {
            self.firestore
                .answer(&run_query_at(GOOGLE, database, ""), 200, &answer(&[]));
        }
    }
}

/// A run on a database given beside the query is saved with that database: as the scope when none
/// is given, in the query for any other scope, and said not to be kept for every connection
/// (FS-055, FS-056).
#[test]
fn a_query_saved_from_the_history_keeps_the_database_it_ran_on() {
    covers!("FS-055", "FS-056", "FS-303");
    let rig = rig();
    let id = rig.real();
    rig.answer_users(&["(default)", "analytics"]);
    // The query's own database gives way to the one it was run on.
    for query in [users_query(&json!({})), users_of("other")] {
        rig.ok(
            "firestore.documents.query",
            &json!({"connection": id, "database": "analytics", "query": query,
                    "recordHistory": true}),
        );
    }
    let place = json!([{"connection": id, "database": "analytics"}]);
    for entry in [1, 2] {
        rig.firestore.forget_sent();
        let kept = rig.ok(
            "firestore.queries.save",
            &json!({"name": format!("Q{entry}"), "history": entry}),
        );
        assert_eq!(
            kept["databases"],
            json!({"runs_on": place, "overridden": null, "needs_choice": false})
        );
        let got = rig.ok("firestore.queries.get", &json!({"id": kept["id"]}))["saved"].clone();
        let scope = &got["scope"]["databases"][0];
        assert_eq!(
            (&scope["connection"], &scope["database"], &scope["project"]),
            (&json!(id), &json!("analytics"), &json!("demo-project"))
        );
        assert_eq!(got["query"]["database"], "analytics");
        let ran = rig.ok("firestore.queries.run", &json!({"id": kept["id"]}));
        assert_eq!(
            (&ran["database"], &ran["overridden"]),
            (&json!("analytics"), &Value::Null)
        );
        assert_eq!(asked_database(&rig), "analytics");
    }

    let here = rig.ok(
        "firestore.queries.save",
        &json!({"name": "Here", "history": 1, "scope": {"connection": id}}),
    );
    assert_eq!(here["databases"]["runs_on"], place);
    rig.ok("firestore.queries.run", &json!({"id": here["id"]}));
    assert_eq!(asked_database(&rig), "analytics");

    let everywhere = rig.ok(
        "firestore.queries.save",
        &json!({"name": "All", "history": 1, "scope": "all"}),
    );
    assert_eq!(
        everywhere["databases"],
        json!({"runs_on": [{"connection": null, "database": null}],
               "overridden": "analytics", "needs_choice": false})
    );
    // The query of a saved one is replaced by an entry's, which brings its database too.
    let changed = rig.ok(
        "firestore.queries.save",
        &json!({"id": here["id"], "name": "There", "history": 2}),
    );
    assert_eq!(changed["databases"]["runs_on"], place);
}

/// The database a file or a paste names is said by the import, the listing, the query shown and
/// its run, and a listing for another database does not hold it (FS-210, FS-303).
#[test]
fn the_database_an_imported_query_names_is_always_said() {
    covers!("FS-210", "FS-056", "FS-303");
    let rig = rig();
    let id = rig.real();
    rig.answer_users(&["(default)", "other"]);
    let import = |name: &str, scope: Value| {
        rig.ok(
            "firestore.queries.import",
            &json!({"contents": users_of("other").to_string(), "name": name, "scope": scope}),
        )
    };
    let mine = import("mine", json!({"connection": id}));
    let place = json!([{"connection": id, "database": "other"}]);
    assert_eq!(mine["databases"]["runs_on"], place);
    let shown = rig.ok("firestore.queries.get", &json!({"id": mine["id"]}));
    let listed = rig.ok("firestore.queries.list", &json!({}));
    for view in [&shown["saved"], &listed["queries"][0]] {
        assert_eq!(view["databases"]["runs_on"], place);
        assert_eq!(view["query"]["database"], "other");
    }
    import("all", json!("all"));
    let of = |database: &str| rig.listed(&json!({"connection": id, "database": database}));
    assert_eq!(of("other"), ["all", "mine"]);
    assert_eq!(of("(default)"), Vec::<String>::new());

    let ran = rig.ok("firestore.queries.run", &json!({"id": mine["id"]}));
    assert_eq!(
        (&ran["database"], &ran["overridden"]),
        (&json!("other"), &Value::Null)
    );
    assert_eq!(asked_database(&rig), "other");
    // The caller gives another: it is taken, and said to be another.
    let ran = rig.ok(
        "firestore.queries.run",
        &json!({"id": mine["id"], "connection": id, "database": "(default)"}),
    );
    assert_eq!(
        (&ran["database"], &ran["overridden"]),
        (&json!("(default)"), &json!("other"))
    );
    assert_eq!(asked_database(&rig), "(default)");

    // A set of several databases is run on each of them, whichever the text names.
    let set = import(
        "set",
        json!({"databases": [{"connection": id, "database": "(default)"},
                             {"connection": id, "database": "other"}]}),
    );
    assert_eq!(set["databases"]["overridden"], "other");
    assert_eq!(set["databases"]["runs_on"].as_array().unwrap().len(), 2);
    let ran = rig.ok("firestore.queries.run", &json!({"id": set["id"]}));
    assert_eq!(ran["targets"]["read"], 2);
    assert_eq!(ran["overridden"], "other");

    // Without a database of its own, the connection's default one is named.
    let plain = rig.save(
        "plain",
        "",
        &json!({"connection": id}),
        &users_query(&json!({})),
    );
    let ran = rig.ok("firestore.queries.run", &json!({"id": plain}));
    assert_eq!(ran["database"], "(default)");
}

/// A scope of one database and a query that names another are refused together, both named for
/// the screen, until the caller says which is kept (FS-056, FS-210, FS-303).
#[test]
fn a_scope_and_a_query_of_two_databases_are_refused_until_one_is_chosen() {
    covers!("FS-056", "FS-210", "FS-303");
    let rig = rig();
    let id = rig.real();
    rig.answer_users(&["(default)", "other"]);
    let scope = one_database(&id, "(default)");
    let both = json!({"scope": "(default)", "query": "other"});
    let importing =
        json!({"contents": users_of("other").to_string(), "name": "imported", "scope": scope});
    let saving = json!({"query": users_of("other"), "name": "saved", "scope": scope});
    for (command, params) in [
        ("firestore.queries.import", importing),
        ("firestore.queries.save", saving),
    ] {
        let refused = rig.stream(command, &params, Options::default());
        assert_eq!(refused.error().code(), saved::DATABASE_DIFFERS);
        assert_eq!(refused.partials[0]["refusal"]["databases"], both);
        assert_eq!(rig.listed(&json!({})), Vec::<String>::new());
        for (keep, database) in [("scope", "(default)"), ("query", "other")] {
            let mut params = params.clone();
            params["keep_database"] = json!(keep);
            let kept = rig.ok(command, &params);
            assert_eq!(
                kept["databases"],
                json!({"runs_on": [{"connection": id, "database": database}],
                       "overridden": null, "needs_choice": false})
            );
            rig.firestore.forget_sent();
            let ran = rig.ok("firestore.queries.run", &json!({"id": kept["id"]}));
            assert_eq!(ran["database"], database);
            assert_eq!(asked_database(&rig), database);
            let one = json!({"id": kept["id"]});
            let name = kept["name"].as_str().unwrap();
            rig.confirmed("firestore.queries.delete", &one, name)
                .unwrap();
        }
    }

    // A new scope is held against the query that stays; a new name is not.
    let mine = rig.save("mine", "", &json!({"connection": id}), &users_of("other"));
    let refused = rig.refused(
        "firestore.queries.save",
        &json!({"id": mine, "scope": scope}),
    );
    assert_eq!(refused.code(), saved::DATABASE_DIFFERS);
    rig.keep_differing(&mine, &id);
    rig.ok(
        "firestore.queries.save",
        &json!({"id": mine, "name": "renamed"}),
    );

    // One kept so by another build says it, and runs once the database is given.
    let view = rig.ok("firestore.queries.get", &json!({"id": mine}))["saved"]["databases"].clone();
    assert_eq!(view["needs_choice"], true);
    assert_eq!(view["overridden"], "other");
    rig.firestore.forget_sent();
    let refused = rig.stream(
        "firestore.queries.run",
        &json!({"id": mine}),
        Options::default(),
    );
    assert_eq!(refused.error().code(), saved::DATABASE_DIFFERS);
    assert_eq!(refused.partials.len(), 1);
    assert_eq!(refused.partials[0]["refusal"]["databases"], both);
    assert!(rig.firestore.data_sent().is_empty());
    let ran = rig.ok(
        "firestore.queries.run",
        &json!({"id": mine, "connection": id, "database": "(default)"}),
    );
    assert_eq!(ran["overridden"], "other");
    assert_eq!(asked_database(&rig), "(default)");
}

impl Rig {
    /// Makes the scope of the saved query `id` the default database alone, whatever its text
    /// names, as no command does.
    fn keep_differing(&self, id: &str, connection: &str) {
        use firecraft_store::queries::{DatabaseRef, QueryScope};
        let local = self.engine.local();
        block_on(async {
            let mut slot = local.hold(StoreNeed::Open).await.unwrap();
            let mut queries = local
                .queries
                .saved(Some(slot.store().unwrap()))
                .await
                .unwrap()
                .queries;
            queries.retain(|query| query.id.as_str() == id);
            queries[0].scope = QueryScope::Databases(vec![DatabaseRef {
                connection_id: RecordId::parse(connection).unwrap(),
                project_id: "demo-project".to_owned(),
                database_id: "(default)".to_owned(),
            }]);
            local
                .queries
                .save(Some(slot.store().unwrap()), queries)
                .await
                .unwrap();
        });
    }
}

/// The parts a refused import lists are bounded, and the rest counted (FS-210, SEC-061).
#[test]
fn a_refused_import_lists_a_bounded_number_of_parts() {
    covers!("SEC-061", "FS-210");
    let rig = rig();
    let mut query = users_query(&json!({}));
    query["structuredQuery"]["where"] =
        json!({"compositeFilter": {"op": "AND", "filters": vec![0; 5_000]}});
    let refused = rig.stream(
        "firestore.queries.import",
        &json!({"contents": query.to_string(), "name": "x", "scope": "all"}),
        Options::default(),
    );
    assert_eq!(refused.error().fact("count"), Some(5_000_u64.into()));
    let refusal = &refused.partials[0]["refusal"];
    assert_eq!(refusal["parts"].as_array().unwrap().len(), 100);
    assert_eq!(refusal["parts_more"], 4_900);
}

/// A name that hides a character, or changes how the rest of it reads, is refused for a query and
/// for a folder; a folder another build kept with one can still be renamed (SEC-128, FS-056).
#[test]
fn a_name_with_a_hidden_character_is_refused() {
    covers!("SEC-128", "FS-056");
    let rig = rig();
    let query = users_query(&json!({}));
    let kept = rig.save("Kept", "In", &json!("all"), &query);
    let hidden = Some(text!("hidden_character").into());
    for name in [
        "Active\u{200b}",
        "Act\u{202e}evi",
        "Active\nline",
        "\u{200b}",
        "A\u{2028}b",
        "A\u{0}b",
    ] {
        for (command, params) in [
            (
                "firestore.queries.save",
                json!({"name": name, "scope": "all", "query": query}),
            ),
            ("firestore.queries.save", json!({"id": kept, "name": name})),
            (
                "firestore.queries.duplicate",
                json!({"id": kept, "name": name}),
            ),
            (
                "firestore.queries.import",
                json!({"contents": query.to_string(), "name": name, "scope": "all"}),
            ),
        ] {
            let refused = rig.refused(command, &params);
            assert_eq!(refused.code(), saved::NAME_INVALID, "{name:?}");
            assert_eq!(rule(&refused), hidden, "{name:?}");
        }
        let folder = format!("Reports/{name}");
        for (command, params) in [
            (
                "firestore.queries.save",
                json!({"id": kept, "folder": folder}),
            ),
            (
                "firestore.queries.import",
                json!({"contents": query.to_string(), "name": "x", "folder": folder, "scope": "all"}),
            ),
            (
                "firestore.query_folders.move",
                json!({"folder": "In", "to": folder}),
            ),
        ] {
            let refused = rig.refused(command, &params);
            assert_eq!(refused.code(), saved::FOLDER_INVALID, "{name:?}");
            assert_eq!(rule(&refused), hidden, "{name:?}");
        }
    }
    assert_eq!(rig.listed(&json!({})), ["Kept"]);

    let local = rig.engine.local();
    block_on(async {
        let mut slot = local.hold(StoreNeed::Open).await.unwrap();
        let store = slot.store().unwrap();
        let mut queries = local.queries.saved(Some(store)).await.unwrap().queries;
        queries[0].folder = "In\u{200b}".to_owned();
        local.queries.save(Some(store), queries).await.unwrap();
    });
    rig.ok(
        "firestore.query_folders.move",
        &json!({"folder": "In\u{200b}", "to": "Out"}),
    );
    assert_eq!(rig.listed(&json!({"folder": "Out"})), ["Kept"]);
}

/// A run whose query and values take 2 MiB together is recorded, and one a byte longer is not,
/// which is logged without them; it answers all the same (FS-055).
#[test]
fn a_run_above_two_mebibytes_is_not_recorded() {
    covers!("FS-055");
    let rig = rig();
    let id = rig.real();
    rig.answer_users(&["(default)"]);
    // The values of parameters no condition uses are not part of the query that is sent, whose own
    // limit is lower. One value takes 1 MiB at most.
    let mut query = users_query(&json!({}));
    query["parameters"] =
        json!(["a", "b", "c"].map(|name| json!({"name": name, "type": "stringValue"})));
    let run = |length: usize| {
        let third = length / 3;
        let rest = length.saturating_sub(third).saturating_sub(third);
        let text = |length: usize| json!({"stringValue": "x".repeat(length)});
        rig.ok(
            "firestore.documents.query",
            &json!({"connection": id, "query": query, "recordHistory": true,
                    "answers": {"values":
                        {"a": text(third), "b": text(third), "c": text(rest)}}}),
        )
    };
    run(0);
    let first = rig.ok("firestore.history.get", &json!({"entry": 1}));
    let values = first["answers"]["values"].as_object().unwrap().values();
    let around: usize = std::iter::once(&first["text"])
        .chain(values)
        .map(|text| text.as_str().unwrap().len())
        .sum();
    let left = crate::firestore::MAX_RUN_BYTES.checked_sub(around).unwrap();
    run(left);
    assert_eq!(numbers(&rig.history(&json!({}))), [2, 1]);
    assert!(!rig.logged().contains("too large"));
    let output = run(left.saturating_add(1));
    assert_eq!(output["received"], 0);
    assert_eq!(numbers(&rig.history(&json!({}))), [2, 1]);
    let logged = rig.logged();
    assert!(
        logged.contains("query run not recorded: too large"),
        "{logged}"
    );
    assert!(!logged.contains("xxxx"));
}

#[test]
fn a_listed_query_says_which_editions_refuse_it() {
    covers!("FS-048", "FS-056");
    let source = new_source();
    let rig = rig_with(&source);
    let list = |op: &str, field: &str| {
        json!({"fieldFilter": {"field": {"fieldPath": field}, "op": op,
            "value": {"arrayValue": {"values": [{"integerValue": "1"}]}}}})
    };
    let query = |filters: Value| {
        json!({"firecraft": "query", "formatVersion": 1, "parent": "",
            "structuredQuery": {"from": [{"collectionId": "users"}],
                "where": {"compositeFilter": {"op": "AND", "filters": filters}}}})
    };
    let both = query(json!([list("NOT_IN", "a"), list("IN", "b")]));
    rig.save("both", "", &json!("all"), &both);
    rig.save("one", "", &json!("all"), &query(json!([list("IN", "b")])));
    let listed = rig.ok("firestore.queries.list", &json!({}));
    let refused = |at: usize| &listed["queries"][at]["query"]["refused_on"];
    assert_eq!(*refused(0), json!(["standard"]));
    assert_eq!(*refused(1), json!([]));
}
