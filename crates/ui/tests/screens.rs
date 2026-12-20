//! Image snapshots of every screen and state of the application shell, in both themes at the
//! four widths of UX-046 and the default density (QA-065).
//!
//! Each image is taken as a user would see it after getting there with the pointer: no control
//! has the focus ring unless the keyboard put it there. A screen taller than the window is shown
//! in several images, each scrolled to one part, or in a taller window.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use common::{Rig, Shell, activate, activate_label, click};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::{Libraries, Region};
use firecraft_ui::appearance::ThemeChoice;
use firecraft_ui::tokens::SNAPSHOT_WIDTHS;

/// How tall the window of most snapshots is, in points: a small laptop screen.
const HEIGHT: f32 = 640.0;
/// How tall the window is for a part of Settings taller than [`HEIGHT`] at the narrowest width:
/// the four settings of Appearance, and the four sections without settings.
const TALL: f32 = 1400.0;

/// The list of Rust libraries the snapshots show: a fixed one, so that an image changes when the
/// interface changes and not when a dependency does. That the list embedded in the build is read
/// is proven in the Settings and About tests.
const LIBRARIES: &str = "\
    accesskit\t0.24.1\tMIT OR Apache-2.0\n\
    bitflags\t2.11.1\tMIT OR Apache-2.0\n\
    egui\t0.38.1\tMIT OR Apache-2.0\n\
    epaint_default_fonts\t0.38.1\t(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0\n\
    icu_plurals\t2.2.0\tUnicode-3.0\n\
    miniz_oxide\t0.9.1\tMIT OR Zlib OR Apache-2.0\n\
    serde\t1.0.230\tMIT OR Apache-2.0\n\
    unicode-ident\t1.0.24\t(MIT OR Apache-2.0) AND Unicode-3.0\n\
    wgpu\t30.0.2\tMIT OR Apache-2.0\n\
    zerocopy\t0.8.48\tBSD-2-Clause OR Apache-2.0 OR MIT\n\
    ";

fn open_about(harness: &mut Shell) {
    click(harness, "Menu");
    activate(harness, Role::MenuItem, "About FireCraft");
}

/// Scrolls the workspace until the node labelled `label` is in view, as assistive technology
/// or the scroll wheel would.
fn scroll_to(harness: &mut Shell, label: &str) {
    harness.get_by_label(label).scroll_to_me();
    harness.run_ok();
}

/// Scrolls the workspace until the section titled `title` is in view.
fn scroll_to_section(harness: &mut Shell, title: &str) {
    harness
        .get_by_role_and_label(Role::Group, title)
        .scroll_to_me();
    harness.run_ok();
}

/// Shows the side region `region` if it is not shown: a page in Compact, a drawer in Medium, a
/// side region from Expanded up.
fn show_side(harness: &mut Shell, region: Region, button: &str) {
    if harness.state().0.region_rect(region).is_none() {
        click(harness, button);
    }
}

/// A screen or state: its name, how tall the window is, whether the engine has answered, and
/// how to reach it from a freshly mounted app.
struct Subject {
    name: &'static str,
    height: f32,
    engine_ran: bool,
    setup: fn(&mut Shell),
}

const fn subject(name: &'static str, setup: fn(&mut Shell)) -> Subject {
    Subject {
        name,
        height: HEIGHT,
        engine_ran: true,
        setup,
    }
}

const SUBJECTS: [Subject; 12] = [
    subject("shell-start", |_| {}),
    subject("shell-settings", |harness| click(harness, "Settings")),
    // Every row of Appearance, Motion and the interface scale among them.
    Subject {
        height: TALL,
        ..subject("shell-settings-appearance", |harness| {
            click(harness, "Settings");
        })
    },
    // The sections without settings yet: Behavior, Safety, Privacy and Data.
    Subject {
        height: TALL,
        ..subject("shell-settings-sections", |harness| {
            click(harness, "Settings");
            scroll_to_section(harness, "Data");
        })
    },
    // The search with no match: the empty state and its action.
    subject("shell-settings-no-match", |harness| {
        click(harness, "Settings");
        let field = harness.get_by_role_and_label(Role::TextInput, "Search settings");
        field.focus();
        field.type_text("qqqq");
        harness.run_ok();
    }),
    subject("shell-about", open_about),
    // The list of Rust libraries, open.
    subject("shell-about-libraries", |harness| {
        open_about(harness);
        activate_label(harness, "Show the libraries");
        scroll_to(harness, "Show the libraries");
    }),
    // What this platform cannot do, at the end of About.
    subject("shell-about-platform", |harness| {
        open_about(harness);
        scroll_to(harness, "This platform");
        scroll_to(harness, "What this platform cannot do");
    }),
    // The engine has not answered `app.info` yet.
    Subject {
        engine_ran: false,
        ..subject("shell-about-loading", open_about)
    },
    // The navigator: a page in Compact, a drawer in Medium, a side region above.
    subject("shell-navigator", |harness| {
        show_side(harness, Region::Navigator, "Show navigator");
    }),
    // The inspector, the same way.
    subject("shell-inspector", |harness| {
        show_side(harness, Region::Inspector, "Show inspector");
    }),
    // The error state of a view, and the partial state of About: `app.info` failed. Set up by
    // the test below, with an engine that lacks the command.
    subject("shell-about-failed", open_about),
];

#[test]
fn every_screen_and_state_in_both_themes_at_every_width() {
    covers!(UI: "UX-046", "QA-065", "UX-001", "UX-160", "UX-164", "UX-166");
    let mut failures = Vec::new();
    let mut taken = 0_usize;
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        for width in SNAPSHOT_WIDTHS {
            for subject in &SUBJECTS {
                let mut rig = Rig::new().theme(theme);
                rig.with_commands = subject.name != "shell-about-failed";
                rig.libraries = Some(Libraries::parse(LIBRARIES));
                let mut harness = if subject.engine_ran {
                    rig.mount_at(width, subject.height)
                } else {
                    rig.mount_sized(width, subject.height)
                };
                (subject.setup)(&mut harness);
                harness.remove_cursor();
                harness.run_ok();
                // Only the search field keeps the focus, where typing put it.
                let focused = firecraft_testkit::ui::keyboard::focused(&harness);
                let typing = subject.name == "shell-settings-no-match";
                assert_eq!(
                    focused.is_some(),
                    typing,
                    "{}: the focus is not where the user left it",
                    subject.name
                );
                failures.extend(take(&harness, subject.name, theme, width));
                taken += 1;
            }
        }
    }
    assert_eq!(taken, SUBJECTS.len() * 8);
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}

#[test]
fn settings_where_the_systems_motion_setting_could_not_be_read() {
    covers!(UI: "UX-125", "UX-164", "QA-065");
    // The sentence beside the Motion setting, in one theme, at the narrowest width and at one
    // wider.
    let mut failures = Vec::new();
    for width in [360.0, 1280.0] {
        let mut rig = Rig::new().theme(ThemeChoice::Dark);
        rig.system.motion = None;
        let mut harness = rig.mount_at(width, TALL);
        click(&mut harness, "Settings");
        harness.remove_cursor();
        harness.run_ok();
        failures.extend(take(
            &harness,
            "shell-settings-motion-unknown",
            ThemeChoice::Dark,
            width,
        ));
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}

#[test]
fn the_smallest_window() {
    covers!(UI: "UX-042", "QA-065");
    // 360 by 320 points at 100%: the start screen, and the navigator as a page.
    let minimum = firecraft_ui::app::min_window_size(1.0);
    let mut failures = Vec::new();
    for (subject, setup) in [
        ("shell-smallest-start", (|_| {}) as fn(&mut Shell)),
        ("shell-smallest-navigator", |harness| {
            click(harness, "Show navigator");
        }),
    ] {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let mut harness = Rig::new().theme(theme).mount_at(minimum.x, minimum.y);
            setup(&mut harness);
            harness.remove_cursor();
            harness.run_ok();
            failures.extend(take(&harness, subject, theme, minimum.x));
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}

fn take(harness: &Shell, subject: &str, theme: ThemeChoice, width: f32) -> Option<String> {
    let name = snapshot_name(subject, &Mount::new(width).theme(theme));
    snapshot(harness, &name)
        .err()
        .map(|error| format!("{name}: {error}"))
}
