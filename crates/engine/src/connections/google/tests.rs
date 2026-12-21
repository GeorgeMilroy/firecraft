//! Google sign-in in the engine over the ports' fakes: a stand-in browser that answers the
//! loopback listener, and a stand-in Google that answers the token, revocation and project
//! endpoints by host and path. Every ending of a sign-in, the decision, the renewal, the scopes
//! read, the account listing that stores nothing, signing out, and the client rules.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the counts here are small and fixed by the test"
)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use firecraft_auth::google::SignInService;
use firecraft_model::{Error, UtcTime};
use firecraft_ports::fakes::{
    FakeClock, FakeLogSink, FakeRandom, FakeSigner, FakeSpawner, block_on,
};
use firecraft_ports::{
    BodyStream, BoxFuture, EgressPolicy, HttpClient, HttpRequest, HttpResponse, LocalListener,
    Logger, LoopbackListener, LoopbackStream, Opener, Url,
};
use firecraft_store::Fencing;
use firecraft_store::keeping::CredentialHome;
use firecraft_store::layout::RECORDS;
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::GooglePorts;
use crate::commands;
use crate::connections::NetworkPorts;
use crate::invocation::Event;
use crate::store_tests::{Source, about, new_source};
use crate::{CONFIRMATION_REQUIRED, Caller, Engine, Options, Ports, StorePorts};

const SUB: &str = "100000000000000000001";
const OTHER_SUB: &str = "100000000000000000002";
const ADDRESS: &str = "user@example.com";
const OTHER_ADDRESS: &str = "other@example.com";
const CLIENT_ID: &str = "123-standin.apps.googleusercontent.com";
const CLIENT_SECRET: &str = "standin-secret";

fn scopes_of(services: &[SignInService]) -> String {
    let mut scopes = vec![String::from("openid"), String::from("email")];
    for service in services {
        for scope in service.scopes() {
            if !scopes.iter().any(|known| known == scope) {
                scopes.push((*scope).to_owned());
            }
        }
    }
    scopes.join(" ")
}

fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut group = [0_u8; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let bits = u32::from(group[0]) << 16 | u32::from(group[1]) << 8 | u32::from(group[2]);
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[((bits >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

fn id_token(sub: &str, email: &str) -> String {
    let payload = format!(
        r#"{{"iss":"https://accounts.google.com","aud":"client.invalid","sub":"{sub}","email":"{email}","email_verified":true,"iat":1,"exp":2}}"#
    );
    format!(
        "eyJhbGciOiJSUzI1NiJ9.{}.not-a-signature",
        base64url(payload.as_bytes())
    )
}

// ----- the stand-in Google ---------------------------------------------------------------------

/// How the revocation endpoint answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Revoke {
    Confirms,
    Refuses,
    NeverAnswers,
}

#[derive(Clone, Debug)]
struct Received {
    host: String,
    path: String,
    body: String,
    headers: Vec<String>,
    /// How many credentials the store held when the request arrived.
    credentials_then: usize,
}

struct GoogleState {
    /// Who signs in on Google's page.
    sub: String,
    email: String,
    /// The scopes the exchange and the renewals grant.
    granted: String,
    /// The exchange gives a refresh token.
    gives_refresh_token: bool,
    /// The next renewal rotates the refresh token.
    rotates: bool,
    /// Renewals are answered `invalid_grant`.
    ends_grants: bool,
    revoke: Revoke,
    projects: Vec<String>,
    issued: u32,
    received: Vec<Received>,
}

#[derive(Clone)]
struct Google {
    state: Arc<Mutex<GoogleState>>,
    source: Source,
}

struct Body(Option<Vec<u8>>);

impl BodyStream for Body {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.0.take().filter(|chunk| !chunk.is_empty());
        Box::pin(async move { Ok(chunk) })
    }
}

fn response(status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        headers: Vec::new(),
        body: Box::new(Body(Some(body.as_bytes().to_vec()))),
    }
}

fn stored_in(source: &Source, family: &str) -> usize {
    let prefix = format!("{family}/");
    source
        .kv
        .entries(RECORDS)
        .iter()
        .filter(|(key, _)| key.starts_with(prefix.as_bytes()))
        .count()
}

impl Google {
    fn new(source: &Source) -> Self {
        Self {
            state: Arc::new(Mutex::new(GoogleState {
                sub: SUB.to_owned(),
                email: ADDRESS.to_owned(),
                granted: scopes_of(&[SignInService::Projects]),
                gives_refresh_token: true,
                rotates: false,
                ends_grants: false,
                revoke: Revoke::Confirms,
                projects: vec![String::from("demo-project"), String::from("demo-other")],
                issued: 0,
                received: Vec::new(),
            })),
            source: source.clone(),
        }
    }

    fn set(&self, change: impl FnOnce(&mut GoogleState)) {
        change(&mut self.state.lock().unwrap());
    }

    fn received(&self) -> Vec<Received> {
        self.state.lock().unwrap().received.clone()
    }

    fn to(&self, path: &str) -> Vec<Received> {
        self.received()
            .into_iter()
            .filter(|received| received.path == path)
            .collect()
    }

    /// The answer, or `None` for one that never comes.
    fn answer(&self, request: &HttpRequest) -> Option<HttpResponse> {
        let mut state = self.state.lock().unwrap();
        let url = request.url();
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let body = String::from_utf8_lossy(request.body()).into_owned();
        state.received.push(Received {
            host: host.clone(),
            path: path.clone(),
            body: body.clone(),
            headers: request
                .headers()
                .iter()
                .map(|header| header.name().to_owned())
                .collect(),
            credentials_then: stored_in(&self.source, "credentials"),
        });
        if host == "oauth2.googleapis.com" && path == "/revoke" {
            return match state.revoke {
                Revoke::Confirms => Some(response(200, "{}")),
                Revoke::Refuses => Some(response(400, r#"{"error":"invalid_token"}"#)),
                Revoke::NeverAnswers => None,
            };
        }
        if host == "oauth2.googleapis.com" && path == "/token" {
            state.issued += 1;
            let issued = state.issued;
            if body.contains("grant_type=authorization_code") {
                let refresh = if state.gives_refresh_token {
                    format!(r#","refresh_token":"synthetic-refresh-{issued}""#)
                } else {
                    String::new()
                };
                return Some(response(
                    200,
                    &format!(
                        r#"{{"access_token":"synthetic-access-{issued}","expires_in":3599,"token_type":"Bearer","scope":"{}"{refresh},"id_token":"{}"}}"#,
                        state.granted,
                        id_token(&state.sub, &state.email)
                    ),
                ));
            }
            if state.ends_grants {
                return Some(response(400, r#"{"error":"invalid_grant"}"#));
            }
            let rotated = if state.rotates {
                state.rotates = false;
                format!(r#","refresh_token":"synthetic-rotated-{issued}""#)
            } else {
                String::new()
            };
            return Some(response(
                200,
                &format!(
                    r#"{{"access_token":"synthetic-access-{issued}","expires_in":3599,"token_type":"Bearer","scope":"{}"{rotated}}}"#,
                    state.granted
                ),
            ));
        }
        if host == "firebase.googleapis.com" && path == "/v1beta1/projects" {
            let results: Vec<String> = state
                .projects
                .iter()
                .map(|id| {
                    format!(r#"{{"projectId":"{id}","displayName":"Name","state":"ACTIVE"}}"#)
                })
                .collect();
            return Some(response(
                200,
                &format!(r#"{{"results":[{}]}}"#, results.join(",")),
            ));
        }
        if host == "firebase.googleapis.com" {
            return Some(response(200, r#"{"projectNumber":"123456789012"}"#));
        }
        Some(response(200, "{}"))
    }
}

impl HttpClient for Google {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        match firecraft_ports::http::admit(&EgressPolicy::fixed(), &request) {
            Err(error) => Box::pin(async move { Err(error) }),
            Ok(_) => match self.answer(&request) {
                Some(answered) => Box::pin(async move { Ok(answered) }),
                None => Box::pin(std::future::pending()),
            },
        }
    }
}

// ----- the stand-in browser and listener -------------------------------------------------------

/// What the browser sends to the listener once Google's page is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Browsing {
    /// The redirect with a code.
    Answers,
    /// A request with another `state` first, then the redirect.
    HostileFirst,
    /// Nothing at all: the user never finishes.
    Silent,
}

struct Connection(Vec<u8>);

impl LoopbackStream for Connection {
    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let rest = self.0.split_off(max.min(self.0.len()));
        let chunk = std::mem::replace(&mut self.0, rest);
        Box::pin(async move { Ok((!chunk.is_empty()).then_some(chunk)) })
    }

    fn write(&mut self, _bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Default)]
struct BrowserState {
    pending: VecDeque<Vec<u8>>,
    bound: u32,
    dropped: u32,
    opened: Vec<Url>,
}

#[derive(Clone)]
struct Browser {
    state: Arc<Mutex<BrowserState>>,
    browsing: Arc<Mutex<Browsing>>,
}

struct Bound(Browser);

impl LoopbackListener for Bound {
    fn port(&self) -> u16 {
        52_000
    }

    fn accept(&mut self) -> BoxFuture<'_, Result<Box<dyn LoopbackStream>, Error>> {
        let next = self.0.state.lock().unwrap().pending.pop_front();
        match next {
            Some(bytes) => Box::pin(async move { Ok(Box::new(Connection(bytes)) as Box<_>) }),
            None => Box::pin(std::future::pending()),
        }
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().dropped += 1;
    }
}

impl LocalListener for Browser {
    fn bind(&self) -> BoxFuture<'_, Result<Box<dyn LoopbackListener>, Error>> {
        self.state.lock().unwrap().bound += 1;
        let bound = Bound(self.clone());
        Box::pin(async move { Ok(Box::new(bound) as Box<dyn LoopbackListener>) })
    }
}

fn get(query: &str) -> Vec<u8> {
    format!("GET /?{query} HTTP/1.1\r\nHost: 127.0.0.1:52000\r\nAccept: */*\r\n\r\n").into_bytes()
}

impl Opener for Browser {
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>> {
        let state = url
            .query_pairs()
            .find(|(name, _)| name == "state")
            .map(|(_, value)| value.into_owned())
            .unwrap();
        let mut browser = self.state.lock().unwrap();
        browser.opened.push(url.clone());
        let answer = get(&format!("state={state}&code=4%2Fsynthetic&scope=x"));
        match *self.browsing.lock().unwrap() {
            Browsing::Answers => browser.pending.push_back(answer),
            Browsing::HostileFirst => {
                browser.pending.push_back(get("state=another&code=stolen"));
                browser.pending.push_back(answer);
            }
            Browsing::Silent => {}
        }
        Box::pin(async { Ok(()) })
    }
}

impl Browser {
    fn new() -> Self {
        Self {
            state: Arc::default(),
            browsing: Arc::new(Mutex::new(Browsing::Answers)),
        }
    }

    fn browse(&self, browsing: Browsing) {
        *self.browsing.lock().unwrap() = browsing;
    }

    fn listeners_open(&self) -> u32 {
        let state = self.state.lock().unwrap();
        state.bound - state.dropped
    }

    fn opened(&self) -> usize {
        self.state.lock().unwrap().opened.len()
    }
}

// ----- the rig ---------------------------------------------------------------------------------

struct Rig {
    spawner: FakeSpawner,
    clock: FakeClock,
    source: Source,
    google: Google,
    browser: Browser,
    engine: Engine,
}

/// How an engine is made for a test.
struct Made {
    home: CredentialHome,
    sign_in_ports: bool,
}

const DESKTOP: Made = Made {
    home: CredentialHome::Vault,
    sign_in_ports: true,
};

fn rig_with(source: &Source, google: &Google, browser: &Browser, made: &Made) -> Rig {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock.clone())),
    };
    let store = StorePorts {
        source: Arc::new(source.clone()),
        random: Arc::new(FakeRandom::with_seed(9)),
        clock: Arc::new(clock.clone()),
        fencing: Fencing::Exclusive,
        credentials: made.home,
    };
    let network = NetworkPorts {
        http: Arc::new(google.clone()),
        signer: Arc::new(FakeSigner::new()),
        policy: EgressPolicy::fixed(),
        google: made.sign_in_ports.then(|| GooglePorts {
            listener: Arc::new(browser.clone()),
            opener: Arc::new(browser.clone()),
        }),
        gcloud: None,
        emulators: crate::connections::emulators::EmulatorReach::without_locators(
            firecraft_ports::PlatformKind::Desktop,
        ),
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
        clock,
        source: source.clone(),
        google: google.clone(),
        browser: browser.clone(),
    }
}

fn rig() -> Rig {
    let source = new_source();
    let google = Google::new(&source);
    rig_with(&source, &google, &Browser::new(), &DESKTOP)
}

impl Rig {
    /// The same store, Google and browser, as the next run of the program finds them.
    fn restarted(self) -> Self {
        let (source, google, browser) = (
            self.source.clone(),
            self.google.clone(),
            self.browser.clone(),
        );
        drop(self);
        rig_with(&source, &google, &browser, &DESKTOP)
    }

    fn run_confirmed(
        &self,
        id: &str,
        params: &Value,
        confirm: Option<&str>,
    ) -> Result<Value, Error> {
        let options = Options {
            confirm: confirm.map(str::to_owned),
        };
        let mut invocation = self
            .engine
            .by(Caller::Interface)
            .invoke_with(id, params, options);
        self.spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    }

    fn run(&self, id: &str, params: &Value) -> Result<Value, Error> {
        self.run_confirmed(id, params, None)
    }

    fn stored(&self, family: &str) -> usize {
        stored_in(&self.source, family)
    }

    fn snapshot(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        self.source.kv.entries(RECORDS)
    }

    fn set_client(&self) -> String {
        let saved = self
            .run(
                "connections.google_client.set",
                &json!({ "name": "Mine", "client_id": CLIENT_ID, "secret": CLIENT_SECRET }),
            )
            .unwrap();
        saved["client"]["id"].as_str().unwrap().to_owned()
    }

    /// Signs in a new account and keeps it; returns its credential's ID.
    fn keep_account(&self) -> String {
        let signed = self.run("connections.add_google", &json!({})).unwrap();
        assert_eq!(signed["outcome"], "decision_needed", "{signed}");
        let kept = self
            .run(
                "connections.answer_sign_in",
                &json!({ "decision": signed["decision"]["id"], "answer": "keep" }),
            )
            .unwrap();
        kept["account"]["id"].as_str().unwrap().to_owned()
    }

    fn accounts(&self) -> Vec<Value> {
        self.run("connections.google_account.list", &json!({}))
            .unwrap()["accounts"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn add_project(&self, account: &str, project: &str) -> Value {
        self.run(
            "connections.add_project",
            &json!({ "account": account, "project_id": project, "environment": "development" }),
        )
        .unwrap()
    }
}

fn code(result: Result<Value, Error>) -> &'static str {
    result.unwrap_err().code().as_str()
}

// ----- the clients -----------------------------------------------------------------------------

/// A client is saved from its file or typed, named, listed without its secret, and never
/// replaced or removed while an account uses it; the refusal counts the accounts (CON-129,
/// CON-133, SEC-001).
#[test]
fn a_client_in_use_is_neither_replaced_nor_removed() {
    covers!("CON-129", "CON-133", "SEC-001", "SEC-124");
    let rig = rig();
    let file = json!({ "installed": {
        "client_id": "456-file.apps.googleusercontent.com",
        "client_secret": "standin-file-secret",
        "redirect_uris": ["http://localhost"],
    }})
    .to_string();
    let from_file = rig
        .run(
            "connections.google_client.set",
            &json!({ "name": "From file", "file": file }),
        )
        .unwrap();
    assert_eq!(from_file["client"]["chooser_label"], "456-file");
    let client = rig.set_client();
    let listed = rig
        .run("connections.google_client.list", &json!({}))
        .unwrap();
    assert_eq!(listed["clients"].as_array().unwrap().len(), 2);
    let text = listed.to_string();
    assert!(!text.contains(CLIENT_SECRET) && !text.contains("standin-file-secret"));

    // Two clients: a sign-in names which.
    let refused = rig.run("connections.add_google", &json!({})).unwrap_err();
    assert_eq!(refused.fact("client_needed"), Some(true.into()));
    let signed = rig
        .run("connections.add_google", &json!({ "client": client }))
        .unwrap();
    rig.run(
        "connections.answer_sign_in",
        &json!({ "decision": signed["decision"]["id"], "answer": "keep" }),
    )
    .unwrap();

    let replaced = rig
        .run(
            "connections.google_client.set",
            &json!({ "name": "Again", "client_id": CLIENT_ID, "secret": "x", "client": client }),
        )
        .unwrap_err();
    assert_eq!(replaced.code(), super::CLIENT_IN_USE);
    assert_eq!(replaced.fact("accounts"), Some(1_u64.into()));
    let removed = rig
        .run_confirmed(
            "connections.google_client.remove",
            &json!({ "client": client }),
            Some("Mine"),
        )
        .unwrap_err();
    assert_eq!(removed.code(), super::CLIENT_IN_USE);

    // The other one goes, after its name is typed.
    let other = from_file["client"]["id"].as_str().unwrap();
    let unconfirmed = rig
        .run(
            "connections.google_client.remove",
            &json!({ "client": other }),
        )
        .unwrap_err();
    assert_eq!(unconfirmed.code(), CONFIRMATION_REQUIRED);
    assert_eq!(
        unconfirmed.fact("confirm_with"),
        Some(firecraft_model::text!("client_name").into())
    );
    rig.run_confirmed(
        "connections.google_client.remove",
        &json!({ "client": other }),
        Some("From file"),
    )
    .unwrap();
    assert_eq!(
        rig.run("connections.google_client.list", &json!({}))
            .unwrap()["clients"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// A client is a credential: never part of a settings export (CON-133, SEC-061).
#[test]
fn a_client_is_never_in_a_settings_export() {
    covers!("CON-133", "SEC-061", "LOC-041");
    let rig = rig();
    rig.set_client();
    let exported = rig.run("settings.export", &json!({})).unwrap().to_string();
    assert!(!exported.contains(CLIENT_ID), "{exported}");
    assert!(!exported.contains(CLIENT_SECRET));
}

/// A program without the sign-in ports refuses every Google command with "arrives later", and
/// lists no client and no account; a session keeps none (CON-001, SEC-076).
#[test]
fn a_program_without_sign_in_ports_refuses_and_lists_nothing() {
    covers!("CON-129", "CON-132");
    let source = new_source();
    let google = Google::new(&source);
    let web = rig_with(
        &source,
        &google,
        &Browser::new(),
        &Made {
            home: CredentialHome::Session,
            sign_in_ports: false,
        },
    );
    assert_eq!(
        code(web.run("connections.add_google", &json!({}))),
        super::ARRIVES_LATER.as_str()
    );
    assert_eq!(
        code(web.run(
            "connections.google_client.set",
            &json!({ "name": "Mine", "client_id": CLIENT_ID, "secret": CLIENT_SECRET }),
        )),
        super::ARRIVES_LATER.as_str()
    );
    assert!(web.accounts().is_empty());
    assert_eq!(
        web.run("connections.google_client.list", &json!({}))
            .unwrap()["clients"],
        json!([])
    );
    assert!(google.received().is_empty());
}

// ----- the sign-in and its decision ------------------------------------------------------------

/// A new account is saved only when the user keeps it; until then nothing is written and no
/// request uses its token. The command says that it waits for the browser (CON-080, CON-132).
#[test]
fn a_new_account_waits_for_the_users_answer_and_is_kept_only_then() {
    covers!("CON-080", "CON-132", "SEC-011", "SEC-012", "SEC-128");
    let rig = rig();
    rig.set_client();
    let before = rig.snapshot();
    let mut invocation = rig
        .engine
        .by(Caller::Interface)
        .invoke("connections.add_google", &json!({}));
    rig.spawner.run_until_stalled();
    let mut waited = false;
    let mut outcome = None;
    while let Some(event) = invocation.try_next() {
        match event {
            Event::PartialResult(value) => {
                waited |= value == json!({ "waiting_for_browser": true });
            }
            Event::Finished(value) => outcome = Some(value),
            _ => {}
        }
    }
    assert!(waited);
    let signed = outcome.unwrap();
    assert_eq!(signed["outcome"], "decision_needed");
    assert_eq!(signed["decision"]["asks"], "keep_new_account");
    assert_eq!(signed["decision"]["address"]["shown"], ADDRESS);
    assert_eq!(signed["decision"]["answers"], json!(["keep", "decline"]));
    assert_eq!(signed["unexpected_requests"], 0);
    assert_eq!(rig.browser.opened(), 1);
    assert_eq!(rig.browser.listeners_open(), 0);
    // Nothing is written, and only the exchange was sent.
    assert_eq!(rig.snapshot(), before);
    assert_eq!(rig.google.received().len(), 1);
    assert!(!signed.to_string().contains("synthetic-"));
    assert!(rig.accounts().is_empty());

    let kept = rig
        .run(
            "connections.answer_sign_in",
            &json!({ "decision": signed["decision"]["id"], "answer": "keep" }),
        )
        .unwrap();
    assert_eq!(kept["outcome"], "kept");
    assert_eq!(kept["account"]["lists_projects"], true);
    assert_eq!(kept["account"]["state"], json!({ "state": "ready" }));
    assert_eq!(rig.stored("credentials"), 2);
    let accounts = rig.accounts();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["address"]["shown"], ADDRESS);
    assert_eq!(accounts[0]["client"]["name"], "Mine");
    // The decision is gone with its answer.
    assert_eq!(
        code(rig.run(
            "connections.answer_sign_in",
            &json!({ "decision": signed["decision"]["id"], "answer": "keep" }),
        )),
        super::NO_DECISION.as_str()
    );
}

/// Declining drops the refresh token without revoking it, and names the Google Account page
/// (CON-132, KC-388).
#[test]
fn declining_drops_the_account_without_revoking() {
    covers!("CON-132", "CON-106");
    let rig = rig();
    rig.set_client();
    let signed = rig.run("connections.add_google", &json!({})).unwrap();
    let declined = rig
        .run(
            "connections.answer_sign_in",
            &json!({ "decision": signed["decision"]["id"], "answer": "decline" }),
        )
        .unwrap();
    assert_eq!(declined["outcome"], "declined");
    assert_eq!(declined["manual_page"], super::MANUAL_REVOCATION_PAGE);
    assert!(rig.google.to("/revoke").is_empty());
    assert_eq!(rig.stored("credentials"), 1);
    assert!(rig.accounts().is_empty());
}

/// A decision waits ten minutes at most; an answer that does not fit it leaves it waiting; a
/// new sign-in ends it (CON-132, CON-080).
#[test]
fn a_decision_ends_with_its_time_and_with_another_sign_in() {
    covers!("CON-132", "CON-080");
    let rig = rig();
    rig.set_client();
    let signed = rig.run("connections.add_google", &json!({})).unwrap();
    let decision = signed["decision"]["id"].clone();
    assert_eq!(
        code(rig.run(
            "connections.answer_sign_in",
            &json!({ "decision": decision, "answer": "replace" }),
        )),
        super::ANSWER_INVALID.as_str()
    );
    rig.clock
        .advance(super::DECISION_LIFETIME + Duration::from_secs(1));
    assert_eq!(
        code(rig.run(
            "connections.answer_sign_in",
            &json!({ "decision": decision, "answer": "keep" }),
        )),
        super::DECISION_EXPIRED.as_str()
    );
    let first = rig.run("connections.add_google", &json!({})).unwrap();
    rig.run("connections.add_google", &json!({})).unwrap();
    assert_eq!(
        code(rig.run(
            "connections.answer_sign_in",
            &json!({ "decision": first["decision"]["id"], "answer": "keep" }),
        )),
        super::NO_DECISION.as_str()
    );
    assert_eq!(rig.stored("credentials"), 1);
}

/// Cancelling a sign-in that waits for the browser closes its listener; a new sign-in ends the
/// one that waited (CON-080, ARC-037).
#[test]
fn cancelling_or_another_sign_in_closes_the_listener() {
    covers!("CON-080", "SEC-127");
    let rig = rig();
    rig.set_client();
    rig.browser.browse(Browsing::Silent);
    let invocation = rig
        .engine
        .by(Caller::Interface)
        .invoke("connections.add_google", &json!({}));
    rig.spawner.run_until_stalled();
    assert_eq!(rig.browser.listeners_open(), 1);
    invocation.cancel();
    rig.spawner.run_until_stalled();
    assert_eq!(rig.browser.listeners_open(), 0);

    let mut waiting = rig
        .engine
        .by(Caller::Interface)
        .invoke("connections.add_google", &json!({}));
    rig.spawner.run_until_stalled();
    rig.browser.browse(Browsing::Answers);
    let second = rig.run("connections.add_google", &json!({})).unwrap();
    assert_eq!(second["outcome"], "decision_needed");
    let first = block_on(waiting.outcome()).unwrap().unwrap_err();
    assert_eq!(first.code().as_str(), "auth.google.sign_in.cancelled");
    assert_eq!(rig.browser.listeners_open(), 0);
}

/// A request to the listener that is not Google's answer is counted and reported (SEC-127).
#[test]
fn a_hostile_browser_is_counted() {
    covers!("SEC-127");
    let rig = rig();
    rig.set_client();
    rig.browser.browse(Browsing::HostileFirst);
    let signed = rig.run("connections.add_google", &json!({})).unwrap();
    assert_eq!(signed["outcome"], "decision_needed");
    assert_eq!(signed["unexpected_requests"], 1);
}

/// Signing in again replaces the grant of the account held and keeps its connections; another
/// account is refused, naming both addresses (CON-130, CON-135, CON-101).
#[test]
fn signing_in_again_replaces_the_grant_and_another_account_is_refused() {
    covers!("CON-130", "CON-135", "CON-101", "CON-014");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let added = rig.add_project(&account, "demo-project");
    assert!(added["connection"]["id"].is_string(), "{added}");
    let again = rig
        .run("connections.add_google", &json!({ "account": account }))
        .unwrap();
    assert_eq!(again["outcome"], "replaced", "{again}");
    assert_eq!(again["account"]["connections"].as_array().unwrap().len(), 1);
    assert_eq!(rig.stored("credentials"), 2);
    // The login hint names the account held.
    let opened = rig
        .browser
        .state
        .lock()
        .unwrap()
        .opened
        .last()
        .cloned()
        .unwrap();
    assert!(
        opened
            .query_pairs()
            .any(|(name, value)| name == "login_hint" && value == SUB)
    );

    rig.google.set(|google| {
        google.sub = OTHER_SUB.to_owned();
        google.email = OTHER_ADDRESS.to_owned();
    });
    let other = rig
        .run("connections.add_google", &json!({ "account": account }))
        .unwrap();
    assert_eq!(other["outcome"], "different_account");
    assert_eq!(other["held"]["shown"], ADDRESS);
    assert_eq!(other["signed_in"]["shown"], OTHER_ADDRESS);
    assert_eq!(rig.stored("credentials"), 2);
}

/// A grant that would take services away asks; keeping the one held drops the new token
/// without revoking (CON-135).
#[test]
fn a_narrower_grant_asks_whether_to_replace_the_one_held() {
    covers!("CON-135", "CON-105");
    let rig = rig();
    rig.set_client();
    rig.google.set(|google| {
        google.granted = scopes_of(&[SignInService::Projects, SignInService::Firestore]);
    });
    let account = rig.keep_account();
    rig.google
        .set(|google| google.granted = scopes_of(&[SignInService::Projects]));
    let narrower = rig.run("connections.add_google", &json!({})).unwrap();
    assert_eq!(narrower["decision"]["asks"], "replace_or_keep");
    assert_eq!(narrower["decision"]["losing"], json!(["firestore"]));
    let kept = rig
        .run(
            "connections.answer_sign_in",
            &json!({ "decision": narrower["decision"]["id"], "answer": "keep_held" }),
        )
        .unwrap();
    assert_eq!(kept["outcome"], "kept_held");
    assert!(rig.google.to("/revoke").is_empty());
    let services = &rig.accounts()[0]["services"];
    assert!(
        services
            .as_array()
            .unwrap()
            .iter()
            .any(|service| { service["service"] == "firestore" && service["granted"] == true })
    );
    let again = rig.run("connections.add_google", &json!({})).unwrap();
    let replaced = rig
        .run(
            "connections.answer_sign_in",
            &json!({ "decision": again["decision"]["id"], "answer": "replace" }),
        )
        .unwrap();
    assert_eq!(replaced["outcome"], "replaced");
    assert_eq!(replaced["account"]["id"], account);
    assert!(
        replaced["account"]["services"]
            .as_array()
            .unwrap()
            .iter()
            .any(|service| { service["service"] == "firestore" && service["granted"] == false })
    );
}

/// One more scope is asked of the same account; an answer without a new refresh token keeps the
/// one stored and says the service is not granted (CON-105).
#[test]
fn granting_one_more_scope_replaces_the_grant_or_reports_it_not_granted() {
    covers!("CON-105", "CON-135");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    rig.google.set(|google| {
        google.granted = scopes_of(&[SignInService::Projects, SignInService::Firestore]);
    });
    let granted = rig
        .run(
            "connections.grant_scopes",
            &json!({ "account": account, "service": "firestore" }),
        )
        .unwrap();
    assert_eq!(granted["outcome"], "replaced", "{granted}");
    let opened = rig
        .browser
        .state
        .lock()
        .unwrap()
        .opened
        .last()
        .cloned()
        .unwrap();
    let scope = opened
        .query_pairs()
        .find(|(name, _)| name == "scope")
        .map(|(_, value)| value.into_owned())
        .unwrap();
    assert!(scope.contains("datastore") && scope.contains("firebase.readonly"));

    rig.google.set(|google| google.gives_refresh_token = false);
    let refused = rig
        .run(
            "connections.grant_scopes",
            &json!({ "account": account, "service": "authentication" }),
        )
        .unwrap();
    assert_eq!(refused["outcome"], "not_granted");
    assert_eq!(refused["service"], "authentication");
    assert_eq!(rig.stored("credentials"), 2);
}

// ----- the scopes, the listing and the renewal -------------------------------------------------

/// The projects of an account are listed through its own entry, with no quota project; the
/// listing stores nothing, and marks the projects already added (CON-024, UX-363).
#[test]
fn listing_an_accounts_projects_stores_nothing() {
    covers!("CON-024", "CON-110", "UX-363");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    rig.add_project(&account, "demo-project");
    let before = rig.snapshot();
    let listed = rig
        .run("projects.list", &json!({ "account": account }))
        .unwrap();
    assert_eq!(rig.snapshot(), before);
    let projects = listed["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 2);
    assert_eq!(projects[0]["added"], true);
    assert_eq!(projects[1]["added"], false);
    assert_eq!(listed["scope_not_granted"], false);
    let listings = rig.google.to("/v1beta1/projects");
    assert!(!listings.is_empty());
    for listing in listings {
        assert!(
            !listing
                .headers
                .iter()
                .any(|name| name == "x-goog-user-project")
        );
    }
}

/// Without `firebase.readonly` nothing is sent, and the answer says so; a probe whose scope was
/// not granted reports "not granted" with the grant as its remedy (CON-105).
#[test]
fn scopes_are_read_never_assumed() {
    covers!("CON-105", "CON-002");
    let rig = rig();
    rig.set_client();
    rig.google
        .set(|google| google.granted = String::from("openid email"));
    let bare = rig.keep_account();
    let sent = rig.google.received().len();
    let listed = rig
        .run("projects.list", &json!({ "account": bare }))
        .unwrap();
    assert_eq!(listed["scope_not_granted"], true);
    assert_eq!(rig.google.received().len(), sent);
    rig.run_confirmed(
        "connections.remove_credential",
        &json!({ "account": bare }),
        Some(ADDRESS),
    )
    .unwrap();

    rig.google
        .set(|google| google.granted = scopes_of(&[SignInService::Projects]));
    let account = rig.keep_account();
    let renewals = rig.google.to("/token").len();
    let added = rig.add_project(&account, "demo-project");
    // One renewal, for the scope granted; none is asked for the scopes that were not.
    assert_eq!(rig.google.to("/token").len(), renewals + 1);
    let services = added["test"]["services"].as_array().unwrap();
    let firestore = services
        .iter()
        .find(|service| service["service"] == "firestore")
        .unwrap();
    assert_eq!(firestore["outcome"], "not_granted", "{firestore}");
    assert_eq!(firestore["remedy"]["kind"], "grant_scope");
    assert!(
        rig.google
            .received()
            .iter()
            .all(|received| received.host != "firestore.googleapis.com")
    );
}

/// A renewal that rotates the refresh token stores the new one, and the next run renews with it
/// (CON-135, SEC-005).
#[test]
fn a_rotated_refresh_token_is_stored_and_used_after_a_restart() {
    covers!("CON-135", "SEC-005", "CON-050");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    rig.google.set(|google| google.rotates = true);
    rig.run("projects.list", &json!({ "account": account }))
        .unwrap();
    let renewals = rig.google.to("/token");
    let rotated = format!("synthetic-rotated-{}", renewals.len());
    let rig = rig.restarted();
    rig.run("projects.list", &json!({ "account": account }))
        .unwrap();
    let last = rig.google.to("/token").pop().unwrap();
    assert!(
        last.body.contains(&format!("refresh_token={rotated}")),
        "{}",
        last.body
    );
    // The secrets go only to the token endpoint.
    for received in rig.google.received() {
        if received.path != "/token" {
            assert!(!received.body.contains("synthetic-"));
        }
    }
}

/// Google ending the grant puts the account into "needs attention" with signing in again as the
/// next step (CON-130).
#[test]
fn an_ended_grant_needs_the_user_to_sign_in_again() {
    covers!("CON-130", "CON-053");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    rig.add_project(&account, "demo-project");
    rig.google.set(|google| google.ends_grants = true);
    let rig = rig.restarted();
    let listed = rig.run("projects.list", &json!({ "account": account }));
    assert!(listed.is_err());
    let accounts = rig.accounts();
    assert_eq!(accounts[0]["state"]["state"], "needs_attention");
    assert_eq!(accounts[0]["state"]["next"], "sign_in_again");
}

// ----- signing out -----------------------------------------------------------------------------

/// Signing out revokes first, with ten seconds to answer, and deletes the credential and its
/// connections whatever the answer; an unconfirmed revocation names the Google Account page
/// (CON-106, CON-109, SEC-007).
#[test]
fn signing_out_revokes_first_then_deletes_whatever_the_answer() {
    covers!("CON-106", "CON-109", "SEC-007", "SEC-124");
    for revoke in [Revoke::Confirms, Revoke::Refuses, Revoke::NeverAnswers] {
        let rig = rig();
        rig.set_client();
        rig.google.set(|google| google.revoke = revoke);
        let account = rig.keep_account();
        let connection = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
        let asked = rig
            .run(
                "connections.remove_credential",
                &json!({ "account": account }),
            )
            .unwrap_err();
        assert_eq!(asked.code(), CONFIRMATION_REQUIRED);
        assert_eq!(
            asked.fact("confirm_with"),
            Some(firecraft_model::text!("account_address").into())
        );
        assert_eq!(asked.fact("connections"), Some(1_u64.into()));
        assert_eq!(asked.fact("revokes"), Some(true.into()));
        assert_eq!(asked.fact("other_credentials"), Some(0_u64.into()));

        let options = Options::default().confirmed(ADDRESS);
        let mut invocation = rig.engine.by(Caller::Interface).invoke_with(
            "connections.remove_credential",
            &json!({ "account": account }),
            options,
        );
        rig.spawner.run_until_stalled();
        if revoke == Revoke::NeverAnswers {
            assert!(!invocation.is_ended());
            assert_eq!(rig.clock.nearest_sleeper(), Some(Duration::from_secs(10)));
            rig.clock.advance(Duration::from_secs(10));
            rig.spawner.run_until_stalled();
        }
        let out = block_on(invocation.outcome()).unwrap().unwrap();
        let revocations = rig.google.to("/revoke");
        assert_eq!(revocations.len(), 1);
        // Revoked while the credential was still kept.
        assert_eq!(revocations[0].credentials_then, 2);
        assert!(revocations[0].body.starts_with("token=synthetic-refresh-"));
        let expected = if revoke == Revoke::Confirms {
            "confirmed"
        } else {
            "not_confirmed"
        };
        assert_eq!(out["revocation"], expected, "{revoke:?}");
        assert_eq!(out["manual_page"].is_string(), revoke != Revoke::Confirms);
        assert_eq!(out["removed"], json!([connection]));
        assert_eq!(rig.stored("credentials"), 1);
        assert_eq!(rig.stored("connections"), 0);
        assert!(rig.accounts().is_empty());
    }
}

/// An account whose grant Google already ended is deleted without revoking (CON-106).
#[test]
fn an_ended_grant_is_signed_out_without_revoking() {
    covers!("CON-106");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    rig.google.set(|google| google.ends_grants = true);
    let rig = rig.restarted();
    let _ = rig.run("projects.list", &json!({ "account": account }));
    let out = rig
        .run_confirmed(
            "connections.remove_credential",
            &json!({ "account": account }),
            Some(ADDRESS),
        )
        .unwrap();
    assert_eq!(out["revocation"], "already_ended_by_google");
    assert!(rig.google.to("/revoke").is_empty());
    assert_eq!(rig.stored("credentials"), 1);
}

/// Only signing out revokes: removing an account's connection, replacing its grant or declining
/// a sign-in sends nothing to the revocation endpoint (CON-106, CON-132).
#[test]
fn nothing_but_signing_out_revokes() {
    covers!("CON-106", "CON-132", "CON-135");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let connection = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
    rig.run("connections.add_google", &json!({ "account": account }))
        .unwrap();
    rig.run_confirmed(
        "connections.remove",
        &json!({ "connection": connection }),
        Some("demo-project"),
    )
    .unwrap();
    assert_eq!(rig.stored("credentials"), 2);
    assert!(rig.google.to("/revoke").is_empty());
}

/// A sign-in needs the vault: in a session nothing is kept (SEC-076).
#[test]
fn a_session_refuses_a_sign_in() {
    covers!("CON-132");
    let source = new_source();
    let google = Google::new(&source);
    let session = rig_with(
        &source,
        &google,
        &Browser::new(),
        &Made {
            home: CredentialHome::Session,
            sign_in_ports: true,
        },
    );
    assert_eq!(
        code(session.run("connections.add_google", &json!({}))),
        firecraft_store::keeping::SIGN_IN_NEEDS_VAULT.as_str()
    );
    assert!(google.received().is_empty());
}
