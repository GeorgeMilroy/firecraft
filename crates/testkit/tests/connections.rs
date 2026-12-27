//! The engine's connection commands as contract tests (Verify C): the engine as the apps make
//! it, with the desktop signer and the routed desktop HTTP adapter, against the stand-ins of the
//! token endpoint and the APIs. The store is the real store on the in-memory key-value fake, so
//! that a restart is a second engine on the same records. Every request goes to loopback, and
//! the egress record shows which host got which header names.
//!
//! Nothing a test prints holds a token or a key: the stand-ins keep only the length of a
//! credential header, and the record keeps only names.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

use std::sync::Arc;

use base64::Engine as _;
use firecraft_engine::commands::connections::{AddServiceAccount, AddServiceAccountParams};
use firecraft_engine::{
    About, BuildInfo, CONFIRMATION_REQUIRED, Caller, CredentialHome, Engine, Fencing, NetworkPorts,
    Options, Ports, SecretText, StorePorts, StoreSource,
};
use firecraft_model::{Error, UtcTime};
use firecraft_platform_native::{DesktopSigner, NativeHttpClient, TokioSpawner};
use firecraft_ports::fakes::{
    FakeClock, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink, FakeRandom,
};
use firecraft_ports::kv::Table;
use firecraft_ports::routing::{EgressEntry, EgressRecord};
use firecraft_ports::{
    BoxFuture, CapabilityReport, EgressPolicy, InstanceGuard, InstanceLock, KeyProtector, KvStore,
    Logger, PlatformKind,
};
use firecraft_store::{Family, FamilySpec, M1_FAMILIES};
use firecraft_testkit::covers;
use firecraft_testkit::standins::apis::{GoogleApis, Probe, ProbeAnswer};
use firecraft_testkit::standins::oauth::OAuth;
use firecraft_testkit::standins::{assert_only_allowed_hosts, assert_only_allowed_names};
use rcgen::{KeyPair, PKCS_RSA_SHA256};
use serde_json::{Value, json};

const ACCOUNT: &str = "deploy@demo-project.iam.gserviceaccount.com";
const TOKEN_HOST: &str = "oauth2.googleapis.com";
const NOW_MS: i64 = 1_798_200_000_000;
const PASTED: &str = "synthetic-pasted-token";

/// The PKCS #8 PEM form of `der`.
fn pem(der: &[u8]) -> String {
    let body = base64::engine::general_purpose::STANDARD.encode(der);
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    // The armour is put together here so that the file holds no key-shaped line.
    let dashes = "-".repeat(5);
    let label = "PRIVATE KEY";
    format!(
        "{dashes}BEGIN {label}{dashes}\n{}\n{dashes}END {label}{dashes}\n",
        lines.join("\n")
    )
}

/// A key file of `key`, a key made for this test.
fn key_file(key: &KeyPair) -> String {
    let mut file = json!({
        "project_id": "demo-project",
        "private_key_id": "0123456789abcdef",
        "private_key": pem(&key.serialize_der()),
        "client_email": ACCOUNT,
        "client_id": "100000000000000000001",
        "auth_uri": "https://accounts.google.com/o/oauth2/auth",
        "token_uri": "https://oauth2.googleapis.com/token",
        "universe_domain": "googleapis.com",
    });
    // Set apart from the literal so that the file holds no key-file-shaped line.
    file["type"] = Value::from("service_account");
    file.to_string()
}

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

    /// How many records of `family` are stored.
    fn stored(&self, family: &str) -> usize {
        let prefix = format!("{family}/");
        self.kv
            .entries(Table::new("records"))
            .iter()
            .filter(|(key, _)| key.starts_with(prefix.as_bytes()))
            .count()
    }

    /// Whether any stored byte run is `secret`: a copy in clear anywhere in the records. A
    /// sealed record's bytes would not show `secret` even if it held it, which
    /// [`Folder::opened_holds`] looks at.
    fn holds(&self, secret: &[u8]) -> bool {
        self.kv
            .entries(Table::new("records"))
            .iter()
            .any(|(_, value)| value.windows(secret.len()).any(|part| part == secret))
    }

    /// Whether `text` is in the plaintext of any record: the store is opened again over the same
    /// records and keys, and every record of every family is read, through the store, as the
    /// JSON it was sealed from (CON-027, SEC-010).
    async fn opened_holds(&self, text: &str) -> bool {
        let ports = firecraft_store::Ports {
            kv: Arc::new(self.kv.clone()),
            keys: Arc::new(self.keys.clone()),
            random: Arc::new(FakeRandom::with_seed(11)),
            clock: Arc::new(FakeClock::default()),
        };
        let store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        let mut texts = Vec::new();
        for listing in [
            store.list::<AsJson<0>>().await.unwrap(),
            store.list::<AsJson<1>>().await.unwrap(),
            store.list::<AsJson<2>>().await.unwrap(),
        ] {
            assert!(listing.unreadable.is_empty(), "every record is read");
            texts.extend(
                listing
                    .records
                    .iter()
                    .map(|listed| listed.record.to_string()),
            );
        }
        // Every record of the table, the store's own `_meta` records apart, was read.
        let records = self
            .kv
            .entries(Table::new("records"))
            .iter()
            .filter(|(key, _)| !key.starts_with(firecraft_store::layout::META_FAMILY.as_bytes()))
            .count();
        assert_eq!(texts.len(), records);
        texts.iter().any(|plain| plain.contains(text))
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

/// An engine as the desktop composition root makes it, on `folder` and `google`.
fn engine(folder: &Folder, google: &Google) -> Engine {
    let clock = Arc::new(FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS)));
    let ports = Ports {
        spawner: Arc::new(TokioSpawner::current().unwrap()),
        clock: clock.clone(),
        logger: Logger::new(Arc::new(FakeLogSink::new()), clock.clone()),
    };
    let store = StorePorts {
        source: Arc::new(folder.clone()),
        random: Arc::new(FakeRandom::with_seed(11)),
        clock,
        fencing: Fencing::Exclusive,
        credentials: CredentialHome::Vault,
    };
    let network = NetworkPorts {
        http: google.http.clone(),
        signer: Arc::new(DesktopSigner::new()),
        policy: EgressPolicy::fixed(),
        google: None,
        gcloud: None,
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

async fn run(engine: &Engine, id: &str, params: Value) -> Result<Value, Error> {
    run_confirmed(engine, id, params, None).await
}

/// Runs the test command that writes, as the command line does: the interface has to say what it
/// prepared a change for.
async fn writes(engine: &Engine, params: Value) -> Result<Value, Error> {
    let engine = engine.by(Caller::Cli);
    let mut running = engine.invoke("testkit.probes.write", &params);
    running.outcome().await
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

async fn list(engine: &Engine) -> Vec<Value> {
    run(engine, "connections.list", json!({})).await.unwrap()["connections"]
        .as_array()
        .unwrap()
        .clone()
}

/// What the rows allow: every host and name on its list, and no `authorization` header to the
/// token endpoint (SEC-024, SEC-054, QA-046).
fn check_egress(entries: &[EgressEntry]) {
    assert_only_allowed_hosts(&EgressPolicy::fixed(), entries);
    assert_only_allowed_names(entries);
    for entry in entries {
        assert!(entry.host.ends_with(".googleapis.com"), "{}", entry.host);
        let authorized = entry.headers.iter().any(|name| name == "authorization");
        assert!(!(authorized && entry.host == TOKEN_HOST));
    }
}

fn reachable(test: &Value) -> Vec<String> {
    test["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|service| service["outcome"].as_str().unwrap().to_owned())
        .collect()
}

/// Spec 005 section 11, scenarios 1 and 3: a key is imported (by the typed call, as the
/// interface sends it), the connection tested and kept; listed; after a restart on the same
/// store it obtains a token again with a new assertion; its key is replaced, and the old one is
/// gone from the store; removed after its name is typed, it leaves no key behind.
#[tokio::test]
async fn a_service_account_connection_from_its_key_to_its_removal() {
    covers!(C: "CON-002", "CON-010", "CON-011", "CON-012", "CON-054", "SEC-001", "QA-046");
    let google = google();
    let key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    google.oauth.verify_with(key.public_key_raw());
    let folder = Folder::new();
    let first = engine(&folder, &google);
    let added = first
        .by(Caller::Interface)
        .call::<AddServiceAccount>(AddServiceAccountParams {
            key: SecretText::new(key_file(&key)),
            project_id: None,
            name: Some(String::from("Demo development")),
            environment: Some(firecraft_engine::connections::view::Tag::Development),
            read_only: false,
            pasted: false,
        })
        .outcome()
        .await
        .unwrap();
    let connection = added.connection.unwrap();
    assert_eq!(
        connection.state,
        firecraft_engine::connections::view::ConnectionState::Ready
    );
    let test = serde_json::to_value(added.test).unwrap();
    assert_eq!(reachable(&test), ["reachable"; 4]);
    let id = connection.id.clone();
    // Each assertion was signed with the key and verified by the stand-in.
    let assertions = google.oauth.assertions();
    assert!(!assertions.is_empty());
    assert!(assertions.iter().all(|a| a.claim("iss") == Some(ACCOUNT)));
    assert_eq!(folder.stored("credentials"), 1);
    let der = key.serialize_der();
    assert!(
        !folder.holds(&der[der.len() / 2..der.len() / 2 + 32]),
        "sealed"
    );
    assert_eq!(list(&first).await.len(), 1);
    drop(first);

    // The next run finds it, and its first request obtains a token again.
    let second = engine(&folder, &google);
    let listed = list(&second).await;
    assert_eq!(listed[0]["id"], id.as_str());
    assert_eq!(listed[0]["state"], json!({"state": "ready"}));
    let before = google.oauth.assertions().len();
    let tested = run(&second, "connections.test", json!({ "connection": id }))
        .await
        .unwrap();
    assert_eq!(reachable(&tested["test"]), ["reachable"; 4]);
    assert!(google.oauth.assertions().len() > before, "a new token");

    // Another key of the same account: no confirmation; the old key is deleted with the write.
    let new_key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    google.oauth.verify_with(new_key.public_key_raw());
    run(
        &second,
        "connections.set_credential",
        json!({ "connection": id, "key": key_file(&new_key) }),
    )
    .await
    .unwrap();
    assert_eq!(folder.stored("credentials"), 1);
    let tested = run(&second, "connections.test", json!({ "connection": id }))
        .await
        .unwrap();
    assert_eq!(reachable(&tested["test"]), ["reachable"; 4]);

    // Removed only with its name typed; the key goes with it.
    let refused = run(&second, "connections.remove", json!({ "connection": id }))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    let removed = run_confirmed(
        &second,
        "connections.remove",
        json!({ "connection": id }),
        Some("Demo development"),
    )
    .await
    .unwrap();
    assert_eq!(removed["credential_destroyed"], true);
    assert_eq!(folder.stored("credentials"), 0);
    assert_eq!(folder.stored("connections"), 0);
    assert!(list(&second).await.is_empty());
    check_egress(&google.record.entries());
    for request in google.apis.received() {
        assert!(
            request
                .header("authorization")
                .unwrap()
                .starts_with("Bearer <")
        );
    }
}

/// Spec 005 section 11, scenario 4: a pasted token is used as it is, never sent to the token
/// endpoint and never written; after a restart the connection asks for it again (CON-026 to
/// CON-028).
#[tokio::test]
async fn a_pasted_token_connection_across_a_restart() {
    covers!(C: "CON-027", "CON-029");
    let google = google();
    let folder = Folder::new();
    let first = engine(&folder, &google);
    let added = run(
        &first,
        "connections.add_access_token",
        json!({ "token": PASTED, "project_id": "demo-project", "environment": "staging" }),
    )
    .await
    .unwrap();
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    assert_eq!(reachable(&added["test"])[0], "reachable");
    assert!(google.oauth.received().is_empty(), "no token endpoint");
    // No clear copy of the token in any stored byte, and no credential record.
    assert!(!folder.holds(PASTED.as_bytes()));
    assert_eq!(folder.stored("credentials"), 0);
    drop(first);
    // Nor in the plaintext of any record, sealed ones included.
    assert!(!folder.opened_holds(PASTED).await);

    let second = engine(&folder, &google);
    assert_eq!(
        list(&second).await[0]["state"],
        json!({"state": "credential_needed", "reason": "paste_token"})
    );
    let refused = run(&second, "connections.test", json!({ "connection": id })).await;
    assert_eq!(
        refused.unwrap_err().code().as_str(),
        "connections.not_ready"
    );
    run(
        &second,
        "connections.set_credential",
        json!({ "connection": id, "token": PASTED }),
    )
    .await
    .unwrap();
    let tested = run(&second, "connections.test", json!({ "connection": id }))
        .await
        .unwrap();
    assert_eq!(reachable(&tested["test"])[0], "reachable");
    assert!(!folder.holds(PASTED.as_bytes()));
    drop(second);
    assert!(!folder.opened_holds(PASTED).await);
    check_egress(&google.record.entries());
}

/// A read-only connection is refused a write by the safety gate before anything is sent, and a
/// writable one is not (SEC-050, ARC-033, QA-057).
#[tokio::test]
async fn a_read_only_connection_is_refused_by_the_gate() {
    covers!(C: "QA-057");
    let google = google();
    let folder = Folder::new();
    let engine = engine(&folder, &google);
    let read_only = run(
        &engine,
        "connections.add_access_token",
        json!({
            "token": PASTED, "project_id": "demo-project", "environment": "production",
            "read_only": true,
        }),
    )
    .await
    .unwrap();
    let writable = run(
        &engine,
        "connections.add_access_token",
        json!({
            "token": PASTED, "project_id": "demo-project", "environment": "development",
        }),
    )
    .await
    .unwrap();
    let sent = google.record.entries().len();
    let refused = writes(
        &engine,
        json!({ "connection": read_only["connection"]["id"] }),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code(), firecraft_engine::safety::READ_ONLY);
    let ran = writes(
        &engine,
        json!({ "connection": writable["connection"]["id"] }),
    )
    .await
    .unwrap();
    assert_eq!(ran, json!({"runs": 1}));
    let unknown = writes(
        &engine,
        json!({ "connection": "33333333-0000-4000-8000-000000000009" }),
    )
    .await
    .unwrap_err();
    assert_eq!(unknown.code(), firecraft_engine::safety::UNKNOWN_CONNECTION);
    assert_eq!(google.record.entries().len(), sent, "nothing sent");
}

/// A typed project that every service answers "not found" for is tested and not saved; the
/// report says Google does not know it (CON-102).
#[tokio::test]
async fn a_project_google_does_not_know_is_not_saved() {
    covers!(C: "CON-102");
    let google = google();
    for probe in Probe::ALL {
        google.apis.answer(probe, ProbeAnswer::NotFound);
    }
    let folder = Folder::new();
    let engine = engine(&folder, &google);
    let added = run(
        &engine,
        "connections.add_access_token",
        json!({ "token": PASTED, "project_id": "demo-unknown", "environment": "staging" }),
    )
    .await
    .unwrap();
    assert_eq!(added["not_saved"], "project_unknown");
    assert_eq!(added["test"]["project_unknown"], true);
    assert!(added["connection"].is_null());
    assert!(list(&engine).await.is_empty());
    assert_eq!(folder.stored("connections"), 0);
    check_egress(&google.record.entries());
}

/// Adds a connection with a key made for the test, `read_only` as given, through the typed
/// call the interface makes; gives its ID.
async fn add_key(engine: &Engine, key: &KeyPair, name: &str, read_only: bool) -> String {
    let added = engine
        .by(Caller::Interface)
        .call::<AddServiceAccount>(AddServiceAccountParams {
            key: SecretText::new(key_file(key)),
            project_id: None,
            name: Some(name.to_owned()),
            environment: Some(firecraft_engine::connections::view::Tag::Development),
            read_only,
            pasted: false,
        })
        .outcome()
        .await
        .unwrap();
    added.connection.unwrap().id
}

/// The scopes of every assertion the token endpoint received, each as one set.
fn asserted_scopes(google: &Google) -> Vec<std::collections::BTreeSet<String>> {
    google
        .oauth
        .assertions()
        .iter()
        .map(|assertion| {
            assertion
                .claim("scope")
                .unwrap_or_default()
                .split(' ')
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

/// A read-only connection asks the real token endpoint's stand-in, with a signed assertion, for
/// the read-only scopes of the table wherever one exists, and never for a scope that writes
/// where a read-only one is offered (SEC-008, CON-013).
#[tokio::test]
async fn a_read_only_connection_asks_for_read_only_scopes() {
    covers!(C: "SEC-008", "CON-013");
    use firecraft_auth::SCOPE_TABLE;
    let google = google();
    let key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    google.oauth.verify_with(key.public_key_raw());
    let folder = Folder::new();
    let engine = engine(&folder, &google);
    let id = add_key(&engine, &key, "Read only", true).await;
    run(&engine, "connections.test", json!({ "connection": id }))
        .await
        .unwrap();
    run(&engine, "projects.list", json!({ "connection": id }))
        .await
        .unwrap();
    let allowed: std::collections::BTreeSet<&str> = SCOPE_TABLE
        .iter()
        .flat_map(|row| row.read_only.scopes().iter().copied())
        .collect();
    // A scope that writes, for a row whose read-only scopes let the token read only.
    let writing: std::collections::BTreeSet<&str> = SCOPE_TABLE
        .iter()
        .filter(|row| row.read_only_by_scope)
        .flat_map(|row| row.read_write.scopes().iter().copied())
        .filter(|scope| !allowed.contains(scope))
        .collect();
    assert!(!writing.is_empty(), "the table offers read-only scopes");
    let read_only = asserted_scopes(&google);
    assert!(!read_only.is_empty());
    for scopes in &read_only {
        for scope in scopes {
            assert!(
                allowed.contains(scope.as_str()),
                "{scope} on a read-only connection"
            );
            assert!(!writing.contains(scope.as_str()), "{scope} writes");
        }
    }
    let asked: std::collections::BTreeSet<&str> =
        read_only.iter().flatten().map(String::as_str).collect();
    assert!(
        SCOPE_TABLE
            .iter()
            .filter(|row| row.read_only_by_scope)
            .any(|row| row
                .read_only
                .scopes()
                .iter()
                .all(|scope| asked.contains(scope))),
        "{asked:?}"
    );
}

/// Each command does no more than the effect it declares, against the stand-ins through the
/// desktop adapter: a `read` command sends no request that changes anything (only `GET` to a
/// project's services, and the token exchange of its credential), and a `local` command sends
/// nothing at all (ARC-032).
#[tokio::test]
async fn each_command_does_no_more_than_its_declared_effect() {
    covers!(C: "ARC-032");
    use firecraft_model::Effect;
    use firecraft_ports::Method;
    let google = google();
    let key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    google.oauth.verify_with(key.public_key_raw());
    let folder = Folder::new();
    let engine = engine(&folder, &google);
    let id = add_key(&engine, &key, "Effects", false).await;
    let effect_of = |command: &str| engine.registry().spec(command).unwrap().meta().effect;

    for (command, params) in [
        ("connections.test", json!({ "connection": id })),
        ("projects.list", json!({ "connection": id })),
    ] {
        assert_eq!(effect_of(command), Effect::Read, "{command}");
        let before = google.record.entries().len();
        run(&engine, command, params).await.unwrap();
        let sent = google.record.entries();
        let sent = &sent[before..];
        assert!(!sent.is_empty(), "{command} reached the project");
        for entry in sent {
            if entry.host == TOKEN_HOST {
                // The exchange of the connection's own credential for a token.
                assert_eq!(entry.method, Method::Post, "{command}");
            } else {
                assert_eq!(
                    entry.method,
                    Method::Get,
                    "{command} sent {:?}",
                    entry.method
                );
            }
        }
    }

    for (command, params) in [
        ("connections.list", json!({})),
        ("connections.credential_users", json!({ "connection": id })),
        (
            "connections.check_emulator_addresses",
            json!({ "firestore": "127.0.0.1:8080" }),
        ),
        ("settings.get", json!({})),
        ("data.summary", json!({})),
    ] {
        assert_eq!(effect_of(command), Effect::Local, "{command}");
        let before = google.record.entries().len();
        run(&engine, command, params).await.unwrap();
        assert_eq!(
            google.record.entries().len(),
            before,
            "{command} sent a request"
        );
    }
    let before = google.record.entries().len();
    engine
        .by(Caller::Interface)
        .call::<firecraft_engine::commands::connections::CheckCredential>(
            firecraft_engine::commands::connections::CheckCredentialParams {
                connection: id.clone(),
                key: Some(SecretText::new(key_file(&key))),
                token: None,
                account: None,
            },
        )
        .outcome()
        .await
        .unwrap();
    assert_eq!(effect_of("connections.check_credential"), Effect::Local);
    assert_eq!(
        google.record.entries().len(),
        before,
        "a check sent a request"
    );
}
