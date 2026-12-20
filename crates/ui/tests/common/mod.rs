//! What the interface tests of the shell share: an app over an engine whose tasks run when the
//! test says so, mounted as a host mounts it.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers: each test file uses some of them, and a failed unwrap is the report"
)]

use std::sync::{Arc, OnceLock};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::{About, BuildInfo, Engine, Notify, Ports, Registry, commands};
use firecraft_ports::capability::reasons;
use firecraft_ports::fakes::{FakeClock, FakeLogSink, FakeSpawner};
use firecraft_ports::{CapabilityReport, Logger, PlatformKind, PortKind, Spawner, Support};
use firecraft_testkit::ui::Mount;
use firecraft_ui::app::{App, Host, Libraries, Preferences, System};
use firecraft_ui::appearance::{Motion, ThemeChoice};

/// The version the test build reports through `app.info`.
pub const VERSION: &str = "9.8.7";
/// The commit the test build reports.
pub const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// The shell mounted with its app and the system's preferences.
pub type Shell = Harness<'static, (App, System)>;

/// How the app under test is built.
pub struct Rig {
    pub spawner: FakeSpawner,
    pub platform: PlatformKind,
    pub capabilities: CapabilityReport,
    pub commit: &'static str,
    /// Whether the engine knows `app.info`; without it the call fails.
    pub with_commands: bool,
    pub preferences: Preferences,
    pub system: System,
    /// The list of Rust libraries About shows; without one, the list embedded in this build.
    pub libraries: Option<Libraries>,
    context: Arc<OnceLock<egui::Context>>,
}

impl Rig {
    /// A desktop app with no capability report, still (reduced motion from the system).
    pub fn new() -> Self {
        Self {
            spawner: FakeSpawner::new(),
            platform: PlatformKind::Desktop,
            capabilities: desktop_like(),
            commit: COMMIT,
            with_commands: true,
            preferences: Preferences::default(),
            system: System {
                motion: Some(Motion::Reduced),
                ..System::default()
            },
            libraries: None,
            context: Arc::new(OnceLock::new()),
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
        let clock = FakeClock::default();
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
        let mut app = App::new(Host {
            platform: self.platform,
            capabilities: self.capabilities.clone(),
            engine: Engine::new(registry, ports, Some(notify)),
        });
        app.set_preferences(self.preferences);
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
        // The harness applies the appearance the app will apply itself, so that the two never
        // disagree after the harness has set up its context.
        let mount = Mount::new(width)
            .height(height)
            .appearance(self.preferences.appearance(self.system));
        let harness = mount.build((app, self.system), move |ui, (app, system)| {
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
