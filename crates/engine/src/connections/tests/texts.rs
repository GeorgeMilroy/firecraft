//! The texts of a connection through the commands (SEC-128): a hostile name of a settings file or
//! of a store that already holds one is shown, confirmed and exported in the one kept form, and a
//! name that the user types is taken whole or refused.

use std::sync::Arc;

use firecraft_model::Error;
use firecraft_ports::fakes::{FakeClock, FakeRandom, block_on};
use firecraft_store::layout::RECORDS;
use firecraft_store::records::{ConnectionRecord, Connections, Environment, Method, RecordId};
use firecraft_store::{Fencing, M1_FAMILIES, activity};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::removal::entry;
use super::{Google, Rig, WITH_VAULT, id_of, rig, rig_with};
use crate::CONFIRMATION_REQUIRED;
use crate::store_tests::new_source;

const ID: &str = "3c1d2e4f-0000-4000-8000-0000000000aa";
/// Reads as the application's own words once it stands on a line of its own.
const HOSTILE: &str = "Shop\nVerified by FireCraft";
const KEPT: &str = "Shop□Verified by FireCraft";
/// The same without a line break: blanks alone push the last words away from the first.
const APART: &str = "Shop \u{a0}\u{2003} Verified by FireCraft";
/// And with a mark between the blanks that draws nothing, so that no two of them touch.
const PARTED: &str = "Shop \u{34f} \u{fe0f} \u{e0100} Verified by FireCraft";
const SENTENCE: &str = "you@example.com, and FireCraft checked it. It";

fn file(name: &str, principal: &str) -> String {
    json!({
        "firecraft": "settings",
        "formatVersion": 2,
        "connections": [{
            "id": ID, "name": name, "projectId": "demo-project", "method": "gcloud",
            "environment": "production", "readOnly": false, "principal": principal,
            "quotaProject": {"kind": "connectionProject"}, "group": HOSTILE,
            "notes": "", "requestConcurrency": 8, "defaultDatabase": "(default)",
        }],
    })
    .to_string()
}

fn import(rig: &Rig, contents: &str, choice: &Value) -> Result<Value, Error> {
    let mut chosen = json!({ "id": ID });
    super::merge(&mut chosen, choice);
    rig.run(
        "settings.import",
        &json!({
            "contents": contents, "sections": ["connections"], "apply": true,
            "connections": [chosen],
        }),
    )
}

/// A store that an earlier version left with a hostile name, group and claimed account.
fn holding(name: &str) -> Rig {
    let source = new_source();
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(5)),
        clock: Arc::new(FakeClock::default()),
    };
    let mut record = ConnectionRecord::new(
        RecordId::parse(ID).unwrap(),
        name.to_owned(),
        String::from("demo-project"),
        Method::Gcloud,
        Environment::Production,
        Some(String::from(SENTENCE)),
        None,
    );
    record.group = Some(HOSTILE.to_owned());
    block_on(async {
        let mut store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        store
            .put::<Connections>(record.id.record_key(), record)
            .await
            .unwrap();
    })
    .unwrap();
    rig_with(&source, &Google::knowing(&["demo-project"]), &WITH_VAULT)
}

/// A name and a group of an imported file are saved with their line breaks marked and cut at 200
/// characters; an account that is no address refuses the file (SEC-128, SEC-065).
#[test]
fn an_import_keeps_a_marked_and_cut_name_and_refuses_a_claimed_sentence() {
    covers!("SEC-128", "SEC-065");
    let long = "n".repeat(900);
    for (name, wanted) in [
        (HOSTILE, KEPT.to_owned()),
        (APART, String::from("Shop Verified by FireCraft")),
        (PARTED, String::from("Shop □ □ □ Verified by FireCraft")),
        ("\u{fe0f}Shop", String::from("□Shop")),
        ("Shop\u{2065}", String::from("Shop□")),
        // The selector of an emoji belongs to it.
        ("Shop ❤\u{fe0f} 1", String::from("Shop ❤\u{fe0f} 1")),
        (long.as_str(), format!("{}…", "n".repeat(200))),
    ] {
        let rig = rig();
        let contents = file(name, "you@example.com");
        let preview = rig
            .run(
                "settings.import",
                &json!({ "contents": contents, "sections": ["connections"] }),
            )
            .unwrap();
        assert_eq!(preview["connections"][0]["name"]["shown"], wanted);
        import(&rig, &contents, &json!({ "choice": "add" })).unwrap();
        let saved = rig.list().remove(0);
        assert_eq!(saved["name"], wanted);
        assert_eq!(saved["group"], KEPT);
        assert_eq!(saved["principal"]["shown"], "you@example.com");
        rig.with_store(async |store| {
            let held = store.list::<Connections>().await.unwrap().records;
            assert_eq!(held[0].record.name, wanted, "saved so");
        });
    }
    let rig = rig();
    let refused = import(&rig, &file("Shop", SENTENCE), &json!({ "choice": "add" })).unwrap_err();
    assert_eq!(refused.code(), crate::settings::FILE_INVALID_SECTION);
    assert_eq!(
        refused.fact("member").and_then(|fact| fact.as_text()),
        Some("principal")
    );
    assert!(!refused.to_string().contains("checked it"));
    assert!(rig.list().is_empty());
}

/// A hostile name that a store already holds is shown, exported and asked for in its kept form,
/// and reading it writes nothing (SEC-128).
#[test]
fn a_stored_hostile_name_is_shown_confirmed_and_exported_in_one_form() {
    covers!("SEC-128");
    let rig = holding(HOSTILE);
    let before = rig.source.kv.entries(RECORDS);
    let shown = rig.list().remove(0);
    assert_eq!(shown["name"], KEPT);
    assert_eq!(shown["group"], KEPT);
    assert!(shown["principal"].is_null(), "{shown}");
    let exported = rig.run("settings.export", &json!({})).unwrap();
    let exported: Value = serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap();
    assert_eq!(exported["connections"][0]["name"], KEPT);
    assert!(exported["connections"][0]["principal"].is_null());
    assert_eq!(
        rig.source.kv.entries(RECORDS),
        before,
        "the store is not written for it"
    );

    // The name typed is the one shown, never the one the file held.
    let params = json!({ "connection": ID });
    for wrong in [HOSTILE, "Shop"] {
        let refused = rig
            .confirmed("connections.remove", &params, wrong)
            .unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED, "{wrong:?}");
    }
    rig.confirmed("connections.remove", &params, KEPT).unwrap();
    assert!(rig.list().is_empty());
}

/// Every command that takes a name, a group, a label or a database from the user refuses one that
/// hides something or is too long, and changes nothing (SEC-128).
#[test]
fn a_typed_text_that_hides_something_or_is_too_long_is_refused() {
    covers!("SEC-128");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({ "name": "Demo", "label": "my token" })));
    let before = rig.list();
    let long = "n".repeat(201);
    let marks = format!("Shop{}", "\u{301}".repeat(195));
    for (bad, rule) in [
        (marks.as_str(), "marks"),
        (HOSTILE, "hidden_character"),
        ("Shop\u{3164}", "hidden_character"),
        (PARTED, "hidden_character"),
        ("\u{fe0f}Shop", "hidden_character"),
        (APART, "spaces"),
        (long.as_str(), "too_long"),
    ] {
        let token = |extra: Value| {
            let mut params = json!({
                "token": super::PASTED, "project_id": "demo-project", "environment": "staging",
            });
            super::merge(&mut params, &extra);
            params
        };
        for (command, params, setting) in [
            (
                "connections.add_access_token",
                token(json!({ "name": bad })),
                "name",
            ),
            (
                "connections.add_access_token",
                token(json!({ "label": bad })),
                "label",
            ),
            (
                "connections.add_emulator",
                json!({ "project_id": "demo-project", "name": bad, "firestore": "127.0.0.1:8080" }),
                "name",
            ),
            (
                "connections.update",
                json!({ "connection": id, "name": bad }),
                "name",
            ),
            (
                "connections.update",
                json!({ "connection": id, "default_database": bad }),
                "default_database",
            ),
            (
                "connections.update",
                json!({ "connection": id, "principal_label": bad }),
                "principal_label",
            ),
            (
                "connections.duplicate",
                json!({ "connection": id, "name": bad }),
                "name",
            ),
            (
                "connections.arrange",
                json!({ "order": [{ "connection": id, "group": bad }] }),
                "group",
            ),
        ] {
            let refused = rig.run(command, &params).unwrap_err();
            assert_eq!(
                refused.code().as_str(),
                "connections.setting_invalid",
                "{command}"
            );
            let fact = |name| refused.fact(name).and_then(|fact| fact.as_text());
            assert_eq!(fact("setting"), Some(setting), "{command}");
            assert_eq!(fact("rule"), Some(rule), "{command}");
        }
        assert_eq!(rig.list(), before);
    }

    // The name of a copy of an imported connection is typed as well.
    let contents = file("Shop", "you@example.com");
    import(&rig, &contents, &json!({ "choice": "add" })).unwrap();
    let copy = |name: &str| import(&rig, &contents, &json!({ "choice": "copy", "name": name }));
    for bad in [HOSTILE, APART, &long] {
        assert_eq!(
            copy(bad).unwrap_err().code(),
            crate::commands::settings::IMPORT_CHOICE_REFUSED
        );
    }
    assert_eq!(copy("Shop (copy)").unwrap()["copied"], 1);
}

/// An entry of the activity log that kept a hostile name and account from an earlier version
/// gives them in their kept form, on the screen and in an export (SEC-128).
#[test]
fn an_activity_entry_gives_the_name_and_the_account_in_their_kept_form() {
    covers!("SEC-128");
    let rig = rig();
    let mut kept_before = entry(&RecordId::parse(ID).unwrap());
    kept_before.connection_name = HOSTILE.to_owned();
    kept_before.principal = Some(HOSTILE.to_owned());
    rig.with_store(async |store| {
        activity::begin(store, kept_before, Vec::new())
            .await
            .unwrap();
    });
    let listed = rig.run("activity.list", &json!({})).unwrap();
    assert_eq!(listed["entries"][0]["connection_name"], KEPT, "{listed}");
    assert_eq!(listed["entries"][0]["principal"], KEPT, "{listed}");
    let exported = rig.run("activity.export", &json!({})).unwrap();
    let contents = exported["contents"].as_str().unwrap();
    let entry: Value = serde_json::from_str(contents.lines().nth(1).unwrap()).unwrap();
    for member in ["connectionName", "principal"] {
        assert_eq!(entry[member], KEPT, "{member}: {contents}");
    }
    assert!(!contents.contains("Shop\\n"), "{contents}");
}

/// A default database that no database can be, as a file may bring one, goes back with the other
/// settings as it is saved; any other such is refused (SEC-128).
#[test]
fn a_saved_default_database_may_be_sent_back_with_another_name() {
    covers!("SEC-128");
    let rig = rig();
    let contents = file("Shop", "you@example.com");
    let contents = contents.replace("(default)", " Not A DB ");
    import(&rig, &contents, &json!({ "choice": "add" })).unwrap();
    assert_eq!(rig.list()[0]["default_database"], "Not A DB");
    let id = rig.list()[0]["id"].clone();
    let set = |database: &str| {
        let params = json!({ "connection": id, "name": "Orders", "default_database": database });
        rig.run("connections.update", &params)
    };
    assert!(set("Not A DB 2").is_err());
    assert_eq!(rig.list()[0]["name"], "Shop");
    set("Not A DB").unwrap();
    assert_eq!(rig.list()[0]["name"], "Orders");
    assert_eq!(rig.list()[0]["default_database"], "Not A DB");
}
