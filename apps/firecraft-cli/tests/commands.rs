//! Commands of the registry that no other end-to-end test runs, each through the built CLI binary
//! (PRD-020, QA-051), and emulator discovery as the desktop app runs it at start, with the probes
//! of the default ports when no hub answers (CON-117, CON-119).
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

use end_to_end::{Google, Machine, ServiceKey, routed_machine};
use firecraft_testkit::covers;
use firecraft_testkit::standins::gcloud::{FakeGcloud, Recorded, recorded};
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use serde_json::{Value, json};

const CLIENT_ID: &str = "1234567890-synthetic.apps.googleusercontent.com";
const CLIENT_SECRET: &str = "synthetic-client-secret-0123456789";

/// The version check's answer, as the other `gcloud` tests give it.
const VERSION: Recorded = Recorded {
    stdout: b"{\"Google Cloud SDK\": \"500.0.0\"}\n",
    stderr: b"",
    status: 0,
    source: "KC-350",
    placeholder: true,
};

fn add_key(machine: &Machine, key: &ServiceKey, name: &str) -> String {
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": name, "environment": "development" }),
    );
    added["connection"]["id"].as_str().unwrap().to_owned()
}

/// `settings.reset` puts a section back to its defaults, and `store.open` opens the store and
/// says so (PRD-020).
#[test]
fn settings_reset_and_store_open_through_the_cli() {
    covers!(E: "PRD-020");
    let machine = Machine::new("cli-reset");
    let opened = machine.ok("store.open", &json!({}));
    assert!(opened.is_object(), "{opened}");
    machine.ok(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    );
    machine.ok(
        "settings.set",
        &json!({"key": "behavior.emulator_hub_port", "value": 9500}),
    );
    machine.ok("settings.reset", &json!({ "section": "appearance" }));
    let settings = machine.ok("settings.get", &json!({}))["settings"].clone();
    let value = |key: &str| {
        settings
            .as_array()
            .unwrap()
            .iter()
            .find(|setting| setting["key"] == key)
            .unwrap()["value"]
            .clone()
    };
    assert_eq!(value("appearance.theme"), "system");
    assert_eq!(value("behavior.emulator_hub_port"), 9500, "another section");
    machine.ok("settings.reset", &json!({}));
    let settings = machine.ok("settings.get", &json!({}))["settings"].clone();
    let hub = settings
        .as_array()
        .unwrap()
        .iter()
        .find(|setting| setting["key"] == "behavior.emulator_hub_port")
        .unwrap()["value"]
        .clone();
    assert_eq!(hub, 4400);
}

/// The commands that read without saving: `connections.check_emulator_addresses` reads typed
/// addresses as adding would, `connections.check_credential` compares a credential with the one
/// it would replace, and `connections.credential_users` lists what removing a credential takes
/// (PRD-020). Each leaves the store as it was and sends nothing.
#[test]
fn addresses_a_credential_and_its_users_are_checked_without_saving_through_the_cli() {
    covers!(E: "PRD-020", "CON-035", "CON-101", "CON-109");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    google.oauth.verify_with(key.public());
    let machine = routed_machine("cli-checks", &google);

    // Addresses, before anything is saved: this machine in clear is not marked, another machine
    // in clear is, and a text that is no address is refused with its code.
    let checked = machine.ok(
        "connections.check_emulator_addresses",
        &json!({
            "project_id": "demo-project",
            "firestore": "127.0.0.1:8080",
            "authentication": "devbox.test:9099",
            "cloud_storage": "https://tls.devbox.test:9443",
            "realtime_database": "127.0.0.1:port",
        }),
    );
    let of = |service: &str| {
        checked["addresses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["service"] == service)
            .unwrap_or_else(|| panic!("{service} is not answered: {checked}"))
            .clone()
    };
    assert_eq!(of("firestore")["address"]["not_encrypted"], false);
    assert_eq!(of("firestore")["address"]["port"], 8080);
    assert_eq!(of("authentication")["address"]["host"], "devbox.test");
    assert_eq!(of("authentication")["address"]["not_encrypted"], true);
    assert_eq!(of("cloud_storage")["address"]["scheme"], "https");
    assert_eq!(of("cloud_storage")["address"]["not_encrypted"], false);
    let refused = of("realtime_database");
    assert!(refused["address"].is_null(), "{refused}");
    assert_eq!(refused["refused"]["category"], "invalid_input", "{refused}");
    assert_eq!(machine.connections(), Vec::<Value>::new(), "nothing saved");
    assert_eq!(google.requests(), 0, "nothing sent");

    // A credential that would replace a connection's: a new key of the same account asks
    // nothing, a key of another account asks for the confirmation, and neither is saved.
    let id = add_key(&machine, &key, "Demo development");
    let twin = machine.ok(
        "connections.duplicate",
        &json!({ "connection": id, "name": "Demo twin" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let renewed = ServiceKey {
        pair: rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256).unwrap(),
        account: key.account.clone(),
    };
    let other = ServiceKey::new("reader");
    let sent = google.requests();
    let same = machine.ok(
        "connections.check_credential",
        &json!({ "connection": id, "key": renewed.file() }),
    );
    assert_eq!(same["principals"], "same", "{same}");
    assert_eq!(same["asks_confirmation"], false, "{same}");
    let differs = machine.ok(
        "connections.check_credential",
        &json!({ "connection": id, "key": other.file() }),
    );
    assert_eq!(differs["principals"], "both_known_differ", "{differs}");
    assert_eq!(differs["asks_confirmation"], true, "{differs}");
    assert!(
        differs["new"].to_string().contains(other.account.as_str()),
        "{differs}"
    );
    assert_eq!(machine.records("credentials"), 1, "neither key was kept");
    assert_eq!(google.requests(), sent, "nothing sent");
    end_to_end::assert_nowhere(&machine.data(), &other.forms());
    end_to_end::assert_nowhere(&machine.data(), &renewed.forms());

    // What removing the key would take: both connections that use it, and nothing is removed.
    let users = machine.ok(
        "connections.credential_users",
        &json!({ "connection": twin }),
    );
    let mut listed: Vec<&str> = users["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|connection| connection.as_str().unwrap())
        .collect();
    listed.sort_unstable();
    let mut expected = [id.as_str(), twin.as_str()];
    expected.sort_unstable();
    assert_eq!(listed, expected, "{users}");
    assert_eq!(users["kind"], "service_account_key", "{users}");
    assert_eq!(machine.connections().len(), 2, "nothing removed");
}

/// `connections.add_project` reaches another project with a credential already held,
/// `connections.set_credential` gives a connection a new key of the same account, and
/// `connections.arrange` orders and groups them (PRD-020).
#[test]
fn another_project_a_new_key_and_an_order_through_the_cli() {
    covers!(E: "PRD-020");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    let machine = routed_machine("cli-edit", &google);
    let first = add_key(&machine, &key, "First");
    let other = machine.ok(
        "connections.add_project",
        &json!({
            "from": first,
            "project_id": "demo-other-project",
            "name": "Other project",
            "environment": "staging",
        }),
    );
    let other = other["connection"]["id"].as_str().unwrap().to_owned();
    let listed = machine.connections();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["credential"], listed[1]["credential"], "one key");
    assert_eq!(machine.records("credentials"), 1);

    // A new key of the same account replaces the old one.
    let renewed = ServiceKey {
        pair: rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256).unwrap(),
        account: key.account.clone(),
    };
    google.oauth.verify_with(renewed.public());
    let set = machine.ok(
        "connections.set_credential",
        &json!({ "connection": first, "key": renewed.file() }),
    );
    assert!(set.is_object(), "{set}");
    let tested = machine.ok("connections.test", &json!({ "connection": first }));
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");

    machine.ok(
        "connections.arrange",
        &json!({ "order": [
            { "connection": other, "group": "Clients" },
            { "connection": first },
        ] }),
    );
    let listed = machine.connections();
    let position = |id: &str| {
        listed.iter().find(|view| view["id"] == id).unwrap()["position"]
            .as_u64()
            .unwrap()
    };
    assert!(position(&other) < position(&first), "{listed:?}");
    let grouped = listed
        .iter()
        .find(|view| view["id"] == other.as_str())
        .unwrap();
    assert!(
        grouped["group"].to_string().contains("Clients"),
        "{grouped}"
    );
}

/// The OAuth client commands that need no sign-in: a client is checked, saved, listed and
/// removed with its name as confirmation, and no account is signed in (PRD-020).
#[test]
fn oauth_clients_through_the_cli() {
    covers!(E: "PRD-020");
    let google = Google::start();
    let machine = routed_machine("cli-clients", &google);
    let checked = machine.ok(
        "connections.google_client.check",
        &json!({ "name": "Demo client", "client_id": CLIENT_ID, "secret": CLIENT_SECRET }),
    );
    assert!(!checked.to_string().contains(CLIENT_SECRET), "{checked}");
    assert!(checked.to_string().contains(CLIENT_ID), "{checked}");
    assert_eq!(
        machine.ok("connections.google_client.list", &json!({}))["clients"],
        json!([]),
        "checking saves nothing"
    );
    let saved = machine.ok(
        "connections.google_client.set",
        &json!({ "name": "Demo client", "client_id": CLIENT_ID, "secret": CLIENT_SECRET }),
    );
    let client = saved["client"]["id"].as_str().unwrap().to_owned();
    let listed = machine.ok("connections.google_client.list", &json!({}));
    assert_eq!(listed["clients"][0]["id"], client.as_str());
    assert_eq!(
        machine.ok("connections.google_account.list", &json!({}))["accounts"],
        json!([])
    );
    let refused = end_to_end::failed(&machine.run(
        "connections.google_client.remove",
        &json!({ "client": client }),
        None,
    ));
    assert_eq!(
        refused["code"], "command.confirmation_required",
        "{refused}"
    );
    machine.confirmed(
        "connections.google_client.remove",
        &json!({ "client": client }),
        "Demo client",
    );
    assert_eq!(
        machine.ok("connections.google_client.list", &json!({}))["clients"],
        json!([])
    );
    assert_eq!(google.requests(), 0, "nothing was sent");
}

/// The `gcloud` steps a CLI run can take: `connections.add_gcloud` examines the location found
/// and starts nothing; the decisions of `connections.answer_gcloud` and
/// `connections.answer_sign_in` do not outlive the run that made them, so a later run is told
/// there is none; and `connections.confirm_principal` is refused for a connection that offers
/// none (PRD-020, CON-020).
#[test]
fn the_decisions_of_one_run_are_not_kept_for_the_next() {
    covers!(E: "PRD-020");
    let google = Google::start();
    let mut machine = routed_machine("cli-decisions", &google);
    let bin = machine.root().join("Cloud SDK").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gcloud = FakeGcloud::install(&bin, &recorded::PRINT_ACCESS_TOKEN).unwrap();
    gcloud
        .play_by_args(&VERSION, &recorded::PRINT_ACCESS_TOKEN)
        .unwrap();
    machine.search_path(&bin);

    let examined = machine.ok("connections.add_gcloud", &json!({}));
    let decision = examined["decision"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no decision in {examined}"))
        .to_owned();
    assert!(gcloud.starts().unwrap().is_empty(), "nothing started");

    let answered = machine.fails(
        "connections.answer_gcloud",
        &json!({
            "decision": decision,
            "answer": "keep",
            "project_id": "demo-project",
            "environment": "development",
        }),
    );
    assert_eq!(
        answered["code"], "connections.gcloud.no_decision",
        "{answered}"
    );
    let signed = machine.fails(
        "connections.answer_sign_in",
        &json!({ "decision": decision, "answer": "keep" }),
    );
    assert_eq!(signed["code"], "connections.google.no_decision", "{signed}");

    let key = ServiceKey::new("deploy");
    let id = add_key(&machine, &key, "Key");
    let principal = machine.fails(
        "connections.confirm_principal",
        &json!({ "connection": id, "address": "user@example.com" }),
    );
    assert_eq!(principal["category"], "invalid_input", "{principal}");
    assert_eq!(machine.connections().len(), 1);
    assert!(gcloud.starts().unwrap().is_empty(), "nothing started");
}

/// An Emulator Hub and an Emulator UI on loopback; the hub lists `listed`.
fn hub_and_ui(listed: Value) -> (Server, Server) {
    let list = listed.to_string();
    let hub = Server::start(Arc::new(move |request: &ReceivedRequest, _: &[u8]| {
        if request.path() == "/emulators" {
            Answer::json(200, &list, "KC-018")
        } else {
            Answer::json(404, "{}", "KC-018")
        }
    }) as Arc<Handler>)
    .unwrap();
    let ui =
        Server::start(
            Arc::new(|_: &ReceivedRequest, _: &[u8]| Answer::json(404, "{}", "KC-176"))
                as Arc<Handler>,
        )
        .unwrap();
    (hub, ui)
}

fn firestore_at(address: std::net::Ipv4Addr) -> Server {
    Server::start_at(
        address,
        Arc::new(|request: &ReceivedRequest, _: &[u8]| {
            if request.path() == "/" {
                Answer::json(200, "Ok", "KC-177")
            } else {
                Answer::json(404, "{}", "KC-177")
            }
        }) as Arc<Handler>,
    )
    .unwrap()
}

fn point_discovery_at(machine: &Machine, hub: u16, ui: u16) {
    machine.ok(
        "settings.set",
        &json!({"key": "behavior.emulator_hub_port", "value": hub}),
    );
    machine.ok(
        "settings.set",
        &json!({"key": "behavior.emulator_ui_port", "value": ui}),
    );
}

/// Discovery at start: on by default it runs once, on loopback only, and adds nothing; with the
/// setting off it does not run and asks nothing (CON-117). A host the user added is asked by a
/// discovery the user starts, and not by the one at start: that part runs on Windows and Linux
/// only, since it listens on `127.0.0.2`, which macOS does not answer on.
#[test]
fn discovery_at_start_follows_its_setting_on_loopback_and_off_macos_skips_an_added_host() {
    covers!(E: "CON-117");
    let machine = Machine::new("cli-discovery-at-start");
    let local = firestore_at(std::net::Ipv4Addr::LOCALHOST);
    let (hub, ui) = hub_and_ui(json!({
        "firestore": { "name": "firestore", "host": "127.0.0.1", "port": local.address().port() },
    }));
    point_discovery_at(&machine, hub.address().port(), ui.address().port());

    let settings = machine.ok("settings.get", &json!({}));
    let at_start = settings["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setting| setting["key"] == "behavior.find_emulators_at_start")
        .unwrap()["value"]
        .clone();
    assert_eq!(at_start, true, "on by default");
    let found = machine.ok(
        "connections.discover_emulators",
        &json!({ "at_start": true }),
    );
    assert_eq!(found["ran"], true);
    assert_eq!(found["hubs"], 1);
    assert_eq!(found["emulators"].as_array().unwrap().len(), 1, "{found}");
    assert_eq!(machine.connections(), Vec::<Value>::new(), "nothing added");

    machine.ok(
        "settings.set",
        &json!({"key": "behavior.find_emulators_at_start", "value": false}),
    );
    let asked = hub.received().len();
    let skipped = machine.ok(
        "connections.discover_emulators",
        &json!({ "at_start": true }),
    );
    assert_eq!(skipped["ran"], false);
    assert_eq!(skipped["emulators"], json!([]));
    assert_eq!(hub.received().len(), asked, "the hub was not asked");
    // The user can still look.
    let looked = machine.ok("connections.discover_emulators", &json!({}));
    assert_eq!(looked["ran"], true);
    assert!(hub.received().len() > asked);
    machine.ok(
        "settings.set",
        &json!({"key": "behavior.find_emulators_at_start", "value": true}),
    );

    // An emulator host the user added: offered by a discovery the user starts when a hub
    // names it, dropped by the one at start, which stays on loopback. The host is another
    // address of the loopback range, which plays another machine; macOS answers on `127.0.0.1`
    // alone, so there is no such address to listen on there, and this part is proven on the
    // other systems.
    if cfg!(target_os = "macos") {
        return;
    }
    let remote = firestore_at(std::net::Ipv4Addr::new(127, 0, 0, 2));
    let remote_port = remote.address().port();
    machine.ok(
        "connections.add_emulator",
        &json!({
            "project_id": "demo-project",
            "name": "Remote",
            "firestore": format!("127.0.0.2:{remote_port}"),
        }),
    );
    let (named, named_ui) = hub_and_ui(json!({
        "firestore": { "name": "firestore", "host": "127.0.0.2", "port": remote_port },
    }));
    point_discovery_at(&machine, named.address().port(), named_ui.address().port());
    let started = machine.ok(
        "connections.discover_emulators",
        &json!({ "at_start": true }),
    );
    assert_eq!(started["dropped_hosts"], 1, "{started}");
    let looked = machine.ok("connections.discover_emulators", &json!({}));
    assert_eq!(looked["dropped_hosts"], 0, "{looked}");
}

/// When no Emulator Hub answers, each service is probed at its default port on loopback, and
/// only an answer that identifies the emulator is offered (CON-119, KC-017, KC-177).
#[test]
fn without_a_hub_each_default_port_is_probed() {
    covers!(E: "CON-119");
    let machine = Machine::new("cli-default-ports");
    // A hub and an Emulator UI that are not running: their ports were free a moment ago.
    let closed = |_: ()| {
        firecraft_testkit::loopback_listener()
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    point_discovery_at(&machine, closed(()), closed(()));
    let found = machine.ok("connections.discover_emulators", &json!({}));
    assert_eq!(found["ran"], true);
    assert_eq!(found["hubs"], 0);
    assert_eq!(found["probed"], true, "{found}");
    // Whatever runs on this machine's default ports: only an emulator that identified itself,
    // at its own service's default port (KC-017), on loopback.
    let defaults = [
        ("firestore", 8080),
        ("authentication", 9099),
        ("realtime_database", 9000),
        ("cloud_storage", 9199),
    ];
    for emulator in found["emulators"].as_array().unwrap() {
        let service = emulator["service"].as_str().unwrap();
        let port = emulator["address"]["port"].as_u64().unwrap();
        assert!(
            defaults
                .iter()
                .any(|(name, default)| *name == service && *default == port),
            "{emulator}"
        );
        assert!(
            emulator.to_string().contains("127.0.0.1")
                || emulator.to_string().contains("localhost"),
            "{emulator}"
        );
    }
    assert_eq!(machine.connections(), Vec::<Value>::new(), "nothing added");
}
