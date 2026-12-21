//! When a connection was last used, kept with it across runs of the CLI (SEC-009): each CLI run
//! is a restart of the engine, so a time seen by a later run was read from the store.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;

use end_to_end::{Google, ServiceKey, routed_machine};
use firecraft_testkit::covers;
use serde_json::json;

/// Adding and testing write the last use at once: the next run lists the time the first wrote,
/// and a test in a third run moves it on.
#[test]
fn the_last_use_is_listed_by_the_next_run() {
    covers!(E: "SEC-009");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    google.oauth.verify_with(key.public());
    let machine = routed_machine("last-use", &google);
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Demo", "environment": "staging" }),
    );
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    let when = added["connection"]["last_used"]
        .as_str()
        .unwrap()
        .to_owned();
    // Used by the test that adding runs, which ends after the connection is added.
    assert!(
        added["connection"]["added"].as_str().unwrap() <= when.as_str(),
        "{added}"
    );

    let listed = machine.connections();
    assert_eq!(listed[0]["last_used"], when.as_str(), "read from the store");

    // RFC 3339 with milliseconds sorts as text; wait for the next millisecond to see it move.
    std::thread::sleep(std::time::Duration::from_millis(5));
    let tested = machine.ok("connections.test", &json!({ "connection": id }));
    let later = tested["connection"]["last_used"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(later > when, "{later} after {when}");
    assert_eq!(machine.connections()[0]["last_used"], later.as_str());
}
