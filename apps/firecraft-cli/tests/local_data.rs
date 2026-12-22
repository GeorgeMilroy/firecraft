//! End-to-end tests, through the built CLI binary, of what FireCraft keeps for itself: known
//! names and usage counts written as a run ends (UX-026, PRD-051), saved views, layouts and the
//! workspace session (UX-359), generated IDs (UX-317), what goes with a removed connection
//! (CON-136), and the confirmations of changes that weaken a protection (SEC-131).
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

use end_to_end::{Machine, fact, failed, ok};
use firecraft_testkit::covers;
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use serde_json::{Value, json};

const ROOT: &str = "/v1/projects/demo-project/databases/(default)/documents";

/// A stand-in Firestore emulator with one collection of one document.
fn firestore() -> Server {
    Server::start(Arc::new(|request: &ReceivedRequest, _: &[u8]| {
        let path = request.path();
        if path == "/" {
            Answer::json(200, "Ok", "KC-177")
        } else if path == format!("{ROOT}:listCollectionIds") {
            Answer::json(200, r#"{"collectionIds":["users"]}"#, "KC-466")
        } else if path == format!("{ROOT}/users") {
            Answer::json(
                200,
                r#"{"documents":[{"name":"projects/demo-project/databases/(default)/documents/users/alice","fields":{},"createTime":"2026-12-19T10:15:30Z","updateTime":"2026-12-19T10:15:30Z"}]}"#,
                "KC-465",
            )
        } else {
            Answer::json(404, "{}", "KC-177")
        }
    }) as Arc<Handler>)
    .unwrap()
}

fn add_emulator(machine: &Machine, emulator: &Server, name: &str) -> String {
    machine.ok(
        "connections.add_emulator",
        &json!({
            "project_id": "demo-project",
            "name": name,
            "firestore": format!("127.0.0.1:{}", emulator.address().port()),
        }),
    )["connection"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn setting(machine: &Machine, key: &str) -> Value {
    machine.ok("settings.get", &json!({ "key": key }))["settings"][0]["value"].clone()
}

/// A connection with a name seen, a day of usage, a tab and a view with filter values.
fn fill(machine: &Machine, id: &str) {
    machine.ok("firestore.collections.list", &json!({ "connection": id }));
    machine.ok(
        "firestore.documents.list",
        &json!({ "connection": id, "collection": "users", "page_size": 10 }),
    );
    machine.ok(
        "workspace_session.save",
        &json!({ "session": { "panes": { "pane": { "tabs": [{
            "connection": id, "database": "(default)", "service": "firestore",
            "tab_type": "firestore.collection", "path": "users",
        }] } } } }),
    );
    machine.ok(
        "data_views.save",
        &json!({
            "service": "firestore", "pattern": "users", "name": "Adults",
            "view": { "view_kind": "table", "columns": "[]", "sort": "[]", "filter": "[\"age\"]", "preview": "{}" },
            "filter_values": { "connection": id, "database": "(default)", "values": "[18]" },
        }),
    );
}

/// A run writes the names it saw and the counts it made as it ends, and a later run reads them
/// (UX-026, FS-005, PRD-051).
#[test]
fn a_later_run_finds_the_names_and_the_usage_of_an_earlier_one() {
    covers!(E: "PRD-020");
    let machine = Machine::new("cli-local-data-names");
    let emulator = firestore();
    let id = add_emulator(&machine, &emulator, "Local");
    fill(&machine, &id);
    let asked = emulator.received().len();
    let names = machine.ok(
        "known_names.list",
        &json!({ "connection": id, "database": "(default)", "prefix": "us" }),
    );
    assert_eq!(names["names"][0]["path"], "users");
    let usage = machine.ok("usage.history.get", &json!({ "period": "last_7_days" }));
    // One for the listing of collections, one for the document read.
    assert_eq!(usage["emulator"]["reads"], 2, "{usage}");
    assert_eq!(usage["billed"]["reads"], 0);
    assert_eq!(emulator.received().len(), asked, "no request was sent");
    let refused = machine.fails("usage.history.clear", &json!({}));
    assert_eq!(fact(&refused, "confirm"), Some(&json!("usage_history")));
    machine.confirmed("usage.history.clear", &json!({}), "usage_history");
    let usage = machine.ok("usage.history.get", &json!({ "period": "last_7_days" }));
    assert_eq!(usage["emulator"]["reads"], 0);
}

/// Saved views, layouts, the session and the generated IDs each have their command in the CLI
/// (PRD-020), and what is saved is there in the next run.
#[test]
fn saved_views_layouts_the_session_and_ids_run_from_the_cli() {
    covers!(E: "PRD-020", "UX-024");
    let machine = Machine::new("cli-local-data-views");
    let emulator = firestore();
    let id = add_emulator(&machine, &emulator, "Local");
    fill(&machine, &id);
    let of = json!({ "service": "firestore", "pattern": "users" });
    let listed = machine.ok("data_views.list", &of);
    assert_eq!(listed["views"][0]["name"], "Adults");
    assert_eq!(listed["views"][0]["filter_values_withheld"], true);
    let named = json!({ "service": "firestore", "pattern": "users", "name": "Adults" });
    let refused = machine.fails("data_views.delete", &named);
    assert_eq!(fact(&refused, "confirm_with"), Some(&json!("view_name")));
    machine.confirmed("data_views.delete", &named, "Adults");
    assert_eq!(machine.ok("data_views.list", &of)["views"], json!([]));

    let layout = json!({ "columns": "[1]", "preview": "{}" });
    machine.ok(
        "data_views.layouts.save",
        &json!({ "service": "firestore", "pattern": "users", "layout": layout }),
    );
    assert_eq!(machine.ok("data_views.layouts.get", &of)["layout"], layout);

    let session = machine.ok("workspace_session.get", &json!({}));
    assert_eq!(
        session["session"]["panes"]["pane"]["tabs"][0]["connection"],
        id
    );

    let made = machine.ok("utilities.ids.generate", &json!({ "kind": "uuid_v4" }));
    assert_eq!(made["value"].as_str().unwrap().len(), 36);
    let refused = machine.fails(
        "utilities.ids.generate",
        &json!({ "kind": "integer", "min": 2, "max": 1 }),
    );
    assert_eq!(refused["code"], "utilities.ids.range_invalid");
}

/// A removed connection leaves none of what was saved for it, and `deleteActivity` is a
/// parameter of the removal (CON-136).
#[test]
fn a_removed_connection_leaves_nothing_saved_for_it() {
    covers!(E: "CON-136");
    for delete_activity in [false, true] {
        let machine = Machine::new("cli-local-data-removal");
        let emulator = firestore();
        let id = add_emulator(&machine, &emulator, "Goes");
        fill(&machine, &id);
        assert!(machine.records("known_names") > 0);
        assert_eq!(machine.records("usage_history"), 1);
        let params = json!({ "connection": id, "deleteActivity": delete_activity });
        let refused = machine.fails("connections.remove", &params);
        assert_eq!(fact(&refused, "undo_lost"), Some(&json!(0)));
        assert_eq!(
            fact(&refused, "deletes_activity"),
            Some(&json!(delete_activity))
        );
        machine.confirmed("connections.remove", &params, "Goes");
        assert_eq!(machine.records("known_names"), 0);
        assert_eq!(machine.records("usage_history"), 0);
        let session = machine.ok("workspace_session.get", &json!({}));
        assert_eq!(session["session"]["panes"]["pane"]["tabs"], json!([]));
        let views = machine.ok(
            "data_views.list",
            &json!({ "service": "firestore", "pattern": "users" }),
        );
        assert_eq!(views["views"][0]["name"], "Adults");
        assert_eq!(views["views"][0]["filter_values_withheld"], false);
    }
}

/// `settings.set` of `retention.activity_days` to 1, and `connections.update` that changes a
/// tag from Production to Development, fail without `--confirm` and change nothing; a reset of
/// several such settings takes one `--confirm` for each (SEC-131).
#[test]
fn a_change_that_weakens_a_protection_needs_its_confirmation() {
    covers!(E: "SEC-131", "SEC-059");
    let machine = Machine::new("cli-local-data-confirmations");
    let shorter = json!({ "key": "retention.activity_days", "value": 1 });
    let refused = machine.fails("settings.set", &shorter);
    assert_eq!(refused["code"], "command.confirmation_required");
    assert_eq!(
        fact(&refused, "confirm"),
        Some(&json!("retention.activity_days"))
    );
    assert_eq!(setting(&machine, "retention.activity_days"), 30);
    machine.confirmed("settings.set", &shorter, "retention.activity_days");
    assert_eq!(setting(&machine, "retention.activity_days"), 1);
    machine.confirmed(
        "settings.set",
        &json!({ "key": "retention.known_names_days", "value": 7 }),
        "retention.known_names_days",
    );
    let refused = failed(&machine.cli(&["run", "settings.reset"]));
    let missing: Vec<&Value> = refused["facts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|fact| fact["name"] == "confirm")
        .map(|fact| &fact["value"])
        .collect();
    assert_eq!(
        missing,
        ["retention.activity_days", "retention.known_names_days"]
    );
    ok(&machine.cli(&[
        "run",
        "settings.reset",
        "--confirm",
        "retention.known_names_days",
        "--confirm",
        "retention.activity_days",
    ]));
    assert_eq!(setting(&machine, "retention.activity_days"), 30);

    let key = end_to_end::ServiceKey::new("cli-local-data-confirmations");
    let id = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Shop", "environment": "production" }),
    )["connection"]["id"]
        .clone();
    let change = json!({ "connection": id, "environment": "development" });
    let refused = machine.fails("connections.update", &change);
    assert_eq!(refused["code"], "command.confirmation_required");
    assert_eq!(
        fact(&refused, "confirm_with"),
        Some(&json!("connection_name"))
    );
    assert_eq!(machine.connections()[0]["environment"], "production");
    machine.confirmed("connections.update", &change, "Shop");
    assert_eq!(machine.connections()[0]["environment"], "development");
}
