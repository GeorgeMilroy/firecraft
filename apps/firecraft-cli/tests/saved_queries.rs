//! End-to-end tests, through the built CLI binary, of the saved queries and the query history
//! (FS-055, FS-056, PRD-020): a query run and recorded, saved from the history, listed, renamed,
//! exported to a file, imported and run again by its ID, each deletion with its confirmation
//! (SEC-124). Every command is a run of its own, so what one saves the next one reads.
//!
//! These run only on a build with the test-only `testkit` feature.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;

use std::sync::Arc;

use end_to_end::{Machine, fact};
use firecraft_testkit::covers;
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use serde_json::{Value, json};

const ROOT: &str = "/v1/projects/demo-project/databases/(default)/documents";

/// A stand-in Firestore emulator that answers a query of the orders of `users/alice` with one
/// document.
fn firestore() -> Server {
    Server::start(Arc::new(|request: &ReceivedRequest, _: &[u8]| {
        let path = request.path();
        if path == "/" {
            Answer::json(200, "Ok", "KC-177")
        } else if path == format!("{ROOT}/users/alice:runQuery") {
            Answer::json(
                200,
                r#"[{"document":{"name":"projects/demo-project/databases/(default)/documents/users/alice/orders/o1","fields":{"total":{"integerValue":"7"}},"createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"},"readTime":"2026-12-19T10:00:01Z"}]"#,
                "KC-467",
            )
        } else {
            Answer::json(404, "{}", "KC-177")
        }
    }) as Arc<Handler>)
    .unwrap()
}

fn connection(machine: &Machine, emulator: &Server) -> String {
    machine.ok(
        "connections.add_emulator",
        &json!({
            "project_id": "demo-project",
            "name": "Local",
            "firestore": format!("127.0.0.1:{}", emulator.address().port()),
        }),
    )["connection"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The lines a streamed command prints: its partial results, then its result.
fn lines(machine: &Machine, id: &str, params: &Value) -> Vec<Value> {
    let output = machine.run(id, params, None);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn orders() -> Value {
    json!({
        "firecraft": "query", "formatVersion": 1, "parent": "users/{uid}",
        "structuredQuery": {
            "from": [{"collectionId": "orders"}],
            "where": {"fieldFilter": {"field": {"fieldPath": "total"}, "op": "GREATER_THAN",
                                      "value": {"$parameter": "least"}}},
        },
        "parameters": [{"name": "least", "type": "integerValue"}],
    })
}

/// A run becomes an entry of the history only when the call says so, the entry a saved query, and
/// the saved query a file and a run (FS-055, FS-056).
#[test]
fn a_query_goes_from_the_history_to_a_saved_query_and_a_file() {
    covers!(E: "PRD-020", "QA-051");
    let machine = Machine::new("cli-saved-queries");
    let emulator = firestore();
    let id = connection(&machine, &emulator);
    let answers = json!({
        "values": {"least": {"integerValue": "3"}}, "wildcards": {"uid": "alice"},
    });
    let mut run = json!({"connection": id, "query": orders(), "answers": answers});
    lines(&machine, "firestore.documents.query", &run);
    assert_eq!(machine.ok("firestore.history.list", &json!({}))["total"], 0);
    run["recordHistory"] = json!(true);
    lines(&machine, "firestore.documents.query", &run);
    let listed = machine.ok("firestore.history.list", &json!({"connection": id}));
    assert_eq!(listed["total"], 1, "written before the run ended");
    let entry = listed["entries"][0]["entry"].clone();
    let got = machine.ok("firestore.history.get", &json!({"entry": entry}));
    assert_eq!(got["answers"]["wildcards"]["uid"], "alice");

    let saved = machine.ok(
        "firestore.queries.save",
        &json!({"history": entry, "name": "Orders", "folder": "Shop"}),
    );
    let saved = json!({"id": saved["id"]});
    let shown = machine.ok("firestore.queries.get", &saved);
    assert_eq!(shown["saved"]["query"]["needs_answers"], true);
    let copy = machine.ok(
        "firestore.queries.duplicate",
        &json!({"id": saved["id"], "name": "Orders 2"}),
    );
    let file = machine.ok("firestore.queries.export", &saved)["contents"].clone();
    let imported = lines(
        &machine,
        "firestore.queries.import",
        &json!({"contents": file, "name": "From a file", "scope": "all"}),
    );
    assert_eq!(imported.last().unwrap()["replaced"], false);
    let ran = lines(
        &machine,
        "firestore.queries.run",
        &json!({"id": saved["id"], "answers": got["answers"]}),
    );
    assert_eq!(ran.len(), 2);
    assert_eq!(ran[0]["document"]["data"]["total"], 7);
    assert_eq!(ran[1]["page"]["received"], 1);

    let moved = machine.ok(
        "firestore.query_folders.move",
        &json!({"folder": "Shop", "to": "Old/Shop"}),
    );
    assert_eq!(moved["moved"], 2);
    let refused = machine.fails("firestore.queries.delete", &json!({"id": copy["id"]}));
    assert_eq!(fact(&refused, "confirm_with"), Some(&json!(["query_name"])));
    machine.confirmed(
        "firestore.queries.delete",
        &json!({"id": copy["id"]}),
        "Orders 2",
    );
    let folder = json!({"folder": "Old"});
    let refused = machine.fails("firestore.query_folders.delete", &folder);
    assert_eq!(
        fact(&refused, "confirm_with"),
        Some(&json!(["folder_name"]))
    );
    machine.confirmed("firestore.query_folders.delete", &folder, "Old");
    let left = machine.ok("firestore.queries.list", &json!({}));
    assert_eq!(left["queries"][0]["name"], "From a file");
    assert_eq!(left["total"], 1);
}

/// What is saved goes to a settings file, which is shown before it is brought in and needs a choice
/// for a query that is saved already (FS-058).
#[test]
fn the_saved_queries_go_to_a_settings_file_and_come_back() {
    covers!(E: "PRD-020", "QA-051");
    let machine = Machine::new("cli-query-files");
    let first = machine.ok(
        "firestore.queries.save",
        &json!({"query": orders(), "name": "Orders", "folder": "Shop", "scope": "all"}),
    );
    let exported = machine.ok("firestore.query_files.export", &json!({}));
    assert_eq!(exported["queries"], 1);
    let file = exported["contents"].clone();

    let shown = machine.ok("firestore.query_files.import", &json!({"contents": file}));
    assert_eq!(shown["applied"], false);
    assert_eq!(shown["queries"]["existing"], 1);
    let refused = machine.fails(
        "firestore.query_files.import",
        &json!({"contents": file, "apply": true}),
    );
    assert_eq!(refused["code"], "queries.import_choice_missing");
    let copied = machine.ok(
        "firestore.query_files.import",
        &json!({"contents": file, "apply": true, "queries": {"existing": "copy"}}),
    );
    assert_eq!(copied["queries"]["copied"], 1);

    let listed = machine.ok("firestore.queries.list", &json!({}));
    let saved = listed["queries"].as_array().unwrap();
    assert_eq!(
        saved.len(),
        2,
        "the shown and the refused import saved nothing"
    );
    assert!(saved.iter().any(|query| query["id"] == first["id"]));
}

/// A settings file holds the saved queries once they are asked for, and brings them to another
/// installation with the settings (LOC-040, LOC-045).
#[test]
fn the_saved_queries_go_with_the_settings_to_another_installation() {
    covers!(E: "LOC-040", "LOC-045");
    let first = Machine::new("cli-settings-queries");
    first.ok(
        "firestore.queries.save",
        &json!({"query": orders(), "name": "Orders", "scope": "all"}),
    );
    let without = first.ok("settings.export", &json!({}));
    assert_eq!(without["not_chosen"], json!(["savedQueries"]));
    let sections = json!(["settings", "connections", "savedQueries"]);
    let exported = first.ok("settings.export", &json!({"sections": sections}));
    assert_eq!(exported["queries"], 1);

    let second = Machine::new("cli-settings-queries-second");
    let mut params = json!({"contents": exported["contents"], "sections": sections});
    let shown = second.ok("settings.import", &params);
    assert_eq!(shown["queries"]["added"], 1);
    let none = second.ok("firestore.queries.list", &json!({}));
    assert_eq!(none["total"], 0, "shown is not applied");
    params["apply"] = json!(true);
    second.ok("settings.import", &params);
    let listed = second.ok("firestore.queries.list", &json!({}));
    assert_eq!(listed["queries"][0]["name"], "Orders");
}

/// Clearing the history needs its confirmation in the CLI, and a text that is no query is refused
/// with its parts on standard output (SEC-124, FS-210).
#[test]
fn the_history_is_cleared_only_once_confirmed() {
    covers!(E: "SEC-124", "QA-051");
    let machine = Machine::new("cli-query-history");
    let emulator = firestore();
    let id = connection(&machine, &emulator);
    for least in ["1", "2", "3"] {
        let answers = json!({
            "values": {"least": {"integerValue": least}}, "wildcards": {"uid": "alice"},
        });
        lines(
            &machine,
            "firestore.documents.query",
            &json!({
                "connection": id, "query": orders(), "answers": answers, "recordHistory": true,
            }),
        );
    }
    let newest = machine.ok("firestore.history.list", &json!({"limit": 1}));
    let entry = json!({"entry": newest["entries"][0]["entry"]});
    let refused = machine.fails("firestore.history.delete", &entry);
    assert_eq!(
        fact(&refused, "confirm_with"),
        Some(&json!(["history_entry"]))
    );
    machine.confirmed(
        "firestore.history.delete",
        &entry,
        &entry["entry"].to_string(),
    );
    let refused = machine.fails("firestore.history.clear", &json!({"connection": id}));
    assert_eq!(fact(&refused, "entries"), Some(&json!(2)));
    assert_eq!(
        machine.ok("firestore.history.list", &json!({}))["total"],
        2,
        "nothing was deleted without the confirmation"
    );
    machine.confirmed(
        "firestore.history.clear",
        &json!({"connection": id}),
        "Local",
    );
    let refused = machine.fails("firestore.history.clear", &json!({}));
    assert_eq!(fact(&refused, "confirm"), Some(&json!(["query_history"])));
    machine.confirmed("firestore.history.clear", &json!({}), "query_history");

    let output = machine.run(
        "firestore.queries.import",
        &json!({"contents": "{\"firecraft\":\"query\"}", "name": "x", "scope": "all"}),
        None,
    );
    assert_eq!(output.status.code(), Some(1));
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["error"]["code"], "queries.paste_invalid");
    let refusal: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(refusal["refusal"]["parts"][0]["rule"], "missing");
}
