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
use firecraft_model::{Category, Error, UtcTime};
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
use firecraft_store::records::CredentialRecord;
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::GooglePorts;
use crate::commands;
use crate::commands::connections::edit::NotGiven;
use crate::connections::NetworkPorts;
use crate::connections::view::{QuotaProject, Tag};
use crate::invocation::Event;
use crate::store_tests::{Source, about, new_source};
use crate::{
    CONFIRMATION_REQUIRED, Caller, Engine, Given, Going, LeadsTo, Options, Ports, StatedChange,
    StorePorts,
};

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

/// What a renewal gets when Google neither gives a token nor refuses one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoRenewal {
    TimesOut,
    Status(u16),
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
    /// Renewals are answered only once the gate is released.
    holds_renewals: bool,
    /// The exchange of a sign-in's code is answered only once the gate is released.
    holds_exchange: bool,
    /// What the services of a project answer waits for the gate too.
    holds_services: bool,
    /// Renewals with this client secret are answered `invalid_client`: the client was deleted
    /// or its secret reset in Google Cloud.
    refused_secret: Option<String>,
    /// This many more renewals are answered with a token, and `invalid_grant` after them.
    grant_lasts: Option<u32>,
    /// How a renewal ends without an answer to it: by the time limit, or with this status.
    no_renewal: Option<NoRenewal>,
    revoke: Revoke,
    projects: Vec<String>,
    /// The display name of every project, as JSON text.
    display_name: String,
    issued: u32,
    /// The status every service of a project answers with.
    services_answer: u16,
    /// Nothing is answered.
    unreachable: bool,
    /// Whether every API of a project is disabled.
    disabled: bool,
    received: Vec<Received>,
}

#[derive(Clone)]
struct Google {
    state: Arc<Mutex<GoogleState>>,
    source: Source,
    /// Renewals wait here, answered, until the test releases them.
    gate: Gate,
}

/// Where answers wait until the test lets them go.
#[derive(Clone, Default)]
struct Gate(Arc<Mutex<(bool, Vec<std::task::Waker>)>>);

impl Gate {
    fn wait(&self) -> impl std::future::Future<Output = ()> + Send + use<> {
        let gate = self.clone();
        std::future::poll_fn(move |context| {
            let mut state = gate.0.lock().unwrap();
            if state.0 {
                std::task::Poll::Ready(())
            } else {
                state.1.push(context.waker().clone());
                std::task::Poll::Pending
            }
        })
    }

    fn release(&self) {
        let wakers = {
            let mut state = self.0.lock().unwrap();
            state.0 = true;
            std::mem::take(&mut state.1)
        };
        for waker in wakers {
            waker.wake();
        }
    }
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
                holds_renewals: false,
                holds_exchange: false,
                holds_services: false,
                refused_secret: None,
                grant_lasts: None,
                no_renewal: None,
                revoke: Revoke::Confirms,
                projects: vec![String::from("demo-project"), String::from("demo-other")],
                display_name: String::from("Name"),
                issued: 0,
                services_answer: 200,
                unreachable: false,
                disabled: false,
                received: Vec::new(),
            })),
            source: source.clone(),
            gate: Gate::default(),
        }
    }

    /// Whether `request` is one that waits for the gate.
    fn holds(&self, request: &HttpRequest) -> bool {
        let state = self.state.lock().unwrap();
        if request.url().host_str() != Some("oauth2.googleapis.com") {
            return state.holds_services;
        }
        let body = String::from_utf8_lossy(request.body());
        request.url().path() == "/token"
            && (state.holds_renewals && body.contains("grant_type=refresh_token")
                || state.holds_exchange && body.contains("grant_type=authorization_code"))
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
            if let Some(NoRenewal::Status(status)) = state.no_renewal {
                return Some(response(status, "{}"));
            }
            if let Some(left) = &mut state.grant_lasts {
                match left.checked_sub(1) {
                    Some(fewer) => *left = fewer,
                    None => state.ends_grants = true,
                }
            }
            if state.ends_grants {
                return Some(response(400, r#"{"error":"invalid_grant"}"#));
            }
            if state.refused_secret.as_ref().is_some_and(|secret| {
                body.split('&')
                    .any(|pair| pair == format!("client_secret={secret}"))
            }) {
                return Some(response(401, r#"{"error":"invalid_client"}"#));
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
            let name = state.display_name.clone();
            let results: Vec<String> = state
                .projects
                .iter()
                .map(|id| {
                    format!(r#"{{"projectId":"{id}","displayName":"{name}","state":"ACTIVE"}}"#)
                })
                .collect();
            return Some(response(
                200,
                &format!(r#"{{"results":[{}]}}"#, results.join(",")),
            ));
        }
        if state.disabled {
            let body = json!({ "error": {
                "code": 403, "status": "PERMISSION_DENIED", "message": "The API is disabled.",
                "details": [{
                    "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                    "reason": "SERVICE_DISABLED", "domain": "googleapis.com",
                    "metadata": { "consumer": "projects/demo-project", "service": host },
                }],
            }});
            return Some(response(403, &body.to_string()));
        }
        if state.services_answer != 200 {
            return Some(response(state.services_answer, "{}"));
        }
        if host == "firebase.googleapis.com" {
            return Some(response(
                200,
                r#"{"projectId":"demo-project","projectNumber":"123456789012"}"#,
            ));
        }
        Some(response(200, "{}"))
    }
}

impl HttpClient for Google {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        match firecraft_ports::http::admit(&EgressPolicy::fixed(), &request) {
            Err(error) => Box::pin(async move { Err(error) }),
            Ok(_) if self.state.lock().unwrap().unreachable => {
                let code = firecraft_model::error_code!("network.connect");
                Box::pin(async move { Err(Error::new(Category::Network, code)) })
            }
            Ok(_)
                if self.state.lock().unwrap().no_renewal == Some(NoRenewal::TimesOut)
                    && request.url().path() == "/token" =>
            {
                let code = firecraft_model::error_code!("network.timeout");
                Box::pin(async move { Err(Error::new(Category::Network, code)) })
            }
            Ok(_) => {
                let held = self.holds(&request).then(|| self.gate.wait());
                match self.answer(&request) {
                    Some(answered) => Box::pin(async move {
                        if let Some(held) = held {
                            held.await;
                        }
                        Ok(answered)
                    }),
                    None => Box::pin(std::future::pending()),
                }
            }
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
    /// Google's page answers with an error code that holds a control character.
    HostileError,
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
            Browsing::HostileError => {
                browser.pending.push_back(get(&format!(
                    "state={state}&error=access%07denied%E2%80%AE"
                )));
            }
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
    fencing: Fencing,
    sign_in_ports: bool,
}

const DESKTOP: Made = Made {
    home: CredentialHome::Vault,
    fencing: Fencing::Exclusive,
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
        fencing: made.fencing,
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

/// The store of `source`, opened outside the engine, as another run of the program would.
fn outside(source: &Source) -> firecraft_store::Store {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(3)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(firecraft_store::Store::open(
        ports,
        &firecraft_store::M1_FAMILIES,
        Fencing::Exclusive,
    ))
    .unwrap()
    .unwrap()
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

    /// The same, after the user deleted the credentials the store cannot read (LOC-015).
    fn with_unreadable_deleted(self) -> Self {
        let (source, google, browser) = (
            self.source.clone(),
            self.google.clone(),
            self.browser.clone(),
        );
        drop(self);
        let mut store = outside(&source);
        block_on(async {
            let unreadable = store
                .unreadable::<firecraft_store::records::Credentials>()
                .await
                .unwrap();
            assert_eq!(unreadable.len(), 1);
            for record in &unreadable {
                store
                    .delete_unreadable::<firecraft_store::records::Credentials>(record)
                    .await
                    .unwrap();
            }
        })
        .unwrap();
        drop(store);
        rig_with(&source, &google, &browser, &DESKTOP)
    }

    /// The same, after the Google sign-in `id` was rewritten with `change`, as an earlier build
    /// may have written it.
    fn with_sign_in_rewritten(
        self,
        id: &str,
        change: impl FnOnce(&mut firecraft_store::records::GoogleSignInRecord),
    ) -> Self {
        let (source, google, browser) = (
            self.source.clone(),
            self.google.clone(),
            self.browser.clone(),
        );
        drop(self);
        let mut store = outside(&source);
        let keeper = firecraft_store::keeping::Keeper::new(&store, CredentialHome::Vault).unwrap();
        let id = firecraft_store::records::RecordId::parse(id).unwrap();
        block_on(async {
            let Some(firecraft_store::records::CredentialRecord::GoogleSignIn(mut sign_in)) =
                keeper.credential(&store, &id).await.unwrap()
            else {
                panic!("not a sign-in");
            };
            change(&mut sign_in);
            let _written = keeper
                .keep_credential(
                    &mut store,
                    firecraft_store::records::CredentialRecord::GoogleSignIn(sign_in),
                )
                .await
                .unwrap();
        })
        .unwrap();
        drop(store);
        rig_with(&source, &google, &browser, &DESKTOP)
    }

    fn run_confirmed(
        &self,
        id: &str,
        params: &Value,
        confirm: Option<&str>,
    ) -> Result<Value, Error> {
        let mut invocation = self.start(id, params, confirm);
        self.spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    }

    /// Starts `id` as the interface does, and leaves it running.
    fn start(&self, id: &str, params: &Value, confirm: Option<&str>) -> crate::Invocation<Value> {
        let options = Options {
            confirm: confirm.map(str::to_owned),
        };
        self.engine
            .by(Caller::Interface)
            .invoke_with(id, params, options)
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
            &json!({ "name": "Again", "client_id": "789-other.apps.googleusercontent.com", "secret": "x", "client": client }),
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
        unconfirmed.fact("confirm_with").unwrap().to_string(),
        "[client_name]"
    );
    assert_eq!(unconfirmed.fact("deletes_premigration_copy"), None);
    // A copy kept before a migration may hold the client: the statement says that it goes, and
    // it goes with the client (LOC-073).
    block_on(firecraft_ports::KvStore::make_backup(&rig.source.kv, None))
        .unwrap()
        .unwrap();
    let unconfirmed = rig
        .run(
            "connections.google_client.remove",
            &json!({ "client": other }),
        )
        .unwrap_err();
    assert_eq!(
        unconfirmed.fact("deletes_premigration_copy"),
        Some(true.into())
    );
    rig.run_confirmed(
        "connections.google_client.remove",
        &json!({ "client": other }),
        Some("From file"),
    )
    .unwrap();
    assert_eq!(
        block_on(firecraft_ports::KvStore::has_backup(&rig.source.kv)),
        Some(Ok(false))
    );
    assert_eq!(
        rig.run("connections.google_client.list", &json!({}))
            .unwrap()["clients"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// A client is checked as saving it would check it, and the check answers the client ID in full
/// and the chooser's label, saves nothing and sends nothing (CON-129, SEC-061).
#[test]
fn a_client_is_checked_without_being_saved() {
    covers!("CON-129", "CON-133", "SEC-061");
    let rig = rig();
    let before = rig.snapshot();
    let file = json!({ "installed": {
        "client_id": "456-file.apps.googleusercontent.com",
        "client_secret": "standin-file-secret",
    }})
    .to_string();
    let checked = rig
        .run("connections.google_client.check", &json!({ "file": file }))
        .unwrap();
    assert_eq!(
        checked,
        json!({
            "client_id": "456-file.apps.googleusercontent.com",
            "chooser_label": "456-file",
        })
    );
    let typed = rig
        .run(
            "connections.google_client.check",
            &json!({ "name": "Mine", "client_id": CLIENT_ID, "secret": CLIENT_SECRET }),
        )
        .unwrap();
    assert_eq!(typed["client_id"], CLIENT_ID);
    assert!(!typed.to_string().contains(CLIENT_SECRET));

    // Every refusal of saving is the check's too.
    let refused = [
        json!({ "name": " ", "client_id": CLIENT_ID, "secret": CLIENT_SECRET }),
        json!({ "name": "Mine", "file": json!({ "web": { "client_id": CLIENT_ID, "client_secret": "s" } }).to_string() }),
        json!({ "name": "Mine", "file": json!({ "type": "service_account" }).to_string() }),
        json!({ "name": "Mine", "file": json!({ "installed": { "client_id": CLIENT_ID } }).to_string() }),
        json!({ "name": "Mine", "file": "{\"installed\": " }),
        json!({ "name": "Mine", "client_id": "not an id", "secret": CLIENT_SECRET }),
        json!({ "name": "Mine", "client_id": CLIENT_ID, "secret": "has space" }),
        json!({ "name": "Mine", "client_id": CLIENT_ID }),
    ];
    for params in &refused {
        let saved = rig
            .run("connections.google_client.set", params)
            .unwrap_err();
        let checked = rig
            .run("connections.google_client.check", params)
            .unwrap_err();
        assert_eq!(checked.code(), saved.code(), "{params}");
        assert_eq!(checked.to_string(), saved.to_string(), "{params}");
    }
    assert_eq!(rig.snapshot(), before);
    assert!(rig.google.received().is_empty());
    assert_eq!(rig.browser.opened(), 0);
}

/// The keys of the store's records.
fn keys(rig: &Rig) -> Vec<Vec<u8>> {
    rig.snapshot().into_iter().map(|(key, _)| key).collect()
}

/// An account's client that Google refused, or that is gone, is supplied again under the same
/// client ID: the account keeps its grant and its connections, the next renewal uses the new
/// secret, and another client ID is refused as before (CON-133, CON-130).
#[test]
fn an_accounts_client_is_supplied_again() {
    covers!("CON-133", "CON-130", "SEC-007");
    let rig = rig();
    let before = keys(&rig);
    let client = rig.set_client();
    // The client's record is the one the save wrote.
    let client_key = keys(&rig)
        .into_iter()
        .find(|key| key.starts_with(b"credentials/") && !before.contains(key))
        .unwrap();
    let account = rig.keep_account();
    let connection = rig.add_project(&account, "demo-project")["connection"]["id"].clone();

    // Google refuses the client: the account needs it supplied again.
    rig.google
        .set(|google| google.refused_secret = Some(CLIENT_SECRET.to_owned()));
    let rig = rig.restarted();
    let _ = rig.run("projects.list", &json!({ "account": account }));
    assert_eq!(rig.accounts()[0]["state"]["next"], "supply_client");
    let other = rig
        .run(
            "connections.google_client.set",
            &json!({ "name": "Other", "client_id": "789-other.apps.googleusercontent.com",
                     "secret": "standin-other", "client": client }),
        )
        .unwrap_err();
    assert_eq!(other.code(), super::CLIENT_IN_USE);
    let again = rig
        .run(
            "connections.google_client.set",
            &json!({ "name": "Mine again", "client_id": CLIENT_ID,
                     "secret": "standin-secret-2", "client": client }),
        )
        .unwrap();
    assert_eq!(again["client"]["id"], client.as_str());
    assert_eq!(again["client"]["accounts"][0]["id"], account.as_str());
    let accounts = rig.accounts();
    assert_eq!(accounts[0]["id"], account.as_str());
    assert_eq!(accounts[0]["state"]["state"], "ready");
    assert_eq!(accounts[0]["connections"], json!([connection]));
    let listed = rig
        .run("projects.list", &json!({ "account": account }))
        .unwrap();
    assert_eq!(listed["projects"].as_array().unwrap().len(), 2, "{listed}");
    let renewals = rig.google.to("/token");
    assert!(
        renewals
            .last()
            .unwrap()
            .body
            .contains("client_secret=standin-secret-2")
    );
    assert_eq!(rig.stored("credentials"), 2);

    // The client's record cannot be read any more: the store keeps it until the user deletes
    // it (LOC-015), and then the client is gone. It is supplied again only as the same client.
    let mut sealed = rig
        .snapshot()
        .into_iter()
        .find(|(key, _)| *key == client_key)
        .unwrap()
        .1;
    *sealed.last_mut().unwrap() ^= 1;
    rig.source.kv.tamper(RECORDS, client_key, sealed);
    let rig = rig.restarted();
    assert_eq!(rig.accounts()[0]["state"]["next"], "supply_client");
    let unreadable = rig.snapshot();
    let kept = rig
        .run(
            "connections.google_client.set",
            &json!({ "name": "Mine", "client_id": CLIENT_ID,
                     "secret": "standin-secret-3", "client": client }),
        )
        .unwrap_err();
    assert_eq!(kept.code().as_str(), "store.record.unreadable");
    assert_eq!(rig.snapshot(), unreadable);
    let rig = rig.with_unreadable_deleted();
    let gone = rig.snapshot();
    assert_eq!(rig.accounts()[0]["state"]["next"], "supply_client");
    let other = rig
        .run(
            "connections.google_client.set",
            &json!({ "name": "Other", "client_id": "789-other.apps.googleusercontent.com",
                     "secret": "standin-other", "client": client }),
        )
        .unwrap_err();
    assert_eq!(other.code(), super::NO_SUCH_CLIENT);
    assert_eq!(rig.snapshot(), gone);
    rig.run(
        "connections.google_client.set",
        &json!({ "name": "Mine", "client_id": CLIENT_ID,
                 "secret": "standin-secret-3", "client": client }),
    )
    .unwrap();
    assert_eq!(rig.accounts()[0]["state"]["state"], "ready");
    assert_eq!(rig.stored("credentials"), 2);
    assert_eq!(rig.stored("connections"), 1);
    rig.run("projects.list", &json!({ "account": account }))
        .unwrap();
    assert!(
        rig.google
            .to("/token")
            .last()
            .unwrap()
            .body
            .contains("client_secret=standin-secret-3")
    );

    // A client ID that no client and no account has is still unknown.
    let unknown = rig
        .run(
            "connections.google_client.set",
            &json!({ "name": "None", "client_id": CLIENT_ID, "secret": "s",
                     "client": "99999999-0000-4000-8000-000000000001" }),
        )
        .unwrap_err();
    assert_eq!(unknown.code(), super::NO_SUCH_CLIENT);
}

/// The client ID of a client that no test account was signed in with.
const THIRD_CLIENT_ID: &str = "789-other.apps.googleusercontent.com";

/// Saves the client with `client_id` in the place of `client`.
fn supply(rig: &Rig, client: &str, client_id: &str) -> Result<Value, Error> {
    rig.run(
        "connections.google_client.set",
        &json!({ "name": "Mine", "client_id": client_id, "secret": "standin-other",
                 "client": client }),
    )
}

/// An account renews only with the client it was signed in with. Another client in that one's place
/// is not sent its refresh token: the account says that its client must be supplied, and works again
/// when it was (CON-133).
#[test]
fn a_client_in_the_place_of_the_accounts_own_is_not_used() {
    covers!("CON-133");
    let rig = rig();
    let client = rig.set_client();
    let account = rig.keep_account();
    let rig = rig.with_sign_in_rewritten(&account, |sign_in| {
        sign_in.client_id = THIRD_CLIENT_ID.to_owned();
    });
    let sent = rig.google.to("/token").len();
    let listed = rig.run("projects.list", &json!({ "account": account }));
    assert!(listed.is_err());
    assert_eq!(rig.google.to("/token").len(), sent, "nothing was renewed");
    assert_eq!(rig.accounts()[0]["state"]["next"], "supply_client");
    let again = rig.run("connections.add_google", &json!({ "account": account }));
    assert_eq!(code(again), super::CLIENT_MISSING.as_str());

    // Neither that client nor a third one can be supplied for it, its own can.
    let third = supply(&rig, &client, "555-third.apps.googleusercontent.com");
    assert_eq!(code(third), super::CLIENT_IN_USE.as_str());
    supply(&rig, &client, THIRD_CLIENT_ID).unwrap();
    assert_eq!(rig.accounts()[0]["state"]["state"], "ready");
    rig.run("projects.list", &json!({ "account": account }))
        .unwrap();
    let renewal = rig.google.to("/token").last().unwrap().body.clone();
    assert!(renewal.contains(&format!("client_id={THIRD_CLIENT_ID}")));
}

/// An account saved before the ID of its client was kept with it renews with the client it names
/// (CON-133).
#[test]
fn an_account_that_does_not_say_its_client_id_renews_with_the_client_it_names() {
    covers!("CON-133");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let rig = rig.with_sign_in_rewritten(&account, |sign_in| sign_in.client_id.clear());
    let sent = rig.google.to("/token").len();
    rig.run("projects.list", &json!({ "account": account }))
        .unwrap();
    assert!(rig.google.to("/token").len() > sent, "it renewed");
    assert_eq!(rig.accounts()[0]["state"]["state"], "ready");
}

/// Two accounts name one client but were signed in with different ones. Only the client that is kept
/// can be supplied again, so that the account that works goes on working (CON-133).
#[test]
fn a_client_that_one_of_its_accounts_works_with_is_not_replaced_for_another() {
    covers!("CON-133");
    let rig = rig();
    let client = rig.set_client();
    let stranded = rig.keep_account();
    rig.google.set(|google| {
        google.sub = OTHER_SUB.to_owned();
        google.email = OTHER_ADDRESS.to_owned();
    });
    let works = rig.keep_account();
    let rig = rig.with_sign_in_rewritten(&stranded, |sign_in| {
        sign_in.client_id = THIRD_CLIENT_ID.to_owned();
    });
    let refused = supply(&rig, &client, THIRD_CLIENT_ID);
    assert_eq!(code(refused), super::CLIENT_IN_USE.as_str());
    supply(&rig, &client, CLIENT_ID).unwrap();
    rig.run("projects.list", &json!({ "account": works }))
        .unwrap();
    for account in rig.accounts() {
        if account["id"] == works.as_str() {
            assert_eq!(account["state"]["state"], "ready");
        } else {
            assert_eq!(account["state"]["next"], "supply_client");
        }
    }
}

/// The client of an account that waits for the user's answer is used by no account yet, so it can be
/// removed or replaced. The account is not kept then: nothing could renew its access (CON-132,
/// CON-133).
#[test]
fn a_new_account_is_not_kept_without_its_client() {
    covers!("CON-132", "CON-133");
    for replaced in [true, false] {
        let rig = rig();
        let client = rig.set_client();
        let signed = rig.run("connections.add_google", &json!({})).unwrap();
        if replaced {
            supply(&rig, &client, THIRD_CLIENT_ID).unwrap();
        } else {
            let params = json!({ "client": client });
            rig.run_confirmed("connections.google_client.remove", &params, Some("Mine"))
                .unwrap();
        }
        let answered = rig.run(
            "connections.answer_sign_in",
            &json!({ "decision": signed["decision"]["id"], "answer": "keep" }),
        );
        assert_eq!(code(answered), super::CLIENT_MISSING.as_str(), "{replaced}");
        assert!(rig.accounts().is_empty(), "{replaced}");
        assert_eq!(rig.stored("credentials"), usize::from(replaced));
    }
}

/// Each service carries its scopes by name, from the engine's own scope table, wherever the
/// engine says what a service was granted, and before any sign-in (CON-105).
#[test]
fn each_service_names_its_scopes() {
    covers!("CON-105");
    let listed: Vec<super::ServiceName> = SignInService::ALL
        .into_iter()
        .map(super::ServiceName::from)
        .collect();
    assert_eq!(listed, super::ServiceName::ALL);
    let firestore = super::ServiceName::Firestore.scopes();
    assert!(
        firestore
            .iter()
            .any(|scope| scope.ends_with("/auth/datastore")),
        "{firestore:?}"
    );
    assert!(
        super::ServiceName::Projects
            .scopes()
            .iter()
            .any(|scope| scope.ends_with("/auth/firebase.readonly"))
    );

    let rig = rig();
    rig.set_client();
    rig.keep_account();
    let services = rig.accounts()[0]["services"].clone();
    assert_eq!(services.as_array().unwrap().len(), SignInService::ALL.len());
    for (shown, service) in services.as_array().unwrap().iter().zip(SignInService::ALL) {
        assert_eq!(shown["scopes"], json!(service.scopes()), "{shown}");
    }
}

/// A decision's lifetime in whole minutes is rounded up, so that the interface never says it
/// waits longer than it does (CON-080).
#[test]
fn a_lifetime_is_shown_in_whole_minutes_rounded_up() {
    covers!("CON-080");
    use crate::connections::view::whole_minutes;
    assert_eq!(whole_minutes(Duration::ZERO), 0);
    assert_eq!(whole_minutes(Duration::from_millis(1)), 1);
    assert_eq!(whole_minutes(Duration::from_secs(60)), 1);
    assert_eq!(
        whole_minutes(Duration::from_secs(60) + Duration::from_nanos(1)),
        2
    );
    assert_eq!(whole_minutes(Duration::from_secs(599)), 10);
    assert_eq!(whole_minutes(super::DECISION_LIFETIME), 10);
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
            fencing: Fencing::Exclusive,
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
    assert_eq!(signed["decision"]["expires_in_ms"], 600_000);
    assert_eq!(signed["decision"]["expires_in_minutes"], 10);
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

/// Nobody answers: what the sign-in brought is erased when its ten minutes are over, and not
/// before; a late answer is told so. The end of an earlier decision's time does not touch the one
/// that waits now (CON-132).
#[test]
fn a_decision_nobody_answers_is_erased_when_its_time_is_over() {
    covers!("CON-132");
    let rig = rig();
    rig.set_client();
    let waits = || rig.engine.local().net().google.waits();
    let pass = |time| {
        rig.clock.advance(time);
        rig.spawner.run_until_stalled();
    };
    rig.run("connections.add_google", &json!({})).unwrap();
    pass(super::DECISION_LIFETIME / 2);
    let second = rig.run("connections.add_google", &json!({})).unwrap();
    pass(super::DECISION_LIFETIME / 2);
    assert!(waits(), "ended by the time of the one before");
    pass(super::DECISION_LIFETIME / 2);
    assert!(!waits());
    assert_eq!(
        code(rig.run(
            "connections.answer_sign_in",
            &json!({ "decision": second["decision"]["id"], "answer": "keep" }),
        )),
        super::DECISION_EXPIRED.as_str()
    );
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

/// The decision of a sign-in is held in memory alone. It waits on when the epoch refuses a change of
/// the tab that holds the lock and the store is opened anew, unless another tab changed what it asks
/// about (ARC-045, CON-132, CON-135).
#[test]
fn a_decision_waits_on_while_the_store_is_opened_anew() {
    covers!("ARC-045", "CON-132", "CON-135");
    let fenced = Made {
        fencing: Fencing::Epoch,
        ..DESKTOP
    };
    // Another tab raises the epoch and changes the credentials, and this one finds out.
    let robbed = |rig: &Rig, change: &dyn Fn(&mut firecraft_store::Store, CredentialRecord)| {
        let ports = firecraft_store::Ports {
            kv: Arc::new(rig.source.kv.clone()),
            keys: Arc::new(rig.source.keys.clone()),
            random: Arc::new(FakeRandom::with_seed(41)),
            clock: Arc::new(FakeClock::default()),
        };
        let families = &firecraft_store::M1_FAMILIES;
        let mut store = block_on(firecraft_store::Store::open(
            ports,
            families,
            Fencing::Epoch,
        ))
        .unwrap()
        .unwrap();
        let kept = block_on(store.list::<firecraft_store::records::Credentials>())
            .unwrap()
            .unwrap();
        for listed in kept.records {
            change(&mut store, listed.record);
        }
        let dark = json!({"key": "appearance.theme", "value": "dark"});
        assert_eq!(code(rig.run("settings.set", &dark)), "store.epoch.lost");
    };
    let write = |store: &mut firecraft_store::Store, record: CredentialRecord| {
        let keeper = firecraft_store::keeping::Keeper::new(store, CredentialHome::Vault).unwrap();
        let _ = block_on(keeper.keep_credential(store, record))
            .unwrap()
            .unwrap();
    };
    let answered = |rig: &Rig, decision: &Value, answer: &str| {
        rig.run(
            "connections.answer_sign_in",
            &json!({ "decision": decision["decision"]["id"], "answer": answer }),
        )
    };
    let begun = || {
        let source = new_source();
        let rig = rig_with(&source, &Google::new(&source), &Browser::new(), &fenced);
        rig.set_client();
        rig.google.set(|google| {
            google.granted = scopes_of(&[SignInService::Projects, SignInService::Firestore]);
        });
        rig
    };
    let sign_in = |rig: &Rig| rig.run("connections.add_google", &json!({})).unwrap();

    let rig = begun();
    let new = sign_in(&rig);
    robbed(&rig, &|_, _| {});
    assert_eq!(answered(&rig, &new, "keep").unwrap()["outcome"], "kept");
    let project = rig.add_project(rig.accounts()[0]["id"].as_str().unwrap(), "demo-project");
    robbed(&rig, &|_, _| {});
    let listed = rig.run("connections.list", &json!({})).unwrap();
    assert_eq!(listed["connections"][0]["id"], project["connection"]["id"]);
    assert_eq!(listed["connections"][0]["state"], json!({"state": "ready"}));

    // A narrower grant asks about the account held: that account, and no other in its place.
    for other in [false, true] {
        rig.google
            .set(|google| google.granted = scopes_of(&[SignInService::Projects]));
        let narrower = sign_in(&rig);
        assert_eq!(narrower["decision"]["asks"], "replace_or_keep");
        robbed(&rig, &|store, record| {
            if let (true, CredentialRecord::GoogleSignIn(mut sign_in)) = (other, record) {
                sign_in.sub.push('9');
                write(store, CredentialRecord::GoogleSignIn(sign_in));
            }
        });
        let answer = answered(&rig, &narrower, "keep_held");
        if other {
            assert_eq!(code(answer), super::NO_DECISION.as_str());
        } else {
            assert_eq!(answer.unwrap()["outcome"], "kept_held");
        }
    }

    // Another tab replaced the client of the sign-in.
    let rig = begun();
    let new = sign_in(&rig);
    robbed(&rig, &|store, record| {
        if let CredentialRecord::OAuthClient(mut client) = record {
            client.client_id.push('9');
            write(store, CredentialRecord::OAuthClient(client));
        }
    });
    assert_eq!(
        code(answered(&rig, &new, "keep")),
        super::NO_DECISION.as_str()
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
            asked.fact("confirm_with").unwrap().to_string(),
            "[account_address]"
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

/// An address with a control and a bidirectional character is confirmed by the cleaned form the
/// listing shows, and never by the raw address or by a look-alike (SEC-124, SEC-128).
#[test]
fn a_hostile_address_is_signed_out_with_the_text_the_listing_shows() {
    covers!("SEC-124", "SEC-128", "CON-106");
    // In the token's JSON the control character is escaped; the bidirectional one is not.
    let raw = "us\u{7}er\u{202e}@example.com";
    let rig = rig();
    rig.set_client();
    rig.google
        .set(|google| google.email = String::from("us\\u0007er\u{202e}@example.com"));
    let account = rig.keep_account();
    let cleaned = crate::connections::view::Shown::of(raw).details;
    assert_ne!(cleaned, raw);
    assert_eq!(rig.accounts()[0]["address"]["details"], cleaned.as_str());
    // The address as Google gave it, with its hidden characters, as a record may hold it: the
    // listing still shows it cleaned, and only that text confirms.
    let rig = rig.with_sign_in_rewritten(&account, |sign_in| sign_in.email = raw.to_owned());
    assert_eq!(rig.accounts()[0]["address"]["details"], cleaned.as_str());

    let look_alikes = [
        raw.to_owned(),
        String::from("user@example.com"),
        cleaned.replace('@', "\u{ff20}"),
        format!("{cleaned} "),
    ];
    for given in &look_alikes {
        let refused = rig
            .run_confirmed(
                "connections.remove_credential",
                &json!({ "account": account }),
                Some(given),
            )
            .unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED, "{given:?}");
        assert_eq!(
            refused.fact("confirm_with").unwrap().to_string(),
            "[account_address]"
        );
    }
    assert_eq!(rig.stored("credentials"), 2);
    assert!(rig.google.to("/revoke").is_empty());

    let out = rig
        .run_confirmed(
            "connections.remove_credential",
            &json!({ "account": account }),
            Some(&cleaned),
        )
        .unwrap();
    assert_eq!(out["revocation"], "confirmed");
    assert!(rig.accounts().is_empty());
}

/// A change of an account's state is announced, as a connection's is: when it is kept, when a
/// listing finds that it needs attention, when it is signed in again and well, and when it is
/// signed out; a listing that changes nothing announces nothing (CON-130, CON-132, UX-363).
#[test]
fn an_accounts_change_is_announced() {
    covers!("CON-130", "CON-132", "UX-363");
    let announced = |rig: &Rig| rig.engine.take_changes().connections.accounts;
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let only = std::collections::BTreeSet::from([account.clone()]);
    assert_eq!(announced(&rig), only);
    rig.run("projects.list", &json!({ "account": account }))
        .unwrap();
    assert!(announced(&rig).is_empty(), "a listing that changes nothing");

    rig.google.set(|google| google.ends_grants = true);
    let rig = rig.restarted();
    let _ = rig.engine.take_changes();
    assert!(
        rig.run("projects.list", &json!({ "account": account }))
            .is_err()
    );
    assert_eq!(announced(&rig), only, "it needs attention");
    let _ = rig.run("projects.list", &json!({ "account": account }));
    assert!(announced(&rig).is_empty(), "it still needs attention");

    rig.google.set(|google| google.ends_grants = false);
    let again = rig
        .run("connections.add_google", &json!({ "account": account }))
        .unwrap();
    assert_eq!(again["outcome"], "replaced", "{again}");
    assert_eq!(announced(&rig), only, "it is well again");
    assert_eq!(rig.accounts()[0]["state"]["state"], "ready");

    rig.run_confirmed(
        "connections.remove_credential",
        &json!({ "account": account }),
        Some(ADDRESS),
    )
    .unwrap();
    assert_eq!(announced(&rig), only, "it went");
}

/// A renewal that was already running when the account was signed out writes nothing back,
/// although Google rotated the refresh token, and leaves no credential behind (CON-106,
/// SEC-007, CON-135).
#[test]
fn a_renewal_running_at_sign_out_writes_nothing() {
    covers!("CON-106", "SEC-007", "CON-135");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    rig.add_project(&account, "demo-project");
    rig.google.set(|google| {
        google.rotates = true;
        google.holds_renewals = true;
    });
    let rig = rig.restarted();
    let mut listing = rig.start("projects.list", &json!({ "account": account }), None);
    rig.spawner.run_until_stalled();
    assert!(!listing.is_ended(), "the renewal waits for Google");
    let renewals = rig.google.to("/token").len();

    let out = rig
        .run_confirmed(
            "connections.remove_credential",
            &json!({ "account": account }),
            Some(ADDRESS),
        )
        .unwrap();
    assert_eq!(out["revocation"], "confirmed");
    let signed_out = rig.snapshot();
    assert_eq!(rig.stored("credentials"), 1, "the client alone");

    // Google answers the renewal now, with a new refresh token.
    rig.google.gate.release();
    rig.spawner.run_until_stalled();
    let listed = block_on(listing.outcome()).expect("the listing ends");
    assert!(listed.is_err(), "{listed:?}");
    assert_eq!(rig.google.to("/token").len(), renewals);
    assert_eq!(rig.snapshot(), signed_out, "nothing was written back");
    assert_eq!(rig.stored("credentials"), 1);
    assert_eq!(rig.stored("connections"), 0);
    assert!(rig.accounts().is_empty());
}

/// One account signed in with two clients is two credentials: each is listed naming the other,
/// renews with its own client and refresh token, and is signed out alone, with the confirmation
/// naming the other (CON-133, CON-106, CON-108).
#[test]
fn an_account_with_two_clients_is_two_credentials_each_used_with_its_own() {
    covers!("CON-133", "CON-106");
    const SECOND_ID: &str = "456-second.apps.googleusercontent.com";
    let rig = rig();
    let first_client = rig.set_client();
    let first = rig.keep_account();
    let second_client = rig
        .run(
            "connections.google_client.set",
            &json!({ "name": "Second", "client_id": SECOND_ID, "secret": "standin-second" }),
        )
        .unwrap()["client"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let signed = rig
        .run(
            "connections.add_google",
            &json!({ "client": second_client }),
        )
        .unwrap();
    assert_eq!(signed["decision"]["asks"], "keep_new_account", "{signed}");
    let second = rig
        .run(
            "connections.answer_sign_in",
            &json!({ "decision": signed["decision"]["id"], "answer": "keep" }),
        )
        .unwrap()["account"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(first, second);

    // Listing: each names its own client and the other credential.
    let accounts = rig.accounts();
    assert_eq!(accounts.len(), 2);
    for (account, client, other) in [
        (&first, &first_client, &second),
        (&second, &second_client, &first),
    ] {
        let shown = accounts
            .iter()
            .find(|shown| shown["id"] == **account)
            .unwrap();
        assert_eq!(shown["client"]["id"], client.as_str());
        assert_eq!(shown["other_credentials"], json!([other]));
    }

    // Renewal: each with its own client and its own refresh token.
    let rig = rig.restarted();
    let refresh_of = |rig: &Rig| {
        let renewal = rig.google.to("/token").last().cloned().unwrap();
        assert!(renewal.body.contains("grant_type=refresh_token"));
        renewal.body
    };
    rig.run("projects.list", &json!({ "account": second }))
        .unwrap();
    let body = refresh_of(&rig);
    assert!(body.contains("client_id=456-second."), "{body}");
    assert!(body.contains("client_secret=standin-second"));
    let second_token = body
        .split('&')
        .find_map(|pair| pair.strip_prefix("refresh_token="))
        .unwrap()
        .to_owned();
    rig.run("projects.list", &json!({ "account": first }))
        .unwrap();
    let body = refresh_of(&rig);
    assert!(body.contains("client_id=123-standin."), "{body}");
    assert!(!body.contains(&format!("refresh_token={second_token}")));

    // Sign-out: the second alone, its own token revoked; the confirmation names the other.
    let asked = rig
        .run(
            "connections.remove_credential",
            &json!({ "account": second }),
        )
        .unwrap_err();
    assert_eq!(asked.fact("other_credentials"), Some(1_u64.into()));
    rig.run_confirmed(
        "connections.remove_credential",
        &json!({ "account": second }),
        Some(ADDRESS),
    )
    .unwrap();
    let revoked = rig.google.to("/revoke");
    assert_eq!(revoked.len(), 1);
    assert_eq!(revoked[0].body, format!("token={second_token}"));
    let accounts = rig.accounts();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["id"], first.as_str());
    assert_eq!(accounts[0]["other_credentials"], json!([]));
    rig.run("projects.list", &json!({ "account": first }))
        .unwrap();
}

/// Every string of `value`, at any depth, holds no control, format or separator character: what
/// SEC-128 asks of everything shown that came from outside.
fn assert_cleaned(value: &Value) {
    match value {
        Value::String(text) => assert!(
            !text.chars().any(|c| c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}' | '\u{feff}')),
            "{text:?}"
        ),
        Value::Array(items) => items.iter().for_each(assert_cleaned),
        Value::Object(members) => members.values().for_each(assert_cleaned),
        _ => {}
    }
}

/// A project's display name, an account's address and an error code that hold control and
/// bidirectional characters reach every output cleaned: the decision, the account and client
/// listings, the account's projects, the connection added from them and its listing, and the
/// error code of Google's page (SEC-128).
#[test]
fn outside_text_reaches_every_output_cleaned() {
    covers!("SEC-128");
    let rig = rig();
    rig.set_client();
    rig.google.set(|google| {
        google.email = String::from("us\\u0007er\u{202e}@example.com");
        google.display_name = String::from("Na\\u0007me\u{202e}\u{2028}");
    });
    let mut outputs = Vec::new();
    let signed = rig.run("connections.add_google", &json!({})).unwrap();
    outputs.push(signed.clone());
    let kept = rig
        .run(
            "connections.answer_sign_in",
            &json!({ "decision": signed["decision"]["id"], "answer": "keep" }),
        )
        .unwrap();
    outputs.push(kept.clone());
    let account = kept["account"]["id"].as_str().unwrap().to_owned();
    let listed = rig
        .run("projects.list", &json!({ "account": account }))
        .unwrap();
    assert!(
        listed["projects"][0]["display_name"]["details"]
            .as_str()
            .unwrap()
            .starts_with("Na")
    );
    outputs.push(listed);
    let added = rig.add_project(&account, "demo-project");
    let connection = added["connection"]["id"].as_str().unwrap().to_owned();
    outputs.push(added);
    outputs.push(
        rig.run("projects.list", &json!({ "connection": connection }))
            .unwrap(),
    );
    outputs.push(rig.run("connections.list", &json!({})).unwrap());
    outputs.push(
        rig.run("connections.google_account.list", &json!({}))
            .unwrap(),
    );
    outputs.push(
        rig.run("connections.google_client.list", &json!({}))
            .unwrap(),
    );
    rig.browser.browse(Browsing::HostileError);
    let refused = rig.run("connections.add_google", &json!({})).unwrap();
    assert_eq!(refused["outcome"], "google_error", "{refused}");
    outputs.push(refused);
    for output in &outputs {
        assert_cleaned(output);
    }
    assert!(
        outputs
            .iter()
            .any(|output| output.to_string().contains("us"))
    );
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
            fencing: Fencing::Exclusive,
            sign_in_ports: true,
        },
    );
    assert_eq!(
        code(session.run("connections.add_google", &json!({}))),
        firecraft_store::keeping::SIGN_IN_NEEDS_VAULT.as_str()
    );
    assert!(google.received().is_empty());
}

// ----- a sign-out that waits for Google ---------------------------------------------------------

/// Starts to sign `account` out while Google does not answer.
fn signs_out(rig: &Rig, account: &str) -> crate::Invocation<Value> {
    rig.google
        .set(|google| google.revoke = Revoke::NeverAnswers);
    let account = json!({ "account": account });
    let running = rig.start("connections.remove_credential", &account, Some(ADDRESS));
    rig.spawner.run_until_stalled();
    assert!(!running.is_ended());
    running
}

/// Lets the ten seconds of the revocation pass.
fn gives_up(rig: &Rig, mut running: crate::Invocation<Value>) -> Value {
    rig.clock.advance(Duration::from_secs(10));
    rig.spawner.run_until_stalled();
    block_on(running.outcome()).unwrap().unwrap()
}

/// While Google is asked to end an account's access nothing new begins to use its credential: no
/// project of it, no copy of a connection, no sign-in again, no more access (CON-106, CON-109).
#[test]
fn nothing_begins_to_use_an_account_that_is_being_signed_out() {
    covers!("CON-106", "CON-109");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let shop = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
    let running = signs_out(&rig, &account);
    let opened = rig.browser.opened();
    let project = |extra: Value| {
        let mut params = json!({ "project_id": "demo-other", "environment": "development" });
        let extra = extra.as_object().unwrap().clone();
        params.as_object_mut().unwrap().extend(extra);
        params
    };
    for (command, params) in [
        (
            "connections.add_project",
            project(json!({ "account": account })),
        ),
        ("connections.add_project", project(json!({ "from": shop }))),
        ("connections.duplicate", json!({ "connection": shop })),
        ("connections.add_google", json!({ "account": account })),
        (
            "connections.grant_scopes",
            json!({ "account": account, "service": "firestore" }),
        ),
    ] {
        assert_eq!(
            code(rig.run(command, &params)),
            super::SIGNING_OUT.as_str(),
            "{command}"
        );
    }
    assert_eq!(rig.browser.opened(), opened, "no browser is opened for it");
    // Which account signs in is known only at the end: this one is not kept either.
    let signed = rig.run("connections.add_google", &json!({}));
    assert_eq!(code(signed), super::SIGNING_OUT.as_str());
    let again = rig.run_confirmed(
        "connections.remove_credential",
        &json!({ "account": account }),
        Some(ADDRESS),
    );
    assert_eq!(code(again), super::SIGNING_OUT.as_str());

    let out = gives_up(&rig, running);
    assert_eq!(out["removed"], json!([shop]));
    assert_eq!(out["left"], json!([]));
    assert_eq!(rig.stored("connections"), 0);
    // The account can be signed in anew at once.
    let account = rig.keep_account();
    rig.add_project(&account, "demo-other");
}

/// The question names the connections that go: nothing is revoked when one has another name by then,
/// and one that gets another name while Google is asked stays (CON-109).
#[test]
fn signing_out_removes_no_connection_that_was_renamed_meanwhile() {
    covers!("CON-106", "CON-109");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let shop = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
    let id = shop.as_str().unwrap();
    let becomes = |name: &str| {
        let params = json!({ "connection": id, "name": name });
        rig.run("connections.update", &params).unwrap();
    };
    let out = |name: &str| {
        let going = Going {
            connection: id.to_owned(),
            name: name.to_owned(),
            leads: LeadsTo::real("demo-project"),
            environment: Tag::Development,
        };
        let given = Given::of(
            vec![ADDRESS.to_owned()],
            vec![StatedChange::removed_with_credential(&[going])],
        );
        let interface = rig.engine.by(Caller::Interface);
        let params = json!({ "account": account });
        let running = interface.invoke_confirming("connections.remove_credential", &params, given);
        rig.spawner.run_until_stalled();
        running
    };
    becomes("Shop, live");
    let refused = block_on(out("demo-project").outcome()).unwrap();
    assert_eq!(code(refused), CONFIRMATION_REQUIRED.as_str());
    assert!(rig.google.to("/revoke").is_empty());
    assert_eq!((rig.accounts().len(), rig.stored("connections")), (1, 1));

    rig.google
        .set(|google| google.revoke = Revoke::NeverAnswers);
    let running = out("Shop, live");
    becomes("Shop, archive");
    let ended = gives_up(&rig, running);
    assert_eq!(ended["removed"], json!([]));
    assert_eq!(ended["left"], json!([id]));
    assert_eq!(
        ended["stayed"],
        stays(&shop, "Shop, archive", "another_name")
    );
    assert!(rig.accounts().is_empty());
}

/// The one connection that a sign-out left, which needs a sign-in, as its answer tells it.
fn stays(connection: &Value, name: &str, reason: &str) -> Value {
    json!([{
        "connection": connection, "name": name, "reason": reason, "needs_sign_in": true,
    }])
}

/// A connection that got a token of its own while Google was asked no longer uses the account: it
/// stays, and is not said to need a sign-in (CON-106).
#[test]
fn a_connection_that_left_the_account_meanwhile_needs_no_sign_in() {
    covers!("CON-106");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let shop = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
    let running = signs_out(&rig, &account);
    let token = json!({ "connection": shop, "token": "a-token-made-for-this-test" });
    rig.run_confirmed("connections.set_credential", &token, Some("demo-project"))
        .unwrap();
    let out = gives_up(&rig, running);
    assert_eq!(out["removed"], json!([]));
    let told = json!([{
        "connection": shop, "name": "demo-project", "reason": "not_its_user",
        "needs_sign_in": false,
    }]);
    assert_eq!(out["stayed"], told);
}

/// The question names the connections that go with their tags: nothing is revoked when one has
/// another tag by then, and one that gets another tag while Google is asked stays (SEC-051).
#[test]
fn signing_out_removes_no_connection_that_got_another_tag() {
    covers!("CON-106", "CON-109");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let shop = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
    let id = shop.as_str().unwrap();
    let becomes = |tag: &str| {
        let params = json!({ "connection": id, "environment": tag });
        let name =
            rig.run("connections.list", &json!({})).unwrap()["connections"][0]["name"].clone();
        rig.run_confirmed("connections.update", &params, name.as_str())
            .unwrap();
    };
    becomes("staging");
    let out = |environment: Tag| {
        let going = Going {
            connection: id.to_owned(),
            name: "demo-project".to_owned(),
            leads: LeadsTo::real("demo-project"),
            environment,
        };
        let going = StatedChange::removed_with_credential(&[going]);
        let given = Given::of(vec![ADDRESS.to_owned()], vec![going]);
        let params = json!({ "account": account });
        let interface = rig.engine.by(Caller::Interface);
        let running = interface.invoke_confirming("connections.remove_credential", &params, given);
        rig.spawner.run_until_stalled();
        running
    };
    let refused = block_on(out(Tag::Development).outcome())
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(refused.fact("outdated"), Some(true.into()));
    assert!(rig.google.to("/revoke").is_empty());
    assert_eq!((rig.accounts().len(), rig.stored("connections")), (1, 1));

    rig.google
        .set(|google| google.revoke = Revoke::NeverAnswers);
    let running = out(Tag::Staging);
    becomes("production");
    let ended = gives_up(&rig, running);
    assert_eq!(
        (&ended["removed"], &ended["left"]),
        (&json!([]), &json!([id]))
    );
    assert_eq!(ended["stayed"], stays(&shop, "demo-project", "another_tag"));
    assert!(rig.accounts().is_empty());
    assert_eq!(rig.stored("connections"), 1);
}

/// A sign-in that ends, and a project whose test ends, while the account is being signed out are
/// not kept: they began before it (CON-106).
#[test]
fn what_began_before_a_sign_out_is_not_kept_during_it() {
    covers!("CON-106", "CON-109");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    rig.google.set(|google| google.holds_renewals = true);
    let rig = rig.restarted();
    let params = json!({
        "account": account, "project_id": "demo-other", "environment": "development",
    });
    let mut adding = rig.start("connections.add_project", &params, None);
    rig.spawner.run_until_stalled();
    assert!(!adding.is_ended(), "its test waits for a token");
    let running = signs_out(&rig, &account);
    rig.google.gate.release();
    rig.spawner.run_until_stalled();
    let added = block_on(adding.outcome()).unwrap();
    assert_eq!(code(added), super::SIGNING_OUT.as_str());
    let out = gives_up(&rig, running);
    assert_eq!(out["removed"], json!([]));
    assert_eq!(rig.stored("connections"), 0);
}

/// An account that is held, and the ID of the question whether a narrower grant replaces its own.
fn asked_to_replace(rig: &Rig) -> (String, Value) {
    rig.set_client();
    rig.google.set(|google| {
        google.granted = scopes_of(&[SignInService::Projects, SignInService::Firestore]);
    });
    let account = rig.keep_account();
    rig.google
        .set(|google| google.granted = scopes_of(&[SignInService::Projects]));
    let narrower = rig.run("connections.add_google", &json!({})).unwrap();
    assert_eq!(narrower["decision"]["asks"], "replace_or_keep");
    (account, narrower["decision"]["id"].clone())
}

fn replace(decision: &Value) -> Value {
    json!({ "decision": decision, "answer": "replace" })
}

/// The question whether to replace the grant of an account ends when the account is signed out: its
/// tokens are gone, and an answer writes nothing back and says why (CON-106, CON-135).
#[test]
fn a_question_about_an_account_ends_with_its_sign_out() {
    covers!("CON-106", "CON-135");
    let rig = rig();
    let (account, decision) = asked_to_replace(&rig);
    let waits = || rig.engine.local().net().google.waits();
    assert!(waits());
    rig.run_confirmed(
        "connections.remove_credential",
        &json!({ "account": account }),
        Some(ADDRESS),
    )
    .unwrap();
    assert!(!waits(), "the tokens of the sign-in are erased");
    let answered = rig.run("connections.answer_sign_in", &replace(&decision));
    assert_eq!(code(answered), super::SIGNED_OUT.as_str());
    assert!(rig.accounts().is_empty());
    assert_eq!(rig.stored("credentials"), 1, "the client alone");
    // The account can be signed in anew.
    rig.keep_account();
}

/// A question that is made, or put back, a moment after the sign-out of its account does not wait:
/// its tokens are not kept (CON-106, CON-135).
#[test]
fn a_question_does_not_begin_to_wait_after_the_sign_out_of_its_account() {
    covers!("CON-106", "CON-135");
    for put_back in [false, true] {
        let rig = rig();
        let (account, decision) = asked_to_replace(&rig);
        let google = &rig.engine.local().net().google;
        // On its way, as in a sign-in that ends or in an answer that does not fit.
        let pending = google.withdraw().unwrap();
        google.end_decision_about(&firecraft_store::records::RecordId::parse(&account).unwrap());
        if put_back {
            google.put_back(pending);
        } else {
            let refused = google.hold(pending).unwrap_err();
            assert_eq!(refused.code(), super::SIGNED_OUT);
        }
        assert!(!google.waits(), "{put_back}");
        let answered = rig.run("connections.answer_sign_in", &replace(&decision));
        assert_eq!(code(answered), super::SIGNED_OUT.as_str(), "{put_back}");
    }
}

/// An answer and the end of a sign-out that wait for the store together leave the account signed
/// out, whichever of them has it first (CON-106, CON-135).
#[test]
fn an_answer_beside_the_end_of_a_sign_out_writes_nothing_back() {
    covers!("CON-106", "CON-135");
    for answer_first in [true, false] {
        let rig = rig();
        let (account, decision) = asked_to_replace(&rig);
        let mut leaving = signs_out(&rig, &account);
        let slot = rig.engine.local().net().slot.clone().unwrap();
        let held = block_on(slot.lock()).unwrap();
        let answers = || {
            let params = replace(&decision);
            let answering = rig.start("connections.answer_sign_in", &params, None);
            rig.spawner.run_until_stalled();
            answering
        };
        let early = answer_first.then(answers);
        rig.clock.advance(Duration::from_secs(10));
        rig.spawner.run_until_stalled();
        let mut answering = early.unwrap_or_else(answers);
        assert!(!answering.is_ended() && !leaving.is_ended());
        drop(held);
        rig.spawner.run_until_stalled();
        block_on(leaving.outcome()).unwrap().unwrap();
        let answered = block_on(answering.outcome()).unwrap();
        assert_eq!(code(answered), super::SIGNED_OUT.as_str(), "{answer_first}");
        assert!(rig.accounts().is_empty(), "{answer_first}");
        assert_eq!(rig.stored("credentials"), 1, "{answer_first}");
    }
}

/// A sign-in that found the account held, and writes only after the account was signed out, does not
/// write it back (CON-106, CON-135).
#[test]
fn a_sign_in_that_ends_beside_a_sign_out_writes_nothing_back() {
    covers!("CON-106", "CON-135");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    rig.google.set(|google| google.holds_exchange = true);
    let mut signing = rig.start("connections.add_google", &json!({}), None);
    rig.spawner.run_until_stalled();
    assert!(!signing.is_ended(), "its exchange waits");
    let mut leaving = signs_out(&rig, &account);
    // The sign-in is first at the store, to see which accounts are held, and the end of the
    // sign-out comes between that and its write.
    let slot = rig.engine.local().net().slot.clone().unwrap();
    let held = block_on(slot.lock()).unwrap();
    rig.google.gate.release();
    rig.spawner.run_until_stalled();
    rig.clock.advance(Duration::from_secs(10));
    rig.spawner.run_until_stalled();
    assert!(!signing.is_ended() && !leaving.is_ended());
    drop(held);
    rig.spawner.run_until_stalled();
    block_on(leaving.outcome()).unwrap().unwrap();
    let signed = block_on(signing.outcome()).unwrap();
    assert_eq!(code(signed), super::SIGNED_OUT.as_str());
    assert!(rig.accounts().is_empty());
    assert_eq!(rig.stored("credentials"), 1, "the client alone");
}

/// A sign-out that was cancelled signed nobody out: the question about the account waits on, and its
/// answer is taken (CON-106, CON-135).
#[test]
fn a_question_about_an_account_outlives_a_cancelled_sign_out() {
    covers!("CON-106", "CON-135");
    let rig = rig();
    let (account, decision) = asked_to_replace(&rig);
    let running = signs_out(&rig, &account);
    running.cancel();
    rig.spawner.run_until_stalled();
    assert!(running.is_ended());
    let answered = rig
        .run("connections.answer_sign_in", &replace(&decision))
        .unwrap();
    assert_eq!(answered["outcome"], "replaced");
    assert_eq!(answered["account"]["id"], account);
}

/// Another tab raises the epoch: reading goes on, and the next change is refused.
fn another_tab_takes_over(source: &Source) {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(29)),
        clock: Arc::new(FakeClock::default()),
    };
    let families = &firecraft_store::M1_FAMILIES;
    let other = firecraft_store::Store::open(ports, families, Fencing::Epoch);
    drop(block_on(other).unwrap().unwrap());
}

/// A sign-out that the store ends signed nobody out: the question about the account waits on, and its
/// answer is taken (CON-106, CON-135).
#[test]
fn a_question_about_an_account_outlives_a_sign_out_that_the_store_ends() {
    covers!("CON-106", "CON-135");
    let (source, browser) = (new_source(), Browser::new());
    let web = Made {
        fencing: Fencing::Epoch,
        ..DESKTOP
    };
    let rig = rig_with(&source, &Google::new(&source), &browser, &web);
    let (account, decision) = asked_to_replace(&rig);
    another_tab_takes_over(&source);
    let params = json!({ "account": account });
    let ended = rig.run_confirmed("connections.remove_credential", &params, Some(ADDRESS));
    assert_eq!(code(ended), "store.epoch.lost");
    let answered = rig
        .run("connections.answer_sign_in", &replace(&decision))
        .unwrap();
    assert_eq!(answered["outcome"], "replaced");
    assert_eq!(answered["account"]["id"], account);
}

/// A sign-out that the store ends after Google was asked says what Google answered, and the account
/// can be signed out again (CON-106).
#[test]
fn a_sign_out_that_the_store_ends_says_what_became_of_the_revocation() {
    covers!("CON-106");
    for (revoke, told) in [
        (Revoke::Confirms, "confirmed"),
        (Revoke::Refuses, "not_confirmed"),
        (Revoke::NeverAnswers, "not_confirmed"),
    ] {
        let (source, browser) = (new_source(), Browser::new());
        let google = Google::new(&source);
        let web = Made {
            fencing: Fencing::Epoch,
            ..DESKTOP
        };
        let rig = rig_with(&source, &google, &browser, &web);
        rig.set_client();
        let account = rig.keep_account();
        google.set(|google| google.revoke = revoke);
        another_tab_takes_over(&source);
        let params = json!({ "account": account });
        let mut running = rig.start("connections.remove_credential", &params, Some(ADDRESS));
        rig.spawner.run_until_stalled();
        rig.clock.advance(Duration::from_secs(10));
        rig.spawner.run_until_stalled();
        let error = block_on(running.outcome()).unwrap().unwrap_err();
        assert_eq!(error.code(), firecraft_store::errors::STORE_LOST);
        assert_eq!(google.to("/revoke").len(), 1);
        let fact = |name| error.fact(name).map(|value| value.to_string());
        assert_eq!(fact("revocation").as_deref(), Some(told), "{revoke:?}");
        let page = (told != "confirmed").then_some(super::MANUAL_REVOCATION_PAGE);
        assert_eq!(fact("manual_page").as_deref(), page, "{revoke:?}");

        assert_eq!(rig.accounts().len(), 1, "it is still here");
        let mut again = rig.start("connections.remove_credential", &params, Some(ADDRESS));
        rig.spawner.run_until_stalled();
        rig.clock.advance(Duration::from_secs(10));
        rig.spawner.run_until_stalled();
        block_on(again.outcome()).unwrap().unwrap();
        assert!(rig.accounts().is_empty());
    }
}

/// While this version does not read what was saved for the connections of an account, it is not
/// signed out, and Google is not asked. An account that no connection uses still is.
#[test]
fn an_account_is_not_signed_out_while_what_its_connections_saved_is_refused() {
    covers!("CON-106", "CON-136", "LOC-023");
    let refusals = [
        "workspace_session",
        "query_history",
        "known_names",
        "activity",
        "undo_snapshots",
        "usage_history",
        "saved_views",
    ];
    for (refused, used) in refusals
        .iter()
        .flat_map(|one| [(*one, true), (*one, false)])
    {
        let rig = rig();
        rig.set_client();
        let account = rig.keep_account();
        if used {
            rig.add_project(&account, "demo-project");
        }
        let pointer = format!("_meta/g1/current/{refused}").into_bytes();
        rig.source.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
        let rig = rig.restarted();
        let params = json!({ "account": account });
        let command = "connections.remove_credential";
        let asked = rig.run(command, &params).unwrap_err();
        if used {
            let given = rig.run_confirmed(command, &params, Some(ADDRESS));
            for error in [asked, given.unwrap_err()] {
                assert_eq!(error.code().as_str(), "store.family.refused");
                let family = error.fact("family").and_then(|family| family.as_text());
                assert_eq!(family, Some(refused));
            }
            assert!(rig.google.to("/revoke").is_empty(), "{refused}");
            assert_eq!(rig.accounts().len(), 1);
            assert_eq!(rig.stored("connections"), 1);
        } else {
            assert_eq!(asked.code(), CONFIRMATION_REQUIRED, "{refused}");
            assert_eq!(asked.fact("undo_lost"), Some(0_u64.into()));
            rig.run_confirmed(command, &params, Some(ADDRESS)).unwrap();
            assert_eq!(rig.google.to("/revoke").len(), 1);
            assert!(rig.accounts().is_empty());
        }
    }
}

/// An account whose credential the user deleted in another way while Google was asked is signed out,
/// and what became of the revocation is told as always (CON-106).
#[test]
fn an_account_that_is_gone_by_then_is_signed_out() {
    covers!("CON-106");
    for (command, params, confirm) in [
        ("data.erase_all", json!({}), "erase"),
        (
            "data.clear",
            json!({ "family": "credentials" }),
            "credentials",
        ),
    ] {
        let rig = rig();
        rig.set_client();
        let account = rig.keep_account();
        rig.add_project(&account, "demo-project");
        let running = signs_out(&rig, &account);
        rig.run_confirmed(command, &params, Some(confirm)).unwrap();
        let out = gives_up(&rig, running);
        assert_eq!(out["revocation"], "not_confirmed", "{command}");
        assert_eq!(out["manual_page"], super::MANUAL_REVOCATION_PAGE);
        assert_eq!(out["left"], json!([]), "{command}");
        assert_eq!(rig.stored("connections"), 0, "{command}");
        assert!(rig.accounts().is_empty(), "{command}");
    }
}

/// A sign-out that was cancelled while Google was asked no longer holds the account (CON-106).
#[test]
fn a_cancelled_sign_out_lets_the_account_be_used_again() {
    covers!("CON-106");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let running = signs_out(&rig, &account);
    running.cancel();
    rig.spawner.run_until_stalled();
    assert!(running.is_ended());
    rig.add_project(&account, "demo-project");
}

/// A connection that was turned into another project's while Google was asked was not the one that
/// was confirmed to go: it stays, without a credential, and the answer names it (CON-109, LOC-041).
#[test]
fn a_connection_that_leads_elsewhere_by_then_stays_and_needs_a_sign_in() {
    covers!("CON-106", "CON-109", "LOC-041");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    let shop = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
    let next = rig.add_project(&account, "demo-other")["connection"]["id"].clone();
    let running = signs_out(&rig, &account);
    let other = json!({ "projectId": "demo-third" });
    turned(&rig, shop.as_str().unwrap(), &other);
    let out = gives_up(&rig, running);
    assert_eq!(out["removed"], json!([next]));
    assert_eq!(out["left"], json!([shop]));
    assert_eq!(out["stayed"], stays(&shop, "demo-project", "another_place"));
    let left = rig.run("connections.list", &json!({})).unwrap()["connections"].clone();
    assert_eq!(left.as_array().unwrap().len(), 1);
    assert_eq!(left[0]["project_id"], "demo-third");
    assert_eq!(left[0]["state"]["state"], "credential_needed", "{left}");
    assert_eq!(rig.stored("credentials"), 1, "the client alone");
}

// ----- a connection that lost its account ------------------------------------------------------

/// A connection of an account that was signed out, which stayed because its tag changed meanwhile:
/// its ID.
fn stranded(rig: &Rig) -> String {
    rig.set_client();
    let everything = scopes_of(&SignInService::ALL);
    rig.google.set(|google| google.granted = everything);
    let account = rig.keep_account();
    let shop = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
    let update = json!({
        "connection": shop, "name": "Shop", "read_only": true, "colour": 3, "notes": "Ask first",
        "request_concurrency": 7,
    });
    rig.run_confirmed("connections.update", &update, Some("demo-project"))
        .unwrap();
    let order = json!({ "order": [{ "connection": shop, "group": "Clients" }] });
    rig.run("connections.arrange", &order).unwrap();
    let running = signs_out(rig, &account);
    let tag = json!({ "connection": shop, "environment": "production" });
    rig.run_confirmed("connections.update", &tag, Some("Shop"))
        .unwrap();
    assert_eq!(gives_up(rig, running)["left"], json!([shop]));
    assert!(rig.accounts().is_empty());
    shop.as_str().unwrap().to_owned()
}

/// The one saved connection as it is listed.
fn only(rig: &Rig) -> Value {
    let listed = rig.run("connections.list", &json!({})).unwrap()["connections"].clone();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    listed[0].clone()
}

/// What giving a connection an account may not change.
fn settings_of(view: &Value) -> Value {
    let mut view = view.clone();
    let of = view.as_object_mut().unwrap();
    for changes in ["credential", "principal", "state", "last_test", "last_used"] {
        assert!(of.remove(changes).is_some(), "{changes}");
    }
    view
}

fn give(connection: &str, account: &str) -> Value {
    json!({ "connection": connection, "account": account })
}

/// The account signs in again, and the connection that lost it waits until the user gives it that
/// account: then it is tested, and has everything it had.
#[test]
fn a_connection_that_lost_its_account_is_given_one_when_the_user_says_so() {
    covers!("LOC-041", "CON-106", "CON-101");
    let rig = rig();
    let shop = stranded(&rig);
    let before = only(&rig);
    assert_eq!(before["environment"], "production");
    let account = rig.keep_account();
    assert_eq!(only(&rig), before, "signing in gives it nothing");
    let asked = json!({ "connection": shop });
    let untested = rig.run("connections.test", &asked);
    assert_eq!(code(untested), "connections.not_ready");

    let (sent, stored) = (rig.google.received().len(), rig.snapshot());
    let checked = rig
        .run("connections.check_credential", &give(&shop, &account))
        .unwrap();
    assert_eq!(checked["old_method"], "google_sign_in");
    assert_eq!(checked["principals"], "same");
    assert_eq!(checked["asks_confirmation"], false);
    assert_eq!(rig.google.received().len(), sent);
    assert_eq!(rig.snapshot(), stored);

    let given = rig
        .run("connections.set_credential", &give(&shop, &account))
        .unwrap();
    assert_eq!(given["test"]["services"][0]["outcome"], "reachable");
    assert!(rig.google.received().len() > sent, "it was tested");
    let now = only(&rig);
    assert_eq!(given["connection"], now);
    assert_eq!(settings_of(&now), settings_of(&before));
    assert_eq!(now["state"]["state"], "ready");
    assert_eq!(now["credential"], json!(account));
    assert_eq!(rig.accounts()[0]["connections"], json!([shop]));
    rig.run("connections.test", &asked).unwrap();

    let rig = rig.restarted();
    let later = only(&rig);
    assert_eq!(later["state"]["state"], "ready");
    assert_eq!(settings_of(&later), settings_of(&before));
}

/// An account that is another one than before, or not known to be the same, is given only once the
/// user confirmed it with the connection's name; nothing is sent before.
#[test]
fn another_account_than_before_is_confirmed_first() {
    covers!("CON-101", "LOC-041");
    let rig = rig();
    let shop = stranded(&rig);
    rig.google.set(|google| {
        google.sub = OTHER_SUB.to_owned();
        google.email = OTHER_ADDRESS.to_owned();
    });
    let account = rig.keep_account();
    let params = give(&shop, &account);
    let before = only(&rig);
    let sent = rig.google.received().len();
    let checked = rig.run("connections.check_credential", &params).unwrap();
    assert_eq!(checked["old"]["address"]["shown"], ADDRESS);
    assert_eq!(checked["new"]["address"]["shown"], OTHER_ADDRESS);
    assert_eq!(checked["asks_confirmation"], true);
    for confirm in [None, Some("demo-project")] {
        let refused = rig.run_confirmed("connections.set_credential", &params, confirm);
        assert_eq!(code(refused), CONFIRMATION_REQUIRED.as_str());
    }
    assert_eq!(rig.google.received().len(), sent);
    assert_eq!(only(&rig), before);
    rig.run_confirmed("connections.set_credential", &params, Some("Shop"))
        .unwrap();
    let now = only(&rig);
    assert_eq!(now["principal"]["shown"], OTHER_ADDRESS);
    assert_eq!(settings_of(&now), settings_of(&before));
}

/// What a file says of the account before proves nothing: a file that names the user's own account is
/// asked about like any other, and the question tells what it claims.
#[test]
fn the_account_that_a_file_names_is_not_taken_for_the_one_before() {
    covers!("CON-101", "LOC-041");
    let rig = rig();
    let shop = stranded(&rig);
    let account = rig.keep_account();
    let params = give(&shop, &account);
    let checks = || rig.run("connections.check_credential", &params).unwrap();
    assert_eq!(checks()["claimed"], Value::Null, "it was used here");
    turned(&rig, &shop, &json!({ "principal": OTHER_ADDRESS }));
    turned(&rig, &shop, &json!({ "principal": ADDRESS }));
    let checked = checks();
    assert_eq!(checked["principals"], "old_unknown");
    assert_eq!(checked["old"]["address"], Value::Null);
    assert_eq!(checked["claimed"]["shown"], ADDRESS);
    let sent = rig.google.received().len();
    let refused = rig.run("connections.set_credential", &params);
    assert_eq!(code(refused), CONFIRMATION_REQUIRED.as_str());
    assert_eq!(rig.google.received().len(), sent);
    rig.run_confirmed("connections.set_credential", &params, Some("Shop"))
        .unwrap();
    assert_eq!(only(&rig)["credential"], json!(account));
}

/// A request that the connection sent before a file replaced it can be answered afterwards. It is no
/// use of what the file brought, whose account stays a claim: neither when the answer comes after
/// the import, nor when the answer came before it and only the write of the use comes after.
#[test]
fn a_use_of_the_account_before_is_none_of_an_imported_connection() {
    covers!("CON-101", "LOC-041", "SEC-009");
    for command in [
        "connections.test",
        "firestore.databases.list",
        "projects.list",
        "the write",
    ] {
        let rig = rig();
        rig.set_client();
        rig.google
            .set(|google| google.granted = scopes_of(&SignInService::ALL));
        let account = rig.keep_account();
        let shop = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
        let asked = json!({ "connection": shop });
        let shop = shop.as_str().unwrap();
        rig.google.set(|google| {
            google.sub = OTHER_SUB.to_owned();
            google.email = OTHER_ADDRESS.to_owned();
        });
        let other = rig.keep_account();
        // More than an hour after the last write, so that a use is written.
        rig.clock.advance(Duration::from_secs(2 * 60 * 60));
        let brought = replacing(&rig, shop, &json!({ "principal": OTHER_ADDRESS }));
        if command == "the write" {
            let net = rig.engine.local().net();
            let held = block_on(net.slot.as_ref().unwrap().lock());
            let mut importing = rig.start("settings.import", &brought, None);
            rig.spawner.run_until_stalled();
            let id = firecraft_store::records::RecordId::parse(shop).unwrap();
            let credential = net.uses.now(&id);
            net.uses.used(&id, credential, net.clock.now_utc());
            rig.spawner.run_until_stalled();
            assert!(!importing.is_ended(), "both wait for the store");
            drop(held);
            rig.spawner.run_until_stalled();
            block_on(importing.outcome()).unwrap().unwrap();
        } else {
            rig.google.set(|google| google.holds_services = true);
            let mut running = rig.start(command, &asked, None);
            rig.spawner.run_until_stalled();
            assert!(!running.is_ended(), "{command} waits for its answer");
            rig.run("settings.import", &brought).unwrap();
            rig.google.gate.release();
            rig.spawner.run_until_stalled();
            assert!(block_on(running.outcome()).is_some());
        }
        assert_eq!(only(&rig)["last_used"], Value::Null, "{command}");
        let rig = rig.restarted();
        assert_eq!(only(&rig)["last_used"], Value::Null, "{command}");
        let sent = rig.google.received().len();
        let params = give(shop, &other);
        let checked = rig.run("connections.check_credential", &params).unwrap();
        assert_eq!(checked["claimed"]["shown"], OTHER_ADDRESS, "{command}");
        let refused = rig.run("connections.set_credential", &params);
        assert_eq!(code(refused), CONFIRMATION_REQUIRED.as_str(), "{command}");
        assert_eq!(rig.google.received().len(), sent);
    }
}

/// A listing that began with a pasted token says nothing of the project that a file brought
/// meanwhile: that it is not listed for the token before does not make it gone (CON-110).
#[test]
fn a_listing_of_the_token_before_calls_no_imported_project_gone() {
    covers!("CON-110", "LOC-041");
    for replaced in [false, true] {
        let rig = rig();
        let token = json!({
            "token": "a-token-made-for-this-test", "project_id": "demo-project",
            "environment": "staging",
        });
        let added = rig.run("connections.add_access_token", &token).unwrap();
        let id = added["connection"]["id"].as_str().unwrap();
        rig.google.set(|google| {
            google.holds_services = true;
            google.projects = vec![String::from("demo-other")];
        });
        let mut running = rig.start("projects.list", &json!({ "connection": id }), None);
        rig.spawner.run_until_stalled();
        assert!(!running.is_ended(), "it waits for its answer");
        if replaced {
            turned(&rig, id, &json!({ "projectId": "demo-third" }));
        }
        rig.google.gate.release();
        rig.spawner.run_until_stalled();
        let listed = block_on(running.outcome()).unwrap().unwrap();
        let gone = if replaced { json!([]) } else { json!([id]) };
        assert_eq!(listed["gone"], gone);
        assert_eq!(only(&rig)["project_gone"], !replaced);
    }
}

/// The same for a pasted token, of which nothing is saved: the test of the project it led to is not
/// kept for the project that a file brought meanwhile.
#[test]
fn a_test_of_the_token_before_is_none_of_an_imported_connection() {
    covers!("LOC-041", "SEC-009");
    let rig = rig();
    let token = json!({
        "token": "a-token-made-for-this-test", "project_id": "demo-project",
        "environment": "staging",
    });
    let added = rig.run("connections.add_access_token", &token).unwrap();
    let id = added["connection"]["id"].as_str().unwrap();
    rig.google.set(|google| google.holds_services = true);
    let mut running = rig.start("connections.test", &json!({ "connection": id }), None);
    rig.spawner.run_until_stalled();
    assert!(!running.is_ended(), "it waits for its answer");
    turned(&rig, id, &json!({ "projectId": "demo-third" }));
    rig.google.gate.release();
    rig.spawner.run_until_stalled();
    block_on(running.outcome()).unwrap().unwrap();
    let now = only(&rig);
    assert_eq!(now["project_id"], "demo-third");
    assert_eq!(now["last_test"], Value::Null);
    assert_eq!(now["last_used"], Value::Null);
}

/// An account that cannot reach the project of the connection is not kept, and the refusal says why.
#[test]
fn an_account_that_cannot_reach_the_project_is_not_given() {
    covers!("LOC-041", "CON-101");
    let everything = scopes_of(&SignInService::ALL);
    let nothing = String::from("openid email");
    for (status, granted, reason) in [
        (404, &everything, "project_unknown"),
        (403, &everything, "refused"),
        (200, &nothing, "not_granted"),
    ] {
        let rig = rig();
        let shop = stranded(&rig);
        rig.google.set(|google| google.granted.clone_from(granted));
        let account = rig.keep_account();
        rig.google.set(|google| google.services_answer = status);
        let before = only(&rig);
        let answer = rig
            .run("connections.set_credential", &give(&shop, &account))
            .unwrap();
        assert_eq!(answer["not_given"], reason);
        assert_eq!(answer["connection"], before);
        assert_eq!(answer["test"]["services"].as_array().unwrap().len(), 4);
        assert_eq!(only(&rig), before, "{reason}");
        assert_eq!(rig.accounts()[0]["connections"], json!([]));
    }
}

/// An account whose sign-in Google ended, or whose client it refused, needs its user and not another
/// try: the answer tells the two apart, and from no answer (CON-130).
#[test]
fn an_account_that_needs_its_user_is_not_told_as_out_of_reach() {
    covers!("CON-101", "CON-130");
    let ended = "auth.google.renewal.grant_ended";
    let client = "auth.google.renewal.client_refused";
    for (what, reason, category, said) in [
        ("grant", "sign_in_ended", Category::Auth, ended),
        ("client", "client_refused", Category::Auth, client),
        ("answer", "failed", Category::Network, "network.connect"),
    ] {
        let rig = rig();
        let shop = stranded(&rig);
        let account = rig.keep_account();
        rig.google.set(|google| match what {
            "grant" => google.ends_grants = true,
            "client" => google.refused_secret = Some(CLIENT_SECRET.to_owned()),
            _ => google.unreachable = true,
        });
        let rig = rig.restarted();
        let before = only(&rig);
        let answer = rig
            .run("connections.set_credential", &give(&shop, &account))
            .unwrap();
        assert_eq!(answer["not_given"], reason, "{answer}");
        for service in answer["test"]["services"].as_array().unwrap() {
            assert_eq!(service["code"], said, "{service}");
        }
        let why: NotGiven = serde_json::from_value(answer["not_given"].clone()).unwrap();
        let error = why.to_error();
        assert_eq!(error.category(), category);
        assert_eq!(error.fact("reason").unwrap().to_string(), reason);
        assert_eq!(only(&rig), before);
    }
}

/// What the test of an account that is not given learns of the account itself is said by the account
/// and by every connection that uses it, with the step that helps, until that step is done
/// (CON-130, CON-133).
#[test]
fn an_account_that_needs_its_user_says_so_itself_and_at_its_connections() {
    covers!("CON-130", "CON-133", "CON-101");
    for (what, next) in [("grant", "sign_in_again"), ("client", "supply_client")] {
        let rig = rig();
        let shop = stranded(&rig);
        let account = rig.keep_account();
        rig.add_project(&account, "demo-other");
        rig.google.set(|google| match what {
            "grant" => google.ends_grants = true,
            _ => google.refused_secret = Some(CLIENT_SECRET.to_owned()),
        });
        let rig = rig.restarted();
        let states = || {
            let listed = rig.run("connections.list", &json!({})).unwrap();
            let all = listed["connections"].as_array().unwrap().clone();
            let other = all.iter().find(|one| one["id"] != json!(shop)).unwrap();
            (rig.accounts()[0]["state"].clone(), other["state"].clone())
        };
        assert_eq!(states().0["state"], "ready");
        assert_eq!(states().1["state"], "ready");
        rig.run("connections.set_credential", &give(&shop, &account))
            .unwrap();
        for state in [states().0, states().1] {
            assert_eq!(state["state"], "needs_attention", "{what}");
            assert_eq!(state["next"], next);
        }
        if what == "client" {
            let client = rig.accounts()[0]["client"]["id"].clone();
            let again = json!({
                "name": "Mine again", "client_id": CLIENT_ID, "secret": "standin-secret-2",
                "client": client,
            });
            rig.run("connections.google_client.set", &again).unwrap();
        } else {
            rig.google.set(|google| google.ends_grants = false);
            let given = rig.run("connections.set_credential", &give(&shop, &account));
            assert_eq!(given.unwrap()["not_given"], Value::Null);
        }
        assert_eq!(states().0["state"], "ready", "{what}");
        assert_eq!(states().1["state"], "ready", "{what}");
    }
}

/// The state of the account and those of its connections, by project.
fn standing(rig: &Rig) -> (Value, std::collections::BTreeMap<String, Value>) {
    let listed = rig.run("connections.list", &json!({})).unwrap();
    let all = listed["connections"].as_array().unwrap();
    let of = |one: &Value| {
        let project = one["project_id"].as_str().unwrap().to_owned();
        (project, one["state"]["state"].clone())
    };
    let account = rig.accounts()[0]["state"]["state"].clone();
    (account, all.iter().map(of).collect())
}

/// An account with a connection to `demo-other` that can be written to and one to `demo-third` that
/// is read-only, whose client was refused when it was tried for a connection that has none; the
/// connection that works, the one that needs an account, and the account.
fn refused_when_tried() -> (Rig, String, String, String) {
    let rig = rig();
    let shop = stranded(&rig);
    let account = rig.keep_account();
    let id = |added: &Value| added["connection"]["id"].as_str().unwrap().to_owned();
    let other = id(&rig.add_project(&account, "demo-other"));
    let third = id(&rig.add_project(&account, "demo-third"));
    let read_only = json!({
        "connection": third, "name": "Third", "read_only": true, "colour": null, "notes": "",
        "request_concurrency": 7,
    });
    rig.run_confirmed("connections.update", &read_only, Some("demo-third"))
        .unwrap();
    rig.google
        .set(|google| google.refused_secret = Some(CLIENT_SECRET.to_owned()));
    let rig = rig.restarted();
    let _ = rig.engine.take_changes();
    let given = rig.run("connections.set_credential", &give(&shop, &account));
    assert_eq!(given.unwrap()["not_given"], "client_refused");
    let changed = rig.engine.take_changes().connections;
    assert_eq!(changed.accounts, [account.clone()].into());
    assert_eq!(changed.changed, [other.clone(), third].into());
    let (of_account, connections) = standing(&rig);
    assert_eq!(of_account, "needs_attention");
    assert_eq!(connections["demo-other"], "needs_attention");
    assert_eq!(connections["demo-third"], "needs_attention", "read-only");
    (rig, other, shop, account)
}

/// Google accepts the client again, and the user's test of one connection finds it: the account and
/// each of its connections say so, and its projects are listed (CON-130).
#[test]
fn a_good_test_of_one_connection_ends_what_was_said_of_the_account() {
    covers!("CON-130", "CON-133");
    let (rig, other, _, account) = refused_when_tried();
    // A test without an answer, and one that is refused, end nothing.
    rig.google.set(|google| google.unreachable = true);
    rig.run("connections.test", &json!({ "connection": other }))
        .unwrap();
    assert_eq!(standing(&rig).0, "needs_attention");
    rig.google.set(|google| google.unreachable = false);
    rig.run("connections.test", &json!({ "connection": other }))
        .unwrap();
    assert_eq!(standing(&rig).0, "needs_attention");

    rig.google.set(|google| google.refused_secret = None);
    let _ = rig.engine.take_changes();
    let tested = rig
        .run("connections.test", &json!({ "connection": other }))
        .unwrap();
    assert_eq!(tested["connection"]["state"]["state"], "ready");
    let changed = rig.engine.take_changes().connections;
    assert_eq!(changed.accounts, [account.clone()].into());
    assert_eq!(changed.changed.len(), 2, "the read-only one is announced");
    let (of_account, connections) = standing(&rig);
    assert_eq!(of_account, "ready");
    assert_eq!(connections["demo-other"], "ready");
    assert_eq!(connections["demo-third"], "ready");
    rig.run("projects.list", &json!({ "account": account }))
        .unwrap();
}

/// What an old refusal said keeps no listing from asking Google, neither one of a test nor one of
/// the listing itself; a listing that gets a token ends it for the account and its connections.
#[test]
fn a_listing_the_user_asks_for_asks_google_again() {
    covers!("CON-051", "CON-110", "CON-130");
    let (rig, _, _, account) = refused_when_tried();
    let listing = json!({ "account": account });
    // Refused by Google each time, not by what is remembered.
    for _ in 0..2 {
        let asked = rig.google.to("/token").len();
        assert!(rig.run("projects.list", &listing).is_err());
        assert_eq!(rig.google.to("/token").len(), asked + 1);
    }
    // Nobody asked for it here: it waits for the user.
    let asked = rig.google.to("/token").len();
    let mut script =
        rig.engine
            .by(Caller::Script)
            .invoke_with("projects.list", &listing, Options::default());
    rig.spawner.run_until_stalled();
    assert!(block_on(script.outcome()).unwrap().is_err());
    assert_eq!(rig.google.to("/token").len(), asked);

    rig.google.set(|google| google.refused_secret = None);
    rig.run("projects.list", &listing).unwrap();
    let (of_account, connections) = standing(&rig);
    assert_eq!(of_account, "ready");
    assert!(
        connections
            .values()
            .filter(|state| *state == "ready")
            .count()
            == 2
    );
}

/// Without an answer from Google nothing is known to have changed: what it refused before stands,
/// after the user's listing and after the user's test (CON-053).
#[test]
fn asking_again_without_an_answer_leaves_the_refusal() {
    covers!("CON-053", "CON-130", "CON-051");
    let cases = [
        ("network.connect", None),
        ("network.timeout", Some(NoRenewal::TimesOut)),
        (
            "auth.google.renewal.unavailable",
            Some(NoRenewal::Status(503)),
        ),
    ];
    let commands = ["projects.list", "connections.test"];
    for (command, (error, failure)) in commands
        .into_iter()
        .flat_map(|command| cases.map(|case| (command, case)))
    {
        let rig = rig();
        rig.set_client();
        rig.google
            .set(|google| google.granted = scopes_of(&SignInService::ALL));
        let account = rig.keep_account();
        let shop = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
        let params = if command == "projects.list" {
            json!({ "account": account })
        } else {
            json!({ "connection": shop })
        };
        rig.google.set(|google| google.ends_grants = true);
        let rig = rig.restarted();
        let _ = rig.run(command, &params);
        assert_eq!(standing(&rig).0, "needs_attention", "{command}");
        rig.google.set(|google| match failure {
            None => google.unreachable = true,
            failure => google.no_renewal = failure,
        });
        let _ = rig.engine.take_changes();
        let answer = rig.run(command, &params);
        if command == "projects.list" {
            assert_eq!(code(answer), error);
        }
        assert_eq!(standing(&rig).0, "needs_attention", "{command}");
        let announced = rig.engine.take_changes().connections.accounts;
        assert!(announced.is_empty(), "{command}");
    }
}

/// An account with two connections that both had what they need, where Google then refused a renewal
/// of the second alone; the first and the account hold a token when `held`, and else none.
fn one_refused(held: bool) -> (Rig, String, String) {
    let rig = rig();
    rig.set_client();
    rig.google
        .set(|google| google.granted = scopes_of(&SignInService::ALL));
    let account = rig.keep_account();
    let id = |added: &Value| added["connection"]["id"].as_str().unwrap().to_owned();
    let first = id(&rig.add_project(&account, "demo-project"));
    let second = id(&rig.add_project(&account, "demo-other"));
    rig.clock.advance(Duration::from_secs(2 * 60 * 60));
    if held {
        rig.run("connections.test", &json!({ "connection": first }))
            .unwrap();
        rig.run("projects.list", &json!({ "account": account }))
            .unwrap();
    }
    rig.google.set(|google| google.ends_grants = true);
    let asked = rig.run("firestore.databases.list", &json!({ "connection": second }));
    assert!(asked.is_err());
    rig.google.set(|google| google.ends_grants = false);
    let (of_account, connections) = standing(&rig);
    assert_eq!(of_account, "needs_attention");
    assert_eq!(connections["demo-project"], "ready");
    assert_eq!(connections["demo-other"], "needs_attention");
    (rig, first, account)
}

/// A test says that the account is well only when Google gave it a token meanwhile, refused it none,
/// and a service took it (CON-130).
#[test]
fn a_test_that_shows_too_little_ends_no_refusal() {
    covers!("CON-130");
    for case in ["no new token", "one refused", "token not accepted", "good"] {
        let (rig, first, _) = one_refused(case == "no new token");
        rig.google.set(|google| match case {
            "no new token" => google.no_renewal = Some(NoRenewal::Status(503)),
            "one refused" => google.grant_lasts = Some(2),
            "token not accepted" => google.services_answer = 401,
            _ => {}
        });
        rig.run("connections.test", &json!({ "connection": first }))
            .unwrap();
        let other = standing(&rig).1["demo-other"].clone();
        let wanted = if case == "good" {
            "ready"
        } else {
            "needs_attention"
        };
        assert_eq!(other, wanted, "{case}");
    }
}

/// What an ordinary request finds out of an account is announced as what a listing or a test does,
/// also when nobody waits for the renewal any more, and nothing is when all stays as it was
/// (CON-130, UX-363).
#[test]
fn what_an_ordinary_request_finds_of_an_account_is_announced() {
    covers!("CON-130", "CON-053", "UX-363");
    let rig = rig();
    rig.set_client();
    rig.google
        .set(|google| google.granted = scopes_of(&SignInService::ALL));
    let account = rig.keep_account();
    let id = |added: &Value| added["connection"]["id"].as_str().unwrap().to_owned();
    let first = id(&rig.add_project(&account, "demo-project"));
    let second = id(&rig.add_project(&account, "demo-other"));
    let ask = |connection: &str| {
        let connection = json!({ "connection": connection });
        let _ = rig.run("firestore.databases.list", &connection);
        let changed = rig.engine.take_changes().connections;
        (changed.changed, changed.accounts)
    };
    let none = std::collections::BTreeSet::new;
    rig.clock.advance(Duration::from_secs(2 * 60 * 60));
    let _ = rig.engine.take_changes();
    assert_eq!(ask(&first), (none(), none()), "all is well");
    rig.clock.advance(Duration::from_secs(2 * 60 * 60));

    rig.google.set(|google| {
        google.ends_grants = true;
        google.holds_renewals = true;
    });
    let connection = json!({ "connection": first });
    let running = rig.start("firestore.databases.list", &connection, None);
    rig.spawner.run_until_stalled();
    assert!(!running.is_ended(), "it waits for a token");
    drop(running);
    rig.google.gate.release();
    rig.spawner.run_until_stalled();
    let changed = rig.engine.take_changes().connections;
    assert_eq!(changed.changed, [first.clone()].into());
    assert_eq!(changed.accounts, [account.clone()].into());

    assert_eq!(ask(&first), (none(), none()), "it still does");
    let only_the_second = ([second.clone()].into(), none());
    assert_eq!(ask(&second), only_the_second, "the account already did");

    rig.google.set(|google| google.ends_grants = false);
    rig.run("connections.test", &connection).unwrap();
    let changed = rig.engine.take_changes().connections;
    assert_eq!(changed.changed, [first.clone(), second].into());
    assert_eq!(changed.accounts, [account].into());
    assert_eq!(ask(&first), (none(), none()), "all is well again");
}

/// Whatever reads the connections again forgets that the account was refused, and shows it as well:
/// a refusal that comes after is announced again (CON-130, LOC-042).
#[test]
fn a_refusal_after_the_connections_were_cleared_is_announced_again() {
    covers!("CON-130", "LOC-042");
    let rig = rig();
    rig.set_client();
    let account = rig.keep_account();
    rig.google.set(|google| google.ends_grants = true);
    let rig = rig.restarted();
    let listing = json!({ "account": account });
    for round in ["first", "after the clearing"] {
        assert_eq!(rig.accounts()[0]["state"]["state"], "ready", "{round}");
        let _ = rig.engine.take_changes();
        assert!(rig.run("projects.list", &listing).is_err());
        let state = rig.accounts()[0]["state"]["state"].clone();
        assert_eq!(state, "needs_attention", "{round}");
        let announced = rig.engine.take_changes().connections.accounts;
        assert_eq!(announced, [account.clone()].into(), "{round}");
        let family = json!({ "family": "connections" });
        rig.run_confirmed("data.clear", &family, Some("connections"))
            .unwrap();
    }
}

/// A read-only connection reads files with a scope that no other connection asks for. When Google
/// refuses that renewal, the account says so as the connection does (CON-130, CON-013).
#[test]
fn a_refusal_of_a_read_only_scope_is_one_of_the_account() {
    covers!("CON-130", "CON-013");
    let rig = rig();
    rig.set_client();
    let read_only = firecraft_auth::scopes::DEVSTORAGE_READ_ONLY;
    let granted = format!("{} {read_only}", scopes_of(&SignInService::ALL));
    rig.google.set(|google| google.granted = granted);
    let account = rig.keep_account();
    let shop = rig.add_project(&account, "demo-project")["connection"]["id"].clone();
    let change = json!({
        "connection": shop, "name": "Shop", "read_only": true, "colour": null, "notes": "",
        "request_concurrency": 7,
    });
    rig.run_confirmed("connections.update", &change, Some("demo-project"))
        .unwrap();
    let _ = rig.engine.take_changes();
    rig.google.set(|google| google.ends_grants = true);
    let id = firecraft_store::records::RecordId::parse(shop.as_str().unwrap()).unwrap();
    let scopes = firecraft_auth::scopes_for(
        firecraft_auth::ScopeNeed::StorageObjects,
        firecraft_auth::Access::ReadOnly,
    );
    let driver = &rig.engine.local().net().driver;
    driver.renewal_requested(&id, scopes).unwrap();
    rig.spawner.run_until_stalled();
    let (of_account, connections) = standing(&rig);
    assert_eq!(connections["demo-project"], "needs_attention");
    assert_eq!(of_account, "needs_attention");
    let announced = rig.engine.take_changes().connections.accounts;
    assert_eq!(announced, [account].into());
}

/// One of an account's connections was refused, and the user lists the projects of another while the
/// token endpoint gives no answer: the tokens that one holds, which still work, are used on, for the
/// listing and for every other request (CON-050, CON-130).
#[test]
fn a_listing_gives_up_no_token_before_google_has_answered() {
    covers!("CON-050", "CON-130");
    let (rig, first, _) = one_refused(true);
    let connection = json!({ "connection": first });
    rig.google
        .set(|google| google.no_renewal = Some(NoRenewal::Status(503)));
    let asked = rig.google.to("/token").len();
    rig.run("projects.list", &connection).unwrap();
    assert_eq!(rig.google.to("/token").len(), asked + 1);
    let sent = |rig: &Rig| {
        let received = rig.google.received();
        let of = |one: &&Received| one.host == "firestore.googleapis.com";
        received.iter().filter(of).count()
    };
    let before = sent(&rig);
    let _ = rig.run("firestore.databases.list", &connection);
    assert_eq!(sent(&rig), before + 1, "it was sent with the token held");
    assert_eq!(rig.google.to("/token").len(), asked + 1);
    assert_eq!(standing(&rig).0, "needs_attention");
}

/// The user's test of a connection that holds tokens waits for the new ones when its account needs
/// attention, since they show whether that still stands. It asks for no more of them than the test
/// of an account that is well (CON-130).
#[test]
fn a_good_test_with_tokens_held_ends_a_refusal() {
    covers!("CON-130", "CON-051");
    let (rig, first, _) = one_refused(true);
    let connection = json!({ "connection": first });
    rig.google.set(|google| google.holds_renewals = true);
    let asked = rig.google.to("/token").len();
    let mut testing = rig.start("connections.test", &connection, None);
    rig.spawner.run_until_stalled();
    assert!(!testing.is_ended(), "it waits for Google's answer");
    rig.google.gate.release();
    rig.spawner.run_until_stalled();
    block_on(testing.outcome()).unwrap().unwrap();
    assert_eq!(standing(&rig).0, "ready");
    assert_eq!(standing(&rig).1["demo-other"], "ready");
    let marked = rig.google.to("/token").len() - asked;
    rig.run("connections.test", &connection).unwrap();
    let well = rig.google.to("/token").len() - asked - marked;
    assert_eq!(marked, well);
}

/// A token endpoint that never answers, where nothing else ends the request, holds up neither the
/// user's test nor the listing of a connection that holds tokens for longer than thirty seconds;
/// they go on with those, and the refusal stays (CON-130).
#[test]
fn a_renewal_that_never_ends_is_waited_for_thirty_seconds() {
    covers!("CON-130", "CON-050");
    for command in ["connections.test", "projects.list"] {
        let (rig, first, _) = one_refused(true);
        rig.google.set(|google| google.holds_renewals = true);
        let mut running = rig.start(command, &json!({ "connection": first }), None);
        rig.spawner.run_until_stalled();
        rig.clock.advance(Duration::from_secs(29));
        rig.spawner.run_until_stalled();
        assert!(!running.is_ended(), "{command} waits for the answer");
        rig.clock.advance(Duration::from_secs(1));
        rig.spawner.run_until_stalled();
        assert!(running.is_ended(), "{command} goes on without it");
        let answer = block_on(running.outcome()).unwrap().unwrap();
        if command == "connections.test" {
            let services = answer["test"]["services"].as_array().unwrap();
            let failed = |one: &Value| one["outcome"] == "failed";
            assert!(!services.iter().any(failed), "{answer}");
        }
        assert_eq!(standing(&rig).0, "needs_attention", "{command}");
    }
}

/// The account holds a token when Google refuses one of its connections: a listing of the user
/// asks for a new one, which ends the refusal, and a script's uses the one held, which says nothing
/// (CON-130).
#[test]
fn a_listing_ends_a_refusal_only_with_a_new_token() {
    covers!("CON-130", "CON-051");
    let (rig, _, account) = one_refused(true);
    let listing = json!({ "account": account });
    let asked = rig.google.to("/token").len();
    let mut script =
        rig.engine
            .by(Caller::Script)
            .invoke_with("projects.list", &listing, Options::default());
    rig.spawner.run_until_stalled();
    block_on(script.outcome()).unwrap().unwrap();
    assert_eq!(rig.google.to("/token").len(), asked);
    assert_eq!(standing(&rig).0, "needs_attention");
    rig.run("projects.list", &listing).unwrap();
    assert_eq!(rig.google.to("/token").len(), asked + 1);
    assert_eq!(standing(&rig).0, "ready");
    assert_eq!(standing(&rig).1["demo-other"], "ready");
}

/// What was said of the account holds back no request of a connection that Google did not refuse
/// itself (CON-130).
#[test]
fn a_connection_that_was_told_of_a_refusal_asks_google_itself() {
    covers!("CON-130");
    let (rig, other, _, _) = refused_when_tried();
    rig.google.set(|google| google.refused_secret = None);
    let asked = rig.google.to("/token").len();
    // The stand-in's answer is no list of databases: what counts is that Google was asked.
    let _ = rig.run("firestore.databases.list", &json!({ "connection": other }));
    assert_eq!(rig.google.to("/token").len(), asked + 1);
    assert_eq!(standing(&rig).1["demo-other"], "ready");
}

/// The client is supplied again while an account is tested with the one before: what that test found
/// is not true of the account any more, and is not said of it (CON-133).
#[test]
fn a_test_with_the_client_before_says_nothing_of_the_account_with_the_next_one() {
    covers!("CON-130", "CON-133");
    let rig = rig();
    let shop = stranded(&rig);
    let account = rig.keep_account();
    rig.google.set(|google| {
        google.holds_renewals = true;
        google.refused_secret = Some(CLIENT_SECRET.to_owned());
    });
    let rig = rig.restarted();
    let mut giving = rig.start("connections.set_credential", &give(&shop, &account), None);
    rig.spawner.run_until_stalled();
    assert!(!giving.is_ended(), "its test waits for a token");
    let client = rig.accounts()[0]["client"]["id"].clone();
    let again = json!({
        "name": "Mine again", "client_id": CLIENT_ID, "secret": "standin-secret-2",
        "client": client,
    });
    rig.run("connections.google_client.set", &again).unwrap();
    rig.google.gate.release();
    rig.spawner.run_until_stalled();
    let ended = block_on(giving.outcome()).unwrap().unwrap();
    assert_eq!(ended["not_given"], "client_refused");
    assert_eq!(rig.accounts()[0]["state"]["state"], "ready");
}

/// When every API of the project is disabled, the answer names each with the command that enables it,
/// exactly as adding the project does (CON-103).
#[test]
fn an_account_that_is_not_given_leaves_what_each_service_needs() {
    covers!("CON-101", "CON-103");
    let rig = rig();
    let shop = stranded(&rig);
    let account = rig.keep_account();
    rig.google.set(|google| {
        google.granted = scopes_of(&SignInService::ALL);
        google.disabled = true;
    });
    let account_params = give(&shop, &account);
    let answer = rig
        .run("connections.set_credential", &account_params)
        .unwrap();
    assert_eq!(answer["not_given"], "refused");
    let services = answer["test"]["services"].as_array().unwrap();
    let refused = services
        .iter()
        .filter(|service| service["outcome"] == "refused");
    for service in refused.clone() {
        let api = service["api"]["shown"].as_str().unwrap();
        assert_eq!(service["remedy"]["kind"], "enable_service", "{service}");
        assert_eq!(
            service["remedy"]["command"],
            format!("gcloud services enable {api} --project=demo-project"),
        );
    }
    assert!(refused.count() > 0, "{answer}");
    let added = rig.add_project(&account, "demo-project");
    assert_eq!(added["test"], answer["test"]);
}

/// Only a connection of a Google account that has none is given one, and only one that is signed in
/// and is not being signed out.
#[test]
fn an_account_is_given_only_where_one_is_missing() {
    covers!("LOC-041", "CON-106");
    let rig = rig();
    let shop = stranded(&rig);
    let account = rig.keep_account();
    let has = rig.add_project(&account, "demo-other")["connection"]["id"].clone();
    let pasted = rig
        .run(
            "connections.add_access_token",
            &json!({
                "token": "a-token-made-for-this-test", "project_id": "demo-third",
                "environment": "staging",
            }),
        )
        .unwrap()["connection"]["id"]
        .clone();
    let sent = rig.google.received().len();
    let mut both = give(&shop, &account);
    both["token"] = json!("a-token-made-for-this-test");
    let of = |connection: &Value| give(connection.as_str().unwrap(), &account);
    let refused = [
        (of(&has), "connections.has_credential"),
        (of(&pasted), "connections.wrong_kind"),
        (give(&shop, &shop), super::NO_SUCH_ACCOUNT.as_str()),
        (both, "connections.setting_invalid"),
    ];
    for command in ["connections.check_credential", "connections.set_credential"] {
        for (params, wanted) in &refused {
            let refused = rig.run_confirmed(command, params, Some("Shop"));
            assert_eq!(code(refused), *wanted, "{command}");
        }
    }
    let running = signs_out(&rig, &account);
    let refused = rig.run("connections.set_credential", &give(&shop, &account));
    assert_eq!(code(refused), super::SIGNING_OUT.as_str());
    let since = rig.google.received().split_off(sent);
    assert!(since.iter().all(|one| one.path == "/revoke"), "{since:?}");
    gives_up(&rig, running);
}

/// The account was chosen for the connection as it was shown. When its name, its tag, whether it is
/// read-only or its quota project is another by then, nothing is sent and nothing is given.
#[test]
fn an_account_is_given_only_to_the_connection_that_was_shown() {
    covers!("CON-101", "LOC-041");
    let rig = rig();
    let shop = stranded(&rig);
    let account = rig.keep_account();
    let quota = json!({ "kind": "project", "project_id": "demo-billing" });
    let billing: QuotaProject = serde_json::from_value(quota.clone()).unwrap();
    let update = json!({ "connection": shop, "quota_project": quota });
    rig.run_confirmed("connections.update", &update, Some("Shop"))
        .unwrap();
    let before = only(&rig);
    let sent = rig.google.received().len();
    let shown = |name: &str, tag, read_only, quota: &QuotaProject| {
        let given = Given::default().named(name.to_owned()).tagged(tag);
        given.read_only(read_only).quota(quota.clone())
    };
    let gives = |command: &str, given| {
        let interface = rig.engine.by(Caller::Interface);
        let mut running = interface.invoke_confirming(command, &give(&shop, &account), given);
        rig.spawner.run_until_stalled();
        block_on(running.outcome()).unwrap()
    };
    let own = QuotaProject::ConnectionProject;
    for command in ["connections.check_credential", "connections.set_credential"] {
        for (what, other) in [
            ("name", shown("Store", Tag::Production, true, &billing)),
            ("tag", shown("Shop", Tag::Staging, true, &billing)),
            ("read-only", shown("Shop", Tag::Production, false, &billing)),
            ("quota", shown("Shop", Tag::Production, true, &own)),
        ] {
            let refused = gives(command, other).unwrap_err();
            assert_eq!(refused.code(), CONFIRMATION_REQUIRED, "{command} {what}");
            assert_eq!(refused.fact("outdated"), Some(true.into()));
            assert_eq!(only(&rig), before, "{command} {what}");
        }
        assert_eq!(rig.google.received().len(), sent, "{command}");
        gives(command, shown("Shop", Tag::Production, true, &billing)).unwrap();
    }
    assert_eq!(only(&rig)["credential"], json!(account));
}

/// The store is let go while the account is tested. What the user changed meanwhile stays, and the
/// account is not given to a connection that leads elsewhere by then, or whose name or tag is not the
/// one that was shown, nor kept when it was signed out.
#[test]
fn what_changed_while_an_account_was_tested_is_respected() {
    covers!("LOC-041", "CON-106");
    for (what, refused) in [
        ("notes", None),
        ("name", Some(CONFIRMATION_REQUIRED.as_str())),
        ("tag", Some(CONFIRMATION_REQUIRED.as_str())),
        ("place", Some("connections.changed_meanwhile")),
        ("quota", Some("connections.changed_meanwhile")),
        // Whose access it had before is another's now, which was never compared.
        ("before", Some(CONFIRMATION_REQUIRED.as_str())),
        ("account", Some(super::NO_SUCH_ACCOUNT.as_str())),
    ] {
        let rig = rig();
        let shop = stranded(&rig);
        let account = rig.keep_account();
        rig.google.set(|google| google.holds_renewals = true);
        let rig = rig.restarted();
        let given = Given::default()
            .named("Shop".to_owned())
            .tagged(Tag::Production);
        let interface = rig.engine.by(Caller::Interface);
        let command = "connections.set_credential";
        let mut running = interface.invoke_confirming(command, &give(&shop, &account), given);
        rig.spawner.run_until_stalled();
        assert!(!running.is_ended(), "its test waits for a token");
        let change = |change: Value| {
            let mut params = json!({ "connection": shop });
            let all = params.as_object_mut().unwrap();
            all.extend(change.as_object().unwrap().clone());
            rig.run_confirmed("connections.update", &params, Some("Shop"))
                .unwrap();
        };
        match what {
            "notes" => change(json!({ "notes": "Ask twice" })),
            "name" => change(json!({ "name": "Store" })),
            "tag" => change(json!({ "environment": "staging" })),
            "quota" => change(json!({
                "quota_project": { "kind": "project", "project_id": "demo-third" },
            })),
            "place" => turned(&rig, &shop, &json!({ "projectId": "demo-third" })),
            "before" => turned(&rig, &shop, &json!({ "principal": OTHER_ADDRESS })),
            _ => {
                let out = json!({ "account": account });
                rig.google.set(|google| google.revoke = Revoke::Confirms);
                rig.run_confirmed("connections.remove_credential", &out, Some(ADDRESS))
                    .unwrap();
            }
        }
        rig.google.gate.release();
        rig.spawner.run_until_stalled();
        let ended = block_on(running.outcome()).unwrap();
        let now = only(&rig);
        if let Some(refused) = refused {
            assert_eq!(code(ended), refused, "{what}");
            assert_eq!(now["credential"], Value::Null, "{what}");
        } else {
            ended.unwrap();
            assert_eq!(now["notes"], "Ask twice");
            assert_eq!(now["credential"], json!(account));
        }
    }
}

/// While the account is tested its sign-out begins and goes on: the connection is refused the account
/// at once, and has none once the sign-out has ended (CON-106).
#[test]
fn an_account_whose_sign_out_began_during_its_test_is_not_given() {
    covers!("CON-106", "LOC-041");
    for answers in [200, 403] {
        let rig = rig();
        let shop = stranded(&rig);
        let account = rig.keep_account();
        rig.google.set(|google| {
            google.holds_renewals = true;
            google.services_answer = answers;
        });
        let rig = rig.restarted();
        let mut giving = rig.start("connections.set_credential", &give(&shop, &account), None);
        rig.spawner.run_until_stalled();
        assert!(!giving.is_ended(), "its test waits for a token");
        let running = signs_out(&rig, &account);
        rig.google.gate.release();
        rig.spawner.run_until_stalled();
        assert!(!running.is_ended(), "the sign-out goes on");
        assert!(giving.is_ended());
        let refused = block_on(giving.outcome()).unwrap();
        assert_eq!(code(refused), super::SIGNING_OUT.as_str(), "{answers}");
        assert_eq!(only(&rig)["credential"], Value::Null);
        assert_eq!(rig.accounts()[0]["connections"], json!([]));
        assert_eq!(gives_up(&rig, running)["removed"], json!([]));
        assert_eq!(only(&rig)["credential"], Value::Null);
        assert!(rig.accounts().is_empty());
    }
}

/// Imports the connection `id` over the one there is, with `change`.
fn turned(rig: &Rig, id: &str, change: &Value) {
    let params = replacing(rig, id, change);
    rig.run("settings.import", &params).unwrap();
}

/// What `settings.import` takes to bring the connection `id` over itself, with `change`.
fn replacing(rig: &Rig, id: &str, change: &Value) -> Value {
    let file = rig
        .run("settings.export", &json!({ "sections": ["connections"] }))
        .unwrap();
    let mut file: Value = serde_json::from_str(file["contents"].as_str().unwrap()).unwrap();
    let all = file["connections"].as_array_mut().unwrap();
    all.retain(|it| it["id"] == id);
    let one = all[0].as_object_mut().unwrap();
    one.extend(change.as_object().unwrap().clone());
    let confirmed = ["environment", "credential", "hosts"];
    let confirmed = confirmed.map(|what| format!("connection:{id}:{what}"));
    json!({
        "contents": file.to_string(), "sections": ["connections"], "apply": true,
        "confirmed": confirmed,
        "connections": [{ "id": id, "choice": "replace" }],
    })
}
