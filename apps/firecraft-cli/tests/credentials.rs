//! Connections and their credentials end to end through the built CLI binary: removing a
//! connection drops its tokens and, with its last user, its key (CON-054, SEC-007); removing a
//! credential takes every connection that uses it (CON-109); and several connections of every
//! kind live side by side (PRD-012).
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

use std::sync::Arc;

use end_to_end::{Google, ServiceKey, assert_nowhere, fact, routed_machine};
use firecraft_testkit::covers;
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use serde_json::{Value, json};

fn add_key(machine: &end_to_end::Machine, key: &ServiceKey, name: &str) -> String {
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": name, "environment": "development" }),
    );
    assert_eq!(added["connection"]["state"]["state"], "ready", "{added}");
    added["connection"]["id"].as_str().unwrap().to_owned()
}

fn view<'a>(listed: &'a [Value], id: &str) -> &'a Value {
    listed
        .iter()
        .find(|view| view["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))
}

/// A removed connection's tokens are gone at once: a command naming it afterwards asks the
/// token endpoint for nothing and cannot act, while the twin that shares its key still asks for
/// a token of its own (CON-054).
#[test]
fn removing_a_connection_discards_its_tokens_at_once() {
    covers!(E: "CON-054");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    google.oauth.verify_with(key.public());
    let machine = routed_machine("cli-remove-tokens", &google);
    let id = add_key(&machine, &key, "Demo development");
    let twin = machine.ok(
        "connections.duplicate",
        &json!({ "connection": id, "name": "Demo twin" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(machine.records("credentials"), 1, "the twin shares the key");

    let removed = machine.confirmed(
        "connections.remove",
        &json!({ "connection": id }),
        "Demo development",
    );
    assert_eq!(removed["removed"], id.as_str());
    assert_eq!(removed["credential_destroyed"], false, "the twin uses it");

    let tokens = google.token_requests();
    let sent = google.requests();
    let gone = machine.fails("connections.test", &json!({ "connection": id }));
    assert_eq!(gone["category"], "not_found", "{gone}");
    let write = machine.fails("testkit.probes.write", &json!({ "connection": id }));
    assert_eq!(write["code"], "safety.unknown_connection", "{write}");
    assert_eq!(google.token_requests(), tokens, "no token was asked for");
    assert_eq!(google.requests(), sent, "nothing was sent");

    let tested = machine.ok("connections.test", &json!({ "connection": twin }));
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
    assert!(google.token_requests() > tokens);
}

/// Removing the last connection of a key deletes the key; it is found in no form under the store
/// directory, and the credentials family is empty (SEC-007, CON-054).
#[test]
fn removing_the_last_connection_of_a_key_deletes_the_key() {
    covers!(E: "SEC-007", "CON-054");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    google.oauth.verify_with(key.public());
    let machine = routed_machine("cli-remove-last", &google);
    let id = add_key(&machine, &key, "Demo development");
    let twin = machine.ok(
        "connections.duplicate",
        &json!({ "connection": id, "name": "Demo twin" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let first = machine.confirmed(
        "connections.remove",
        &json!({ "connection": id }),
        "Demo development",
    );
    assert_eq!(first["credential_destroyed"], false);
    assert_eq!(machine.records("credentials"), 1);

    let last = machine.confirmed(
        "connections.remove",
        &json!({ "connection": twin }),
        "Demo twin",
    );
    assert_eq!(last["credential_destroyed"], true, "{last}");
    assert_eq!(machine.records("credentials"), 0);
    assert_eq!(machine.connections(), Vec::<Value>::new());
    assert_nowhere(&machine.data(), &key.forms());
}

/// Removing a credential removes every connection that uses it, in one confirmed action whose
/// refusal says how many connections go and that the credential is destroyed (CON-109, SEC-007).
/// A pasted token shared by a duplicate is held only while the process that was given it runs,
/// which for the CLI ends with the command; that sentence of CON-109 is the interface's to show.
#[test]
fn removing_a_credential_removes_every_connection_that_uses_it() {
    covers!(E: "CON-109", "SEC-007");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    let other = ServiceKey::new("reader");
    google.oauth.verify_with(key.public());
    let machine = routed_machine("cli-remove-credential", &google);
    let id = add_key(&machine, &key, "Demo development");
    for name in ["Demo twin", "Demo second twin"] {
        machine.ok(
            "connections.duplicate",
            &json!({ "connection": id, "name": name }),
        );
    }
    // A connection of another key, which stays.
    let kept = machine.ok(
        "connections.add_service_account",
        &json!({ "key": other.file(), "name": "Other key", "environment": "staging" }),
    );
    let kept = kept["connection"]["id"].as_str().unwrap().to_owned();
    assert_eq!(machine.records("credentials"), 2);

    let refused = end_to_end::failed(&machine.run(
        "connections.remove_credential",
        &json!({ "connection": id }),
        None,
    ));
    assert_eq!(refused["code"], "command.confirmation_required");
    assert_eq!(fact(&refused, "connections"), Some(&json!(3)), "{refused}");
    assert_eq!(fact(&refused, "credential_destroyed"), Some(&json!(true)));
    assert_eq!(machine.connections().len(), 4, "nothing was removed");

    machine.confirmed(
        "connections.remove_credential",
        &json!({ "connection": id }),
        "Demo development",
    );
    let listed = machine.connections();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["id"], kept.as_str());
    assert_eq!(machine.records("credentials"), 1);
    assert_nowhere(&machine.data(), &key.forms());
}

/// An emulator that answers as Firestore does (KC-177).
fn firestore_emulator() -> Server {
    Server::start(Arc::new(|request: &ReceivedRequest, _: &[u8]| {
        if request.path() == "/" {
            Answer::json(200, "Ok", "KC-177")
        } else {
            Answer::json(404, "{}", "KC-177")
        }
    }) as Arc<Handler>)
    .unwrap()
}

/// Two keys, a pasted token and an emulator connection at once: each is listed, tested with its
/// own credential and removed without touching the others (PRD-012).
#[test]
fn several_connections_at_once() {
    covers!(E: "PRD-012");
    let google = Google::start();
    let first = ServiceKey::new("deploy");
    let second = ServiceKey::new("reader");
    let machine = routed_machine("cli-several", &google);
    let emulator = firestore_emulator();
    let mut ids = vec![
        add_key(&machine, &first, "First key"),
        add_key(&machine, &second, "Second key"),
    ];
    let pasted = machine.ok(
        "connections.add_access_token",
        &json!({
            "token": "synthetic-pasted-token",
            "project_id": "demo-other-project",
            "name": "Pasted",
            "environment": "staging",
        }),
    );
    ids.push(pasted["connection"]["id"].as_str().unwrap().to_owned());
    let local = machine.ok(
        "connections.add_emulator",
        &json!({
            "project_id": "demo-project",
            "name": "Local",
            "firestore": format!("127.0.0.1:{}", emulator.address().port()),
        }),
    );
    ids.push(local["connection"]["id"].as_str().unwrap().to_owned());

    let listed = machine.connections();
    assert_eq!(listed.len(), 4);
    let methods: Vec<&str> = ids
        .iter()
        .map(|id| view(&listed, id)["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "service_account_key",
            "service_account_key",
            "pasted_token",
            "emulator"
        ]
    );
    assert_eq!(machine.records("credentials"), 2, "one key each");

    // Each is tested with its own credential: the keys sign as their own accounts.
    for id in &ids[..2] {
        let tested = machine.ok("connections.test", &json!({ "connection": id }));
        assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
    }
    let issuers: std::collections::BTreeSet<String> = google
        .oauth
        .assertions()
        .iter()
        .filter_map(|assertion| assertion.claim("iss").map(str::to_owned))
        .collect();
    assert_eq!(
        issuers,
        [first.account.clone(), second.account.clone()]
            .into_iter()
            .collect()
    );
    let tested = machine.ok("connections.test", &json!({ "connection": ids[3] }));
    for report in tested["test"]["emulators"].as_array().unwrap() {
        assert_eq!(report["outcome"], "reachable", "{report}");
    }
    // The pasted token was not kept, so its connection asks for it, and the others do not.
    let listed = machine.connections();
    assert_eq!(
        view(&listed, &ids[2])["state"]["state"],
        "credential_needed"
    );
    assert_eq!(view(&listed, &ids[0])["state"]["state"], "ready");

    // Removed one by one, each leaves the others as they were.
    let names = ["First key", "Second key", "Pasted", "Local"];
    for (index, (id, name)) in ids.iter().zip(names).enumerate() {
        machine.confirmed("connections.remove", &json!({ "connection": id }), name);
        let left = machine.connections();
        assert_eq!(left.len(), ids.len() - index - 1);
        for other in &ids[index + 1..] {
            assert_eq!(view(&left, other)["id"], other.as_str());
        }
    }
    assert_eq!(machine.records("credentials"), 0);
    assert_nowhere(&machine.data(), &first.forms());
    assert_nowhere(&machine.data(), &second.forms());
}
