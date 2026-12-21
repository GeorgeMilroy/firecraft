//! End-to-end tests of the built CLI binary (ARC-035, ARC-083, QA-051).
//!
//! Each test runs `firecraft-cli` as a child process with the variables that locate the user's
//! folders pointed at a temporary directory of its own. The CLI writes no log file, and the tests
//! check that it leaves that directory as it found it; the redirection keeps the real profile
//! out of reach should it ever try.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use firecraft_testkit::{TempDir, covers};
use serde_json::Value;

/// A new directory of the test's own under the system's temporary directory, removed on drop.
fn temp_dir() -> TempDir {
    TempDir::new("firecraft-cli-test").unwrap()
}

fn command(home: &Path, args: &[&str]) -> Command {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test starts the CLI it tests"
    )]
    let mut command = Command::new(env!("CARGO_BIN_EXE_firecraft-cli"));
    command
        .args(args)
        .env("LOCALAPPDATA", home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home)
        .env_remove("FIRECRAFT_CLI_CRASH_TEST");
    command
}

fn cli(home: &Path, args: &[&str]) -> Output {
    command(home, args).output().expect("the CLI runs")
}

/// Runs the CLI with `input` on its standard input.
fn cli_with_input(home: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut child = command(home, args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the CLI runs");
    // The CLI may stop reading early (at its limit); a closed pipe is then expected.
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}

/// Every file under `dir`, relative to it.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push(path.strip_prefix(dir).unwrap().to_path_buf());
            }
        }
    }
    found.sort();
    found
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
    let home = temp_dir();
    let output = cli(home.path(), &["commands", "list", "--json"]);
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
    let home = temp_dir();
    let output = cli(home.path(), &["commands", "list"]);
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
    let home = temp_dir();
    let output = cli(home.path(), &["run", "app.info"]);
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
    let explicit = cli(home.path(), &["run", "app.info", "--params", "{}"]);
    assert_eq!(stdout_json(&explicit), json);
    let file = home.path().join("params.json");
    std::fs::write(&file, b"{}").unwrap();
    let from_file = cli(
        home.path(),
        &["run", "app.info", "--params-file", file.to_str().unwrap()],
    );
    assert_eq!(stdout_json(&from_file), json);
}

#[test]
fn version_prints_the_facts_of_app_info() {
    covers!(E: "ARC-083");
    let home = temp_dir();
    let output = cli(home.path(), &["--version"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let info = stdout_json(&cli(home.path(), &["run", "app.info"]));
    assert!(text.starts_with(&format!("firecraft-cli {}", env!("CARGO_PKG_VERSION"))));
    assert!(text.contains(info["commit"].as_str().unwrap()), "{text}");
    assert!(
        text.contains(info["build_date"].as_str().unwrap()),
        "{text}"
    );
    assert!(text.contains("desktop"), "{text}");
    // A build with the test kit's routing says so in a fifth line, which the check of a packaged
    // CLI refuses (ARC-091). The routing can also come in through a dependency alone, so a fifth
    // line is required only when this package's own feature is on, and allowed otherwise.
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() == 4 || lines.len() == 5, "{text}");
    if cfg!(feature = "testkit") {
        assert_eq!(lines.len(), 5, "{text}");
    }
    if let Some(fifth) = lines.get(4) {
        assert!(fifth.starts_with("Test routing"), "{text}");
    }
}

#[test]
fn an_unknown_command_fails_with_code_1_and_a_json_error() {
    covers!(E: "ARC-035");
    let home = temp_dir();
    let output = cli(home.path(), &["run", "nothing.to.run"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error = stderr_error(&output);
    assert_eq!(error["category"], "not_found");
    assert_eq!(error["code"], "command.not_found");
}

#[test]
fn malformed_json_parameters_fail_with_code_2_and_a_json_error() {
    covers!(E: "ARC-035");
    let home = temp_dir();
    let output = cli(home.path(), &["run", "app.info", "--params", "{not json"]);
    assert_eq!(output.status.code(), Some(2));
    let error = stderr_error(&output);
    assert_eq!(error["category"], "invalid_input");
    assert_eq!(error["code"], "command.params.malformed");
    assert_eq!(facts(&error, "line"), [Value::from(1)]);
    // An unreadable parameters file is a usage error too.
    let missing = home.path().join("missing.json");
    let output = cli(
        home.path(),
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
    let home = temp_dir();
    let output = cli(
        home.path(),
        &["run", "app.info", "--params", "[\"secret\"]"],
    );
    assert_eq!(output.status.code(), Some(1));
    let error = stderr_error(&output);
    assert_eq!(error["category"], "invalid_input");
    assert_eq!(error["code"], "command.params.invalid");
    assert_eq!(facts(&error, "problem"), [Value::from("invalid_type")]);
    assert!(!String::from_utf8_lossy(&output.stderr).contains("secret"));

    let unknown = cli(
        home.path(),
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
    let home = temp_dir();
    let output = cli(home.path(), &["launch"]);
    assert_eq!(output.status.code(), Some(2));
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.starts_with("Unknown command launch."), "{text}");
    assert!(text.contains("firecraft-cli --help"), "{text}");
    let help = cli(home.path(), &["--help"]);
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("Usage: firecraft-cli")
    );
}

#[test]
fn running_a_command_leaves_nothing_in_the_users_profile() {
    covers!(E: "ARC-035");
    let home = temp_dir();
    for args in [
        &["run", "app.info"][..],
        &["run", "no.such.command"],
        &["commands", "list"],
        &["--version"],
    ] {
        let _ = cli(home.path(), args);
    }
    assert_eq!(files_under(home.path()), Vec::<PathBuf>::new());
}

/// Whether `text` holds a control character other than a line break, or a character that can
/// reorder or hide text: a bidirectional control, a zero-width character, a line or paragraph
/// separator.
fn has_control(text: &[u8]) -> bool {
    String::from_utf8_lossy(text).chars().any(|c| {
        (c.is_control() && c != '\n' && c != '\r')
            || matches!(
                c,
                '\u{61C}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{2028}'..='\u{202E}'
                    | '\u{2060}'..='\u{2069}'
                    | '\u{FEFF}'
            )
    })
}

#[test]
fn nothing_printed_repeats_a_control_character_from_the_arguments() {
    covers!(E: "ARC-035");
    let home = temp_dir();
    let escape = "\u{1b}[31mRED\u{1b}]0;title\u{7}\nline2\u{1b}[2J\u{9b}\u{202E}RTL\u{2028}NEXT\u{200B}\u{2066}";
    let id = format!("a.b{escape}");
    let flag = format!("--x{escape}");
    let lines: Vec<Vec<&str>> = vec![
        vec![flag.as_str()],
        vec![escape],
        vec!["commands", escape],
        vec!["commands", "list", escape],
        vec!["run", id.as_str()],
        vec!["run", "app.info", "--params", escape],
        vec!["run", "app.info", "--params-file", escape],
        vec!["run", "app.info", flag.as_str()],
        vec!["--version", escape],
    ];
    for line in &lines {
        let output = cli(home.path(), line);
        assert!(!output.status.success(), "{line:?}");
        assert!(!has_control(&output.stdout), "{line:?}: {output:?}");
        assert!(!has_control(&output.stderr), "{line:?}: {output:?}");
        // On Windows the error text itself never ends lines with `\r`.
        assert!(!output.stderr.contains(&b'\r'), "{line:?}");
    }
}

#[test]
fn parameters_are_read_from_standard_input_with_a_limit_and_a_byte_order_mark_skipped() {
    covers!(E: "ARC-035", "SEC-061");
    let home = temp_dir();
    let args = ["run", "app.info", "--params-file", "-"];
    let output = cli_with_input(home.path(), &args, b"\xEF\xBB\xBF{}");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(stdout_json(&output)["platform"], "desktop");

    // 16 MiB and one byte of spaces: refused, with a usage error of its own.
    let too_long = vec![b' '; 16 * 1024 * 1024 + 1];
    let output = cli_with_input(home.path(), &args, &too_long);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert_eq!(stderr_error(&output)["code"], "cli.params.too_large");

    let file = home.path().join("big.json");
    std::fs::write(&file, &too_long).unwrap();
    let output = cli(
        home.path(),
        &["run", "app.info", "--params-file", file.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stderr_error(&output)["code"], "cli.params.too_large");

    // UTF-16, as Windows PowerShell 5.1 writes a file by default.
    let utf16 = home.path().join("utf16.json");
    std::fs::write(&utf16, b"\xFF\xFE{\x00}\x00").unwrap();
    let output = cli(
        home.path(),
        &["run", "app.info", "--params-file", utf16.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stderr_error(&output)["code"], "cli.params.not_utf8");
    std::fs::remove_file(file).unwrap();
    std::fs::remove_file(utf16).unwrap();

    // A key given twice is refused, with the path but not the key.
    let output = cli(
        home.path(),
        &[
            "run",
            "app.info",
            "--params",
            "{\"secret_key\": 1, \"secret_key\": 2}",
        ],
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        stderr_error(&output)["code"],
        "command.params.duplicate_key"
    );
    assert!(!String::from_utf8_lossy(&output.stderr).contains("secret"));
}

/// The crash note of SEC-043, through the test-only crash of the `crash-test` feature.
#[cfg(feature = "crash-test")]
#[test]
fn a_crash_prints_one_json_error_with_the_note_and_exits_with_the_internal_error_code() {
    covers!(E: "SEC-043");
    let home = temp_dir();
    let output = command(home.path(), &["run", "app.info"])
        .env("FIRECRAFT_CLI_CRASH_TEST", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(70), "{output:?}");
    assert!(output.stdout.is_empty());
    let error = stderr_error(&output);
    assert_eq!(error["category"], "internal");
    assert_eq!(error["code"], "app.crashed");
    let names: Vec<&str> = error["facts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|fact| fact["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["version", "platform", "location"]);
    assert_eq!(
        facts(&error, "version"),
        [Value::from(env!("CARGO_PKG_VERSION"))]
    );
    assert_eq!(facts(&error, "platform"), [Value::from("desktop")]);
    let location = facts(&error, "location");
    let location = location[0].as_str().unwrap();
    assert!(
        location.starts_with("apps/firecraft-cli/src/main.rs:"),
        "{location}"
    );
    // The panic's message, which holds data, is printed nowhere.
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("secret") && !stderr.contains("crash test"),
        "{stderr}"
    );
    assert_eq!(files_under(home.path()), Vec::<PathBuf>::new());
}

/// Runs the CLI through `sh` with the redirection `redirect` (such as `>&-`, which closes
/// standard output), or gives `None` where there is no `sh` (a Windows machine without Git's).
fn through_shell(home: &Path, args: &[&str], redirect: &str) -> Option<Output> {
    let script = format!("exec \"$0\" \"$@\" {redirect}");
    #[expect(
        clippy::disallowed_methods,
        reason = "the test runs the CLI through a shell, to redirect its output as a user would"
    )]
    let mut shell = Command::new("sh");
    shell
        .arg("-c")
        .arg(script)
        .arg(env!("CARGO_BIN_EXE_firecraft-cli"))
        .args(args)
        .env("LOCALAPPDATA", home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home)
        .env_remove("FIRECRAFT_CLI_CRASH_TEST");
    match shell.output() {
        Ok(output) => Some(output),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && cfg!(windows) => None,
        Err(error) => panic!("sh: {error}"),
    }
}

/// An output that cannot be written ends with exit code 74, on every platform: a handle open for
/// reading only (which refuses writes on Windows and fails them with `EBADF` on Unix), and on
/// Linux a full disk through `/dev/full`. A stream the CLI was started without ends with 74 on
/// Windows; on Unix it cannot be told from output sent to `/dev/null` (KC-227). A pipe whose
/// reader has gone is not an error anywhere.
#[test]
fn an_output_that_cannot_be_written_ends_with_its_own_exit_code() {
    covers!(E: "ARC-035");
    let home = temp_dir();
    let read_only = home.path().join("read-only.txt");
    std::fs::write(&read_only, b"keep").unwrap();
    for args in [&["run", "app.info"][..], &["--help"], &["commands", "list"]] {
        let handle = std::fs::File::open(&read_only).unwrap();
        let output = command(home.path(), args)
            .stdout(Stdio::from(handle))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(74), "{args:?}: {output:?}");
    }
    // Standard error too, for a failure whose error goes there.
    let handle = std::fs::File::open(&read_only).unwrap();
    let output = command(home.path(), &["run", "no.such.command"])
        .stderr(Stdio::from(handle))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(74), "{output:?}");
    assert_eq!(std::fs::read(&read_only).unwrap(), b"keep");

    // A closed stream, as `>&-` leaves it.
    //
    // On Windows, Git's `sh` starts the CLI without the handle and every write fails; a machine
    // without that `sh` checks the cases above only. On Unix the Rust runtime opens `/dev/null`
    // on a closed standard descriptor before `main`, so the CLI ends exactly as it does with the
    // stream sent to `/dev/null`, and never with 74.
    for (args, closed, discarded) in [
        (&["run", "app.info"][..], ">&-", ">/dev/null"),
        (&["run", "no.such.command"], "2>&-", "2>/dev/null"),
    ] {
        let Some(output) = through_shell(home.path(), args, closed) else {
            if !cfg!(windows) {
                panic!("every Unix has sh");
            }
            continue;
        };
        if cfg!(windows) {
            assert_eq!(output.status.code(), Some(74), "{closed}: {output:?}");
        } else {
            let Some(same) = through_shell(home.path(), args, discarded) else {
                panic!("every Unix has sh");
            };
            assert_ne!(same.status.code(), Some(74), "{discarded}: {same:?}");
            assert_eq!(
                output.status.code(),
                same.status.code(),
                "{closed}: {output:?}"
            );
        }
    }

    // A pipe whose reader has gone is not an error: there is nobody left to tell. The reading
    // end is closed before the CLI starts, so its first write already finds nobody there.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = command(home.path(), &["commands", "list"])
        .stdout(Stdio::from(writer))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");

    // A full disk, through Linux's `/dev/full`; other systems have no such device.
    match std::fs::OpenOptions::new().write(true).open("/dev/full") {
        Ok(full) => {
            let output = command(home.path(), &["run", "app.info"])
                .stdout(Stdio::from(full))
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(74), "{output:?}");
        }
        Err(_) => {
            if cfg!(target_os = "linux") {
                panic!("Linux has /dev/full");
            }
        }
    }
    assert_eq!(files_under(home.path()), [PathBuf::from("read-only.txt")]);
}

/// An interrupt while the CLI waits for its parameters on standard input ends it with 130, not
/// with the interrupt's own effect: the handler is installed before the first read.
///
/// - macOS and Linux: the test sends a real SIGINT (what Ctrl+C sends) with `kill`, to the child
///   it started. It cannot know when the CLI has reached the read, so it waits a little before
///   the signal, and longer on each attempt that found the CLI still starting (which the signal
///   then ends the default way).
/// - Windows: no safe code can send a console Ctrl+C to one other process without reaching the
///   test runner too, so the interrupt is the trigger file of the CLI's test build (the `testkit`
///   feature, which the workspace's tests turn on), which the handler takes exactly as Ctrl+C.
///   The CLI looks for the file only once its handler is installed, so the file can be made at
///   once.
///
/// The trace allows no test compiled on one system alone, so one test holds both branches.
#[test]
fn an_interrupt_while_reading_parameters_ends_with_130_on_every_system() {
    covers!(E: "ARC-035");
    let home = temp_dir();
    let triggers = temp_dir();
    let trigger = triggers.path().join("interrupt");
    let args = ["run", "app.info", "--params-file", "-"];
    let start = || {
        command(home.path(), &args)
            .env("FIRECRAFT_TEST_INTERRUPT_FILE", &trigger)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let output = if cfg!(windows) {
        if !cfg!(feature = "testkit") {
            panic!(
                "on Windows the interrupt is the test build's trigger: run with --features testkit"
            );
        }
        let mut child = start();
        // Standard input stays open and empty: the CLI waits on it.
        let input = child.stdin.take();
        std::fs::write(&trigger, b"").unwrap();
        // A CLI that does not take the interrupt would wait for its input for ever.
        let deadline = std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(30))
            .unwrap();
        while child.try_wait().unwrap().is_none() {
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                panic!("the CLI did not take the interrupt within 30 seconds");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let output = child.wait_with_output().unwrap();
        drop(input);
        output
    } else {
        let mut outcome = None;
        for wait in [200_u64, 800, 3_000, 8_000] {
            let mut child = start();
            // Standard input stays open and empty: the CLI waits on it.
            let input = child.stdin.take();
            std::thread::sleep(std::time::Duration::from_millis(wait));
            #[expect(
                clippy::disallowed_methods,
                reason = "on Unix the test interrupts the CLI it started with `kill`"
            )]
            let killed = Command::new("kill")
                .args(["-INT", &child.id().to_string()])
                .status()
                .unwrap();
            assert!(killed.success());
            let output = child.wait_with_output().unwrap();
            drop(input);
            if output.status.code().is_some() {
                outcome = Some(output);
                break;
            }
        }
        outcome.expect("the CLI never caught the interrupt")
    };
    assert_eq!(output.status.code(), Some(130), "{output:?}");
    assert!(output.stdout.is_empty());
    let error = stderr_error(&output);
    assert_eq!(error["category"], "cancelled");
    assert_eq!(error["code"], "command.cancelled");
    assert!(!trigger.exists(), "the interrupt was not taken");
    assert_eq!(files_under(home.path()), Vec::<PathBuf>::new());
}
