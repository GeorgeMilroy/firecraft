//! A connection's resources through the built CLI binary: a resource added by hand is confirmed
//! by its name and kept (CON-042), a read-only mark refuses a write to its resource before
//! anything is sent, and the mark is removed only with the resource's name (SEC-110).
//!
//! Every request goes to the test kit's stand-ins on loopback, and the store is in the test's own
//! folder (see `end_to_end`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;

use end_to_end::{Google, Machine, fact, routed_machine};
use firecraft_testkit::covers;
use serde_json::{Value, json};

fn add_pasted(machine: &Machine) -> String {
    let added = machine.ok(
        "connections.add_access_token",
        &json!({
            "token": "synthetic-pasted-token",
            "project_id": "demo-project",
            "name": "Demo staging",
            "environment": "staging",
        }),
    );
    added["connection"]["id"].as_str().unwrap().to_owned()
}

fn resources(machine: &Machine) -> Value {
    machine.connections()[0]["resources"].clone()
}

/// An instance and a bucket are added only once their address or name is typed back, as the
/// statement that they may belong to another project asks; both are then listed and kept, and a
/// resource that was not added by hand cannot be removed (CON-042).
#[test]
fn a_resource_is_added_with_its_name_typed_back() {
    covers!(E: "SEC-110");
    let google = Google::start();
    let machine = routed_machine("cli-resources-add", &google);
    let id = add_pasted(&machine);
    let host = "demo-db.europe-west1.firebasedatabase.app";
    let address = format!("https://{host}");
    let instance = json!({ "connection": id, "kind": "database_instance", "name": address });

    let refused = machine.fails("connections.resources.add", &instance);
    assert_eq!(
        refused["code"], "command.confirmation_required",
        "{refused}"
    );
    assert_eq!(
        fact(&refused, "confirm_with"),
        Some(&json!(["instance_host"]))
    );
    assert_eq!(resources(&machine), json!([]), "nothing was added");

    let wrong = machine.run("connections.resources.add", &instance, Some(&address));
    assert_eq!(wrong.status.code(), Some(1));
    assert_eq!(resources(&machine), json!([]), "nothing was added");

    let added = machine.confirmed("connections.resources.add", &instance, host);
    assert_eq!(added["changed"], true, "{added}");
    let bucket = json!({ "connection": id, "kind": "bucket", "name": "demo-bucket" });
    machine.confirmed("connections.resources.add", &bucket, "demo-bucket");
    assert_eq!(
        resources(&machine),
        json!([
            { "kind": "database_instance", "name": "demo-db", "added_by_hand": true, "read_only": false },
            { "kind": "bucket", "name": "demo-bucket", "added_by_hand": true, "read_only": false },
        ])
    );

    let again = machine.fails("connections.resources.add", &bucket);
    assert_eq!(
        again["code"], "connections.resources.already_added",
        "{again}"
    );

    let removed = machine.ok("connections.resources.remove", &bucket);
    assert_eq!(removed["changed"], true, "{removed}");
    let missing = machine.fails("connections.resources.remove", &bucket);
    assert_eq!(
        missing["code"], "connections.resources.not_added",
        "{missing}"
    );
    assert_eq!(resources(&machine).as_array().unwrap().len(), 1);
}

/// A read-only mark on a resource refuses a write that names it, through the test kit's write
/// command, before anything is sent; a write to another resource passes; the mark and the
/// resource are removed only with the resource's name (SEC-110, SEC-050).
#[test]
fn a_marked_resource_refuses_writes_and_is_unmarked_only_with_its_name() {
    covers!(E: "SEC-110", "SEC-050");
    let google = Google::start();
    let machine = routed_machine("cli-resources-mark", &google);
    let id = add_pasted(&machine);
    let bucket = json!({ "connection": id, "kind": "bucket", "name": "demo-bucket" });
    machine.confirmed("connections.resources.add", &bucket, "demo-bucket");

    let mark = |read_only: bool| json!({ "connection": id, "kind": "bucket", "name": "demo-bucket", "read_only": read_only });
    let set = machine.ok("connections.read_only_marks.set", &mark(true));
    assert_eq!(set["changed"], true, "{set}");
    assert_eq!(resources(&machine)[0]["read_only"], true);

    let sent = google.requests();
    let write =
        |name: &str| json!({ "connection": id, "resource": { "kind": "bucket", "name": name } });
    let refused = machine.fails("testkit.probes.write", &write("demo-bucket"));
    assert_eq!(refused["code"], "safety.read_only", "{refused}");
    assert_eq!(refused["category"], "permission", "{refused}");
    assert_eq!(fact(&refused, "rule"), Some(&json!("read_only_resource")));
    assert_eq!(fact(&refused, "resource_kind"), Some(&json!("bucket")));
    assert_eq!(google.requests(), sent, "the refused write sent nothing");
    let other = machine.ok("testkit.probes.write", &write("other-bucket"));
    assert_eq!(other["runs"], 1, "{other}");

    let unmark = machine.fails("connections.read_only_marks.set", &mark(false));
    assert_eq!(unmark["code"], "command.confirmation_required", "{unmark}");
    assert_eq!(
        fact(&unmark, "confirm_with"),
        Some(&json!(["resource_name"]))
    );
    assert!(!unmark.to_string().contains("demo-bucket"), "{unmark}");
    assert_eq!(
        resources(&machine)[0]["read_only"],
        true,
        "the mark is kept"
    );

    let remove = machine.fails("connections.resources.remove", &bucket);
    assert_eq!(remove["code"], "command.confirmation_required", "{remove}");
    assert_eq!(
        fact(&remove, "confirm_with"),
        Some(&json!(["resource_name"]))
    );
    assert_eq!(
        resources(&machine)[0]["read_only"],
        true,
        "nothing was removed"
    );

    let removed = machine.confirmed("connections.resources.remove", &bucket, "demo-bucket");
    assert_eq!(removed["changed"], true, "{removed}");
    assert_eq!(resources(&machine), json!([]));
    let passes = machine.ok("testkit.probes.write", &write("demo-bucket"));
    assert_eq!(passes["runs"], 1, "the mark went with its resource");
}

/// Marking a resource that is already marked changes nothing and asks for nothing.
#[test]
fn a_mark_set_twice_changes_nothing() {
    covers!(E: "SEC-110");
    let google = Google::start();
    let machine = routed_machine("cli-resources-mark-twice", &google);
    let id = add_pasted(&machine);
    let mark = json!({ "connection": id, "kind": "firestore_database", "name": "(default)", "read_only": true });
    assert_eq!(
        machine.ok("connections.read_only_marks.set", &mark)["changed"],
        true
    );
    assert_eq!(
        machine.ok("connections.read_only_marks.set", &mark)["changed"],
        false
    );
}
