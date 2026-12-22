//! Emulator connections on the fakes of the ports: the commands `connections.discover_emulators`,
//! `connections.add_emulator` and `connections.test`, the transports every emulator request goes
//! through, the hosts the egress policy and discovery share, and the list of found emulators.
//!
//! The emulators are played by [`Suite`], an HTTP client that answers by `host:port path` as the
//! emulators do, admits every request under the same egress policy the engine holds, and records
//! what it was sent. A place it has no answer for refuses the connection, as a port where nothing
//! listens does.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use firecraft_clients::emulators::check::DATABASE_ROOT_TEXT;
use firecraft_clients::{EmulatorAddress, EmulatorService};
use firecraft_model::{Category, Error, UtcTime, error_code};
use firecraft_ports::fakes::{
    FakeClock, FakeHubLocators, FakeLogSink, FakeRandom, FakeSigner, FakeSpawner, block_on,
};
use firecraft_ports::{
    BodyStream, BoxFuture, ConditionalHosts, DestinationClass, EgressPolicy, HttpClient,
    HttpRequest, HttpResponse, Logger, Method, PlatformKind, Url,
};
use firecraft_store::Fencing;
use firecraft_store::keeping::CredentialHome;
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{DiscoveryTransport, EmulatorJoined, EmulatorReach};
use crate::commands;
use crate::connections::NetworkPorts;
use crate::store_tests::{Source, about, new_source};
use crate::{Caller, Engine, Options, Ports, StorePorts};

// ----- the emulators, played by a fake ---------------------------------------------------------

/// A request as an emulator received it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Sent {
    scheme: String,
    place: String,
    authorization: Option<String>,
    headers: Vec<String>,
}

#[derive(Clone)]
enum Reply {
    Answer(u16, String),
    /// The request never ends.
    Hang,
}

#[derive(Default)]
struct SuiteState {
    replies: BTreeMap<String, Reply>,
    sent: Vec<Sent>,
}

#[derive(Clone)]
struct Suite {
    state: Arc<Mutex<SuiteState>>,
    policy: EgressPolicy,
}

struct Body(Option<Vec<u8>>);

impl BodyStream for Body {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.0.take().filter(|chunk| !chunk.is_empty());
        Box::pin(async move { Ok(chunk) })
    }
}

/// The answer only each emulator gives (KC-177, KC-311, KC-312).
fn identifying(service: EmulatorService) -> Vec<(&'static str, u16, &'static str)> {
    match service {
        EmulatorService::Firestore => vec![("/", 200, "Ok")],
        EmulatorService::Authentication => vec![("/", 200, r#"{"authEmulator":{"ready":true}}"#)],
        EmulatorService::RealtimeDatabase => vec![("/", 400, DATABASE_ROOT_TEXT)],
        EmulatorService::CloudStorage => vec![
            ("/v0", 200, r#"{"emulator":"storage"}"#),
            ("/b", 200, r#"{"kind":"storage#buckets","items":[]}"#),
        ],
    }
}

impl Suite {
    fn new(policy: &EgressPolicy) -> Self {
        Self {
            state: Arc::new(Mutex::new(SuiteState::default())),
            policy: policy.clone(),
        }
    }

    fn reply(&self, place: &str, reply: Reply) -> &Self {
        self.state
            .lock()
            .unwrap()
            .replies
            .insert(place.to_owned(), reply);
        self
    }

    fn answer(&self, place: &str, status: u16, body: &str) -> &Self {
        self.reply(place, Reply::Answer(status, body.to_owned()))
    }

    /// The emulator of `service` runs at `host:port`.
    fn runs(&self, service: EmulatorService, host_port: &str) -> &Self {
        for (path, status, body) in identifying(service) {
            self.answer(&format!("{host_port} {path}"), status, body);
        }
        self
    }

    /// Nothing answers at `host:port` any more.
    fn stops(&self, host_port: &str) -> &Self {
        let prefix = format!("{host_port} ");
        self.state
            .lock()
            .unwrap()
            .replies
            .retain(|place, _| !place.starts_with(&prefix));
        self
    }

    fn sent(&self) -> Vec<Sent> {
        self.state.lock().unwrap().sent.clone()
    }

    fn forget_sent(&self) {
        self.state.lock().unwrap().sent.clear();
    }
}

impl HttpClient for Suite {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        // The adapter's own check, under the policy the engine fills (SEC-054, CON-035).
        if let Err(error) = firecraft_ports::http::admit(&self.policy, &request) {
            return Box::pin(async move { Err(error) });
        }
        let url = request.url();
        let place = format!(
            "{}:{} {}",
            url.host_str().unwrap_or_default(),
            url.port_or_known_default().unwrap_or_default(),
            url.path()
        );
        let mut state = self.state.lock().unwrap();
        state.sent.push(Sent {
            scheme: url.scheme().to_owned(),
            place: place.clone(),
            authorization: request
                .headers()
                .iter()
                .find(|header| header.name() == "authorization")
                .map(|header| String::from_utf8_lossy(header.value()).into_owned()),
            headers: request
                .headers()
                .iter()
                .map(|header| header.name().to_owned())
                .collect(),
        });
        match state.replies.get(&place).cloned() {
            Some(Reply::Answer(status, body)) => Box::pin(async move {
                Ok(HttpResponse {
                    status,
                    headers: Vec::new(),
                    body: Box::new(Body(Some(body.into_bytes()))),
                })
            }),
            Some(Reply::Hang) => Box::pin(std::future::pending()),
            None => Box::pin(async {
                Err(Error::new(
                    Category::Network,
                    error_code!("network.connect"),
                ))
            }),
        }
    }
}

// ----- the rig ---------------------------------------------------------------------------------

struct Rig {
    spawner: FakeSpawner,
    suite: Suite,
    policy: EgressPolicy,
    locators: FakeHubLocators,
    engine: Engine,
}

/// How an engine is made for a test.
struct Made {
    platform: PlatformKind,
    /// Whether the egress policy takes emulator hosts, as the desktop's does.
    fillable: bool,
}

const DESKTOP: Made = Made {
    platform: PlatformKind::Desktop,
    fillable: true,
};

fn rig_with(source: &Source, made: &Made) -> Rig {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock)),
    };
    let store = StorePorts {
        source: Arc::new(source.clone()),
        random: Arc::new(FakeRandom::with_seed(5)),
        clock: Arc::new(FakeClock::default()),
        fencing: Fencing::Exclusive,
        credentials: CredentialHome::Vault,
    };
    let policy = if made.fillable {
        EgressPolicy::with_conditional(ConditionalHosts::fillable())
    } else {
        EgressPolicy::fixed()
    };
    let suite = Suite::new(&policy);
    let locators = FakeHubLocators::new();
    let network = NetworkPorts {
        http: Arc::new(suite.clone()),
        signer: Arc::new(FakeSigner::new()),
        policy: policy.clone(),
        google: None,
        gcloud: None,
        emulators: EmulatorReach {
            platform: made.platform,
            locators: (made.platform == PlatformKind::Desktop)
                .then(|| Arc::new(locators.clone()) as Arc<dyn firecraft_ports::HubLocators>),
        },
    };
    Rig {
        engine: Engine::with_network(
            commands::registry(about()).unwrap(),
            ports,
            Some(store),
            Some(network),
            None,
        ),
        spawner,
        suite,
        policy,
        locators,
    }
}

fn rig() -> Rig {
    rig_with(&new_source(), &DESKTOP)
}

impl Rig {
    fn run(&self, id: &str, params: &Value) -> Result<Value, Error> {
        let mut invocation = self.engine.by(Caller::Interface).invoke(id, params);
        self.spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    }

    fn discover(&self) -> Value {
        self.run("connections.discover_emulators", &json!({}))
            .unwrap()
    }

    fn add(&self, params: &Value) -> Result<Value, Error> {
        self.run("connections.add_emulator", params)
    }

    fn list(&self) -> Value {
        self.run("connections.list", &json!({})).unwrap()
    }

    /// The hosts the egress policy admits as the user's, each as `scheme://host:port`.
    fn policy_hosts(&self) -> Vec<String> {
        self.policy
            .emulator_hosts()
            .iter()
            .map(|added| {
                format!(
                    "{}://{}:{}",
                    if added.https() { "https" } else { "http" },
                    added.host(),
                    added.port()
                )
            })
            .collect()
    }
}

fn code(error: &Error) -> &str {
    error.code().as_str()
}

/// The found emulators of an output, as `service host:port`.
fn found(output: &Value) -> Vec<String> {
    let mut found: Vec<String> = output
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            format!(
                "{} {}:{}",
                entry["service"].as_str().unwrap(),
                entry["address"]["host"].as_str().unwrap(),
                entry["address"]["port"]
            )
        })
        .collect();
    found.sort();
    found
}

// ----- point 1: always Local, never a Google host ----------------------------------------------

#[test]
fn an_emulator_connection_is_local_whatever_the_caller_sends_and_cannot_be_retagged() {
    covers!("CON-033");
    let rig = rig();
    rig.suite.runs(EmulatorService::Firestore, "127.0.0.1:8080");
    let added = rig
        .add(&json!({
            "project_id": "demo-project",
            "environment": "production",
            "firestore": "127.0.0.1:8080",
        }))
        .unwrap();
    let connection = &added["connection"];
    assert_eq!(connection["environment"], "local");
    assert_eq!(connection["method"], "emulator");
    assert_eq!(connection["state"]["state"], "ready");
    let id = connection["id"].as_str().unwrap();
    for tag in ["production", "staging", "development"] {
        let refused = rig
            .run(
                "connections.update",
                &json!({"connection": id, "environment": tag}),
            )
            .unwrap_err();
        assert_eq!(code(&refused), "connections.wrong_kind", "{tag}");
    }
    let listed = rig.list();
    assert_eq!(listed["connections"][0]["environment"], "local");
}

/// A recording client that answers nothing: whatever reaches it was sent.
#[derive(Clone, Default)]
struct Recorder {
    sent: Arc<Mutex<Vec<String>>>,
}

impl HttpClient for Recorder {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        self.sent.lock().unwrap().push(request.url().to_string());
        Box::pin(async {
            Err(Error::new(
                Category::Network,
                error_code!("network.connect"),
            ))
        })
    }
}

fn request(class: DestinationClass, url: &str) -> HttpRequest {
    HttpRequest::new(class, Method::Get, Url::parse(url).unwrap()).unwrap()
}

#[test]
fn each_join_adapter_refuses_a_host_of_the_other_class_before_anything_is_sent() {
    covers!("SEC-054", "ARC-093", "CON-033");
    let recorder = Recorder::default();
    // An emulator connection's transport: no request to a Google host, whatever class it says.
    let emulator = EmulatorJoined {
        http: Arc::new(recorder.clone()),
        emulators: vec![(
            EmulatorService::Firestore,
            EmulatorAddress::default_for(EmulatorService::Firestore),
        )],
        gate: None,
    };
    let google = "https://firestore.googleapis.com/v1/projects/demo-project/databases";
    let refused = block_on(emulator.send(request(DestinationClass::RealProject, google)))
        .unwrap()
        .unwrap_err();
    assert_eq!(code(&refused), "connections.emulator.wrong_class");
    let refused = block_on(emulator.send(request(DestinationClass::Emulator, google)))
        .unwrap()
        .unwrap_err();
    assert_eq!(code(&refused), "connections.emulator.not_its_emulator");
    // Nor to another emulator than the connection's own: its hosts are fixed (SEC-054).
    let refused = block_on(emulator.send(request(
        DestinationClass::Emulator,
        "http://127.0.0.1:9099/",
    )))
    .unwrap()
    .unwrap_err();
    assert_eq!(code(&refused), "connections.emulator.not_its_emulator");

    // A real project's transport: nothing to this machine.
    let net = crate::connections::Net::new(
        Arc::new(FakeClock::default()),
        Arc::new(FakeSpawner::new()),
        None,
    );
    let joined = crate::connections::join::Joined {
        driver: (*net.driver).clone(),
        http: Arc::new(recorder.clone()),
        connection: firecraft_store::records::RecordId::new(&FakeRandom::with_seed(1)).unwrap(),
        access: firecraft_auth::Access::ReadWrite,
        quota: crate::connections::join::Quota::NotChosen,
        gate: crate::connections::limit::Gate::new(8),
        uses: None,
        scope: firecraft_ports::ResourceScope::account(),
    };
    let refused = block_on(joined.send(request(
        DestinationClass::Emulator,
        "http://127.0.0.1:8080/",
    )))
    .unwrap()
    .unwrap_err();
    assert_eq!(
        code(&refused),
        crate::connections::join::WRONG_CLASS.as_str()
    );
    if let Ok(loopback) = HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse("http://127.0.0.1:8080/").unwrap(),
    ) {
        let refused = block_on(joined.send(loopback)).unwrap().unwrap_err();
        assert_eq!(code(&refused), "connections.join.unknown_service");
    }
    assert!(recorder.sent.lock().unwrap().is_empty());
}

// ----- point 2: only the admin token -----------------------------------------------------------

#[test]
fn a_request_with_a_real_credential_is_refused_before_it_is_sent() {
    covers!("CON-032", "SEC-054");
    let recorder = Recorder::default();
    // A made-up token of the form Google issues, never a real one.
    let real = format!("Bearer {}.synthetic-real-credential", ["ya", "29"].concat());
    let carrying = || {
        request(DestinationClass::Emulator, "http://127.0.0.1:9099/")
            .with_header("authorization", real.as_bytes())
            .unwrap()
    };
    let emulator = EmulatorJoined {
        http: Arc::new(recorder.clone()),
        emulators: vec![(
            EmulatorService::Authentication,
            EmulatorAddress::default_for(EmulatorService::Authentication),
        )],
        gate: None,
    };
    let refused = block_on(emulator.send(carrying())).unwrap().unwrap_err();
    assert_eq!(code(&refused), "clients.emulator_real_credential");
    assert!(!format!("{refused:?}").contains("synthetic-real-credential"));
    let discovery = DiscoveryTransport {
        http: Arc::new(recorder.clone()),
    };
    let refused = block_on(discovery.send(carrying())).unwrap().unwrap_err();
    assert_eq!(code(&refused), "clients.emulator_real_credential");
    let quota = request(DestinationClass::Emulator, "http://127.0.0.1:9099/")
        .with_header("x-goog-user-project", "demo-project")
        .unwrap();
    let refused = block_on(emulator.send(quota)).unwrap().unwrap_err();
    assert_eq!(code(&refused), "clients.emulator_user_project");
    assert!(recorder.sent.lock().unwrap().is_empty());
}

#[test]
fn the_test_sends_the_probe_table_with_the_admin_token_and_tells_each_emulator_apart() {
    covers!("CON-002", "CON-032", "CON-128");
    let rig = rig();
    rig.suite
        .runs(EmulatorService::Firestore, "127.0.0.1:8080")
        .runs(EmulatorService::CloudStorage, "127.0.0.1:9199")
        // Something else answers at the Realtime Database's port.
        .answer("127.0.0.1:9000 /", 200, "Ok");
    // The Authentication emulator is stopped.
    let added = rig
        .add(&json!({
            "project_id": "demo-project",
            "firestore": "127.0.0.1:8080",
            "authentication": "127.0.0.1:9099",
            "realtime_database": "127.0.0.1:9000",
            "cloud_storage": "127.0.0.1:9199",
        }))
        .unwrap();
    let outcomes: Vec<(String, String)> = added["test"]["emulators"]
        .as_array()
        .unwrap()
        .iter()
        .map(|report| {
            (
                report["service"].as_str().unwrap().to_owned(),
                report["outcome"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        outcomes,
        [
            ("firestore".into(), "reachable".into()),
            ("authentication".into(), "not_running".into()),
            ("realtime_database".into(), "something_else".into()),
            ("cloud_storage".into(), "reachable".into()),
        ]
    );
    // Saved whatever the test said about running (CON-123).
    assert!(added["connection"]["id"].is_string());
    let running: Vec<&str> = added["connection"]["emulators"]
        .as_array()
        .unwrap()
        .iter()
        .map(|view| view["running"].as_str().unwrap())
        .collect();
    assert_eq!(running, ["running", "stopped", "something_else", "running"]);
    // Only the requests of the probe table, each with the admin token alone.
    let table = ["/", "/v0", "/b"];
    let sent = rig.suite.sent();
    let tested: Vec<&Sent> = sent
        .iter()
        .filter(|sent| sent.authorization.is_some())
        .collect();
    assert_eq!(tested.len(), 5, "{sent:?}");
    for sent in tested {
        assert_eq!(sent.authorization.as_deref(), Some("Bearer owner"));
        assert_eq!(sent.headers, ["authorization"]);
        assert!(table.contains(&sent.place.split(' ').nth(1).unwrap()));
    }
}

// ----- point 3: discovery and egress agree on hosts --------------------------------------------

#[test]
fn discovery_and_the_egress_policy_hold_the_same_added_hosts() {
    covers!("CON-030", "SEC-022", "SEC-054");
    let rig = rig();
    rig.suite
        .runs(EmulatorService::Firestore, "devbox.test:8080")
        .runs(EmulatorService::Authentication, "[fd00::5]:9099");
    assert!(rig.policy_hosts().is_empty());
    let added = rig
        .add(&json!({
            "project_id": "demo-project",
            "firestore": "devbox.test:8080",
            "authentication": "[fd00::5]:9099",
        }))
        .unwrap();
    // The warning's fact: both go unencrypted to another machine.
    assert_eq!(
        added["not_encrypted"],
        json!(["firestore", "authentication"])
    );
    let shown = &added["connection"]["emulators"];
    assert_eq!(shown[0]["address"]["not_encrypted"], true);
    assert_eq!(
        rig.policy_hosts(),
        ["http://devbox.test:8080", "http://[fd00::5]:9099"]
    );
    // A hub that names the added host is believed for it, and one that names another is not:
    // the other host is dropped and never asked.
    rig.suite.answer(
        "127.0.0.1:4400 /emulators",
        200,
        r#"{"firestore":{"name":"firestore","host":"devbox.test","port":8080},
            "auth":{"name":"auth","host":"elsewhere.test","port":9099}}"#,
    );
    rig.suite.forget_sent();
    let discovered = rig.discover();
    assert_eq!(
        found(&discovered["emulators"]),
        ["firestore devbox.test:8080"]
    );
    assert_eq!(discovered["dropped_hosts"], 1);
    assert_eq!(
        discovered["emulators"][0]["connections"],
        json!([added["connection"]["id"]])
    );
    assert!(
        rig.suite
            .sent()
            .iter()
            .all(|sent| !sent.place.starts_with("elsewhere.test"))
    );
    // Removing the connection takes its hosts out of the policy.
    let id = added["connection"]["id"].as_str().unwrap();
    let name = added["connection"]["name"].as_str().unwrap();
    let mut removed = rig.engine.by(Caller::Interface).invoke_with(
        "connections.remove",
        &json!({"connection": id}),
        Options::default().confirmed(name),
    );
    rig.spawner.run_until_stalled();
    block_on(removed.outcome()).unwrap().unwrap();
    assert!(rig.policy_hosts().is_empty());
}

#[test]
fn a_host_other_than_loopback_is_refused_on_the_web_and_where_the_policy_is_fixed() {
    covers!("SEC-070", "CON-122");
    let web = rig_with(
        &new_source(),
        &Made {
            platform: PlatformKind::Web,
            fillable: false,
        },
    );
    let refused = web
        .add(&json!({"project_id": "demo-project", "firestore": "devbox.test:8080"}))
        .unwrap_err();
    assert_eq!(
        code(&refused),
        "clients.emulator_address_remote_desktop_only"
    );
    let refused = web
        .add(&json!({"project_id": "demo-project", "firestore": "https://127.0.0.1:8443"}))
        .unwrap_err();
    assert_eq!(
        code(&refused),
        "clients.emulator_address_https_desktop_only"
    );
    // Loopback is the web's emulator host.
    web.suite.runs(EmulatorService::Firestore, "127.0.0.1:8080");
    web.add(&json!({"project_id": "demo-project", "firestore": "127.0.0.1:8080"}))
        .unwrap();
    // A desktop whose policy cannot take hosts refuses too, and saves nothing.
    let fixed = rig_with(
        &new_source(),
        &Made {
            platform: PlatformKind::Desktop,
            fillable: false,
        },
    );
    let refused = fixed
        .add(&json!({"project_id": "demo-project", "firestore": "devbox.test:8080"}))
        .unwrap_err();
    assert_eq!(code(&refused), "egress.emulator_hosts_fixed");
    assert_eq!(fixed.list()["connections"], json!([]));
    // An address that is refused saves nothing either.
    let refused = rig()
        .add(&json!({"project_id": "demo-project", "firestore": "127.0.0.1:0"}))
        .unwrap_err();
    assert_eq!(code(&refused), "clients.emulator_address_port");
}

// ----- point 4: the scheme is kept -------------------------------------------------------------

#[test]
fn an_https_emulator_is_never_contacted_in_clear() {
    covers!("CON-122", "SEC-021", "SEC-022");
    let rig = rig();
    rig.suite
        .runs(EmulatorService::Firestore, "tls.devbox.test:8443");
    let added = rig
        .add(&json!({
            "project_id": "demo-project",
            "firestore": "https://tls.devbox.test:8443",
        }))
        .unwrap();
    assert_eq!(added["test"]["emulators"][0]["outcome"], "reachable");
    assert_eq!(added["not_encrypted"], json!([]));
    assert_eq!(rig.policy_hosts(), ["https://tls.devbox.test:8443"]);
    // A locator file names the host as `http`, as the Firebase CLI writes every origin; its hub
    // is asked over `https`, the scheme the user chose.
    rig.locators.add_file(
        "hub-demo-project.json",
        r#"{"version":"15.26.0","origins":["http://tls.devbox.test:8443"],"pid":4242}"#,
    );
    rig.suite.answer(
        "tls.devbox.test:8443 /",
        200,
        r#"{"version":"15.26.0","origins":[],"pid":4242}"#,
    );
    rig.discover();
    // The connection's own test again.
    let id = added["connection"]["id"].as_str().unwrap();
    rig.run("connections.test", &json!({"connection": id}))
        .unwrap();
    let to_host: Vec<Sent> = rig
        .suite
        .sent()
        .into_iter()
        .filter(|sent| sent.place.starts_with("tls.devbox.test:"))
        .collect();
    assert!(to_host.len() >= 3, "{to_host:?}");
    assert!(
        to_host.iter().all(|sent| sent.scheme == "https"),
        "{to_host:?}"
    );
}

// ----- point 7: find emulators at start --------------------------------------------------------

#[test]
fn the_run_at_start_is_on_loopback_only_and_follows_the_setting() {
    covers!("CON-117", "CON-030");
    let rig = rig();
    rig.suite
        .runs(EmulatorService::Firestore, "devbox.test:8080");
    rig.add(&json!({"project_id": "demo-project", "firestore": "devbox.test:8080"}))
        .unwrap();
    rig.suite.runs(EmulatorService::Firestore, "127.0.0.1:8080");
    rig.suite.forget_sent();
    let at_start = rig
        .run("connections.discover_emulators", &json!({"at_start": true}))
        .unwrap();
    assert_eq!(at_start["ran"], true);
    assert_eq!(found(&at_start["emulators"]), ["firestore 127.0.0.1:8080"]);
    let sent = rig.suite.sent();
    assert!(!sent.is_empty());
    assert!(
        sent.iter().all(|sent| sent.place.starts_with("127.0.0.1:")),
        "{sent:?}"
    );
    // Off: nothing is sent at start.
    rig.run(
        "settings.set",
        &json!({"key": "behavior.find_emulators_at_start", "value": false}),
    )
    .unwrap();
    rig.suite.forget_sent();
    let off = rig
        .run("connections.discover_emulators", &json!({"at_start": true}))
        .unwrap();
    assert_eq!(off["ran"], false);
    assert!(rig.suite.sent().is_empty());
    // The web never discovers at start, whatever the setting says.
    let web = rig_with(
        &new_source(),
        &Made {
            platform: PlatformKind::Web,
            fillable: false,
        },
    );
    let skipped = web
        .run("connections.discover_emulators", &json!({"at_start": true}))
        .unwrap();
    assert_eq!(skipped["ran"], false);
    assert!(web.suite.sent().is_empty());
}

// ----- point 8: the list of found emulators ----------------------------------------------------

#[test]
fn found_emulators_live_in_memory_and_a_saved_one_comes_back_by_itself() {
    covers!("CON-123", "CON-119");
    let source = new_source();
    let rig = rig_with(&source, &DESKTOP);
    rig.suite
        .runs(EmulatorService::Firestore, "127.0.0.1:8080")
        .runs(EmulatorService::Authentication, "127.0.0.1:9099");
    // No hub answers: each service's own probe finds it (CON-119).
    let first = rig.discover();
    assert_eq!(first["probed"], true);
    assert_eq!(
        found(&first["emulators"]),
        ["authentication 127.0.0.1:9099", "firestore 127.0.0.1:8080"]
    );
    let added = rig
        .add(&json!({"project_id": "demo-project", "firestore": "127.0.0.1:8080"}))
        .unwrap();
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    // Both stop: the unsaved one leaves the list, the saved one stays, marked stopped.
    rig.suite.stops("127.0.0.1:8080").stops("127.0.0.1:9099");
    let second = rig.discover();
    assert_eq!(found(&second["emulators"]), Vec::<String>::new());
    let listed = rig.list();
    assert_eq!(listed["connections"][0]["id"], id.as_str());
    assert_eq!(
        listed["connections"][0]["emulators"][0]["running"],
        "stopped"
    );
    assert_eq!(listed["found_emulators"], json!([]));
    // The saved one answers again: the next run marks it running, with no action of the user.
    rig.suite.runs(EmulatorService::Firestore, "127.0.0.1:8080");
    let third = rig.discover();
    assert_eq!(found(&third["emulators"]), ["firestore 127.0.0.1:8080"]);
    assert_eq!(third["emulators"][0]["connections"], json!([id]));
    assert_eq!(
        rig.list()["connections"][0]["emulators"][0]["running"],
        "running"
    );
    // The list is memory only: the next run of the program starts with none.
    drop(rig);
    let restarted = rig_with(&source, &DESKTOP);
    let listed = restarted.list();
    assert_eq!(listed["found_emulators"], json!([]));
    assert_eq!(
        listed["connections"][0]["emulators"][0]["running"],
        "unknown"
    );
}

/// A connection saved as `localhost` reaches the emulator a hub lists at `127.0.0.1` on the same
/// port: discovery marks it, takes its project, and does not ask it again; a test of it that
/// fails takes the found emulator off the list.
#[test]
fn an_emulator_saved_as_localhost_is_the_one_found_at_the_loopback_address() {
    covers!("CON-123", "CON-120");
    let rig = rig();
    rig.suite.runs(EmulatorService::Firestore, "127.0.0.1:8080");
    rig.suite.answer(
        "127.0.0.1:4400 /emulators",
        200,
        r#"{"firestore":{"name":"firestore","host":"127.0.0.1","port":8080}}"#,
    );
    rig.suite.answer(
        "127.0.0.1:4000 /api/config",
        200,
        r#"{"projectId":"demo-project","firestore":{"name":"firestore","host":"127.0.0.1","port":8080}}"#,
    );
    rig.discover();
    // The fake answers by the name it is sent, so `localhost` is played at its own place.
    rig.suite.runs(EmulatorService::Firestore, "localhost:8080");
    let added = rig.add(&json!({"firestore": "localhost:8080"})).unwrap();
    assert_eq!(added["connection"]["project_id"], "demo-project");
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    rig.suite.forget_sent();
    let again = rig.discover();
    assert_eq!(again["emulators"][0]["connections"], json!([id]));
    assert!(
        rig.suite
            .sent()
            .iter()
            .all(|sent| !sent.place.starts_with("localhost")),
        "{:?}",
        rig.suite.sent()
    );
    assert_eq!(
        rig.list()["connections"][0]["emulators"][0]["running"],
        "running"
    );
    rig.suite.stops("localhost:8080");
    rig.run("connections.test", &json!({"connection": id}))
        .unwrap();
    assert_eq!(rig.list()["found_emulators"], json!([]));
}

#[test]
fn a_cancelled_discovery_sends_nothing_more() {
    covers!("ARC-037", "CON-030");
    let rig = rig();
    // The hub's answer never comes.
    rig.suite.reply("127.0.0.1:4400 /emulators", Reply::Hang);
    let mut invocation = rig
        .engine
        .by(Caller::Interface)
        .invoke("connections.discover_emulators", &json!({}));
    rig.spawner.run_until_stalled();
    let before = rig.suite.sent().len();
    assert!(before >= 1);
    invocation.cancel();
    rig.spawner.run_until_stalled();
    let outcome = block_on(invocation.outcome()).unwrap();
    assert_eq!(
        code(&outcome.unwrap_err()),
        crate::invocation::CANCELLED.as_str()
    );
    assert_eq!(rig.suite.sent().len(), before);
}

// ----- point 9: the project ID -----------------------------------------------------------------

#[test]
fn the_project_comes_from_the_emulator_ui_then_from_the_caller() {
    covers!("CON-120", "CON-122", "CON-030");
    let with_ui = rig();
    with_ui.suite
        .runs(EmulatorService::Firestore, "127.0.0.1:8080")
        .answer(
            "127.0.0.1:4000 /api/config",
            200,
            r#"{"projectId":"demo-from-ui","firestore":{"name":"firestore","host":"127.0.0.1","port":8080}}"#,
        );
    let added = with_ui
        .add(&json!({"firestore": "127.0.0.1:8080"}))
        .unwrap();
    assert_eq!(added["connection"]["project_id"], "demo-from-ui");
    // A project that differs from the one the UI names saves nothing, and the answer names
    // the project found, cleaned, for the user to settle: an answer, not a failure.
    let before = with_ui.list()["connections"].as_array().unwrap().len();
    let differs = with_ui
        .add(&json!({"project_id": "demo-project", "firestore": "127.0.0.1:8080"}))
        .unwrap();
    assert!(differs["connection"].is_null(), "{differs}");
    assert!(differs["test"].is_null(), "{differs}");
    assert_eq!(differs["not_saved"]["project"]["shown"], "demo-from-ui");
    assert_eq!(
        with_ui.list()["connections"].as_array().unwrap().len(),
        before
    );
    // Where nothing names one, the caller's is used, and without it the user is asked.
    let other = rig();
    other
        .suite
        .runs(EmulatorService::Firestore, "127.0.0.1:8081");
    let refused = other
        .add(&json!({"firestore": "127.0.0.1:8081"}))
        .unwrap_err();
    assert_eq!(code(&refused), "connections.emulator.project_needed");
    let added = other
        .add(&json!({"project_id": "demo-project", "firestore": "127.0.0.1:8081"}))
        .unwrap();
    assert_eq!(added["connection"]["project_id"], "demo-project");
    assert_eq!(other.list()["connections"].as_array().unwrap().len(), 1);
}

#[test]
fn the_project_named_by_a_locator_file_is_used_on_desktop() {
    covers!("CON-120", "CON-030");
    let rig = rig();
    // A hub on another port, found only through its file, lists the Firestore emulator.
    rig.locators.add_file(
        "hub-demo-located.json",
        r#"{"version":"15.26.0","origins":["http://127.0.0.1:4401"],"pid":77}"#,
    );
    rig.suite
        .answer(
            "127.0.0.1:4401 /",
            200,
            r#"{"version":"15.26.0","origins":[],"pid":77}"#,
        )
        .answer(
            "127.0.0.1:4401 /emulators",
            200,
            r#"{"firestore":{"name":"firestore","host":"127.0.0.1","port":8085}}"#,
        )
        .runs(EmulatorService::Firestore, "127.0.0.1:8085");
    let found = rig.discover();
    assert_eq!(found["emulators"][0]["found_by"], "locator_file");
    assert_eq!(found["emulators"][0]["project"]["shown"], "demo-located");
    let added = rig.add(&json!({"firestore": "127.0.0.1:8085"})).unwrap();
    assert_eq!(added["connection"]["project_id"], "demo-located");
}

// ----- the stored form -------------------------------------------------------------------------

#[test]
fn an_emulator_connection_keeps_its_addresses_across_a_restart() {
    covers!("CON-121", "CON-122");
    let source = new_source();
    let rig = rig_with(&source, &DESKTOP);
    rig.add(&json!({
        "project_id": "demo-project",
        "firestore": "[::1]:8080",
        "cloud_storage": "https://tls.devbox.test:9443/",
    }))
    .unwrap();
    drop(rig);
    let restarted = rig_with(&source, &DESKTOP);
    let listed = restarted.list();
    let emulators = &listed["connections"][0]["emulators"];
    assert_eq!(emulators[0]["address"]["host"], "[::1]");
    assert_eq!(emulators[1]["address"]["scheme"], "https");
    assert_eq!(emulators[1]["address"]["host"], "tls.devbox.test");
    // Reading the saved connections fills the egress policy again (CON-035).
    assert_eq!(restarted.policy_hosts(), ["https://tls.devbox.test:9443"]);
}

// ----- reading addresses without saving --------------------------------------------------------

/// `connections.check_emulator_addresses` reads each typed address as adding would, and says per
/// service the scheme, host and port read and whether the connection would be marked not
/// encrypted, or why the address is refused. Only `localhost` and the loopback addresses are this
/// machine; any other name is another machine, whatever it might resolve to. It saves nothing,
/// sends nothing and adds no host to the egress policy (CON-031, CON-035, CON-121, CON-122,
/// SEC-022).
#[test]
fn addresses_are_read_as_adding_reads_them_without_saving_or_sending() {
    covers!("CON-035", "CON-122", "CON-121", "CON-031", "SEC-022");
    let rig = rig();
    let typed = json!({
        "firestore": "127.0.0.1:8080",
        "authentication": "localhost:9099",
        "realtime_database": "devbox.test:9000",
        "cloud_storage": "https://tls.devbox.test:8443",
    });
    let checked = rig
        .run("connections.check_emulator_addresses", &typed)
        .unwrap();
    let read: Vec<(String, String, String, u64, bool)> = checked["addresses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let address = &entry["address"];
            assert!(entry["refused"].is_null(), "{entry}");
            (
                entry["service"].as_str().unwrap().to_owned(),
                address["scheme"].as_str().unwrap().to_owned(),
                address["host"].as_str().unwrap().to_owned(),
                address["port"].as_u64().unwrap(),
                address["not_encrypted"].as_bool().unwrap(),
            )
        })
        .collect();
    let expected = [
        ("firestore", "http", "127.0.0.1", 8080, false),
        ("authentication", "http", "localhost", 9099, false),
        ("realtime_database", "http", "devbox.test", 9000, true),
        ("cloud_storage", "https", "tls.devbox.test", 8443, false),
    ]
    .map(|(service, scheme, host, port, clear)| {
        (
            service.to_owned(),
            scheme.to_owned(),
            host.to_owned(),
            port,
            clear,
        )
    });
    assert_eq!(read, expected);
    assert!(checked["project"].is_null());
    assert_eq!(checked["project_differs"], false);
    // Nothing saved, nothing sent, no host added.
    assert!(rig.suite.sent().is_empty());
    assert!(rig.policy_hosts().is_empty());
    assert_eq!(rig.list()["connections"], json!([]));

    // A name other than `localhost`, and a loopback-looking address that is not one of the two,
    // are other machines.
    let others = rig
        .run(
            "connections.check_emulator_addresses",
            &json!({"firestore": "loopback.test:8080", "authentication": "127.0.0.2:9099"}),
        )
        .unwrap();
    for entry in others["addresses"].as_array().unwrap() {
        assert_eq!(entry["address"]["not_encrypted"], true, "{entry}");
    }

    // The engine's reading is the one adding uses: the same services are marked not encrypted.
    rig.suite
        .runs(EmulatorService::Firestore, "127.0.0.1:8080")
        .runs(EmulatorService::Authentication, "localhost:9099")
        .runs(EmulatorService::RealtimeDatabase, "devbox.test:9000")
        .runs(EmulatorService::CloudStorage, "tls.devbox.test:8443");
    let mut add = typed.clone();
    add["project_id"] = json!("demo-project");
    let added = rig.add(&add).unwrap();
    let marked: Vec<String> = read
        .iter()
        .filter(|(_, _, _, _, clear)| *clear)
        .map(|(service, ..)| service.clone())
        .collect();
    assert_eq!(added["not_encrypted"], json!(marked));
}

/// A refused address is named with the refusal adding would give, the column of the first wrong
/// character included; the others are still read. On the web and where the policy is fixed a
/// host other than loopback is refused, as adding refuses it (CON-031, CON-035, SEC-070).
#[test]
fn a_refused_address_is_named_with_the_refusal_adding_would_give() {
    covers!("CON-031", "CON-035", "SEC-070", "CON-122");
    let rig = rig();
    let checked = rig
        .run(
            "connections.check_emulator_addresses",
            &json!({"firestore": "127.0.0.1:0", "authentication": "127.0.0.1:9099"}),
        )
        .unwrap();
    let refused = &checked["addresses"][0];
    assert!(refused["address"].is_null());
    assert_eq!(refused["refused"]["code"], "clients.emulator_address_port");
    assert_eq!(refused["refused"]["category"], "invalid_input");
    assert!(refused["refused"]["column"].as_u64().unwrap() >= 1);
    assert_eq!(checked["addresses"][1]["address"]["port"], 9099);
    let added = rig
        .add(&json!({"project_id": "demo-project", "firestore": "127.0.0.1:0"}))
        .unwrap_err();
    assert_eq!(code(&added), "clients.emulator_address_port");

    let web = rig_with(
        &new_source(),
        &Made {
            platform: PlatformKind::Web,
            fillable: false,
        },
    );
    let checked = web
        .run(
            "connections.check_emulator_addresses",
            &json!({"firestore": "devbox.test:8080", "authentication": "https://127.0.0.1:9099"}),
        )
        .unwrap();
    assert_eq!(
        checked["addresses"][0]["refused"]["code"],
        "clients.emulator_address_remote_desktop_only"
    );
    assert_eq!(
        checked["addresses"][1]["refused"]["code"],
        "clients.emulator_address_https_desktop_only"
    );
    let fixed = rig_with(
        &new_source(),
        &Made {
            platform: PlatformKind::Desktop,
            fillable: false,
        },
    );
    let checked = fixed
        .run(
            "connections.check_emulator_addresses",
            &json!({"firestore": "devbox.test:8080"}),
        )
        .unwrap();
    assert_eq!(
        checked["addresses"][0]["refused"]["code"],
        "egress.emulator_hosts_fixed"
    );
    assert!(fixed.suite.sent().is_empty());
}

/// The check names the project the found emulators run for, cleaned, and says whether the one
/// given differs, which adding refuses: the interface can say which project the emulators run
/// for (CON-120).
#[test]
fn the_check_names_the_project_the_emulators_run_for() {
    covers!("CON-120", "SEC-128");
    let rig = rig();
    rig.suite
        .runs(EmulatorService::Firestore, "127.0.0.1:8080")
        .answer(
            "127.0.0.1:4000 /api/config",
            200,
            r#"{"projectId":"demo-from-ui","firestore":{"name":"firestore","host":"127.0.0.1","port":8080}}"#,
        );
    let typed = json!({"project_id": "demo-project", "firestore": "localhost:8080"});
    // Before any discovery the check knows no project, and sends nothing to learn one.
    let before = rig
        .run("connections.check_emulator_addresses", &typed)
        .unwrap();
    assert!(before["project"].is_null());
    assert!(rig.suite.sent().is_empty());
    // Adding runs a discovery, finds the project and saves nothing; the check then names it.
    let differs = rig.add(&typed).unwrap();
    assert_eq!(differs["not_saved"]["project"]["shown"], "demo-from-ui");
    let after = rig
        .run("connections.check_emulator_addresses", &typed)
        .unwrap();
    assert_eq!(after["project"]["shown"], "demo-from-ui");
    assert_eq!(after["project_differs"], true);
    let same = rig
        .run(
            "connections.check_emulator_addresses",
            &json!({"project_id": "demo-from-ui", "firestore": "localhost:8080"}),
        )
        .unwrap();
    assert_eq!(same["project_differs"], false);
    let unnamed = rig
        .run(
            "connections.check_emulator_addresses",
            &json!({"firestore": "localhost:8080"}),
        )
        .unwrap();
    assert_eq!(unnamed["project"]["shown"], "demo-from-ui");
    assert_eq!(unnamed["project_differs"], false);
}
