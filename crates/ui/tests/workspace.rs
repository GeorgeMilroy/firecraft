//! The workspace (spec 006, sections 3 and 4): tabs of several types in up to four panes, the
//! rules of where a tab opens, its context menu and shortcuts, its history, the "Not loaded"
//! state and the one confirmation of unsaved edits. Driven through the real shell, with the
//! overviews of three connections and a tab type of the tests' own (`common::workspace`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test reports a failed unwrap as its failure"
)]

mod common;

use std::rc::Rc;

use common::home::{ACCOUNT, HomeRig, entry_label};
use common::workspace::{NoteType, Shared, note};
use common::{Shell, click, resize, settle};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::connections::view::Tag;
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{press, press_with};
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::Destination;
use firecraft_ui::app::workspace::model::{Place, Visit};
use firecraft_ui::appearance::ThemeChoice;

const WIDE: f32 = 1280.0;
const MEDIUM: f32 = 800.0;
const NARROW: f32 = 360.0;
const HIGH: f32 = 900.0;

/// The connections the tests open, and the log of the notes.
struct World {
    home: HomeRig,
    log: Shared,
    alpha: String,
    beta: String,
    gamma: String,
}

/// Three connections, in production, development and staging, and the app with the note type.
fn world(width: f32) -> (World, Shell) {
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let beta = home.add_key("Beta", ACCOUNT, 5, Tag::Development);
    let gamma = home.add_key("Gamma", ACCOUNT, 7, Tag::Staging);
    let log = Shared::default();
    let kept = Rc::clone(&log);
    let harness = home.mount_built(width, HIGH, move |app| {
        app.with_tab_type(Rc::new(NoteType(kept)))
    });
    let world = World {
        home,
        log,
        alpha,
        beta,
        gamma,
    };
    (world, harness)
}

/// Opens `visit` as a link in a tab does: in place, or with `new_tab` in a new tab.
fn open(world: &World, harness: &mut Shell, visit: Visit, new_tab: bool) {
    harness.state_mut().0.open_resource(visit, new_tab);
    settle(&world.home.rig, harness);
}

/// Opens the overview of the connection `name` from Home.
fn open_overview(world: &World, harness: &mut Shell, name: &str) {
    click(harness, "Home");
    let label = entry_label(harness, name);
    harness.get_by_role_and_label(Role::Button, &label).click();
    settle(&world.home.rig, harness);
}

/// The open notes `a`, `b`, `c`… of Alpha, each in a new tab.
fn notes(world: &World, harness: &mut Shell, paths: &[&str]) {
    for path in paths {
        open(world, harness, note(&world.alpha, path), true);
    }
}

/// The tabs: their names, in order, and whether each is selected.
fn tabs(harness: &Shell) -> Vec<(String, bool)> {
    harness
        .query_all_by_role(Role::Tab)
        .map(|node| {
            let node = node.accesskit_node();
            (
                node.label().unwrap_or_default(),
                node.is_selected() == Some(true),
            )
        })
        .collect()
}

fn names(harness: &Shell) -> Vec<String> {
    tabs(harness).into_iter().map(|(name, _)| name).collect()
}

fn selected(harness: &Shell) -> Vec<String> {
    tabs(harness)
        .into_iter()
        .filter(|(_, selected)| *selected)
        .map(|(name, _)| name)
        .collect()
}

fn description(harness: &Shell, tab: &str) -> String {
    harness
        .get_by_role_and_label(Role::Tab, tab)
        .accesskit_node()
        .description()
        .unwrap_or_default()
}

fn menu_items(harness: &Shell) -> Vec<String> {
    harness
        .query_all_by_role(Role::MenuItem)
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// Whether the button `label` is disabled: a disabled control and the stand-in that says why
/// are both named after it.
fn button_disabled(harness: &Shell, label: &str) -> bool {
    harness
        .query_all_by_role_and_label(Role::Button, label)
        .all(|node| node.accesskit_node().is_disabled())
}

fn item_disabled(harness: &Shell, label: &str) -> bool {
    harness
        .query_all_by_role_and_label(Role::MenuItem, label)
        .all(|node| node.accesskit_node().is_disabled())
}

/// Opens the context menu of the tab `tab` from the keyboard: the tab focused, Shift+F10.
fn tab_menu(harness: &mut Shell, tab: &str) {
    harness.get_by_role_and_label(Role::Tab, tab).focus();
    harness.run_ok();
    press_with(harness, Modifiers::SHIFT, Key::F10);
    harness.run_ok();
}

/// Chooses `item` in the open menu, from the keyboard.
fn choose(world: &World, harness: &mut Shell, item: &str) {
    harness.get_by_role_and_label(Role::MenuItem, item).focus();
    harness.run_ok();
    press(harness, Key::Enter);
    settle(&world.home.rig, harness);
}

fn panes(harness: &Shell) -> Vec<String> {
    harness
        .query_all_by_role(Role::Group)
        .filter_map(|node| node.accesskit_node().label())
        .filter(|label| label.starts_with("Pane "))
        .collect()
}

fn dialog(harness: &Shell) -> Option<String> {
    harness
        .query_all_by_role(Role::Dialog)
        .find_map(|node| node.accesskit_node().label())
}

fn mod_alt(harness: &mut Shell, shift: bool, key: Key) {
    let mut modifiers = Modifiers::COMMAND | Modifiers::ALT;
    if shift {
        modifiers |= Modifiers::SHIFT;
    }
    press_with(harness, modifiers, key);
    harness.run_ok();
}

// ----- opening ---------------------------------------------------------------------------------

#[test]
fn a_resource_replaces_the_focused_tab_of_its_connection_and_never_an_overview() {
    covers!(UI: "UX-020");
    let (world, mut harness) = world(WIDE);
    open_overview(&world, &mut harness, "Alpha");
    // From the overview, a note opens beside it: an overview is never replaced.
    open(&world, &mut harness, note(&world.alpha, "a"), false);
    assert_eq!(names(&harness), ["Alpha", "a"]);
    // Another resource of the same connection replaces the focused tab's.
    open(&world, &mut harness, note(&world.alpha, "b"), false);
    assert_eq!(names(&harness), ["Alpha", "b"]);
    assert!(!button_disabled(&harness, "Back"));
    // Another connection's opens in a new tab, and so does asking for one.
    open(&world, &mut harness, note(&world.beta, "c"), false);
    open(&world, &mut harness, note(&world.beta, "d"), true);
    assert_eq!(names(&harness), ["Alpha", "b", "c", "d"]);
    assert_eq!(selected(&harness), ["d"]);
}

#[test]
fn a_resource_open_in_the_focused_pane_focuses_its_tab() {
    covers!(UI: "UX-305");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b", "c"]);
    open(&world, &mut harness, note(&world.alpha, "a"), false);
    assert_eq!(names(&harness), ["a", "b", "c"]);
    assert_eq!(selected(&harness), ["a"]);
    // Opening a connection's overview again shows its tab.
    open_overview(&world, &mut harness, "Beta");
    open_overview(&world, &mut harness, "Beta");
    assert_eq!(names(&harness), ["a", "Beta", "b", "c"]);
}

// ----- the tab bar -----------------------------------------------------------------------------

#[test]
fn each_tab_says_its_type_connection_tag_pin_and_unsaved_changes() {
    covers!(UI: "UX-306", "UX-004");
    let (world, mut harness) = world(WIDE);
    open_overview(&world, &mut harness, "Alpha");
    open(&world, &mut harness, note(&world.beta, "a"), true);
    assert_eq!(
        description(&harness, "Alpha"),
        "Alpha, Production, Connection overview"
    );
    assert_eq!(description(&harness, "a"), "Beta, Development, Note");
    world.log.borrow_mut().unsaved.insert(String::from("a"));
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Pin");
    assert_eq!(
        description(&harness, "a"),
        "Beta, Development, Note, pinned, unsaved changes"
    );
    assert!(harness.query_by_role(Role::TabList).is_some());
    let problems = firecraft_testkit::ui::tree::problems(&harness);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_context_menu_offers_every_action_on_a_tab() {
    covers!(UI: "UX-021", "UX-028");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b", "c"]);
    tab_menu(&mut harness, "b");
    let items = menu_items(&harness);
    for item in [
        "Close",
        "Close others",
        "Close to the right",
        "Move left",
        "Move right",
        "Move to the next pane",
        "Pin",
        "Duplicate",
        "Rename…",
        "Change connection…",
        "Split right",
        "Split below",
        "Focus next pane",
        "Focus previous pane",
        "Reopen closed tab",
        "Mark note",
    ] {
        assert!(items.contains(&item.to_owned()), "{item} in {items:?}");
    }
    assert!(item_disabled(&harness, "Move to the next pane"));
    assert!(item_disabled(&harness, "Reopen closed tab"));
    // The type's own action reaches its content.
    choose(&world, &mut harness, "Mark note");
    assert_eq!(world.log.borrow().actions, ["b"]);
}

#[test]
fn tabs_close_move_pin_and_duplicate_from_the_context_menu() {
    covers!(UI: "UX-021");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b", "c", "d"]);
    tab_menu(&mut harness, "c");
    choose(&world, &mut harness, "Pin");
    assert_eq!(names(&harness), ["c", "a", "b", "d"]);
    // A pinned tab has no close button.
    assert!(
        harness
            .query_by_role_and_label(Role::Button, "Close c")
            .is_none()
    );
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Move right");
    assert_eq!(names(&harness), ["c", "b", "a", "d"]);
    tab_menu(&mut harness, "b");
    choose(&world, &mut harness, "Duplicate");
    assert_eq!(names(&harness), ["c", "b", "b", "a", "d"]);
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Close to the right");
    assert_eq!(names(&harness), ["c", "b", "b", "a"]);
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Close others");
    // Close others leaves pinned tabs.
    assert_eq!(names(&harness), ["c", "a"]);
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Close");
    assert_eq!(names(&harness), ["c"]);
}

#[test]
fn a_dragged_tab_goes_where_it_is_dropped() {
    covers!(UI: "UX-021");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b", "c"]);
    let from = harness
        .get_by_role_and_label(Role::Tab, "a")
        .rect()
        .center();
    let last = harness.get_by_role_and_label(Role::Tab, "c").rect();
    let to = egui::pos2(last.right() - 2.0, last.center().y);
    harness.hover_at(from);
    harness.run_ok();
    harness.drag_at(from);
    harness.run_ok();
    harness.hover_at(from.lerp(to, 0.5));
    harness.run_ok();
    harness.hover_at(to);
    harness.run_ok();
    harness.drop_at(to);
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["b", "c", "a"]);
}

#[test]
fn tabs_that_do_not_fit_scroll_and_all_tabs_lists_them() {
    covers!(UI: "UX-021");
    let (world, mut harness) = world(NARROW);
    let paths = ["one", "two", "three", "four", "five", "six", "seven"];
    notes(&world, &mut harness, &paths);
    settle(&world.home.rig, &mut harness);
    click(&mut harness, "All tabs");
    let items = menu_items(&harness);
    for path in paths {
        assert!(
            items
                .iter()
                .any(|item| item.starts_with(&format!("{path} · Alpha"))),
            "{path} in {items:?}"
        );
    }
    let first = items
        .iter()
        .find(|item| item.starts_with("one ·"))
        .unwrap()
        .clone();
    choose(&world, &mut harness, &first);
    assert_eq!(selected(&harness), ["one"]);
}

// ----- panes -----------------------------------------------------------------------------------

#[test]
fn panes_split_by_shortcut_and_menu_up_to_four() {
    covers!(UI: "UX-022");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    assert!(panes(&harness).is_empty(), "one pane is not a group");
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    assert_eq!(panes(&harness), ["Pane 1", "Pane 2"]);
    let tablists: Vec<String> = harness
        .query_all_by_role(Role::TabList)
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    assert_eq!(tablists, ["Open tabs of pane 1", "Open tabs of pane 2"]);
    // The splitter between them is named after them.
    assert!(
        harness
            .query_by_role_and_label(Role::Splitter, "Between pane 1 and pane 2")
            .is_some()
    );
    tab_menu_last(&mut harness, "a");
    choose(&world, &mut harness, "Split below");
    tab_menu_last(&mut harness, "a");
    choose(&world, &mut harness, "Split right");
    assert_eq!(panes(&harness).len(), 4);
    tab_menu_last(&mut harness, "a");
    assert!(item_disabled(&harness, "Split right"));
    assert!(shows_text(
        &harness,
        "The window holds four panes, the most it can"
    ));
}

/// Opens the context menu of the last tab named `tab`.
fn tab_menu_last(harness: &mut Shell, tab: &str) {
    harness
        .query_all_by_role_and_label(Role::Tab, tab)
        .last()
        .unwrap()
        .focus();
    harness.run_ok();
    press_with(harness, Modifiers::SHIFT, Key::F10);
    harness.run_ok();
}

/// Whether any node says `text`, in its name or its description.
fn shows_text(harness: &Shell, text: &str) -> bool {
    harness.root().children_recursive().any(|node| {
        let node = node.accesskit_node();
        node.label().is_some_and(|label| label.contains(text))
            || node
                .description()
                .is_some_and(|description| description.contains(text))
            || node.value().is_some_and(|value| value.contains(text))
    })
}

#[test]
fn the_splitter_moves_by_eight_points_and_panes_keep_their_minimum() {
    covers!(UI: "UX-022");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    // The second pane begins where its first tab does.
    let width = |harness: &Shell| {
        harness
            .query_all_by_role_and_label(Role::Tab, "a")
            .last()
            .unwrap()
            .rect()
            .left()
    };
    let before = width(&harness);
    harness
        .get_by_role_and_label(Role::Splitter, "Between pane 1 and pane 2")
        .focus();
    harness.run_ok();
    press(&mut harness, Key::ArrowRight);
    settle(&world.home.rig, &mut harness);
    assert!(
        (width(&harness) - before - 8.0).abs() < 1.0,
        "{before} {}",
        width(&harness)
    );
    // The arrow keys leave the focus on the splitter.
    assert!(
        harness
            .get_by_role_and_label(Role::Splitter, "Between pane 1 and pane 2")
            .is_focused()
    );
    press_with(&mut harness, Modifiers::SHIFT, Key::ArrowRight);
    settle(&world.home.rig, &mut harness);
    assert!(
        (width(&harness) - before - 72.0).abs() < 1.0,
        "{before} {}",
        width(&harness)
    );
    press(&mut harness, Key::End);
    settle(&world.home.rig, &mut harness);
    // The second pane keeps its minimum width.
    let left = width(&harness);
    assert!(left <= 1280.0 - 240.0 + 16.0, "{left}");
    assert!(left >= 1280.0 - 240.0 - 32.0, "{left}");
}

#[test]
fn below_medium_and_when_they_do_not_fit_panes_show_one_at_a_time() {
    covers!(UI: "UX-022", "UX-083");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    assert_eq!(panes(&harness).len(), 2);
    resize(&mut harness, NARROW, HIGH);
    settle(&world.home.rig, &mut harness);
    assert!(panes(&harness).is_empty());
    // One bar with every tab, those of the focused pane first.
    assert_eq!(names(&harness), ["b", "a", "b"]);
    tab_menu(&mut harness, "a");
    assert!(item_disabled(&harness, "Split right"));
    assert!(shows_text(
        &harness,
        "The window is too narrow for panes side by side: make it wider to split"
    ));
    press(&mut harness, Key::Escape);
    resize(&mut harness, WIDE, HIGH);
    settle(&world.home.rig, &mut harness);
    assert_eq!(panes(&harness).len(), 2);
}

#[test]
fn the_focus_moves_between_tabs_and_panes_by_keyboard() {
    covers!(UI: "UX-310");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b", "c"]);
    press_with(&mut harness, Modifiers::CTRL, Key::Tab);
    settle(&world.home.rig, &mut harness);
    assert_eq!(selected(&harness), ["a"]);
    press_with(&mut harness, Modifiers::CTRL | Modifiers::SHIFT, Key::Tab);
    settle(&world.home.rig, &mut harness);
    assert_eq!(selected(&harness), ["c"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Num2);
    settle(&world.home.rig, &mut harness);
    assert_eq!(selected(&harness), ["b"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Num9);
    settle(&world.home.rig, &mut harness);
    assert_eq!(selected(&harness), ["c"]);
    // A second pane; the focus moves to the first and back, and a tab moves to the next.
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    mod_alt(&mut harness, false, Key::OpenBracket);
    settle(&world.home.rig, &mut harness);
    assert_eq!(
        harness.state().0.workspace().focused_pane(),
        harness.state().0.workspace().pane_order()[0]
    );
    press_with(&mut harness, Modifiers::CTRL, Key::Tab);
    settle(&world.home.rig, &mut harness);
    mod_alt(&mut harness, true, Key::CloseBracket);
    settle(&world.home.rig, &mut harness);
    let workspace = harness.state().0.workspace();
    let second = workspace.pane_order()[1];
    assert_eq!(workspace.focused_pane(), second);
    assert_eq!(workspace.pane(second).unwrap().tabs().len(), 2);
}

// ----- history, results, loading -----------------------------------------------------------

#[test]
fn back_and_forward_move_through_the_tabs_history() {
    covers!(UI: "UX-023");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    open(&world, &mut harness, note(&world.alpha, "b"), false);
    open(&world, &mut harness, note(&world.alpha, "c"), false);
    assert!(button_disabled(&harness, "Forward"));
    click(&mut harness, "Back");
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["b"]);
    // Returning shows the resource not loaded, with what Load will request.
    assert!(shows_text(&harness, "Load will request the note b."));
    press_with(&mut harness, Modifiers::ALT, Key::ArrowLeft);
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["a"]);
    press_with(&mut harness, Modifiers::ALT, Key::ArrowRight);
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["b"]);
    click(&mut harness, "Forward");
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["c"]);
}

#[test]
fn clear_results_empties_the_tab_until_it_is_loaded_again() {
    covers!(UI: "UX-311", "UX-024");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    assert!(shows_text(&harness, "Contents of a"));
    assert_eq!(world.log.borrow().loads, ["a"]);
    click(&mut harness, "Clear results");
    settle(&world.home.rig, &mut harness);
    assert_eq!(world.log.borrow().cleared, ["a"]);
    assert!(shows_text(&harness, "Not loaded"));
    assert!(button_disabled(&harness, "Clear results"));
    click(&mut harness, "Load");
    settle(&world.home.rig, &mut harness);
    assert_eq!(world.log.borrow().loads, ["a", "a"]);
    assert!(shows_text(&harness, "Contents of a"));
}

#[test]
fn a_restored_session_shows_every_tab_not_loaded() {
    covers!(UI: "UX-024");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    let session = harness.state().0.workspace_session();
    let loads = world.log.borrow().loads.len();
    let (other, mut restored) = world_after(&world);
    restored.state_mut().0.restore_workspace(&session);
    settle(&other.rig, &mut restored);
    assert_eq!(restored.state().0.workspace_session(), session);
    assert_eq!(restored.state().0.destination(), Destination::Overview);
    assert!(shows_text(&restored, "Not loaded"));
    assert!(shows_text(&restored, "Load will request the note b."));
    assert_eq!(
        world.log.borrow().loads.len(),
        loads,
        "nothing loads on restoring"
    );
    for tab in restored.state().0.workspace().tabs() {
        assert!(!tab.loaded());
        assert!(!tab.can_go_back());
    }
}

/// The same device after a restart, with the note type.
fn world_after(world: &World) -> (HomeRig, Shell) {
    let home = world
        .home
        .restarted(firecraft_engine::CredentialHome::Vault, true);
    let kept = Rc::clone(&world.log);
    let harness = home.mount_built(WIDE, HIGH, move |app| {
        app.with_tab_type(Rc::new(NoteType(kept)))
    });
    (home, harness)
}

// ----- titles, recently closed, connection -----------------------------------------------------

#[test]
fn a_tab_is_renamed_and_given_its_automatic_title_back() {
    covers!(UI: "UX-307");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Rename…");
    assert_eq!(dialog(&harness).as_deref(), Some("Rename tab"));
    let field = harness.get_by_role_and_label(Role::TextInput, "Title");
    field.focus();
    harness.run_ok();
    press_with(&mut harness, Modifiers::COMMAND, Key::A);
    harness.event(egui::Event::Text(String::from("Orders")));
    harness.run_ok();
    press(&mut harness, Key::Enter);

    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["Orders"]);
    // The title survives moving within the tab.
    open(&world, &mut harness, note(&world.alpha, "b"), false);
    assert_eq!(names(&harness), ["Orders"]);
    tab_menu(&mut harness, "Orders");
    choose(&world, &mut harness, "Use the automatic title");
    assert_eq!(names(&harness), ["b"]);
}

#[test]
fn a_closed_tab_comes_back_from_recently_closed() {
    covers!(UI: "UX-308");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::W);
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["a"]);
    tab_menu(&mut harness, "a");
    assert!(shows_text(&harness, "Recently closed"));
    press(&mut harness, Key::Escape);
    press_with(&mut harness, Modifiers::COMMAND | Modifiers::SHIFT, Key::T);
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["a", "b"]);
    assert_eq!(selected(&harness), ["b"]);
    assert!(shows_text(&harness, "Not loaded"));
}

#[test]
fn recently_closed_keeps_the_last_twenty_tabs_most_recent_first() {
    covers!(UI: "UX-308");
    let (world, mut harness) = world(WIDE);
    let paths: Vec<String> = (1..=25).map(|number| format!("n{number}")).collect();
    for path in &paths {
        open(&world, &mut harness, note(&world.alpha, path), true);
    }
    for _ in &paths {
        press_with(&mut harness, Modifiers::COMMAND, Key::W);
        settle(&world.home.rig, &mut harness);
    }
    let workspace = harness.state().0.workspace();
    let closed: Vec<&str> = workspace
        .closed()
        .iter()
        .map(|closed| closed.shown_title.as_str())
        .collect();
    assert_eq!(closed.len(), 20);
    // The tabs closed from the last: n25 first, so the most recent is the first tab, n1.
    assert_eq!(closed.first().copied(), Some("n1"));
    assert_eq!(closed.last().copied(), Some("n20"));
    assert_eq!(harness.state().0.destination(), Destination::Start);
}

#[test]
fn a_tabs_history_keeps_fifty_entries() {
    covers!(UI: "UX-023");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["0"]);
    for number in 1..60 {
        open(
            &world,
            &mut harness,
            note(&world.alpha, &number.to_string()),
            false,
        );
    }
    let tab = harness.state().0.workspace().focused_tab().unwrap().id();
    assert_eq!(
        harness
            .state()
            .0
            .workspace()
            .tab(tab)
            .unwrap()
            .history_len(),
        50
    );
    while !button_disabled(&harness, "Back") {
        click(&mut harness, "Back");
        settle(&world.home.rig, &mut harness);
    }
    // The oldest entries went: the first one left is the tenth visited.
    assert_eq!(names(&harness), ["10"]);
}

#[test]
fn a_tab_changes_its_connection_in_place() {
    covers!(UI: "UX-309");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Change connection…");
    assert_eq!(dialog(&harness).as_deref(), Some("Change connection"));
    // Same project first: every test connection shares the project, so the saved order holds.
    assert!(
        harness
            .query_by_role_and_label(Role::Button, "Beta")
            .is_some()
    );
    assert!(
        harness
            .query_by_role_and_label(Role::Button, "Gamma")
            .is_some()
    );
    harness.get_by_role_and_label(Role::Button, "Gamma").click();
    settle(&world.home.rig, &mut harness);
    assert_eq!(description(&harness, "a"), "Gamma, Staging, Note");
    assert!(shows_text(&harness, "Not loaded"));
    let _ = (&world.beta, &world.gamma);
}

// ----- the palette ---------------------------------------------------------------------------

#[test]
fn the_palette_offers_the_workspace_actions() {
    covers!(UI: "UX-028");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::K);
    harness.run_ok();
    let entries: Vec<String> = harness
        .query_all_by_role(Role::ListBoxOption)
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    for wanted in [
        "Close tab",
        "Pin tab",
        "Duplicate tab",
        "Split right",
        "Mark note",
    ] {
        assert!(
            entries.iter().any(|entry| entry.contains(wanted)),
            "{wanted} in {entries:?}"
        );
    }
    harness.event(egui::Event::Text(String::from("Split right")));
    harness.run_ok();
    press(&mut harness, Key::Enter);
    settle(&world.home.rig, &mut harness);
    assert_eq!(panes(&harness).len(), 2);
}

// ----- unsaved edits -------------------------------------------------------------------------

#[test]
fn leaving_an_unsaved_edit_asks_once_and_cancel_keeps_it() {
    covers!(UI: "UX-365");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b"]);
    click(&mut harness, "Edit");
    settle(&world.home.rig, &mut harness);
    assert!(description(&harness, "b").ends_with("unsaved changes"));
    press_with(&mut harness, Modifiers::COMMAND, Key::W);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness).as_deref(), Some("Leave unsaved changes?"));
    assert!(shows_text(&harness, "Alpha, database (default)"));
    // Cancel has the first focus.
    press(&mut harness, Key::Enter);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness), None);
    assert_eq!(names(&harness), ["a", "b"]);
    // Discard leaves without saving.
    click(&mut harness, "Close b");
    settle(&world.home.rig, &mut harness);
    click(&mut harness, "Discard changes");
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["a"]);
    assert_eq!(world.log.borrow().discarded, ["b"]);
}

#[test]
fn save_in_the_confirmation_saves_then_goes_ahead() {
    covers!(UI: "UX-365");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    open(&world, &mut harness, note(&world.alpha, "b"), true);
    world.log.borrow_mut().unsaved.insert(String::from("b"));
    world.log.borrow_mut().slow_save = true;
    settle(&world.home.rig, &mut harness);
    // Going back leaves the resource too.
    click(&mut harness, "Close b");
    settle(&world.home.rig, &mut harness);
    click(&mut harness, "Save");
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness).as_deref(), Some("Leave unsaved changes?"));
    world.log.borrow_mut().slow_save = false;
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness), None);
    assert_eq!(world.log.borrow().saved, ["b"]);
    assert_eq!(names(&harness), ["a"]);
}

#[test]
fn quitting_with_an_unsaved_edit_asks_first() {
    covers!(UI: "UX-365");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    world.log.borrow_mut().unsaved.insert(String::from("a"));
    settle(&world.home.rig, &mut harness);
    harness
        .input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    harness.run_ok();
    harness.run_ok();
    assert_eq!(
        dialog(&harness).as_deref(),
        Some("Quit with unsaved changes?")
    );
}

// ----- pictures ------------------------------------------------------------------------------

/// Each picture's scene, built at a wide width so that splits can be made.
#[derive(Clone, Copy)]
enum Scene {
    ManyTabs,
    TwoPanes,
    FourPanes,
    Pinned,
    NotLoaded,
    Unsaved,
}

impl Scene {
    const ALL: [Self; 6] = [
        Self::ManyTabs,
        Self::TwoPanes,
        Self::FourPanes,
        Self::Pinned,
        Self::NotLoaded,
        Self::Unsaved,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::ManyTabs => "workspace-many-tabs",
            Self::TwoPanes => "workspace-two-panes",
            Self::FourPanes => "workspace-four-panes",
            Self::Pinned => "workspace-pinned",
            Self::NotLoaded => "workspace-not-loaded",
            Self::Unsaved => "workspace-unsaved",
        }
    }

    fn build(self, world: &World, harness: &mut Shell) {
        match self {
            Self::ManyTabs => {
                open_overview(world, harness, "Alpha");
                notes(
                    world,
                    harness,
                    &[
                        "customers",
                        "orders",
                        "invoices",
                        "products",
                        "reviews",
                        "shipments",
                    ],
                );
                open(world, harness, note(&world.beta, "settings"), true);
                open(world, harness, note(&world.gamma, "drafts"), true);
            }
            Self::TwoPanes => {
                open_overview(world, harness, "Alpha");
                notes(world, harness, &["orders"]);
                press_with(harness, Modifiers::COMMAND, Key::Backslash);
                settle(&world.home.rig, harness);
                open(world, harness, note(&world.beta, "customers"), true);
            }
            Self::FourPanes => {
                notes(world, harness, &["orders"]);
                press_with(harness, Modifiers::COMMAND, Key::Backslash);
                settle(&world.home.rig, harness);
                open(world, harness, note(&world.beta, "customers"), true);
                tab_menu_last(harness, "customers");
                choose(world, harness, "Split below");
                open(world, harness, note(&world.gamma, "drafts"), true);
                mod_alt(harness, false, Key::OpenBracket);
                settle(&world.home.rig, harness);
                mod_alt(harness, false, Key::OpenBracket);
                settle(&world.home.rig, harness);
                tab_menu_last(harness, "orders");
                choose(world, harness, "Split below");
            }
            Self::Pinned => {
                open_overview(world, harness, "Alpha");
                notes(world, harness, &["orders", "customers"]);
                tab_menu(harness, "customers");
                choose(world, harness, "Pin");
            }
            Self::NotLoaded => {
                notes(world, harness, &["orders"]);
                click(harness, "Clear results");
                settle(&world.home.rig, harness);
            }
            Self::Unsaved => {
                notes(world, harness, &["orders", "customers"]);
                world
                    .log
                    .borrow_mut()
                    .unsaved
                    .insert(String::from("customers"));
                settle(&world.home.rig, harness);
            }
        }
    }
}

#[test]
fn the_workspace_in_both_themes_at_three_widths() {
    covers!(UI: "UX-021", "UX-022", "UX-024", "UX-306", "UX-365", "UX-046");
    let mut failures = Vec::new();
    for scene in Scene::ALL {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in [NARROW, MEDIUM, WIDE] {
                let (world, mut harness) = world(WIDE);
                scene.build(&world, &mut harness);
                let mut preferences = harness.state().0.preferences();
                preferences.theme = theme;
                harness.state_mut().0.set_preferences(preferences);
                resize(&mut harness, width, HIGH);
                settle(&world.home.rig, &mut harness);
                // The pictures show the workspace at rest: no focus ring, no tooltip.
                if let Some(focused) = harness.ctx.memory(|memory| memory.focused()) {
                    harness
                        .ctx
                        .memory_mut(|memory| memory.surrender_focus(focused));
                }
                harness.remove_cursor();
                harness.run_ok();
                let problems = firecraft_testkit::ui::tree::problems(&harness);
                assert!(
                    problems.is_empty(),
                    "{} {width}: {problems:#?}",
                    scene.name()
                );
                let name = snapshot_name(scene.name(), &Mount::new(width).theme(theme));
                if let Err(error) = snapshot(&harness, &name) {
                    failures.push(format!("{name}: {error}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}

#[test]
fn an_unknown_type_of_tab_says_so() {
    covers!(UI: "UX-306");
    let (world, mut harness) = world(WIDE);
    let mut place = Place::overview(world.alpha.clone());
    place.kind = firecraft_ui::app::workspace::model::KindId::named("later.kind");
    place.path = Some(String::from("x"));
    open(&world, &mut harness, Visit::at(place), true);
    assert!(description(&harness, "x").ends_with("Unknown type of tab"));
}
