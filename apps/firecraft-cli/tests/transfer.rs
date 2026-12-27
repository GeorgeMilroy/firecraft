//! Connections carried from one store to another in a settings file, through the built CLI
//! (LOC-040, LOC-041, LOC-045, SEC-065): every request goes to the test kit's stand-ins on
//! loopback, each store is in a machine of the test's own, and `gcloud` is the stand-in program.
//!
//! The first machine saves a connection of every method, each with what it signs in with. Its
//! export holds the connections and nothing they sign in with. The second machine imports them
//! with `add`: each is saved with its ID and asks for its credential, and none sends a request
//! until it has one.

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

use end_to_end::{Google, Machine, ServiceKey, fact, ok, routed_machine};
use firecraft_testkit::covers;
use firecraft_testkit::standins::gcloud::{FakeGcloud, Recorded, recorded};
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use firecraft_testkit::standins::signin::{CLIENT_ID, CLIENT_SECRET};
use serde_json::{Value, json};

/// The version check's answer, as the other `gcloud` tests give it.
const VERSION: Recorded = Recorded {
    stdout: b"{\"Google Cloud SDK\": \"500.0.0\"}\n",
    stderr: b"",
    status: 0,
    source: "KC-350",
    placeholder: true,
};

/// The pasted token of the first machine.
const TOKEN: &str = "synthetic-pasted-token";

/// A Firestore emulator: the answer it alone gives to its identifying request (KC-177).
fn firestore() -> Server {
    Server::start(Arc::new(|request: &ReceivedRequest, _: &[u8]| {
        if request.path() == "/" {
            Answer::json(200, "Ok", "KC-177")
        } else {
            Answer::json(404, "{}", "KC-177")
        }
    }) as Arc<Handler>)
    .unwrap()
}

/// A client file as Google's console gives it for an `installed` client.
fn client_file() -> String {
    json!({
        "installed": {
            "client_id": CLIENT_ID,
            "project_id": "demo-project",
            "auth_uri": "https://accounts.google.com/o/oauth2/auth",
            "token_uri": "https://oauth2.googleapis.com/token",
            "client_secret": CLIENT_SECRET,
            "redirect_uris": ["http://localhost"],
        }
    })
    .to_string()
}

/// Runs `id` with `params` from a file and `--answer answer`, and returns both results.
fn answering(machine: &Machine, id: &str, params: &Value, answer: &str) -> Value {
    let file = machine
        .root()
        .join("params")
        .join(format!("{id}-answer.json"));
    std::fs::write(&file, params.to_string()).unwrap();
    let path = file.to_string_lossy().into_owned();
    let output = machine.cli(&["run", id, "--params-file", &path, "--answer", answer]);
    std::fs::remove_file(&file).unwrap();
    ok(&output)
}

/// Saves on `machine` a connection of every method, each with what it signs in with: a key,
/// a pasted token, emulators at `emulator`'s port, the stand-in `gcloud`, and a Google sign-in.
/// Returns the stand-in `gcloud`'s path.
fn every_method(machine: &mut Machine, key: &ServiceKey, emulator: &Server) -> String {
    machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Demo key", "environment": "development" }),
    );
    machine.ok(
        "connections.add_access_token",
        &json!({
            "token": TOKEN,
            "project_id": "demo-project",
            "name": "Demo token",
            "environment": "staging",
        }),
    );
    machine.ok(
        "connections.add_emulator",
        &json!({
            "project_id": "demo-project",
            "name": "Demo emulators",
            "firestore": format!("127.0.0.1:{}", emulator.address().port()),
        }),
    );
    let bin = machine.root().join("Cloud SDK").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gcloud = FakeGcloud::install(&bin, &recorded::PRINT_ACCESS_TOKEN).unwrap();
    gcloud
        .play_by_args(&VERSION, &recorded::PRINT_ACCESS_TOKEN)
        .unwrap();
    machine.search_path(&bin);
    let program = gcloud.program().to_string_lossy().into_owned();
    let added = machine.confirmed(
        "connections.confirm_gcloud_location",
        &json!({
            "location": program,
            "keep": {
                "account": { "address": "user@example.com" },
                "project_id": "demo-project",
                "environment": "development",
            },
        }),
        &program,
    );
    assert_eq!(added["outcome"], "added", "{added}");
    machine.ok(
        "connections.google_client.set",
        &json!({ "name": "Demo client", "file": client_file() }),
    );
    let signed = answering(machine, "connections.add_google", &json!({}), "keep");
    let account = signed["answer"]["account"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    machine.ok(
        "connections.add_project",
        &json!({ "account": account, "project_id": "demo-project", "environment": "production" }),
    );
    program
}

/// The connection named `name` among `listed`.
fn named<'a>(listed: &'a [Value], name: &str) -> &'a Value {
    listed
        .iter()
        .find(|view| view["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {listed:?}"))
}

#[test]
fn connections_exported_from_one_store_come_to_another_without_their_credentials() {
    covers!(E: "LOC-040", "LOC-045");
    let google = Google::start();
    let key = ServiceKey::new("transfer");
    google.oauth.verify_with(key.public());
    let emulator = firestore();
    let mut first = routed_machine("transfer-first", &google);
    let program = every_method(&mut first, &key, &emulator);
    let saved = first.connections();
    assert_eq!(saved.len(), 5, "{saved:?}");

    // The export holds every connection and nothing any of them signs in with.
    let exported = first.ok("settings.export", &json!({}));
    assert_eq!(exported["connections"], 5);
    let contents = exported["contents"].as_str().unwrap();
    let file: Value = serde_json::from_str(contents).unwrap();
    assert_eq!(file["formatVersion"], 2);
    assert_eq!(file["connections"].as_array().unwrap().len(), 5);
    let mut secrets = key.forms();
    secrets.push((String::from("the pasted token"), TOKEN.as_bytes().to_vec()));
    secrets.push((
        String::from("the client secret"),
        CLIENT_SECRET.as_bytes().to_vec(),
    ));
    secrets.push((
        String::from("the location of gcloud"),
        program.as_bytes().to_vec(),
    ));
    for view in &saved {
        if let Some(credential) = view["credential"].as_str() {
            secrets.push((
                String::from("a credential ID"),
                credential.as_bytes().to_vec(),
            ));
        }
    }
    for (what, secret) in &secrets {
        assert!(
            !contents
                .as_bytes()
                .windows(secret.len())
                .any(|part| part == secret.as_slice()),
            "{what} is in the file"
        );
    }

    // The second machine previews every connection with nothing chosen, then adds each one.
    let second = routed_machine("transfer-second", &google);
    let preview = second.ok(
        "settings.import",
        &json!({ "contents": contents, "sections": ["settings", "connections"] }),
    );
    let listed = preview["connections"].as_array().unwrap();
    assert_eq!(listed.len(), 5);
    for connection in listed {
        assert_eq!(
            connection["offered"],
            json!(["add", "skip"]),
            "{connection}"
        );
        assert!(connection["chosen"].is_null());
    }
    let choices: Vec<Value> = listed
        .iter()
        .map(|connection| json!({ "id": connection["id"], "choice": "add" }))
        .collect();
    let applied = second.ok(
        "settings.import",
        &json!({
            "contents": contents,
            "sections": ["settings", "connections"],
            "apply": true,
            "connections": choices,
        }),
    );
    assert_eq!(applied["added"], 5, "{applied}");
    assert_eq!(applied["left_out"], 0, "{applied}");
    assert_eq!(second.records("credentials"), 0);

    // Each one that signs in asks for its credential, and none sends a request.
    let imported = second.connections();
    assert_eq!(imported.len(), 5);
    for view in &saved {
        let id = view["id"].as_str().unwrap();
        let there = imported.iter().find(|other| other["id"] == id).unwrap();
        assert_eq!(there["name"], view["name"]);
        assert!(there["credential"].is_null(), "{there}");
        if view["method"] == "emulator" {
            continue;
        }
        assert_ne!(there["state"]["state"], "ready", "{there}");
        let sent = google.requests();
        let refused = second.fails("connections.test", &json!({ "connection": id }));
        assert_eq!(refused["code"], "connections.not_ready", "{refused}");
        assert_eq!(
            google.requests(),
            sent,
            "nothing was sent for {}",
            view["name"]
        );
    }
    assert_eq!(
        named(&imported, "Demo token")["state"],
        json!({ "state": "credential_needed", "reason": "paste_token" })
    );

    // Given its key, the key's connection works against the stand-in. That the file names the
    // account of the key proves nothing, so it is confirmed.
    let id = named(&imported, "Demo key")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let given = second.confirmed(
        "connections.set_credential",
        &json!({ "connection": id, "key": key.file() }),
        "Demo key",
    );
    assert!(!given["connection"]["credential"].is_null(), "{given}");
    let tested = second.ok("connections.test", &json!({ "connection": id }));
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
}

#[test]
fn a_file_with_a_connection_twice_a_newer_file_and_an_unconfirmed_replace_are_refused() {
    covers!(E: "LOC-045", "LOC-040");
    let google = Google::start();
    let key = ServiceKey::new("transfer-refusals");
    google.oauth.verify_with(key.public());
    let machine = routed_machine("transfer-refusals", &google);
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Demo key", "environment": "development" }),
    );
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    let contents = machine.ok("settings.export", &json!({}))["contents"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut file: Value = serde_json::from_str(&contents).unwrap();
    let records = machine.records("connections");

    // The same connection twice: refused, with where.
    let connection = file["connections"][0].clone();
    let mut twice = file.clone();
    twice["connections"] = json!([connection, connection]);
    let refused = machine.fails(
        "settings.import",
        &json!({ "contents": twice.to_string(), "sections": ["connections"] }),
    );
    assert_eq!(
        refused["code"], "settings.file.invalid_section",
        "{refused}"
    );
    assert_eq!(fact(&refused, "item"), Some(&json!(2)), "{refused}");
    assert_eq!(
        fact(&refused, "problem"),
        Some(&json!("duplicate")),
        "{refused}"
    );

    // A newer format: refused with its version.
    let mut newer = file.clone();
    newer["formatVersion"] = json!(3);
    let refused = machine.fails(
        "settings.import",
        &json!({ "contents": newer.to_string(), "sections": ["connections"] }),
    );
    assert_eq!(refused["code"], "settings.file.newer", "{refused}");

    // A replace that makes the connection Production and read-only and gives it another
    // account: refused until each change is confirmed, then applied.
    file["connections"][0]["environment"] = json!("production");
    file["connections"][0]["readOnly"] = json!(true);
    file["connections"][0]["principal"] = json!("other@demo-project.iam.gserviceaccount.com");
    let changed = file.to_string();
    let params = |confirmed: Vec<String>| {
        json!({
            "contents": changed,
            "sections": ["connections"],
            "apply": true,
            "connections": [{ "id": id, "choice": "replace" }],
            "confirmed": confirmed,
        })
    };
    let preview = machine.ok(
        "settings.import",
        &json!({ "contents": changed, "sections": ["connections"] }),
    );
    let shown = &preview["connections"][0];
    assert_eq!(shown["offered"], json!(["skip", "replace", "copy"]));
    let mut keys: Vec<String> = shown["differences"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|difference| difference["confirm"].as_str().map(str::to_owned))
        .collect();
    keys.push(shown["drops_credential"].as_str().unwrap().to_owned());
    keys.sort();
    assert_eq!(
        keys,
        [
            format!("connection:{id}:credential"),
            format!("connection:{id}:environment"),
            format!("connection:{id}:read_only"),
        ]
    );
    for missing in 0..keys.len() {
        let mut some = keys.clone();
        some.remove(missing);
        let refused = machine.fails("settings.import", &params(some));
        assert_eq!(refused["code"], "settings.import.unconfirmed", "{refused}");
        assert_eq!(fact(&refused, "unconfirmed"), Some(&json!(1)), "{refused}");
    }
    // `add` is refused for a saved ID.
    let refused = machine.fails(
        "settings.import",
        &json!({
            "contents": changed,
            "sections": ["connections"],
            "apply": true,
            "connections": [{ "id": id, "choice": "add" }],
        }),
    );
    assert_eq!(
        refused["code"], "settings.import.choice_refused",
        "{refused}"
    );
    // Nothing of the refusals was saved.
    assert_eq!(machine.records("connections"), records);
    let before = machine.connections();
    assert_eq!(before[0]["environment"], "development");
    assert_eq!(before[0]["state"]["state"], "ready");

    let replaced = machine.ok("settings.import", &params(keys));
    assert_eq!(replaced["replaced"], 1, "{replaced}");
    let after = machine.connections();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0]["environment"], "production");
    assert_eq!(after[0]["read_only"], true);
    assert!(after[0]["credential"].is_null(), "{}", after[0]);
    // The credential record stays; only the link to it was dropped.
    assert_eq!(machine.records("credentials"), 1);
}

/// A settings file of `version` with one `gcloud` connection `id`, and `extra` members of it.
fn one_connection(version: u64, id: &str, extra: &Value) -> String {
    let mut connection = json!({
        "id": id, "name": "Demo gcloud", "projectId": "demo-project", "method": "gcloud",
        "environment": "development", "quotaProject": { "kind": "connectionProject" },
        "defaultDatabase": "(default)", "requestConcurrency": 8,
    });
    for (member, value) in extra.as_object().unwrap() {
        connection[member] = value.clone();
    }
    json!({ "firecraft": "settings", "formatVersion": version, "connections": [connection] })
        .to_string()
}

/// LOC-071: through the CLI, a file of version 2 whose connection has the skip of SEC-113 and the
/// automatic counts on is applied only once each is confirmed on its own; its resource-set entry
/// is saved as from a file, though the file marks it as found by discovery; the export is of
/// version 2; a file of version 1 is read with the defaults, and one of version 1 that names a
/// member of version 2 is refused.
#[test]
fn a_file_of_version_2_is_confirmed_item_by_item_and_one_of_version_1_still_reads() {
    covers!(E: "LOC-071");
    let machine = Machine::new("transfer-version-2");
    let id = "6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e31";
    let contents = one_connection(
        2,
        id,
        &json!({
            "projectNumber": "123456789012",
            "resourceSet": [{ "kind": "bucket", "name": "demo-bucket", "mark": "discovered" }],
            "skipSingleConfirmation": true,
            "automaticCounts": true,
        }),
    );
    let params = |confirmed: Value| {
        json!({
            "contents": contents,
            "sections": ["connections"],
            "apply": true,
            "connections": [{ "id": id, "choice": "add" }],
            "confirmed": confirmed,
        })
    };
    let keys = [
        format!("connection:{id}:skip_single_confirmation"),
        format!("connection:{id}:automatic_counts"),
    ];
    let preview = machine.ok(
        "settings.import",
        &json!({ "contents": contents, "sections": ["connections"] }),
    );
    assert_eq!(preview["connections"][0]["weakening"], json!(keys));
    for confirmed in [json!([]), json!([keys[0]]), json!([keys[1]])] {
        let refused = machine.fails("settings.import", &params(confirmed));
        assert_eq!(refused["code"], "settings.import.unconfirmed", "{refused}");
    }
    assert!(machine.connections().is_empty());
    let added = machine.ok("settings.import", &params(json!(keys)));
    assert_eq!(added["added"], 1, "{added}");

    let exported = machine.ok("settings.export", &json!({}));
    let file: Value = serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap();
    assert_eq!(file["formatVersion"], 2);
    let saved = &file["connections"][0];
    assert_eq!(
        saved["resourceSet"],
        json!([{ "kind": "bucket", "name": "demo-bucket", "mark": "fromFile" }])
    );
    // The file's number is checked and never taken: only `projects.get` gives one (CON-040).
    assert_eq!(saved["projectNumber"], Value::Null);
    assert_eq!(saved["skipSingleConfirmation"], true);
    assert_eq!(saved["automaticCounts"], true);

    // Version 1: read with the defaults; a member of version 2 in it is refused.
    let other = "6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e32";
    let refused = machine.fails(
        "settings.import",
        &json!({
            "contents": one_connection(1, other, &json!({ "automaticCounts": true })),
            "sections": ["connections"],
        }),
    );
    assert_eq!(
        refused["code"], "settings.file.invalid_section",
        "{refused}"
    );
    let added = machine.ok(
        "settings.import",
        &json!({
            "contents": one_connection(1, other, &json!({})),
            "sections": ["connections"],
            "apply": true,
            "connections": [{ "id": other, "choice": "add" }],
        }),
    );
    assert_eq!(added["added"], 1, "{added}");
    let exported = machine.ok("settings.export", &json!({}));
    let file: Value = serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap();
    let read = file["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["id"] == other)
        .unwrap();
    for member in [
        "projectNumber",
        "addedResources",
        "resourceSet",
        "readOnlyResources",
        "skipSingleConfirmation",
        "automaticCounts",
    ] {
        assert!(read.get(member).is_none(), "{member}");
    }
}
