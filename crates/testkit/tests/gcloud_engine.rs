//! The engine's `gcloud` commands as contract tests (Verify C): the engine as the desktop app
//! makes it, with the desktop `Process` adapter running the stand-in program of this kit, copied
//! under a folder whose path holds a space, and the routed desktop HTTP adapter against the
//! loopback stand-ins of token information and the APIs. The real `gcloud` is never looked for or
//! started: the search is given a `PATH` that names only the folder the test made, and no sign-in
//! file of this machine is looked at.
//!
//! Nothing a test prints holds a token: the stand-ins keep only the length of a credential
//! header.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use firecraft_engine::connections::gcloud::GcloudPorts;
use firecraft_engine::{
    About, BuildInfo, CONFIRMATION_REQUIRED, Caller, CredentialHome, Engine, Fencing, NetworkPorts,
    Options, Ports, StorePorts, StoreSource,
};
use firecraft_model::{Error, UtcTime};
use firecraft_platform_native::process::host_system;
use firecraft_platform_native::{
    DesktopSigner, NativeHttpClient, NativeProcess, OsRandom, TokioSpawner,
};
use firecraft_ports::fakes::{
    FakeClock, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink, FakeRandom, block_on,
};
use firecraft_ports::kv::Table;
use firecraft_ports::routing::EgressRecord;
use firecraft_ports::system::process::SearchInputs;
use firecraft_ports::{
    BoxFuture, CapabilityReport, EgressPolicy, InstanceGuard, InstanceLock, KeyProtector, KvStore,
    Logger, PlatformKind, Random as _,
};
use firecraft_store::{Family, FamilySpec, M1_FAMILIES};
use firecraft_testkit::standins::apis::GoogleApis;
use firecraft_testkit::standins::gcloud::{Scenario, StandinGcloud};
use firecraft_testkit::standins::oauth::{OAuth, TokenInfoAnswer};
use firecraft_testkit::standins::{assert_only_allowed_hosts, assert_only_allowed_names};
use firecraft_testkit::{TempDir, covers};
use serde_json::{Value, json};

const NOW_MS: i64 = 1_798_200_000_000;
const USER: &str = "user@example.com";
const TOKEN: &[u8] = b"synthetic-gcloud-token\n";
const VERSION: &[u8] = br#"{"Google Cloud SDK": "500.0.0", "core": "2026.01.01"}"#;

// ----- the store, the stand-ins and the engine -------------------------------------------------

/// The desktop store's adapters, on fakes that outlive an engine.
#[derive(Clone)]
struct Folder {
    kv: FakeKvStore,
    keys: FakeKeyProtector,
    lock: FakeInstanceLock,
}

impl StoreSource for Folder {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        self.lock.try_acquire()
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        let kv: Arc<dyn KvStore> = Arc::new(self.kv.clone());
        Box::pin(async move { Ok(kv) })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        Ok(Arc::new(self.keys.clone()))
    }
}

impl Folder {
    fn new() -> Self {
        Self {
            kv: FakeKvStore::new(),
            keys: FakeKeyProtector::with_device_key(7).deriving(),
            lock: FakeInstanceLock::new(),
        }
    }

    fn stored(&self, family: &str) -> usize {
        let prefix = format!("{family}/");
        self.kv
            .entries(Table::new("records"))
            .iter()
            .filter(|(key, _)| key.starts_with(prefix.as_bytes()))
            .count()
    }

    /// Whether `secret` is in what the store holds, read in the clear: the store is opened a
    /// second time over the same records and keys, and every record of every family searched as
    /// the JSON it was sealed from. The sealed bytes would not show a token even if one were
    /// stored (SEC-010).
    fn holds(&self, secret: &[u8]) -> bool {
        self.plaintexts().iter().any(|plain| {
            plain
                .as_bytes()
                .windows(secret.len())
                .any(|part| part == secret)
        })
    }

    fn store(&self) -> firecraft_store::Store {
        let ports = firecraft_store::Ports {
            kv: Arc::new(self.kv.clone()),
            keys: Arc::new(self.keys.clone()),
            random: Arc::new(FakeRandom::with_seed(11)),
            clock: Arc::new(FakeClock::default()),
        };
        block_on(firecraft_store::Store::open(
            ports,
            &M1_FAMILIES,
            Fencing::Exclusive,
        ))
        .expect("the store's fakes answer at once")
        .unwrap()
    }

    /// The plaintext of every record, each read: nothing stored escapes the search.
    fn plaintexts(&self) -> Vec<String> {
        let store = self.store();
        let mut texts = Vec::new();
        for listing in [
            block_on(store.list::<AsJson<0>>()),
            block_on(store.list::<AsJson<1>>()),
            block_on(store.list::<AsJson<2>>()),
        ] {
            let listing = listing.unwrap().unwrap();
            assert!(listing.unreadable.is_empty(), "every record is read");
            texts.extend(
                listing
                    .records
                    .iter()
                    .map(|listed| listed.record.to_string()),
            );
        }
        let records = self
            .kv
            .entries(Table::new("records"))
            .iter()
            .filter(|(key, _)| !key.starts_with(firecraft_store::layout::META_FAMILY.as_bytes()))
            .count();
        assert_eq!(texts.len(), records, "every record of the table was read");
        texts
    }

    /// Writes `text` into a connection record, sealed as every record is: what a build that
    /// stored a token would leave, to show that the search finds it.
    fn plant(&self, text: &[u8]) {
        let mut store = self.store();
        block_on(store.put::<AsJson<1>>(
            firecraft_store::RecordKey::Natural(b"planted".to_vec()),
            json!({ "notes": String::from_utf8_lossy(text) }),
        ))
        .unwrap()
        .unwrap();
    }
}

/// A family of the store read as JSON, whatever its records are.
struct AsJson<const FAMILY: usize>;

impl<const FAMILY: usize> Family for AsJson<FAMILY> {
    const SPEC: FamilySpec = M1_FAMILIES[FAMILY];
    type Record = Value;
}

/// The stand-ins, and the routed adapter that reaches them.
struct Google {
    oauth: OAuth,
    apis: GoogleApis,
    http: Arc<NativeHttpClient>,
    record: EgressRecord,
}

fn google() -> Google {
    let oauth = OAuth::start().unwrap();
    let apis = GoogleApis::start().unwrap();
    let routes = oauth
        .routing()
        .unwrap()
        .merged(&apis.routing().unwrap())
        .unwrap();
    let (http, record) = NativeHttpClient::routed(EgressPolicy::fixed(), routes).unwrap();
    Google {
        oauth,
        apis,
        http: Arc::new(http),
        record,
    }
}

/// The stand-in `gcloud` in a tree of the test's own, under the build's own temporary folder:
/// the system's shared one is writable by everyone on Linux, which SEC-126 refuses.
struct Installed {
    _directory: TempDir,
    folder: PathBuf,
    standin: StandinGcloud,
    /// The salt under which the stand-in records a digest of each variable's value (SEC-120).
    salt: Vec<u8>,
}

impl Installed {
    fn program(&self) -> String {
        self.standin.program().to_str().unwrap().to_owned()
    }

    /// Whether every start received exactly the names of this test's own environment, beyond
    /// what the command interpreter of Windows sets for itself, each with this test's value,
    /// compared by its salted digest (SEC-120).
    fn environment_unchanged(&self) -> bool {
        let environment: Vec<_> = std::env::vars_os().collect();
        let mine: Vec<String> = environment
            .iter()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        let starts = self.standin.starts().unwrap();
        !starts.is_empty()
            && starts.iter().all(|start| {
                let (added, missing) = start.variables_against(&mine);
                added.is_empty()
                    && missing.is_empty()
                    && start.values_against(&self.salt, &environment).is_empty()
            })
    }

    fn starts(&self) -> Vec<Vec<String>> {
        self.standin
            .starts()
            .unwrap()
            .into_iter()
            .map(|start| start.args)
            .collect()
    }

    /// Plays the version check, then `print` for every other start.
    fn play(&self, print: &Scenario) {
        self.standin
            .play_version(&Scenario::prints(VERSION, 0))
            .unwrap();
        self.standin.play(print).unwrap();
    }
}

fn install(name: &str) -> Installed {
    let directory = TempDir::new_in(Path::new(env!("CARGO_TARGET_TMPDIR")), name).unwrap();
    let folder = directory.path().join("Cloud SDK").join("bin");
    std::fs::create_dir_all(&folder).unwrap();
    let standin =
        StandinGcloud::install(&folder, Path::new(env!("CARGO_BIN_EXE_standin-gcloud"))).unwrap();
    // A salt from the system's secure generator, new for each test.
    let mut salt = vec![0; 32];
    OsRandom.fill(&mut salt).unwrap();
    standin.salt(&salt).unwrap();
    Installed {
        _directory: directory,
        folder,
        standin,
        salt,
    }
}

/// An engine as the desktop composition root makes it, on `folder` and `google`, whose `Process`
/// adapter searches only `installed`'s folder and finds no sign-in file.
fn engine(folder: &Folder, google: &Google, installed: &Installed, clock: &FakeClock) -> Engine {
    let clock = Arc::new(clock.clone());
    let ports = Ports {
        spawner: Arc::new(TokioSpawner::current().unwrap()),
        clock: clock.clone(),
        logger: Logger::new(Arc::new(FakeLogSink::new()), clock.clone()),
    };
    let store = StorePorts {
        source: Arc::new(folder.clone()),
        random: Arc::new(FakeRandom::with_seed(13)),
        clock,
        fencing: Fencing::Exclusive,
        credentials: CredentialHome::Vault,
    };
    let process = NativeProcess::with_inputs(SearchInputs {
        system: host_system(),
        path: Some(installed.folder.to_str().unwrap().to_owned()),
        home: None,
    });
    let network = NetworkPorts {
        http: google.http.clone(),
        signer: Arc::new(DesktopSigner::new()),
        policy: EgressPolicy::fixed(),
        google: None,
        gcloud: Some(GcloudPorts {
            process: Arc::new(process),
            system: host_system(),
        }),
        emulators: firecraft_engine::connections::emulators::EmulatorReach::without_locators(
            firecraft_ports::PlatformKind::Desktop,
        ),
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
    Engine::with_network(
        firecraft_engine::commands::registry(about).unwrap(),
        ports,
        Some(store),
        Some(network),
        None,
    )
}

fn clock() -> FakeClock {
    FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS))
}

async fn run(engine: &Engine, id: &str, params: Value) -> Result<Value, Error> {
    run_confirmed(engine, id, params, None).await
}

async fn run_confirmed(
    engine: &Engine,
    id: &str,
    params: Value,
    confirm: Option<&str>,
) -> Result<Value, Error> {
    let options = Options {
        confirm: confirm.map(str::to_owned),
    };
    engine
        .by(Caller::Interface)
        .invoke_with(id, &params, options)
        .outcome()
        .await
}

/// What a `gcloud` token reaches: the Realtime Database listing works and its data is unknown,
/// since the token's scopes are not known (CON-029).
const REACHED: [&str; 4] = [
    "reachable",
    "reachable",
    "reachable",
    "listing_works_data_unknown",
];

fn reachable(test: &Value) -> Vec<String> {
    test["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|service| service["outcome"].as_str().unwrap().to_owned())
        .collect()
}

/// Every request went to a host on the allow list with header names the rows allow (SEC-024,
/// QA-046).
fn check_egress(google: &Google) {
    let entries = google.record.entries();
    assert_only_allowed_hosts(&EgressPolicy::fixed(), &entries);
    assert_only_allowed_names(&entries);
    for entry in &entries {
        assert!(entry.host.ends_with(".googleapis.com"), "{}", entry.host);
    }
}

/// Adds a connection to `demo-project` through every step, as the interface does, and gives its
/// id.
async fn add(engine: &Engine, installed: &Installed) -> String {
    let decision = run(engine, "connections.add_gcloud", json!({}))
        .await
        .unwrap()["decision"]
        .clone();
    assert_eq!(decision["location"]["shown"], installed.program());
    let shown = run_confirmed(
        engine,
        "connections.confirm_gcloud_location",
        json!({ "decision": decision["id"] }),
        Some(&installed.program()),
    )
    .await
    .unwrap();
    assert_eq!(shown["outcome"], "account_shown", "{shown}");
    let added = run(
        engine,
        "connections.answer_gcloud",
        json!({
            "decision": decision["id"],
            "answer": "keep",
            "project_id": "demo-project",
            "environment": "development",
        }),
    )
    .await
    .unwrap();
    added["added"]["connection"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

// ----- the cases -------------------------------------------------------------------------------

/// Detection finds the stand-in by its path and starts nothing (CON-126, CON-125).
#[tokio::test]
async fn detection_finds_the_standin_and_starts_nothing() {
    covers!(C: "CON-126", "CON-125", "CON-020");
    let installed = install("gcloud-engine-detect");
    let google = google();
    let engine = engine(&Folder::new(), &google, &installed, &clock());
    let found = run(&engine, "connections.detect_gcloud", json!({}))
        .await
        .unwrap();
    assert_eq!(found["found"]["shown"], installed.program());
    assert_eq!(found["application_default_credentials"], false);
    assert!(found["credentials_file"].is_null());
    assert!(installed.starts().is_empty(), "nothing started");
    assert!(google.record.entries().is_empty(), "nothing sent");
}

/// Spec 005 section 11, scenario 2: the location is confirmed by its full path, the version
/// checked, a token printed and its account shown; the account's projects are listed; the user
/// keeps one with a tag, it is tested and saved. Every start had the fixed arguments only
/// (CON-020, CON-021, CON-024, SEC-118, SEC-120, SEC-124, SEC-010, CON-002, CON-003).
#[tokio::test]
async fn a_gcloud_connection_is_added_after_both_confirmations() {
    covers!(C: "CON-021", "CON-024", "SEC-118", "SEC-120", "SEC-124", "CON-002", "CON-020", "SEC-010");
    let installed = install("gcloud-engine-add");
    installed.play(&Scenario::prints(TOKEN, 0));
    let google = google();
    let folder = Folder::new();
    let engine = engine(&folder, &google, &installed, &clock());

    let decision = run(&engine, "connections.add_gcloud", json!({}))
        .await
        .unwrap()["decision"]
        .clone();
    let params = json!({ "decision": decision["id"] });
    let refused = run_confirmed(
        &engine,
        "connections.confirm_gcloud_location",
        params.clone(),
        Some("gcloud"),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert!(installed.starts().is_empty(), "nothing runs before it");

    let shown = run_confirmed(
        &engine,
        "connections.confirm_gcloud_location",
        params,
        Some(&installed.program()),
    )
    .await
    .unwrap();
    assert_eq!(shown["outcome"], "account_shown");
    assert_eq!(shown["decision"]["account"]["address"]["shown"], USER);
    let starts = installed.starts();
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[0], ["version", "--format=json"]);
    assert_eq!(
        starts[1],
        ["auth", "application-default", "print-access-token"]
    );
    let token_info: Vec<_> = google
        .oauth
        .received()
        .into_iter()
        .filter(|r| r.path() == "/tokeninfo")
        .collect();
    assert_eq!(token_info.len(), 1, "one token-information call");
    assert_eq!(token_info[0].method, "POST");
    assert_eq!(token_info[0].body_len, 0, "the token in the header only");

    let listed = run(
        &engine,
        "projects.list",
        json!({ "decision": decision["id"] }),
    )
    .await
    .unwrap();
    assert_eq!(listed["projects"][0]["project_id"]["shown"], "demo-project");
    assert!(
        google
            .apis
            .received()
            .iter()
            .all(|r| r.header("x-goog-user-project").is_none()),
        "the listing names no quota project"
    );

    let added = run(
        &engine,
        "connections.answer_gcloud",
        json!({
            "decision": decision["id"],
            "answer": "keep",
            "project_id": "demo-project",
            "environment": "development",
        }),
    )
    .await
    .unwrap();
    let connection = &added["added"]["connection"];
    assert_eq!(connection["method"], "gcloud");
    assert_eq!(connection["principal"]["shown"], USER);
    assert_eq!(reachable(&added["added"]["test"]), REACHED);
    assert_eq!(folder.stored("connections"), 1);
    assert_eq!(folder.stored("credentials"), 1);
    assert!(!folder.holds(&TOKEN[..TOKEN.len() - 1]), "no token stored");
    // Every start, through the engine, had FireCraft's environment unchanged (SEC-120).
    assert!(installed.environment_unchanged(), "variables changed");
    // The search can fail: a token written into a sealed record is found there.
    folder.plant(&TOKEN[..TOKEN.len() - 1]);
    assert!(folder.holds(&TOKEN[..TOKEN.len() - 1]));
    // The probes of a user's token name the project to bill (CON-023).
    assert!(
        google
            .apis
            .received()
            .iter()
            .any(|r| r.header("x-goog-user-project") == Some("demo-project"))
    );
    check_egress(&google);
}

/// A token past its life is renewed by running the remembered location again, without the
/// version check (CON-050, CON-051, CON-125).
#[tokio::test]
async fn a_renewal_is_a_second_run() {
    covers!(C: "CON-050", "CON-051");
    let installed = install("gcloud-engine-renew");
    installed.play(&Scenario::prints(TOKEN, 0));
    let google = google();
    let clock = clock();
    let engine = engine(&Folder::new(), &google, &installed, &clock);
    let id = add(&engine, &installed).await;
    let before = installed.starts().len();
    clock.advance(Duration::from_secs(2 * 3600));
    let tested = run(&engine, "connections.test", json!({ "connection": id }))
        .await
        .unwrap();
    assert_eq!(reachable(&tested["test"]), REACHED);
    let starts = installed.starts();
    assert_eq!(starts.len(), before + 1, "one run for the whole test");
    assert_eq!(
        starts[before],
        ["auth", "application-default", "print-access-token"]
    );
}

/// A program replaced since it was confirmed is not started: the connection needs attention
/// until the location is confirmed again (SEC-126, CON-125).
#[tokio::test]
async fn a_program_replaced_between_runs_is_not_started() {
    covers!(C: "SEC-126", "CON-125");
    let installed = install("gcloud-engine-replaced");
    installed.play(&Scenario::prints(TOKEN, 0));
    let google = google();
    let clock = clock();
    let engine = engine(&Folder::new(), &google, &installed, &clock);
    let id = add(&engine, &installed).await;
    // Another program at the same path: its size and time differ.
    let mut bytes = std::fs::read(installed.standin.program()).unwrap();
    bytes.extend_from_slice(if cfg!(windows) { b"\r\n" } else { b"\0" });
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(installed.standin.program(), bytes).unwrap();
    let before = installed.starts().len();
    clock.advance(Duration::from_secs(2 * 3600));
    let tested = run(&engine, "connections.test", json!({ "connection": id }))
        .await
        .unwrap();
    assert_eq!(
        tested["connection"]["state"]["code"], "auth.gcloud.location_changed",
        "{tested}"
    );
    assert_eq!(installed.starts().len(), before, "not started");
}

/// A token of another account than the principal is not used, and both are named (CON-021,
/// CON-101).
#[tokio::test]
async fn a_token_of_another_account_is_not_used() {
    covers!(C: "CON-021", "CON-101");
    let installed = install("gcloud-engine-other");
    installed.play(&Scenario::prints(TOKEN, 0));
    let google = google();
    let clock = clock();
    let engine = engine(&Folder::new(), &google, &installed, &clock);
    let id = add(&engine, &installed).await;
    google
        .oauth
        .answer_token_info_with(TokenInfoAnswer::Account {
            email: String::from("another@example.com"),
            expires_in: 3599,
        });
    let probes_before = google.apis.received().len();
    clock.advance(Duration::from_secs(2 * 3600));
    let tested = run(&engine, "connections.test", json!({ "connection": id }))
        .await
        .unwrap();
    let connection = &tested["connection"];
    assert_eq!(connection["state"]["code"], "auth.gcloud.account_mismatch");
    assert_eq!(connection["gcloud"]["mismatch"]["principal"]["shown"], USER);
    assert_eq!(
        connection["gcloud"]["mismatch"]["account"]["shown"],
        "another@example.com"
    );
    assert!(
        google.apis.received()[probes_before..]
            .iter()
            .all(|r| r.header("authorization").is_none()),
        "the token reached no API"
    );
}

/// A `gcloud` that prints nothing gives the command for the user to run, and shows nothing it
/// wrote (CON-022, SEC-121).
#[tokio::test]
async fn a_gcloud_that_prints_nothing_names_the_command() {
    covers!(C: "CON-022", "SEC-121");
    let installed = install("gcloud-engine-nothing");
    installed.play(&Scenario {
        stderr: b"synthetic message of the program\n".to_vec(),
        ..Scenario::prints(b"", 0)
    });
    let google = google();
    let folder = Folder::new();
    let engine = engine(&folder, &google, &installed, &clock());
    let error = run_confirmed(
        &engine,
        "connections.confirm_gcloud_location",
        json!({}),
        Some(&installed.program()),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code().as_str(), "auth.gcloud.no_token");
    assert_eq!(
        error.fact("command").and_then(|value| value.as_text()),
        Some("gcloud auth application-default print-access-token")
    );
    assert!(!format!("{error:?}").contains("synthetic message"));
    assert_eq!(folder.stored("credentials"), 0);
    assert!(google.record.entries().is_empty(), "no token, no call");
}

/// Asks the stand-in's grandchild to exit when the test ends, whatever its outcome.
struct GrandchildGuard<'a>(&'a StandinGcloud);

impl Drop for GrandchildGuard<'_> {
    fn drop(&mut self) {
        let gone = self.0.stop_grandchild(Duration::from_secs(20));
        if !matches!(gone, Ok(true)) && !std::thread::panicking() {
            panic!("the stand-in's grandchild did not exit when asked: {gone:?}");
        }
    }
}

/// Cancelling an adding while `gcloud` runs ends every process it started and saves nothing
/// (ARC-037, SEC-119).
#[tokio::test]
async fn a_cancelled_adding_ends_the_program_and_saves_nothing() {
    covers!(C: "ARC-037", "SEC-119");
    let installed = install("gcloud-engine-cancel");
    let _guard = GrandchildGuard(&installed.standin);
    installed.play(&Scenario {
        sleep: Duration::from_secs(60),
        grandchild: true,
        ..Scenario::default()
    });
    let google = google();
    let folder = Folder::new();
    let engine = engine(&folder, &google, &installed, &clock());
    let options = Options::default().confirmed(installed.program());
    let mut invocation = engine.by(Caller::Interface).invoke_with(
        "connections.confirm_gcloud_location",
        &json!({}),
        options,
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    while !installed.standin.grandchild_started().unwrap() {
        assert!(Instant::now() < deadline, "the grandchild never ran");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    invocation.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(30), invocation.outcome())
        .await
        .expect("the cancelled invocation ends");
    assert!(outcome.is_err());
    assert!(
        installed
            .standin
            .grandchild_gone_within(Duration::from_secs(5))
            .unwrap(),
        "the program's child outlived the cancellation"
    );
    assert_eq!(folder.stored("credentials"), 0);
    assert_eq!(folder.stored("connections"), 0);
}
