//! Tests of the application object that the desktop and browser hosts drive: it repaints only
//! on input, an engine event or an animation (ARC-043, ARC-062), takes the platform's
//! preferences (UX-125, UX-044), and shows the notice of UX-132 on the web only.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use egui::ViewportId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use firecraft_engine::{About, BuildInfo, Engine, Notify, Ports, commands};
use firecraft_ports::fakes::{FakeClock, FakeLogSink, FakeSpawner};
use firecraft_ports::{CapabilityReport, Logger, PlatformKind};
use firecraft_testkit::covers;
use firecraft_testkit::ui::Mount;
use firecraft_ui::app::{App, Host, System, page};
use firecraft_ui::appearance::{Look, LookOf as _, Motion, Pointer};

/// The version the test build reports through `app.info`.
const VERSION: &str = "9.8.7";

/// An app over an engine whose tasks run only when the test says so, and whose notify asks the
/// harness's context for a repaint, as the hosts' notify does.
struct Rig {
    spawner: FakeSpawner,
    context: Arc<OnceLock<egui::Context>>,
}

impl Rig {
    fn new() -> Self {
        Self {
            spawner: FakeSpawner::new(),
            context: Arc::new(OnceLock::new()),
        }
    }

    fn app(&self, platform: PlatformKind) -> App {
        let clock = FakeClock::default();
        let registry = commands::registry(About {
            build: BuildInfo {
                version: VERSION,
                commit: BuildInfo::UNKNOWN,
                date: BuildInfo::UNKNOWN,
            },
            platform,
            capabilities: CapabilityReport::new(),
        })
        .unwrap();
        let ports = Ports {
            spawner: Arc::new(self.spawner.clone()),
            clock: Arc::new(clock.clone()),
            logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock.clone())),
        };
        let context = Arc::clone(&self.context);
        let notify: Arc<dyn Notify> = Arc::new(move || {
            if let Some(ctx) = context.get() {
                ctx.request_repaint();
            }
        });
        App::new(Host {
            platform,
            capabilities: CapabilityReport::new(),
            engine: Engine::new(registry, ports, Some(notify)),
            spawner: Arc::new(self.spawner.clone()),
            files: None,
            opener: None,
            storage: None,
            clock: Arc::new(clock),
            time_format: Arc::new(firecraft_ports::UnknownTimeFormat),
        })
        // These tests are about the frame, not about first run.
        .past_first_run()
    }

    /// Mounts the app as a host does: one `frame` call per frame, with `system`.
    fn mount(&self, platform: PlatformKind, system: System) -> Harness<'static, (App, System)> {
        let harness = Mount::new(800.0).build((self.app(platform), system), |ui, (app, system)| {
            app.frame(ui, *system);
        });
        self.context.set(harness.ctx.clone()).unwrap();
        harness
    }
}

/// Counts every repaint request made on the harness's context from now on, egui's own included.
fn count_repaints<State>(harness: &Harness<'_, State>) -> Arc<AtomicUsize> {
    let counter = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&counter);
    harness.ctx.set_repaint_observer(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    counter
}

/// How long until the interface asks for its next frame; `Duration::MAX` when it waits for
/// input.
fn repaint_delay<State>(harness: &Harness<'_, State>) -> Duration {
    harness
        .output()
        .viewport_output
        .get(&ViewportId::ROOT)
        .unwrap()
        .repaint_delay
}

fn version_shown<State>(harness: &Harness<'_, State>) -> bool {
    harness
        .query_all_by_label_contains(VERSION)
        .next()
        .is_some()
}

#[test]
fn the_app_asks_for_no_frame_while_idle() {
    covers!("ARC-043", "ARC-062");
    let rig = Rig::new();
    let mut harness = rig.mount(PlatformKind::Desktop, System::default());
    let repaints = count_repaints(&harness);
    // A period with no input and no engine activity: frames forced by the test harness draw the
    // same screen, and the app asks for none of its own.
    for _ in 0..30 {
        harness.step();
    }
    assert_eq!(repaints.load(Ordering::SeqCst), 0, "repaints while idle");
    assert_eq!(repaint_delay(&harness), Duration::MAX);
}

#[test]
fn an_engine_event_repaints_and_is_shown() {
    covers!("ARC-043");
    let rig = Rig::new();
    let mut harness = rig.mount(PlatformKind::Desktop, System::default());
    let repaints = count_repaints(&harness);
    assert!(!version_shown(&harness), "the command has not run yet");
    assert!(!harness.ctx.has_requested_repaint());

    // The engine runs `app.info`; its events notify, and the notify asks for a frame.
    assert!(rig.spawner.run_until_stalled() > 0);
    assert!(
        repaints.load(Ordering::SeqCst) > 0,
        "no repaint for the event"
    );
    assert!(harness.ctx.has_requested_repaint());
    harness.run_ok();
    // About shows what `app.info` answered.
    harness.get_by_label("Menu").click();
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::MenuItem, "About FireCraft")
        .click();
    harness.run_ok();
    assert!(version_shown(&harness), "the event was not shown");

    // And idle again afterwards.
    repaints.store(0, Ordering::SeqCst);
    for _ in 0..10 {
        harness.step();
    }
    assert_eq!(
        repaints.load(Ordering::SeqCst),
        0,
        "repaints after the event"
    );
}

#[test]
fn the_web_start_screen_says_that_assistive_technology_cannot_read_it() {
    covers!(UI: "UX-132");
    let notice = page::accessibility_notice();
    let rig = Rig::new();
    let web = rig.mount(PlatformKind::Web, System::default());
    assert!(
        web.query_all_by_label(&notice).next().is_some(),
        "the web start screen lacks the notice"
    );
    assert!(web.query_all_by_label("No projects yet").next().is_some());

    let rig = Rig::new();
    let desktop = rig.mount(PlatformKind::Desktop, System::default());
    assert!(
        desktop.query_all_by_label(&notice).next().is_none(),
        "the desktop app has an accessibility tree and needs no such notice"
    );
}

#[test]
fn the_platforms_motion_and_pointer_preferences_reach_the_appearance() {
    covers!(UI: "UX-125", "UX-044");
    let rig = Rig::new();
    let mut harness = rig.mount(PlatformKind::Web, System::default());
    assert_eq!(Look::of(&harness.ctx).motion, Motion::Full);
    assert_eq!(Look::of(&harness.ctx).pointer, Pointer::Fine);

    harness.state_mut().1 = System {
        motion: Some(Motion::Reduced),
        pointer: Pointer::Coarse,
    };
    harness.run_ok();
    let look = Look::of(&harness.ctx);
    assert_eq!(look.motion, Motion::Reduced);
    assert_eq!(look.pointer, Pointer::Coarse);
    assert_eq!(harness.ctx.global_style().animation_time, 0.0);
}

#[test]
fn a_frame_before_start_prepares_the_context_instead_of_failing() {
    covers!("ARC-043");
    let rig = Rig::new();
    let app = rig.app(PlatformKind::Desktop);
    // A bare harness: nothing has installed the fonts or the appearance.
    let mut harness = Harness::new_ui_state(
        |ui, (app, system): &mut (App, System)| app.frame(ui, *system),
        (app, System::default()),
    );
    harness.run_ok();
    assert!(
        harness
            .query_all_by_label("No projects yet")
            .next()
            .is_some(),
        "the app does not draw after preparing the context"
    );
}
