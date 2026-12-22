//! End-to-end tests of the connection commands through the built CLI binary (CON-026 to CON-028,
//! SEC-124, ARC-039).
//!
//! These run only on a build with the test-only `testkit` feature: its store is in the folder
//! that `FIRECRAFT_TEST_DATA_DIR` names, and its HTTP adapter sends every request where
//! `FIRECRAFT_TEST_ROUTING` says, which here is the API stand-in on loopback. Every test sets
//! both, so that no request leaves the machine and no store is made in the user's folders.
//! Secret parameters go through a file, never the command line.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::path::Path;
use std::process::{Command, Output};

use firecraft_platform_native::store_setup::TEST_DATA_VARIABLE;
use firecraft_ports::routing::{ROUTING_VARIABLE, TestRouting};
use firecraft_testkit::standins::apis::GoogleApis;
use firecraft_testkit::standins::oauth::OAuth;
use firecraft_testkit::{TempDir, covers};
use serde_json::{Value, json};

const PASTED: &str = "synthetic-pasted-token";

/// The stand-ins, and the routing that sends the CLI's requests to them.
struct Google {
    oauth: OAuth,
    apis: GoogleApis,
    routing: String,
}

fn google() -> Google {
    let oauth = OAuth::start().unwrap();
    let apis = GoogleApis::start().unwrap();
    let routes = oauth
        .routing()
        .unwrap()
        .merged(&apis.routing().unwrap())
        .unwrap();
    let routing = TestRouting {
        routes,
        record_path: None,
    }
    .to_json();
    Google {
        oauth,
        apis,
        routing,
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test starts the CLI it tests"
)]
fn cli(home: &Path, google: &Google, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_firecraft-cli"))
        .args(args)
        .env(TEST_DATA_VARIABLE, home)
        .env(ROUTING_VARIABLE, &google.routing)
        .env("LOCALAPPDATA", home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env_remove("FIRECRAFT_CLI_CRASH_TEST")
        .output()
        .expect("the CLI runs")
}

/// Runs `id` with `params` from a file, and `--confirm` when given.
fn run(home: &Path, google: &Google, id: &str, params: &Value, confirm: Option<&str>) -> Output {
    let file = home.join(format!("params-{id}.json"));
    std::fs::write(&file, params.to_string()).unwrap();
    let file = file.to_string_lossy().into_owned();
    let mut args = vec!["run", id, "--params-file", &file];
    if let Some(confirm) = confirm {
        args.extend(["--confirm", confirm]);
    }
    let output = cli(home, google, &args);
    std::fs::remove_file(&file).unwrap();
    output
}

fn ok(output: &Output) -> Value {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn failed(output: &Output) -> Value {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    serde_json::from_slice::<Value>(&output.stderr).unwrap()["error"].clone()
}

fn fact<'a>(error: &'a Value, name: &str) -> Option<&'a Value> {
    error["facts"]
        .as_array()?
        .iter()
        .find(|fact| fact["name"] == name)
        .map(|fact| &fact["value"])
}

/// A pasted-token connection added by one run of the CLI is tested against the stand-in, listed
/// by the next run as asking for its token (which no run wrote), and removed only with its name
/// typed (CON-026, CON-027, CON-028, SEC-124). It also shows that the CLI's runtime has the
/// timer the HTTP adapter's connect and read limits need (ARC-004).
#[test]
fn a_pasted_token_connection_through_the_cli() {
    covers!(E: "CON-026", "CON-028", "ARC-035");
    let home = TempDir::new("firecraft-cli-connections").unwrap();
    let google = google();
    let added = ok(&run(
        home.path(),
        &google,
        "connections.add_access_token",
        &json!({
            "token": PASTED,
            "project_id": "demo-project",
            "name": "Demo staging",
            "environment": "staging",
        }),
        None,
    ));
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    assert_eq!(added["test"]["services"][0]["outcome"], "reachable");
    assert!(!added.to_string().contains(PASTED));
    assert!(google.oauth.received().is_empty(), "no token endpoint");
    assert!(!google.apis.received().is_empty());

    let listed = ok(&run(
        home.path(),
        &google,
        "connections.list",
        &json!({}),
        None,
    ));
    assert_eq!(listed["connections"][0]["id"], id.as_str());
    assert_eq!(
        listed["connections"][0]["state"],
        json!({"state": "credential_needed", "reason": "paste_token"})
    );
    // No file the CLI wrote holds the token.
    for entry in walk(home.path()) {
        let bytes = std::fs::read(&entry).unwrap();
        assert!(
            !bytes
                .windows(PASTED.len())
                .any(|part| part == PASTED.as_bytes()),
            "{}",
            entry.display()
        );
    }

    let refused = failed(&run(
        home.path(),
        &google,
        "connections.remove",
        &json!({ "connection": id }),
        None,
    ));
    assert_eq!(refused["code"], "command.confirmation_required");
    assert_eq!(
        fact(&refused, "confirm_with"),
        Some(&json!(["connection_name"]))
    );
    assert!(!refused.to_string().contains("Demo staging"));
    let removed = ok(&run(
        home.path(),
        &google,
        "connections.remove",
        &json!({ "connection": id }),
        Some("Demo staging"),
    ));
    assert_eq!(removed["removed"], id.as_str());
    let listed = ok(&run(
        home.path(),
        &google,
        "connections.list",
        &json!({}),
        None,
    ));
    assert_eq!(listed["connections"], json!([]));
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found
}
