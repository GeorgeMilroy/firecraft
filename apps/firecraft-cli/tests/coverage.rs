//! Every command of the registry has at least one end-to-end test through the CLI binary
//! (QA-051, PRD-020): the commands the built CLI lists, against the command IDs the end-to-end
//! tests of this folder name as a string. A command none of them names fails the test, unless it
//! is listed below with the reason it cannot run from the CLI.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use firecraft_testkit::{TempDir, covers};
use serde_json::Value;

/// Commands that no end-to-end test through the CLI can run, with the reason. Only a command
/// that opens the system browser, or one interactive for another reason than a confirmation,
/// belongs here.
const NOT_FROM_THE_CLI: &[(&str, &str)] = &[
    (
        "connections.add_google",
        "opens Google's page in the system browser (CON-080); the sign-in tests drive it in the \
         engine with the test kit's stand-in browser",
    ),
    (
        "connections.grant_scopes",
        "opens Google's page in the system browser to ask for the scope again (CON-105); the \
         sign-in tests drive it in the engine with the test kit's stand-in browser",
    ),
];

/// The commands the CLI lists, run with nothing but the command line: no store is opened.
fn registered() -> BTreeSet<String> {
    let home = TempDir::new("firecraft-cli-coverage").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_firecraft-cli"))
        .args(["commands", "list", "--json"])
        .env("LOCALAPPDATA", home.path())
        .env("HOME", home.path())
        .env("XDG_STATE_HOME", home.path())
        .env_remove("FIRECRAFT_CLI_CRASH_TEST")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let listed: Value = serde_json::from_slice(&output.stdout).unwrap();
    listed["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|command| command["id"].as_str().unwrap().to_owned())
        .collect()
}

/// The text of every test source of this folder but this file.
fn test_sources() -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut sources = Vec::new();
    let mut pending = vec![folder];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && path.file_name().is_some_and(|name| name != "coverage.rs")
            {
                let text = std::fs::read_to_string(&path).unwrap();
                sources.push((path.display().to_string(), text));
            }
        }
    }
    sources
}

#[test]
fn every_command_has_an_end_to_end_test_through_the_cli() {
    covers!(E: "QA-051", "PRD-020");
    let registered = registered();
    assert!(registered.contains("app.info"), "{registered:?}");
    let sources = test_sources();
    let excused: BTreeSet<&str> = NOT_FROM_THE_CLI.iter().map(|(id, _)| *id).collect();
    let missing: Vec<&String> = registered
        .iter()
        .filter(|id| !excused.contains(id.as_str()))
        .filter(|id| {
            let quoted = format!("\"{id}\"");
            !sources.iter().any(|(_, text)| text.contains(&quoted))
        })
        .collect();
    assert!(
        missing.is_empty(),
        "commands without an end-to-end test through the CLI: {missing:?}"
    );
    // An excused command that is not registered, or that a test now runs, leaves the list.
    for id in &excused {
        assert!(registered.contains(*id), "{id} is not a command");
        let quoted = format!("\"{id}\"");
        let run_by: Vec<&String> = sources
            .iter()
            .filter(|(_, text)| text.contains(&quoted))
            .map(|(path, _)| path)
            .collect();
        assert!(
            run_by.is_empty(),
            "{id} is run by {run_by:?}: remove it from NOT_FROM_THE_CLI"
        );
    }
}
