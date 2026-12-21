//! What the tests of Add connection share: an app over an engine that reaches a Google played
//! by a fake, with the fakes of the file picker and the opener, and the one way the tests open
//! Add connection.
//!
//! Every key here is made up when the test runs and signs nothing; the signer is the ports'
//! fake. The member names of a key file are put together at run time so that no source line
//! looks like a real key file.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "test code: the key outline and the counts here are small and fixed by the test"
)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use firecraft_engine::commands::connections::{List, ListParams};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{
    About, BuildInfo, Caller, Engine, Event, Invocation, NetworkPorts, Notify, Ports, commands,
};
use firecraft_model::Error;
use firecraft_ports::capability::reasons;
use firecraft_ports::fakes::{FakeFilePicker, FakeLogSink, FakeOpener, FakeSigner};
use firecraft_ports::{
    BodyStream, BoxFuture, CapabilityReport, EgressPolicy, FilePicker, Header, HttpClient,
    HttpRequest, HttpResponse, Logger, Opener, PlatformKind, PortKind, Support,
};
use firecraft_ui::app::{App, Host};

use super::{COMMIT, Gate, Rig, Saved, Shell, VERSION, click, desktop_like, settle};

// ----- a synthetic key -------------------------------------------------------------------------

/// A DER element with the shortest length form.
fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let length = content.len();
    if length < 0x80 {
        out.push(u8::try_from(length).unwrap());
    } else {
        let bytes: Vec<u8> = length
            .to_be_bytes()
            .into_iter()
            .skip_while(|byte| *byte == 0)
            .collect();
        out.push(0x80 | u8::try_from(bytes.len()).unwrap());
        out.extend(bytes);
    }
    out.extend_from_slice(content);
    out
}

/// A positive integer of exactly `bits` bits made from `seed`: not a prime, not a key.
fn integer_of_bits(bits: u32, seed: u8) -> Vec<u8> {
    let bytes = usize::try_from(bits.div_ceil(8)).unwrap();
    let mut value: Vec<u8> = (0..bytes)
        .map(|i| seed.wrapping_add(u8::try_from(i % 251).unwrap()) | 1)
        .collect();
    let top_bits = bits - (u32::try_from(bytes).unwrap() - 1) * 8;
    value[0] = (value[0] | 0x80) >> (8 - top_bits);
    value[0] |= 1 << (top_bits - 1);
    if value[0] >= 0x80 {
        value.insert(0, 0);
    }
    der(0x02, &value)
}

/// The PEM of a `PrivateKeyInfo` in outline only, for an RSA "key" of 2048 bits.
fn synthetic_pem(seed: u8) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bits = 2048;
    let mut key = der(0x02, &[0]);
    key.extend(integer_of_bits(bits, seed));
    key.extend(der(0x02, &[0x01, 0x00, 0x01]));
    for (index, size) in [bits, bits / 2, bits / 2, bits / 2, bits / 2, bits / 2]
        .into_iter()
        .enumerate()
    {
        key.extend(integer_of_bits(
            size - 1,
            seed.wrapping_add(u8::try_from(index).unwrap()),
        ));
    }
    let mut algorithm = der(
        0x06,
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01],
    );
    algorithm.extend(der(0x05, &[]));
    let mut info = der(0x02, &[0]);
    info.extend(der(0x30, &algorithm));
    info.extend(der(0x04, &der(0x30, &key)));
    let der = der(0x30, &info);
    let mut text = String::new();
    for chunk in der.chunks(3) {
        let mut group = [0_u8; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let bits = u32::from(group[0]) << 16 | u32::from(group[1]) << 8 | u32::from(group[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                text.push(char::from(ALPHABET[((bits >> (18 - 6 * i)) & 63) as usize]));
            } else {
                text.push('=');
            }
        }
    }
    let lines: Vec<&str> = text
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    let armour = ["PRIVATE", "KEY-----"].join(" ");
    format!(
        "-----BEGIN {armour}\n{}\n-----END {armour}\n",
        lines.join("\n")
    )
}

/// A JSON string of `text`, which holds no quote, backslash or control character but newlines.
fn json_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\n', "\\n"))
}

/// A JSON object of `members`, in their order.
fn json_object(members: &[(String, String)]) -> String {
    let members: Vec<String> = members
        .iter()
        .map(|(name, value)| format!("{}:{value}", json_string(name)))
        .collect();
    format!("{{{}}}", members.join(","))
}

/// The project every key here names.
pub const PROJECT: &str = "demo-project";
/// Another project Google knows.
pub const OTHER_PROJECT: &str = "demo-other";
/// The service account of the keys.
pub const ACCOUNT: &str = "fc-test@demo-project.iam.gserviceaccount.com";
/// Another service account of the same project.
pub const OTHER_ACCOUNT: &str = "fc-other@demo-project.iam.gserviceaccount.com";
/// A pasted token: short, and not in the form of a real one.
pub const PASTED: &str = "synthetic-pasted-token";

/// The member name `private_key`, put together.
fn private_key_member() -> String {
    ["private", "key"].join("_")
}

/// The members of a key file for `account` of [`PROJECT`].
fn key_members(account: &str, seed: u8) -> Vec<(String, String)> {
    vec![
        (
            String::from("type"),
            json_string(&["service", "account"].join("_")),
        ),
        (String::from("project_id"), json_string(PROJECT)),
        (
            ["private", "key", "id"].join("_"),
            json_string("0123456789abcdef"),
        ),
        (private_key_member(), json_string(&synthetic_pem(seed))),
        (String::from("client_email"), json_string(account)),
        (
            String::from("client_id"),
            json_string("100000000000000000001"),
        ),
        (
            String::from("token_uri"),
            json_string("https://oauth2.googleapis.com/token"),
        ),
    ]
}

/// A key file for the service account `account` of [`PROJECT`].
pub fn key_file(account: &str, seed: u8) -> String {
    json_object(&key_members(account, seed))
}

/// A key file with the member `missing` left out.
pub fn key_file_without(missing: &str) -> String {
    let members: Vec<(String, String)> = key_members(ACCOUNT, 3)
        .into_iter()
        .filter(|(name, _)| name != missing)
        .collect();
    json_object(&members)
}

/// A key file whose member `client_email` is a number: wrong in its line and column.
pub fn key_file_with_number_as_address() -> String {
    let members: Vec<(String, String)> = key_members(ACCOUNT, 3)
        .into_iter()
        .map(|(name, value)| {
            if name == "client_email" {
                (name, String::from("12345"))
            } else {
                (name, value)
            }
        })
        .collect();
    json_object(&members)
}

/// The text of a key's private key in it, which no screen may show.
pub fn pem_of(seed: u8) -> String {
    synthetic_pem(seed)
}

/// An OAuth client file of a desktop app: what Google sign-in uses, not a key.
pub fn oauth_client_file() -> String {
    let client = json_object(&[
        (
            String::from("client_id"),
            json_string("1234-example.apps.googleusercontent.com"),
        ),
        (String::from("project_id"), json_string(PROJECT)),
    ]);
    format!("{{\"installed\":{client}}}")
}

// ----- Google, played by a fake ----------------------------------------------------------------

/// How the probes of one service are answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    Reachable,
    /// Refused for want of a permission, naming it (KC-181).
    Denied,
    /// Refused because the API is disabled, with the page that enables it (KC-182, KC-279).
    Disabled,
}

#[derive(Default)]
struct GoogleState {
    /// The projects Google knows; any other is "not found" everywhere.
    known: BTreeSet<String>,
    /// How each host's probes are answered; a host not named is reachable.
    probes: Vec<(&'static str, Probe)>,
    /// The hosts of every request, in order.
    received: Vec<String>,
    /// While set, the token endpoint refuses every key's assertion (`invalid_grant`), its answer
    /// carrying the inner value as its `Date` header, or none.
    refusing: Option<Option<String>>,
}

/// Google's endpoints, answering by host and path; while [`Google::gate`] is held, every answer
/// waits.
#[derive(Clone, Default)]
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

/// The permission the Firestore probe is refused for.
pub const PERMISSION: &str = "datastore.databases.list";
/// The page that enables the Firebase Storage API of [`PROJECT`].
pub const ENABLE_PAGE: &str = "https://console.developers.google.com/apis/api/firebasestorage.googleapis.com/overview?project=demo-project";

fn denied(permission: &str) -> String {
    format!(
        r#"{{"error":{{"code":403,"status":"PERMISSION_DENIED","message":"denied","details":[{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"IAM_PERMISSION_DENIED","domain":"googleapis.com","metadata":{{"permission":"{permission}"}}}}]}}}}"#
    )
}

fn disabled(service: &str, project: &str) -> String {
    format!(
        r#"{{"error":{{"code":403,"status":"PERMISSION_DENIED","message":"disabled","details":[{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"SERVICE_DISABLED","domain":"googleapis.com","metadata":{{"service":"{service}","consumer":"projects/{project}"}}}},{{"@type":"type.googleapis.com/google.rpc.Help","links":[{{"description":"Enable","url":"https://console.developers.google.com/apis/api/{service}/overview?project={project}"}}]}}]}}}}"#
    )
}

const NOT_FOUND: &str = r#"{"error":{"code":404,"status":"NOT_FOUND"}}"#;

impl Google {
    /// A Google that knows `projects`.
    pub fn knowing(projects: &[&str]) -> Self {
        let google = Self::default();
        google.state.lock().unwrap().known = projects.iter().map(|p| (*p).to_owned()).collect();
        google
    }

    /// From now on, the probes of `host` are answered as `probe`.
    pub fn probe(&self, host: &'static str, probe: Probe) {
        let mut state = self.state.lock().unwrap();
        state.probes.retain(|(named, _)| *named != host);
        state.probes.push((host, probe));
    }

    /// From now on the token endpoint refuses every key's assertion (`invalid_grant`), as it
    /// does for a deleted key or a device clock far from Google's, its answer dated `date` (as a
    /// `Date` header is written) or not dated.
    pub fn refuse_tokens(&self, date: Option<&str>) {
        self.state.lock().unwrap().refusing = Some(date.map(str::to_owned));
    }

    /// The hosts of every request received, in order.
    pub fn received(&self) -> Vec<String> {
        self.state.lock().unwrap().received.clone()
    }

    fn answer(&self, request: &HttpRequest) -> HttpResponse {
        let mut state = self.state.lock().unwrap();
        let url = request.url();
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        state.received.push(host.clone());
        if host == "oauth2.googleapis.com" {
            if let Some(date) = &state.refusing {
                let mut answer = response(400, r#"{"error":"invalid_grant"}"#);
                if let Some(date) = date {
                    answer
                        .headers
                        .push(Header::new("date", date.as_bytes()).unwrap());
                }
                return answer;
            }
            return response(
                200,
                r#"{"access_token":"synthetic-issued","expires_in":3599,"token_type":"Bearer"}"#,
            );
        }
        if host == "firebase.googleapis.com" && path == "/v1beta1/projects" {
            let results: Vec<String> = state
                .known
                .iter()
                .map(|id| format!(r#"{{"projectId":"{id}","state":"ACTIVE"}}"#))
                .collect();
            return response(200, &format!(r#"{{"results":[{}]}}"#, results.join(",")));
        }
        // The project is the path's segment after `projects/`: an ID, or the number of a known
        // project for the Realtime Database listing.
        let project = path
            .split('/')
            .skip_while(|segment| *segment != "projects")
            .nth(1)
            .unwrap_or_default()
            .to_owned();
        let known = state.known.contains(&project) || project == "123456789012";
        if !known {
            return response(404, NOT_FOUND);
        }
        if host == "firebase.googleapis.com" {
            return response(
                200,
                &format!(r#"{{"projectId":"{project}","projectNumber":"123456789012"}}"#),
            );
        }
        let probe = state
            .probes
            .iter()
            .find(|(named, _)| *named == host)
            .map_or(Probe::Reachable, |(_, probe)| *probe);
        match probe {
            Probe::Reachable => response(200, "{}"),
            Probe::Denied => response(403, &denied(PERMISSION)),
            Probe::Disabled => response(403, &disabled(&host, PROJECT)),
        }
    }
}

impl HttpClient for Google {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let gate = self.gate.pass();
        Box::pin(async move {
            gate.await;
            firecraft_ports::http::admit(&EgressPolicy::fixed(), &request)
                .map(|_| self.answer(&request))
        })
    }
}

// ----- a dropped file --------------------------------------------------------------------------

/// A file dropped on the window, as the desktop's windowing gives it: a path. Its bytes are never
/// read this way; the app opens the path through the file picker.
#[derive(Debug)]
pub struct DroppedPath(pub PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err(String::from("read through the file picker"))
    }
}

/// The handle of a file dropped at `path`.
pub fn dropped(path: &str) -> egui::DroppedFileHandle {
    Arc::new(DroppedPath(PathBuf::from(path)))
}

// ----- the rig ---------------------------------------------------------------------------------

/// An app whose engine saves to a device and reaches [`Google`], with the fakes of the file
/// picker and the opener.
pub struct Adding {
    pub rig: Rig,
    pub saved: Saved,
    pub google: Google,
    pub picker: FakeFilePicker,
    pub opener: FakeOpener,
    pub engine: Engine,
}

/// A report like the browser's: no programs, no listening socket.
pub fn web_like() -> CapabilityReport {
    let mut report = CapabilityReport::new();
    for port in PortKind::ALL {
        let support = match port {
            PortKind::Process => Support::Unsupported(reasons::BROWSER_CANNOT_RUN_PROGRAMS),
            PortKind::LocalListener => Support::Unsupported(reasons::BROWSER_CANNOT_LISTEN),
            _ => Support::Supported,
        };
        report = report.with(port, None, support);
    }
    report
}

impl Adding {
    /// The desktop app over a device where nothing is saved, and a Google that knows
    /// [`PROJECT`] and [`OTHER_PROJECT`].
    pub fn new() -> Self {
        Self::on(PlatformKind::Desktop)
    }

    /// The app on `platform`.
    pub fn on(platform: PlatformKind) -> Self {
        let saved = Saved::new();
        let mut rig = Rig::with_saved(&saved);
        rig.platform = platform;
        rig.capabilities = match platform {
            PlatformKind::Desktop => desktop_like(),
            PlatformKind::Web => web_like(),
        };
        let picker = rig.files.clone().unwrap();
        let google = Google::knowing(&[PROJECT, OTHER_PROJECT]);
        let engine = engine(&rig, &saved, &google);
        Self {
            rig,
            saved,
            google,
            picker,
            opener: FakeOpener::new(),
            engine,
        }
    }

    /// Mounts the app `width` by `height` screen points and lets the store open.
    pub fn mount(&self, width: f32, height: f32) -> Shell {
        self.mount_with(width, height, |app| app)
    }

    /// Mounts the app as [`Adding::mount`] does, built further by `build`.
    pub fn mount_with(&self, width: f32, height: f32, build: impl FnOnce(App) -> App) -> Shell {
        let app = App::new(Host {
            platform: self.rig.platform,
            capabilities: self.rig.capabilities.clone(),
            engine: self.engine.clone(),
            spawner: Arc::new(self.rig.spawner.clone()),
            files: Some(Arc::new(self.picker.clone()) as Arc<dyn FilePicker>),
            opener: Some(Arc::new(self.opener.clone()) as Arc<dyn Opener>),
            storage: None,
            clock: Arc::new(self.rig.clock.clone()),
            time_format: Arc::new(self.rig.time_format.clone()),
        });
        let mut harness = self.rig.mount_app(width, height, build(app));
        settle(&self.rig, &mut harness);
        harness
    }

    /// Runs the engine and the frames until neither has more to do.
    pub fn settle(&self, harness: &mut Shell) {
        settle(&self.rig, harness);
    }

    /// The saved connections, as `connections.list` gives them.
    pub fn connections(&self) -> Vec<ConnectionView> {
        let mut invocation = self
            .engine
            .by(Caller::Interface)
            .call::<List>(ListParams {});
        self.rig.spawner.run_until_stalled();
        finished(&mut invocation).unwrap().unwrap().connections
    }
}

/// The result of `invocation`, which has ended; `None` if it was cancelled or runs still.
pub fn finished<T>(invocation: &mut Invocation<T>) -> Option<Result<T, Error>> {
    while let Some(event) = invocation.try_next() {
        match event {
            Event::Finished(value) => return Some(Ok(value)),
            Event::Failed(error) => return Some(Err(error)),
            Event::Cancelled => return None,
            _ => {}
        }
    }
    None
}

fn engine(rig: &Rig, saved: &Saved, google: &Google) -> Engine {
    let clock = rig.clock.clone();
    let registry = commands::registry(About {
        build: BuildInfo {
            version: VERSION,
            commit: COMMIT,
            date: "2026-12-19",
        },
        platform: rig.platform,
        capabilities: rig.capabilities.clone(),
    })
    .unwrap();
    let ports = Ports {
        spawner: Arc::new(rig.spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock)),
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
            google: None,
            gcloud: None,
            emulators: firecraft_engine::connections::emulators::EmulatorReach::without_locators(
                firecraft_ports::PlatformKind::Desktop,
            ),
        }),
        Some(notify),
    )
}

/// Opens Add connection the way Home offers it: its one primary action.
pub fn open_add(harness: &mut Shell) {
    click(harness, "Add project");
    harness.run_ok();
    assert!(
        super::has(harness, Role::Dialog, "Add connection"),
        "Add connection did not open"
    );
}
