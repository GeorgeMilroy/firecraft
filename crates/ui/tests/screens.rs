//! Image snapshots of every screen and state of the application shell, in both themes at the
//! four widths of UX-046 and the default density (QA-065).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use common::{Rig, Shell, activate, click};
use egui::accesskit::Role;
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::appearance::ThemeChoice;
use firecraft_ui::tokens::SNAPSHOT_WIDTHS;

/// How tall the window of every snapshot is, in points: a small laptop screen.
const HEIGHT: f32 = 640.0;

fn open_about(harness: &mut Shell) {
    click(harness, "Menu");
    activate(harness, Role::MenuItem, "About FireCraft");
}

/// The screens and states, each set up from a freshly mounted app.
/// A screen or state's name and how to reach it.
type Subject = (&'static str, fn(&mut Shell));

const SUBJECTS: [Subject; 4] = [
    ("shell-start", |_| {}),
    ("shell-settings", |harness| click(harness, "Settings")),
    ("shell-about", open_about),
    // The inspector open: a page in Compact, a drawer in Medium, a side region above.
    ("shell-inspector", |harness| {
        if harness
            .state()
            .0
            .region_rect(firecraft_ui::app::Region::Inspector)
            .is_none()
        {
            click(harness, "Show inspector");
        }
    }),
];

#[test]
fn every_screen_and_state_in_both_themes_at_every_width() {
    covers!(UI: "UX-046", "QA-065", "UX-001", "UX-160", "UX-164", "UX-166");
    let mut failures = Vec::new();
    let mut taken = 0_usize;
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        for width in SNAPSHOT_WIDTHS {
            for (subject, setup) in SUBJECTS {
                let mut harness = Rig::new().theme(theme).mount_at(width, HEIGHT);
                setup(&mut harness);
                harness.remove_cursor();
                harness.run_ok();
                failures.extend(take(&harness, subject, theme, width));
                taken += 1;
            }
            // The error state of a view, and the partial state of About: `app.info` failed.
            let mut rig = Rig::new().theme(theme);
            rig.with_commands = false;
            let mut harness = rig.mount_at(width, HEIGHT);
            open_about(&mut harness);
            harness.remove_cursor();
            harness.run_ok();
            failures.extend(take(&harness, "shell-about-failed", theme, width));
            taken += 1;
        }
    }
    assert_eq!(taken, 40);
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
