//! # firecraft (desktop app)
//!
//! The desktop program that ships: the `ui` crate's [`App`] in a native window. The adapters, the
//! engine and all that is not its window come from the `firecraft_host` library beside it, whose
//! documentation has the exit codes, `--self-test` and the store.
//!
//! Only this app, `firecraft-cli` and `firecraft-web` may depend on adapters, and only this app
//! and `firecraft-web` may depend on an interface library, `eframe` (ARC-010, ARC-011). It must
//! not depend on `platform-web` or on another app. It holds no interface text and draws nothing
//! itself: the window title and everything inside the window come from `firecraft-ui`.
//!
//! ## What it sets up
//!
//! - The window: a native title bar and native window controls (UX-007), a minimum size that
//!   keeps the narrowest layout width of UX-042, and rendering through `wgpu` (ADR-0001), which
//!   chooses Direct3D 12 or Vulkan on Windows and Metal on macOS.
//! - A window the app minimized itself comes back to life (UX-007): on macOS `eframe` holds a
//!   window minimized from the moment the app asks for it and never asks the window again
//!   (KC-359), and it runs no interface for a minimized window. [`follow_minimized`] withdraws
//!   that once the window has the keyboard focus again, or never lost it.
//! - The theme follows the system live (UX-060): `eframe` passes the window system's theme to
//!   egui with every frame.
//! - Reduced motion follows the system (UX-125): `platform-native` reads the setting when the
//!   window opens, on a thread of its own so that the interface thread does not wait for it
//!   (ARC-040), with motion reduced until the answer arrives. An answer that has not arrived
//!   five seconds after the window opened (a call into the system that hangs) counts as a failed
//!   reading, so Settings says so, and is still taken if it arrives later. The setting is read
//!   again, while frames are drawn,
//!   once at least two seconds have passed since the last reading, by the app's monotonic clock.
//!   The app does not repaint to read it again: a change made while the window is idle shows
//!   with the first frame drawn after it (when the pointer moves over the window or the window
//!   regains focus, say), and while frames are drawn within two seconds. Where the setting has
//!   never been read (Linux at this stage, or a failed call) the reading is unknown, and Settings
//!   says what following the system means then; a reading that fails after one succeeded keeps
//!   the last good one. The toolkit does not report the kind of pointer, so the app passes the
//!   default (fine).

// The app has no console on Windows, in debug builds as in release, so that what is tested is
// what users run; only the unit tests' own harness keeps one. The app prints nothing: its
// messages go to its log. (`not(test)` rather than `not(debug_assertions)` also keeps the unit
// tests below unrestricted for the trace, QA-030.)
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod wgpu_test;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use firecraft_engine::{Caller, Notify, commands};
use firecraft_host::closing::{Closing, FINISH_WAIT};
use firecraft_host::command_line::Mode;
use firecraft_host::motion::{FollowedMotion, ReadMotion, read_first_off_thread};
use firecraft_host::start::{self, APP_ID, Failure, Parts, Program};
use firecraft_model::{MonotonicTime, text};
use firecraft_platform_native::{FirstStart, PLATFORM, SystemClock, SystemMotion, capabilities};
use firecraft_ports::Clock;
use firecraft_ui::app::{self as ui_app, App, Host, System};

use crate::wgpu_test::SelfTest;

fn main() -> ExitCode {
    start::main(
        &Program {
            usage: text!("firecraft [--self-test]"),
            renderer: text!("wgpu"),
        },
        show,
    )
}

/// Shows the window until it is closed.
fn show(mut parts: Parts) -> Result<(), Failure> {
    let mode = parts.mode;
    let self_test = parts.decision.take().map(SelfTest::new);
    let mut system_motion = SystemMotion::new(parts.logger.clone());
    eframe::run_native(
        &ui_app::product_name(),
        native_options(mode),
        Box::new(move |cc| {
            let read: ReadMotion = Box::new(move || system_motion.reduced());
            let wake = cc.egui_ctx.clone();
            let reduced = read_first_off_thread(read, move || wake.request_repaint());
            let clock = Arc::clone(&parts.clock);
            let motion = FollowedMotion::new(reduced, clock.monotonic());
            let ctx = cc.egui_ctx.clone();
            let notify: Arc<dyn Notify> = Arc::new(move || ctx.request_repaint());
            let ctx = cc.egui_ctx.clone();
            let first = parts.when_started_again(Arc::new(move || ctx.request_repaint()));
            let (engine, closing) = parts.engine(notify)?;
            if mode == Mode::Window {
                // One discovery at start, on loopback only, when **Find emulators at start** is on
                // (CON-117); the command reads the setting, and Home reads what it found. The CLI
                // never runs it. The interface starts it, as the user asked in its settings.
                let _ = engine
                    .by(Caller::Interface)
                    .call::<commands::connections::DiscoverEmulators>(
                        commands::connections::DiscoverParams { at_start: true },
                    );
            }
            // The picker shows its filters under the interface's words for them.
            let labels: firecraft_platform_native::FilterLabels = Arc::new(ui_app::filter_label);
            let mut app = App::new(Host {
                platform: PLATFORM,
                capabilities: capabilities(),
                engine,
                spawner: Arc::new(parts.spawner),
                files: Some(Arc::new(firecraft_platform_native::NativeFilePicker::new(
                    labels,
                ))),
                // Addresses open in the system browser (CON-100, SEC-032).
                opener: Some(Arc::new(firecraft_platform_native::NativeOpener::new())),
                // The desktop keeps its data in its own folder: no browser to ask (SEC-077).
                storage: None,
                clock: clock.clone(),
                // The system's time zone and clock (ARC-072).
                time_format: Arc::new(firecraft_platform_native::SystemTimeFormat),
            });
            // What the diagnostics bundle says draws the window (ARC-082).
            if let Some(state) = &cc.wgpu_render_state {
                let backend = state.adapter.get_info().backend;
                app = app.with_renderer(format!("wgpu, {backend:?}"));
            }
            app.start(&cc.egui_ctx);
            Ok(Box::new(Desktop {
                app,
                self_test,
                clock,
                motion,
                minimized: Minimized::No,
                closing,
                first,
                comes_forward: false,
            }))
        }),
    )
    .map_err(|error| Failure {
        cause: start_error(&error),
        unavailable: is_unavailable(&error),
    })
}

/// FireCraft's icon (PRD-043) at 64 by 64 pixels, as the straight-alpha RGBA rows that
/// `cargo xtask icon --write` renders, so that the app needs no image decoder.
const WINDOW_ICON: &[u8] = include_bytes!("../assets/icon/firecraft-64.rgba");

/// The side of [`WINDOW_ICON`], in pixels.
const WINDOW_ICON_SIZE: u32 = 64;

/// The icon of the window and of its taskbar button. On macOS the Dock shows the app bundle's
/// icon, drawn at every size, and a window icon would replace it with this small one, so the
/// window gets none there; an empty icon also keeps the toolkit's own logo out.
fn window_icon() -> egui::IconData {
    if cfg!(target_os = "macos") {
        egui::IconData::default()
    } else {
        egui::IconData {
            rgba: WINDOW_ICON.to_vec(),
            width: WINDOW_ICON_SIZE,
            height: WINDOW_ICON_SIZE,
        }
    }
}

fn native_options(mode: Mode) -> eframe::NativeOptions {
    let viewport = egui::ViewportBuilder::default()
        .with_title(ui_app::product_name())
        .with_app_id(APP_ID)
        .with_inner_size(ui_app::DEFAULT_WINDOW_SIZE)
        .with_min_inner_size(ui_app::MIN_WINDOW_SIZE)
        // UX-007: the system's own title bar and window controls.
        .with_decorations(true)
        .with_icon(Arc::new(window_icon()))
        .with_visible(mode == Mode::Window);
    eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        centered: true,
        ..eframe::NativeOptions::default()
    }
}

/// Whether the window could not start because this machine offers no display or no graphics
/// adapter, rather than because of a fault in the app.
fn is_unavailable(error: &eframe::Error) -> bool {
    matches!(
        error,
        eframe::Error::Winit(_)
            | eframe::Error::WinitEventLoop(_)
            | eframe::Error::Wgpu(
                eframe::egui_wgpu::WgpuError::RequestAdapterError(_)
                    | eframe::egui_wgpu::WgpuError::NoSurfaceFormatsAvailable
                    | eframe::egui_wgpu::WgpuError::CreateSurfaceError(_)
            )
    )
}

/// The kind of a start error, as text written in the source (ARC-081).
fn start_error(error: &eframe::Error) -> firecraft_model::StaticText {
    match error {
        eframe::Error::AppCreation(_) => text!("app_creation"),
        eframe::Error::Winit(_) | eframe::Error::WinitEventLoop(_) => text!("window_system"),
        eframe::Error::Wgpu(_) => text!("graphics"),
    }
}

/// How long a window that the app told to minimize may keep the keyboard focus before the app
/// takes it that the system did not minimize the window.
const MINIMIZE_GRACE: Duration = Duration::from_secs(2);

/// Where a window stands that the app minimized itself (Command-M on macOS, UX-007).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Minimized {
    /// The toolkit does not hold the window to be minimized.
    No,
    /// Held to be minimized while it still has the keyboard focus, first seen so at `since`:
    /// on its way to the Dock, or a window that did not go.
    Leaving { since: MonotonicTime },
    /// Held to be minimized and without the keyboard focus: in the Dock, as far as the app can
    /// tell.
    Away,
}

/// One step of following a window the app minimized itself: the next state, and whether to tell
/// the toolkit now that the window is not minimized.
///
/// On macOS `eframe` 0.38.1 holds a window to be minimized from the moment the app sends
/// `ViewportCommand::Minimized(true)`, and reads the window's own state at run time on other
/// systems only (KC-359). While it holds that, it runs no egui pass and paints nothing: after
/// Command-M and a click on the Dock icon the window would show its last frame for good and
/// answer no key and no click. Only `App::logic` still runs, so this is called from there.
///
/// `held` is the toolkit's flag and `key` whether the window has the keyboard focus, which the
/// toolkit does read from the window each time. The app takes it that a minimized window never
/// has the focus, so a window that has it again after losing it is back on screen: the flag is
/// withdrawn at once. A
/// window that never loses it within [`MINIMIZE_GRACE`] did not minimize, and the flag is
/// withdrawn then. Withdrawing it tells the window to restore, which does nothing to a window
/// that is not minimized.
const fn follow_minimized(
    state: Minimized,
    held: bool,
    key: bool,
    now: MonotonicTime,
) -> (Minimized, bool) {
    if !held {
        return (Minimized::No, false);
    }
    if !key {
        return (Minimized::Away, false);
    }
    match state {
        Minimized::Away => (Minimized::No, true),
        Minimized::No => (Minimized::Leaving { since: now }, false),
        Minimized::Leaving { since } => {
            if now.saturating_duration_since(since).as_nanos() >= MINIMIZE_GRACE.as_nanos() {
                (Minimized::No, true)
            } else {
                (Minimized::Leaving { since }, false)
            }
        }
    }
}

/// The desktop host: hands each frame to the app, with the system's reduced-motion setting.
struct Desktop {
    app: App,
    self_test: Option<SelfTest>,
    clock: Arc<SystemClock>,
    motion: FollowedMotion<ReadMotion>,
    minimized: Minimized,
    closing: Closing,
    /// Where later starts of the app ask for this one's window (ARC-045).
    first: Option<Arc<FirstStart>>,
    /// The window was told to come to the front in the last frame.
    comes_forward: bool,
}

/// Has the window come to the front. Whether it has: the system is told as the frame ends, so that
/// the next one says so.
fn bring_forward(ctx: &egui::Context, told: &mut bool) -> bool {
    if std::mem::take(told) {
        return true;
    }
    *told = true;
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.request_repaint();
    false
}

impl Desktop {
    /// [`follow_minimized`] for the app's window, on macOS; elsewhere the toolkit reads the
    /// window's state itself, and a minimized window may still count as focused there.
    fn follow_minimized(&mut self, ctx: &egui::Context) {
        if !cfg!(target_os = "macos") {
            return;
        }
        let (held, key) = ctx.input(|input| {
            let window = input.viewport();
            (window.minimized == Some(true), window.focused == Some(true))
        });
        let now = self.clock.monotonic();
        let (next, withdraw) = follow_minimized(self.minimized, held, key, now);
        self.minimized = next;
        if withdraw {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.request_repaint();
        } else if let Minimized::Leaving { since } = next {
            // Nothing else wakes a window that did not leave: look again when the grace ends.
            let waited = now.saturating_duration_since(since);
            ctx.request_repaint_after(MINIMIZE_GRACE.saturating_sub(waited));
        }
    }
}

impl eframe::App for Desktop {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.follow_minimized(ctx);
        // A window that is asked to close may be gone with this frame.
        let closes = ctx.input(|input| input.viewport().close_requested());
        if let Some(first) = self.first.as_ref().filter(|_| !closes) {
            first.answer(|| bring_forward(ctx, &mut self.comes_forward));
        }
        if let Some(test) = &mut self.self_test {
            test.logic(ctx, frame);
        }
    }

    fn on_exit(&mut self) {
        // Whoever asks from now on waits for the end and takes this place.
        if let Some(first) = &self.first {
            first.leave();
        }
        self.closing.run(FINISH_WAIT);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The pointer kind is not reported on desktop; see the crate documentation.
        let motion = self.motion.at(self.clock.monotonic());
        self.app.frame(
            ui,
            System {
                motion,
                ..System::default()
            },
        );
        if let Some(test) = &mut self.self_test {
            test.paint(ui.ctx());
        }
    }
}

#[cfg(test)]
#[path = "../build/resources.rs"]
mod resources;

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: offsets into a resource file of a few hundred kilobytes"
)]
mod tests {
    use super::resources::{Product, read16, read32, resources};
    use super::{
        MINIMIZE_GRACE, Minimized, WINDOW_ICON, WINDOW_ICON_SIZE, bring_forward, follow_minimized,
    };
    use eframe::egui;
    use firecraft_model::MonotonicTime;
    use firecraft_testkit::covers;
    use std::cell::Cell;
    use std::time::Duration;

    fn at(millis: u64) -> MonotonicTime {
        MonotonicTime::from_nanos(0).saturating_add(Duration::from_millis(millis))
    }

    /// The whole of Command-M on a Mac, as the toolkit reports it: the flag is set at once, the
    /// window loses the keyboard focus on its way to the Dock, and has it again when the user
    /// brings it back, with the flag still set.
    #[test]
    fn a_window_the_app_minimized_is_taken_as_back_once_it_has_the_focus_again() {
        covers!("UX-007");
        let state = Cell::new(Minimized::No);
        let step = |held, key, millis| {
            let (next, withdraw) = follow_minimized(state.get(), held, key, at(millis));
            state.set(next);
            withdraw
        };
        // Not minimized: nothing to do, focused or not.
        assert!(!step(false, true, 0));
        assert!(!step(false, false, 16));
        // Command-M: still focused while it shrinks into the Dock, then gone.
        assert!(!step(true, true, 1_000));
        assert!(!step(true, true, 1_300));
        assert!(!step(true, false, 1_500));
        // In the Dock for as long as the user likes: the flag stays.
        assert!(!step(true, false, 600_000));
        // Back, with the keyboard focus: the flag is withdrawn at once, and only once.
        assert!(step(true, true, 600_016));
        assert_eq!(state.get(), Minimized::No);
        assert!(!step(false, true, 600_032));
        // The focus was lost before the first look after the key: the same.
        assert!(!step(true, false, 700_000));
        assert!(step(true, true, 700_500));
    }

    #[test]
    fn a_window_that_did_not_minimize_is_taken_as_shown_after_two_seconds() {
        covers!("UX-007");
        let grace = u64::try_from(MINIMIZE_GRACE.as_millis()).unwrap();
        assert_eq!(grace, 2_000);
        let state = Cell::new(Minimized::No);
        let step = |held, key, millis| {
            let (next, withdraw) = follow_minimized(state.get(), held, key, at(millis));
            state.set(next);
            withdraw
        };
        // Told to minimize, and it keeps the focus: it never left.
        assert!(!step(true, true, 5_000));
        assert_eq!(state.get(), Minimized::Leaving { since: at(5_000) });
        assert!(!step(true, true, 6_999));
        assert_eq!(state.get(), Minimized::Leaving { since: at(5_000) });
        assert!(step(true, true, 7_000));
        assert_eq!(state.get(), Minimized::No);
        // The toolkit took the word: nothing more.
        assert!(!step(false, true, 7_016));
        // A flag that goes away by itself while the window leaves is not withdrawn later.
        assert!(!step(true, true, 8_000));
        assert!(!step(false, true, 8_100));
        assert!(!step(true, true, 20_000));
        assert_eq!(state.get(), Minimized::Leaving { since: at(20_000) });
    }

    /// The window is not said to be shown in the frame that only asks the system for it.
    #[test]
    fn the_window_is_said_to_be_in_front_once_the_system_was_told() {
        covers!("ARC-045");
        let ctx = egui::Context::default();
        let mut told = false;
        let mut frame = || {
            let mut shown = false;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                shown = bring_forward(ui.ctx(), &mut told);
            });
            output.textures_delta.clear();
            let root = &output.viewport_output[&egui::ViewportId::ROOT];
            (shown, root.commands.contains(&egui::ViewportCommand::Focus))
        };
        assert_eq!(frame(), (false, true));
        assert_eq!(frame(), (true, false));
        assert_eq!(frame(), (false, true), "asked again later");
    }

    #[test]
    fn the_window_icon_is_a_square_of_rgba_pixels() {
        covers!("PRD-043");
        let side = WINDOW_ICON_SIZE as usize;
        assert_eq!(WINDOW_ICON.len(), side * side * 4);
        // The brand's icon is an opaque square: the platform applies any corner mask of its own.
        assert!(
            WINDOW_ICON
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[3] == 255)
        );
    }

    /// One resource read back: type, name, language and data.
    type Resource = (u16, u16, u16, Vec<u8>);

    fn read_resources(bytes: &[u8]) -> Vec<Resource> {
        let mut found = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let size = read32(bytes, at).unwrap() as usize;
            let header = read32(bytes, at + 4).unwrap() as usize;
            assert_eq!(header, 32);
            assert_eq!(read16(bytes, at + 8).unwrap(), 0xFFFF);
            assert_eq!(read16(bytes, at + 12).unwrap(), 0xFFFF);
            let kind = read16(bytes, at + 10).unwrap();
            let name = read16(bytes, at + 14).unwrap();
            let language = read16(bytes, at + 22).unwrap();
            found.push((
                kind,
                name,
                language,
                bytes[at + 32..at + 32 + size].to_vec(),
            ));
            at += 32 + size.next_multiple_of(4);
        }
        assert_eq!(at, bytes.len());
        found
    }

    /// The blocks of version information under `at`, depth first: key, type and value.
    fn read_blocks(bytes: &[u8], at: usize, out: &mut Vec<(String, u16, Vec<u8>)>) -> usize {
        let length = read16(bytes, at).unwrap() as usize;
        let value_length = read16(bytes, at + 2).unwrap() as usize;
        let kind = read16(bytes, at + 4).unwrap();
        let mut key = Vec::new();
        let mut cursor = at + 6;
        loop {
            let unit = read16(bytes, cursor).unwrap();
            cursor += 2;
            if unit == 0 {
                break;
            }
            key.push(unit);
        }
        let start = cursor.next_multiple_of(4);
        let value_bytes = if kind == 1 {
            value_length * 2
        } else {
            value_length
        };
        out.push((
            String::from_utf16(&key).unwrap(),
            kind,
            bytes[start..start + value_bytes].to_vec(),
        ));
        let mut child = (start + value_bytes).next_multiple_of(4);
        while child < at + length {
            child = read_blocks(bytes, child, out).next_multiple_of(4);
        }
        at + length
    }

    #[test]
    fn the_windows_resources_hold_the_icon_and_the_version_and_read_back() {
        covers!("PRD-043", "REL-010");
        let ico = include_bytes!("../assets/icon/firecraft.ico");
        let product = Product {
            name: "Example",
            file_name: "example.exe",
            copyright: "Example copyright",
        };
        let res = resources(ico, "1.2.3", &product).unwrap();
        let found = read_resources(&res);
        // The empty first entry, one entry per image, the group, the version.
        let count = read16(ico, 4).unwrap() as usize;
        assert_eq!(found.len(), count + 3);
        assert_eq!(found[0], (0, 0, 0, Vec::new()));
        let group = &found[count + 1];
        assert_eq!((group.0, group.1, group.2), (14, 1, 0x0409));
        assert_eq!(group.3[..6], ico[..6]);
        for index in 0..count {
            let entry = 6 + index * 16;
            let length = read32(ico, entry + 8).unwrap() as usize;
            let offset = read32(ico, entry + 12).unwrap() as usize;
            let (kind, name, language, data) = &found[index + 1];
            assert_eq!((*kind, *name, *language), (3, index as u16 + 1, 0x0409));
            assert_eq!(data.as_slice(), &ico[offset..offset + length]);
            let in_group = 6 + index * 14;
            assert_eq!(group.3[in_group..in_group + 12], ico[entry..entry + 12]);
            assert_eq!(read16(&group.3, in_group + 12).unwrap(), index as u16 + 1);
        }

        let version = &found[count + 2];
        assert_eq!((version.0, version.1, version.2), (16, 1, 0x0409));
        let mut blocks = Vec::new();
        assert_eq!(read_blocks(&version.3, 0, &mut blocks), version.3.len());
        let (key, kind, fixed) = &blocks[0];
        assert_eq!(
            (key.as_str(), *kind, fixed.len()),
            ("VS_VERSION_INFO", 0, 52)
        );
        let word = |at: usize| read32(fixed, at).unwrap();
        assert_eq!(word(0), 0xFEEF_04BD);
        assert_eq!((word(8), word(12)), (0x0001_0002, 0x0003_0000));
        assert_eq!((word(16), word(20)), (0x0001_0002, 0x0003_0000));
        assert_eq!(word(36), 1, "an application");
        let text = |value: &[u8]| {
            let units: Vec<u16> = value
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            String::from_utf16(units.strip_suffix(&[0]).unwrap()).unwrap()
        };
        let strings: Vec<(String, String)> = blocks
            .iter()
            .filter(|(key, kind, value)| *kind == 1 && !value.is_empty() && key != "Translation")
            .map(|(key, _, value)| (key.clone(), text(value)))
            .collect();
        let expected = [
            ("FileDescription", "Example"),
            ("FileVersion", "1.2.3"),
            ("InternalName", "Example"),
            ("LegalCopyright", "Example copyright"),
            ("OriginalFilename", "example.exe"),
            ("ProductName", "Example"),
            ("ProductVersion", "1.2.3"),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned()));
        assert_eq!(strings, expected);
        let keys: Vec<&str> = blocks.iter().map(|(key, _, _)| key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "VS_VERSION_INFO",
                "StringFileInfo",
                "040904B0",
                "FileDescription",
                "FileVersion",
                "InternalName",
                "LegalCopyright",
                "OriginalFilename",
                "ProductName",
                "ProductVersion",
                "VarFileInfo",
                "Translation",
            ]
        );
        let translation = blocks
            .iter()
            .find(|(key, _, _)| key == "Translation")
            .unwrap();
        assert_eq!(translation.2, [0x09, 0x04, 0xB0, 0x04]);

        assert!(resources(b"not an icon", "1.2.3", &product).is_err());
        assert!(resources(ico, "1.2", &product).is_err());
        assert!(resources(ico, "1.2.x", &product).is_err());
    }
}
