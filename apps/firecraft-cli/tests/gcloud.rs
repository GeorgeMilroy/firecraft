//! End-to-end tests of the `gcloud` connection commands through the built CLI binary (CON-126,
//! CON-021, CON-125, SEC-124).
//!
//! These run only on a build with the test-only `testkit` feature: the store is in the folder
//! that `FIRECRAFT_TEST_DATA_DIR` names, and every request goes where `FIRECRAFT_TEST_ROUTING`
//! says, which here is the stand-ins on loopback. The CLI searches the `PATH` it is given, which
//! names only the folder of the stand-in `gcloud` this test wrote; the home and application-data
//! folders are the test's own and `GOOGLE_APPLICATION_CREDENTIALS` is removed, so that no sign-in
//! file of this machine is looked at and the real `gcloud` is never found or started.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use firecraft_platform_native::store_setup::TEST_DATA_VARIABLE;
use firecraft_ports::routing::{ROUTING_VARIABLE, TestRouting};
use firecraft_testkit::standins::apis::GoogleApis;
use firecraft_testkit::standins::gcloud::{FakeGcloud, Recorded, recorded};
use firecraft_testkit::standins::oauth::{OAuth, TokenInfoAnswer};
use firecraft_testkit::{TempDir, covers};
use serde_json::{Value, json};

/// The version check's answer, as the engine's tests give it.
const VERSION: Recorded = Recorded {
    stdout: b"{\"Google Cloud SDK\": \"500.0.0\"}\n",
    stderr: b"",
    status: 0,
    source: "KC-350",
    placeholder: true,
};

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

/// A folder of the test's own, under the build's temporary folder (the system's shared one is
/// writable by everyone on Linux, which SEC-126 refuses), with the data folder and the stand-in
/// `gcloud` in a folder whose path holds a space.
struct Machine {
    directory: TempDir,
    bin: PathBuf,
    gcloud: FakeGcloud,
}

fn machine(name: &str) -> Machine {
    let directory = TempDir::new_in(Path::new(env!("CARGO_TARGET_TMPDIR")), name).unwrap();
    let bin = directory.path().join("Cloud SDK").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gcloud = FakeGcloud::install(&bin, &recorded::PRINT_ACCESS_TOKEN).unwrap();
    gcloud
        .play_by_args(&VERSION, &recorded::PRINT_ACCESS_TOKEN)
        .unwrap();
    Machine {
        directory,
        bin,
        gcloud,
    }
}

impl Machine {
    fn home(&self) -> &Path {
        self.directory.path()
    }

    fn program(&self) -> String {
        self.gcloud.program().to_string_lossy().into_owned()
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test starts the CLI it tests"
)]
fn cli(machine: &Machine, google: &Google, args: &[&str]) -> Output {
    let home = machine.home();
    Command::new(env!("CARGO_BIN_EXE_firecraft-cli"))
        .args(args)
        .env(TEST_DATA_VARIABLE, home)
        .env(ROUTING_VARIABLE, &google.routing)
        .env("PATH", &machine.bin)
        .env("APPDATA", home)
        .env("LOCALAPPDATA", home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env_remove("GOOGLE_APPLICATION_CREDENTIALS")
        .env_remove("FIRECRAFT_CLI_CRASH_TEST")
        .output()
        .expect("the CLI runs")
}

/// Runs `id` with `params` from a file, and `--confirm` when given.
fn run(
    machine: &Machine,
    google: &Google,
    id: &str,
    params: &Value,
    confirm: Option<&str>,
) -> Output {
    let file = machine.home().join(format!("params-{id}.json"));
    std::fs::write(&file, params.to_string()).unwrap();
    let file = file.to_string_lossy().into_owned();
    let mut args = vec!["run", id, "--params-file", &file];
    if let Some(confirm) = confirm {
        args.extend(["--confirm", confirm]);
    }
    let output = cli(machine, google, &args);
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

/// A first run finds the stand-in on the `PATH` it is given and says whether the sign-in files
/// exist, without starting anything or sending anything (CON-126).
#[test]
fn a_first_run_detects_gcloud_without_starting_it() {
    covers!(E: "CON-126", "CON-125", "CON-020");
    let machine = machine("cli-gcloud-detect");
    let google = google();
    let found = ok(&run(
        &machine,
        &google,
        "connections.detect_gcloud",
        &json!({}),
        None,
    ));
    assert_eq!(found["found"]["shown"], machine.program());
    assert_eq!(found["application_default_credentials"], false);
    assert!(found["credentials_file"].is_null());
    assert_eq!(found["confirmed"], json!([]));
    assert!(
        machine.gcloud.starts().unwrap().is_empty(),
        "nothing started"
    );
    assert!(google.oauth.received().is_empty(), "nothing sent");
    assert!(google.apis.received().is_empty(), "nothing sent");
}

/// One run adds the connection: `--confirm` carries the location's full path and the parameters
/// the account the user expects (SEC-124); the account the token belongs to is asked once, and
/// the next run tests the connection from the remembered location without a confirmation
/// (CON-021, CON-125).
#[test]
fn adding_gcloud_through_the_cli() {
    covers!(E: "CON-021", "CON-020", "SEC-124");
    let machine = machine("cli-gcloud-add");
    let google = google();
    let params = json!({
        "location": machine.program(),
        "keep": {
            "account": { "address": "user@example.com" },
            "project_id": "demo-project",
            "environment": "development",
        },
    });
    // Without the full path, nothing is started.
    let refused = failed(&run(
        &machine,
        &google,
        "connections.confirm_gcloud_location",
        &params,
        Some("gcloud"),
    ));
    assert_eq!(refused["code"], "command.confirmation_required");
    assert!(machine.gcloud.starts().unwrap().is_empty());

    let added = ok(&run(
        &machine,
        &google,
        "connections.confirm_gcloud_location",
        &params,
        Some(&machine.program()),
    ));
    assert_eq!(added["outcome"], "added", "{added}");
    let connection = &added["added"]["connection"];
    assert_eq!(connection["method"], "gcloud");
    assert_eq!(connection["principal"]["shown"], "user@example.com");
    let id = connection["id"].as_str().unwrap().to_owned();
    let starts = machine.gcloud.starts().unwrap();
    assert_eq!(starts[0], ["version", "--format=json"]);
    assert!(
        starts[1..]
            .iter()
            .all(|start| start == &["auth", "application-default", "print-access-token"])
    );
    let token_info = google
        .oauth
        .received()
        .into_iter()
        .filter(|request| request.path() == "/tokeninfo")
        .count();
    assert!(token_info >= 1);

    // The next run finds the remembered location and runs it, without the version check.
    let before = machine.gcloud.starts().unwrap().len();
    let tested = ok(&run(
        &machine,
        &google,
        "connections.test",
        &json!({ "connection": id }),
        None,
    ));
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
    let starts = machine.gcloud.starts().unwrap();
    assert_eq!(
        starts[before..],
        [["auth", "application-default", "print-access-token"]]
    );
    let detected = ok(&run(
        &machine,
        &google,
        "connections.detect_gcloud",
        &json!({}),
        None,
    ));
    assert_eq!(detected["confirmed"][0]["shown"], machine.program());
}

/// CON-021, CON-101: when the Google Cloud CLI now signs in another account than the connection's
/// principal, the CLI alone switches the connection to it in two runs: the first learns the
/// account the token names and answers with both, saving nothing; the second names both and
/// switches; the next run uses the new account's tokens.
#[test]
fn switching_a_connection_to_the_account_gcloud_now_names() {
    covers!(E: "CON-021");
    let machine = machine("cli-gcloud-switch");
    let google = google();
    let added = ok(&run(
        &machine,
        &google,
        "connections.confirm_gcloud_location",
        &json!({
            "location": machine.program(),
            "keep": {
                "account": { "address": "user@example.com" },
                "project_id": "demo-project",
                "environment": "development",
            },
        }),
        Some(&machine.program()),
    ));
    let id = added["added"]["connection"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    google
        .oauth
        .answer_token_info_with(TokenInfoAnswer::Account {
            email: String::from("other@example.com"),
            expires_in: 3599,
        });
    let switch = |params: &Value| {
        run(
            &machine,
            &google,
            "connections.switch_principal",
            params,
            None,
        )
    };
    let both = ok(&switch(&json!({ "connection": id })));
    assert_eq!(both["outcome"], "confirm_needed", "{both}");
    assert_eq!(both["principal"]["shown"], "user@example.com", "{both}");
    assert_eq!(both["account"]["shown"], "other@example.com", "{both}");
    let tested = ok(&run(
        &machine,
        &google,
        "connections.test",
        &json!({ "connection": id }),
        None,
    ));
    assert_eq!(
        tested["connection"]["state"]["code"], "auth.gcloud.account_mismatch",
        "nothing was saved: {tested}"
    );

    let refused = failed(&switch(
        &json!({ "connection": id, "address": "other@example.com", "replaces": "other@example.com" }),
    ));
    assert_eq!(refused["code"], "connections.gcloud.no_switch_offered");

    let switched = ok(&switch(
        &json!({ "connection": id, "address": "other@example.com", "replaces": "user@example.com" }),
    ));
    assert_eq!(switched["outcome"], "switched", "{switched}");
    assert_eq!(switched["replaced"]["shown"], "user@example.com");
    assert_eq!(
        switched["connection"]["principal"]["shown"],
        "other@example.com"
    );
    let tested = ok(&run(
        &machine,
        &google,
        "connections.test",
        &json!({ "connection": id }),
        None,
    ));
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
    assert_eq!(
        tested["connection"]["principal"]["shown"],
        "other@example.com"
    );
}
