//! What the interface tests of the Google Cloud CLI method share: an app over an engine whose
//! `gcloud` is the ports' `FakeProcess` on a made-up Linux file system, and whose Google is a
//! fake that answers token information, the project listing and the connection test. No
//! program is started and no host is reached.

use std::sync::{Arc, Mutex};

use firecraft_engine::commands::connections::{Update, UpdateParams};
use firecraft_engine::commands::settings::{
    Choice, ConnectionChoice, FileSection, Import, ImportParams,
};
use firecraft_engine::connections::emulators::EmulatorReach;
use firecraft_engine::connections::gcloud::GcloudPorts;
use firecraft_engine::connections::view::{ConnectionView, Tag};
use firecraft_engine::{
    About, BuildInfo, Caller, Command, Engine, NetworkPorts, Notify, Ports, commands,
};
use firecraft_model::Error;
use firecraft_ports::fakes::{FakeLogSink, FakeOpener, FakeProcess, FakeSigner};
use firecraft_ports::system::process::{
    EntryFacts, Fingerprint, LocationFacts, Owner, PRINT_TOKEN_ARGS, ProgramLocation, SearchInputs,
    VERSION_ARGS,
};
use firecraft_ports::{
    BodyStream, BoxFuture, EgressPolicy, FilePicker, HostSystem, HttpClient, HttpRequest,
    HttpResponse, Logger, Opener, PlatformKind, PortKind, Support,
};
use firecraft_ui::app::{App, Host};

use super::adding::finished;
use super::{COMMIT, Rig, Saved, Shell, VERSION, desktop_like, settle};

/// The folder on `PATH` that holds `gcloud`.
pub const FOLDER: &str = "/home/someone/google-cloud-sdk/bin";
/// The full path of `gcloud`.
pub const GCLOUD: &str = "/home/someone/google-cloud-sdk/bin/gcloud";
/// The account token information names.
pub const USER: &str = "someone@example.com";
/// Another account, which the CLI names once it is signed in to it.
pub const OTHER: &str = "someone-else@example.com";
/// The project the account reaches.
pub const PROJECT: &str = "demo-project";
/// What the version check prints.
const VERSION_JSON: &[u8] = br#"{"Google Cloud SDK": "500.0.0"}"#;

/// How token information answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Info {
    /// It names [`USER`].
    User,
    /// It names no address: the account is unknown.
    NoAddress,
    /// It names [`OTHER`]: the CLI was signed in to another account.
    Other,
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

/// Google, played by a fake.
#[derive(Clone)]
pub struct Google {
    info: Arc<Mutex<Info>>,
    /// The listing no longer names [`PROJECT`], as after the project was deleted.
    gone: Arc<Mutex<bool>>,
}

impl Google {
    fn answer(&self, request: &HttpRequest) -> HttpResponse {
        let url = request.url();
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        if host == "oauth2.googleapis.com" && path == "/tokeninfo" {
            return match *self.info.lock().unwrap() {
                Info::User => response(200, &format!(r#"{{"expires_in":3599,"email":"{USER}"}}"#)),
                Info::NoAddress => response(200, r#"{"expires_in":3599}"#),
                Info::Other => {
                    response(200, &format!(r#"{{"expires_in":3599,"email":"{OTHER}"}}"#))
                }
            };
        }
        if host == "firebase.googleapis.com" && path == "/v1beta1/projects" {
            if *self.gone.lock().unwrap() {
                return response(200, r#"{"results":[]}"#);
            }
            return response(
                200,
                &format!(
                    r#"{{"results":[{{"projectId":"{PROJECT}","displayName":"Demo","state":"ACTIVE"}}]}}"#
                ),
            );
        }
        if path.contains("/projects/demo-project") || path.contains("/projects/123456789012") {
            if host == "firebase.googleapis.com" {
                return response(
                    200,
                    &format!(r#"{{"projectId":"{PROJECT}","projectNumber":"123456789012"}}"#),
                );
            }
            return response(200, "{}");
        }
        response(404, r#"{"error":{"code":404,"status":"NOT_FOUND"}}"#)
    }
}

impl HttpClient for Google {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let answered = firecraft_ports::http::admit(&EgressPolicy::fixed(), &request)
            .map(|_| self.answer(&request));
        Box::pin(async move { answered })
    }
}

/// The facts of the user's own `gcloud`; `group` when a group can write to its folder.
fn facts(group: bool) -> LocationFacts {
    let entry = |owner, writable_by_group| EntryFacts {
        owner,
        writable_by_everyone: false,
        writable_by_group,
    };
    LocationFacts {
        real_path: ProgramLocation::new(HostSystem::Linux, GCLOUD).unwrap(),
        ownership: Some((
            entry(Owner::User, false),
            vec![
                entry(Owner::User, group),
                entry(Owner::User, false),
                entry(Owner::User, false),
                entry(Owner::Root, false),
                entry(Owner::Root, false),
            ],
        )),
        fingerprint: Fingerprint {
            owner: Some(1000),
            mode: 0o755,
            size: 4096,
            modified: Some(1_766_102_400_000_000_123),
        },
    }
}

/// An app whose engine runs `gcloud` through [`FakeProcess`].
pub struct Clouding {
    pub rig: Rig,
    pub process: FakeProcess,
    pub engine: Engine,
    info: Arc<Mutex<Info>>,
    gone: Arc<Mutex<bool>>,
}

impl Clouding {
    /// A desktop whose `PATH` holds the user's `gcloud`, signed in as [`USER`].
    pub fn new() -> Self {
        let saved = Saved::new();
        let mut rig = Rig::with_saved(&saved);
        rig.capabilities = desktop_like().with(PortKind::Process, None, Support::Supported);
        let process = FakeProcess::new();
        process.set_inputs(SearchInputs {
            system: HostSystem::Linux,
            path: Some(FOLDER.to_owned()),
            home: None,
        });
        process.put_file(GCLOUD, facts(false));
        let info = Arc::new(Mutex::new(Info::User));
        let gone = Arc::new(Mutex::new(false));
        let google = Google {
            info: Arc::clone(&info),
            gone: Arc::clone(&gone),
        };
        let engine = engine(&rig, &saved, &google, &process);
        Self {
            rig,
            process,
            engine,
            info,
            gone,
        }
    }

    /// From now on the listing of the account's projects no longer names [`PROJECT`].
    pub fn project_deleted(&self) {
        *self.gone.lock().unwrap() = true;
    }

    /// From now on token information answers `info`.
    pub fn info(&self, info: Info) {
        *self.info.lock().unwrap() = info;
    }

    /// No `gcloud` anywhere on `PATH`.
    pub fn without_gcloud(&self) {
        self.process.remove_file(GCLOUD);
    }

    /// The user's `gcloud` is also at `path`, which only the user can change.
    pub fn gcloud_at(&self, path: &str) {
        self.process.put_file(path, facts(false));
    }

    /// A group can write to the folder of `gcloud`.
    pub fn group_can_write(&self) {
        self.process.put_file(GCLOUD, facts(true));
    }

    /// The program at the confirmed location changed, as an update or a reinstall changes it:
    /// its fingerprint differs, so it is not run until the location is confirmed again.
    pub fn program_changed(&self) {
        let mut changed = facts(false);
        changed.fingerprint.size = 8192;
        self.process.put_file(GCLOUD, changed);
    }

    /// The next run checks the version and prints a token.
    pub fn signed_in(&self) {
        self.process
            .script(VERSION_ARGS, Some(0), VERSION_JSON, b"");
        self.process
            .script(PRINT_TOKEN_ARGS, Some(0), b"synthetic-printed-token\n", b"");
    }

    /// The next run prints a token, as the listing of the account's projects asks for one.
    pub fn prints(&self) {
        self.process
            .script(PRINT_TOKEN_ARGS, Some(0), b"synthetic-printed-token\n", b"");
    }

    /// The next run checks the version and prints no token, as a CLI with no sign-in does; what
    /// it writes must never be shown.
    pub fn not_signed_in(&self) {
        self.process
            .script(VERSION_ARGS, Some(0), VERSION_JSON, b"");
        self.process.script(
            PRINT_TOKEN_ARGS,
            Some(1),
            b"",
            b"synthetic-output-that-must-not-show",
        );
    }

    /// Mounts the app `width` by `height` screen points and lets the store open.
    pub fn mount(&self, width: f32, height: f32) -> Shell {
        let app = App::new(Host {
            platform: PlatformKind::Desktop,
            capabilities: self.rig.capabilities.clone(),
            engine: self.engine.clone(),
            spawner: Arc::new(self.rig.spawner.clone()),
            files: self
                .rig
                .files
                .clone()
                .map(|picker| Arc::new(picker) as Arc<dyn FilePicker>),
            opener: Some(Arc::new(FakeOpener::new()) as Arc<dyn Opener>),
            storage: None,
            clock: Arc::new(self.rig.clock.clone()),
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

    /// Tests the first saved connection through the engine, as another window would.
    pub fn engine_test(&self) -> Result<(), Error> {
        let id = self.connections().first().unwrap().id.clone();
        let mut invocation = self
            .engine
            .by(Caller::Interface)
            .call::<firecraft_engine::commands::connections::Test>(
            firecraft_engine::commands::connections::TestParams { connection: id },
        );
        self.rig.spawner.run_until_stalled();
        finished(&mut invocation).unwrap().map(|_| ())
    }

    /// Runs the command `C` through the engine, confirmed with `text`, as another window would.
    fn engine_runs<C: Command>(&self, params: C::Params, text: &str) {
        let engine = self.engine.by(Caller::Interface);
        let mut invocation = engine.call_confirming::<C>(params, vec![text.to_owned()]);
        self.rig.spawner.run_until_stalled();
        finished(&mut invocation).unwrap().unwrap();
    }

    /// Imports a connection of this method, which claims to be of `account`.
    pub fn import_one(&self, name: &str, account: &str) {
        let id = "5a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
        let contents = format!(
            "{{\"firecraft\": \"settings\", \"formatVersion\": 1, \"connections\": [{{\"id\": \"{id}\", \
             \"name\": \"{name}\", \"projectId\": \"{PROJECT}\", \"method\": \"gcloud\", \
             \"environment\": \"development\", \"principal\": \"{account}\", \"quotaProject\": \
             {{\"kind\": \"connectionProject\"}}, \"defaultDatabase\": \"(default)\", \
             \"requestConcurrency\": 8}}]}}"
        );
        let params = ImportParams {
            contents,
            sections: vec![FileSection::Connections],
            apply: true,
            confirmed: Vec::new(),
            connections: vec![ConnectionChoice {
                id: id.to_owned(),
                choice: Choice::Add,
                name: None,
            }],
            queries: Default::default(),
        };
        self.engine_runs::<Import>(params, name);
    }

    /// Tags the first saved connection, called `name`, as Production.
    pub fn becomes_production(&self, name: &str) {
        let connection = self.connections().remove(0).id;
        let params = UpdateParams {
            connection,
            environment: Some(Tag::Production),
            name: None,
            read_only: None,
            quota_project: None,
            colour: None,
            notes: None,
            default_database: None,
            request_concurrency: None,
            automatic_counts: None,
            principal_label: None,
        };
        self.engine_runs::<Update>(params, name);
    }

    /// The saved connections, as `connections.list` gives them.
    pub fn connections(&self) -> Vec<ConnectionView> {
        let mut invocation = self
            .engine
            .by(Caller::Interface)
            .call::<firecraft_engine::commands::connections::List>(
            firecraft_engine::commands::connections::ListParams {},
        );
        self.rig.spawner.run_until_stalled();
        finished(&mut invocation).unwrap().unwrap().connections
    }
}

fn engine(rig: &Rig, saved: &Saved, google: &Google, process: &FakeProcess) -> Engine {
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
            gcloud: Some(GcloudPorts {
                process: Arc::new(process.clone()),
                system: HostSystem::Linux,
            }),
            emulators: EmulatorReach::without_locators(PlatformKind::Desktop),
        }),
        Some(notify),
    )
}
