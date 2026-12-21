//! Without a network (PRD-017): every Google host of the test routing points at a loopback port
//! where nothing listens, so every connection is refused as it is on a machine without a network.
//! The local data stays at hand through the CLI, and a remote operation fails with the category
//! and the code of its cause.
//!
//! The desktop app's own start without a network is its self-test's, which these tests do not
//! start.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;

use end_to_end::{Google, Machine, ServiceKey, routed_machine};
use firecraft_ports::routing::RoutingTable;
use firecraft_testkit::covers;
use firecraft_testkit::standins::apis::Probe;
use serde_json::{Value, json};

/// Every Google host, routed to a loopback port where nothing listens.
fn nowhere() -> RoutingTable {
    let closed = firecraft_testkit::loopback_listener()
        .unwrap()
        .local_addr()
        .unwrap();
    let mut hosts: Vec<&str> = Probe::ALL.iter().map(|probe| probe.host()).collect();
    hosts.push("oauth2.googleapis.com");
    hosts.sort_unstable();
    hosts.dedup();
    hosts.into_iter().fold(RoutingTable::new(), |table, host| {
        table.with_route(host, closed).unwrap()
    })
}

fn setting(machine: &Machine, key: &str) -> Value {
    machine.ok("settings.get", &json!({}))["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setting| setting["key"] == key)
        .unwrap_or_else(|| panic!("no setting {key}"))["value"]
        .clone()
}

/// A connection and a client saved while online; then, offline, the connections, the accounts
/// and the settings are listed, a setting is changed, the settings are exported and imported,
/// and every remote operation fails with the network as its cause: the connection test service
/// by service, and the project listing.
#[test]
fn local_data_stays_at_hand_and_remote_operations_name_the_network() {
    covers!(E: "PRD-017");
    let google = Google::start();
    let key = ServiceKey::new("offline");
    google.oauth.verify_with(key.public());
    let mut machine = routed_machine("offline", &google);
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Offline", "environment": "development" }),
    );
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    machine.ok(
        "connections.google_client.set",
        &json!({
            "name": "Client",
            "client_id": "123-standin.apps.googleusercontent.com",
            "secret": "standin-secret",
        }),
    );
    let received = google.requests();

    machine.route(&nowhere());
    let listed = machine.connections();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], id.as_str());
    assert_eq!(
        machine.ok("connections.google_client.list", &json!({}))["clients"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    machine.ok("connections.google_account.list", &json!({}));
    machine.ok(
        "settings.set",
        &json!({ "key": "appearance.theme", "value": "dark" }),
    );
    assert_eq!(setting(&machine, "appearance.theme"), "dark");
    let exported = machine.ok("settings.export", &json!({}));
    let contents = exported["contents"].as_str().unwrap().to_owned();
    machine.ok(
        "settings.set",
        &json!({ "key": "appearance.theme", "value": "light" }),
    );
    machine.ok(
        "settings.import",
        &json!({ "contents": contents, "sections": ["settings"], "apply": true }),
    );
    assert_eq!(setting(&machine, "appearance.theme"), "dark");
    machine.ok(
        "connections.update",
        &json!({ "connection": id, "notes": "changed offline" }),
    );
    assert_eq!(machine.connections()[0]["notes"], "changed offline");
    machine.ok("data.summary", &json!({}));

    let tested = machine.ok("connections.test", &json!({ "connection": id }));
    for service in tested["test"]["services"].as_array().unwrap() {
        assert_eq!(service["outcome"], "failed", "{service}");
        assert_eq!(service["category"], "network", "{service}");
        assert_eq!(service["code"], "network.connect", "{service}");
    }
    let projects = machine.fails("projects.list", &json!({ "connection": id }));
    assert_eq!(projects["category"], "network", "{projects}");
    assert_eq!(projects["code"], "network.connect", "{projects}");
    assert_eq!(google.requests(), received, "nothing reached a stand-in");
}
