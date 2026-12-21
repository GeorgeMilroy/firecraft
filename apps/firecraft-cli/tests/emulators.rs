//! End-to-end tests of the emulator commands through the built CLI binary (CON-030, CON-031,
//! CON-033, CON-117, CON-118, CON-120).
//!
//! These run only on a build with the test-only `testkit` feature: its store is in the folder
//! that `FIRECRAFT_TEST_DATA_DIR` names. The emulators are stand-ins on loopback; the settings
//! point discovery at the stand-in hub and Emulator UI, and the temporary directory the CLI
//! reads locator files from is the test's own folder, so that no other emulator on this machine
//! is asked and no file the test did not write is read.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;

use firecraft_platform_native::store_setup::TEST_DATA_VARIABLE;
use firecraft_ports::routing::ROUTING_VARIABLE;
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use firecraft_testkit::{TempDir, covers};
use serde_json::{Value, json};

/// The answer each emulator alone gives to its identifying request (KC-177, KC-311, KC-312).
fn emulator(name: &'static str) -> Server {
    Server::start(Arc::new(move |request: &ReceivedRequest, _: &[u8]| {
        match (name, request.path()) {
            ("firestore", "/") => Answer::json(200, "Ok", "KC-177"),
            ("auth", "/") => Answer::json(200, r#"{"authEmulator":{"ready":true}}"#, "KC-311"),
            _ => Answer::json(404, "{}", "KC-177"),
        }
    }) as Arc<Handler>)
    .unwrap()
}

fn listed(emulators: &[(&str, u16)]) -> serde_json::Map<String, Value> {
    emulators
        .iter()
        .map(|(name, port)| {
            (
                (*name).to_owned(),
                json!({"name": name, "host": "127.0.0.1", "port": port}),
            )
        })
        .collect()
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
        // The locator files are read from the test's own folder (KC-406).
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

/// One run of the CLI finds the stand-in emulators, of the project the Emulator UI names, and
/// adds nothing; the next adds them, whatever tag it sends, as a Local connection that its test
/// reaches with the admin token; the one after lists it, and discovery marks the emulators as
/// reached by it.
#[test]
fn emulators_are_found_and_added_through_the_cli() {
    covers!(E: "CON-030", "CON-123");
    let home = TempDir::new("firecraft-cli-emulators").unwrap();
    let firestore = emulator("firestore");
    let auth = emulator("auth");
    let emulators = listed(&[
        ("firestore", firestore.address().port()),
        ("auth", auth.address().port()),
    ]);
    let list = Value::Object(emulators.clone()).to_string();
    let hub = Server::start(Arc::new(move |request: &ReceivedRequest, _: &[u8]| {
        if request.path() == "/emulators" {
            Answer::json(200, &list, "KC-018")
        } else {
            Answer::json(404, "{}", "KC-018")
        }
    }) as Arc<Handler>)
    .unwrap();
    let mut config = emulators;
    config.insert("projectId".to_owned(), Value::from("demo-project"));
    let config = Value::Object(config).to_string();
    let ui = Server::start(Arc::new(move |request: &ReceivedRequest, _: &[u8]| {
        if request.path() == "/api/config" {
            Answer::json(200, &config, "KC-176")
        } else {
            Answer::json(404, "{}", "KC-176")
        }
    }) as Arc<Handler>)
    .unwrap();
    for (key, port) in [
        ("behavior.emulator_hub_port", hub.address().port()),
        ("behavior.emulator_ui_port", ui.address().port()),
    ] {
        run(
            home.path(),
            "settings.set",
            &json!({"key": key, "value": port}),
        );
    }

    let found = run(home.path(), "connections.discover_emulators", &json!({}));
    assert_eq!(found["ran"], true);
    assert_eq!(found["hubs"], 1);
    let mut services: Vec<(String, String)> = found["emulators"]
        .as_array()
        .unwrap()
        .iter()
        .map(|emulator| {
            (
                emulator["service"].as_str().unwrap().to_owned(),
                emulator["project"]["details"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    services.sort();
    assert_eq!(
        services,
        [
            ("authentication".to_owned(), "demo-project".to_owned()),
            ("firestore".to_owned(), "demo-project".to_owned()),
        ]
    );
    let none = run(home.path(), "connections.list", &json!({}));
    assert_eq!(none["connections"], json!([]), "discovery adds nothing");

    let added = run(
        home.path(),
        "connections.add_emulator",
        &json!({
            "environment": "production",
            "firestore": format!("127.0.0.1:{}", firestore.address().port()),
            "authentication": format!("localhost:{}", auth.address().port()),
        }),
    );
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    assert_eq!(added["connection"]["environment"], "local");
    assert_eq!(added["connection"]["project_id"], "demo-project");
    for report in added["test"]["emulators"].as_array().unwrap() {
        assert_eq!(report["outcome"], "reachable", "{report}");
    }
    for request in firestore.received().into_iter().chain(auth.received()) {
        assert_eq!(request.method, "GET");
        assert_eq!(request.header("authorization"), Some("Bearer <5 bytes>"));
    }
    for request in hub.received().into_iter().chain(ui.received()) {
        assert!(request.header("authorization").is_none(), "{request:?}");
    }

    let listed = run(home.path(), "connections.list", &json!({}));
    assert_eq!(listed["connections"][0]["id"], id.as_str());
    assert_eq!(listed["connections"][0]["method"], "emulator");
    let again = run(home.path(), "connections.discover_emulators", &json!({}));
    for emulator in again["emulators"].as_array().unwrap() {
        assert_eq!(emulator["connections"], json!([id]), "{emulator}");
    }
}
