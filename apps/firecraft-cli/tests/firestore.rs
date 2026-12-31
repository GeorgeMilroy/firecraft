//! End-to-end tests of the Firestore commands and the session meter through the built CLI
//! binary (QA-051, PRD-020).
//!
//! These run only on a build with the test-only `testkit` feature: its store is in the folder
//! that `FIRECRAFT_TEST_DATA_DIR` names. The Firestore emulator is a stand-in on loopback that
//! answers its identifying request and the three data requests in their documented form
//! (KC-177, KC-465, KC-466, KC-494), so that nothing leaves the machine.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;

use std::path::Path;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use firecraft_platform_native::kv::STORE_FILE;
use firecraft_platform_native::store_setup::TEST_DATA_VARIABLE;
use firecraft_ports::routing::ROUTING_VARIABLE;
use firecraft_testkit::documents::Documents;
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use firecraft_testkit::{TempDir, covers};
use serde_json::{Value, json};

use end_to_end::{assert_nowhere, holders};

const ROOT: &str = "/v1/projects/demo-project/databases/(default)/documents";

/// The stand-in Firestore emulator: one collection `users` with one document `users/alice`.
fn firestore() -> Server {
    Server::start(Arc::new(|request: &ReceivedRequest, _: &[u8]| {
        let path = request.path();
        let alice = String::from(
            r#"{"name":"projects/demo-project/databases/(default)/documents/users/alice","fields":{"age":{"integerValue":"42"}},"createTime":"2026-12-19T10:15:30Z","updateTime":"2026-12-19T10:15:30Z"}"#,
        );
        if path == "/" {
            Answer::json(200, "Ok", "KC-177")
        } else if path == format!("{ROOT}:listCollectionIds") {
            Answer::json(200, r#"{"collectionIds":["users"]}"#, "KC-466")
        } else if path == format!("{ROOT}/users") {
            Answer::json(200, &format!(r#"{{"documents":[{alice}]}}"#), "KC-465")
        } else if path == format!("{ROOT}:batchGet") {
            Answer::json(
                200,
                &format!(r#"[{{"found":{alice},"readTime":"2026-12-19T10:15:31Z"}}]"#),
                "KC-494",
            )
        } else {
            Answer::json(404, "{}", "KC-177")
        }
    }) as Arc<Handler>)
    .unwrap()
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test starts the CLI it tests"
)]
fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_firecraft-cli"))
        .args(args)
        .env(TEST_DATA_VARIABLE, home)
        .env_remove(ROUTING_VARIABLE)
        .env("LOCALAPPDATA", home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("TEMP", home)
        .env("TMP", home)
        .env("TMPDIR", home)
        .env_remove("FIRECRAFT_CLI_CRASH_TEST")
        .output()
        .expect("the CLI runs")
}

fn run(home: &Path, id: &str, params: &Value) -> Value {
    let file = home.join(format!("params-{id}.json"));
    std::fs::write(&file, params.to_string()).unwrap();
    let path = file.to_string_lossy().into_owned();
    let output = cli(home, &["run", id, "--params-file", &path]);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// Each read of an emulator connection runs from the CLI and prints its answer as JSON with the
/// documents in Typed JSON; the meter belongs to one run of the program, so a later run starts
/// with nothing counted, and its reset answers the meter it leaves.
#[test]
fn the_firestore_reads_and_the_session_meter_run_from_the_cli() {
    covers!(E: "QA-051", "PRD-020");
    let home = TempDir::new("firecraft-cli-firestore").unwrap();
    let emulator = firestore();
    let added = run(
        home.path(),
        "connections.add_emulator",
        &json!({
            "project_id": "demo-project",
            "firestore": format!("127.0.0.1:{}", emulator.address().port()),
        }),
    );
    let id = added["connection"]["id"].as_str().unwrap().to_owned();

    let databases = run(
        home.path(),
        "firestore.databases.list",
        &json!({"connection": id}),
    );
    assert_eq!(databases["listing"], "not_served_by_emulator");
    assert_eq!(databases["databases"][0]["id"], "(default)");

    let collections = run(
        home.path(),
        "firestore.collections.list",
        &json!({"connection": id}),
    );
    assert_eq!(collections["collections"], json!(["users"]));
    assert_eq!(collections["more_exist"], false);

    let page = run(
        home.path(),
        "firestore.documents.list",
        &json!({"connection": id, "collection": "users", "page_size": 10}),
    );
    assert_eq!(page["page_size"], 10);
    assert_eq!(page["entries"][0]["found"]["path"], "users/alice");
    assert_eq!(page["entries"][0]["found"]["data"]["age"], json!(42));

    let got = run(
        home.path(),
        "firestore.documents.get",
        &json!({"connection": id, "path": "users/alice"}),
    );
    assert_eq!(got["missing"], false);
    assert_eq!(got["document"]["path"], "users/alice");

    let meter = run(home.path(), "usage.session.get", &json!({}));
    assert_eq!(meter["connections"], json!([]));
    let reset = run(
        home.path(),
        "usage.session.reset",
        &json!({"connection": id}),
    );
    assert_eq!(reset["connections"], json!([]));

    let data: Vec<String> = emulator
        .received()
        .into_iter()
        .filter(|request| request.path() != "/")
        .map(|request| {
            assert_eq!(request.header("authorization"), Some("Bearer <5 bytes>"));
            format!("{} {}", request.method, request.path())
        })
        .collect();
    assert_eq!(
        data,
        [
            format!("POST {ROOT}:listCollectionIds"),
            format!("GET {ROOT}/users"),
            format!("POST {ROOT}:batchGet"),
        ]
    );
}

/// A stand-in emulator over documents that commits change, holding `users/alice`; the connection
/// to it, and its documents.
fn changing(home: &Path) -> (Server, String, Arc<Mutex<Documents>>) {
    let mut held = Documents::new();
    held.put(
        "(default)",
        "users/alice",
        json!({"age": {"integerValue": "42"}}),
    );
    let held = Arc::new(Mutex::new(held));
    let documents = Arc::clone(&held);
    let emulator = Server::start(Arc::new(move |request: &ReceivedRequest, body: &[u8]| {
        if request.path() == "/" {
            return Answer::json(200, "Ok", "KC-177");
        }
        let mut documents = documents.lock().unwrap();
        let (status, answer) = documents.serve(request.path(), None, body);
        Answer::json(status, &answer, "KC-571")
    }) as Arc<Handler>)
    .unwrap();
    let added = run(
        home,
        "connections.add_emulator",
        &json!({
            "project_id": "demo-project",
            "firestore": format!("127.0.0.1:{}", emulator.address().port()),
        }),
    );
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    (emulator, id, held)
}

/// A change runs from the CLI and is undone by a later run, from the log on disk; one refused
/// because the document changed prints both versions, then ends with the error (FS-088).
#[test]
fn a_change_and_its_undo_run_from_the_cli_and_a_refused_one_prints_both_versions() {
    covers!(E: "JOB-132", "SEC-055");
    let home = TempDir::new("firecraft-cli-writes").unwrap();
    let (_emulator, id, held) = changing(home.path());
    let time = |held: &Mutex<Documents>| {
        held.lock()
            .unwrap()
            .update_time("(default)", "users/alice")
            .unwrap()
    };
    let edit = json!({
        "connection": id, "database": "(default)", "path": "users/alice",
        "update_time": time(&held), "fields": {"age": 43}, "updateMask": ["age"],
    });
    let edited = run(home.path(), "firestore.documents.update", &edit);
    assert_eq!(edited["undoable"], true);

    // The version of the first edit is not there any more.
    let file = home.path().join("again.json");
    std::fs::write(&file, edit.to_string()).unwrap();
    let path = file.to_string_lossy().into_owned();
    let refused = cli(
        home.path(),
        &["run", "firestore.documents.update", "--params-file", &path],
    );
    assert_eq!(refused.status.code(), Some(1));
    let versions: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(versions["versions"][0]["now"]["data"]["age"], 43);
    let error = String::from_utf8(refused.stderr).unwrap();
    assert!(error.contains("firestore.document_changed"), "{error}");
    assert!(!error.contains("alice"), "{error}");

    let undo = json!({"connection": id, "database": "(default)", "entry": edited["entry"]});
    std::fs::write(&file, undo.to_string()).unwrap();
    let undo = ["run", "activity.undo", "--params-file", &path];
    assert_eq!(
        cli(home.path(), &undo).status.code(),
        Some(1),
        "unconfirmed"
    );
    let confirmed = [&undo[..], &["--confirm", "users/alice"]].concat();
    let undone = cli(home.path(), &confirmed);
    assert_eq!(undone.status.code(), Some(0), "{undone:?}");
    assert_eq!(
        held.lock().unwrap().fields("(default)", "users/alice"),
        Some(&json!({"age": {"integerValue": "42"}}))
    );
}

/// Of a change that is in the log with its undo snapshot, no file holds in clear the document's
/// collection and ID, the field's name, the value written or the one replaced (LOC-010, LOC-013).
/// The log is read back first, so that these are known to be saved, and is not cleared.
#[test]
fn the_files_of_the_store_hold_nothing_of_a_changed_document_in_clear() {
    covers!(E: "JOB-130");
    const COLLECTION: &str = "marked_collection_5b21";
    const DOCUMENT: &str = "marked-document-8d03";
    const FIELD: &str = "marked_field_c47e";
    const REPLACED: &str = "marked value that was replaced 19fa";
    const WRITTEN: &str = "marked value that was written 72bd";
    let marks = [COLLECTION, DOCUMENT, FIELD, REPLACED, WRITTEN];

    let home = TempDir::new("firecraft-cli-in-clear").unwrap();
    let (_emulator, id, held) = changing(home.path());
    let path = format!("{COLLECTION}/{DOCUMENT}");
    let mut fields = json!({});
    fields[FIELD] = json!({"stringValue": REPLACED});
    held.lock().unwrap().put("(default)", &path, fields);
    let time = held.lock().unwrap().update_time("(default)", &path);
    let mut fields = json!({});
    fields[FIELD] = json!(WRITTEN);
    let edited = run(
        home.path(),
        "firestore.documents.update",
        &json!({
            "connection": id, "database": "(default)", "path": path,
            "update_time": time.unwrap(), "fields": fields, "updateMask": [FIELD],
        }),
    );
    assert_eq!(edited["undoable"], true);
    let exported = run(
        home.path(),
        "activity.export",
        &json!({"values": true, "before_images": true}),
    );
    let contents = exported["contents"].as_str().unwrap();
    for mark in marks {
        assert!(contents.contains(mark), "{mark} is not saved: {contents}");
    }

    // The store is a folder of the test's own; beside it is only the test build's device key.
    let store = home.path().join("store");
    assert!(store.join(STORE_FILE).is_file());
    let secrets = marks.map(|mark| (mark.to_owned(), mark.as_bytes().to_vec()));
    assert_nowhere(home.path(), &secrets);

    // The search reads the files of that folder: it finds a mark that is put there in clear.
    let planted = store.join("planted");
    std::fs::write(&planted, format!("before {path} after")).unwrap();
    assert_eq!(holders(home.path(), DOCUMENT.as_bytes()), [planted]);
}

/// A question says that its change cannot be undone, and only an answer to that question sends it:
/// not the one that confirms the same change while it can be undone (JOB-130, SEC-059).
#[test]
fn a_change_that_cannot_be_undone_is_confirmed_as_such_from_the_cli() {
    covers!(E: "JOB-130", "SEC-059");
    let home = TempDir::new("firecraft-cli-not-undoable").unwrap();
    let (_emulator, id, held) = changing(home.path());
    let file = home.path().join("params.json");
    let path = file.to_string_lossy().into_owned();
    let there = |path: &str| held.lock().unwrap().fields("(default)", path).is_some();
    let named = |paths: &[&str]| -> Value {
        let held = held.lock().unwrap();
        let named = paths.iter().map(|path| {
            json!({"path": path, "update_time": held.update_time("(default)", path).unwrap()})
        });
        named.collect()
    };
    let asked = |command: &str, confirm: &[&str], reason: &str| {
        let mut args = vec!["run", command, "--params-file", &path];
        for text in confirm {
            args.extend(["--confirm", text]);
        }
        let refused = cli(home.path(), &args);
        assert_eq!(refused.status.code(), Some(1), "{command} {confirm:?}");
        let error = String::from_utf8(refused.stderr).unwrap();
        for said in ["command.confirmation_required", "not_undoable", reason] {
            assert!(
                error.contains(said),
                "{command} {confirm:?}: {said} in {error}"
            );
        }
    };
    let sent = |command: &str, confirm: [&str; 2]| -> Value {
        let args = ["run", command, "--params-file", &path];
        let [first, second] = confirm;
        let confirm = ["--confirm", first, "--confirm", second];
        let output = cli(home.path(), &[&args[..], &confirm].concat());
        assert_eq!(output.status.code(), Some(0), "{command}: {output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };

    // Two documents where one is the most whose earlier state is kept.
    let set = |key: &str, value: Value| {
        let params = json!({"key": key, "value": value}).to_string();
        let args = ["run", "settings.set", "--params", &params, "--confirm", key];
        let output = cli(home.path(), &args);
        assert_eq!(output.status.code(), Some(0), "{key}: {output:?}");
    };
    set("undo.capture_items", json!(1));
    held.lock()
        .unwrap()
        .put("(default)", "users/bob", json!({}));
    let mut both = json!({"connection": id, "database": "(default)"});
    both["documents"] = named(&["users/alice", "users/bob"]);
    std::fs::write(&file, both.to_string()).unwrap();
    let command = "firestore.documents.delete_selected";
    asked(command, &[], "capture_items");
    asked(command, &["2"], "capture_items");
    assert!(there("users/alice") && there("users/bob"));
    let deleted = sent(command, ["2", "not_undoable"]);
    assert_eq!(deleted["undoable"], false);
    assert_eq!(deleted["confirmed"], json!(["count", "not_undoable"]));
    assert!(!there("users/alice") && !there("users/bob"));

    // One document with capture turned off.
    set("undo.capture", json!(false));
    held.lock()
        .unwrap()
        .put("(default)", "users/alice", json!({}));
    let mut one = named(&["users/alice"])[0].clone();
    one["connection"] = json!(id);
    one["database"] = json!("(default)");
    std::fs::write(&file, one.to_string()).unwrap();
    let command = "firestore.documents.delete";
    asked(command, &[], "capture_off");
    asked(command, &["users/alice"], "capture_off");
    assert!(there("users/alice"));
    let deleted = sent(command, ["users/alice", "not_undoable"]);
    assert_eq!(deleted["change"]["not_undoable"], "capture_off");
    assert!(!there("users/alice"));
}

/// A name given twice and a whole number beyond 64 bits are refused in the parameters of a change:
/// neither is written as something else (FS-093).
#[test]
fn a_value_that_json_would_change_silently_is_refused_from_the_cli() {
    covers!(E: "ARC-035");
    let home = TempDir::new("firecraft-cli-values").unwrap();
    let (_emulator, id, held) = changing(home.path());
    for (value, code, status) in [
        (r#"{"n": 1, "n": 2}"#, "command.params.duplicate_key", 2),
        (
            r#"{"m": {"n": 1, "n": 2}}"#,
            "command.params.duplicate_key",
            2,
        ),
        (r#"{"n": 36893488147419103232}"#, "integer_out_of_range", 1),
    ] {
        let params = format!(
            r#"{{"connection": "{id}", "database": "(default)", "collection": "users",
            "id": "new", "fields": {value}}}"#
        );
        let create = ["run", "firestore.documents.create", "--params", &params];
        let refused = cli(home.path(), &create);
        assert_eq!(refused.status.code(), Some(status), "{value}: {refused:?}");
        let error = String::from_utf8(refused.stderr).unwrap();
        assert!(error.contains(code), "{value}: {error}");
    }
    assert!(
        held.lock()
            .unwrap()
            .fields("(default)", "users/new")
            .is_none()
    );
}

/// The other commands that change documents, and those of the log they leave.
#[test]
fn documents_are_changed_and_the_log_is_read_exported_and_cleared_from_the_cli() {
    covers!(E: "JOB-120", "SEC-055");
    let home = TempDir::new("firecraft-cli-log").unwrap();
    let (_emulator, id, held) = changing(home.path());
    let time = |path: &str| {
        let held = held.lock().unwrap();
        held.update_time("(default)", path).unwrap()
    };
    let with = |more: Value| {
        let mut params = json!({"connection": id, "database": "(default)"});
        for (name, value) in more.as_object().unwrap() {
            params[name] = value.clone();
        }
        params
    };
    let created = run(
        home.path(),
        "firestore.documents.create",
        &with(json!({"collection": "users", "id": "bob", "fields": {"name": "Bob"}})),
    );
    assert_eq!(created["documents"][0]["path"], "users/bob");
    let copied = run(
        home.path(),
        "firestore.documents.duplicate",
        &with(json!({"path": "users/bob", "id": "copy"})),
    );
    assert_eq!(copied["subcollections_not_copied"], false);
    let named = |paths: &[&str]| -> Value {
        let named = paths.iter();
        named
            .map(|path| json!({"path": path, "update_time": time(path)}))
            .collect()
    };
    let tagged = run(
        home.path(),
        "firestore.documents.update_many",
        &with(json!({
            "documents": named(&["users/bob", "users/copy"]),
            "change": {"add": {"field": "tag", "value": 1}},
        })),
    );
    assert_eq!(tagged["changed"], 2);
    let confirmed = |id: &str, params: &Value, confirm: &str| -> Value {
        let file = home.path().join("confirmed.json");
        std::fs::write(&file, params.to_string()).unwrap();
        let path = file.to_string_lossy().into_owned();
        let args = ["run", id, "--params-file", &path];
        let refused = cli(home.path(), &args);
        assert_eq!(refused.status.code(), Some(1), "{id} asks");
        let output = cli(home.path(), &[&args[..], &["--confirm", confirm]].concat());
        assert_eq!(output.status.code(), Some(0), "{id}: {output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let one = with(json!({"path": "users/alice", "update_time": time("users/alice")}));
    confirmed("firestore.documents.delete", &one, "users/alice");
    let both = with(json!({"documents": named(&["users/bob", "users/copy"])}));
    confirmed("firestore.documents.delete_selected", &both, "2");
    assert!(
        held.lock()
            .unwrap()
            .fields("(default)", "users/bob")
            .is_none()
    );

    let listed = run(home.path(), "activity.list", &json!({}));
    assert_eq!(listed["total"], 5);
    let newest = listed["entries"][0]["entry"].clone();
    let entry = run(home.path(), "activity.get", &json!({"entry": newest}));
    assert_eq!(entry["before"].as_array().unwrap().len(), 2);
    // What became of it is known: a look-up says so, and reads nothing.
    let looked = run(
        home.path(),
        "activity.look_up",
        &with(json!({"entry": newest})),
    );
    assert_eq!(looked["change"]["outcome"], "succeeded");
    assert_eq!(looked["documents"], json!([]));
    assert_eq!(looked["settled"], false);
    let exported = run(home.path(), "activity.export", &json!({}));
    assert_eq!(exported["entries"], 5);
    confirmed("activity.clear", &json!({}), "activity");
    assert_eq!(run(home.path(), "activity.list", &json!({}))["total"], 0);
}
