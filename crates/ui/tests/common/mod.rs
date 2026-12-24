//! What the interface tests of the shell share: an app over an engine whose tasks run when the
//! test says so, mounted as a host mounts it.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers: each test file uses some of them, and a failed unwrap is the report"
)]

pub mod adding;
pub mod emulators;
pub mod gcloud;
pub mod google;
pub mod home;
pub mod workspace;

use std::sync::{Arc, Mutex, OnceLock};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::{
    About, BuildInfo, CredentialHome, Engine, Fencing, Notify, Ports, Registry, StorePorts,
    StoreSource, commands,
};
use firecraft_model::Error;
use firecraft_ports::capability::reasons;
use firecraft_ports::fakes::{
    FakeClock, FakeFilePicker, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink,
    FakeRandom, FakeSpawner, FakeTimeFormat,
};
use firecraft_ports::{
    BoxFuture, CapabilityReport, FilePicker, InstanceGuard, InstanceLock as _, KeyProtector,
    KvStore, Logger, PlatformKind, PortKind, Spawner, Support,
};
use firecraft_testkit::ui::Mount;
use firecraft_ui::app::{App, Host, Libraries, Preferences, System};
use firecraft_ui::appearance::{Motion, ThemeChoice};

/// The version the test build reports through `app.info`.
pub const VERSION: &str = "9.8.7";
/// The commit the test build reports.
pub const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// The shell mounted with its app and the system's preferences.
pub type Shell = Harness<'static, (App, System)>;

/// The saved data of a device, as the store's fake adapters hold it: what an app built over
/// it opens, and what a second app built over it finds again, as after a restart.
#[derive(Clone)]
pub struct Saved {
    pub kv: FakeKvStore,
    pub keys: FakeKeyProtector,
    pub lock: FakeInstanceLock,
    /// The error the next opening of the key-value store fails with, once.
    pub open_fails: Arc<Mutex<Option<Error>>>,
    /// While held, opening the key-value store waits, as a slow disk or keychain prompt does.
    pub gate: Gate,
}

/// A wait that a test ends: futures that pass it stay pending while it is held.
#[derive(Clone, Default)]
pub struct Gate(Arc<Mutex<(bool, Vec<std::task::Waker>)>>);

impl Gate {
    /// Holds every future that reaches the gate from now on.
    pub fn hold(&self) {
        self.0.lock().unwrap().0 = true;
    }

    /// Lets every waiting future go on.
    pub fn release(&self) {
        let wakers = {
            let mut state = self.0.lock().unwrap();
            state.0 = false;
            std::mem::take(&mut state.1)
        };
        for waker in wakers {
            waker.wake();
        }
    }

    /// Waits until the gate is not held.
    pub fn pass(&self) -> impl Future<Output = ()> + Send + 'static {
        let gate = self.clone();
        std::future::poll_fn(move |context| {
            let mut state = gate.0.lock().unwrap();
            if state.0 {
                state.1.push(context.waker().clone());
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(())
            }
        })
    }
}

impl Saved {
    /// A device where nothing is saved yet.
    pub fn new() -> Self {
        Self {
            kv: FakeKvStore::new(),
            keys: FakeKeyProtector::new().deriving(),
            lock: FakeInstanceLock::new(),
            open_fails: Arc::new(Mutex::new(None)),
            gate: Gate::default(),
        }
    }

    /// The same saved data, as another process finds it: the lock is its own, since the
    /// process that held it has ended.
    pub fn after_restart(&self) -> Self {
        Self {
            lock: FakeInstanceLock::new(),
            ..self.clone()
        }
    }

    /// The store's ports over this saved data, as a host gives them to the engine.
    pub fn ports(&self) -> StorePorts {
        StorePorts {
            source: Arc::new(self.clone()),
            random: Arc::new(FakeRandom::with_seed(11)),
            clock: Arc::new(FakeClock::default()),
            fencing: Fencing::Exclusive,
            credentials: CredentialHome::Vault,
        }
    }
}

impl StoreSource for Saved {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        self.lock.try_acquire()
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        let failure = self.open_fails.lock().unwrap().take();
        let kv: Arc<dyn KvStore> = Arc::new(self.kv.clone());
        let gate = self.gate.pass();
        Box::pin(async move {
            gate.await;
            match failure {
                Some(error) => Err(error),
                None => Ok(kv),
            }
        })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        Ok(Arc::new(self.keys.clone()))
    }
}

/// How the app under test is built.
pub struct Rig {
    pub spawner: FakeSpawner,
    pub platform: PlatformKind,
    pub capabilities: CapabilityReport,
    /// The browser's persistent storage the host gives, `None` as on desktop.
    pub storage: Option<Arc<dyn firecraft_ui::app::PersistentStorage>>,
    pub commit: &'static str,
    /// Whether the engine knows `app.info`; without it the call fails.
    pub with_commands: bool,
    pub preferences: Preferences,
    pub system: System,
    /// The list of Rust libraries About shows; without one, the list embedded in this build.
    pub libraries: Option<Libraries>,
    /// The saved data the engine opens; without it, the program has no store and the settings
    /// last for the session.
    pub saved: Option<Saved>,
    /// The file picker; without it, the platform has none.
    pub files: Option<FakeFilePicker>,
    /// Whether the app shows first run when its store calls for it (UX-165). Off unless a test
    /// asks for it: the tests of other screens begin where first run was left.
    pub first_run: bool,
    /// The clock of the engine and of the host: at the epoch unless a test moves it.
    pub clock: FakeClock,
    /// The system's time zone and clock, as the host's port reports them: neither is reported
    /// unless a test sets them.
    pub time_format: FakeTimeFormat,
    context: Arc<OnceLock<egui::Context>>,
}

impl Rig {
    /// A desktop app with no capability report, still (reduced motion from the system).
    pub fn new() -> Self {
        Self {
            spawner: FakeSpawner::new(),
            platform: PlatformKind::Desktop,
            capabilities: desktop_like(),
            storage: None,
            commit: COMMIT,
            with_commands: true,
            preferences: Preferences::default(),
            system: System {
                motion: Some(Motion::Reduced),
                ..System::default()
            },
            libraries: None,
            saved: None,
            files: None,
            first_run: false,
            clock: FakeClock::default(),
            time_format: FakeTimeFormat::default(),
            context: Arc::new(OnceLock::new()),
        }
    }

    /// A desktop app whose engine opens `saved`, with a file picker.
    pub fn with_saved(saved: &Saved) -> Self {
        Self {
            saved: Some(saved.clone()),
            files: Some(FakeFilePicker::new()),
            ..Self::new()
        }
    }

    pub fn theme(mut self, theme: ThemeChoice) -> Self {
        self.preferences.theme = theme;
        self
    }

    pub fn app(&self) -> App {
        self.app_over(Arc::new(self.spawner.clone()))
    }

    /// The app as [`Rig::app`] builds it, over an engine whose tasks `spawner` runs.
    pub fn app_over(&self, spawner: Arc<dyn Spawner>) -> App {
        let clock = self.clock.clone();
        let registry = if self.with_commands {
            commands::registry(About {
                build: BuildInfo {
                    version: VERSION,
                    commit: self.commit,
                    date: "2026-12-19",
                },
                platform: self.platform,
                capabilities: self.capabilities.clone(),
            })
            .unwrap()
        } else {
            Registry::new()
        };
        let ports = Ports {
            spawner,
            clock: Arc::new(clock.clone()),
            logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock)),
        };
        let context = Arc::clone(&self.context);
        let notify: Arc<dyn Notify> = Arc::new(move || {
            if let Some(ctx) = context.get() {
                ctx.request_repaint();
            }
        });
        let store = self.saved.as_ref().map(Saved::ports);
        let files = self
            .files
            .clone()
            .map(|picker| Arc::new(picker) as Arc<dyn FilePicker>);
        let mut app = App::new(Host {
            platform: self.platform,
            capabilities: self.capabilities.clone(),
            engine: Engine::with_store(registry, ports.clone(), store, Some(notify)),
            spawner: ports.spawner,
            files,
            opener: None,
            storage: self.storage.clone(),
            clock: Arc::new(self.clock.clone()),
            time_format: Arc::new(self.time_format.clone()),
        });
        if self.saved.is_none() {
            app.set_preferences(self.preferences.clone());
        }
        if let Some(libraries) = &self.libraries {
            app = app.with_libraries(libraries.clone());
        }
        app
    }

    /// Mounts the app in a window `width` by `height` screen points, as a host does: one
    /// `frame` call per frame. The engine has not run yet.
    pub fn mount_sized(&self, width: f32, height: f32) -> Shell {
        self.mount_built(width, height, self.app())
    }

    /// Mounts `app` as [`Rig::mount_sized`] mounts its own; nothing runs its engine's tasks
    /// but the spawner it was built over.
    pub fn mount_app(&self, width: f32, height: f32, app: App) -> Shell {
        self.mount_built(width, height, app)
    }

    /// Mounts the app as [`Rig::mount_at`] does, built further by `build`, and runs the engine.
    pub fn mount_with(&self, width: f32, height: f32, build: impl FnOnce(App) -> App) -> Shell {
        let mut harness = self.mount_built(width, height, build(self.app()));
        self.spawner.run_until_stalled();
        harness.run_ok();
        harness
    }

    fn mount_built(&self, width: f32, height: f32, app: App) -> Shell {
        self.mount_framed(width, height, app, |_, _| {})
    }

    /// Mounts the app as [`Rig::mount_at`] does, at a height of 720, and runs `after` in each
    /// frame once the app has drawn it, on the app's own `Ui`: what `after` reads of the frame's
    /// input is what the app left for anything drawn after it, and what it draws is drawn as a
    /// screen's or an overlay's controls are.
    pub fn mount_then(
        &self,
        width: f32,
        after: impl FnMut(&mut egui::Ui, &App) + 'static,
    ) -> Shell {
        let mut harness = self.mount_framed(width, 720.0, self.app(), after);
        self.spawner.run_until_stalled();
        harness.run_ok();
        harness
    }

    fn mount_framed(
        &self,
        width: f32,
        height: f32,
        app: App,
        mut after: impl FnMut(&mut egui::Ui, &App) + 'static,
    ) -> Shell {
        let app = if self.first_run {
            app
        } else {
            app.past_first_run()
        };
        // The harness applies the appearance the app will apply itself, so that the two never
        // disagree after the harness has set up its context.
        let mount = Mount::new(width)
            .height(height)
            .appearance(self.preferences.appearance(self.system));
        let harness = mount.build((app, self.system), move |ui, (app, system)| {
            // Added in the first frame, before anything is drawn; egui ignores the later calls.
            ui.ctx().add_plugin(CopyLog::default());
            app.frame(ui, *system);
            after(ui, app);
        });
        self.context.set(harness.ctx.clone()).unwrap();
        harness
    }

    /// Mounts the app `width` screen points wide and runs the engine, so `app.info` has
    /// answered.
    pub fn mount(&self, width: f32) -> Shell {
        self.mount_at(width, 720.0)
    }

    /// Mounts the app `width` by `height` screen points and runs the engine.
    pub fn mount_at(&self, width: f32, height: f32) -> Shell {
        let mut harness = self.mount_sized(width, height);
        self.spawner.run_until_stalled();
        harness.run_ok();
        harness
    }
}

/// A report like the desktop adapters' in M0: the network, clock, randomness, tasks and log
/// work; the store and the rest are not built yet.
pub fn desktop_like() -> CapabilityReport {
    let mut report = CapabilityReport::new();
    for port in PortKind::ALL {
        let support = match port {
            PortKind::HttpClient
            | PortKind::Clock
            | PortKind::Random
            | PortKind::Spawner
            | PortKind::LogSink => Support::Supported,
            _ => Support::Unsupported(reasons::NOT_BUILT_YET),
        };
        report = report.with(port, None, support);
    }
    report
}

/// Every text that any frame of the mounted app asked the system clipboard to hold, in order
/// (SEC-033). The harness has no clipboard, so a test reads what the app asked for here instead
/// of from the frame that asked, whichever frame it was.
#[derive(Default)]
pub struct CopyLog(Vec<String>);

impl egui::Plugin for CopyLog {
    fn debug_name(&self) -> &'static str {
        "copy log"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.0.push(text.clone());
            }
        }
    }
}

/// What every frame since the app was mounted asked the clipboard to hold.
pub fn copies(harness: &Shell) -> Vec<String> {
    harness
        .ctx
        .with_plugin(|log: &mut CopyLog| log.0.clone())
        .expect("the rig adds the copy log in the first frame")
}

/// Runs the engine's tasks and the frames they ask for until neither has more to do.
pub fn settle(rig: &Rig, harness: &mut Shell) {
    for _ in 0..8 {
        rig.spawner.run_until_stalled();
        harness.run_ok();
    }
}

/// Whether a node with `role` and `label` is in the tree.
pub fn has(harness: &Shell, role: Role, label: &str) -> bool {
    harness
        .query_all_by_role(role)
        .any(|node| node.accesskit_node().label().as_deref() == Some(label))
}

/// Whether any node is labelled `label`.
pub fn shows(harness: &Shell, label: &str) -> bool {
    harness.query_all_by_label(label).next().is_some()
}

/// Clicks the button named `label` and lets the app settle.
pub fn click(harness: &mut Shell, label: &str) {
    harness.get_by_role_and_label(Role::Button, label).click();
    harness.run_ok();
}

/// Activates the control with `role` and `label` through the accessibility tree, as assistive
/// technology does, wherever it is scrolled to, and lets the app settle.
pub fn activate(harness: &mut Shell, role: Role, label: &str) {
    harness.get_by_role_and_label(role, label).click_accesskit();
    harness.run_ok();
}

/// Activates the control labelled `label`, whatever its role.
pub fn activate_label(harness: &mut Shell, label: &str) {
    harness.get_by_label(label).click_accesskit();
    harness.run_ok();
}

/// Resizes the window to `width` by `height` screen points at the app's scale.
pub fn resize(harness: &mut Shell, width: f32, height: f32) {
    let scale = harness.state().0.preferences().scale;
    harness.set_size(egui::Vec2::new(width / scale, height / scale));
    harness.run_ok();
}
