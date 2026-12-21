//! The workspace tabs (UX-004): each open connection's overview is a tab that shows its
//! connection and that connection's environment tag, by a stripe, an icon and a tooltip, and
//! tabs of different connections sit side by side.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test reports a failed unwrap as its failure"
)]

mod common;

use common::home::{ACCOUNT, HomeRig, entry_label};
use common::{Shell, click, settle};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::connections::view::Tag;
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::Destination;
use firecraft_ui::appearance::ThemeChoice;

const WIDE: f32 = 1280.0;
const NARROW: f32 = 360.0;
const HIGH: f32 = 900.0;

/// Alpha in production and Beta in development, both opened from Home: two tabs.
fn two_open(home: &HomeRig, width: f32) -> (Shell, String, String) {
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let beta = home.add_key("Beta", ACCOUNT, 5, Tag::Development);
    let mut harness = home.mount(width, HIGH);
    for name in ["Alpha", "Beta"] {
        click(&mut harness, "Home");
        let label = entry_label(&harness, name);
        harness.get_by_role_and_label(Role::Button, &label).click();
        settle(&home.rig, &mut harness);
    }
    (harness, alpha, beta)
}

/// The workspace tabs: their names, whether each is selected, and their descriptions.
fn tabs(harness: &Shell) -> Vec<(String, bool, Option<String>)> {
    harness
        .query_all_by_role(Role::Tab)
        .map(|node| {
            let node = node.accesskit_node();
            (
                node.label().unwrap_or_default(),
                node.is_selected() == Some(true),
                node.description(),
            )
        })
        .collect()
}

#[test]
fn each_tab_shows_its_connection_and_its_environment_and_tabs_of_two_connections_sit_side_by_side()
{
    covers!(UI: "UX-004");
    let home = HomeRig::new();
    let (mut harness, alpha, beta) = two_open(&home, WIDE);
    assert!(
        harness.query_all_by_role(Role::TabList).any(|node| node
            .accesskit_node()
            .label()
            .as_deref()
            == Some("Open tabs"))
    );
    assert_eq!(
        tabs(&harness),
        [
            (
                String::from("Alpha"),
                false,
                Some(String::from("Alpha, Production, Connection overview"))
            ),
            (
                String::from("Beta"),
                true,
                Some(String::from("Beta, Development, Connection overview"))
            ),
        ]
    );
    // Side by side, on one row: the second begins right of the first.
    let rects: Vec<egui::Rect> = harness
        .query_all_by_role(Role::Tab)
        .map(|node| node.rect())
        .collect();
    assert!(rects[1].left() >= rects[0].right(), "{rects:?}");
    assert!((rects[1].center().y - rects[0].center().y).abs() < 1.0);
    // Each can be closed, by a button named after it.
    for name in ["Close Alpha", "Close Beta"] {
        assert!(
            harness
                .query_by_role_and_label(Role::Button, name)
                .is_some()
        );
    }
    // The tooltip says the environment, on hover as on focus.
    let before = harness.query_all_by_label("Production").count();
    harness.get_by_role_and_label(Role::Tab, "Alpha").hover();
    harness.run_ok();
    harness.run_ok();
    assert!(harness.query_all_by_label("Production").count() > before);
    // Choosing a tab shows its connection.
    harness.get_by_role_and_label(Role::Tab, "Alpha").click();
    settle(&home.rig, &mut harness);
    assert_eq!(harness.state().0.active_connection(), Some(alpha.as_str()));
    assert_eq!(harness.state().0.destination(), Destination::Overview);
    assert!(tabs(&harness)[0].1, "Alpha's tab is the selected one");
    // Closing the shown tab shows the one beside it.
    click(&mut harness, "Close Alpha");
    settle(&home.rig, &mut harness);
    assert_eq!(harness.state().0.active_connection(), Some(beta.as_str()));
    assert_eq!(tabs(&harness).len(), 1);
    // Closing the last tab goes back to Home.
    click(&mut harness, "Close Beta");
    settle(&home.rig, &mut harness);
    assert_eq!(harness.state().0.active_connection(), None);
    assert_eq!(harness.state().0.destination(), Destination::Start);
    assert!(tabs(&harness).is_empty());
}

#[test]
fn opening_a_connection_again_shows_its_tab_and_opens_no_second_one() {
    covers!(UI: "UX-004");
    let home = HomeRig::new();
    let (mut harness, alpha, _) = two_open(&home, WIDE);
    click(&mut harness, "Home");
    let label = entry_label(&harness, "Alpha");
    harness.get_by_role_and_label(Role::Button, &label).click();
    settle(&home.rig, &mut harness);
    assert_eq!(tabs(&harness).len(), 2);
    assert_eq!(harness.state().0.active_connection(), Some(alpha.as_str()));
}

#[test]
fn two_tabs_in_both_themes_at_the_narrowest_and_a_wide_width() {
    covers!(UI: "UX-004", "UX-046", "QA-065");
    let mut failures = Vec::new();
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        for width in [NARROW, WIDE] {
            let home = HomeRig::new();
            let (mut harness, _, _) = two_open(&home, width);
            let mut preferences = harness.state().0.preferences();
            preferences.theme = theme;
            harness.state_mut().0.set_preferences(preferences);
            settle(&home.rig, &mut harness);
            harness.remove_cursor();
            harness.run_ok();
            let problems = firecraft_testkit::ui::tree::problems(&harness);
            assert!(problems.is_empty(), "{width}: {problems:#?}");
            let name = snapshot_name("shell-tabs", &Mount::new(width).theme(theme));
            if let Err(error) = snapshot(&harness, &name) {
                failures.push(format!("{name}: {error}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}
