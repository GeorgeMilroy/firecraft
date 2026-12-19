//! End-to-end tests of the built CLI binary (ARC-035, ARC-083, QA-051).
//!
//! Each test runs `firecraft-cli` as a child process with the variables that locate the user's
//! folders pointed at a temporary directory of its own, so that the log it writes (ARC-080)
//! lands there and is removed afterwards instead of in the real log location.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use firecraft_testkit::covers;
use serde_json::Value;

/// A directory of the test's own under the system's temporary directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "firecraft-cli-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_firecraft-cli"))
        .args(args)
        .env("LOCALAPPDATA", home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home)
        .output()
        .expect("the CLI runs")
}

fn stdout_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "standard output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

fn stderr_error(output: &Output) -> Value {
    let json: Value = serde_json::from_slice(&output.stderr).unwrap_or_else(|error| {
        panic!(
            "standard error is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    json["error"].clone()
}

fn facts(error: &Value, name: &str) -> Vec<Value> {
    error["facts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|fact| fact["name"] == name)
        .map(|fact| fact["value"].clone())
        .collect()
}

#[test]
fn commands_list_json_holds_app_info_with_its_schemas() {
    covers!(E: "ARC-035");
    let home = TempDir::new();
    let output = cli(&home.0, &["commands", "list", "--json"]);
    assert!(output.status.success(), "{output:?}");
    let json = stdout_json(&output);
    let commands = json["commands"].as_array().unwrap();
    let info = commands
        .iter()
        .find(|command| command["id"] == "app.info")
        .expect("app.info is listed");
    assert_eq!(info["effect"], "local");
    assert_eq!(info["external"], false);
    assert_eq!(info["scope"], "app");
    assert_eq!(info["runs_as"], "call");
    assert_eq!(info["undo"], "none");
    assert_eq!(info["confirm"], "none");
    assert_eq!(info["title"], "Show app information");
    assert_eq!(info["params"]["type"], "object");
    assert_eq!(info["params"]["additionalProperties"], false);
    assert_eq!(info["result"]["type"], "object");
    for field in [
        "version",
        "commit",
        "build_date",
        "platform",
        "capabilities",
    ] {
        assert!(
            info["result"]["properties"][field].is_object(),
            "the result schema lacks {field}"
        );
    }
}

#[test]
fn commands_list_prints_a_table_without_terminal_codes() {
    covers!(E: "ARC-035", "PRD-018");
    let home = TempDir::new();
    let output = cli(&home.0, &["commands", "list"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let mut lines = text.lines();
    let header = lines.next().unwrap();
    assert!(header.starts_with("Command"), "{header}");
    assert!(header.contains("Effect"), "{header}");
    let row = lines.find(|line| line.starts_with("app.info")).unwrap();
    assert!(row.contains("local"), "{row}");
    assert!(row.contains("call"), "{row}");
    // Output to a pipe carries no escape sequences.
    assert!(!text.contains('\u{1b}'));
}

#[test]
fn run_app_info_prints_the_version_commit_date_and_platform() {
    covers!(E: "ARC-083", "ARC-035");
    let home = TempDir::new();
    let output = cli(&home.0, &["run", "app.info"]);
    assert!(output.status.success(), "{output:?}");
    let json = stdout_json(&output);
    assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(json["platform"], "desktop");
    assert!(json["commit"].is_string());
    assert!(json["build_date"].is_string());
    let capabilities = json["capabilities"].as_array().unwrap();
    assert!(
        capabilities
            .iter()
            .any(|line| line["port"] == "http_client" && line["supported"] == true)
    );
    // The same with explicit parameters, and from a file.
    let explicit = cli(&home.0, &["run", "app.info", "--params", "{}"]);
    assert_eq!(stdout_json(&explicit), json);
    let file = home.0.join("params.json");
    std::fs::write(&file, b"{}").unwrap();
    let from_file = cli(
        &home.0,
        &["run", "app.info", "--params-file", file.to_str().unwrap()],
    );
    assert_eq!(stdout_json(&from_file), json);
}

#[test]
fn version_prints_the_facts_of_app_info() {
    covers!(E: "ARC-083");
    let home = TempDir::new();
    let output = cli(&home.0, &["--version"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let info = stdout_json(&cli(&home.0, &["run", "app.info"]));
    assert!(text.starts_with(&format!("firecraft-cli {}", env!("CARGO_PKG_VERSION"))));
    assert!(text.contains(info["commit"].as_str().unwrap()), "{text}");
    assert!(
        text.contains(info["build_date"].as_str().unwrap()),
        "{text}"
    );
    assert!(text.contains("desktop"), "{text}");
}

#[test]
fn an_unknown_command_fails_with_code_1_and_a_json_error() {
    covers!(E: "ARC-035");
    let home = TempDir::new();
    let output = cli(&home.0, &["run", "nothing.to.run"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error = stderr_error(&output);
    assert_eq!(error["category"], "not_found");
    assert_eq!(error["code"], "command.not_found");
}

#[test]
fn malformed_json_parameters_fail_with_code_2_and_a_json_error() {
    covers!(E: "ARC-035");
    let home = TempDir::new();
    let output = cli(&home.0, &["run", "app.info", "--params", "{not json"]);
    assert_eq!(output.status.code(), Some(2));
    let error = stderr_error(&output);
    assert_eq!(error["category"], "invalid_input");
    assert_eq!(error["code"], "command.params.malformed");
    assert_eq!(facts(&error, "line"), [Value::from(1)]);
    // An unreadable parameters file is a usage error too.
    let missing = home.0.join("missing.json");
    let output = cli(
        &home.0,
        &[
            "run",
            "app.info",
            "--params-file",
            missing.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stderr_error(&output)["code"], "cli.params_file.unreadable");
}

#[test]
fn a_wrong_parameter_type_fails_with_code_1_and_the_problem() {
    covers!(E: "ARC-035");
    let home = TempDir::new();
    let output = cli(&home.0, &["run", "app.info", "--params", "[\"secret\"]"]);
    assert_eq!(output.status.code(), Some(1));
    let error = stderr_error(&output);
    assert_eq!(error["category"], "invalid_input");
    assert_eq!(error["code"], "command.params.invalid");
    assert_eq!(facts(&error, "problem"), [Value::from("invalid_type")]);
    assert!(!String::from_utf8_lossy(&output.stderr).contains("secret"));

    let unknown = cli(
        &home.0,
        &["run", "app.info", "--params", "{\"verbose\": 1}"],
    );
    assert_eq!(unknown.status.code(), Some(1));
    assert_eq!(
        facts(&stderr_error(&unknown), "problem"),
        [Value::from("unknown_field")]
    );
}

#[test]
fn a_command_line_mistake_fails_with_code_2_and_says_what_to_do() {
    covers!(E: "ARC-035", "PRD-018");
    let home = TempDir::new();
    let output = cli(&home.0, &["launch"]);
    assert_eq!(output.status.code(), Some(2));
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.starts_with("Unknown command launch."), "{text}");
    assert!(text.contains("firecraft-cli --help"), "{text}");
    let help = cli(&home.0, &["--help"]);
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("Usage: firecraft-cli")
    );
}

#[test]
fn each_run_is_logged_without_its_parameters_or_result() {
    covers!(E: "ARC-080", "ARC-081");
    let home = TempDir::new();
    let output = cli(&home.0, &["run", "app.info"]);
    assert!(output.status.success());
    let logs = ["FireCraft/logs", "Library/Logs/FireCraft", "firecraft/logs"]
        .iter()
        .map(|relative| home.0.join(relative).join("firecraft.log"))
        .find(|path| path.is_file())
        .expect("the CLI wrote its log under the temporary home");
    let log = std::fs::read_to_string(logs).unwrap();
    assert!(
        log.contains("INFO command started command=app.info effect=local"),
        "{log}"
    );
    assert!(
        log.contains("INFO command finished command=app.info"),
        "{log}"
    );
    assert!(!log.contains("capabilities"), "{log}");
}
