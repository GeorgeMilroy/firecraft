use std::sync::atomic::{AtomicBool, Ordering};

use super::{Discovery, DiscoveryOptions, FoundBy, discover};
use crate::emulators::address::{AddedHosts, EmulatorAddress, EmulatorHost, Scheme};
use crate::emulators::check::DATABASE_ROOT_TEXT;
use crate::emulators::stand_in::{Reply, StandIn, turns};
use crate::emulators::{Cancellation, EmulatorPorts, EmulatorService, TimeLimit};
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::HubLocators;
use firecraft_ports::fakes::{FakeHubLocators, block_on};
use firecraft_testkit::covers;

/// A hub list of the form firebase-tools writes (KC-018, KC-308), at the default ports.
fn hub_list(host: &str, firestore: u16) -> String {
    format!(
        r#"{{"hub":{{"name":"hub","host":"{host}","port":4400}},
        "firestore":{{"name":"firestore","host":"{host}","port":{firestore},"listen":[]}},
        "auth":{{"name":"auth","host":"{host}","port":9099}},
        "logging":{{"name":"logging","host":"{host}","port":4500}}}}"#
    )
}

fn locator(origins: &[&str], pid: u64) -> String {
    let origins: Vec<String> = origins.iter().map(|o| format!("\"{o}\"")).collect();
    format!(
        r#"{{"version":"15.26.0","origins":[{}],"pid":{pid}}}"#,
        origins.join(",")
    )
}

fn never() -> impl Cancellation {
    || false
}

fn run(
    http: &StandIn,
    locators: Option<&dyn HubLocators>,
    ports: EmulatorPorts,
    added: &AddedHosts,
) -> Discovery {
    let limit = turns(4);
    let cancel = never();
    let options = DiscoveryOptions {
        ports,
        added,
        limit: &limit,
        cancel: &cancel,
    };
    block_on(discover(http, locators, &options))
        .unwrap()
        .unwrap()
}

fn listed(discovery: &Discovery) -> Vec<(EmulatorService, String, u16, Option<String>, FoundBy)> {
    discovery
        .emulators
        .iter()
        .map(|found| {
            (
                found.service,
                found.address.host().url_text(),
                found.address.port(),
                found.project.as_ref().map(|p| p.as_str().to_owned()),
                found.found_by,
            )
        })
        .collect()
}

#[test]
fn the_hub_at_the_configured_port_lists_the_services_and_nothing_is_probed() {
    covers!("CON-117", "CON-118", "CON-030", "SEC-054");
    let http = StandIn::new();
    http.answer(
        "127.0.0.1:4400 /emulators",
        200,
        &hub_list("127.0.0.1", 8080),
    );
    let discovery = run(&http, None, EmulatorPorts::DEFAULT, &AddedHosts::none());
    assert_eq!(
        listed(&discovery),
        [
            (
                EmulatorService::Firestore,
                "127.0.0.1".into(),
                8080,
                None,
                FoundBy::Hub
            ),
            (
                EmulatorService::Authentication,
                "127.0.0.1".into(),
                9099,
                None,
                FoundBy::Hub
            ),
        ]
    );
    assert_eq!(
        discovery.other_emulators, 2,
        "the hub itself and the logging emulator"
    );
    assert!(!discovery.probed);
    // The hub and the UI were asked; no service probe was sent.
    assert_eq!(
        http.places(),
        ["127.0.0.1:4000 /api/config", "127.0.0.1:4400 /emulators"]
    );
    assert!(
        http.sent()
            .iter()
            .all(|s| s.method == "GET" && s.headers.is_empty())
    );
}

#[test]
fn the_ports_asked_are_the_settings_not_the_defaults() {
    covers!("CON-118");
    let http = StandIn::new();
    http.answer(
        "127.0.0.1:14400 /emulators",
        200,
        &hub_list("127.0.0.1", 18080),
    );
    let ports = EmulatorPorts {
        hub: 14400,
        ui: 14000,
        ..EmulatorPorts::DEFAULT
    };
    let discovery = run(&http, None, ports, &AddedHosts::none());
    assert_eq!(discovery.emulators.len(), 2);
    assert_eq!(
        http.places(),
        ["127.0.0.1:14000 /api/config", "127.0.0.1:14400 /emulators"]
    );
}

#[test]
fn a_host_that_is_neither_loopback_nor_added_is_dropped_and_never_asked() {
    covers!("CON-117", "SEC-022", "SEC-054");
    let http = StandIn::new();
    http.answer(
        "127.0.0.1:4400 /emulators",
        200,
        r#"{"firestore":{"name":"firestore","host":"192.0.2.10","port":8080},
            "auth":{"name":"auth","host":"emulators.example.test","port":9099},
            "database":{"name":"database","host":"0.0.0.0","port":9000},
            "storage":{"name":"storage","host":"::","port":9199}}"#,
    );
    let discovery = run(&http, None, EmulatorPorts::DEFAULT, &AddedHosts::none());
    assert_eq!(
        listed(&discovery),
        [
            (
                EmulatorService::RealtimeDatabase,
                "127.0.0.1".into(),
                9000,
                None,
                FoundBy::Hub
            ),
            (
                EmulatorService::CloudStorage,
                "[::1]".into(),
                9199,
                None,
                FoundBy::Hub
            ),
        ]
    );
    assert_eq!(discovery.dropped_hosts, 2);
    // The same answer with the two hosts added by the user, each for its port.
    let added = AddedHosts::new(vec![
        EmulatorAddress::http(EmulatorHost::parse("192.0.2.10").unwrap(), 8080),
        EmulatorAddress::http(EmulatorHost::parse("emulators.example.test").unwrap(), 9099),
    ]);
    let discovery = run(&http, None, EmulatorPorts::DEFAULT, &added);
    assert_eq!(discovery.emulators.len(), 4);
    assert_eq!(discovery.dropped_hosts, 0);
    assert!(
        http.sent()
            .iter()
            .all(|s| s.place.starts_with("127.0.0.1:"))
    );
}

#[test]
fn a_locator_file_confirmed_by_its_hub_gives_the_emulators_of_its_project() {
    covers!("CON-117", "CON-118", "CON-030");
    let http = StandIn::new();
    // A second suite: its hub moved to 4401 (KC-307), found only through its file.
    http.answer(
        "127.0.0.1:4401 /",
        200,
        &locator(&["http://127.0.0.1:4401", "http://[::1]:4401"], 4242),
    )
    .answer(
        "127.0.0.1:4401 /emulators",
        200,
        &hub_list("127.0.0.1", 8081),
    );
    let locators = FakeHubLocators::new();
    locators.add_file(
        "hub-demo-second.json",
        locator(&["http://127.0.0.1:4401", "http://[::1]:4401"], 4242),
    );
    let discovery = run(
        &http,
        Some(&locators),
        EmulatorPorts::DEFAULT,
        &AddedHosts::none(),
    );
    let project = Some(String::from("demo-second"));
    assert_eq!(
        listed(&discovery),
        [
            (
                EmulatorService::Firestore,
                "127.0.0.1".into(),
                8081,
                project.clone(),
                FoundBy::LocatorFile
            ),
            (
                EmulatorService::Authentication,
                "127.0.0.1".into(),
                9099,
                project,
                FoundBy::LocatorFile
            ),
        ]
    );
    assert_eq!(discovery.hubs.len(), 1);
    assert_eq!(discovery.hubs[0].address.port(), 4401);
    assert_eq!(discovery.stale_locators, 0);
    assert!(!discovery.probed, "a hub answered through its file");
    // The first origin answered: the second was never asked.
    assert!(!http.places().iter().any(|p| p.starts_with("[::1]")));
}

#[test]
fn a_stale_or_unusable_locator_file_is_ignored() {
    covers!("CON-117", "CON-030");
    let http = StandIn::new();
    // A hub answers at 4402, but with another process ID: the file outlived its hub (KC-309).
    http.answer(
        "127.0.0.1:4402 /",
        200,
        &locator(&["http://127.0.0.1:4402"], 7),
    );
    let locators = FakeHubLocators::new();
    locators.add_file(
        "hub-demo-stale.json",
        locator(&["http://127.0.0.1:4402"], 99),
    );
    locators.add_file("hub-demo-gone.json", locator(&["http://127.0.0.1:4403"], 5));
    locators.add_file(
        "hub-demo-remote.json",
        locator(&["http://192.0.2.10:4400"], 5),
    );
    locators.add_file("hub-Not An Id.json", locator(&["http://127.0.0.1:4402"], 7));
    locators.add_file("hub-demo-broken.json", "{not json");
    let discovery = run(
        &http,
        Some(&locators),
        EmulatorPorts::DEFAULT,
        &AddedHosts::none(),
    );
    assert!(discovery.emulators.is_empty());
    assert!(discovery.hubs.is_empty());
    assert_eq!(discovery.stale_locators, 3);
    assert_eq!(discovery.unusable_locators, 2);
    assert_eq!(discovery.dropped_hosts, 1, "the origin on another machine");
    // The stale file's hub was asked for its locator only, never for its list.
    assert!(
        !http
            .places()
            .contains(&String::from("127.0.0.1:4402 /emulators"))
    );
    assert!(!http.places().iter().any(|p| p.starts_with("192.0.2.10")));
    assert!(discovery.probed, "no hub answered");
}

#[test]
fn a_locator_file_names_the_project_of_the_hub_at_the_configured_port() {
    covers!("CON-117", "CON-120");
    let http = StandIn::new();
    http.answer(
        "127.0.0.1:4400 /emulators",
        200,
        &hub_list("127.0.0.1", 8080),
    )
    .answer(
        "127.0.0.1:4400 /",
        200,
        &locator(&["http://127.0.0.1:4400"], 11),
    );
    let locators = FakeHubLocators::new();
    locators.add_file(
        "hub-demo-project.json",
        locator(&["http://127.0.0.1:4400"], 11),
    );
    let discovery = run(
        &http,
        Some(&locators),
        EmulatorPorts::DEFAULT,
        &AddedHosts::none(),
    );
    assert_eq!(discovery.hubs.len(), 1);
    assert_eq!(discovery.hubs[0].found_by, FoundBy::Hub);
    assert_eq!(
        discovery.hubs[0]
            .project
            .as_ref()
            .map(crate::ProjectId::as_str),
        Some("demo-project")
    );
    assert!(discovery.emulators.iter().all(|found| {
        found.found_by == FoundBy::Hub
            && found.project.as_ref().map(crate::ProjectId::as_str) == Some("demo-project")
    }));
    assert_eq!(discovery.other_emulators, 2, "counted once for the one hub");
    // `demo-no-project` is the CLI's name for none.
    let locators = FakeHubLocators::new();
    locators.add_file(
        "hub-demo-no-project.json",
        locator(&["http://127.0.0.1:4400"], 11),
    );
    let discovery = run(
        &http,
        Some(&locators),
        EmulatorPorts::DEFAULT,
        &AddedHosts::none(),
    );
    assert!(
        discovery
            .emulators
            .iter()
            .all(|found| found.project.is_none())
    );
}

#[test]
fn the_emulator_ui_names_the_project() {
    covers!("CON-117", "CON-120");
    let http = StandIn::new();
    http.answer(
        "127.0.0.1:4400 /emulators",
        200,
        &hub_list("127.0.0.1", 8080),
    )
    .answer(
        "127.0.0.1:4000 /api/config",
        200,
        r#"{"projectId":"demo-ui","experiments":[],
                "firestore":{"name":"firestore","host":"127.0.0.1","port":8080,"listen":[]}}"#,
    );
    let discovery = run(&http, None, EmulatorPorts::DEFAULT, &AddedHosts::none());
    let firestore = discovery
        .emulators
        .iter()
        .find(|found| found.service == EmulatorService::Firestore)
        .unwrap();
    assert_eq!(firestore.found_by, FoundBy::Hub);
    assert_eq!(
        firestore.project.as_ref().map(crate::ProjectId::as_str),
        Some("demo-ui")
    );
}

#[test]
fn without_a_hub_each_service_is_probed_and_only_the_expected_emulator_is_offered() {
    covers!("CON-117", "CON-118", "CON-119", "CON-128");
    let http = StandIn::new();
    http.answer("127.0.0.1:8080 /", 200, "Ok")
        // Something else at the Authentication emulator's port.
        .answer("127.0.0.1:9099 /", 200, "<html>a web server</html>")
        .answer("127.0.0.1:9000 /", 400, DATABASE_ROOT_TEXT)
        .reply("127.0.0.1:9199 /v0", Reply::Silent);
    let locators = FakeHubLocators::new();
    let discovery = run(
        &http,
        Some(&locators),
        EmulatorPorts::DEFAULT,
        &AddedHosts::none(),
    );
    assert!(discovery.probed);
    assert_eq!(
        listed(&discovery),
        [
            (
                EmulatorService::Firestore,
                "127.0.0.1".into(),
                8080,
                None,
                FoundBy::Probe
            ),
            (
                EmulatorService::RealtimeDatabase,
                "127.0.0.1".into(),
                9000,
                None,
                FoundBy::Probe
            ),
        ]
    );
    assert_eq!(
        http.places(),
        [
            "127.0.0.1:4000 /api/config",
            "127.0.0.1:4400 /emulators",
            "127.0.0.1:8080 /",
            "127.0.0.1:9000 /",
            "127.0.0.1:9099 /",
            "127.0.0.1:9199 /v0",
        ]
    );
}

#[test]
fn a_locator_port_that_fails_leaves_the_hub_and_the_probes() {
    covers!("CON-117");
    let http = StandIn::new();
    http.answer(
        "127.0.0.1:4400 /emulators",
        200,
        &hub_list("127.0.0.1", 8080),
    );
    let locators = FakeHubLocators::new();
    locators.faults().fail_next(
        FakeHubLocators::READ,
        Error::new(Category::Internal, error_code!("fake.locators")),
    );
    let discovery = run(
        &http,
        Some(&locators),
        EmulatorPorts::DEFAULT,
        &AddedHosts::none(),
    );
    assert!(discovery.locators_unread);
    assert_eq!(discovery.emulators.len(), 2);
}

#[test]
fn a_second_run_lists_only_what_answers_then() {
    covers!("CON-117", "CON-123");
    let http = StandIn::new();
    http.answer(
        "127.0.0.1:4400 /emulators",
        200,
        &hub_list("127.0.0.1", 8080),
    );
    assert_eq!(
        run(&http, None, EmulatorPorts::DEFAULT, &AddedHosts::none())
            .emulators
            .len(),
        2
    );
    // The suite stopped: nothing answers, and nothing from the first run is kept.
    http.reply("127.0.0.1:4400 /emulators", Reply::Refused);
    let discovery = run(&http, None, EmulatorPorts::DEFAULT, &AddedHosts::none());
    assert!(discovery.emulators.is_empty() && discovery.hubs.is_empty());
}

#[test]
fn no_request_starts_once_discovery_is_cancelled() {
    covers!("ARC-037", "CON-117");
    let http = StandIn::new();
    http.answer(
        "127.0.0.1:4400 /emulators",
        200,
        &hub_list("127.0.0.1", 8080),
    );
    let limit = turns(4);
    let added = AddedHosts::none();
    // Cancelled before it starts: nothing is sent.
    let cancel = || true;
    let options = DiscoveryOptions {
        ports: EmulatorPorts::DEFAULT,
        added: &added,
        limit: &limit,
        cancel: &cancel,
    };
    let error = block_on(discover(&http, None, &options))
        .unwrap()
        .unwrap_err();
    assert_eq!(error.category(), Category::Cancelled);
    assert!(http.sent().is_empty());
    // Cancelled once the hub's request has started: the UI's request, which comes after it, and
    // the probes are never sent.
    let stopped = AtomicBool::new(false);
    let silent = StandIn::new();
    silent
        .reply("127.0.0.1:4400 /emulators", Reply::Silent)
        .reply("127.0.0.1:4000 /api/config", Reply::Silent);
    let cancel = || stopped.load(Ordering::SeqCst);
    let limit_then_cancel = || {
        stopped.store(true, Ordering::SeqCst);
        turns(2).start()
    };
    let options = DiscoveryOptions {
        ports: EmulatorPorts::DEFAULT,
        added: &added,
        limit: &limit_then_cancel,
        cancel: &cancel,
    };
    let error = block_on(discover(&silent, None, &options))
        .unwrap()
        .unwrap_err();
    assert_eq!(error.category(), Category::Cancelled);
    assert_eq!(silent.places(), ["127.0.0.1:4400 /emulators"]);
}

#[test]
fn a_host_added_as_https_is_asked_over_https_only() {
    covers!("CON-122", "CON-030", "SEC-021", "SEC-022");
    // The user added `tls.example.test:8443` as `https`; the egress policy holds it so.
    let tls = EmulatorAddress::new(
        Scheme::Https,
        EmulatorHost::parse("tls.example.test").unwrap(),
        8443,
    );
    let policy = firecraft_ports::EgressPolicy::with_conditional(
        firecraft_ports::ConditionalHosts::fillable(),
    );
    policy
        .set_emulator_hosts(vec![
            firecraft_ports::AddedEmulatorHost::of_url(&tls.root_url().unwrap()).unwrap(),
        ])
        .unwrap();
    let http = StandIn::under(policy);
    // A locator file names it as `http`, as the Firebase CLI writes every origin.
    let locators = FakeHubLocators::new();
    locators.add_file(
        "hub-demo-project.json",
        locator(&["http://tls.example.test:8443"], 4242).into_bytes(),
    );
    http.answer("tls.example.test:8443 /", 200, &locator(&[], 4242))
        .answer(
            "tls.example.test:8443 /emulators",
            200,
            &hub_list("tls.example.test", 8443),
        );
    let added = AddedHosts::new(vec![tls]);
    let discovery = run(&http, Some(&locators), EmulatorPorts::DEFAULT, &added);
    let to_tls: Vec<_> = http
        .sent()
        .into_iter()
        .filter(|sent| sent.place.starts_with("tls.example.test:"))
        .collect();
    assert_eq!(to_tls.len(), 2, "{to_tls:?}");
    assert!(
        to_tls.iter().all(|sent| sent.scheme == "https"),
        "{to_tls:?}"
    );
    assert_eq!(discovery.hubs.len(), 1);
    assert_eq!(discovery.hubs[0].address.scheme(), Scheme::Https);
    let firestore = discovery
        .emulators
        .iter()
        .find(|found| found.service == EmulatorService::Firestore)
        .unwrap();
    assert_eq!(firestore.address.scheme(), Scheme::Https);
}
