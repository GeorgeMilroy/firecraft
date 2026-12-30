//! What the screens asked of the engine about connections: the refused setting named, a new
//! credential checked before it replaces the old one, and the connections that go with a
//! credential read before its removal is confirmed.

use firecraft_model::{Category, Error};
use firecraft_ports::fakes::FakeSigner;
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{ACCOUNT, OTHER_ACCOUNT, Rig, code, id_of, key_file, rig};
use crate::CONFIRMATION_REQUIRED;

fn setting_of(result: Result<Value, Error>) -> Option<&'static str> {
    let error = result.unwrap_err();
    assert_eq!(error.code().as_str(), "connections.setting_invalid");
    error.fact("setting").and_then(|value| value.as_text())
}

/// The database opened first is typed as an ID that a database can have (SEC-128): any other would
/// open nowhere, and one could look like another.
#[test]
fn a_default_database_that_none_can_be_is_refused_with_the_rule() {
    covers!("SEC-128");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let set = |database: &str| {
        let params = json!({ "connection": id, "default_database": database });
        rig.run("connections.update", &params)
    };
    set("orders").unwrap();
    for (database, rule) in [
        ("orders\u{fe0f}", "database_id_character"),
        ("orders□", "database_id_character"),
        ("Not A DB", "database_id_character"),
        ("abc", "database_id_length"),
        ("orders\u{200b}", "hidden_character"),
    ] {
        let refused = set(database).unwrap_err();
        let fact = |name| refused.fact(name).and_then(|fact| fact.as_text());
        assert_eq!(refused.code().as_str(), "connections.setting_invalid");
        assert_eq!(fact("setting"), Some("default_database"), "{database:?}");
        assert_eq!(fact("rule"), Some(rule), "{database:?}");
        assert_eq!(rig.list()[0]["default_database"], "orders");
    }
    set("(default)").unwrap();
}

/// A refused setting names itself by its parameter, a fixed identifier, so that the interface
/// can say which of several changed settings was refused; the value given is never in the error.
#[test]
fn a_refused_setting_names_itself() {
    covers!("CON-061", "ARC-081");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    for (params, setting) in [
        (json!({ "connection": id, "colour": 9 }), "colour"),
        (
            json!({ "connection": id, "request_concurrency": 0 }),
            "request_concurrency",
        ),
        (
            json!({ "connection": id, "request_concurrency": 65 }),
            "request_concurrency",
        ),
        (json!({ "connection": id, "name": " " }), "name"),
        (
            json!({ "connection": id, "default_database": "" }),
            "default_database",
        ),
        (
            json!({ "connection": id, "quota_project": {"kind": "none"} }),
            "quota_project",
        ),
        // Several changed: the one refused is named.
        (
            json!({ "connection": id, "name": "Fine", "colour": 2, "request_concurrency": 99 }),
            "request_concurrency",
        ),
    ] {
        assert_eq!(
            setting_of(rig.run("connections.update", &params)),
            Some(setting),
            "{params}"
        );
    }
    assert_eq!(rig.list()[0]["name"], "demo-project", "nothing was changed");
    assert_eq!(
        setting_of(rig.run(
            "connections.duplicate",
            &json!({ "connection": id, "name": "" })
        )),
        Some("name")
    );
    assert_eq!(
        setting_of(rig.run(
            "connections.arrange",
            &json!({ "order": [{ "connection": id, "group": "  " }] })
        )),
        Some("group")
    );
}

/// The connection that holds a key of `account`, with the given seed.
fn key_connection(rig: &Rig, name: &str) -> String {
    id_of(&rig.add_key(&json!({ "name": name })))
}

/// A new credential is checked before it replaces the old one: the old and the new principal,
/// cleaned, and whether `set_credential` would ask for a confirmation; nothing is saved,
/// nothing sent, and the signer is given nothing (CON-101).
#[test]
fn a_new_credential_is_checked_before_it_replaces_the_old_one() {
    covers!("CON-101", "SEC-128");
    let rig = rig();
    let id = key_connection(&rig, "Main");
    let before = rig.list();
    let received = rig.google.received().len();
    // Were the check to import the key, this queued failure would be used up.
    rig.signer.faults().fail_next(
        FakeSigner::IMPORT,
        Error::new(
            Category::Internal,
            firecraft_model::error_code!("fake.import_used"),
        ),
    );

    let other = rig
        .run(
            "connections.check_credential",
            &json!({ "connection": id, "key": key_file(OTHER_ACCOUNT, 12) }),
        )
        .unwrap();
    assert_eq!(other["old"]["address"]["shown"], ACCOUNT);
    assert_eq!(other["new"]["address"]["shown"], OTHER_ACCOUNT);
    assert_eq!(other["principals"], "both_known_differ");
    assert_eq!(other["asks_confirmation"], true);

    let same = rig
        .run(
            "connections.check_credential",
            &json!({ "connection": id, "key": key_file(ACCOUNT, 13) }),
        )
        .unwrap();
    assert_eq!(same["principals"], "same");
    assert_eq!(same["asks_confirmation"], false);

    let token = rig
        .run(
            "connections.check_credential",
            &json!({ "connection": id, "token": "synthetic-next-token" }),
        )
        .unwrap();
    assert_eq!(token["old"]["address"]["shown"], ACCOUNT);
    assert!(token["new"]["address"].is_null());
    assert_eq!(token["principals"], "new_unknown");
    assert_eq!(token["asks_confirmation"], true);

    // What the check said is what replacing asks.
    let refused = rig
        .run(
            "connections.set_credential",
            &json!({ "connection": id, "token": "synthetic-next-token" }),
        )
        .unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(
        refused.fact("principals").and_then(|value| value.as_text()),
        Some("new_unknown")
    );

    // Nothing changed, nothing was sent, the signer was never asked.
    assert_eq!(rig.list(), before);
    assert_eq!(rig.google.received().len(), received);
    assert_eq!(rig.signer.faults().pending(), 1);

    // A file that is not a key, and both or neither credential, are refused as replacing would.
    assert_eq!(
        rig.run(
            "connections.check_credential",
            &json!({ "connection": id, "key": "{}" }),
        )
        .unwrap_err()
        .category(),
        Category::InvalidInput
    );
    assert_eq!(
        code(rig.run("connections.check_credential", &json!({ "connection": id }),)),
        "connections.setting_invalid"
    );
}

/// Before a removal is confirmed the caller reads the connections that go with the credential,
/// by the very rule the removal follows: the dialog lists exactly what the engine removes
/// (CON-109).
#[test]
fn the_connections_that_go_with_a_credential_are_read_before_its_removal() {
    covers!("CON-109", "SEC-124");
    let rig = rig();
    let main = key_connection(&rig, "Main");
    let second = id_of(
        &rig.run(
            "connections.add_project",
            &json!({ "from": main, "project_id": "demo-other", "environment": "staging" }),
        )
        .unwrap(),
    );
    let pasted = id_of(&rig.add_token(&json!({ "name": "Pasted" })));
    let pasted_copy = rig
        .run(
            "connections.duplicate",
            &json!({ "connection": pasted, "name": "Pasted copy" }),
        )
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let sorted = |mut ids: Vec<String>| {
        ids.sort();
        ids
    };
    let users = rig
        .run(
            "connections.credential_users",
            &json!({ "connection": second }),
        )
        .unwrap();
    assert_eq!(users["kind"], "service_account_key");
    let listed: Vec<String> = serde_json::from_value(users["connections"].clone()).unwrap();
    assert_eq!(listed, sorted(vec![main.clone(), second.clone()]));
    // Each is told with its name, its project and its tag, as the list has them.
    let saved = rig.list();
    for (id, going) in listed.iter().zip(users["going"].as_array().unwrap()) {
        let of = saved.iter().find(|it| it["id"] == **id).unwrap();
        let leads = json!({ "project": of["project_id"], "place": "google" });
        let told = json!({
            "connection": id, "name": of["name"], "leads": leads, "environment": of["environment"],
        });
        assert_eq!(*going, told);
    }
    assert_eq!(users["going"].as_array().unwrap().len(), listed.len());
    let pasted_users = rig
        .run(
            "connections.credential_users",
            &json!({ "connection": pasted }),
        )
        .unwrap();
    assert_eq!(pasted_users["kind"], "pasted_token");
    let pasted_listed: Vec<String> =
        serde_json::from_value(pasted_users["connections"].clone()).unwrap();
    assert_eq!(pasted_listed, sorted(vec![pasted.clone(), pasted_copy]));
    // Reading removes nothing and asks nothing.
    assert_eq!(rig.list().len(), 4);

    let removed = rig
        .confirmed(
            "connections.remove_credential",
            &json!({ "connection": second }),
            "demo-other",
        )
        .unwrap();
    let removed: Vec<String> = serde_json::from_value(removed["removed"].clone()).unwrap();
    assert_eq!(sorted(removed), listed);
    assert_eq!(
        code(rig.run(
            "connections.credential_users",
            &json!({ "connection": "33333333-0000-4000-8000-000000000009" }),
        )),
        "connections.unknown"
    );
}

/// A changed request concurrency reaches the gate the connection's requests already share, so
/// the requests not yet started keep to the new limit (ARC-044).
#[test]
fn a_changed_request_concurrency_reaches_the_connections_gate() {
    covers!("ARC-044");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let record = firecraft_store::records::RecordId::parse(&id).unwrap();
    let net = rig.engine.local().net();
    // The gate as the connection's first client takes it, at the setting saved.
    let gate = net.gates.of(&record, 8);
    rig.run(
        "connections.update",
        &json!({ "connection": id, "request_concurrency": 3 }),
    )
    .unwrap();
    assert_eq!(gate.limit(), 3);
    assert_eq!(net.gates.of_entry(&record).limit(), 3);
}
