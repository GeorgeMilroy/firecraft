//! The acceptance scenarios of spec 005 section 11 that the CLI can play, each as a test named
//! after its scenario (QA-033): every request goes to the test kit's stand-ins on loopback, the
//! store is in the test's own folder, and `gcloud` is the stand-in program.
//!
//! Scenario 7 and 8 need the web app, and 9 to 11 Google sign-in on desktop: other tests play
//! them (see `xtask/src/scenarios.rs` for the list).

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

use end_to_end::{
    Google, Machine, ServiceKey, assert_nowhere, fact, files_under, outcomes, routed_machine,
};
use firecraft_ports::EgressPolicy;
use firecraft_testkit::covers;
use firecraft_testkit::standins::assert_only_allowed_hosts;
use firecraft_testkit::standins::gcloud::{FakeGcloud, Recorded, recorded};
use firecraft_testkit::standins::oauth::{InvalidGrant, TokenAnswer};
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use serde_json::{Value, json};

/// The version check's answer, as the other `gcloud` tests give it.
const VERSION: Recorded = Recorded {
    stdout: b"{\"Google Cloud SDK\": \"500.0.0\"}\n",
    stderr: b"",
    status: 0,
    source: "KC-350",
    placeholder: true,
};

/// Adds a service account connection of `key` tagged `environment`, and returns what the
/// command returned.
fn add_key(machine: &Machine, key: &ServiceKey, name: &str, environment: &str) -> Value {
    machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": name, "environment": environment }),
    )
}

/// Scenario 1, "Service account, end to end": a valid key for the project is added, tagged
/// Development; the test passes per service, the connection is listed, the key file is not
/// referenced again, and no plaintext key exists anywhere under the store directory.
#[test]
fn service_account_end_to_end() {
    covers!(E: "SEC-001", "CON-010", "CON-002", "SEC-006");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    google.oauth.verify_with(key.public());
    let machine = routed_machine("scenario-service-account", &google);
    // The key file as the user keeps it, outside the store directory.
    let kept = machine.home().join("demo-project-key.json");
    std::fs::write(&kept, key.file()).unwrap();
    let before = std::fs::read(&kept).unwrap();

    let added = add_key(&machine, &key, "Demo development", "development");
    let connection = &added["connection"];
    assert_eq!(connection["environment"], "development");
    assert_eq!(connection["state"]["state"], "ready", "{added}");
    // The test passes per service.
    let tested = outcomes(&added["test"]);
    assert!(tested.len() >= 4, "{tested:?}");
    assert!(
        tested.values().all(|outcome| outcome == "reachable"),
        "{tested:?}"
    );
    // Tokens come from the token endpoint, with assertions signed by this key.
    let assertions = google.oauth.assertions();
    assert!(!assertions.is_empty());
    assert!(
        assertions
            .iter()
            .all(|assertion| assertion.claim("iss") == Some(key.account.as_str()))
    );

    // It is listed by the next run, which reads nothing of the key file.
    let listed = machine.connections();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], connection["id"]);
    assert_eq!(listed[0]["name"], "Demo development");
    assert_eq!(
        std::fs::read(&kept).unwrap(),
        before,
        "the file is untouched"
    );
    std::fs::remove_file(&kept).unwrap();
    let id = connection["id"].as_str().unwrap();
    let tested = machine.ok("connections.test", &json!({ "connection": id }));
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");

    // Nothing under the store directory names the file, and no form of the key is in clear.
    let path = kept.to_string_lossy().into_owned();
    assert_nowhere(
        &machine.data(),
        &[
            (String::from("the key file's path"), path.into_bytes()),
            (
                String::from("the key file's name"),
                b"demo-project-key".to_vec(),
            ),
        ],
    );
    assert_nowhere(&machine.data(), &key.forms());
    assert!(!files_under(&machine.data()).is_empty());
}

/// Scenario 2, "Malicious key file": a key file whose `token_uri` names another host. Tokens
/// are still asked of Google's endpoint, and no request reaches the other host.
#[test]
fn malicious_key_file() {
    covers!(E: "QA-046", "CON-011");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    google.oauth.verify_with(key.public());
    // The other host: a server on another loopback address, which plays another machine. macOS
    // answers on `127.0.0.1` alone, so there is nothing to listen on there: the key files then
    // name that address with no server behind it, and the egress record below is what shows
    // that nothing was sent to it.
    let other = std::net::Ipv4Addr::new(127, 0, 0, 2);
    let elsewhere = (!cfg!(target_os = "macos")).then(|| {
        Server::start_at(
            other,
            Arc::new(|_: &ReceivedRequest, _: &[u8]| Answer::json(200, "{}", "KC-001"))
                as Arc<Handler>,
        )
        .unwrap()
    });
    let address = elsewhere.as_ref().map_or_else(
        || std::net::SocketAddr::from((other, 9)).to_string(),
        |server| server.address().to_string(),
    );
    let machine = routed_machine("scenario-malicious-key", &google);
    for token_uri in [
        format!("http://{address}/token"),
        format!("https://{address}/token"),
        String::from("https://oauth2.example.invalid/token"),
    ] {
        let before = google.token_requests();
        let added = machine.ok(
            "connections.add_service_account",
            &json!({
                "key": key.file_with_token_uri(&token_uri),
                "name": token_uri,
                "environment": "development",
            }),
        );
        assert_eq!(added["connection"]["state"]["state"], "ready", "{added}");
        assert!(
            google.token_requests() > before,
            "Google's endpoint was asked"
        );
    }
    if let Some(elsewhere) = &elsewhere {
        assert!(
            elsewhere.received().is_empty(),
            "{:?}",
            elsewhere.received()
        );
    }
    // The egress record of every run names Google's hosts only (QA-046).
    let sent = machine.egress();
    assert!(!sent.is_empty());
    assert_only_allowed_hosts(&EgressPolicy::fixed(), &sent);
}

/// Scenario 3, "`gcloud` not signed in": `gcloud` is installed without credentials; picking
/// the `gcloud` method shows the command to run and stores nothing.
#[test]
fn gcloud_not_signed_in() {
    covers!(E: "CON-020", "CON-022");
    let google = Google::start();
    let mut machine = routed_machine("scenario-gcloud-not-signed-in", &google);
    let bin = machine.root().join("Cloud SDK").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gcloud = FakeGcloud::install(&bin, &recorded::NOT_SIGNED_IN).unwrap();
    gcloud
        .play_by_args(&VERSION, &recorded::NOT_SIGNED_IN)
        .unwrap();
    machine.search_path(&bin);
    let program = gcloud.program().to_string_lossy().into_owned();

    let found = machine.ok("connections.detect_gcloud", &json!({}));
    assert_eq!(found["found"]["shown"], program.as_str());
    let refused = end_to_end::failed(&machine.run(
        "connections.confirm_gcloud_location",
        &json!({
            "location": program,
            "keep": {
                "account": { "address": "user@example.com" },
                "project_id": "demo-project",
                "environment": "development",
            },
        }),
        Some(&program),
    ));
    assert_eq!(
        fact(&refused, "command"),
        Some(&json!("gcloud auth application-default login")),
        "{refused}"
    );
    // What `gcloud` wrote is never shown.
    assert!(!refused.to_string().contains("PLACEHOLDER"), "{refused}");
    // `gcloud` was asked for a token, and nothing else was started or sent.
    let starts = gcloud.starts().unwrap();
    assert!(
        starts[1..]
            .iter()
            .all(|start| start == &["auth", "application-default", "print-access-token"]),
        "{starts:?}"
    );
    assert_eq!(google.requests(), 0);
    assert_eq!(machine.connections(), Vec::<Value>::new());
    assert_eq!(machine.records("credentials"), 0);
}

/// The answer each emulator alone gives to its identifying request (KC-177, KC-311).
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

/// A hub that lists `emulators`, and an Emulator UI that names their project.
fn hub_and_ui(emulators: &[(&str, u16)]) -> (Server, Server) {
    let listed: serde_json::Map<String, Value> = emulators
        .iter()
        .map(|(name, port)| {
            (
                (*name).to_owned(),
                json!({"name": name, "host": "127.0.0.1", "port": port}),
            )
        })
        .collect();
    let list = Value::Object(listed.clone()).to_string();
    let hub = Server::start(Arc::new(move |request: &ReceivedRequest, _: &[u8]| {
        if request.path() == "/emulators" {
            Answer::json(200, &list, "KC-018")
        } else {
            Answer::json(404, "{}", "KC-018")
        }
    }) as Arc<Handler>)
    .unwrap();
    let mut config = listed;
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
    (hub, ui)
}

/// Scenario 4, "Emulator discovery": with Firestore and Authentication running, both are
/// offered with their ports; the saved connection is tagged Local and cannot be re-tagged.
#[test]
fn emulator_discovery() {
    covers!(E: "CON-030", "CON-033");
    let machine = Machine::new("scenario-emulator-discovery");
    let firestore = emulator("firestore");
    let auth = emulator("auth");
    let (hub, ui) = hub_and_ui(&[
        ("firestore", firestore.address().port()),
        ("auth", auth.address().port()),
    ]);
    machine.ok(
        "settings.set",
        &json!({"key": "behavior.emulator_hub_port", "value": hub.address().port()}),
    );
    machine.ok(
        "settings.set",
        &json!({"key": "behavior.emulator_ui_port", "value": ui.address().port()}),
    );

    let found = machine.ok("connections.discover_emulators", &json!({}));
    let mut offered: Vec<(String, u64)> = found["emulators"]
        .as_array()
        .unwrap()
        .iter()
        .map(|emulator| {
            (
                emulator["service"].as_str().unwrap().to_owned(),
                emulator["address"]["port"]
                    .as_u64()
                    .or_else(|| emulator["port"].as_u64())
                    .unwrap_or_else(|| panic!("no port in {emulator}")),
            )
        })
        .collect();
    offered.sort();
    assert_eq!(
        offered,
        [
            (
                String::from("authentication"),
                u64::from(auth.address().port())
            ),
            (
                String::from("firestore"),
                u64::from(firestore.address().port())
            ),
        ]
    );

    let added = machine.ok(
        "connections.add_emulator",
        &json!({
            "environment": "production",
            "firestore": format!("127.0.0.1:{}", firestore.address().port()),
            "authentication": format!("127.0.0.1:{}", auth.address().port()),
        }),
    );
    assert_eq!(added["connection"]["environment"], "local");
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    // Re-tagging is refused, and the tag stays Local.
    for tag in ["production", "staging", "development"] {
        let refused = machine.fails(
            "connections.update",
            &json!({ "connection": id, "environment": tag }),
        );
        assert_eq!(refused["category"], "invalid_input", "{refused}");
    }
    assert_eq!(machine.connections()[0]["environment"], "local");
}

/// Scenario 5, "Read-only twin": a Production connection duplicated as read-only; a write
/// command through the twin (in M1 the test kit's write command) is rejected before any request
/// is sent.
#[test]
fn read_only_twin() {
    covers!(E: "SEC-050", "CON-062");
    let google = Google::start();
    let machine = routed_machine("scenario-read-only-twin", &google);
    let added = machine.ok(
        "connections.add_access_token",
        &json!({
            "token": "synthetic-pasted-token",
            "project_id": "demo-project",
            "name": "Demo production",
            "environment": "production",
        }),
    );
    let original = added["connection"]["id"].as_str().unwrap().to_owned();
    let twin = machine.ok(
        "connections.duplicate",
        &json!({ "connection": original, "name": "Demo production (read-only)", "read_only": true }),
    );
    let twin = twin["id"].as_str().unwrap().to_owned();
    assert_ne!(twin, original);
    let listed = machine.connections();
    let twin_view = listed
        .iter()
        .find(|view| view["id"] == twin.as_str())
        .unwrap();
    assert_eq!(twin_view["read_only"], true, "{twin_view}");
    assert_eq!(twin_view["environment"], "production", "{twin_view}");

    let sent = google.requests();
    let refused = machine.fails("testkit.probes.write", &json!({ "connection": twin }));
    // Refused by the read-only rule of the safety policy, which a CLI run applies with the
    // marks of the saved connections.
    assert_eq!(refused["code"], "safety.read_only", "{refused}");
    assert_eq!(
        fact(&refused, "rule"),
        Some(&json!("read_only")),
        "{refused}"
    );
    assert_eq!(fact(&refused, "effect"), Some(&json!("write")), "{refused}");
    assert_eq!(google.requests(), sent, "nothing was sent");
    // The original is not read-only: the same write through it passes the policy.
    let ran = machine.ok("testkit.probes.write", &json!({ "connection": original }));
    assert_eq!(ran["runs"], 1, "{ran}");
}

/// Scenario 6, "Revoked key": the token endpoint answers `invalid_grant`; when a request is
/// made, the connection shows "needs attention" with the next step, and its settings remain.
#[test]
fn revoked_key() {
    covers!(E: "CON-053");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    google.oauth.verify_with(key.public());
    let machine = routed_machine("scenario-revoked-key", &google);
    let added = add_key(&machine, &key, "Demo staging", "staging");
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    machine.confirmed(
        "connections.update",
        &json!({ "connection": id, "read_only": true }),
        "Demo staging",
    );
    let before = machine.connections()[0].clone();

    google
        .oauth
        .answer_tokens_with(TokenAnswer::InvalidGrant(InvalidGrant::Account));
    let tested = machine.ok("connections.test", &json!({ "connection": id }));
    let state = &tested["connection"]["state"];
    // The state says why, by the error's category and code, from which the interface names
    // the next step: give the connection a new key (or set the clock right, which an
    // `invalid_grant` without a time on it cannot be told from, KC-262).
    assert_eq!(state["state"], "needs_attention", "{tested}");
    assert_eq!(state["category"], "auth", "{tested}");
    assert!(
        state["code"].as_str().unwrap().starts_with("auth.token."),
        "{tested}"
    );
    // Nothing was probed with a token that could not be had.
    for service in outcomes(&tested["test"]).values() {
        assert_ne!(service, "reachable");
    }
    // Its settings remain.
    let after = machine.connections()[0].clone();
    for field in [
        "id",
        "name",
        "environment",
        "read_only",
        "project_id",
        "method",
    ] {
        assert_eq!(after[field], before[field], "{field}: {after}");
    }
    assert_eq!(machine.records("credentials"), 1);
}
