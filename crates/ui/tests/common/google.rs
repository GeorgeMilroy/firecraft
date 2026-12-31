//! What the tests of Google sign-in in the interface share: an app over an engine that has the
//! sign-in ports, where a stand-in browser answers the engine's loopback listener and a stand-in
//! Google answers the token, revocation and project endpoints. Nothing here reaches a network, a
//! browser or a real account: the addresses, the client and the projects are made up.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "test code: the counts here are small and fixed by the test"
)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use firecraft_engine::commands::connections::{
    Duplicate, DuplicateParams, List as ListConnections, ListParams,
};
use firecraft_engine::commands::google::{
    ListAccounts, ListAccountsParams, ListClients, ListClientsParams, SetClient, SetClientParams,
};
use firecraft_engine::connections::google::{AccountView, ClientView, GooglePorts};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{
    About, BuildInfo, Caller, Engine, NetworkPorts, Notify, Ports, SecretText, commands,
};
use firecraft_model::{Category, Error, UtcTime, error_code};
use firecraft_ports::capability::reasons;
use firecraft_ports::fakes::{FakeClock, FakeFilePicker, FakeLogSink, FakeOpener, FakeSigner};
use firecraft_ports::{
    BodyStream, BoxFuture, CapabilityReport, EgressPolicy, FilePicker, HttpClient, HttpRequest,
    HttpResponse, LocalListener, Logger, LoopbackListener, LoopbackStream, Opener, PlatformKind,
    PortKind, Support, Url,
};
use firecraft_ui::app::{App, Host};

use super::adding::finished;
use super::{COMMIT, Gate, Rig, Saved, Shell, VERSION, settle};

/// The address of the account that signs in.
pub const ADDRESS: &str = "someone@example.com";
/// The address of another account.
pub const OTHER_ADDRESS: &str = "someone-else@example.com";
const SUB: &str = "100000000000000000001";
const OTHER_SUB: &str = "100000000000000000002";
/// The ID of the OAuth client the tests supply: made up, in the form of a desktop client's.
pub const CLIENT_ID: &str = "1234-synthetic.apps.googleusercontent.com";
/// Its secret: made up.
pub const CLIENT_SECRET: &str = "synthetic-client-secret";
/// The project the account reaches.
pub const PROJECT: &str = "demo-project";
/// Another project it reaches.
pub const OTHER_PROJECT: &str = "demo-other";
/// The display name of [`PROJECT`].
pub const PROJECT_NAME: &str = "Demo project";
/// The scope that lists the Firebase projects.
pub const PROJECTS_SCOPE: &str = "https://www.googleapis.com/auth/firebase.readonly";
/// The scope of Cloud Firestore.
pub const FIRESTORE_SCOPE: &str = "https://www.googleapis.com/auth/datastore";
/// The permission a refused listing names.
pub const LIST_PERMISSION: &str = "firebase.projects.list";

/// An OAuth client file of a desktop app, with [`CLIENT_ID`] and [`CLIENT_SECRET`].
pub fn client_file() -> String {
    format!(
        r#"{{"installed":{{"client_id":"{CLIENT_ID}","project_id":"{PROJECT}","auth_uri":"https://accounts.google.com/o/oauth2/auth","token_uri":"https://oauth2.googleapis.com/token","{}":"{CLIENT_SECRET}","redirect_uris":["http://localhost"]}}}}"#,
        ["client", "secret"].join("_")
    )
}

/// A client file of a web application, which cannot answer a desktop program.
pub fn web_client_file() -> String {
    format!(
        r#"{{"web":{{"client_id":"{CLIENT_ID}","{}":"{CLIENT_SECRET}"}}}}"#,
        ["client", "secret"].join("_")
    )
}

/// A desktop client file without a secret, which the engine refuses when it is saved.
pub fn client_file_without_secret() -> String {
    format!(r#"{{"installed":{{"client_id":"{CLIENT_ID}","project_id":"{PROJECT}"}}}}"#)
}

// ----- the stand-in Google ---------------------------------------------------------------------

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

/// How the revocation endpoint answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Revoke {
    Confirms,
    Refuses,
    NeverAnswers,
}

/// How the listing of the projects answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projects {
    /// One page with the projects.
    Listed,
    /// Refused for want of a permission, naming it.
    Refused,
    /// Always one page more: the listing stops after its last page.
    Endless,
}

struct GoogleState {
    sub: String,
    email: String,
    granted: String,
    gives_refresh_token: bool,
    /// How a renewal is refused, if it is: `invalid_grant` or `invalid_client`.
    renewal_refused: Option<&'static str>,
    revoke: Revoke,
    listing: Projects,
    projects: Vec<(String, String)>,
    /// The host and path of every request, in order.
    received: Vec<(String, String)>,
}

/// Google's endpoints, answering by host and path; while [`Google::gate`] is held, every answer
/// waits.
#[derive(Clone)]
pub struct Google {
    state: Arc<Mutex<GoogleState>>,
    pub gate: Gate,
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

fn denied(permission: &str) -> String {
    format!(
        r#"{{"error":{{"code":403,"status":"PERMISSION_DENIED","message":"denied","details":[{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"IAM_PERMISSION_DENIED","domain":"googleapis.com","metadata":{{"permission":"{permission}"}}}}]}}}}"#
    )
}

impl Google {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(GoogleState {
                sub: SUB.to_owned(),
                email: ADDRESS.to_owned(),
                granted: format!("openid email {PROJECTS_SCOPE}"),
                gives_refresh_token: true,
                renewal_refused: None,
                revoke: Revoke::Confirms,
                listing: Projects::Listed,
                projects: vec![
                    (PROJECT.to_owned(), PROJECT_NAME.to_owned()),
                    (OTHER_PROJECT.to_owned(), String::from("Other demo")),
                ],
                received: Vec::new(),
            })),
            gate: Gate::default(),
        }
    }

    /// From now on, the other account signs in on Google's page.
    pub fn signs_in_as_other(&self) {
        let mut state = self.state.lock().unwrap();
        state.sub = OTHER_SUB.to_owned();
        state.email = OTHER_ADDRESS.to_owned();
    }

    /// From now on, Google grants `scopes` besides `openid email`.
    pub fn grants(&self, scopes: &[&str]) {
        self.state.lock().unwrap().granted = format!("openid email {}", scopes.join(" "));
    }

    /// From now on, the exchange gives no refresh token.
    pub fn without_refresh_token(&self) {
        self.state.lock().unwrap().gives_refresh_token = false;
    }

    /// From now on, Google refuses every renewal: it ended the grant.
    pub fn ends_grants(&self) {
        self.state.lock().unwrap().renewal_refused = Some("invalid_grant");
    }

    /// From now on, Google refuses the OAuth client at every renewal.
    pub fn refuses_client(&self) {
        self.state.lock().unwrap().renewal_refused = Some("invalid_client");
    }

    /// From now on, the account reaches `count` projects, `demo-project-1` and on.
    pub fn set_projects(&self, count: usize) {
        self.state.lock().unwrap().projects = (1..=count)
            .map(|i| (format!("demo-project-{i}"), format!("Demo {i}")))
            .collect();
    }

    /// From now on, the revocation endpoint answers as `revoke`.
    pub fn revoke(&self, revoke: Revoke) {
        self.state.lock().unwrap().revoke = revoke;
    }

    /// From now on, the listing of the projects answers as `listing`.
    pub fn listing(&self, listing: Projects) {
        self.state.lock().unwrap().listing = listing;
    }

    /// The host and path of every request received, in order.
    pub fn received(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().received.clone()
    }

    /// How many requests reached `path`.
    pub fn sent_to(&self, path: &str) -> usize {
        self.received()
            .iter()
            .filter(|(_, received)| received == path)
            .count()
    }

    fn answer(&self, request: &HttpRequest) -> Option<HttpResponse> {
        let mut state = self.state.lock().unwrap();
        let url = request.url();
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let body = String::from_utf8_lossy(request.body()).into_owned();
        state.received.push((host.clone(), path.clone()));
        if host == "oauth2.googleapis.com" && path == "/revoke" {
            return match state.revoke {
                Revoke::Confirms => Some(response(200, "{}")),
                Revoke::Refuses => Some(response(400, r#"{"error":"invalid_token"}"#)),
                Revoke::NeverAnswers => None,
            };
        }
        if host == "oauth2.googleapis.com" && path == "/token" {
            if body.contains("grant_type=authorization_code") {
                let refresh = if state.gives_refresh_token {
                    String::from(r#","refresh_token":"synthetic-refresh""#)
                } else {
                    String::new()
                };
                return Some(response(
                    200,
                    &format!(
                        r#"{{"access_token":"synthetic-access","expires_in":3599,"token_type":"Bearer","scope":"{}"{refresh},"id_token":"{}"}}"#,
                        state.granted,
                        id_token(&state.sub, &state.email)
                    ),
                ));
            }
            if let Some(error) = state.renewal_refused {
                let status = if error == "invalid_client" { 401 } else { 400 };
                return Some(response(status, &format!(r#"{{"error":"{error}"}}"#)));
            }
            return Some(response(
                200,
                &format!(
                    r#"{{"access_token":"synthetic-renewed","expires_in":3599,"token_type":"Bearer","scope":"{}"}}"#,
                    state.granted
                ),
            ));
        }
        if host == "firebase.googleapis.com" && path == "/v1beta1/projects" {
            return Some(match state.listing {
                Projects::Refused => response(403, &denied(LIST_PERMISSION)),
                Projects::Listed | Projects::Endless => {
                    let first = !url.query().unwrap_or_default().contains("pageToken");
                    let results: Vec<String> = if first {
                        state
                            .projects
                            .iter()
                            .map(|(id, name)| {
                                format!(
                                    r#"{{"projectId":"{id}","displayName":"{name}","state":"ACTIVE"}}"#
                                )
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let next = if state.listing == Projects::Endless {
                        r#","nextPageToken":"more""#
                    } else {
                        ""
                    };
                    response(
                        200,
                        &format!(r#"{{"results":[{}]{next}}}"#, results.join(",")),
                    )
                }
            });
        }
        if host == "firebase.googleapis.com" {
            return Some(response(200, &project_answer(&path)));
        }
        Some(response(200, "{}"))
    }
}

impl HttpClient for Google {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let gate = self.gate.pass();
        Box::pin(async move {
            gate.await;
            firecraft_ports::http::admit(&EgressPolicy::fixed(), &request)?;
            match self.answer(&request) {
                Some(answered) => Ok(answered),
                None => std::future::pending().await,
            }
        })
    }
}

// ----- the stand-in browser and listener -------------------------------------------------------

/// What the browser does once the engine opens Google's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browsing {
    /// The redirect with a code.
    Answers,
    /// The redirect saying that the user refused.
    Refuses,
    /// The redirect with an error of Google's.
    GoogleError,
    /// A redirect with neither a code nor an error.
    Unusable,
    /// Nothing at all: the user never finishes.
    Silent,
    /// The browser cannot be opened.
    NotOpened,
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

/// The system browser and the loopback listener the engine signs in through.
#[derive(Clone)]
pub struct Browser {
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
        let browsing = *self.browsing.lock().unwrap();
        if browsing == Browsing::NotOpened {
            return Box::pin(async {
                Err(Error::new(
                    Category::Unsupported,
                    error_code!("browser.not_opened"),
                ))
            });
        }
        let state = url
            .query_pairs()
            .find(|(name, _)| name == "state")
            .map(|(_, value)| value.into_owned())
            .unwrap();
        let mut browser = self.state.lock().unwrap();
        browser.opened.push(url.clone());
        let answer = match browsing {
            Browsing::Answers => Some(format!("state={state}&code=4%2Fsynthetic&scope=x")),
            Browsing::Refuses => Some(format!("state={state}&error=access_denied")),
            Browsing::GoogleError => Some(format!("state={state}&error=invalid_scope")),
            Browsing::Unusable => Some(format!("state={state}")),
            Browsing::Silent | Browsing::NotOpened => None,
        };
        if let Some(answer) = answer {
            browser.pending.push_back(get(&answer));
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

    /// From now on, the browser does `browsing`.
    pub fn browse(&self, browsing: Browsing) {
        *self.browsing.lock().unwrap() = browsing;
    }

    /// How many listeners are open.
    pub fn listeners_open(&self) -> u32 {
        let state = self.state.lock().unwrap();
        state.bound - state.dropped
    }

    /// The pages the engine opened, in order.
    pub fn opened(&self) -> Vec<Url> {
        self.state.lock().unwrap().opened.clone()
    }
}

// ----- the rig ---------------------------------------------------------------------------------

/// A report like the desktop adapters' with the sign-in ports: the loopback listener and the
/// opener are there.
pub fn desktop_with_sign_in() -> CapabilityReport {
    let mut report = CapabilityReport::new();
    for port in PortKind::ALL {
        let support = match port {
            PortKind::Process => Support::Unsupported(reasons::NOT_BUILT_YET),
            _ => Support::Supported,
        };
        report = report.with(port, None, support);
    }
    report
}

/// An app whose engine saves to a device, reaches [`Google`] and signs in through [`Browser`],
/// with the fakes of the file picker and the opener, over a clock the test moves.
pub struct Signing {
    pub rig: Rig,
    pub saved: Saved,
    pub google: Google,
    pub browser: Browser,
    pub clock: FakeClock,
    pub picker: FakeFilePicker,
    pub opener: FakeOpener,
    pub engine: Engine,
}

impl Signing {
    /// The desktop app over a device where nothing is saved.
    pub fn new() -> Self {
        let saved = Saved::new();
        let mut rig = Rig::with_saved(&saved);
        rig.capabilities = desktop_with_sign_in();
        let picker = rig.files.clone().unwrap();
        let google = Google::new();
        let browser = Browser::new();
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
        let engine = engine(&rig, &saved, &google, &browser, &clock);
        Self {
            rig,
            saved,
            google,
            browser,
            clock,
            picker,
            opener: FakeOpener::new(),
            engine,
        }
    }

    /// The same device, Google, browser and clock, as the next run of the program finds them:
    /// nothing the engine held in memory is left. The harness of this one must be dropped first.
    pub fn restarted(self) -> Self {
        let saved = self.saved.after_restart();
        let mut rig = Rig::with_saved(&saved);
        rig.capabilities = desktop_with_sign_in();
        rig.preferences = self.rig.preferences;
        let picker = rig.files.clone().unwrap();
        let engine = engine(&rig, &saved, &self.google, &self.browser, &self.clock);
        Self {
            rig,
            saved,
            google: self.google,
            browser: self.browser,
            clock: self.clock,
            picker,
            opener: self.opener,
            engine,
        }
    }

    /// Mounts the app `width` by `height` screen points and lets the store open.
    pub fn mount(&self, width: f32, height: f32) -> Shell {
        let app = App::new(Host {
            platform: PlatformKind::Desktop,
            capabilities: self.rig.capabilities.clone(),
            engine: self.engine.clone(),
            spawner: Arc::new(self.rig.spawner.clone()),
            files: Some(Arc::new(self.picker.clone()) as Arc<dyn FilePicker>),
            opener: Some(Arc::new(self.opener.clone()) as Arc<dyn Opener>),
            storage: None,
            clock: Arc::new(self.clock.clone()),
            time_format: Arc::new(self.rig.time_format.clone()),
        });
        let mut harness = self.rig.mount_app(width, height, app);
        settle(&self.rig, &mut harness);
        harness
    }

    /// Runs the engine and the frames until neither has more to do.
    pub fn settle(&self, harness: &mut Shell) {
        settle(&self.rig, harness);
    }

    fn run<T>(&self, mut invocation: firecraft_engine::Invocation<T>) -> T {
        self.rig.spawner.run_until_stalled();
        finished(&mut invocation).unwrap().unwrap()
    }

    /// The saved connections.
    pub fn connections(&self) -> Vec<ConnectionView> {
        self.run(
            self.engine
                .by(Caller::Interface)
                .call::<ListConnections>(ListParams {}),
        )
        .connections
    }

    /// Saves a copy of the connection `of` with the name `name`.
    pub fn duplicate(&self, of: &str, name: String) {
        self.run(
            self.engine
                .by(Caller::Interface)
                .call::<Duplicate>(DuplicateParams {
                    connection: of.to_owned(),
                    name: Some(name),
                    read_only: None,
                    environment: None,
                }),
        );
    }

    /// The signed-in accounts.
    pub fn accounts(&self) -> Vec<AccountView> {
        self.run(
            self.engine
                .by(Caller::Interface)
                .call::<ListAccounts>(ListAccountsParams {}),
        )
        .accounts
    }

    /// The saved OAuth clients.
    pub fn clients(&self) -> Vec<ClientView> {
        self.run(
            self.engine
                .by(Caller::Interface)
                .call::<ListClients>(ListClientsParams {}),
        )
        .clients
    }

    /// Saves another client in the place of `client`, as another window of the user would.
    pub fn replaces_client(&self, client: String) {
        self.run(
            self.engine
                .by(Caller::Interface)
                .call::<SetClient>(SetClientParams {
                    name: String::from("Another"),
                    file: None,
                    client_id: Some(String::from("789-other.apps.googleusercontent.com")),
                    secret: Some(SecretText::new(String::from("made-up"))),
                    client: Some(client),
                }),
        );
    }

    /// Every record the store holds, as bytes.
    pub fn records(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        self.saved
            .kv
            .entries(firecraft_ports::kv::Table::new("records"))
    }
}

fn engine(
    rig: &Rig,
    saved: &Saved,
    google: &Google,
    browser: &Browser,
    clock: &FakeClock,
) -> Engine {
    let registry = commands::registry(About {
        build: BuildInfo {
            version: VERSION,
            commit: COMMIT,
            date: "2026-12-19",
        },
        platform: PlatformKind::Desktop,
        capabilities: rig.capabilities.clone(),
    })
    .unwrap();
    let ports = Ports {
        spawner: Arc::new(rig.spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock.clone())),
    };
    let context = Arc::clone(&rig.context);
    let notify: Arc<dyn Notify> = Arc::new(move || {
        if let Some(ctx) = context.get() {
            ctx.request_repaint();
        }
    });
    Engine::with_network(
        registry,
        ports,
        Some(saved.ports()),
        Some(NetworkPorts {
            http: Arc::new(google.clone()),
            signer: Arc::new(FakeSigner::new()),
            policy: EgressPolicy::fixed(),
            google: Some(GooglePorts {
                listener: Arc::new(browser.clone()),
                opener: Arc::new(browser.clone()),
            }),
            gcloud: None,
            emulators: firecraft_engine::connections::emulators::EmulatorReach::without_locators(
                firecraft_ports::PlatformKind::Desktop,
            ),
        }),
        Some(notify),
    )
}

/// The answer of `projects.get` at `path`: it names the project asked for, as Google's does.
fn project_answer(path: &str) -> String {
    let project = path.rsplit('/').next().unwrap_or_default();
    format!(r#"{{"projectId":"{project}","projectNumber":"123456789012"}}"#)
}
