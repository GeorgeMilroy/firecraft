//! Discovery and the connection test of `firecraft-clients` against the pinned emulators, through
//! the desktop HTTP adapter and the desktop adapter of `HubLocators` (CON-030, CON-119, CON-002,
//! CON-032, CON-128), and then the same through the engine's commands, as the desktop app drives
//! them (CON-031, CON-033, CON-034, CON-123).
//!
//! Every request the clients send goes through [`Transport`], an `HttpClient` made here that
//! notes it and hands it to the adapter. For the connection test it does what the engine's
//! transport will: it attaches the admin token with `attach_admin` and runs
//! `check_emulator_request` before anything is sent. At the end of each test the suite is shown
//! to hold nothing new: the hub lists the same emulators, Storage the same buckets, and the
//! project no account, no collection and no data, as far as the emulators can list them.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;

use firecraft_clients::emulators::check::{EmulatorResult, check_emulator, test_emulators};
use firecraft_clients::emulators::discovery::{Discovery, DiscoveryOptions, FoundBy, discover};
use firecraft_clients::{
    AddedHosts, EmulatorAddress, EmulatorHost, EmulatorPorts, EmulatorRequest, EmulatorService,
    Target, attach_admin, check_emulator_request,
};
use firecraft_model::{Error, SecretBytes};
use firecraft_platform_native::{NativeHttpClient, NativeHubLocators};
use firecraft_ports::{
    BoxFuture, EgressPolicy, HttpClient, HttpRequest, HttpResponse, HubLocators, Method, Url,
};
use firecraft_testkit::emulators::{ADMIN_TOKEN, EmulatorSuite, Service};
use firecraft_testkit::{TempDir, loopback_listener};
use serde_json::{Value, json};

/// The time limit of each request: generous, since a Java emulator on a busy machine is slow.
fn limit() -> BoxFuture<'static, ()> {
    Box::pin(tokio::time::sleep(Duration::from_secs(10)))
}

fn never_cancelled() -> bool {
    false
}

/// One request as the clients built it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Sent {
    method: Method,
    port: u16,
    path: String,
    query: Option<String>,
    host: String,
    headers: Vec<String>,
}

/// The `HttpClient` the clients are given: it notes each request, and for the connection test
/// attaches and checks what the engine's transport will.
struct Transport {
    adapter: NativeHttpClient,
    /// For the connection test: the port of each service, to attach its admin token.
    admin: Option<Vec<(u16, EmulatorService)>>,
    sent: Mutex<Vec<Sent>>,
}

impl Transport {
    fn new(admin: Option<Vec<(u16, EmulatorService)>>) -> Self {
        Self {
            adapter: NativeHttpClient::new(EgressPolicy::fixed()).unwrap(),
            admin,
            sent: Mutex::new(Vec::new()),
        }
    }

    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }

    fn prepare(&self, request: HttpRequest) -> Result<HttpRequest, Error> {
        let url = request.url().clone();
        self.sent.lock().unwrap().push(Sent {
            method: request.method(),
            port: url.port_or_known_default().unwrap(),
            path: url.path().to_owned(),
            query: url.query().map(str::to_owned),
            host: url.host_str().unwrap().to_owned(),
            headers: request
                .headers()
                .iter()
                .map(|header| header.name().to_owned())
                .collect(),
        });
        let request = match &self.admin {
            Some(services) => {
                let port = url.port_or_known_default().unwrap();
                let target = services
                    .iter()
                    .find(|(known, _)| *known == port)
                    .map_or(Target::Hub, |(_, service)| Target::Service(*service));
                attach_admin(request, target)?
            }
            None => request,
        };
        check_emulator_request(&request)?;
        Ok(request)
    }
}

impl HttpClient for Transport {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let prepared = self.prepare(request);
        Box::pin(async move { self.adapter.send(prepared?).await })
    }
}

/// Every request was one of the emulator probe table, a bare `GET` to `127.0.0.1` with no query
/// and no header from the clients (CON-128, SEC-054).
fn assert_only_table_requests(sent: &[Sent]) {
    assert!(!sent.is_empty());
    let table: BTreeSet<&str> = EmulatorRequest::ALL.iter().map(|r| r.path()).collect();
    for request in sent {
        assert_eq!(request.method, Method::Get, "{request:?}");
        assert!(table.contains(request.path.as_str()), "{request:?}");
        assert_eq!(request.query, None, "{request:?}");
        assert_eq!(request.host, "127.0.0.1", "{request:?}");
        assert!(request.headers.is_empty(), "{request:?}");
    }
}

/// Ports nothing listens on: taken from the system together, then released.
fn closed_ports<const N: usize>() -> [u16; N] {
    let listeners: Vec<_> = (0..N).map(|_| loopback_listener().unwrap()).collect();
    let ports: Vec<u16> = listeners
        .iter()
        .map(|listener| listener.local_addr().unwrap().port())
        .collect();
    drop(listeners);
    ports.try_into().unwrap()
}

async fn run(
    http: &Transport,
    locators: Option<&dyn HubLocators>,
    ports: EmulatorPorts,
) -> Discovery {
    let added = AddedHosts::none();
    let options = DiscoveryOptions {
        ports,
        added: &added,
        limit: &limit,
        cancel: &never_cancelled,
    };
    discover(http, locators, &options).await.unwrap()
}

/// What the suite's emulators found, as (service, port, project, how).
fn found(discovery: &Discovery) -> Vec<(EmulatorService, u16, Option<String>, FoundBy)> {
    discovery
        .emulators
        .iter()
        .map(|found| {
            assert!(found.address.host().is_loopback(), "{found:?}");
            (
                found.service,
                found.address.port(),
                found.project.as_ref().map(|p| p.as_str().to_owned()),
                found.found_by,
            )
        })
        .collect()
}

fn service_of(service: EmulatorService) -> Service {
    match service {
        EmulatorService::Firestore => Service::Firestore,
        EmulatorService::Authentication => Service::Auth,
        EmulatorService::RealtimeDatabase => Service::Database,
        EmulatorService::CloudStorage => Service::Storage,
    }
}

/// The suite's four emulators, as discovery should report them.
fn expected(
    suite: &EmulatorSuite,
    project: Option<&str>,
    how: FoundBy,
) -> Vec<(EmulatorService, u16, Option<String>, FoundBy)> {
    EmulatorService::ALL
        .iter()
        .map(|service| {
            (
                *service,
                suite.endpoint(service_of(*service)).port(),
                project.map(str::to_owned),
                how,
            )
        })
        .collect()
}

/// A request of the test kit itself, beside the clients: through the adapter, to loopback.
async fn ask(
    client: &NativeHttpClient,
    method: Method,
    url: &str,
    authorization: &str,
    body: Option<&Value>,
) -> (u16, Value, String) {
    let url = Url::parse(url).unwrap();
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    let mut request = HttpRequest::new(firecraft_ports::DestinationClass::Emulator, method, url)
        .unwrap()
        .with_secret_header(
            "authorization",
            SecretBytes::new(authorization.as_bytes().to_vec()),
        )
        .unwrap();
    if let Some(body) = body {
        request = request
            .with_header("content-type", "application/json")
            .unwrap()
            .with_body(serde_json::to_vec(body).unwrap());
    }
    let mut response = client.send(request).await.unwrap();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.body.next_chunk().await.unwrap() {
        bytes.extend_from_slice(&chunk);
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (response.status, value, text)
}

/// What the suite holds, as far as its emulators can list it with the admin token.
#[derive(Debug, PartialEq, Eq)]
struct Held {
    emulators: BTreeSet<(String, u64)>,
    buckets: BTreeSet<String>,
    accounts: usize,
    collections: usize,
    data: Value,
}

async fn held(suite: &EmulatorSuite) -> Held {
    let client = NativeHttpClient::new(EgressPolicy::fixed()).unwrap();
    let owner = format!("Bearer {ADMIN_TOKEN}");
    let project = suite.project_id();
    let (status, list, _) = ask(
        &client,
        Method::Get,
        &format!("{}/emulators", suite.hub().origin()),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, 200);
    let emulators = list
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, entry)| (name.clone(), entry["port"].as_u64().unwrap()))
        .collect();
    let storage = suite.endpoint(Service::Storage).origin();
    let (status, buckets, text) =
        ask(&client, Method::Get, &format!("{storage}/b"), &owner, None).await;
    assert_eq!(status, 200, "{text}");
    // KC-312: the bucket listing names its kind.
    assert_eq!(buckets["kind"], "storage#buckets", "{text}");
    let buckets = buckets["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| item["name"].as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default();
    let auth = suite.endpoint(Service::Auth).origin();
    let (status, accounts, text) = ask(
        &client,
        Method::Get,
        &format!(
            "{auth}/identitytoolkit.googleapis.com/v1/projects/{project}/accounts:batchGet?maxResults=100"
        ),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let firestore = suite.endpoint(Service::Firestore).origin();
    let (status, collections, text) = ask(
        &client,
        Method::Post,
        &format!(
            "{firestore}/v1/projects/{project}/databases/(default)/documents:listCollectionIds"
        ),
        &owner,
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let database = suite.endpoint(Service::Database).origin();
    let (status, data, text) = ask(
        &client,
        Method::Get,
        &format!("{database}/.json?ns={}", suite.database_namespace()),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    Held {
        emulators,
        buckets,
        accounts: accounts["users"].as_array().map_or(0, Vec::len),
        collections: collections["collectionIds"].as_array().map_or(0, Vec::len),
        data,
    }
}

/// Discovery finds the suite by its hub at the configured port, by its locator file when the
/// configured port is another, and by each service's probe when no hub is asked; a locator file
/// whose `pid` no hub answers with is ignored; and none of it changes the suite.
#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn discovery_finds_the_suite_by_its_hub_its_locator_file_and_its_probes() {
    firecraft_testkit::covers!(C: "CON-030", "CON-119", "CON-120", "CON-128", "SEC-054", "QA-050");
    let suite = EmulatorSuite::start().unwrap();
    let before = held(&suite).await;
    let project = suite.project_id().to_owned();
    let [
        closed_hub,
        closed_ui,
        closed_a,
        closed_b,
        closed_c,
        closed_d,
    ] = closed_ports::<6>();
    let services = |service: EmulatorService| suite.endpoint(service_of(service)).port();

    // KC-308: each entry of the hub's list holds `listen`, with the address, port and family of
    // each listen address, and a connectable `host`.
    let client = NativeHttpClient::new(EgressPolicy::fixed()).unwrap();
    let (_, list, _) = ask(
        &client,
        Method::Get,
        &format!("{}/emulators", suite.hub().origin()),
        "Bearer owner",
        None,
    )
    .await;
    for service in EmulatorService::ALL {
        let entry = &list[service.hub_name()];
        assert_eq!(entry["name"], service.hub_name(), "{list}");
        assert_eq!(entry["host"], "127.0.0.1", "{list}");
        let listen = entry["listen"].as_array().unwrap();
        assert!(!listen.is_empty(), "{list}");
        for address in listen {
            assert!(address["address"].is_string(), "{list}");
            assert!(address["port"].is_u64(), "{list}");
            assert!(
                matches!(address["family"].as_str(), Some("IPv4" | "IPv6")),
                "{list}"
            );
        }
    }

    // 1. The hub at the configured port (the suite's, as a user would set it, CON-118).
    let http = Transport::new(None);
    let ports = EmulatorPorts {
        hub: suite.hub().port(),
        ui: closed_ui,
        firestore: closed_a,
        authentication: closed_b,
        realtime_database: closed_c,
        cloud_storage: closed_d,
    };
    let discovery = run(&http, None, ports).await;
    assert_eq!(found(&discovery), expected(&suite, None, FoundBy::Hub));
    assert!(!discovery.probed);
    assert_eq!(discovery.dropped_hosts, 0);
    assert_only_table_requests(&http.sent());

    // 2. Its locator file, read through the desktop adapter from the CLI's temporary directory
    // (KC-019), when the configured port is another: the hub is found on its own port, with the
    // project from the file's name.
    let locators = NativeHubLocators::in_directory(suite.temporary_directory().to_path_buf());
    let files = locators.read().await.unwrap();
    let file = files
        .iter()
        .find(|file| file.project() == project)
        .unwrap_or_else(|| panic!("no hub-{project}.json among {} files", files.len()));
    let written: Value = serde_json::from_slice(file.bytes()).unwrap();
    assert!(written["version"].is_string(), "{written}");
    assert!(written["origins"].is_array(), "{written}");
    assert!(written["pid"].is_u64(), "{written}");
    let http = Transport::new(None);
    let ports = EmulatorPorts {
        hub: closed_hub,
        ..ports
    };
    let discovery = run(&http, Some(&locators), ports).await;
    assert_eq!(
        found(&discovery),
        expected(&suite, Some(&project), FoundBy::LocatorFile)
    );
    assert_eq!(discovery.hubs.len(), 1);
    assert_eq!(discovery.hubs[0].address.port(), suite.hub().port());
    assert_eq!(discovery.hubs[0].found_by, FoundBy::LocatorFile);
    assert_eq!(discovery.stale_locators, 0);
    assert!(!discovery.probed);
    assert_only_table_requests(&http.sent());

    // 3. A stale locator file, in a directory of this test's own: the hub at its origin answers
    // with another `pid`, so the file is ignored and the hub is never asked for its list.
    let stale = TempDir::new("firecraft-stale-locator").unwrap();
    let mut outlived = written.clone();
    outlived["pid"] = json!(written["pid"].as_u64().unwrap() + 1);
    std::fs::write(
        stale.path().join("hub-demo-stale.json"),
        serde_json::to_vec(&outlived).unwrap(),
    )
    .unwrap();
    let http = Transport::new(None);
    let stale_locators = NativeHubLocators::in_directory(stale.path().to_path_buf());
    let discovery = run(&http, Some(&stale_locators), ports).await;
    assert!(discovery.emulators.is_empty(), "{discovery:?}");
    assert!(discovery.hubs.is_empty());
    assert_eq!(discovery.stale_locators, 1);
    assert!(discovery.probed);
    let asked_hub: Vec<String> = http
        .sent()
        .iter()
        .filter(|sent| sent.port == suite.hub().port())
        .map(|sent| sent.path.clone())
        .collect();
    assert!(
        !asked_hub.is_empty() && asked_hub.iter().all(|path| path == "/"),
        "{asked_hub:?}"
    );
    assert_only_table_requests(&http.sent());

    // 4. No hub asked: each service's probe at the suite's ports, and each identifies its
    // emulator (CON-119, KC-177, KC-311, KC-312).
    let http = Transport::new(None);
    let ports = EmulatorPorts {
        hub: closed_hub,
        ui: closed_ui,
        firestore: services(EmulatorService::Firestore),
        authentication: services(EmulatorService::Authentication),
        realtime_database: services(EmulatorService::RealtimeDatabase),
        cloud_storage: services(EmulatorService::CloudStorage),
    };
    let discovery = run(&http, None, ports).await;
    assert!(discovery.probed);
    assert_eq!(found(&discovery), expected(&suite, None, FoundBy::Probe));
    assert_only_table_requests(&http.sent());
    // The probes put at the wrong services' ports identify nothing.
    let http = Transport::new(None);
    let swapped = EmulatorPorts {
        firestore: ports.realtime_database,
        authentication: ports.cloud_storage,
        realtime_database: ports.firestore,
        cloud_storage: ports.authentication,
        ..ports
    };
    let discovery = run(&http, None, swapped).await;
    assert!(discovery.emulators.is_empty(), "{discovery:?}");

    assert_eq!(held(&suite).await, before, "discovery changed the suite");
    suite.stop().unwrap();
}

/// The connection test of each emulator: reachable with the admin token alone, not running at a
/// closed port, something else at another emulator's port; a real token never leaves FireCraft;
/// and the suite holds nothing new afterwards.
#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn the_connection_test_reaches_each_emulator_with_the_admin_token_alone() {
    firecraft_testkit::covers!(C: "CON-002", "CON-032", "CON-128", "SEC-054", "QA-050");
    let suite = EmulatorSuite::start().unwrap();
    let before = held(&suite).await;
    let at = |service: EmulatorService| {
        EmulatorAddress::http(
            EmulatorHost::LOOPBACK_V4,
            suite.endpoint(service_of(service)).port(),
        )
    };
    let ports: Vec<(u16, EmulatorService)> = EmulatorService::ALL
        .iter()
        .map(|service| (suite.endpoint(service_of(*service)).port(), *service))
        .collect();

    let http = Transport::new(Some(ports.clone()));
    let emulators: Vec<(EmulatorService, EmulatorAddress)> = EmulatorService::ALL
        .iter()
        .map(|service| (*service, at(*service)))
        .collect();
    let results = test_emulators(&http, &emulators, &limit).await;
    for (service, result) in &results {
        assert_eq!(*result, EmulatorResult::Reachable, "{service:?}");
    }
    assert_only_table_requests(&http.sent());
    // Storage was also asked for its bucket listing (KC-312).
    assert!(http.sent().iter().any(|sent| sent.path == "/b"));

    let [closed] = closed_ports::<1>();
    let nothing = EmulatorAddress::http(EmulatorHost::LOOPBACK_V4, closed);
    assert_eq!(
        check_emulator(&http, EmulatorService::Firestore, &nothing, &limit).await,
        EmulatorResult::NotRunning
    );
    assert_eq!(
        check_emulator(
            &http,
            EmulatorService::Firestore,
            &at(EmulatorService::RealtimeDatabase),
            &limit
        )
        .await,
        EmulatorResult::SomethingElse
    );

    // A real token for an emulator is refused before anything is sent (CON-032): the
    // Authentication emulator never sees it, so it cannot write it to its log (KC-316).
    let token = format!(
        "ya29.made-up-{}",
        suite.project_id().trim_start_matches("demo-")
    );
    let refused = HttpRequest::new(
        firecraft_ports::DestinationClass::Emulator,
        Method::Get,
        Url::parse(&format!("{}/", suite.endpoint(Service::Auth).origin())).unwrap(),
    )
    .unwrap()
    .with_secret_header(
        "authorization",
        SecretBytes::new(format!("Bearer {token}").into_bytes()),
    )
    .unwrap();
    let plain = Transport::new(None);
    let error = plain.send(refused).await.err().unwrap();
    assert_eq!(error.code().as_str(), "clients.emulator_real_credential");
    assert!(!suite.output().contains(&token));

    assert_eq!(
        held(&suite).await,
        before,
        "the connection test changed the suite"
    );

    // What the two rules above guard against, shown by the test kit itself and never by
    // FireCraft:
    let client = NativeHttpClient::new(EgressPolicy::fixed()).unwrap();
    // KC-316: the Authentication emulator takes a bearer token of the form of a real one and
    // writes it whole to its log.
    let auth = suite.endpoint(Service::Auth).origin();
    let (status, _, text) = ask(
        &client,
        Method::Post,
        &format!(
            "{auth}/identitytoolkit.googleapis.com/v1/projects/{}/accounts:lookup",
            suite.project_id()
        ),
        &format!("Bearer {token}"),
        Some(&json!({ "localId": ["nobody"] })),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !suite.output().contains(&token) && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(
        suite.output().contains(&token),
        "the Authentication emulator did not log the token"
    );
    // KC-313: a read that names a bucket creates it, which is why no probe names one.
    let bucket = format!("made-up-{}", suite.project_id().trim_start_matches("demo-"));
    let storage = suite.endpoint(Service::Storage).origin();
    let _ = ask(
        &client,
        Method::Get,
        &format!("{storage}/b/{bucket}/o"),
        &format!("Bearer {ADMIN_TOKEN}"),
        None,
    )
    .await;
    let after = held(&suite).await;
    assert!(after.buckets.contains(&bucket), "{after:?}");
    assert!(!before.buckets.contains(&bucket));

    suite.stop().unwrap();
}

// ----- through the engine ----------------------------------------------------------------------

/// The desktop store's adapters on fakes, for the engine of the test below.
#[derive(Clone)]
struct Folder {
    kv: firecraft_ports::fakes::FakeKvStore,
    keys: firecraft_ports::fakes::FakeKeyProtector,
    lock: firecraft_ports::fakes::FakeInstanceLock,
}

impl firecraft_engine::StoreSource for Folder {
    fn lock(
        &self,
    ) -> BoxFuture<'_, Result<Option<Box<dyn firecraft_ports::InstanceGuard>>, Error>> {
        firecraft_ports::InstanceLock::try_acquire(&self.lock)
    }

    fn open_kv(
        &self,
    ) -> BoxFuture<'_, Result<std::sync::Arc<dyn firecraft_ports::KvStore>, Error>> {
        let kv: std::sync::Arc<dyn firecraft_ports::KvStore> = std::sync::Arc::new(self.kv.clone());
        Box::pin(async move { Ok(kv) })
    }

    fn key_protector(&self) -> Result<std::sync::Arc<dyn firecraft_ports::KeyProtector>, Error> {
        Ok(std::sync::Arc::new(self.keys.clone()))
    }
}

/// An engine as the desktop app makes it, with the CLI's temporary directory of `suite` as the
/// folder of locator files.
pub(super) fn desktop_engine(suite: &EmulatorSuite) -> firecraft_engine::Engine {
    let spawner = firecraft_platform_native::TokioSpawner::current().unwrap();
    engine_over(
        suite,
        std::sync::Arc::new(spawner),
        |adapter| std::sync::Arc::new(adapter),
        None,
    )
}

/// The same with the `spawner`, with what `client` makes of the desktop HTTP adapter, and with
/// what the engine calls when there is something new to see.
pub(super) fn engine_over(
    suite: &EmulatorSuite,
    spawner: std::sync::Arc<dyn firecraft_ports::Spawner>,
    client: impl FnOnce(NativeHttpClient) -> std::sync::Arc<dyn HttpClient>,
    notify: Option<std::sync::Arc<dyn firecraft_engine::Notify>>,
) -> firecraft_engine::Engine {
    use std::sync::Arc;

    use firecraft_engine::connections::emulators::EmulatorReach;
    use firecraft_engine::{About, BuildInfo, CredentialHome, Fencing, NetworkPorts, Ports};
    use firecraft_ports::fakes::{
        FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink, FakeRandom,
    };
    use firecraft_ports::{CapabilityReport, ConditionalHosts, Logger, PlatformKind};

    // The clock of the system, as in the app: the emulators give the times of their answers by it.
    let clock = Arc::new(firecraft_platform_native::SystemClock::new());
    let ports = Ports {
        spawner,
        clock: clock.clone(),
        logger: Logger::new(Arc::new(FakeLogSink::new()), clock.clone()),
    };
    let store = firecraft_engine::StorePorts {
        source: Arc::new(Folder {
            kv: FakeKvStore::new(),
            keys: FakeKeyProtector::with_device_key(7).deriving(),
            lock: FakeInstanceLock::new(),
        }),
        random: Arc::new(FakeRandom::with_seed(11)),
        clock,
        fencing: Fencing::Exclusive,
        credentials: CredentialHome::Vault,
    };
    let policy = EgressPolicy::with_conditional(ConditionalHosts::fillable());
    let network = NetworkPorts {
        http: client(NativeHttpClient::new(policy.clone()).unwrap()),
        signer: Arc::new(firecraft_platform_native::DesktopSigner::new()),
        policy,
        google: None,
        gcloud: None,
        emulators: EmulatorReach {
            platform: PlatformKind::Desktop,
            locators: Some(Arc::new(NativeHubLocators::in_directory(
                suite.temporary_directory().to_path_buf(),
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
    firecraft_engine::Engine::with_network(
        firecraft_engine::commands::registry(about).unwrap(),
        ports,
        Some(store),
        Some(network),
        notify,
    )
}

async fn command(engine: &firecraft_engine::Engine, id: &str, params: &Value) -> Value {
    engine
        .by(firecraft_engine::Caller::Interface)
        .invoke(id, params)
        .outcome()
        .await
        .unwrap()
}

/// The suite through the engine's commands, as the desktop app drives it: discovery at the
/// suite's hub port finds the four emulators of the suite's project and adds nothing; they are
/// added as a Local connection whose test reaches each; a connection to a closed port is saved as
/// not running; and none of it changes the suite.
#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn the_suite_is_found_added_and_tested_through_the_engine() {
    firecraft_testkit::covers!(C: "CON-002", "CON-030", "CON-120", "QA-050");
    let suite = EmulatorSuite::start().unwrap();
    let before = held(&suite).await;
    let project = suite.project_id().to_owned();
    let [closed_ui, closed] = closed_ports::<2>();
    let engine = desktop_engine(&suite);
    for (key, port) in [
        ("behavior.emulator_hub_port", suite.hub().port()),
        ("behavior.emulator_ui_port", closed_ui),
    ] {
        command(&engine, "settings.set", &json!({"key": key, "value": port})).await;
    }

    let found = command(&engine, "connections.discover_emulators", &json!({})).await;
    assert_eq!(found["ran"], true, "{found}");
    assert_eq!(found["probed"], false, "{found}");
    let mut ports: Vec<(String, u64)> = found["emulators"]
        .as_array()
        .unwrap()
        .iter()
        .map(|emulator| {
            assert_eq!(emulator["address"]["host"], "127.0.0.1", "{emulator}");
            (
                emulator["service"].as_str().unwrap().to_owned(),
                emulator["address"]["port"].as_u64().unwrap(),
            )
        })
        .collect();
    ports.sort();
    let port = |service: Service| suite.endpoint(service).port();
    let mut expected = vec![
        ("authentication".to_owned(), u64::from(port(Service::Auth))),
        (
            "cloud_storage".to_owned(),
            u64::from(port(Service::Storage)),
        ),
        ("firestore".to_owned(), u64::from(port(Service::Firestore))),
        (
            "realtime_database".to_owned(),
            u64::from(port(Service::Database)),
        ),
    ];
    expected.sort();
    assert_eq!(ports, expected);
    let listed = command(&engine, "connections.list", &json!({})).await;
    assert_eq!(listed["connections"], json!([]));

    let at = |service: Service| format!("127.0.0.1:{}", port(service));
    let added = command(
        &engine,
        "connections.add_emulator",
        &json!({
            "project_id": project,
            "environment": "production",
            "firestore": at(Service::Firestore),
            "authentication": at(Service::Auth),
            "realtime_database": at(Service::Database),
            "cloud_storage": at(Service::Storage),
        }),
    )
    .await;
    assert_eq!(added["connection"]["environment"], "local");
    for report in added["test"]["emulators"].as_array().unwrap() {
        assert_eq!(report["outcome"], "reachable", "{report}");
    }
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    let tested = command(&engine, "connections.test", &json!({"connection": id})).await;
    for report in tested["test"]["emulators"].as_array().unwrap() {
        assert_eq!(report["outcome"], "reachable", "{report}");
    }

    let stopped = command(
        &engine,
        "connections.add_emulator",
        &json!({"project_id": project, "firestore": format!("127.0.0.1:{closed}")}),
    )
    .await;
    assert_eq!(stopped["test"]["emulators"][0]["outcome"], "not_running");

    assert_eq!(held(&suite).await, before, "the engine changed the suite");
    suite.stop().unwrap();
}
