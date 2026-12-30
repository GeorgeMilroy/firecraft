//! Google's endpoints and the emulators, played by one fake that answers by host and path and
//! remembers every request. Nothing here reaches a network.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{
    BodyStream, BoxFuture, ConditionalHosts, EgressPolicy, Header, HttpClient, HttpRequest,
    HttpResponse,
};
use firecraft_testkit::documents::{Documents, Mood};

use super::{ADDRESS, Gate, OTHER_PROJECT, PROJECT, PROJECT_NAME};

/// The scope that lists the Firebase projects.
pub const PROJECTS_SCOPE: &str = "https://www.googleapis.com/auth/firebase.readonly";
/// The scope of Cloud Firestore.
pub const FIRESTORE_SCOPE: &str = "https://www.googleapis.com/auth/datastore";

/// How the probes of a connection's services are answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Answer {
    #[default]
    Reachable,
    /// Refused for want of a permission.
    Refused,
    /// Refused since the API is disabled.
    Disabled,
    /// Nothing answers.
    Unreachable,
    /// The token endpoint refuses the key or the renewal (`invalid_grant`).
    RefuseTokens,
    /// The token endpoint refuses the key since its service account is disabled
    /// (`disabled_client`).
    DisabledAccount,
    /// The token endpoint refuses the OAuth client while it comes with the secret of
    /// `client_file` (`invalid_client`).
    RefuseClient,
    /// Every service refuses the token itself with 401, as one that is over or was revoked.
    RefuseAccess,
}

/// What the Emulator Hub does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hub {
    /// Nothing answers at its port.
    Stopped,
    /// It lists the Firestore emulator, and the Emulator UI names the project.
    ListsFirestore,
    /// It lists an emulator of a kind that is of no use here, and no other.
    ListsHosting,
    /// It takes the question and never answers.
    Hangs,
}

struct State {
    answer: Answer,
    /// The `Date` of the token endpoint's refusals, when a page can read it.
    date: Option<String>,
    /// Whether the revocation endpoint confirms, or `None` when it never answers.
    revokes: Option<bool>,
    /// Whether the listing of the projects is refused.
    listing_refused: bool,
    /// Whether each page of that listing names another one.
    listing_goes_on: bool,
    /// Whether a new sign-in comes with a refresh token.
    is_lasting: bool,
    granted: String,
    address: String,
    projects: Vec<(String, String)>,
    /// The emulators that run, as `host:port`, with what they answer at their root.
    emulators: Vec<(String, &'static str)>,
    hub: Hub,
    /// The project's Firestore, and the emulator's.
    documents: [Documents; 2],
    /// What becomes of the next commit, whose answer is lost with everything after it: whether it
    /// was applied.
    lost: Option<bool>,
    /// What others write right after the commit whose answer is lost, when what comes after it is
    /// answered: the path and the fields.
    between: Option<(String, serde_json::Value)>,
    /// How many requests to Firestore are answered once that commit was sent, when not all are.
    answered: Option<usize>,
    sent: Vec<String>,
    ever: Vec<String>,
    /// What the last request signed itself with.
    signed: Option<Vec<u8>>,
}

/// See the module documentation. While its gate is held, every answer waits.
#[derive(Clone)]
pub struct Network {
    state: Arc<Mutex<State>>,
    pub policy: EgressPolicy,
    pub gate: Gate,
}

struct Body(Option<Vec<u8>>);

impl BodyStream for Body {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.0.take().filter(|chunk| !chunk.is_empty());
        Box::pin(async move { Ok(chunk) })
    }
}

/// An answer that breaks off.
struct Broken;

impl BodyStream for Broken {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let broken = Error::new(Category::Network, error_code!("network.connect"));
        Box::pin(async move { Err(broken) })
    }
}

fn response(status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        headers: Vec::new(),
        body: Box::new(Body(Some(body.as_bytes().to_vec()))),
    }
}

const DENIED: &str = r#"{"error":{"code":403,"status":"PERMISSION_DENIED","message":"denied","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"IAM_PERMISSION_DENIED","domain":"googleapis.com","metadata":{"permission":"firebase.projects.list"}}]}}"#;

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

fn id_token(address: &str) -> String {
    let payload = format!(
        r#"{{"iss":"https://accounts.google.com","aud":"client.invalid","sub":"1{:020}","email":"{address}","email_verified":true,"iat":1,"exp":2}}"#,
        address.len()
    );
    format!(
        "eyJhbGciOiJSUzI1NiJ9.{}.not-a-signature",
        base64url(payload.as_bytes())
    )
}

impl Network {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                answer: Answer::default(),
                date: None,
                revokes: Some(true),
                listing_refused: false,
                listing_goes_on: false,
                is_lasting: true,
                granted: format!("openid email {PROJECTS_SCOPE} {FIRESTORE_SCOPE}"),
                address: ADDRESS.to_owned(),
                projects: vec![
                    (PROJECT.to_owned(), PROJECT_NAME.to_owned()),
                    (OTHER_PROJECT.to_owned(), String::from("Other demo")),
                ],
                emulators: Vec::new(),
                hub: Hub::Stopped,
                documents: [Documents::new(), Documents::new()],
                lost: None,
                between: None,
                answered: None,
                sent: Vec::new(),
                ever: Vec::new(),
                signed: None,
            })),
            policy: EgressPolicy::with_conditional(ConditionalHosts::fillable()),
            gate: Gate::default(),
        }
    }

    /// Every request sent so far, as `host path`.
    pub fn sent(&self) -> Vec<String> {
        self.state.lock().unwrap().sent.clone()
    }

    /// Every request sent since the program began, whatever was forgotten.
    pub fn ever_sent(&self) -> Vec<String> {
        self.state.lock().unwrap().ever.clone()
    }

    pub fn forget_sent(&self) {
        self.state.lock().unwrap().sent.clear();
    }

    pub fn answer(&self, answer: Answer) {
        self.state.lock().unwrap().answer = answer;
    }

    /// From now on Google does not confirm that a token is revoked.
    pub fn refuses_to_revoke(&self) {
        self.state.lock().unwrap().revokes = Some(false);
    }

    /// From now on Google does not answer when it is asked to revoke a token.
    pub fn never_answers_to_revoke(&self) {
        self.state.lock().unwrap().revokes = None;
    }

    /// From now on a new sign-in comes without a refresh token.
    pub fn gives_no_refresh_token(&self) {
        self.state.lock().unwrap().is_lasting = false;
    }

    /// From now on the list of the account's projects has no last page.
    pub fn lists_without_end(&self) {
        self.state.lock().unwrap().listing_goes_on = true;
    }

    /// From now on the account has `count` projects: `project-0` and so on.
    pub fn has_projects(&self, count: usize) {
        let project = |at| (format!("project-{at}"), format!("Project {at}"));
        self.state.lock().unwrap().projects = (0..count).map(project).collect();
    }

    /// From now on the account may not list its projects.
    pub fn refuses_to_list(&self) {
        self.state.lock().unwrap().listing_refused = true;
    }

    /// From now on the account's list of projects does not hold `id`.
    pub fn loses_the_project(&self, id: &str) {
        self.state
            .lock()
            .unwrap()
            .projects
            .retain(|(it, _)| it != id);
    }

    /// From now on `address` signs in on Google's page and is granted `scopes`. An empty one
    /// stands for an account that Google does not name.
    pub fn signs_in(&self, address: &str, scopes: &[&str]) {
        let mut state = self.state.lock().unwrap();
        address.clone_into(&mut state.address);
        state.granted = format!("openid email {}", scopes.join(" "));
    }

    /// The Firestore emulator runs at `at`; with `hub`, the Emulator Hub lists it too.
    pub fn emulator_runs(&self, at: &str, hub: bool) {
        let mut state = self.state.lock().unwrap();
        state.emulators.push((at.to_owned(), "Ok"));
        state.hub = if hub {
            Hub::ListsFirestore
        } else {
            Hub::Stopped
        };
    }

    /// What is no emulator answers at `at`.
    pub fn something_else_runs(&self, at: &str) {
        let web_server = "<html>a web server</html>";
        let mut state = self.state.lock().unwrap();
        state.emulators.push((at.to_owned(), web_server));
    }

    /// From now on the Emulator Hub does `hub`.
    pub fn hub(&self, hub: Hub) {
        self.state.lock().unwrap().hub = hub;
    }

    /// From now on the token endpoint's refusals carry `date`, as a `Date` header is written, or
    /// none, as a web page finds it.
    pub fn dated(&self, date: Option<&str>) {
        self.state.lock().unwrap().date = date.map(str::to_owned);
    }

    /// Changes what the project's Firestore holds and how it answers.
    pub fn firestore(&self, change: impl FnOnce(&mut Documents)) {
        change(&mut self.state.lock().unwrap().documents[0]);
    }

    /// Changes what the Firestore emulator holds.
    pub fn emulated(&self, change: impl FnOnce(&mut Documents)) {
        change(&mut self.state.lock().unwrap().documents[1]);
    }

    /// The answer to the next commit is lost, and nothing is answered after it until the
    /// documents' mood changes. With `applied` the commit takes effect.
    pub fn loses_the_next_commit(&self, applied: bool) {
        self.state.lock().unwrap().lost = Some(applied);
    }

    /// The next commit takes effect and its answer is lost, and others write the document at `path`
    /// before it is read.
    pub fn loses_the_next_commit_to(&self, path: &str, fields: serde_json::Value) {
        let mut state = self.state.lock().unwrap();
        state.lost = Some(true);
        state.between = Some((path.to_owned(), fields));
    }

    /// The same, and after that many `requests` more nothing is answered.
    pub fn loses_the_next_commit_and_answers(
        &self,
        requests: usize,
        path: &str,
        fields: serde_json::Value,
    ) {
        self.loses_the_next_commit_to(path, fields);
        self.state.lock().unwrap().answered = Some(requests);
    }

    /// Whether the last request came with the access token `token`.
    pub fn came_with(&self, token: &str) -> bool {
        let state = self.state.lock().unwrap();
        state.signed.as_deref() == Some(format!("Bearer {token}").as_bytes())
    }

    /// How many commits were sent.
    pub fn commits(&self) -> usize {
        let sent = self.ever_sent();
        sent.iter()
            .filter(|sent| Documents::is_commit(sent))
            .count()
    }

    fn reply(&self, request: &HttpRequest) -> Result<HttpResponse, Error> {
        let mut state = self.state.lock().unwrap();
        let url = request.url();
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        state.sent.push(format!("{host} {path}"));
        state.ever.push(format!("{host} {path}"));
        let mut headers = request.headers().iter();
        let signed = headers.find(|header| header.name().eq_ignore_ascii_case("authorization"));
        state.signed = signed.map(|header| header.value().to_vec());
        let unreachable = || {
            Err(Error::new(
                Category::Network,
                error_code!("network.connect"),
            ))
        };
        let at = format!("{host}:{}", url.port_or_known_default().unwrap_or_default());
        let running = state.emulators.iter().find(|(place, _)| *place == at);
        if let Some((_, body)) = running.filter(|_| host != "127.0.0.1") {
            return Ok(response(200, body));
        }
        if host == "127.0.0.1" {
            if at == "127.0.0.1:4400" && path == "/emulators" {
                let listed = match state.hub {
                    Hub::Stopped | Hub::Hangs => return unreachable(),
                    Hub::ListsFirestore => {
                        r#"{"firestore":{"name":"firestore","host":"127.0.0.1","port":8080}}"#
                    }
                    Hub::ListsHosting => {
                        r#"{"hosting":{"name":"hosting","host":"127.0.0.1","port":5000}}"#
                    }
                };
                return Ok(response(200, listed));
            }
            if state.hub == Hub::ListsFirestore && at == "127.0.0.1:4000" && path == "/api/config" {
                return Ok(response(
                    200,
                    &format!(
                        r#"{{"projectId":"{PROJECT}","firestore":{{"name":"firestore","host":"127.0.0.1","port":8080}}}}"#
                    ),
                ));
            }
            if at == "127.0.0.1:8080" && path.starts_with("/v1/projects/") {
                let (status, body) = state.documents[1].serve(&path, url.query(), request.body());
                return Ok(response(status, &body));
            }
            return match state.emulators.iter().find(|(place, _)| *place == at) {
                Some((_, body)) => Ok(response(200, body)),
                None => unreachable(),
            };
        }
        if host == "oauth2.googleapis.com" {
            return Ok(Self::token(&state, request, &path));
        }
        if host == "firebase.googleapis.com" && path == "/v1beta1/projects" {
            if state.listing_refused {
                return Ok(response(403, DENIED));
            }
            let is_first = !url.query().unwrap_or_default().contains("pageToken");
            let of_page = state.projects.iter().filter(|_| is_first);
            let results: Vec<String> = of_page
                .map(|(id, name)| {
                    format!(r#"{{"projectId":"{id}","displayName":"{name}","state":"ACTIVE"}}"#)
                })
                .collect();
            let next = if state.listing_goes_on {
                r#","nextPageToken":"more""#
            } else {
                ""
            };
            return Ok(response(
                200,
                &format!(r#"{{"results":[{}]{next}}}"#, results.join(",")),
            ));
        }
        match state.answer {
            Answer::Refused => Ok(response(403, DENIED)),
            Answer::Disabled => Ok(response(403, &disabled(&host))),
            Answer::RefuseAccess => Ok(response(
                401,
                r#"{"error":{"code":401,"status":"UNAUTHENTICATED"}}"#,
            )),
            Answer::Unreachable => unreachable(),
            Answer::Reachable
            | Answer::RefuseTokens
            | Answer::DisabledAccount
            | Answer::RefuseClient => {
                let known: BTreeSet<&str> =
                    state.projects.iter().map(|(id, _)| id.as_str()).collect();
                // The path's segment after `projects/`: an ID, or the number of a known project.
                let project = path
                    .split('/')
                    .skip_while(|segment| *segment != "projects")
                    .nth(1)
                    .unwrap_or_default();
                if !known.contains(project) && project != "123456789012" {
                    return Ok(response(
                        404,
                        r#"{"error":{"code":404,"status":"NOT_FOUND"}}"#,
                    ));
                }
                if host == "firestore.googleapis.com" {
                    if Documents::is_commit(&path)
                        && let Some(applied) = state.lost.take()
                    {
                        if applied {
                            state.documents[0].serve(&path, url.query(), request.body());
                        }
                        match state.between.take() {
                            Some((path, fields)) => {
                                state.documents[0].change("(default)", &path, fields);
                            }
                            None => state.documents[0].mood = Mood::Refuses,
                        }
                        return Ok(HttpResponse {
                            status: 200,
                            headers: Vec::new(),
                            body: Box::new(Broken),
                        });
                    }
                    if state.lost.is_none() {
                        match state.answered {
                            Some(0) => {
                                state.answered = None;
                                state.documents[0].mood = Mood::Refuses;
                            }
                            Some(left) => state.answered = Some(left - 1),
                            None => {}
                        }
                    }
                    let (status, body) =
                        state.documents[0].serve(&path, url.query(), request.body());
                    return Ok(response(status, &body));
                }
                if host == "firebase.googleapis.com" {
                    return Ok(response(
                        200,
                        &format!(r#"{{"projectId":"{project}","projectNumber":"123456789012"}}"#),
                    ));
                }
                Ok(response(200, "{}"))
            }
        }
    }

    fn token(state: &State, request: &HttpRequest, path: &str) -> HttpResponse {
        if path == "/revoke" {
            return if state.revokes == Some(true) {
                response(200, "{}")
            } else {
                response(400, r#"{"error":"invalid_token"}"#)
            };
        }
        if path == "/tokeninfo" && state.address.is_empty() {
            return response(200, r#"{"expires_in":3599}"#);
        }
        if path == "/tokeninfo" {
            return response(
                200,
                &format!(r#"{{"expires_in":3599,"email":"{}"}}"#, state.address),
            );
        }
        let refusal = match state.answer {
            Answer::RefuseTokens => Some(r#"{"error":"invalid_grant"}"#),
            Answer::DisabledAccount => Some(r#"{"error":"disabled_client"}"#),
            _ => None,
        };
        if let Some(refusal) = refusal {
            let mut refused = response(400, refusal);
            let date = state.date.as_ref();
            refused
                .headers
                .extend(date.map(|date| Header::new("date", date.as_bytes()).unwrap()));
            return refused;
        }
        let body = String::from_utf8_lossy(request.body()).into_owned();
        if state.answer == Answer::RefuseClient
            && body
                .split('&')
                .any(|pair| pair == format!("client_secret={}", super::CLIENT_SECRET))
        {
            return response(401, r#"{"error":"invalid_client"}"#);
        }
        if body.contains("grant_type=authorization_code") {
            let lasting = if state.is_lasting {
                r#""refresh_token":"synthetic-refresh","#
            } else {
                ""
            };
            return response(
                200,
                &format!(
                    r#"{{"access_token":"synthetic-access","expires_in":3599,"token_type":"Bearer","scope":"{}",{lasting}"id_token":"{}"}}"#,
                    state.granted,
                    id_token(&state.address)
                ),
            );
        }
        response(
            200,
            &format!(
                r#"{{"access_token":"synthetic-issued","expires_in":3599,"token_type":"Bearer","scope":"{}"}}"#,
                state.granted
            ),
        )
    }
}

impl HttpClient for Network {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let admitted = firecraft_ports::http::admit(&self.policy, &request);
        let gate = self.gate.pass();
        Box::pin(async move {
            gate.await;
            admitted?;
            let reply = self.reply(&request);
            let is_left = {
                let state = self.state.lock().unwrap();
                match request.url().path() {
                    "/revoke" => state.revokes.is_none(),
                    "/emulators" => state.hub == Hub::Hangs,
                    _ => false,
                }
            };
            if is_left {
                std::future::pending::<()>().await;
            }
            reply
        })
    }
}

/// What Google answers when its API `host` is not enabled for the project.
fn disabled(host: &str) -> String {
    let project = PROJECT;
    format!(
        r#"{{"error":{{"code":403,"status":"PERMISSION_DENIED","message":"disabled","details":[{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"SERVICE_DISABLED","domain":"googleapis.com","metadata":{{"consumer":"projects/{project}","service":"{host}"}}}}]}}}}"#
    )
}
