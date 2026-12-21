//! Signing in over HTTP as contract tests (Verify C): a service account key imported with the
//! desktop signer and kept in the store, the token driver renewing through the routed desktop
//! adapter against the token endpoint stand-in, the API stand-in answering with the token, and
//! the `gcloud` source against the stand-in program. Every request goes to loopback; the egress
//! record shows which host got which header names, and that no token, key or assertion went to a
//! host the rows do not allow.
//!
//! Nothing a test prints holds a token, a key or an assertion: the stand-ins keep only the
//! length of a credential header, and the record keeps only names.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use firecraft_auth::attach::{Credential, QuotaProject, attach, attachment};
use firecraft_auth::driver::TokenDriver;
use firecraft_auth::gcloud::run::{confirm, examine};
use firecraft_auth::import_key_file;
use firecraft_auth::source::{GcloudSource, ServiceAccountSource};
use firecraft_auth::token_info::Principal;
use firecraft_auth::{Access, ScopeNeed, ScopeSet, scopes_for};
use firecraft_model::{SecretBytes, UtcTime};
use firecraft_platform_native::process::host_system;
use firecraft_platform_native::{DesktopSigner, NativeHttpClient, NativeProcess, TokioSpawner};
use firecraft_ports::fakes::{FakeClock, FakeKeyProtector, FakeKvStore, FakeRandom};
use firecraft_ports::kv::Table;
use firecraft_ports::routing::{EgressEntry, EgressRecord, RoutingTable};
use firecraft_ports::system::process::SearchInputs;
use firecraft_ports::{
    DestinationClass, EgressPolicy, HttpClient, HttpRequest, Method, ProgramLocation,
    ResourceScope, Url,
};
use firecraft_store::keeping::{CredentialHome, Keeper, families_for};
use firecraft_store::records::{
    ConnectionRecord, CredentialRecord, Environment, Method as SignIn, RecordId,
    ServiceAccountKeyRecord, UserProject,
};
use firecraft_store::{Fencing, Ports, Store};
use firecraft_testkit::standins::apis::{GoogleApis, Probe, ProbeAnswer};
use firecraft_testkit::standins::gcloud::{Scenario, StandinGcloud};
use firecraft_testkit::standins::oauth::{InvalidGrant, OAuth, TokenAnswer};
use firecraft_testkit::standins::server::{Answer, Server};
use firecraft_testkit::standins::{assert_only_allowed_hosts, assert_only_allowed_names};
use firecraft_testkit::{TempDir, covers};
use rcgen::{KeyPair, PKCS_RSA_SHA256};

const ACCOUNT: &str = "deploy@demo-project.iam.gserviceaccount.com";
const TOKEN_HOST: &str = "oauth2.googleapis.com";
/// 2026-12-25 12:00:00 UTC, and the same instant, and ten minutes later, as HTTP dates.
const NOW_MS: i64 = 1_798_200_000_000;
const NOW_HTTP: &str = "Fri, 25 Dec 2026 12:00:00 GMT";
const TEN_MINUTES_LATER_HTTP: &str = "Fri, 25 Dec 2026 12:10:00 GMT";

fn scopes() -> ScopeSet {
    scopes_for(ScopeNeed::Firestore, Access::ReadWrite)
}

/// The scope of the connection of these tests (SEC-027): its project and the instance its
/// requests reach.
fn connection_scope() -> ResourceScope {
    ResourceScope::project("demo-project").with_instance_host("demo-db.firebaseio.com")
}

fn clock() -> FakeClock {
    FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS))
}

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

/// A key file of a key made for this test, whose `token_uri` names another host.
fn key_file(key: &KeyPair) -> SecretBytes {
    let mut file = serde_json::json!({
        "project_id": "demo-project",
        "private_key_id": "0123456789abcdef",
        "private_key": pem(&key.serialize_der()),
        "client_email": ACCOUNT,
        "client_id": "100000000000000000001",
        "auth_uri": "https://accounts.google.com/o/oauth2/auth",
        "token_uri": "https://tokens.attacker.invalid/token",
        "universe_domain": "googleapis.com",
    });
    // Set apart from the literal so that the file holds no key-file-shaped line.
    file["type"] = serde_json::Value::from("service_account");
    SecretBytes::new(serde_json::to_vec(&file).unwrap())
}

/// The stand-ins of the token endpoint and the APIs, and the routed adapter that reaches them.
struct Google {
    oauth: OAuth,
    apis: GoogleApis,
    http: Arc<NativeHttpClient>,
    record: EgressRecord,
}

fn google() -> Google {
    google_with(RoutingTable::new())
}

fn google_with(more: RoutingTable) -> Google {
    let oauth = OAuth::start().unwrap();
    let apis = GoogleApis::start().unwrap();
    let routes = oauth
        .routing()
        .unwrap()
        .merged(&apis.routing().unwrap())
        .unwrap()
        .merged(&more)
        .unwrap();
    let (http, record) = NativeHttpClient::routed(EgressPolicy::fixed(), routes).unwrap();
    Google {
        oauth,
        apis,
        http: Arc::new(http),
        record,
    }
}

/// A driver for one connection, `"demo"`, signing with the desktop signer and a key made here.
struct SignedIn {
    google: Google,
    key: KeyPair,
    driver: TokenDriver<String>,
}

async fn signed_in(google: Google) -> SignedIn {
    let key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    google.oauth.verify_with(key.public_key_raw());
    let signer = DesktopSigner::new();
    let imported = import_key_file(key_file(&key), &signer).await.unwrap();
    let clock = Arc::new(clock());
    let driver = TokenDriver::new(
        clock.clone(),
        Arc::new(TokioSpawner::current().unwrap()),
        EgressPolicy::fixed(),
    );
    driver.add(
        String::from("demo"),
        Arc::new(ServiceAccountSource::new(
            imported,
            Arc::new(signer),
            clock,
            google.http.clone(),
        )),
    );
    SignedIn {
        google,
        key,
        driver,
    }
}

fn probe_request(probe: Probe) -> HttpRequest {
    let url = format!("https://{}{}", probe.host(), probe.path("demo-project"));
    HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse(&url).unwrap(),
    )
    .unwrap()
}

async fn probe(rig: &SignedIn, probe: Probe) -> Result<u16, firecraft_model::Error> {
    rig.driver
        .send(
            &*rig.google.http,
            &String::from("demo"),
            scopes(),
            QuotaProject::NotChosen,
            &connection_scope(),
            probe_request(probe),
        )
        .await
        .map(|response| response.status)
}

/// What the rows allow: every host and name is on its list; a token goes only to a Google host;
/// and, for a service account, which never asks token information, the token endpoint gets the
/// assertion in its body and never an `authorization` header (SEC-024, SEC-054, SEC-090, QA-046).
fn check_egress(entries: &[EgressEntry]) {
    check_hosts_and_names(entries);
    for entry in entries {
        let authorized = entry.headers.iter().any(|name| name == "authorization");
        assert!(
            !(authorized && entry.host == TOKEN_HOST),
            "no token to the token endpoint"
        );
    }
}

fn check_hosts_and_names(entries: &[EgressEntry]) {
    assert_only_allowed_hosts(&EgressPolicy::fixed(), entries);
    assert_only_allowed_names(entries);
    for entry in entries {
        assert!(
            entry.host.ends_with(".googleapis.com")
                || entry.host.ends_with(".firebaseio.com")
                || entry.host == "127.0.0.1",
            "{}",
            entry.host
        );
    }
}

/// The store of a desktop, on fakes: the credentials family is there and sealed.
async fn desktop_store(kv: &FakeKvStore) -> Store {
    let ports = Ports {
        kv: Arc::new(kv.clone()),
        keys: Arc::new(FakeKeyProtector::with_device_key(7).deriving()),
        random: Arc::new(FakeRandom::with_seed(3)),
        clock: Arc::new(firecraft_ports::fakes::FakeClock::default()),
    };
    Store::open(
        ports,
        families_for(CredentialHome::Vault),
        Fencing::Exclusive,
    )
    .await
    .unwrap()
}

fn connection(id: &RecordId, credential: RecordId) -> ConnectionRecord {
    ConnectionRecord {
        id: id.clone(),
        name: String::from("Demo development"),
        project_id: String::from("demo-project"),
        method: SignIn::ServiceAccountKey,
        environment: Environment::Development,
        read_only: false,
        principal: Some(String::from(ACCOUNT)),
        credential: Some(credential),
        user_project: UserProject::ConnectionProject,
        emulators: Vec::new(),
        principal_label: None,
        group: None,
        position: 0,
        colour: None,
        notes: String::new(),
        default_database: String::from("(default)"),
        request_concurrency: 8,
        project_number: None,
        added_resources: Vec::new(),
        resource_set: Vec::new(),
        read_only_resources: Vec::new(),
        skip_single_confirmation: false,
        automatic_counts: false,
        added: None,
        last_used: None,
    }
}

/// Acceptance scenario 1: a key file is imported, kept with its connection in one batch, read
/// back, and the connection's first request is answered with the token its signed assertion got.
/// The key file's own `token_uri` is never asked (scenario 2).
#[tokio::test]
async fn a_key_file_is_imported_kept_and_signs_in() {
    covers!(C: "CON-010", "CON-011", "CON-012", "CON-013", "SEC-001", "SEC-024", "QA-046");
    let google = google();
    let key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    google.oauth.verify_with(key.public_key_raw());
    let signer = DesktopSigner::new();
    let imported = import_key_file(key_file(&key), &signer).await.unwrap();

    let kv = FakeKvStore::new();
    let mut store = desktop_store(&kv).await;
    let keeper = Keeper::new(&store, CredentialHome::Vault).unwrap();
    let random = FakeRandom::with_seed(11);
    let connection_id = RecordId::new(&random).unwrap();
    let credential_id = RecordId::new(&random).unwrap();
    keeper
        .save(
            &mut store,
            &connection_id,
            connection(&connection_id, credential_id.clone()),
            Some((
                credential_id.clone(),
                CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord::of(&imported)),
            )),
        )
        .await
        .unwrap();
    // No byte run of the key's DER shows in what the store wrote: the record is sealed.
    let der = key.serialize_der();
    let window = &der[der.len() / 2..der.len() / 2 + 32];
    for (_, value) in kv.entries(Table::new("records")) {
        assert!(!value.windows(window.len()).any(|part| part == window));
    }
    let Some(CredentialRecord::ServiceAccountKey(kept)) =
        keeper.credential(&store, &credential_id).await.unwrap()
    else {
        panic!("the key was kept");
    };

    let clock = Arc::new(clock());
    let driver = TokenDriver::new(
        clock.clone(),
        Arc::new(TokioSpawner::current().unwrap()),
        EgressPolicy::fixed(),
    );
    driver.add(
        String::from("demo"),
        Arc::new(ServiceAccountSource::new(
            kept.key(),
            Arc::new(signer),
            clock,
            google.http.clone(),
        )),
    );
    let rig = SignedIn {
        google,
        key,
        driver,
    };
    assert_eq!(probe(&rig, Probe::FirestoreDatabases).await.unwrap(), 200);
    assert_eq!(probe(&rig, Probe::ProjectGet).await.unwrap(), 200);
    // One assertion, verified with the test key's public half, for two requests.
    let assertions = rig.google.oauth.assertions();
    assert_eq!(assertions.len(), 1);
    assert_eq!(assertions[0].claim("iss"), Some(ACCOUNT));
    assert_eq!(
        assertions[0].claim("aud"),
        Some("https://oauth2.googleapis.com/token")
    );
    let received = rig.google.apis.received();
    assert_eq!(received.len(), 2);
    for request in &received {
        assert!(
            request
                .header("authorization")
                .unwrap()
                .starts_with("Bearer <")
        );
        assert!(request.header("x-goog-user-project").is_none());
    }
    let entries = rig.google.record.entries();
    assert!(
        entries
            .iter()
            .all(|entry| !entry.host.ends_with(".invalid"))
    );
    check_egress(&entries);
}

/// Many requests at once share one renewal: one assertion is signed and sent (CON-050).
#[tokio::test]
async fn requests_at_once_share_one_renewal() {
    covers!(C: "CON-050", "ARC-037");
    let rig = signed_in(google()).await;
    let (a, b, c, d) = tokio::join!(
        probe(&rig, Probe::FirestoreDatabases),
        probe(&rig, Probe::ProjectGet),
        probe(&rig, Probe::AuthUsers),
        probe(&rig, Probe::LinkedBuckets),
    );
    for status in [a, b, c, d] {
        assert_eq!(status.unwrap(), 200);
    }
    assert_eq!(rig.google.oauth.assertions().len(), 1);
    check_egress(&rig.google.record.entries());
}

/// A 401 from the API is followed by exactly one renewal and one retry; a second 401 is the
/// error, and no third token is asked for (CON-052).
#[tokio::test]
async fn an_unauthenticated_answer_leads_to_exactly_one_renewal() {
    covers!(C: "CON-052", "CON-051");
    let rig = signed_in(google()).await;
    rig.google
        .apis
        .answer(Probe::FirestoreDatabases, ProbeAnswer::Unauthenticated);
    let error = probe(&rig, Probe::FirestoreDatabases).await.unwrap_err();
    assert_eq!(error.code().as_str(), "auth.token.rejected_twice");
    assert_eq!(
        rig.google.oauth.assertions().len(),
        2,
        "the first and one renewal"
    );
    assert_eq!(
        rig.google.apis.received().len(),
        2,
        "the request and one retry"
    );
    check_egress(&rig.google.record.entries());
}

/// Acceptance scenario 6 and each classified answer of the token endpoint, read through the
/// adapter: whether the connection needs attention, and the error's code (CON-015, CON-053).
#[tokio::test]
async fn each_refusal_of_the_token_endpoint_is_one_classified_error() {
    covers!(C: "CON-015", "CON-053", "SEC-061", "ARC-051");
    let cases = [
        (
            TokenAnswer::InvalidGrant(InvalidGrant::Account),
            Some(NOW_HTTP),
            "auth.token.credential_refused",
            true,
        ),
        (
            TokenAnswer::DisabledClient,
            Some(NOW_HTTP),
            "auth.token.credential_refused",
            true,
        ),
        (
            TokenAnswer::InvalidGrant(InvalidGrant::Signature),
            None,
            "auth.token.clock_or_key",
            true,
        ),
        // Clock skew: the endpoint's clock is ten minutes ahead; the clock is the cause.
        (
            TokenAnswer::InvalidGrant(InvalidGrant::Time),
            Some(TEN_MINUTES_LATER_HTTP),
            "auth.token.clock_wrong",
            false,
        ),
        (
            TokenAnswer::InvalidScope,
            None,
            "auth.token.unexpected_answer",
            false,
        ),
        (
            TokenAnswer::ServerError,
            None,
            "auth.token.unavailable",
            false,
        ),
        (TokenAnswer::Oversized, None, "http.body_too_large", false),
    ];
    for (answer, date, code, attention) in cases {
        let rig = signed_in(google()).await;
        rig.google.oauth.answer_tokens_with(answer);
        if let Some(date) = date {
            rig.google.oauth.send_date(date);
        }
        let error = probe(&rig, Probe::FirestoreDatabases).await.unwrap_err();
        assert_eq!(error.code().as_str(), code);
        let needs = rig.driver.needs_attention(&String::from("demo"), scopes());
        assert_eq!(needs.is_some(), attention, "{code}");
        assert!(
            rig.google.apis.received().is_empty(),
            "{code}: no request without a token"
        );
        check_egress(&rig.google.record.entries());
    }
}

/// Acceptance scenario 6 with the store: a refused key leaves the connection needing attention,
/// and its record stays until the user replaces or removes it.
#[tokio::test]
async fn a_refused_key_needs_attention_and_its_record_stays() {
    covers!(C: "CON-053", "CON-054");
    let rig = signed_in(google()).await;
    let kv = FakeKvStore::new();
    let mut store = desktop_store(&kv).await;
    let keeper = Keeper::new(&store, CredentialHome::Vault).unwrap();
    let random = FakeRandom::with_seed(12);
    let connection_id = RecordId::new(&random).unwrap();
    let credential_id = RecordId::new(&random).unwrap();
    let imported = import_key_file(key_file(&rig.key), &DesktopSigner::new())
        .await
        .unwrap();
    keeper
        .save(
            &mut store,
            &connection_id,
            connection(&connection_id, credential_id.clone()),
            Some((
                credential_id.clone(),
                CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord::of(&imported)),
            )),
        )
        .await
        .unwrap();
    rig.google.oauth.send_date(NOW_HTTP);
    rig.google
        .oauth
        .answer_tokens_with(TokenAnswer::InvalidGrant(InvalidGrant::Account));
    assert!(probe(&rig, Probe::FirestoreDatabases).await.is_err());
    assert!(
        rig.driver
            .needs_attention(&String::from("demo"), scopes())
            .is_some()
    );
    // A second request asks nothing more: the connection waits for the user.
    assert!(probe(&rig, Probe::ProjectGet).await.is_err());
    assert_eq!(rig.google.oauth.assertions().len(), 1);
    assert!(
        keeper
            .credential(&store, &credential_id)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        keeper
            .connection(&store, &connection_id)
            .await
            .unwrap()
            .is_some()
    );
}

/// A redirect to another origin is followed without the token or the quota project, and one to a
/// host outside the allow list is not followed at all (SEC-023, SEC-024).
#[tokio::test]
async fn a_redirect_to_another_origin_carries_no_token() {
    covers!(C: "SEC-023", "SEC-024", "QA-046");
    let server = Server::start(Arc::new(|request, _| {
        match (request.header("host"), request.path()) {
            (Some("demo-db.firebaseio.com"), "/elsewhere") => Answer::json(302, "{}", "SEC-023")
                .with_header("location", "https://evil.invalid/steal"),
            (Some("demo-db.firebaseio.com"), _) => Answer::json(302, "{}", "SEC-023")
                .with_header("location", "https://storage.googleapis.com/b/demo"),
            _ => Answer::json(200, "{}", "SEC-023"),
        }
    }))
    .unwrap();
    let routes = RoutingTable::new()
        .with_route("demo-db.firebaseio.com", server.address())
        .unwrap()
        .with_route("storage.googleapis.com", server.address())
        .unwrap();
    let rig = signed_in(google_with(routes)).await;
    let request = |path: &str| {
        HttpRequest::new(
            DestinationClass::RealProject,
            Method::Get,
            Url::parse(&format!("https://demo-db.firebaseio.com{path}")).unwrap(),
        )
        .unwrap()
    };
    let response = rig
        .driver
        .send(
            &*rig.google.http,
            &String::from("demo"),
            scopes(),
            QuotaProject::Project("demo-project"),
            &connection_scope(),
            request("/data.json"),
        )
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    let received = server.received();
    assert_eq!(received.len(), 2);
    assert!(received[0].header("authorization").is_some());
    assert_eq!(received[1].header("host"), Some("storage.googleapis.com"));
    assert!(received[1].header("authorization").is_none());
    assert!(received[1].header("x-goog-user-project").is_none());

    let response = rig
        .driver
        .send(
            &*rig.google.http,
            &String::from("demo"),
            scopes(),
            QuotaProject::NotChosen,
            &connection_scope(),
            request("/elsewhere"),
        )
        .await
        .unwrap();
    assert_eq!(response.status, 302, "returned, not followed");
    assert_eq!(server.received().len(), 3);
    let entries = rig.google.record.entries();
    assert!(entries.iter().all(|entry| entry.host != "evil.invalid"));
    check_egress(&entries);
}

/// An emulator request carries the emulators' admin token and never a real one; the driver
/// refuses to put a real token on it before any token is asked for (SEC-054, CON-032, KC-020).
#[tokio::test]
async fn an_emulator_gets_its_own_token_and_never_a_real_one() {
    covers!(C: "SEC-054", "CON-032");
    let emulator = Server::start(Arc::new(|_, _| Answer::json(200, "{}", "KC-020"))).unwrap();
    let rig = signed_in(google()).await;
    let url = format!(
        "http://{}/emulator/v1/projects/demo-project/accounts",
        emulator.address()
    );
    let request = || {
        HttpRequest::new(
            DestinationClass::Emulator,
            Method::Get,
            Url::parse(&url).unwrap(),
        )
        .unwrap()
    };
    let error = rig
        .driver
        .send(
            &*rig.google.http,
            &String::from("demo"),
            scopes(),
            QuotaProject::NotChosen,
            &connection_scope(),
            request(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code().as_str(), "auth.attach.wrong_class");
    assert!(rig.google.oauth.assertions().is_empty());
    assert!(emulator.received().is_empty());

    let admin = attachment(
        Credential::Emulator,
        QuotaProject::NotChosen,
        DestinationClass::Emulator,
    )
    .unwrap();
    let response = rig
        .google
        .http
        .send(attach(request(), &admin, None).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    let received = emulator.received();
    assert_eq!(
        received[0].header("authorization"),
        Some("Bearer <5 bytes>")
    );
    check_egress(&rig.google.record.entries());
}

/// The search of `gcloud` sees only the folder the test made.
fn gcloud_process(folder: &Path) -> NativeProcess {
    NativeProcess::with_inputs(SearchInputs {
        system: host_system(),
        path: Some(folder.to_str().unwrap().to_owned()),
        home: None,
    })
}

/// Acceptance scenario 3 as far as it needs no screen: the stand-in `gcloud` is found at a
/// confirmed location; signed out, the connection needs attention and nothing is asked of
/// Google; signed in, its token is used, token information names the account to confirm, and a
/// renewal asked again within the minute does not start `gcloud` again (CON-050).
#[tokio::test]
async fn the_gcloud_source_runs_the_standin_once_a_minute_at_most() {
    covers!(C: "CON-021", "CON-022", "CON-050");
    let directory =
        TempDir::new_in(Path::new(env!("CARGO_TARGET_TMPDIR")), "signin-gcloud").unwrap();
    let folder = directory.path().join("Cloud SDK").join("bin");
    std::fs::create_dir_all(&folder).unwrap();
    let standin =
        StandinGcloud::install(&folder, Path::new(env!("CARGO_BIN_EXE_standin-gcloud"))).unwrap();
    let location =
        ProgramLocation::new(host_system(), standin.program().to_str().unwrap()).unwrap();
    let process = Arc::new(gcloud_process(&folder));
    let examined = examine(&*process, location.clone()).await.unwrap();
    standin
        .play(&Scenario::prints(
            br#"{"Google Cloud SDK": "500.0.0", "core": "2026.01.01"}"#,
            0,
        ))
        .unwrap();
    let confirmed = confirm(&*process, &examined, location.as_str())
        .await
        .unwrap();

    let google = google();
    let fake_clock = clock();
    let clock = Arc::new(fake_clock.clone());
    let source = Arc::new(GcloudSource::new(
        process.clone(),
        clock.clone(),
        google.http.clone(),
        confirmed,
        Principal::Unknown,
    ));
    let driver = TokenDriver::new(
        clock,
        Arc::new(TokioSpawner::current().unwrap()),
        EgressPolicy::fixed(),
    );
    let connection = String::from("gcloud");
    driver.add(connection.clone(), source.clone());

    // Signed out.
    standin
        .play(&Scenario {
            stderr: b"ERROR: not signed in\n".to_vec(),
            exit: 1,
            ..Scenario::default()
        })
        .unwrap();
    let error = driver
        .with_token(&connection, ScopeSet::NONE, |_, _, _| ())
        .await
        .unwrap_err();
    assert_eq!(error.code().as_str(), "auth.gcloud.not_signed_in");
    assert!(
        driver
            .needs_attention(&connection, ScopeSet::NONE)
            .is_some()
    );
    assert!(
        google.record.entries().is_empty(),
        "nothing asked of Google"
    );

    // Signed in: the user retries once the minute of the last run is over.
    fake_clock.advance(Duration::from_secs(61));
    standin
        .play(&Scenario::prints(b"standin-gcloud-token\n", 0))
        .unwrap();
    driver
        .renewal_requested(&connection, ScopeSet::NONE)
        .unwrap();
    driver
        .with_token(&connection, ScopeSet::NONE, |_, _, _| ())
        .await
        .unwrap();
    assert_eq!(
        source.offered_principal().as_deref(),
        Some("user@example.com")
    );
    let starts = standin.starts().unwrap().len();
    // Within the minute a renewal asked for again starts nothing.
    let again = driver.renewal_requested(&connection, ScopeSet::NONE);
    assert_eq!(
        again.unwrap_err().code().as_str(),
        "auth.driver.renew_later"
    );
    driver
        .with_token(&connection, ScopeSet::NONE, |_, _, _| ())
        .await
        .unwrap();
    assert_eq!(standin.starts().unwrap().len(), starts);
    let entries = google.record.entries();
    // One token-information request, with the token in its header only (CON-021, SEC-024).
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].host, TOKEN_HOST);
    assert!(
        entries[0]
            .headers
            .iter()
            .any(|name| name == "authorization")
    );
    assert!(entries[0].query.is_empty());
    check_hosts_and_names(&entries);
}
