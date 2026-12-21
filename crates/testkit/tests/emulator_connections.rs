//! Emulator connections as contract tests (Verify C): the engine as the desktop app makes it,
//! with the desktop HTTP adapter under a policy the engine fills and the desktop reader of hub
//! locator files, against emulators played by stand-ins on loopback: a hub, an Emulator UI, the
//! four services, and an answerer that tries every trick an answer can hold. The store is the
//! real store on the in-memory key-value fake.
//!
//! The adapter is routed with an empty table: every request goes where it names, and the egress
//! record lists every request that left the adapter, so that a test sees which hosts were asked.
//! The stand-ins keep only the scheme and length of a credential header.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

use std::sync::Arc;

use firecraft_clients::emulators::check::DATABASE_ROOT_TEXT;
use firecraft_engine::connections::emulators::EmulatorReach;
use firecraft_engine::{
    About, BuildInfo, Caller, CredentialHome, Engine, Fencing, NetworkPorts, Options, Ports,
    StorePorts, StoreSource,
};
use firecraft_model::{Error, UtcTime};
use firecraft_platform_native::{DesktopSigner, NativeHttpClient, NativeHubLocators, TokioSpawner};
use firecraft_ports::fakes::{
    FakeClock, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink, FakeRandom,
};
use firecraft_ports::routing::{EgressRecord, RoutingTable};
use firecraft_ports::{
    BoxFuture, CapabilityReport, ConditionalHosts, EgressPolicy, InstanceGuard, KeyProtector,
    KvStore, Logger, PlatformKind,
};
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use firecraft_testkit::{TempDir, covers};
use serde_json::{Value, json};

const NOW_MS: i64 = 1_798_200_000_000;
/// The admin token as the stand-ins keep it: the scheme and the length of `owner`.
const ADMIN_KEPT: &str = "Bearer <5 bytes>";

// ----- the store -------------------------------------------------------------------------------

#[derive(Clone)]
struct Folder {
    kv: FakeKvStore,
    keys: FakeKeyProtector,
    lock: FakeInstanceLock,
}

impl StoreSource for Folder {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        firecraft_ports::InstanceLock::try_acquire(&self.lock)
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        let kv: Arc<dyn KvStore> = Arc::new(self.kv.clone());
        Box::pin(async move { Ok(kv) })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        Ok(Arc::new(self.keys.clone()))
    }
}

// ----- the emulators, played by stand-ins ------------------------------------------------------

/// The four services, as the hub and the engine name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Firestore,
    Authentication,
    RealtimeDatabase,
    CloudStorage,
}

const KINDS: [Kind; 4] = [
    Kind::Firestore,
    Kind::Authentication,
    Kind::RealtimeDatabase,
    Kind::CloudStorage,
];

impl Kind {
    /// The name of the emulator in a hub's list.
    const fn hub_name(self) -> &'static str {
        match self {
            Self::Firestore => "firestore",
            Self::Authentication => "auth",
            Self::RealtimeDatabase => "database",
            Self::CloudStorage => "storage",
        }
    }

    /// The name of the service in the engine's views and parameters.
    const fn name(self) -> &'static str {
        match self {
            Self::Firestore => "firestore",
            Self::Authentication => "authentication",
            Self::RealtimeDatabase => "realtime_database",
            Self::CloudStorage => "cloud_storage",
        }
    }

    /// The answer only this emulator gives to a request of the probe table (KC-177, KC-311,
    /// KC-312).
    fn answer(self, path: &str) -> Answer {
        let text = |status, body: &str| Answer {
            status,
            headers: vec![("content-type".into(), "text/plain".into())],
            body: body.as_bytes().to_vec(),
            delay: std::time::Duration::ZERO,
            source: "KC-177",
        };
        match (self, path) {
            (Self::Firestore, "/") => text(200, "Ok"),
            (Self::Authentication, "/") => {
                Answer::json(200, r#"{"authEmulator":{"ready":true}}"#, "KC-311")
            }
            (Self::RealtimeDatabase, "/") => text(400, DATABASE_ROOT_TEXT),
            (Self::CloudStorage, "/v0") => Answer::json(200, r#"{"emulator":"storage"}"#, "KC-312"),
            (Self::CloudStorage, "/b") => {
                Answer::json(200, r#"{"kind":"storage#buckets","items":[]}"#, "KC-312")
            }
            _ => Answer::json(404, "{}", "KC-177"),
        }
    }
}

fn emulator(kind: Kind) -> Server {
    Server::start(
        Arc::new(move |request: &ReceivedRequest, _: &[u8]| kind.answer(request.path()))
            as Arc<Handler>,
    )
    .unwrap()
}

/// The hub's list of `emulators` at their hosts and ports, as firebase-tools writes it (KC-018).
fn hub_list(emulators: &[(Kind, String, u16)]) -> String {
    let mut list = serde_json::Map::new();
    for (kind, host, port) in emulators {
        list.insert(
            kind.hub_name().to_owned(),
            json!({"name": kind.hub_name(), "host": host, "port": port}),
        );
    }
    Value::Object(list).to_string()
}

/// A hub that lists `list`.
fn hub(list: String) -> Server {
    Server::start(Arc::new(
        move |request: &ReceivedRequest, _: &[u8]| match request.path() {
            "/emulators" => Answer::json(200, &list, "KC-018"),
            "/" => Answer::json(
                200,
                r#"{"version":"15.26.0","origins":["http://127.0.0.1:4400"],"pid":4242}"#,
                "KC-310",
            ),
            _ => Answer::json(404, "{}", "KC-018"),
        },
    ) as Arc<Handler>)
    .unwrap()
}

/// An Emulator UI for `project`, with the hub's list of `emulators` spread beside it (KC-176).
fn ui(project: &str, emulators: &[(Kind, String, u16)]) -> Server {
    let mut config: serde_json::Map<String, Value> =
        serde_json::from_str(&hub_list(emulators)).unwrap();
    config.insert("projectId".to_owned(), Value::from(project));
    let config = Value::Object(config).to_string();
    Server::start(Arc::new(move |request: &ReceivedRequest, _: &[u8]| {
        if request.path() == "/api/config" {
            Answer::json(200, &config, "KC-176")
        } else {
            Answer::json(404, "{}", "KC-176")
        }
    }) as Arc<Handler>)
    .unwrap()
}

/// A loopback port where nothing listens.
fn closed_port() -> u16 {
    firecraft_testkit::loopback_listener()
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The four services, each running.
struct Suite {
    services: Vec<(Kind, Server)>,
}

impl Suite {
    fn start() -> Self {
        Self {
            services: KINDS.iter().map(|kind| (*kind, emulator(*kind))).collect(),
        }
    }

    fn port(&self, kind: Kind) -> u16 {
        self.server(kind).address().port()
    }

    fn server(&self, kind: Kind) -> &Server {
        &self
            .services
            .iter()
            .find(|(known, _)| *known == kind)
            .unwrap()
            .1
    }

    fn listed(&self) -> Vec<(Kind, String, u16)> {
        KINDS
            .iter()
            .map(|kind| (*kind, "127.0.0.1".to_owned(), self.port(*kind)))
            .collect()
    }

    /// The emulator of `kind` stops.
    fn stop(&mut self, kind: Kind) {
        self.services.retain(|(known, _)| *known != kind);
    }
}

// ----- the engine ------------------------------------------------------------------------------

struct Desktop {
    engine: Engine,
    policy: EgressPolicy,
    record: EgressRecord,
    _locators: TempDir,
}

/// An engine as the desktop composition root makes it: one policy the engine fills and the
/// adapter enforces, and the locator files of a folder of this test's own.
fn desktop() -> Desktop {
    let clock = Arc::new(FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS)));
    let ports = Ports {
        spawner: Arc::new(TokioSpawner::current().unwrap()),
        clock: clock.clone(),
        logger: Logger::new(Arc::new(FakeLogSink::new()), clock.clone()),
    };
    let folder = Folder {
        kv: FakeKvStore::new(),
        keys: FakeKeyProtector::with_device_key(7).deriving(),
        lock: FakeInstanceLock::new(),
    };
    let store = StorePorts {
        source: Arc::new(folder),
        random: Arc::new(FakeRandom::with_seed(11)),
        clock,
        fencing: Fencing::Exclusive,
        credentials: CredentialHome::Vault,
    };
    let policy = EgressPolicy::with_conditional(ConditionalHosts::fillable());
    let (http, record) = NativeHttpClient::routed(policy.clone(), RoutingTable::new()).unwrap();
    let locators = TempDir::new("firecraft-emulator-locators").unwrap();
    let network = NetworkPorts {
        http: Arc::new(http),
        signer: Arc::new(DesktopSigner::new()),
        policy: policy.clone(),
        google: None,
        gcloud: None,
        emulators: EmulatorReach {
            platform: PlatformKind::Desktop,
            locators: Some(Arc::new(NativeHubLocators::in_directory(
                locators.path().to_path_buf(),
            ))),
        },
    };
    let about = About {
        build: BuildInfo {
            version: "0.0.0",
            commit: "unknown",
            date: "unknown",
        },
        platform: PlatformKind::Desktop,
        capabilities: CapabilityReport::new(),
    };
    let engine = Engine::with_network(
        firecraft_engine::commands::registry(about).unwrap(),
        ports,
        Some(store),
        Some(network),
        None,
    );
    Desktop {
        engine,
        policy,
        record,
        _locators: locators,
    }
}

impl Desktop {
    async fn run(&self, id: &str, params: Value) -> Result<Value, Error> {
        self.engine
            .by(Caller::Interface)
            .invoke(id, &params)
            .outcome()
            .await
    }

    /// Discovery asks the hub and the UI at these ports (CON-118).
    async fn look_at(&self, hub: &Server, ui: &Server) {
        for (key, port) in [
            ("behavior.emulator_hub_port", hub.address().port()),
            ("behavior.emulator_ui_port", ui.address().port()),
        ] {
            self.run("settings.set", json!({"key": key, "value": port}))
                .await
                .unwrap();
        }
    }

    async fn discover(&self) -> Value {
        self.run("connections.discover_emulators", json!({}))
            .await
            .unwrap()
    }

    /// Every host a request left the adapter for.
    fn hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = self
            .record
            .entries()
            .into_iter()
            .map(|entry| entry.host)
            .collect();
        hosts.sort();
        hosts.dedup();
        hosts
    }
}

/// `(service, host, port, project, found_by)` of each found emulator.
fn found(output: &Value) -> Vec<(String, String, u64, Option<String>, String)> {
    let mut found: Vec<_> = output["emulators"]
        .as_array()
        .unwrap()
        .iter()
        .map(|emulator| {
            (
                emulator["service"].as_str().unwrap().to_owned(),
                emulator["address"]["host"].as_str().unwrap().to_owned(),
                emulator["address"]["port"].as_u64().unwrap(),
                emulator["project"]["details"].as_str().map(str::to_owned),
                emulator["found_by"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    found.sort();
    found
}

/// `(service, outcome)` of each emulator of a test report.
fn outcomes(test: &Value) -> Vec<(String, String)> {
    test["emulators"]
        .as_array()
        .unwrap()
        .iter()
        .map(|report| {
            (
                report["service"].as_str().unwrap().to_owned(),
                report["outcome"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn every_request_is_a_bare_get(server: &Server) {
    for request in server.received() {
        assert_eq!(request.method, "GET", "{request:?}");
        assert_eq!(request.body_len, 0, "{request:?}");
        assert!(request.header("authorization").is_none(), "{request:?}");
        assert!(request.header("cookie").is_none(), "{request:?}");
    }
}

// ----- the tests -------------------------------------------------------------------------------

/// Spec 005 section 11, the emulator scenario: discovery through the engine finds the four
/// emulators by the hub, of the project the Emulator UI names, and adds nothing; the user adds
/// them, the connection is tagged Local whatever the caller sent, and the test reaches each with
/// the admin token alone; discovery then marks them as reached by the connection. An emulator
/// that stops is told apart from the others by the next test, and the hub and UI only ever got
/// bare `GET`s. Every request went to loopback.
#[tokio::test]
async fn emulators_are_found_added_and_tested_through_the_engine() {
    covers!(C: "CON-002", "CON-030", "CON-120", "SEC-054");
    let mut suite = Suite::start();
    let hub = hub(hub_list(&suite.listed()));
    let ui = ui("demo-project", &suite.listed());
    let app = desktop();
    app.look_at(&hub, &ui).await;

    let discovered = app.discover().await;
    assert_eq!(discovered["ran"], true);
    assert_eq!(discovered["hubs"], 1);
    assert_eq!(discovered["probed"], false);
    let expected: Vec<_> = {
        let mut expected: Vec<_> = KINDS
            .iter()
            .map(|kind| {
                (
                    kind.name().to_owned(),
                    "127.0.0.1".to_owned(),
                    u64::from(suite.port(*kind)),
                    Some("demo-project".to_owned()),
                    "hub".to_owned(),
                )
            })
            .collect();
        expected.sort();
        expected
    };
    assert_eq!(found(&discovered), expected);
    let listed = app.run("connections.list", json!({})).await.unwrap();
    assert_eq!(listed["connections"], json!([]), "discovery adds nothing");
    assert_eq!(listed["found_emulators"].as_array().unwrap().len(), 4);

    let address = |kind| format!("127.0.0.1:{}", suite.port(kind));
    let added = app
        .run(
            "connections.add_emulator",
            json!({
                "environment": "production",
                "firestore": address(Kind::Firestore),
                "authentication": address(Kind::Authentication),
                "realtime_database": address(Kind::RealtimeDatabase),
                "cloud_storage": address(Kind::CloudStorage),
            }),
        )
        .await
        .unwrap();
    let connection = &added["connection"];
    assert_eq!(connection["environment"], "local");
    assert_eq!(connection["project_id"], "demo-project");
    assert_eq!(added["not_encrypted"], json!([]));
    assert!(
        outcomes(&added["test"])
            .iter()
            .all(|(_, outcome)| outcome == "reachable"),
        "{}",
        added["test"]
    );
    for kind in KINDS {
        let server = suite.server(kind);
        let received = server.received();
        assert!(!received.is_empty(), "{kind:?} was asked");
        for request in received {
            assert_eq!(request.method, "GET");
            assert_eq!(request.header("authorization"), Some(ADMIN_KEPT));
            assert!(request.header("cookie").is_none());
        }
    }
    every_request_is_a_bare_get(&hub);
    every_request_is_a_bare_get(&ui);

    let id = connection["id"].as_str().unwrap().to_owned();
    let again = app.discover().await;
    for emulator in again["emulators"].as_array().unwrap() {
        assert_eq!(emulator["connections"], json!([id]), "{emulator}");
    }

    suite.stop(Kind::Firestore);
    let tested = app
        .run("connections.test", json!({"connection": id}))
        .await
        .unwrap();
    let outcomes = outcomes(&tested["test"]);
    assert!(
        outcomes.contains(&("firestore".to_owned(), "not_running".to_owned())),
        "{outcomes:?}"
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|(_, outcome)| outcome == "reachable")
            .count(),
        3,
        "{outcomes:?}"
    );
    assert_eq!(app.hosts(), ["127.0.0.1"]);
}

/// An emulator that does not run can be added, with the project the caller gives, and is saved
/// with "not running" (CON-123); an address with no port saves nothing.
#[tokio::test]
async fn a_stopped_emulator_is_saved_and_a_refused_address_is_not() {
    covers!(C: "CON-002", "CON-120");
    let hub = hub(hub_list(&[]));
    let ui = ui("demo-project", &[]);
    let app = desktop();
    app.look_at(&hub, &ui).await;
    let refused = app
        .run(
            "connections.add_emulator",
            json!({"project_id": "demo-project", "cloud_storage": "storage.example.test"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        refused.fact("service").map(|value| value.to_string()),
        Some("cloud_storage".to_owned()),
        "{refused:?}"
    );
    let listed = app.run("connections.list", json!({})).await.unwrap();
    assert_eq!(listed["connections"], json!([]));

    let added = app
        .run(
            "connections.add_emulator",
            json!({
                "project_id": "demo-project",
                "cloud_storage": format!("127.0.0.1:{}", closed_port()),
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        outcomes(&added["test"]),
        [("cloud_storage".to_owned(), "not_running".to_owned())]
    );
    let listed = app.run("connections.list", json!({})).await.unwrap();
    assert_eq!(listed["connections"].as_array().unwrap().len(), 1);
    assert_eq!(app.hosts(), ["127.0.0.1"]);
}

/// An answerer that tries every trick an answer can hold: a hub list naming a Google host and a
/// host of another machine, a redirect to a Google host, a cookie, and an Emulator UI
/// configuration larger than any answer is read. Nothing it names beyond loopback is asked, its
/// redirect is not followed, nothing it sent comes back, and it is never believed to be an
/// emulator (CON-030, SEC-054, SEC-061, SEC-128).
#[tokio::test]
async fn a_hostile_answerer_is_asked_only_the_table_and_believed_in_nothing() {
    covers!(C: "CON-030", "SEC-054", "SEC-061", "SEC-128");
    let port = closed_port();
    let list = hub_list(&[
        (Kind::Firestore, "firestore.googleapis.com".to_owned(), 443),
        (Kind::Authentication, "10.0.0.7".to_owned(), 9099),
        (Kind::CloudStorage, "127.0.0.1".to_owned(), port),
    ]);
    let hostile =
        Server::start(Arc::new(
            move |request: &ReceivedRequest, _: &[u8]| match request.path() {
                "/emulators" => Answer::json(200, &list, "KC-018"),
                "/api/config" => {
                    let padding = "x".repeat(2 * 1024 * 1024);
                    Answer::json(
                        200,
                        &json!({"projectId": "demo-project", "padding": padding}).to_string(),
                        "KC-176",
                    )
                }
                _ => Answer::json(302, "{}", "KC-177")
                    .with_header("location", "https://firestore.googleapis.com/")
                    .with_header("set-cookie", "session=synthetic"),
            },
        ) as Arc<Handler>)
        .unwrap();
    let app = desktop();
    app.look_at(&hostile, &hostile).await;

    let discovered = app.discover().await;
    assert!(
        discovered["dropped_hosts"].as_u64().unwrap() >= 2,
        "{discovered}"
    );
    assert!(
        found(&discovered)
            .iter()
            .all(|(_, host, _, _, _)| host == "127.0.0.1"),
        "{discovered}"
    );

    let address = format!("127.0.0.1:{}", hostile.address().port());
    let added = app
        .run(
            "connections.add_emulator",
            json!({"project_id": "demo-project", "firestore": address, "authentication": address}),
        )
        .await
        .unwrap();
    assert!(
        outcomes(&added["test"])
            .iter()
            .all(|(_, outcome)| outcome != "reachable"),
        "{}",
        added["test"]
    );
    let shown = added.to_string();
    assert!(!shown.contains("session=synthetic"), "{shown}");
    assert!(!shown.contains("googleapis"), "{shown}");
    for request in hostile.received() {
        assert_eq!(request.method, "GET");
        assert!(request.header("cookie").is_none());
    }
    assert_eq!(app.hosts(), ["127.0.0.1"]);
}

/// An emulator added with `https` is reached over TLS only: the plain stand-in at its port
/// receives no request in clear, the test fails, and the connection keeps the scheme
/// (CON-122, SEC-022).
#[tokio::test]
async fn an_https_emulator_is_never_contacted_in_clear() {
    covers!(C: "SEC-054");
    let hub = hub(hub_list(&[]));
    let ui = ui("demo-project", &[]);
    let plain = emulator(Kind::Authentication);
    let app = desktop();
    app.look_at(&hub, &ui).await;
    let added = app
        .run(
            "connections.add_emulator",
            json!({
                "project_id": "demo-project",
                "authentication": format!("https://127.0.0.1:{}", plain.address().port()),
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        outcomes(&added["test"]),
        [("authentication".to_owned(), "failed".to_owned())]
    );
    assert_eq!(plain.received(), [], "nothing was sent in clear");
    let address = &added["connection"]["emulators"][0]["address"];
    assert_eq!(address["scheme"], "https");
    assert_eq!(address["not_encrypted"], false);
}

/// A host other than loopback, here an address of the loopback range that the policy does not
/// count as loopback: a hub's mention of it is dropped until the user adds it; once added, on
/// desktop, the policy holds it, the output says its traffic is not encrypted, the test reaches
/// it, and discovery asks it; once its connection is removed, the policy holds it no more
/// (CON-035, SEC-022, SEC-054, SEC-070). macOS answers on `127.0.0.1` alone, so there is no such
/// address to listen on there, and the test ends at once.
#[tokio::test]
async fn a_host_of_another_machine_is_reached_only_once_the_user_adds_it() {
    covers!(C: "SEC-054");
    if cfg!(target_os = "macos") {
        return;
    }
    let other = std::net::Ipv4Addr::new(127, 0, 0, 2);
    let kind = Kind::Authentication;
    let remote = Server::start_at(
        other,
        Arc::new(move |request: &ReceivedRequest, _: &[u8]| kind.answer(request.path()))
            as Arc<Handler>,
    )
    .unwrap();
    let port = remote.address().port();
    let hub = hub(hub_list(&[(kind, other.to_string(), port)]));
    let ui = ui("demo-project", &[]);
    let app = desktop();
    app.look_at(&hub, &ui).await;

    let before = app.discover().await;
    assert_eq!(found(&before), []);
    assert_eq!(before["dropped_hosts"], 1, "{before}");
    assert_eq!(remote.received(), []);

    let added = app
        .run(
            "connections.add_emulator",
            json!({
                "project_id": "demo-project",
                "authentication": format!("http://{other}:{port}"),
            }),
        )
        .await
        .unwrap();
    assert_eq!(added["not_encrypted"], json!(["authentication"]));
    assert_eq!(
        outcomes(&added["test"]),
        [("authentication".to_owned(), "reachable".to_owned())]
    );
    assert_eq!(app.policy.emulator_hosts().len(), 1);

    let after = app.discover().await;
    assert_eq!(
        found(&after)
            .iter()
            .map(|(service, host, ..)| (service.clone(), host.clone()))
            .collect::<Vec<_>>(),
        [("authentication".to_owned(), other.to_string())]
    );

    let id = added["connection"]["id"].as_str().unwrap();
    let name = added["connection"]["name"].as_str().unwrap();
    app.engine
        .by(Caller::Interface)
        .invoke_with(
            "connections.remove",
            &json!({"connection": id}),
            Options::default().confirmed(name),
        )
        .outcome()
        .await
        .unwrap();
    assert_eq!(app.policy.emulator_hosts(), []);
    let mut hosts = vec!["127.0.0.1".to_owned(), other.to_string()];
    hosts.sort();
    assert_eq!(app.hosts(), hosts);
}
