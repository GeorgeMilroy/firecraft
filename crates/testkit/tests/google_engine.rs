//! The engine's Google sign-in commands as contract tests (Verify C): the engine as the desktop
//! app makes it, with the real loopback listener and the routed desktop HTTP adapter, against
//! the stand-ins of Google's page, the browser, the token and revocation endpoints and the
//! APIs. No browser is opened and no host but loopback is reached: the stand-in browser is the
//! `Opener`, and every Google host is routed to its stand-in. The store is the real store on the
//! in-memory key-value fake, so that a restart is a second engine on the same records.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

use std::sync::Arc;
use std::time::Duration;

use firecraft_engine::connections::google::GooglePorts;
use firecraft_engine::{
    About, BuildInfo, Caller, CredentialHome, Engine, Fencing, NetworkPorts, Options, Ports,
    StorePorts, StoreSource,
};
use firecraft_model::{Error, UtcTime};
use firecraft_platform_native::{
    DesktopSigner, NativeHttpClient, NativeLocalListener, OsRandom, TokioSpawner,
};
use firecraft_ports::fakes::{
    FakeClock, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink,
};
use firecraft_ports::kv::Table;
use firecraft_ports::routing::{EgressEntry, EgressRecord};
use firecraft_ports::{
    BoxFuture, CapabilityReport, EgressPolicy, InstanceGuard, InstanceLock, KeyProtector, KvStore,
    Logger, PlatformKind,
};
use firecraft_testkit::covers;
use firecraft_testkit::standins::apis::GoogleApis;
use firecraft_testkit::standins::browser::{Hostile, StandInBrowser};
use firecraft_testkit::standins::oauth::OAuth;
use firecraft_testkit::standins::signin::{
    CLIENT_ID, CLIENT_SECRET, EMAIL, RefreshAnswer, RevokeAnswer, SUBJECT, SignInDesk,
};
use firecraft_testkit::standins::{assert_only_allowed_hosts, assert_only_allowed_names};
use serde_json::{Value, json};

const NOW_MS: i64 = 1_798_200_000_000;
const PROJECTS: &str = "https://www.googleapis.com/auth/firebase.readonly";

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

    fn snapshot(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        self.kv.entries(Table::new("records"))
    }

    /// Whether any stored byte run is `secret`.
    fn holds(&self, secret: &[u8]) -> bool {
        self.kv
            .entries(Table::new("records"))
            .iter()
            .any(|(_, value)| value.windows(secret.len()).any(|part| part == secret))
    }
}

/// The stand-ins, the routed adapter that reaches them, and the stand-in browser.
struct Google {
    oauth: OAuth,
    apis: GoogleApis,
    desk: SignInDesk,
    browser: Arc<StandInBrowser>,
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
    let desk = oauth.sign_in();
    Google {
        browser: Arc::new(StandInBrowser::new(oauth.sign_in())),
        desk,
        oauth,
        apis,
        http: Arc::new(http),
        record,
    }
}

/// An engine as the desktop composition root makes it, on `folder` and `google`, with `clock`.
fn engine(folder: &Folder, google: &Google, clock: &FakeClock) -> Engine {
    let clock = Arc::new(clock.clone());
    let ports = Ports {
        spawner: Arc::new(TokioSpawner::current().unwrap()),
        clock: clock.clone(),
        logger: Logger::new(Arc::new(FakeLogSink::new()), clock.clone()),
    };
    let store = StorePorts {
        source: Arc::new(folder.clone()),
        random: Arc::new(OsRandom),
        clock,
        fencing: Fencing::Exclusive,
        credentials: CredentialHome::Vault,
    };
    let network = NetworkPorts {
        http: google.http.clone(),
        signer: Arc::new(DesktopSigner::new()),
        policy: EgressPolicy::fixed(),
        google: Some(GooglePorts {
            listener: Arc::new(NativeLocalListener::new()),
            opener: google.browser.clone(),
        }),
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

fn clock() -> FakeClock {
    FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS))
}

/// Runs `id` while letting the fake `clock` jump: every tenth of a second of real time, the clock
/// moves on to the deadline of its nearest sleep, so that the ten seconds of a revocation pass
/// at once while the real loopback I/O goes on as it is.
async fn run_confirmed(
    engine: &Engine,
    clock: &FakeClock,
    id: &str,
    params: Value,
    confirm: Option<&str>,
) -> Result<Value, Error> {
    let options = Options {
        confirm: confirm.map(str::to_owned),
    };
    let mut invocation = engine
        .by(Caller::Interface)
        .invoke_with(id, &params, options);
    let jumping = async {
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if let Some(nearest) = clock.nearest_sleeper()
                && nearest <= Duration::from_secs(10)
            {
                clock.advance(nearest);
            }
        }
    };
    tokio::select! {
        outcome = invocation.outcome() => outcome,
        () = jumping => unreachable!("the clock jumps for as long as it is polled"),
    }
}

async fn run(engine: &Engine, clock: &FakeClock, id: &str, params: Value) -> Result<Value, Error> {
    run_confirmed(engine, clock, id, params, None).await
}

async fn set_client(engine: &Engine, clock: &FakeClock) {
    run(
        engine,
        clock,
        "connections.google_client.set",
        json!({ "name": "Stand-in", "client_id": CLIENT_ID, "secret": CLIENT_SECRET }),
    )
    .await
    .unwrap();
}

/// Signs in and keeps the account; returns its ID.
async fn keep_account(engine: &Engine, clock: &FakeClock) -> String {
    let signed = run(engine, clock, "connections.add_google", json!({}))
        .await
        .unwrap();
    assert_eq!(signed["outcome"], "decision_needed", "{signed}");
    let kept = run(
        engine,
        clock,
        "connections.answer_sign_in",
        json!({ "decision": signed["decision"]["id"], "answer": "keep" }),
    )
    .await
    .unwrap();
    kept["account"]["id"].as_str().unwrap().to_owned()
}

/// What the rows allow: every host and name on its list, and every host Google's.
fn check_egress(entries: &[EgressEntry]) {
    assert_only_allowed_hosts(&EgressPolicy::fixed(), entries);
    assert_only_allowed_names(entries);
    for entry in entries {
        assert!(entry.host.ends_with(".googleapis.com"), "{}", entry.host);
    }
}

/// A new account is kept, its projects listed with nothing stored, one added as a connection and
/// tested; the scope not granted shows in the test (CON-080, CON-132, UX-363, CON-105).
#[tokio::test]
async fn an_account_is_kept_its_projects_listed_and_one_added() {
    covers!(C: "CON-080", "CON-014", "CON-024", "CON-105", "SEC-127", "UX-363");
    let google = google();
    let folder = Folder::new();
    let clock = clock();
    let engine = engine(&folder, &google, &clock);
    set_client(&engine, &clock).await;
    let account = keep_account(&engine, &clock).await;
    assert_eq!(folder.stored("credentials"), 2);
    assert!(!folder.holds(CLIENT_SECRET.as_bytes()));
    for token in google.desk.live_refresh_tokens() {
        assert!(!folder.holds(token.as_bytes()));
    }

    let before = folder.snapshot();
    let listed = run(
        &engine,
        &clock,
        "projects.list",
        json!({ "account": account }),
    )
    .await
    .unwrap();
    assert_eq!(folder.snapshot(), before);
    // An account's listing names no quota project (CON-024).
    let listing = google.record.entries();
    assert!(
        listing
            .iter()
            .any(|entry| entry.host == "firebase.googleapis.com")
    );
    for entry in &listing {
        assert!(
            !entry
                .headers
                .iter()
                .any(|name| name == "x-goog-user-project")
        );
    }
    let project = listed["projects"][0]["project_id"]["shown"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(listed["projects"][0]["added"], false);

    let added = run(
        &engine,
        &clock,
        "connections.add_project",
        json!({ "account": account, "project_id": project, "environment": "development" }),
    )
    .await
    .unwrap();
    assert!(added["connection"]["id"].is_string(), "{added}");
    let outcomes: Vec<&str> = added["test"]["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|service| service["outcome"].as_str().unwrap())
        .collect();
    assert!(outcomes.contains(&"reachable"), "{outcomes:?}");
    assert!(outcomes.contains(&"not_granted"), "{outcomes:?}");
    let listed = run(
        &engine,
        &clock,
        "projects.list",
        json!({ "account": account }),
    )
    .await
    .unwrap();
    assert_eq!(listed["projects"][0]["added"], true);
    assert!(!google.apis.received().is_empty());
    check_egress(&google.record.entries());
}

/// Declining keeps nothing and revokes nothing (CON-132, KC-388).
#[tokio::test]
async fn a_declined_account_is_neither_kept_nor_revoked() {
    covers!(C: "CON-106", "CON-132");
    let google = google();
    let folder = Folder::new();
    let clock = clock();
    let engine = engine(&folder, &google, &clock);
    set_client(&engine, &clock).await;
    let signed = run(&engine, &clock, "connections.add_google", json!({}))
        .await
        .unwrap();
    let declined = run(
        &engine,
        &clock,
        "connections.answer_sign_in",
        json!({ "decision": signed["decision"]["id"], "answer": "decline" }),
    )
    .await
    .unwrap();
    assert_eq!(declined["outcome"], "declined");
    assert_eq!(google.desk.revocations(), 0);
    assert_eq!(google.desk.live_refresh_tokens().len(), 1);
    assert_eq!(folder.stored("credentials"), 1);
}

/// After a restart the account renews from the store; a renewal that rotates the refresh token
/// stores the new one, which the next run uses (CON-135, CON-050).
#[tokio::test]
async fn a_restart_then_a_renewal_that_rotates() {
    covers!(C: "CON-050", "CON-135", "SEC-005");
    let google = google();
    let folder = Folder::new();
    let clock = clock();
    let account = {
        let engine = engine(&folder, &google, &clock);
        set_client(&engine, &clock).await;
        keep_account(&engine, &clock).await
    };
    google
        .desk
        .answer_refreshes_with(RefreshAnswer::TokenAndRefreshToken);
    {
        let engine = engine(&folder, &google, &clock);
        run(
            &engine,
            &clock,
            "projects.list",
            json!({ "account": account }),
        )
        .await
        .unwrap();
    }
    google.desk.answer_refreshes_with(RefreshAnswer::Token);
    let live = google.desk.live_refresh_tokens();
    let engine = engine(&folder, &google, &clock);
    let listed = run(
        &engine,
        &clock,
        "projects.list",
        json!({ "account": account }),
    )
    .await
    .unwrap();
    assert!(!listed["projects"].as_array().unwrap().is_empty());
    // The refresh token that worked is the one the stand-in holds now.
    assert_eq!(google.desk.live_refresh_tokens(), live);
}

/// Requests to the listener that are not Google's answer are counted, and the sign-in goes on
/// (SEC-127).
#[tokio::test]
async fn a_hostile_browser_is_counted() {
    covers!(C: "SEC-127", "CON-080");
    let google = google();
    let folder = Folder::new();
    let clock = clock();
    let engine = engine(&folder, &google, &clock);
    set_client(&engine, &clock).await;
    google
        .browser
        .send_first(&[Hostile::OtherState, Hostile::CodeWithoutState]);
    let signed = run(&engine, &clock, "connections.add_google", json!({}))
        .await
        .unwrap();
    assert_eq!(signed["outcome"], "decision_needed", "{signed}");
    assert_eq!(signed["unexpected_requests"], 2);
}

/// Signing in again as another account saves nothing and names both addresses (CON-130,
/// CON-101).
#[tokio::test]
async fn signing_in_again_as_another_account() {
    covers!(C: "CON-130", "CON-101");
    let google = google();
    let folder = Folder::new();
    let clock = clock();
    let engine = engine(&folder, &google, &clock);
    set_client(&engine, &clock).await;
    let account = keep_account(&engine, &clock).await;
    google
        .desk
        .sign_in_as("100000000000000000009", "someone.else@example.com");
    let other = run(
        &engine,
        &clock,
        "connections.add_google",
        json!({ "account": account }),
    )
    .await
    .unwrap();
    assert_eq!(other["outcome"], "different_account");
    assert_eq!(other["held"]["shown"], EMAIL);
    assert_eq!(other["signed_in"]["shown"], "someone.else@example.com");
    assert_eq!(folder.stored("credentials"), 2);
    google.desk.sign_in_as(SUBJECT, EMAIL);
    let again = run(
        &engine,
        &clock,
        "connections.add_google",
        json!({ "account": account }),
    )
    .await
    .unwrap();
    assert_eq!(again["outcome"], "replaced", "{again}");
}

/// One more scope is granted to the same account, which keeps its ID (CON-105, CON-135).
#[tokio::test]
async fn granting_one_more_scope() {
    covers!(C: "CON-080", "CON-105", "CON-135");
    let google = google();
    let folder = Folder::new();
    let clock = clock();
    let engine = engine(&folder, &google, &clock);
    set_client(&engine, &clock).await;
    google.desk.grant_only(&["openid", "email", PROJECTS]);
    let account = keep_account(&engine, &clock).await;
    google.desk.grant_only(&[
        "openid",
        "email",
        PROJECTS,
        "https://www.googleapis.com/auth/datastore",
    ]);
    let granted = run(
        &engine,
        &clock,
        "connections.grant_scopes",
        json!({ "account": account, "service": "firestore" }),
    )
    .await
    .unwrap();
    assert_eq!(granted["outcome"], "replaced", "{granted}");
    assert_eq!(granted["account"]["id"], account);
    assert!(
        granted["account"]["services"]
            .as_array()
            .unwrap()
            .iter()
            .any(|service| { service["service"] == "firestore" && service["granted"] == true })
    );
}

/// Signing out revokes first, with ten seconds to answer, and deletes the account whatever the
/// answer; an unconfirmed revocation names the Google Account page (CON-106, CON-109, SEC-007).
#[tokio::test]
async fn signing_out_with_a_revocation_that_answers_refuses_or_never_answers() {
    covers!(C: "CON-106", "CON-109", "SEC-007", "SEC-124");
    for (answer, expected) in [
        (RevokeAnswer::AsGoogle, "confirmed"),
        (RevokeAnswer::InvalidToken, "not_confirmed"),
        (RevokeAnswer::NoAnswer, "not_confirmed"),
    ] {
        let google = google();
        let folder = Folder::new();
        let clock = clock();
        let engine = engine(&folder, &google, &clock);
        set_client(&engine, &clock).await;
        let account = keep_account(&engine, &clock).await;
        google.desk.answer_revocations_with(answer);
        let out = run_confirmed(
            &engine,
            &clock,
            "connections.remove_credential",
            json!({ "account": account }),
            Some(EMAIL),
        )
        .await
        .unwrap();
        assert_eq!(out["revocation"], expected, "{answer:?}");
        assert_eq!(out["manual_page"].is_string(), expected != "confirmed");
        assert_eq!(folder.stored("credentials"), 1);
        assert_eq!(
            google.desk.revocations(),
            usize::from(answer == RevokeAnswer::AsGoogle)
        );
        let accounts = run(
            &engine,
            &clock,
            "connections.google_account.list",
            json!({}),
        )
        .await
        .unwrap();
        assert_eq!(accounts["accounts"], json!([]));
        check_egress(&google.record.entries());
        drop(google.oauth);
    }
}
