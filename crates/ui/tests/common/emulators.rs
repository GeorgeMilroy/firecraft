//! What the interface tests of the emulators share: an app over an engine whose HTTP client plays
//! the Firebase emulators, answering by `host:port path` as each emulator answers, and refusing
//! the connection where nothing is set to answer, as a port where nothing listens does. No real
//! emulator, program or host is reached.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use firecraft_engine::commands::connections::{DiscoverEmulators, DiscoverOutput, DiscoverParams};
use firecraft_engine::connections::emulators::EmulatorReach;
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{About, BuildInfo, Caller, Engine, NetworkPorts, Notify, Ports, commands};
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeFilePicker, FakeLogSink, FakeOpener, FakeSigner};
use firecraft_ports::{
    BodyStream, BoxFuture, ConditionalHosts, EgressPolicy, FilePicker, HttpClient, HttpRequest,
    HttpResponse, Logger, Opener, PlatformKind,
};
use firecraft_ui::app::{App, Host};

use super::adding::{finished, web_like};
use super::{COMMIT, Rig, Saved, Shell, VERSION, desktop_like, settle};

/// The project the emulators run for, as the Emulator UI names it.
pub const PROJECT: &str = "demo-project";
/// Another project.
pub const OTHER_PROJECT: &str = "demo-other";
/// The Cloud Firestore emulator at its default place.
pub const FIRESTORE: &str = "127.0.0.1:8080";
/// The Authentication emulator at its default place.
pub const AUTHENTICATION: &str = "127.0.0.1:9099";
/// The Emulator Hub at its default place.
pub const HUB: &str = "127.0.0.1:4400";
/// The Emulator UI at its default place.
pub const EMULATOR_UI: &str = "127.0.0.1:4000";
/// A host on another machine, which the test names and nothing resolves.
pub const OTHER_HOST: &str = "emulators.example.test:8080";

#[derive(Clone)]
enum Reply {
    Answer(u16, String),
    /// The request never ends.
    Hang,
}

/// The emulators, played by a fake.
#[derive(Clone)]
pub struct Suite {
    replies: Arc<Mutex<BTreeMap<String, Reply>>>,
    sent: Arc<Mutex<Vec<String>>>,
    policy: EgressPolicy,
}

struct Body(Option<Vec<u8>>);

impl BodyStream for Body {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.0.take().filter(|chunk| !chunk.is_empty());
        Box::pin(async move { Ok(chunk) })
    }
}

impl Suite {
    fn answer(&self, place: &str, status: u16, body: &str) {
        self.replies
            .lock()
            .unwrap()
            .insert(place.to_owned(), Reply::Answer(status, body.to_owned()));
    }

    /// The Cloud Firestore emulator runs at `host_port` (KC-177).
    pub fn firestore_runs(&self, host_port: &str) {
        self.answer(&format!("{host_port} /"), 200, "Ok");
    }

    /// The Authentication emulator runs at `host_port` (KC-311).
    pub fn authentication_runs(&self, host_port: &str) {
        self.answer(
            &format!("{host_port} /"),
            200,
            r#"{"authEmulator":{"ready":true}}"#,
        );
    }

    /// Something that is not an emulator answers at `host_port`.
    pub fn something_else_at(&self, host_port: &str) {
        self.answer(&format!("{host_port} /"), 200, "<html>a web server</html>");
    }

    /// The Emulator Hub lists the Firestore emulator, and the Emulator UI names [`PROJECT`].
    pub fn hub_lists_firestore(&self) {
        self.answer(
            &format!("{HUB} /emulators"),
            200,
            r#"{"firestore":{"name":"firestore","host":"127.0.0.1","port":8080}}"#,
        );
        self.answer(
            &format!("{EMULATOR_UI} /api/config"),
            200,
            &format!(
                r#"{{"projectId":"{PROJECT}","firestore":{{"name":"firestore","host":"127.0.0.1","port":8080}}}}"#
            ),
        );
    }

    /// The Emulator Hub lists only an emulator of another kind.
    pub fn hub_lists_hosting_only(&self) {
        self.answer(
            &format!("{HUB} /emulators"),
            200,
            r#"{"hosting":{"name":"hosting","host":"127.0.0.1","port":5000}}"#,
        );
    }

    /// The Emulator Hub never answers.
    pub fn hub_hangs(&self) {
        self.replies
            .lock()
            .unwrap()
            .insert(format!("{HUB} /emulators"), Reply::Hang);
    }

    /// Nothing answers at `host_port` any more.
    pub fn stops(&self, host_port: &str) {
        let prefix = format!("{host_port} ");
        self.replies
            .lock()
            .unwrap()
            .retain(|place, _| !place.starts_with(&prefix));
    }

    /// Every place asked, as `host:port path`, in order.
    pub fn sent(&self) -> Vec<String> {
        self.sent.lock().unwrap().clone()
    }
}

impl HttpClient for Suite {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        // The adapter's own check, under the policy the engine fills (SEC-054, CON-035).
        if let Err(error) = firecraft_ports::http::admit(&self.policy, &request) {
            return Box::pin(async move { Err(error) });
        }
        let url = request.url();
        let place = format!(
            "{}:{} {}",
            url.host_str().unwrap_or_default(),
            url.port_or_known_default().unwrap_or_default(),
            url.path()
        );
        self.sent.lock().unwrap().push(place.clone());
        match self.replies.lock().unwrap().get(&place).cloned() {
            Some(Reply::Answer(status, body)) => Box::pin(async move {
                Ok(HttpResponse {
                    status,
                    headers: Vec::new(),
                    body: Box::new(Body(Some(body.into_bytes()))),
                })
            }),
            Some(Reply::Hang) => Box::pin(std::future::pending()),
            None => Box::pin(async {
                Err(Error::new(
                    Category::Network,
                    error_code!("network.connect"),
                ))
            }),
        }
    }
}

/// An app whose engine saves to a device and reaches the [`Suite`].
pub struct Emulating {
    pub rig: Rig,
    pub saved: Saved,
    pub suite: Suite,
    pub engine: Engine,
    picker: FakeFilePicker,
}

impl Emulating {
    /// The desktop app.
    pub fn new() -> Self {
        Self::on(PlatformKind::Desktop)
    }

    /// The app on `platform`; the web's egress policy is fixed when it is built (SEC-070).
    pub fn on(platform: PlatformKind) -> Self {
        let saved = Saved::new();
        let mut rig = Rig::with_saved(&saved);
        rig.platform = platform;
        rig.capabilities = match platform {
            PlatformKind::Desktop => desktop_like(),
            PlatformKind::Web => web_like(),
        };
        let policy = match platform {
            PlatformKind::Desktop => EgressPolicy::with_conditional(ConditionalHosts::fillable()),
            PlatformKind::Web => EgressPolicy::fixed(),
        };
        let suite = Suite {
            replies: Arc::default(),
            sent: Arc::default(),
            policy: policy.clone(),
        };
        let engine = engine(&rig, &saved, &suite, policy);
        let picker = rig.files.clone().unwrap();
        Self {
            rig,
            saved,
            suite,
            engine,
            picker,
        }
    }

    /// Mounts the app `width` by `height` screen points and lets the store open.
    pub fn mount(&self, width: f32, height: f32) -> Shell {
        self.mount_with(width, height, |app| app)
    }

    /// Mounts the app as [`Emulating::mount`] does, built further by `build`.
    pub fn mount_with(&self, width: f32, height: f32, build: impl FnOnce(App) -> App) -> Shell {
        let app = App::new(Host {
            platform: self.rig.platform,
            capabilities: self.rig.capabilities.clone(),
            engine: self.engine.clone(),
            spawner: Arc::new(self.rig.spawner.clone()),
            files: Some(Arc::new(self.picker.clone()) as Arc<dyn FilePicker>),
            opener: Some(Arc::new(FakeOpener::new()) as Arc<dyn Opener>),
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

    /// One discovery run, as the desktop app's run at start makes it, outside the interface.
    pub fn discover(&self) -> DiscoverOutput {
        let mut invocation = self
            .engine
            .by(Caller::Interface)
            .call::<DiscoverEmulators>(DiscoverParams { at_start: false });
        self.rig.spawner.run_until_stalled();
        finished(&mut invocation).unwrap().unwrap()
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

fn engine(rig: &Rig, saved: &Saved, suite: &Suite, policy: EgressPolicy) -> Engine {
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
            http: Arc::new(suite.clone()),
            signer: Arc::new(FakeSigner::new()),
            policy,
            google: None,
            gcloud: None,
            emulators: EmulatorReach::without_locators(rig.platform),
        }),
        Some(notify),
    )
}
