//! The application object that the desktop and browser hosts drive (spec 002, section 4).
//!
//! A host builds the engine with its platform's adapters, hands it to [`App::new`] together with
//! what it knows about the platform ([`Host`]), and then calls [`App::frame`] once per frame with
//! what the platform reports about the user's preferences ([`System`]). The host draws nothing
//! itself and holds no interface state: everything the user sees comes from here, so that the
//! desktop app, the browser app and the interface tests run the same code.
//!
//! The seam is deliberately small, so that the application shell (regions, settings, About),
//! which the next stage brings, replaces the start screen inside this type without changing any
//! host:
//!
//! - [`Host`]: values fixed for the life of the app (platform kind, capability report, engine).
//! - [`System`]: values the platform may change while the app runs (reduced motion, pointer).
//!   The system theme is not among them: egui receives it with every frame's input from the
//!   frame (`eframe` reads it from the window system and the browser), and the `System` theme
//!   choice follows it live (UX-060).
//! - [`App::frame`]: one call per frame. It never asks for a frame by itself while idle
//!   (ARC-043, ARC-062): it repaints on input, on an engine event (the host's engine notifies
//!   the frame) and while an animation runs.
//! - The texts of [`page`], which the browser host shows outside the canvas, where egui cannot
//!   draw: the notice of UX-132 for assistive technology, and the reasons it may refuse to start.
//!
//! For now the start screen shows the product name, the version that `app.info` reports through
//! the engine, the "no connections yet" empty state and, on the web, the notice of UX-132.

use egui::{
    Align, CentralPanel, Frame, Layout, Margin, RichText, ScrollArea, Ui, Vec2, ViewportCommand,
};
use firecraft_engine::commands::{AppInfo, AppInfoOutput, AppInfoParams};
use firecraft_engine::{Engine, Event, Invocation};
use firecraft_i18n::tr;
use firecraft_ports::{CapabilityReport, PlatformKind};

use crate::appearance::{Appearance, Motion, Pointer};
use crate::components::chip::Status;
use crate::components::feedback;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{breakpoint, shape, space, text};

/// The colors the start screen draws itself, on the window's background; the contrast test
/// checks each pair (UX-064).
pub const INKS: &[Ink] = &[NAME, VERSION];
/// The product's name.
const NAME: Ink = Ink::text(Token::Text, &[Token::Canvas]);
/// The version under it.
const VERSION: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);

/// The smallest window the desktop app allows, in points at an interface scale of 100%: it keeps
/// the narrowest layout width of UX-042. At a larger interface scale the app raises the minimum
/// with the scale (see [`App::frame`]).
pub const MIN_WINDOW_SIZE: Vec2 = Vec2::splat(breakpoint::NARROWEST);

/// The size of a new desktop window, in points: the lower bound of the Expanded class wide, and
/// as tall as the Medium class begins, so that it fits a small laptop screen.
pub const DEFAULT_WINDOW_SIZE: Vec2 = Vec2::new(breakpoint::EXPANDED, breakpoint::MEDIUM);

/// What a host knows when it starts the app, and that does not change while it runs.
#[derive(Clone, Debug)]
pub struct Host {
    /// Desktop or web: the web build shows the notice of UX-132.
    pub platform: PlatformKind,
    /// What the platform's adapters can do (ARC-022), so that the interface can explain what is
    /// missing (PRD-003).
    pub capabilities: CapabilityReport,
    /// The engine, built with the platform's adapters and a notify that asks the frame for a
    /// repaint, so that an engine event is shown at once and nothing repaints while idle.
    pub engine: Engine,
}

/// What the platform reports about the user's preferences, passed with every frame because it
/// may change while the app runs. A platform that cannot tell passes the default, which is what
/// the user gets until they change the setting (UX-125, UX-044).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct System {
    /// Whether the operating system or browser asks for reduced motion.
    pub motion: Motion,
    /// Whether the primary pointer is coarse (a touch screen).
    pub pointer: Pointer,
}

/// What the start screen knows about this build, from `app.info`.
enum BuildState {
    /// The command runs; the screen shows no version yet.
    Asking(Invocation<AppInfoOutput>),
    /// The version, as `app.info` reported it.
    Known(&'static str),
    /// `app.info` failed or was cancelled. The screen goes without a version; the engine has
    /// logged why.
    Unknown,
}

/// The application: all interface state, driven by a host one frame at a time.
pub struct App {
    platform: PlatformKind,
    capabilities: CapabilityReport,
    engine: Engine,
    appearance: Appearance,
    /// The appearance last written into the egui context, if any.
    applied: Option<Appearance>,
    /// The interface scale for which the minimum window size was last set.
    minimum_for_scale: f32,
    build: BuildState,
    /// The user pressed "Add connection", which this preview cannot do yet.
    asked_to_add: bool,
}

impl App {
    /// The app, for the platform and engine of `host`. It asks the engine for `app.info` at once;
    /// the answer arrives as an engine event.
    #[must_use]
    pub fn new(host: Host) -> Self {
        let Host {
            platform,
            capabilities,
            engine,
        } = host;
        let build = BuildState::Asking(engine.call::<AppInfo>(AppInfoParams {}));
        Self {
            platform,
            capabilities,
            engine,
            appearance: Appearance::default(),
            applied: None,
            minimum_for_scale: crate::tokens::scale::DEFAULT,
            build,
            asked_to_add: false,
        }
    }

    /// Prepares `ctx` before the first frame: the fonts and focus ring ([`crate::install`]) and
    /// the appearance. A host calls it once, when the frame gives it the context.
    pub fn start(&mut self, ctx: &egui::Context) {
        crate::install(ctx);
        self.apply(ctx);
    }

    /// The platform this app runs on.
    #[must_use]
    pub const fn platform(&self) -> PlatformKind {
        self.platform
    }

    /// What the platform's adapters can do.
    #[must_use]
    pub const fn capabilities(&self) -> &CapabilityReport {
        &self.capabilities
    }

    /// The engine the app sends its commands to.
    #[must_use]
    pub const fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Runs one frame: takes the platform's preferences and the engine's events, then draws.
    pub fn frame(&mut self, ui: &mut Ui, system: System) {
        let ctx = ui.ctx().clone();
        self.follow(&ctx, system);
        if self.appearance.handle_shortcuts(&ctx) {
            self.applied = Some(self.appearance);
        }
        self.keep_minimum_size(&ctx);
        self.read_engine();
        let panel = Frame::central_panel(ui.style()).inner_margin(Margin::ZERO);
        CentralPanel::default_margins().frame(panel).show(ui, |ui| {
            // UX-042: below the narrowest layout width the content keeps its width and the
            // window scrolls sideways over it.
            ScrollArea::both()
                .id_salt(ident!("firecraft-start"))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(breakpoint::NARROWEST);
                    self.start_screen(ui);
                });
        });
    }

    /// Takes the platform's preferences into the appearance, and writes the appearance into the
    /// context when it differs from what was written last.
    fn follow(&mut self, ctx: &egui::Context, system: System) {
        self.appearance.motion = system.motion;
        self.appearance.pointer = system.pointer;
        if self.applied != Some(self.appearance) {
            self.apply(ctx);
            // The style of this frame's widgets was taken before the change; draw once more so
            // that the screen shows the new appearance. This happens only on a change.
            ctx.request_repaint();
        }
    }

    fn apply(&mut self, ctx: &egui::Context) {
        self.appearance.apply(ctx);
        self.applied = Some(self.appearance);
    }

    /// Keeps the minimum window size at the narrowest layout width under the current interface
    /// scale (UX-042). Only a native window acts on the command; the browser ignores it.
    fn keep_minimum_size(&mut self, ctx: &egui::Context) {
        let scale = self.appearance.clamped_scale();
        if (scale - self.minimum_for_scale).abs() > f32::EPSILON {
            self.minimum_for_scale = scale;
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Vec2::new(
                MIN_WINDOW_SIZE.x * scale,
                MIN_WINDOW_SIZE.y * scale,
            )));
        }
    }

    /// Reads what the engine has delivered since the last frame, without waiting (ARC-040).
    fn read_engine(&mut self) {
        let BuildState::Asking(invocation) = &mut self.build else {
            return;
        };
        while let Some(event) = invocation.try_next() {
            match event {
                Event::Finished(info) => {
                    self.build = BuildState::Known(info.version);
                    return;
                }
                Event::Failed(_) | Event::Cancelled => {
                    self.build = BuildState::Unknown;
                    return;
                }
                Event::Started | Event::Progress(_) | Event::PartialResult(_) => {}
            }
        }
    }

    /// The temporary start screen: one centered column, at most as wide as the Medium class
    /// begins, with a margin on either side.
    fn start_screen(&mut self, ui: &mut Ui) {
        let available = ui.available_width();
        let column = (available - space::L - space::L)
            .min(breakpoint::MEDIUM)
            .max(text::MEASURE.min(available));
        let side = ((available - column) * shape::HALF).max(0.0);
        ui.horizontal_top(|ui| {
            ui.add_space(side);
            ui.allocate_ui_with_layout(
                Vec2::new(column, 0.0),
                Layout::top_down(Align::Center),
                |ui| {
                    ui.set_width(column);
                    self.start_column(ui);
                },
            );
        });
    }

    fn start_column(&mut self, ui: &mut Ui) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        {
            ui.add_space(space::XXL);
            ui.label(
                RichText::new(product_name())
                    .text_style(Type::Display.style())
                    .color(NAME.color(&palette)),
            );
            if let BuildState::Known(version) = self.build {
                ui.label(
                    RichText::new(tr!("Version {version}", version = version))
                        .text_style(Type::Small.style())
                        .color(VERSION.color(&palette)),
                );
            }
            ui.add_space(space::L);
            if self.platform == PlatformKind::Web {
                feedback::banner(ui, Status::Info, &page::accessibility_notice(), None);
                ui.add_space(space::L);
            }
            if feedback::empty_state(
                ui,
                Icon::Database,
                &tr!("No connections yet"),
                &tr!(
                    "Connect to a Firebase project or to the emulators on this machine to browse \
                     and edit its data."
                ),
                &tr!("Add connection"),
            ) {
                self.asked_to_add = true;
            }
            if self.asked_to_add {
                feedback::banner(
                    ui,
                    Status::Info,
                    &tr!("Adding a connection is not available in this preview yet."),
                    None,
                );
            }
        }
    }
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.platform)
            .field(&self.appearance)
            .finish_non_exhaustive()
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
