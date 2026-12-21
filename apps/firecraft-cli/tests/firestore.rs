//! End-to-end tests of the Firestore read commands and the session meter through the built CLI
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
