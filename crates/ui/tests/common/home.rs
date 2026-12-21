//! What the tests of Home, the overview and the switcher share: an engine with a network that
//! records every request and answers as Google's endpoints do, connections that the engine
//! itself saved through its commands, and the app mounted over that engine.
//!
//! Every key here is made up when the test runs and signs nothing: the signer is the ports'
//! fake. The project is `demo-project`.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test helpers: each test file uses some of them, a failed unwrap or a panic is the \
              report, and the key's bytes are indexed within their known length"
)]

use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::commands::connections::{
    AddAccessToken, AddAccessTokenParams, AddServiceAccount, AddServiceAccountParams, Arrange,
    ArrangeParams, Duplicate, DuplicateParams, List, ListParams, Placement, Test, TestOutput,
    TestParams,
};
use firecraft_engine::commands::store::{Open, OpenParams};
use firecraft_engine::connections::view::{ConnectionView, Tag};
use firecraft_engine::{
    About, BuildInfo, Caller, Command, CredentialHome, Engine, Fencing, NetworkPorts, Notify,
    Options, Ports, SecretText, StorePorts, commands,
};
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeLogSink, FakeRandom, FakeSigner, block_on};
use firecraft_ports::{
    BodyStream, BoxFuture, Clock as _, EgressPolicy, Header, HttpClient, HttpRequest, HttpResponse,
    Logger,
};
use firecraft_ui::app::{App, Host};

use super::{COMMIT, Gate, Rig, Saved, Shell, VERSION, settle};

/// The project of every connection here.
pub const PROJECT: &str = "demo-project";
/// The service account of the keys made here.
pub const ACCOUNT: &str = "fc-test@demo-project.iam.gserviceaccount.com";

// ----- a synthetic key -----------------------------------------------------------------------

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

/// A key file for the service account `account` of `demo-project`, as JSON text, whose key ID
/// ends in `seed` as four hexadecimal digits. The member names are put together here so that no
/// source line looks like a real key file.
pub fn key_file(account: &str, seed: u8) -> String {
    key_file_in(account, seed, PROJECT)
}

/// The same key file, for the project `project`.
pub fn key_file_in(account: &str, seed: u8, project: &str) -> String {
    let pem = synthetic_pem(seed).replace('\n', "\\n");
    let kind = ["service", "account"].join("_");
    let key_id = ["private", "key", "id"].join("_");
    let key = ["private", "key"].join("_");
    format!(
        "{{\"type\":\"{kind}\",\"project_id\":\"{project}\",\"{key_id}\":\"0123456789abcdef{seed:04x}\",\
         \"{key}\":\"{pem}\",\"client_email\":\"{account}\",\"client_id\":\"100000000000000000001\",\
         \"auth_uri\":\"https://accounts.google.com/o/oauth2/auth\",\
         \"token_uri\":\"https://oauth2.googleapis.com/token\",\"universe_domain\":\"googleapis.com\"}}"
    )
}

// ----- the network, played by a recorder -------------------------------------------------------

/// How the recorder answers the probes of the connection test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Answer {
    /// Every service answers.
    #[default]
    Reachable,
    /// Every service refuses for want of a permission.
    Refused,
    /// Nothing answers: every probe fails with a network error.
    Unreachable,
    /// The token endpoint refuses the key (`invalid_grant`).
    RefuseTokens,
    /// The token endpoint says the key's service account is disabled (`disabled_client`).
    DisableClient,
}

#[derive(Default)]
struct NetState {
    answer: Answer,
    /// The `Date` header of the token endpoint's answers, if they carry one.
    date: Option<String>,
    /// Each request, as `host path`.
    sent: Vec<String>,
    issued: u32,
}

/// A network that records every request and answers as Google's endpoints do. While its gate
/// is held, every answer waits.
#[derive(Clone, Default)]
pub struct Network {
    state: Arc<Mutex<NetState>>,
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

impl Network {
    /// Every request sent so far, as `host path`.
    pub fn sent(&self) -> Vec<String> {
        self.state.lock().unwrap().sent.clone()
    }

    /// Forgets the requests sent so far: those of the test that ends every add.
    pub fn forget_sent(&self) {
        self.state.lock().unwrap().sent.clear();
    }

    /// Answers from now on as `answer` says.
    pub fn answer(&self, answer: Answer) {
        self.state.lock().unwrap().answer = answer;
    }

    /// From now on the token endpoint's answers carry `date` as their `Date` header, or none.
    pub fn dated(&self, date: Option<String>) {
        self.state.lock().unwrap().date = date;
    }

    fn reply(&self, request: &HttpRequest) -> Result<HttpResponse, Error> {
        let mut state = self.state.lock().unwrap();
        let url = request.url();
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        state.sent.push(format!("{host} {path}"));
        if host == "oauth2.googleapis.com" {
            let refusal = match state.answer {
                Answer::RefuseTokens => Some(r#"{"error":"invalid_grant"}"#),
                Answer::DisableClient => Some(r#"{"error":"disabled_client"}"#),
                _ => None,
            };
            if let Some(body) = refusal {
                let mut answer = response(400, body);
                if let Some(date) = &state.date {
                    answer
                        .headers
                        .push(Header::new("date", date.as_bytes()).unwrap());
                }
                return Ok(answer);
            }
            state.issued += 1;
            return Ok(response(
                200,
                &format!(
                    r#"{{"access_token":"synthetic-issued-{}","expires_in":3599,"token_type":"Bearer"}}"#,
                    state.issued
                ),
            ));
        }
        match state.answer {
            Answer::Refused => Ok(response(
                403,
                r#"{"error":{"code":403,"status":"PERMISSION_DENIED","message":"denied"}}"#,
            )),
            Answer::Unreachable => Err(Error::new(
                Category::Network,
                error_code!("test.network.unreachable"),
            )),
            Answer::Reachable | Answer::RefuseTokens | Answer::DisableClient => {
                if host == "firebase.googleapis.com" {
                    Ok(response(200, &project_answer(&path)))
                } else {
                    Ok(response(200, "{}"))
                }
            }
        }
    }
}

impl HttpClient for Network {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let admitted = firecraft_ports::http::admit(&EgressPolicy::fixed(), &request);
        let gate = self.gate.pass();
        Box::pin(async move {
            gate.await;
            admitted?;
            self.reply(&request)
        })
    }
}

// ----- the rig ---------------------------------------------------------------------------------

/// An app over an engine with a network, whose connections the engine saved itself.
pub struct HomeRig {
    pub rig: Rig,
    pub saved: Saved,
    pub network: Network,
    pub engine: Engine,
}

impl HomeRig {
    /// A device where nothing is saved yet, with the network.
    pub fn new() -> Self {
        Self::over(
            &Saved::new(),
            &Network::default(),
            CredentialHome::Vault,
            true,
        )
    }

    /// The engine over `saved`, where credentials are kept as `home` says, with `network` or,
    /// without `with_network`, none; its store is open.
    pub fn over(
        saved: &Saved,
        network: &Network,
        home: CredentialHome,
        with_network: bool,
    ) -> Self {
        let rig = Rig::with_saved(saved);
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
            logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock.clone())),
        };
        let store = StorePorts {
            source: Arc::new(saved.clone()),
            random: Arc::new(FakeRandom::with_seed(11)),
            clock: Arc::new(clock),
            fencing: Fencing::Exclusive,
            credentials: home,
        };
        let net = with_network.then(|| NetworkPorts {
            http: Arc::new(network.clone()),
            signer: Arc::new(FakeSigner::new()),
            policy: EgressPolicy::fixed(),
            google: None,
            gcloud: None,
            emulators: firecraft_engine::connections::emulators::EmulatorReach::without_locators(
                firecraft_ports::PlatformKind::Desktop,
            ),
        });
        let notify: Arc<dyn Notify> = Arc::new(|| {});
        let engine = Engine::with_network(registry, ports, Some(store), net, Some(notify));
        let this = Self {
            rig,
            saved: saved.clone(),
            network: network.clone(),
            engine,
        };
        this.call::<Open>(OpenParams {}, None).unwrap();
        this
    }

    /// The same device and network after a restart, with the credentials kept as `home` says.
    pub fn restarted(&self, home: CredentialHome, with_network: bool) -> Self {
        Self::over(
            &self.saved.after_restart(),
            &self.network,
            home,
            with_network,
        )
    }

    /// Runs the command `C` as the interface, with the confirmation `confirm`, to its end.
    pub fn call<C: Command>(
        &self,
        params: C::Params,
        confirm: Option<&str>,
    ) -> Result<C::Output, Error> {
        let options = Options {
            confirm: confirm.map(str::to_owned),
        };
        let mut invocation = self
            .engine
            .by(Caller::Interface)
            .call_with::<C>(params, options);
        self.rig.spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the command ended")
    }

    /// Saves a connection named `name` with a key of `account` and the tag `tag`, tested, and
    /// returns its ID.
    pub fn add_key(&self, name: &str, account: &str, seed: u8, tag: Tag) -> String {
        self.add_key_in(name, account, seed, tag, PROJECT)
    }

    /// Saves a connection named `name` with a key of the project `project`, tagged `tag`, and
    /// returns its ID.
    pub fn add_key_in(
        &self,
        name: &str,
        account: &str,
        seed: u8,
        tag: Tag,
        project: &str,
    ) -> String {
        let added = self
            .call::<AddServiceAccount>(
                AddServiceAccountParams {
                    key: SecretText::new(key_file_in(account, seed, project)),
                    project_id: None,
                    name: Some(name.to_owned()),
                    environment: Some(tag),
                    read_only: false,
                    pasted: false,
                },
                None,
            )
            .unwrap();
        // What the test of the add sent is not what the test of Home is about.
        self.network.forget_sent();
        added.connection.unwrap().id
    }

    /// Saves a connection named `name` to the Firestore emulator of the project `project`,
    /// which is tagged Local, and returns its ID.
    pub fn add_emulator(&self, name: &str, project: &str) -> String {
        let added = self
            .call::<firecraft_engine::commands::connections::AddEmulator>(
                firecraft_engine::commands::connections::AddEmulatorParams {
                    project_id: Some(project.to_owned()),
                    name: Some(name.to_owned()),
                    firestore: Some(String::from("127.0.0.1:8080")),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        self.network.forget_sent();
        added.connection.unwrap().id
    }

    /// Saves a connection named `name` with a pasted token, tested, and returns its ID.
    pub fn add_token(&self, name: &str, read_only: bool) -> String {
        let added = self
            .call::<AddAccessToken>(
                AddAccessTokenParams {
                    token: SecretText::new(String::from("synthetic-pasted-token")),
                    project_id: PROJECT.to_owned(),
                    name: Some(name.to_owned()),
                    label: None,
                    environment: Some(Tag::Staging),
                    read_only,
                },
                None,
            )
            .unwrap();
        // What the test of the add sent is not what the test of Home is about.
        self.network.forget_sent();
        added.connection.unwrap().id
    }

    /// Duplicates the connection `id` under `name`, sharing its credential.
    pub fn duplicate(&self, id: &str, name: &str, read_only: bool) -> String {
        self.call::<Duplicate>(
            DuplicateParams {
                connection: id.to_owned(),
                name: Some(name.to_owned()),
                read_only: Some(read_only),
                environment: None,
            },
            None,
        )
        .unwrap()
        .id
    }

    /// Places the connections `order` in that order, each in the group given.
    pub fn arrange(&self, order: &[(&str, Option<&str>)]) {
        let order = order
            .iter()
            .map(|(id, group)| Placement {
                connection: (*id).to_owned(),
                group: group.map(str::to_owned),
            })
            .collect();
        self.call::<Arrange>(ArrangeParams { order }, None).unwrap();
    }

    /// Tests the connection `id`, as the CLI or another window would.
    /// The rig's clock `skew_seconds` later, as Google writes it in a `Date` header.
    pub fn google_date(&self, skew_seconds: i64) -> String {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let now = self.rig.clock.now_utc().millis_since_epoch() + skew_seconds * 1_000;
        let civil = firecraft_model::UtcTime::from_millis_since_epoch(now).to_civil();
        // The name of the day is not read: any day serves.
        format!(
            "Mon, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
            civil.day,
            MONTHS[usize::from(civil.month) - 1],
            civil.year,
            civil.hour,
            civil.minute,
            civil.second
        )
    }

    pub fn test(&self, id: &str) -> TestOutput {
        self.call::<Test>(
            TestParams {
                connection: id.to_owned(),
            },
            None,
        )
        .unwrap()
    }

    /// The saved connections, as the engine lists them.
    pub fn list(&self) -> Vec<ConnectionView> {
        self.call::<List>(ListParams {}, None).unwrap().connections
    }

    /// The connection `id`, as the engine lists it.
    pub fn view(&self, id: &str) -> ConnectionView {
        self.list().into_iter().find(|view| view.id == id).unwrap()
    }

    /// The app over this engine, mounted `width` by `height` screen points, with every answer
    /// of the engine in.
    pub fn mount(&self, width: f32, height: f32) -> Shell {
        self.mount_built(width, height, |app| app)
    }

    /// The app over this engine as [`HomeRig::mount`] mounts it, built further by `build`.
    pub fn mount_built(&self, width: f32, height: f32, build: impl FnOnce(App) -> App) -> Shell {
        let app = App::new(Host {
            platform: self.rig.platform,
            capabilities: self.rig.capabilities.clone(),
            engine: self.engine.clone(),
            spawner: Arc::new(self.rig.spawner.clone()),
            files: None,
            opener: None,
            storage: None,
            clock: Arc::new(self.rig.clock.clone()),
            time_format: Arc::new(self.rig.time_format.clone()),
        });
        let mut harness = self.rig.mount_app(width, height, build(app));
        settle(&self.rig, &mut harness);
        harness
    }
}

/// Opens Add connection the way Home offers it: its one primary action.
pub fn open_add(harness: &mut Shell) {
    super::click(harness, "Add project");
}

/// The entry of the connection named `name` on Home: its accessible name begins with it.
pub fn entry_label(harness: &Shell, name: &str) -> String {
    let prefix = format!("{name}, project ");
    harness
        .query_all_by_role(Role::Button)
        .filter_map(|node| node.accesskit_node().label())
        .find(|label| label.starts_with(&prefix))
        .unwrap_or_else(|| panic!("no entry for {name}"))
}

/// The names of the entries on Home, in the order shown.
pub fn entries(harness: &Shell) -> Vec<String> {
    harness
        .query_all_by_role(Role::Button)
        .filter_map(|node| node.accesskit_node().label())
        .filter(|label| label.contains(", project "))
        .map(|label| label.split(", project ").next().unwrap().to_owned())
        .collect()
}

/// A file dropped on the window, by its name.
#[derive(Debug)]
pub struct DroppedFile(pub std::path::PathBuf);

impl egui::DroppedFile for DroppedFile {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err(String::from("this test never reads a dropped file"))
    }
}

/// Drops the files `names` on the window and lets the app take them.
pub fn drop_files(harness: &mut Shell, names: &[&str]) {
    for name in names {
        harness
            .input_mut()
            .dropped_files
            .push(Arc::new(DroppedFile(std::path::PathBuf::from(name))));
    }
    harness.run_ok();
}

/// The answer of `projects.get` at `path`: it names the project asked for, as Google's does.
fn project_answer(path: &str) -> String {
    let project = path.rsplit('/').next().unwrap_or_default();
    format!(r#"{{"projectId":"{project}","projectNumber":"123456789012"}}"#)
}
