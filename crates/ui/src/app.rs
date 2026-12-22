//! The application object that the desktop and browser hosts drive (spec 002, section 4).
//!
//! A host builds the engine with its platform's adapters, hands it to [`App::new`] together with
//! what it knows about the platform ([`Host`]), and then calls [`App::frame`] once per frame with
//! what the platform reports about the user's preferences ([`System`]). The host draws nothing
//! itself and holds no interface state: everything the user sees comes from here, so that the
//! desktop app, the browser app and the interface tests run the same code.
//!
//! The seam is deliberately small, so that what the app shows grows inside this type without
//! changing any host:
//!
//! - [`Host`]: values fixed for the life of the app (platform kind, capability report, engine).
//! - [`System`]: values the platform may change while the app runs (reduced motion, pointer),
//!   with a way to say that the platform cannot tell.
//!   The system theme is not among them: egui receives it with every frame's input from the
//!   frame (`eframe` reads it from the window system and the browser), and the `System` theme
//!   choice follows it live (UX-060). The user's settings ([`preferences`]) win over `System`.
//! - [`App::frame`]: one call per frame. It never asks for a frame by itself while idle
//!   (ARC-043, ARC-062): it repaints on input, on an engine event (the host's engine notifies
//!   the frame) and while an animation runs.
//! - The texts of [`page`], which the browser host shows outside the canvas, where egui cannot
//!   draw: the notice of UX-132 for assistive technology, and the reasons it may refuse to start.
//!
//! Inside, the app is the shell of spec 006, section 3 ([`shell`]): its regions, laid out for
//! the layout class of the window ([`layout`]), with the start screen and Settings (About among
//! its sections) in the workspace. [`view`] and [`capability`] are the pieces every screen uses
//! for its loading, empty, partial and error states (UX-160) and to explain a capability the
//! platform lacks (PRD-003).

pub(crate) mod about;
pub mod action;
pub(crate) mod add;
pub mod capability;
pub(crate) mod clipboard;
pub(crate) mod confirming;
pub(crate) mod connections;
pub(crate) mod data;
pub mod diagnostics;
pub(crate) mod editing;
pub(crate) mod emulators;
pub(crate) mod first_run;
pub(crate) mod google;
pub(crate) mod home;
pub(crate) mod importing;
pub(crate) mod kept;
pub mod layout;
pub(crate) mod overview;
pub mod palette;
pub mod persist;
pub mod preferences;
pub mod privacy;
pub(crate) mod screens;
pub(crate) mod settings;
pub(crate) mod shell;
pub(crate) mod stored;
pub(crate) mod suggest;
pub(crate) mod switcher;
pub mod view;
pub mod workspace;

pub use about::{Libraries, Library, build_name, trademark_notice};
pub use add::{client_secret_fields, secret_fields};
pub use clipboard::ClipboardWriter;
pub use data::{filter_label, google_permissions_page};
pub use layout::LayoutClass;
pub use persist::{Persistence, PersistentStorage};
pub use preferences::{MotionChoice, PreferenceStore, Preferences, SessionStore};
pub use settings::{Section, Setting};
pub use shell::{Destination, Region, Side, Which, shortcuts};

use egui::{CentralPanel, Frame, Margin, Rect, ScrollArea, Ui, UiBuilder, Vec2, ViewportCommand};
use firecraft_engine::commands::{AppInfo, AppInfoOutput, AppInfoParams};
use firecraft_engine::{Caller, Engine, Event, Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::Category;
use firecraft_ports::{
    CapabilityReport, Clock, FilePicker, LocalTimeFormat, Opener, PlatformKind, Spawner,
};
use std::sync::Arc;

use crate::appearance::{Appearance, Motion, Pointer};
use crate::ident;
use crate::tokens::breakpoint;
use add::End;
use screens::Screens;
use shell::Shell;
use view::Load;

/// The smallest window the desktop app allows, in layout points: the narrowest layout width of
/// UX-042 wide, and [`breakpoint::SHORTEST`] tall, the lowest at which the narrowest layout
/// still shows its bars and a workspace of several rows. A host gives it to the window builder
/// before the first frame (at an interface scale of 100%); from then on the app keeps it under
/// the current scale, so that in screen points it is [`min_window_size`].
pub const MIN_WINDOW_SIZE: Vec2 = Vec2::new(breakpoint::NARROWEST, breakpoint::SHORTEST);

/// The size of a new desktop window, in points: the lower bound of the Expanded class wide, and
/// as tall as the Medium class begins, so that it fits a small laptop screen.
pub const DEFAULT_WINDOW_SIZE: Vec2 = Vec2::new(breakpoint::EXPANDED, breakpoint::MEDIUM);

/// The smallest window, in screen points, at the interface `scale`: [`MIN_WINDOW_SIZE`] under
/// that scale. The scale is taken within its range first. This is what the window's minimum
/// comes to; the app asks for it in layout points ([`MIN_WINDOW_SIZE`]).
#[must_use]
pub fn min_window_size(scale: f32) -> Vec2 {
    let scale = Appearance {
        scale,
        ..Appearance::default()
    }
    .clamped_scale();
    Vec2::new(MIN_WINDOW_SIZE.x * scale, MIN_WINDOW_SIZE.y * scale)
}

/// What a host knows when it starts the app, and that does not change while it runs.
#[derive(Clone)]
pub struct Host {
    /// Desktop or web: the web build shows the notice of UX-132.
    pub platform: PlatformKind,
    /// What the platform's adapters can do (ARC-022), so that the interface can explain what is
    /// missing (PRD-003).
    pub capabilities: CapabilityReport,
    /// The engine, built with the platform's adapters and a notify that asks the frame for a
    /// repaint, so that an engine event is shown at once and nothing repaints while idle.
    pub engine: Engine,
    /// The engine's spawner: the interface waits on it for what is not a command, such as the
    /// file picker and opening the store again, never on its own thread (ARC-040).
    pub spawner: Arc<dyn Spawner>,
    /// The platform's file picker, or `None` where there is none: exporting and importing
    /// settings say so then.
    pub files: Option<Arc<dyn FilePicker>>,
    /// What opens a web address in the system browser, or `None` where the platform has
    /// nothing to open one with: the address is then shown to copy, with no button (CON-100).
    pub opener: Option<Arc<dyn Opener>>,
    /// The browser's persistent storage, asked at the first save and shown in Settings → Data
    /// (SEC-077); `None` on desktop, which shows nothing of it.
    pub storage: Option<Arc<dyn PersistentStorage>>,
    /// The engine's clock: the overview says how long ago a connection was added, used and
    /// tested by it (SEC-009). The apps pass the clock their engine runs on; the rigs a fake.
    pub clock: Arc<dyn Clock>,
    /// The system's time zone and clock (ARC-072), which "Your system's time zone" and "As your
    /// system shows it" follow: the desktop app passes the system's, the web app the browser's,
    /// a platform that reports neither [`firecraft_ports::UnknownTimeFormat`], the rigs a fake.
    pub time_format: Arc<dyn LocalTimeFormat>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.platform)
            .field(&self.capabilities)
            .field(&self.engine)
            .field(&self.files.is_some())
            .field(&self.opener.is_some())
            .field(&self.storage.is_some())
            .finish_non_exhaustive()
    }
}

/// What the platform reports about the user's preferences, passed with every frame because it
/// may change while the app runs. A platform that cannot tell passes the default. The user's
/// own settings win over it (see [`Preferences::appearance`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct System {
    /// Whether the operating system or browser asks for reduced motion, or `None` when the host
    /// cannot read that setting (Linux at this stage, a browser without `matchMedia`, or
    /// readings that never succeeded). Then "Follow the system" means full motion, and Settings
    /// says so (PRD-003). A host that has not read the setting yet passes reduced motion, so
    /// that a user who asked for it never sees motion while the host finds out.
    pub motion: Option<Motion>,
    /// Whether the primary pointer is coarse (a touch screen).
    pub pointer: Pointer,
}

/// The engine invocations the app follows, one field per command it is waiting for. Each is
/// read once per frame, without waiting (ARC-040), and dropped when it ends.
#[derive(Default)]
struct Following {
    app_info: Option<Invocation<AppInfoOutput>>,
}

/// The application: all interface state, driven by a host one frame at a time.
pub struct App {
    /// The engine as the interface calls it: every command the screens send is the user's.
    engine: Invoker,
    /// When, in the frame's seconds, the store began opening, while it is.
    opening_since: Option<f64>,
    /// The appearance last written into the egui context, if any.
    applied: Option<Appearance>,
    /// The physical pixels per layout point (interface scale times the display's scale) for
    /// which the minimum window size was last asked, if it was.
    minimum_for: Option<f32>,
    following: Following,
    shell: Shell,
    screens: Screens,
}

impl App {
    /// The app, for the platform and engine of `host`. It asks the engine for `app.info` and
    /// for the settings at once; the answers arrive as engine events, and until the settings
    /// arrive the defaults are shown. Where the program has no store, the settings last for the
    /// session.
    #[must_use]
    pub fn new(host: Host) -> Self {
        let Host {
            platform,
            capabilities,
            engine,
            spawner,
            files,
            opener,
            storage,
            clock,
            time_format,
        } = host;
        let engine = engine.by(Caller::Interface);
        let following = Following {
            app_info: Some(engine.call::<AppInfo>(AppInfoParams {})),
        };
        let store = kept::EngineStore::new(engine.clone());
        Self {
            engine: engine.clone(),
            opening_since: None,
            applied: None,
            minimum_for: None,
            following,
            shell: Shell::default(),
            screens: Screens {
                platform,
                capabilities,
                system: System::default(),
                info: Load::Loading,
                preferences: Preferences::default(),
                store,
                engine,
                spawner,
                files,
                opener,
                persist: persist::Persist::new(storage),
                clipboard: None,
                data: data::Data::default(),
                drafts: Vec::new(),
                erased: false,
                opening_shown: false,
                reopening: None,
                data_asked: false,
                adding: None,
                saved: None,
                connections: connections::Connections::default(),
                accounts: google::Accounts::default(),
                home: home::Home::default(),
                editing: editing::Editing::default(),
                emulators: emulators::Emulators::default(),
                first_run: first_run::FirstRun::default(),
                active: None,
                overview: overview::Overview::default(),
                opened: false,
                switcher_search: String::new(),
                libraries: Libraries::embedded(),
                search: String::new(),
                about_requested: false,
                about_opened: false,
                workspace: workspace::Tabs::default(),
                resetting: settings::Resetting::default(),
                changing: crate::components::overlay::Overlay::default(),
                diagnostics: diagnostics::Diagnostics::default(),
                renderer: None,
                origin: None,
                asked: Vec::new(),
                suggestions: suggest::Suggestions::default(),
                clock,
                system_time: crate::dates::SystemTime::new(time_format),
                browser: None,
                not_canonical: None,
            },
        }
    }

    /// The app with `libraries` as the list of Rust libraries About shows, in place of the
    /// list embedded in this build.
    #[must_use]
    pub fn with_libraries(mut self, libraries: Libraries) -> Self {
        self.screens.libraries = libraries;
        self
    }

    /// The app with `renderer` as what draws its window, for the diagnostics bundle (ARC-082):
    /// the host says it, since only the host knows.
    #[must_use]
    pub fn with_renderer(mut self, renderer: impl Into<String>) -> Self {
        self.screens.renderer = Some(renderer.into());
        self
    }

    /// The app with `clipboard` as the browser's clipboard, whose answer says whether emptying
    /// it was done (SEC-033). The browser host gives it; without it, the toolkit writes the
    /// clipboard, as on desktop.
    #[must_use]
    pub fn with_clipboard(mut self, clipboard: std::sync::Arc<dyn ClipboardWriter>) -> Self {
        self.screens.clipboard = Some(clipboard);
        self
    }

    /// The app with `origin` as the origin its page was served from, which About shows on the
    /// web (SEC-073). The browser host gives it.
    #[must_use]
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        self.screens.origin = Some(origin.into());
        self
    }

    /// The app told which `browser` it runs in, and whether its page is `secure` (served over
    /// HTTPS), so that the emulators method knows whether it can reach this computer (CON-030).
    /// The browser host gives it; without it, the page is taken to be able to.
    #[must_use]
    pub fn with_browser(mut self, browser: capability::Browser, secure: bool) -> Self {
        self.screens.browser = Some((browser, secure));
        self
    }

    /// The app told that its page keeps nothing because its address is not the site's canonical
    /// one, or that address could not be read (REL-034): where the web app says why it saves
    /// nothing, it says this. The browser host gives it.
    #[must_use]
    pub fn with_not_canonical(mut self, why: capability::NotCanonical) -> Self {
        self.screens.not_canonical = Some(why);
        self
    }

    /// Prepares `ctx` before the first frame: the fonts and focus ring ([`crate::install`]) and
    /// the appearance. A host calls it once, when the frame gives it the context. A host that
    /// does not is not refused: the first [`App::frame`] does it then, and draws from the next
    /// frame on, once the fonts are in place.
    pub fn start(&mut self, ctx: &egui::Context) {
        crate::install(ctx);
        self.apply(ctx, self.screens.preferences.appearance(System::default()));
    }

    /// The app as it is once first run (UX-165) was left in this session: it opens on Home,
    /// whatever the store holds. For a host that starts the app for a purpose of its own, such
    /// as a test of another screen; nothing is saved, and erasing all data brings first run
    /// back.
    #[must_use]
    pub fn past_first_run(mut self) -> Self {
        self.screens.first_run = first_run::FirstRun::left();
        self
    }

    /// The platform this app runs on.
    #[must_use]
    pub const fn platform(&self) -> PlatformKind {
        self.screens.platform
    }

    /// What the platform's adapters can do.
    #[must_use]
    pub const fn capabilities(&self) -> &CapabilityReport {
        &self.screens.capabilities
    }

    /// The engine the app sends its commands to.
    #[must_use]
    pub const fn engine(&self) -> &Engine {
        self.engine.engine()
    }

    /// The settings as the user chose them.
    #[must_use]
    pub const fn preferences(&self) -> Preferences {
        self.screens.preferences
    }

    /// Changes the settings, as the Settings screen does, and keeps them in the store. They
    /// take effect at the next frame (UX-061).
    pub fn set_preferences(&mut self, preferences: Preferences) {
        self.screens.set_preferences(preferences);
    }

    /// The layout class of the last frame.
    #[must_use]
    pub const fn layout_class(&self) -> LayoutClass {
        self.shell.class
    }

    /// Where the workspace is.
    #[must_use]
    pub const fn destination(&self) -> Destination {
        self.shell.destination
    }

    /// Whether the navigator or the inspector is open in `class`, and how wide it is.
    #[must_use]
    pub const fn side(&self, class: LayoutClass, which: Which) -> Side {
        let sides = self.shell.sides.get(class);
        match which {
            Which::Navigator => sides.navigator,
            Which::Inspector => sides.inspector,
        }
    }

    /// Where `region` was drawn in the last frame, in points, or `None` when it was not
    /// drawn (a closed side region).
    #[must_use]
    pub fn region_rect(&self, region: Region) -> Option<Rect> {
        self.shell
            .drawn
            .iter()
            .find(|(drawn, _)| *drawn == region)
            .map(|(_, rect)| *rect)
    }

    /// Runs one frame: takes the platform's preferences and the engine's events, then draws.
    pub fn frame(&mut self, ui: &mut Ui, system: System) {
        let ctx = ui.ctx().clone();
        if !crate::is_installed(&ctx) {
            // Fonts given to egui take effect at the next frame: draw from then on.
            self.start(&ctx);
            ctx.request_repaint();
            return;
        }
        self.screens.system = system;
        self.screens
            .system_time
            .follow(self.screens.clock.now_utc());
        self.zoom_shortcuts(&ctx, system);
        self.follow(&ctx, system);
        self.keep_minimum_size(&ctx);
        let before = self.shell.destination;
        self.shell.handle_keys(&ctx, &mut self.screens);
        self.follow_engine();
        self.follow_store(&ctx);
        // The shell owns the whole window, whatever margin the host's `Ui` has.
        let window = ctx.content_rect();
        let mut root = ui.new_child(UiBuilder::new().max_rect(window));
        root.set_clip_rect(window);
        let panel = Frame::central_panel(root.style()).inner_margin(Margin::ZERO);
        CentralPanel::default_margins()
            .frame(panel)
            .show(&mut root, |ui| {
                let layout_width = ui.available_width();
                // UX-042: below the narrowest layout width the layout keeps that width and the
                // window scrolls sideways over it.
                ScrollArea::horizontal()
                    .id_salt(ident!("firecraft-window"))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let size = Vec2::new(
                            ui.available_width().max(breakpoint::NARROWEST),
                            ui.available_height(),
                        );
                        let rect = Rect::from_min_size(ui.max_rect().min, size);
                        self.shell.show(ui, rect, layout_width, &mut self.screens);
                        let _ = ui.advance_cursor_after_rect(rect);
                    });
            });
        let _ = ui.advance_cursor_after_rect(ui.max_rect());
        data::dialogs(&ctx, &mut self.screens);
        home::dialogs(&ctx, &mut self.screens);
        overview::dialogs(&ctx, &mut self.screens);
        google::dialogs(&ctx, &mut self.screens);
        editing::dialogs(&ctx, &mut self.screens);
        settings::dialogs(&ctx, &mut self.screens);
        self.shell.dialogs(&ctx, &mut self.screens);
        self.guard_quit(&ctx);
        workspace::dialogs::dialogs(&ctx, &mut self.screens);
        workspace::follow(&mut self.screens);
        // Add connection (CON-001), over whatever the workspace shows.
        if let Some(mut add) = self.screens.adding.take() {
            match add.show(&ctx, &mut self.screens) {
                End::Open => self.screens.adding = Some(add),
                End::Cancelled => {}
                End::Saved { connection } => self.screens.saved = Some(connection),
            }
        }
        if core::mem::take(&mut self.screens.erased) {
            // All data was erased: the app is where a first run starts, without a restart.
            self.screens.first_run = first_run::FirstRun::default();
            self.shell.go(Destination::Start);
        }
        if core::mem::take(&mut self.screens.data_asked) {
            self.shell.go(Destination::Settings);
        }
        if core::mem::take(&mut self.screens.opened) {
            self.shell.go(Destination::Overview);
        }
        // The overview of a connection that went gives way to Home.
        if self.shell.destination == Destination::Overview && self.screens.active.is_none() {
            self.shell.go(Destination::Start);
        }
        // Last, once every screen has had its chance to claim the keys (UX-007).
        shell::handle_window_keys(&ctx, self.screens.platform);
        let about_opened = core::mem::take(&mut self.screens.about_opened);
        if self.shell.destination == Destination::Settings
            && (before != Destination::Settings || about_opened)
        {
            self.retry_app_info(&ctx);
        }
    }

    /// Asks the engine for `app.info` again when the last request failed or was cancelled:
    /// opening Settings or About again retries, as their error panel says.
    fn retry_app_info(&mut self, ctx: &egui::Context) {
        if self.following.app_info.is_none() && matches!(self.screens.info, Load::Failed(_)) {
            self.following.app_info = Some(self.engine.call::<AppInfo>(AppInfoParams {}));
            self.screens.info = Load::Loading;
            ctx.request_repaint();
        }
    }

    /// The zoom shortcuts change the interface scale setting, as its buttons do (UX-068),
    /// each through its action (ARC-034).
    fn zoom_shortcuts(&mut self, ctx: &egui::Context, system: System) {
        let mut appearance = self.screens.preferences.appearance(system);
        let before = appearance.clamped_scale();
        if appearance.handle_shortcuts(ctx) {
            let action = if appearance.clamped_scale() > before {
                action::Action::ZoomIn
            } else if (appearance.scale - Appearance::default().scale).abs() < f32::EPSILON {
                action::Action::ZoomReset
            } else {
                action::Action::ZoomOut
            };
            self.screens.zoom(&action);
        }
    }

    /// Combines the settings with the platform's preferences, the user's choice winning, and
    /// writes the result into the context when it differs from what was written last.
    fn follow(&mut self, ctx: &egui::Context, system: System) {
        let appearance = self.screens.preferences.appearance(system);
        if self.applied != Some(appearance) {
            self.apply(ctx, appearance);
            // The style of this frame's widgets was taken before the change; draw once more so
            // that the screen shows the new appearance. This happens only on a change.
            ctx.request_repaint();
        }
    }

    fn apply(&mut self, ctx: &egui::Context, appearance: Appearance) {
        appearance.apply(ctx);
        self.applied = Some(appearance);
    }

    /// Keeps the minimum window size at [`MIN_WINDOW_SIZE`] under the current interface scale
    /// (UX-042), from the first frame on. Only a native window acts on the command; the browser
    /// ignores it.
    ///
    /// The command is in egui's points, which are layout points: the host multiplies it by the
    /// zoom factor (the interface scale) and the display's own scale when the frame has ended
    /// (`egui-winit`, `process_viewport_command`), and the window keeps the result in physical
    /// pixels. So the app asks for the minimum in layout points itself, and asks again whenever
    /// that product changes. A scale set during a frame takes effect at the next one, and the
    /// host converts this frame's command with the scale still in force; asking only once the
    /// new scale is in force keeps the two in step.
    ///
    /// When the display's scale changes (the window moves to another monitor), the window keeps
    /// enforcing the minimum it had in physical pixels until the app's next frame, which reads
    /// the new scale and sends the minimum again: for that moment the minimum is the old one.
    fn keep_minimum_size(&mut self, ctx: &egui::Context) {
        let pixels_per_point = ctx.zoom_factor()
            * ctx
                .input(|input| input.viewport().native_pixels_per_point)
                .unwrap_or(1.0);
        let changed = self
            .minimum_for
            .is_none_or(|kept| (pixels_per_point - kept).abs() > f32::EPSILON);
        if changed {
            self.minimum_for = Some(pixels_per_point);
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(MIN_WINDOW_SIZE));
        }
    }

    /// Takes in the store's state and what changed in the engine since the last frame, and
    /// says in the status bar that the store is opening once it has been for a moment, so that
    /// a quick opening shows nothing and a slow one moves nothing when it ends.
    fn follow_store(&mut self, ctx: &egui::Context) {
        let state = self.engine.engine().store_state();
        let changes = self.engine.engine().take_changes();
        self.screens.follow_store(&state, &changes);
        let now = ctx.input(|input| input.time);
        if state == firecraft_engine::StoreState::Opening {
            let since = *self.opening_since.get_or_insert(now);
            let delay = f64::from(crate::tokens::motion::PANEL.as_secs_f32());
            let waited = now - since;
            self.screens.opening_shown = waited >= delay;
            if !self.screens.opening_shown {
                ctx.request_repaint_after(core::time::Duration::from_secs_f64(delay - waited));
            }
        } else {
            self.opening_since = None;
            self.screens.opening_shown = false;
        }
    }

    /// Reads what the engine has delivered since the last frame, without waiting (ARC-040).
    fn follow_engine(&mut self) {
        if let Some(invocation) = &mut self.following.app_info
            && let Some(result) = take_result(
                invocation,
                || tr!("The version and build of FireCraft could not be read."),
                // Opening About again asks again (`retry_app_info`).
                || {
                    tr!(
                        "Open About again to retry. If this happens again, report it with the \
                         details below."
                    )
                },
            )
        {
            self.screens.info = result;
            self.following.app_info = None;
        }
    }
}

/// The end of `invocation`, if it has ended: its result, or the error report of why it did not
/// finish. `what` says what failed, for the report, and `retry` how the user asks again, the
/// next step of every failure that asking again may mend: all but one the platform cannot do.
fn take_result<T>(
    invocation: &mut Invocation<T>,
    what: impl FnOnce() -> String,
    retry: impl FnOnce() -> String,
) -> Option<Load<T>> {
    while let Some(event) = invocation.try_next() {
        match event {
            Event::Finished(value) => return Some(Load::Ready(value)),
            Event::Failed(error) => {
                let mut report = view::report(&error, &what());
                if error.category() != Category::Unsupported {
                    report.next_step = retry();
                }
                return Some(Load::Failed(report));
            }
            Event::Cancelled => {
                let mut report = view::cancelled(&what());
                report.next_step = retry();
                return Some(Load::Failed(report));
            }
            Event::Started | Event::Progress(_) | Event::PartialResult(_) => {}
        }
    }
    None
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.screens.platform)
            .field(&self.applied)
            .finish_non_exhaustive()
    }
}

/// How [`App::add_connection`] opens **Add connection**: what a host or a test passes where no
/// screen of this version leads yet.
pub enum AddStart {
    /// The method chooser (CON-001).
    Methods,
    /// With a file dropped on the window (UX-362).
    Dropped(egui::DroppedFileHandle),
    /// Another project with the credential of this connection (CON-014).
    Project(firecraft_engine::connections::view::ConnectionView),
    /// A new credential for this connection (CON-101), or the next token of a pasted-token
    /// connection (CON-028).
    Credential(firecraft_engine::connections::view::ConnectionView),
}

impl App {
    /// Opens **Add connection** from `start`, unless it is open already. It is drawn from the
    /// next frame on.
    pub fn add_connection(&mut self, start: AddStart) {
        if self.screens.adding.is_some() {
            return;
        }
        let start = match start {
            AddStart::Methods => add::Start::Methods,
            AddStart::Dropped(file) => add::Start::Dropped(file),
            AddStart::Project(connection) => add::Start::Project(Box::new(connection)),
            AddStart::Credential(connection) => add::Start::Credential(Box::new(connection)),
        };
        self.screens.adding = Some(add::Add::new(start));
    }

    /// Whether **Add connection** holds the text of a key or token beyond its masked fields
    /// (CON-012): from the check of a key to the add that saves it, and never once it is saved,
    /// refused or replaced, or Add connection has closed.
    #[must_use]
    pub fn holds_credential_text(&self) -> bool {
        self.screens
            .adding
            .as_ref()
            .is_some_and(add::Add::holds_secret)
    }

    /// The active connection's ID, if one is open (UX-361). A connection that **Add connection**
    /// saved becomes it at once.
    #[must_use]
    pub fn active_connection(&self) -> Option<&str> {
        self.screens.active.as_deref()
    }

    /// Adds a type of tab to the workspace (spec 006, section 4): the explorer of a service
    /// registers its own. One registered under a kind already known replaces it.
    #[must_use]
    pub fn with_tab_type(mut self, tab_type: std::rc::Rc<dyn workspace::TabType>) -> Self {
        self.screens.workspace.register(tab_type);
        self
    }

    /// Opens `visit` as the opening rules say (UX-020, UX-305): the tab that shows it is
    /// focused, the focused tab is replaced, or a new tab is added; with `new_tab` it never
    /// replaces. Done at the next frame, through the confirmation of unsaved edits (UX-365).
    pub fn open_resource(&mut self, visit: workspace::model::Visit, new_tab: bool) {
        self.screens.asked.push((
            action::Action::Open(Box::new(visit), new_tab),
            shell::Via::default(),
        ));
    }

    /// The workspace as it is now: its panes and tabs.
    #[must_use]
    pub fn workspace(&self) -> &workspace::model::Workspace {
        &self.screens.workspace.model
    }

    /// The workspace session (UX-024): what another part of the app stores and gives back.
    #[must_use]
    pub fn workspace_session(&self) -> workspace::model::Session {
        self.screens.workspace.model.session()
    }

    /// Restores a workspace session (UX-024) in place of the whole workspace: every tab not
    /// loaded, each history empty, and the tabs it replaces gone with their contents, their
    /// dialogs and any question about their unsaved edits.
    ///
    /// # Errors
    ///
    /// A session the app could never have written ([`workspace::model::Workspace::from_session`]
    /// lists what is refused) restores nothing: the workspace is left without tabs, as UX-024
    /// says of a record that cannot be read, and the refusal is returned for the caller to set
    /// the record aside, say why (`workspace_session.unreadable`) and save no session.
    pub fn restore_workspace(
        &mut self,
        session: &workspace::model::Session,
    ) -> Result<(), workspace::model::Unreadable> {
        let before = &self.screens.workspace.model;
        let restored = workspace::model::Workspace::from_session(session, before);
        let refused = restored.as_ref().err().copied();
        let model = restored.unwrap_or_else(|_| before.cleared());
        self.screens.workspace.replace(model);
        workspace::follow(&mut self.screens);
        if !self.screens.workspace.model.is_empty() {
            self.screens.opened = true;
        }
        refused.map_or(Ok(()), Err)
    }

    /// Quitting with unsaved edits asks first (UX-365): the request to close is held until the
    /// confirmation is answered.
    fn guard_quit(&mut self, ctx: &egui::Context) {
        let guard = &self.screens.workspace.guard;
        if guard.quit || guard.is_open() {
            return;
        }
        if ctx.input(|input| input.viewport().close_requested())
            && self.screens.workspace.any_unsaved()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            let tabs = self.screens.workspace.all_unsaved();
            self.screens
                .workspace
                .guard
                .ask(workspace::dialogs::After::Quit, tabs, None);
        }
    }
}

/// The product's name, as the window title and the start screen show it.
#[must_use]
pub fn product_name() -> String {
    tr!("FireCraft")
}

/// Texts that the browser host shows in the page itself, outside the canvas: assistive
/// technology reads the page, not the canvas (KC-086), and some of these appear when the app
/// does not start at all.
pub mod page {
    use firecraft_i18n::tr;

    /// The notice of UX-132: the web build exposes no accessibility tree, and the desktop app
    /// does.
    #[must_use]
    pub fn accessibility_notice() -> String {
        tr!(
            "Screen readers and other assistive technology cannot read this web version yet: the \
             browser sees a single drawing surface, not the controls on it. The desktop app for \
             Windows and macOS works with assistive technology."
        )
    }

    /// Why the app does not start inside a frame of another site (SEC-075).
    #[must_use]
    pub fn framed_refusal() -> String {
        tr!(
            "FireCraft does not run inside another site's page, because that page could lead you \
             into actions you did not mean to take. Open FireCraft in a tab of its own."
        )
    }

    /// Why the app did not start: the browser could not provide what it needs to draw.
    #[must_use]
    pub fn start_failed() -> String {
        tr!(
            "FireCraft could not start in this browser. It needs WebGPU or WebGL 2, which current \
             versions of Chrome, Edge, Firefox and Safari provide."
        )
    }

    /// What the page says after the app stopped on an internal error (SEC-043).
    #[must_use]
    pub fn crashed() -> String {
        tr!("FireCraft stopped because of an internal error. Reload the page to start it again.")
    }
}
