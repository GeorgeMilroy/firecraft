//! The safety policy and the failure paths through the built CLI binary: a read-only connection
//! refuses every `write` and `destructive` command of the registry before anything is sent
//! (SEC-050, QA-051); each failure path of QA-032 ends with its category and code and leaves
//! nothing saved or sent that should not be; and no proxy named by the environment is used
//! (SEC-028).
//!
//! Every request goes to the test kit's stand-ins on loopback, and the store is in the test's own
//! folder (see `end_to_end`).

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

use end_to_end::{Google, Machine, ServiceKey, fact, routed_machine};
use firecraft_platform_native::{NativeHttpClient, RedbStore, SystemClock};
use firecraft_ports::routing::RoutingTable;
use firecraft_ports::{KeyRange, KvStore, Logger, RingBufferSink, WriteBatch};
use firecraft_store::layout::RECORDS;
use firecraft_testkit::covers;
use firecraft_testkit::kv::block_on;
use firecraft_testkit::standins::ProxyRecorder;
use firecraft_testkit::standins::apis::{Probe, ProbeAnswer};
use firecraft_testkit::standins::server::{Fault, Server};
use serde_json::{Value, json};

const PASTED: &str = "synthetic-pasted-token";

fn add_pasted(machine: &Machine, name: &str, environment: &str) -> String {
    let added = machine.ok(
        "connections.add_access_token",
        &json!({
            "token": PASTED,
            "project_id": "demo-project",
            "name": name,
            "environment": environment,
        }),
    );
    added["connection"]["id"].as_str().unwrap().to_owned()
}

/// The commands of the registry, as `commands list --json` gives them.
fn registry(machine: &Machine) -> Vec<Value> {
    end_to_end::ok(&machine.cli(&["commands", "list", "--json"]))["commands"]
        .as_array()
        .unwrap()
        .clone()
}

/// Parameters that `command` reads whole, on the connection `id`: parameters are read before the
/// policy judges.
fn complete(command: &str, id: &str) -> Value {
    const TIME: &str = "2026-12-19T10:15:30Z";
    let more = match command {
        "testkit.probes.write" => return json!({ "connection": id }),
        "activity.undo" => json!({"entry": 1}),
        "firestore.documents.create" => json!({"collection": "users"}),
        "firestore.documents.duplicate" => json!({"path": "users/alice"}),
        "firestore.documents.update" => {
            json!({"path": "users/alice", "update_time": TIME, "fields": {}})
        }
        "firestore.documents.delete" => json!({"path": "users/alice", "update_time": TIME}),
        "firestore.documents.delete_selected" | "firestore.documents.update_many" => {
            json!({"documents": [{"path": "users/alice", "update_time": TIME}]})
        }
        other => panic!("{other} is not known here: give its parameters"),
    };
    let mut params = json!({"connection": id, "database": "(default)"});
    for (name, value) in more.as_object().unwrap() {
        params[name] = value.clone();
    }
    params
}

/// A read-only connection refuses every `write` and `destructive` command of the registry
/// before any request is sent, by the read-only rule (SEC-050, QA-032). The test kit's write
/// command stands for the services that later milestones add; each of them joins the loop as it
/// is registered, and a command that names its connection otherwise than by `connection` fails
/// the test until the loop learns it (QA-051).
#[test]
fn a_read_only_connection_refuses_every_write_and_destructive_command() {
    covers!(E: "SEC-050", "QA-051", "QA-032");
    let google = Google::start();
    let machine = routed_machine("cli-read-only", &google);
    let id = add_pasted(&machine, "Demo production", "production");
    machine.confirmed(
        "connections.update",
        &json!({ "connection": id, "read_only": true }),
        "Demo production",
    );
    assert_eq!(machine.connections()[0]["read_only"], true);

    let gated: Vec<Value> = registry(&machine)
        .into_iter()
        .filter(|command| ["write", "destructive"].contains(&command["effect"].as_str().unwrap()))
        .collect();
    assert!(!gated.is_empty(), "the test kit's write command is listed");
    let before = machine.connections();
    for command in &gated {
        let name = command["id"].as_str().unwrap();
        assert!(
            command["params"]["properties"]["connection"].is_object(),
            "{name} names its connection otherwise: teach this test how"
        );
        let sent = google.requests();
        let refused = machine.fails(name, &complete(name, &id));
        // Each run is a new process: the gate reads the saved connections' marks before it
        // judges, so the refusal names the read-only connection and not an unknown one.
        assert_eq!(refused["code"], "safety.read_only", "{name}: {refused}");
        assert_eq!(refused["category"], "permission", "{name}: {refused}");
        assert_eq!(
            fact(&refused, "rule"),
            Some(&json!("read_only")),
            "{name}: {refused}"
        );
        assert_eq!(
            fact(&refused, "effect"),
            Some(&command["effect"]),
            "{name}: {refused}"
        );
        assert_eq!(google.requests(), sent, "{name} sent nothing");
    }
    assert_eq!(machine.connections(), before, "nothing was changed");
}

/// A write through a Production connection that is not read-only passes the policy in M1: the
/// confirmations of SEC-052 for Production arrive in M2, and the read-only rule does not apply
/// (QA-032).
#[test]
fn a_write_through_a_production_connection_passes_the_policy() {
    covers!(E: "QA-032");
    let google = Google::start();
    let machine = routed_machine("cli-production-write", &google);
    let id = add_pasted(&machine, "Demo production", "production");
    let ran = machine.ok("testkit.probes.write", &json!({ "connection": id }));
    assert_eq!(ran["runs"], 1);
}

/// Permission denied: the test names the service, the category `permission` and the missing
/// permission, and the connection is kept, ready for the other services (QA-032, CON-002).
#[test]
fn permission_denied_names_the_service_and_the_permission() {
    covers!(E: "QA-032");
    let google = Google::start();
    let key = ServiceKey::new("reader");
    google.oauth.verify_with(key.public());
    google
        .apis
        .answer(Probe::FirestoreDatabases, ProbeAnswer::PermissionDenied);
    let machine = routed_machine("cli-permission", &google);
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Reader", "environment": "development" }),
    );
    let services = added["test"]["services"].as_array().unwrap();
    let firestore = services
        .iter()
        .find(|service| service["service"] == "firestore")
        .unwrap();
    assert_eq!(firestore["outcome"], "refused", "{firestore}");
    assert_eq!(firestore["category"], "permission", "{firestore}");
    assert_eq!(firestore["code"], "google.permission_denied", "{firestore}");
    assert_eq!(
        firestore["permission"]["details"], "datastore.databases.list",
        "{firestore}"
    );
    for other in services
        .iter()
        .filter(|service| service["service"] != "firestore")
    {
        assert_eq!(other["outcome"], "reachable", "{other}");
    }
    assert_eq!(machine.connections().len(), 1);
}

/// Every Google host the CLI may ask, routed to a port where nothing listens.
fn nowhere() -> RoutingTable {
    let closed = firecraft_testkit::loopback_listener()
        .unwrap()
        .local_addr()
        .unwrap();
    let mut table = RoutingTable::new()
        .with_route("oauth2.googleapis.com", closed)
        .unwrap();
    let mut hosts: Vec<&str> = Probe::ALL.iter().map(|probe| probe.host()).collect();
    hosts.sort_unstable();
    hosts.dedup();
    for host in hosts {
        table = table.with_route(host, closed).unwrap();
    }
    table
}

/// Offline: every connection is refused. A key is still imported and its connection saved with
/// the test that says why each service failed (category `network`, code `network.connect`), as
/// CON-002 asks; a command that needs an answer fails with the same category; and no request
/// reached anything (QA-032).
#[test]
fn offline_reports_the_network_and_sends_nothing() {
    covers!(E: "QA-032");
    let key = ServiceKey::new("deploy");
    let mut machine = Machine::new("cli-offline");
    machine.route(&nowhere());
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Offline", "environment": "development" }),
    );
    let services = added["test"]["services"].as_array().unwrap();
    assert_eq!(services.len(), 4, "{added}");
    for service in services {
        assert_eq!(service["outcome"], "failed", "{service}");
        assert_eq!(service["category"], "network", "{service}");
        assert_eq!(service["code"], "network.connect", "{service}");
    }
    let id = added["connection"]["id"].as_str().unwrap();
    let listed = machine.fails("projects.list", &json!({ "connection": id }));
    assert_eq!(listed["category"], "network", "{listed}");
    assert_eq!(listed["code"], "network.connect", "{listed}");
    end_to_end::assert_nowhere(&machine.data(), &key.forms());
}

/// `google`'s token endpoint, and the project listing's host routed to a server that fails as
/// `fault` says.
fn listing_fails(google: &Google, faulty: &Server) -> RoutingTable {
    google
        .oauth
        .routing()
        .unwrap()
        .with_route(Probe::ProjectList.host(), faulty.address())
        .unwrap()
}

/// Offline beyond a refused connection: the project listing's host accepts the connection, reads
/// the request and then says nothing. The CLI waits until its read limit (30 seconds), then fails
/// with the category `network` and the code `network.timeout`, and the saved connection is as it
/// was (QA-032).
#[test]
fn a_connection_that_says_nothing_ends_at_the_limit_with_the_network_as_cause() {
    covers!(E: "QA-032");
    let google = Google::start();
    let (mut machine, id) = machine_with_a_connection(&google, "cli-silent");
    let before = machine.connections();
    let silent = Server::start_faulty(Fault::Silent).unwrap();
    machine.route(&listing_fails(&google, &silent));
    let listed = machine.fails("projects.list", &json!({ "connection": id }));
    assert_eq!(listed["category"], "network", "{listed}");
    assert_eq!(listed["code"], "network.timeout", "{listed}");
    assert_eq!(silent.received().len(), 1, "the request arrived");
    assert_eq!(machine.connections(), before);
}

/// Offline in the middle of an answer: the project listing's host sends the head of an answer
/// and part of its body, then ends the connection. The CLI fails with the category `network`
/// and the code `network.body`, and nothing of the partial answer is kept (QA-032).
#[test]
fn a_connection_that_ends_in_the_middle_of_an_answer_reports_the_network() {
    covers!(E: "QA-032");
    let google = Google::start();
    let (mut machine, id) = machine_with_a_connection(&google, "cli-cut");
    let before = machine.connections();
    let cut = Server::start_faulty(Fault::EndsMidAnswer).unwrap();
    machine.route(&listing_fails(&google, &cut));
    let listed = machine.fails("projects.list", &json!({ "connection": id }));
    assert_eq!(listed["category"], "network", "{listed}");
    assert_eq!(listed["code"], "network.body", "{listed}");
    assert!(!listed.to_string().contains("demo-"), "{listed}");
    assert_eq!(cut.received().len(), 1, "the request arrived");
    assert_eq!(machine.connections(), before);
}

/// Offline because a name does not resolve: the project listing's host is routed as a name
/// that does not resolve, which the test build of the desktop adapter answers as a failed lookup
/// of its resolver does, without asking the real one. The CLI fails with the category `network`
/// and the code `network.connect`, ends with the exit code of the other failures, nothing reached
/// a stand-in for the listing, and the saved connection is as it was (QA-032).
#[test]
fn a_name_that_does_not_resolve_reports_the_network() {
    covers!(E: "QA-032");
    let google = Google::start();
    let (mut machine, id) = machine_with_a_connection(&google, "cli-unresolved");
    let before = machine.connections();
    let asked = google.apis.received().len();
    let unresolved = google
        .oauth
        .routing()
        .unwrap()
        .with_route(
            Probe::ProjectList.host(),
            NativeHttpClient::UNRESOLVED_ROUTE,
        )
        .unwrap();
    machine.route(&unresolved);
    // `fails` holds the exit code to 1, as for the silent host and the answer cut off.
    let listed = machine.fails("projects.list", &json!({ "connection": id }));
    assert_eq!(listed["category"], "network", "{listed}");
    assert_eq!(listed["code"], "network.connect", "{listed}");
    assert_eq!(
        google.apis.received().len(),
        asked,
        "nothing reached the APIs"
    );
    // The request was recorded under the host the CLI named, then failed before anything left.
    let listing = Probe::ProjectList.host();
    assert!(
        machine.egress().iter().any(|entry| entry.host == listing),
        "{:?}",
        machine.egress()
    );
    assert_eq!(machine.connections(), before);
}

fn logger() -> Logger {
    Logger::new(
        Arc::new(RingBufferSink::default()),
        Arc::new(SystemClock::new()),
    )
}

/// Spoils the stored settings record of `machine`'s store, as a disk error would: the record no
/// longer passes authentication.
fn spoil_settings(machine: &Machine) -> Vec<u8> {
    block_on(async {
        let kv = RedbStore::open(machine.data().join("store"), logger())
            .await
            .unwrap();
        let entries = kv.scan(RECORDS, KeyRange::all(), usize::MAX).await.unwrap();
        let (key, mut value) = entries
            .into_iter()
            .find(|(key, _)| key.starts_with(b"settings/"))
            .expect("a settings record");
        let last = value.len() - 1;
        value[last] ^= 0x01;
        kv.write(WriteBatch::new().put(RECORDS, key, value.clone()))
            .await
            .unwrap();
        kv.close();
        value
    })
}

/// A conflict: the stored settings record no longer passes authentication. Changing a setting
/// is refused with the category `conflict` and the record is set aside, not replaced (QA-032,
/// LOC-015).
#[test]
fn a_conflict_leaves_the_unreadable_record_in_place() {
    covers!(E: "QA-032");
    let machine = Machine::new("cli-conflict");
    machine.ok(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    );
    let spoiled = spoil_settings(&machine);
    let refused = machine.fails(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "light"}),
    );
    assert_eq!(refused["category"], "conflict", "{refused}");
    assert_eq!(refused["code"], "store.record.unreadable", "{refused}");
    let stored = block_on(async {
        let kv = RedbStore::open(machine.data().join("store"), logger())
            .await
            .unwrap();
        let found = kv
            .scan(RECORDS, KeyRange::all(), usize::MAX)
            .await
            .unwrap()
            .into_iter()
            .find(|(key, _)| key.starts_with(b"settings/"))
            .map(|(_, value)| value);
        kv.close();
        found
    });
    assert_eq!(stored, Some(spoiled), "the record is kept as it was");
}

/// Invalid input: a key file that is not JSON, or not a key, is refused with the category
/// `invalid_input` and a code that names the fault, without quoting the file; nothing is saved
/// and nothing sent (QA-032, CON-010).
#[test]
fn invalid_input_saves_and_sends_nothing() {
    covers!(E: "QA-032");
    let google = Google::start();
    let machine = routed_machine("cli-invalid", &google);
    let key = ServiceKey::new("deploy");
    let mut wrong_type: Value = serde_json::from_str(&key.file()).unwrap();
    wrong_type["type"] = json!("authorized_user");
    for file in [
        String::from("{ not json synthetic-marker"),
        wrong_type.to_string(),
        String::from("{\"project_id\": \"demo-project\"}"),
    ] {
        let refused = machine.fails(
            "connections.add_service_account",
            &json!({ "key": file, "name": "Broken", "environment": "development" }),
        );
        assert_eq!(refused["category"], "invalid_input", "{refused}");
        assert!(refused["code"].as_str().unwrap().contains('.'), "{refused}");
        assert!(
            !refused.to_string().contains("synthetic-marker"),
            "{refused}"
        );
        assert!(!refused.to_string().contains("demo-project"), "{refused}");
    }
    // Parameters that do not fit the command are refused too.
    let refused = machine.fails(
        "connections.add_access_token",
        &json!({ "token": PASTED, "project_id": "demo-project", "colour": "red" }),
    );
    assert_eq!(refused["category"], "invalid_input", "{refused}");
    assert_eq!(google.requests(), 0, "nothing was sent");
    assert_eq!(machine.connections(), Vec::<Value>::new());
    assert_eq!(machine.records("credentials"), 0);
    end_to_end::assert_nowhere(&machine.data(), &key.forms());
}

/// A machine routed to `google` with one service account connection, added and tested once, and
/// that connection's id.
fn machine_with_a_connection(google: &Google, name: &str) -> (Machine, String) {
    let key = ServiceKey::new("deploy");
    let machine = routed_machine(name, google);
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Slow", "environment": "development" }),
    );
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    (machine, id)
}

/// The variable of a test build of the CLI that names its trigger file: each appearance of the
/// file is one interrupt, taken exactly as Ctrl+C.
const INTERRUPT_FILE_VARIABLE: &str = "FIRECRAFT_TEST_INTERRUPT_FILE";

/// Cancellation through the binary, on every system (QA-032, ARC-037): an interrupt while a
/// connection test waits for the token endpoint ends the CLI with 130 and the category
/// `cancelled`, and the connection keeps its earlier test.
///
/// - macOS and Linux: the interrupt is a real SIGINT (what Ctrl+C sends), sent with `kill` to the
///   child this test started. The test cannot know when the CLI has installed its handler, so it
///   waits a little before the signal, and longer on each attempt that found the CLI still
///   starting (which the signal then ends the default way).
/// - Windows: no safe code can send a console Ctrl+C to one other process without reaching the
///   test runner too, so the interrupt is the test build's trigger file, which the CLI's handler
///   takes exactly as Ctrl+C. It is made once the token request has reached the stand-in, so
///   the command is known to be waiting.
///
/// The trace allows no test compiled on one system alone, so one test holds both branches.
#[test]
fn an_interrupt_cancels_a_waiting_command_on_every_system() {
    covers!(E: "QA-032");
    let google = Google::start();
    let (mut machine, id) = machine_with_a_connection(&google, "cli-cancel");
    let before = machine.connections()[0]["last_test"].clone();
    google
        .oauth
        .answer_tokens_with(firecraft_testkit::standins::oauth::TokenAnswer::Slow(
            std::time::Duration::from_secs(60),
        ));
    let trigger = machine.root().join("interrupt");
    machine.set(INTERRUPT_FILE_VARIABLE, &trigger.to_string_lossy());
    let params = machine.root().join("cancel.json");
    std::fs::write(&params, json!({ "connection": id }).to_string()).unwrap();
    let params = params.to_string_lossy().into_owned();
    let args = ["run", "connections.test", "--params-file", &params];
    let output = if cfg!(windows) {
        let asked = google.oauth.received().len();
        let mut child = machine.command(&args);
        let deadline = std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(30))
            .unwrap();
        // The command waits once its token request has reached the stand-in.
        while google.oauth.received().len() == asked {
            assert!(
                child.try_wait().unwrap().is_none(),
                "the CLI ended before it asked for a token"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "the CLI never asked for a token"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::write(&trigger, b"").unwrap();
        child.wait_with_output().unwrap()
    } else {
        let mut outcome = None;
        for wait in [500_u64, 1_500, 4_000] {
            let child = machine.command(&args);
            // The child this test started, by the id its handle gives.
            let child_id = child.id().to_string();
            std::thread::sleep(std::time::Duration::from_millis(wait));
            #[expect(
                clippy::disallowed_methods,
                reason = "on Unix the test interrupts the CLI it started with `kill`"
            )]
            let killed = std::process::Command::new("kill")
                .args(["-INT", &child_id])
                .status()
                .unwrap();
            assert!(killed.success());
            let output = child.wait_with_output().unwrap();
            if output.status.code().is_some() {
                outcome = Some(output);
                break;
            }
        }
        outcome.expect("the CLI never caught the interrupt")
    };
    assert_eq!(output.status.code(), Some(130), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let error: Value = serde_json::from_slice::<Value>(&output.stderr).unwrap()["error"].clone();
    assert_eq!(error["category"], "cancelled", "{error}");
    assert_eq!(error["code"], "command.cancelled", "{error}");
    // Nothing half-written: the trigger was taken, and the connection keeps its earlier test.
    assert!(!trigger.exists());
    assert_eq!(machine.connections()[0]["last_test"], before);
}

/// No proxy named by the environment takes effect: with `HTTPS_PROXY`, `HTTP_PROXY` and
/// `ALL_PROXY` (in both letter cases) naming a recorder of the test kit, a connection is added
/// and tested through the stand-ins, and nothing reaches the recorder (SEC-028).
#[test]
fn proxy_variables_take_no_effect_in_the_cli() {
    covers!(E: "SEC-028");
    let google = Google::start();
    let recorder = ProxyRecorder::start().unwrap();
    let key = ServiceKey::new("deploy");
    let mut machine = routed_machine("cli-proxy", &google);
    for name in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        machine.set(name, &recorder.url());
    }
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Proxied", "environment": "development" }),
    );
    assert_eq!(added["connection"]["state"]["state"], "ready", "{added}");
    let id = added["connection"]["id"].as_str().unwrap();
    machine.ok("connections.test", &json!({ "connection": id }));
    add_pasted(&machine, "Pasted", "staging");
    assert!(google.requests() > 0);
    assert!(recorder.received().is_empty(), "{:?}", recorder.received());
}
