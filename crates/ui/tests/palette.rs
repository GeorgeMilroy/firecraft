//! The command palette (UX-025): opened by one shortcut, it lists with fuzzy matching the
//! commands available here with their shortcuts, the open tabs, the connections and the
//! settings, recently used entries first, and works from the keyboard alone.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test reports a failed unwrap as its failure"
)]

mod common;

use common::home::{ACCOUNT, HomeRig, entry_label};
use common::{Rig, Shell, settle};
use egui::accesskit::{Live, Role};
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::connections::view::Tag;
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{press, press_with};
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::Destination;
use firecraft_ui::appearance::ThemeChoice;

const WIDE: f32 = 1280.0;
const NARROW: f32 = 360.0;
const HIGH: f32 = 900.0;
const SEARCH: &str = "Search commands, tabs, connections and settings";

/// Two connections of different environments.
fn two(home: &HomeRig) {
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.add_key("Beta", ACCOUNT, 5, Tag::Development);
}

/// The entries the palette lists, as assistive technology reads them, in order.
fn entries(harness: &Shell) -> Vec<String> {
    harness
        .query_all_by_role(Role::ListBoxOption)
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// The entry that is current, as assistive technology reads it.
fn current(harness: &Shell) -> Option<String> {
    harness
        .query_all_by_role(Role::ListBoxOption)
        .find(|node| node.accesskit_node().is_selected() == Some(true))
        .and_then(|node| node.accesskit_node().label())
}

/// The sentence that says how many entries match.
fn count(harness: &Shell) -> String {
    harness
        .root()
        .children_recursive()
        .find(|node| node.accesskit_node().live() == Live::Polite)
        .and_then(|node| {
            let node = node.accesskit_node();
            node.label().or_else(|| node.value())
        })
        .expect("the number of matches is a live region")
}

fn palette_open(harness: &Shell) -> bool {
    harness
        .query_all_by_role(Role::Dialog)
        .any(|node| node.accesskit_node().label().as_deref() == Some("Command palette"))
}

/// Opens the palette by its shortcut.
fn open_palette(harness: &mut Shell) {
    press_with(harness, Modifiers::COMMAND, Key::K);
    harness.run_ok();
}

/// Types `text` where the focus is, as a keyboard does.
fn type_text(harness: &mut Shell, text: &str) {
    harness.event(egui::Event::Text(text.to_owned()));
    harness.run_ok();
}

fn focused_label(harness: &Shell) -> Option<String> {
    harness
        .root()
        .children_recursive()
        .find(|node| node.is_focused())
        .and_then(|node| node.accesskit_node().label())
}

#[test]
fn one_shortcut_opens_it_with_the_focus_in_its_search_and_escape_gives_the_focus_back() {
    covers!(UI: "UX-025", "UX-121");
    let rig = Rig::new();
    let mut harness = rig.mount(WIDE);
    harness
        .get_by_role_and_label(Role::Button, "Settings")
        .focus();
    harness.run_ok();
    open_palette(&mut harness);
    assert!(palette_open(&harness));
    assert_eq!(focused_label(&harness).as_deref(), Some(SEARCH));
    press(&mut harness, Key::Escape);
    harness.run_ok();
    assert!(!palette_open(&harness));
    assert_eq!(focused_label(&harness).as_deref(), Some("Settings"));
}

#[test]
fn it_lists_commands_with_their_shortcuts_tabs_connections_and_settings() {
    covers!(UI: "UX-025");
    let home = HomeRig::new();
    two(&home);
    let mut harness = home.mount(WIDE, HIGH);
    // Alpha is open in a tab.
    let label = entry_label(&harness, "Alpha");
    harness.get_by_role_and_label(Role::Button, &label).click();
    settle(&home.rig, &mut harness);
    open_palette(&mut harness);
    let listed = entries(&harness);
    for expected in [
        "Open Settings, Command, Ctrl+Comma",
        "Show or hide the navigator, Command, Ctrl+B",
        "Go to Home, Command",
        "Add connection, Command",
        "Reset all settings, Command",
        "Close tab, Command, Ctrl+W",
        "Alpha, Open tab · Connection overview · Production",
        "Alpha, Connection · Production",
        "Beta, Connection · Development",
        "Theme, Setting",
        "Emulator Hub port, Setting",
    ] {
        assert!(
            listed.iter().any(|entry| entry == expected),
            "{expected} not in {listed:#?}"
        );
    }
    // The palette does not list itself.
    assert!(
        !listed
            .iter()
            .any(|entry| entry.starts_with("Command palette"))
    );
    assert_eq!(count(&harness), format!("{} matches", listed.len()));
}

#[test]
fn typing_filters_by_fuzzy_match_and_the_count_says_how_many_match() {
    covers!(UI: "UX-025");
    let home = HomeRig::new();
    two(&home);
    let mut harness = home.mount(WIDE, HIGH);
    open_palette(&mut harness);
    type_text(&mut harness, "beta");
    let listed = entries(&harness);
    assert_eq!(listed, ["Beta, Connection · Development"], "{listed:#?}");
    assert_eq!(count(&harness), "1 match");
    type_text(&mut harness, "zz");
    assert!(entries(&harness).is_empty());
    assert_eq!(count(&harness), "0 matches");
}

#[test]
fn from_the_keyboard_alone_the_arrows_choose_and_enter_runs() {
    covers!(UI: "UX-025", "UX-120");
    let home = HomeRig::new();
    two(&home);
    let mut harness = home.mount(WIDE, HIGH);
    open_palette(&mut harness);
    type_text(&mut harness, "connection");
    let listed = entries(&harness);
    assert_eq!(current(&harness).as_ref(), listed.first());
    press(&mut harness, Key::ArrowDown);
    assert_eq!(current(&harness).as_ref(), listed.get(1));
    press(&mut harness, Key::ArrowUp);
    press(&mut harness, Key::ArrowUp);
    assert_eq!(
        current(&harness).as_ref(),
        listed.first(),
        "it stops at the first"
    );
    // To Beta, wherever it is listed, and run it.
    let beta = listed
        .iter()
        .position(|entry| entry.starts_with("Beta"))
        .unwrap();
    for _ in 0..beta {
        press(&mut harness, Key::ArrowDown);
    }
    press(&mut harness, Key::Enter);
    settle(&home.rig, &mut harness);
    assert!(!palette_open(&harness));
    assert_eq!(harness.state().0.destination(), Destination::Overview);
    let active = harness.state().0.active_connection().map(str::to_owned);
    let beta_id = home
        .list()
        .into_iter()
        .find(|view| view.name == "Beta")
        .unwrap()
        .id;
    assert_eq!(active, Some(beta_id));
}

#[test]
fn what_was_used_comes_first_the_next_time() {
    covers!(UI: "UX-025");
    let rig = Rig::new();
    let mut harness = rig.mount(WIDE);
    open_palette(&mut harness);
    type_text(&mut harness, "about");
    press(&mut harness, Key::Enter);
    assert_eq!(harness.state().0.destination(), Destination::Settings);
    open_palette(&mut harness);
    let listed = entries(&harness);
    assert_eq!(
        listed.first().map(String::as_str),
        Some("About FireCraft, Command"),
        "{listed:#?}"
    );
}

#[test]
fn the_palette_in_both_themes_at_the_narrowest_and_a_wide_width() {
    covers!(UI: "UX-025", "UX-046", "QA-065");
    let mut failures = Vec::new();
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        for width in [NARROW, WIDE] {
            let home = HomeRig::new();
            two(&home);
            let mut harness = home.mount(width, HIGH);
            let mut preferences = harness.state().0.preferences();
            preferences.theme = theme;
            harness.state_mut().0.set_preferences(preferences);
            settle(&home.rig, &mut harness);
            open_palette(&mut harness);
            type_text(&mut harness, "set");
            harness.remove_cursor();
            harness.run_ok();
            let problems = firecraft_testkit::ui::tree::problems(&harness);
            assert!(problems.is_empty(), "{width}: {problems:#?}");
            let name = snapshot_name("shell-palette", &Mount::new(width).theme(theme));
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
