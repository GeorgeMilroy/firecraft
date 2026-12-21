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
use firecraft_ui::app::workspace::model::{
    Direction, Place, Session, SessionFocus, SessionLayout, SessionTab, Unreadable, Visit,
};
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

/// Opens **Recently closed** in the open menu by pointing at it, as a submenu opens.
fn open_recently_closed(harness: &mut Shell) {
    let at = harness
        .get_by_role_and_label(Role::Button, "Recently closed")
        .rect()
        .center();
    harness.hover_at(at);
    harness.run_ok();
    harness.run_ok();
}

/// The label of the menu item that begins with `start`: an item with an icon has the icon's
/// name after its text.
fn menu_item_starting(harness: &Shell, start: &str) -> String {
    let items = menu_items(harness);
    let found = items.iter().find(|item| item.starts_with(start)).cloned();
    found.unwrap_or_else(|| format!("no item {start} in {items:?}"))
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

/// Opens the context menu of the first tab named `tab`.
fn tab_menu_first(harness: &mut Shell, tab: &str) {
    harness
        .query_all_by_role_and_label(Role::Tab, tab)
        .next()
        .unwrap()
        .focus();
    harness.run_ok();
    press_with(harness, Modifiers::SHIFT, Key::F10);
    harness.run_ok();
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
    covers!(UI: "UX-311");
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
    restored.state_mut().0.restore_workspace(&session).unwrap();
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
    // The menu of a tab holds Recently closed, which lists b as "title · connection · tag".
    tab_menu(&mut harness, "a");
    open_recently_closed(&mut harness);
    let entry = menu_item_starting(&harness, "b · Alpha · Production");
    harness
        .get_by_role_and_label(Role::MenuItem, &entry)
        .click();
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["a", "b"]);
    assert_eq!(selected(&harness), ["b"]);
    assert!(shows_text(&harness, "Not loaded"));
    // And the shortcut reopens the tab closed last.
    press_with(&mut harness, Modifiers::COMMAND, Key::W);
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::COMMAND | Modifiers::SHIFT, Key::T);
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["a", "b"]);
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
    // The order of the list, with connections of other projects, is proven below.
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
    // b replaces a in the same tab, so Back has somewhere to go.
    open(&world, &mut harness, note(&world.alpha, "b"), false);
    world.log.borrow_mut().unsaved.insert(String::from("b"));
    world.log.borrow_mut().slow_save = true;
    settle(&world.home.rig, &mut harness);
    // Going back leaves the resource: it asks, and Save saves before it goes.
    click(&mut harness, "Back");
    settle(&world.home.rig, &mut harness);
    click(&mut harness, "Save");
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness).as_deref(), Some("Leave unsaved changes?"));
    assert_eq!(names(&harness), ["b"], "nothing moves while saving runs");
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
                // The first pane's own orders, which the menu now splits.
                tab_menu_first(harness, "orders");
                choose(world, harness, "Split below");
            }
            Self::Pinned => {
                open_overview(world, harness, "Alpha");
                notes(world, harness, &["orders", "customers"]);
                tab_menu(harness, "customers");
                choose(world, harness, "Pin");
            }
            Self::NotLoaded => {
                // A restored tab: not loaded, saying what Load will request (UX-024).
                let session = Session {
                    layout: SessionLayout::Pane(vec![session_note(&world.alpha, "orders")]),
                    focused: None,
                };
                harness.state_mut().0.restore_workspace(&session).unwrap();
                settle(&world.home.rig, harness);
                assert!(world.log.borrow().loads.is_empty());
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

// ----- sessions --------------------------------------------------------------------------------

/// A note of the connection `connection` as a session holds it.
fn session_note(connection: &str, path: &str) -> SessionTab {
    SessionTab {
        connection: connection.to_owned(),
        database: Some(String::from("(default)")),
        service: Some(String::from("notes")),
        kind: String::from("test.note"),
        path: Some(path.to_owned()),
        page_size: None,
        query: None,
        view: None,
        saved_view: None,
        title: None,
        pinned: false,
    }
}

/// UX-024: a restore replaces the workspace whole. The tabs it replaces take their contents,
/// their unsaved edits and the question about them along, and **Load** on a restored tab loads
/// that tab's own place, never what an old tab held.
#[test]
fn restoring_over_open_tabs_replaces_them_whole() {
    covers!(UI: "UX-024");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b", "c"]);
    world.log.borrow_mut().unsaved.insert(String::from("c"));
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::W);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness).as_deref(), Some("Leave unsaved changes?"));
    let session = Session {
        layout: SessionLayout::Pane(
            ["x", "y", "z"]
                .into_iter()
                .map(|path| session_note(&world.alpha, path))
                .collect(),
        ),
        focused: Some(SessionFocus { pane: 0, tab: 0 }),
    };
    harness.state_mut().0.restore_workspace(&session).unwrap();
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness), None, "the question about c went with c");
    assert_eq!(names(&harness), ["x", "y", "z"]);
    assert!(!description(&harness, "x").contains("unsaved"));
    let before = world.log.borrow().loads.len();
    harness.get_by_role_and_label(Role::Button, "Load").click();
    settle(&world.home.rig, &mut harness);
    let loads = world.log.borrow().loads.clone();
    assert_eq!(loads.get(before..), Some(&[String::from("x")][..]));
}

/// UX-024, UX-022: a session the app could never have written (here eight panes, and a split
/// tree two thousand deep) restores nothing: the app is left without tabs and the refusal is
/// given to the caller, which sets the record aside and says why.
#[test]
fn a_session_the_app_could_not_have_written_restores_no_tab() {
    covers!(UI: "UX-024", "UX-022");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    let mut layout = SessionLayout::Pane(vec![session_note(&world.alpha, "p0")]);
    for number in 1..8 {
        let second = SessionLayout::Pane(vec![session_note(&world.alpha, &format!("p{number}"))]);
        layout = SessionLayout::Split {
            direction: Direction::Right,
            ratio: 0.5,
            first: Box::new(layout),
            second: Box::new(second),
        };
    }
    let refused = harness.state_mut().0.restore_workspace(&Session {
        layout,
        focused: None,
    });
    assert!(refused.is_err(), "eight panes were restored");
    settle(&world.home.rig, &mut harness);
    assert!(harness.state().0.workspace().is_empty());
    assert!(names(&harness).is_empty());
    let mut deep = SessionLayout::Pane(vec![session_note(&world.alpha, "deep")]);
    for _ in 0..2_000 {
        deep = SessionLayout::Split {
            direction: Direction::Below,
            ratio: 0.5,
            first: Box::new(deep),
            second: Box::new(SessionLayout::Pane(Vec::new())),
        };
    }
    let refused = harness.state_mut().0.restore_workspace(&Session {
        layout: deep,
        focused: None,
    });
    assert_eq!(refused, Err(Unreadable::TooDeep));
    assert!(harness.state().0.workspace().is_empty());
}

/// UX-307, UX-024: a restored custom title that is blank gives the automatic title back, so
/// no tab is left without a name.
#[test]
fn a_restored_blank_title_leaves_no_unnamed_tab() {
    covers!(UI: "UX-307", "UX-024");
    let (world, mut harness) = world(WIDE);
    let mut tab = session_note(&world.alpha, "a");
    tab.title = Some(String::from("   "));
    let session = Session {
        layout: SessionLayout::Pane(vec![tab]),
        focused: None,
    };
    harness.state_mut().0.restore_workspace(&session).unwrap();
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["a"]);
}

/// SEC-030: a title made from data of a project is drawn inert. A tab of a type this version
/// lacks is titled by its path, here a document ID that holds a right-to-left override and a
/// bell; each shows as the visible mark.
#[test]
fn a_tab_title_from_a_path_is_drawn_inert() {
    covers!(UI: "SEC-030", "SEC-128");
    let (world, mut harness) = world(WIDE);
    let mut tab = session_note(&world.alpha, "users/\u{202E}gpj.exe\u{7}");
    tab.kind = String::from("later.kind");
    let session = Session {
        layout: SessionLayout::Pane(vec![tab]),
        focused: None,
    };
    harness.state_mut().0.restore_workspace(&session).unwrap();
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["users/\u{25A1}gpj.exe\u{25A1}"]);
}

// ----- the history and the unsaved-edits question ------------------------------------------

/// UX-023, UX-365, UX-141: Back and Forward with nowhere to go do nothing and ask nothing,
/// by shortcut as by the toolbar, whose buttons are disabled with their reason (UX-083); the
/// palette does not offer them.
#[test]
fn back_and_forward_with_nowhere_to_go_ask_nothing() {
    covers!(UI: "UX-023", "UX-365", "UX-141", "UX-083");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    world.log.borrow_mut().unsaved.insert(String::from("a"));
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::ALT, Key::ArrowLeft);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness), None, "Back with nothing behind it asked");
    press_with(&mut harness, Modifiers::ALT, Key::ArrowRight);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness), None, "Forward with nothing ahead asked");
    assert!(world.log.borrow().unsaved.contains("a"));
    assert!(world.log.borrow().discarded.is_empty());
    assert!(button_disabled(&harness, "Back"));
    assert!(button_disabled(&harness, "Forward"));
    assert!(shows_text(
        &harness,
        "Nothing visited in this tab before this"
    ));
    assert!(shows_text(
        &harness,
        "Nothing visited in this tab after this"
    ));
    press_with(&mut harness, Modifiers::COMMAND, Key::K);
    harness.run_ok();
    let entries = palette_entries(&harness);
    assert!(
        !entries
            .iter()
            .any(|entry| entry.starts_with("Back") || entry.starts_with("Forward")),
        "{entries:?}"
    );
}

fn palette_entries(harness: &Shell) -> Vec<String> {
    harness
        .query_all_by_role(Role::ListBoxOption)
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// UX-365, UX-023, UX-141: with somewhere to go, Back and Forward ask first, by shortcut as by
/// the toolbar; Cancel stays, Discard goes.
#[test]
fn back_and_forward_with_somewhere_to_go_ask_first() {
    covers!(UI: "UX-365", "UX-023", "UX-141");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    open(&world, &mut harness, note(&world.alpha, "b"), false);
    world.log.borrow_mut().unsaved.insert(String::from("b"));
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::ALT, Key::ArrowLeft);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness).as_deref(), Some("Leave unsaved changes?"));
    click(&mut harness, "Cancel");
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["b"]);
    click(&mut harness, "Back");
    settle(&world.home.rig, &mut harness);
    click(&mut harness, "Discard changes");
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["a"]);
    assert_eq!(world.log.borrow().discarded, ["b"]);
    // Forward, back to b, asks about an edit in a.
    world.log.borrow_mut().unsaved.insert(String::from("a"));
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::ALT, Key::ArrowRight);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness).as_deref(), Some("Leave unsaved changes?"));
    click(&mut harness, "Discard changes");
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["b"]);
}

/// UX-365: replacing a tab's resource, changing its connection, clearing its results, loading
/// it again, **Close others** and **Close to the right** each ask first, naming the documents
/// concerned; Cancel leaves everything as it was.
#[test]
fn every_action_that_leaves_an_unsaved_edit_asks_first() {
    covers!(UI: "UX-365", "UX-020", "UX-309", "UX-021");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b", "c"]);
    world.log.borrow_mut().unsaved.insert(String::from("c"));
    settle(&world.home.rig, &mut harness);
    let asked = |world: &World, harness: &mut Shell, what: &str| {
        settle(&world.home.rig, harness);
        assert_eq!(
            dialog(harness).as_deref(),
            Some("Leave unsaved changes?"),
            "{what} did not ask"
        );
        assert!(shows_text(harness, "Alpha, database (default)"), "{what}");
        click(harness, "Cancel");
        settle(&world.home.rig, harness);
        assert_eq!(dialog(harness), None);
        assert_eq!(names(harness), ["a", "b", "c"], "{what} went ahead");
        assert!(world.log.borrow().unsaved.contains("c"), "{what}");
    };
    // Replacing c's resource by another of the same connection.
    harness
        .state_mut()
        .0
        .open_resource(note(&world.alpha, "d"), false);
    asked(&world, &mut harness, "replacing");
    // Changing its connection.
    tab_menu(&mut harness, "c");
    choose(&world, &mut harness, "Change connection…");
    harness.get_by_role_and_label(Role::Button, "Beta").click();
    asked(&world, &mut harness, "changing the connection");
    // Clearing its results, and loading it again from the palette.
    click(&mut harness, "Clear results");
    asked(&world, &mut harness, "clearing the results");
    press_with(&mut harness, Modifiers::COMMAND, Key::K);
    harness.run_ok();
    harness.event(egui::Event::Text(String::from("Load")));
    harness.run_ok();
    let first = palette_entries(&harness)
        .first()
        .cloned()
        .unwrap_or_default();
    assert!(first.starts_with("Load"), "{first}");
    press(&mut harness, Key::Enter);
    asked(&world, &mut harness, "loading again");
    // Close others and Close to the right, from a.
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Close others");
    asked(&world, &mut harness, "Close others");
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Close to the right");
    asked(&world, &mut harness, "Close to the right");
}

// ----- the context menu of a tab that is not the one shown -----------------------------------

/// UX-028, UX-022: **Split right** and **Split below** in the menu of a tab that is not shown
/// split that tab's pane, and the new pane shows a copy of that tab.
#[test]
fn split_from_a_tabs_menu_splits_that_tab() {
    covers!(UI: "UX-028", "UX-022");
    for item in ["Split right", "Split below"] {
        let (world, mut harness) = world(WIDE);
        notes(&world, &mut harness, &["a", "b", "c"]);
        tab_menu(&mut harness, "a");
        choose(&world, &mut harness, item);
        let workspace = harness.state().0.workspace();
        assert_eq!(workspace.pane_count(), 2, "{item}");
        let new_pane = workspace.pane(workspace.focused_pane()).unwrap();
        assert_eq!(
            new_pane.tabs()[0].visit().place.path.as_deref(),
            Some("a"),
            "{item} from a's menu copied another tab"
        );
    }
}

/// UX-028: every entry of the menu of a tab that is not the focused one acts on that tab, or
/// on its pane.
#[test]
fn every_entry_of_a_tabs_menu_acts_on_that_tab() {
    covers!(UI: "UX-028", "UX-021", "UX-307", "UX-309", "UX-310");
    let fresh = || {
        let (world, mut harness) = world(WIDE);
        notes(&world, &mut harness, &["a", "b", "c"]);
        (world, harness)
    };
    let cases: [(&str, &[&str]); 6] = [
        ("Close", &["b", "c"]),
        ("Close others", &["a"]),
        ("Close to the right", &["a"]),
        ("Move right", &["b", "a", "c"]),
        ("Pin", &["a", "b", "c"]),
        ("Duplicate", &["a", "a", "b", "c"]),
    ];
    for (item, after) in cases {
        let (world, mut harness) = fresh();
        tab_menu(&mut harness, "a");
        choose(&world, &mut harness, item);
        assert_eq!(names(&harness), after, "{item}");
        if item == "Pin" {
            assert!(description(&harness, "a").ends_with("pinned"));
        }
    }
    // Rename… renames a, and Use the automatic title gives a its own back.
    let (world, mut harness) = fresh();
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Rename…");
    press_with(&mut harness, Modifiers::COMMAND, Key::A);
    harness.event(egui::Event::Text(String::from("Orders")));
    harness.run_ok();
    press(&mut harness, Key::Enter);
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["Orders", "b", "c"]);
    assert_eq!(selected(&harness), ["c"]);
    tab_menu(&mut harness, "Orders");
    choose(&world, &mut harness, "Use the automatic title");
    assert_eq!(names(&harness), ["a", "b", "c"]);
    // Change connection… moves a.
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Change connection…");
    harness.get_by_role_and_label(Role::Button, "Beta").click();
    settle(&world.home.rig, &mut harness);
    assert_eq!(description(&harness, "a"), "Beta, Development, Note");
    assert_eq!(description(&harness, "c"), "Alpha, Production, Note");
    // With two panes: a stays in the first, which is not focused once the split is made.
    let (world, mut harness) = fresh();
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    let order = harness.state().0.workspace().pane_order();
    assert_eq!(harness.state().0.workspace().focused_pane(), order[1]);
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Focus next pane");
    assert_eq!(
        harness.state().0.workspace().focused_pane(),
        order[1],
        "the pane after a's is the second"
    );
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Focus previous pane");
    assert_eq!(harness.state().0.workspace().focused_pane(), order[1]);
    mod_alt(&mut harness, false, Key::OpenBracket);
    settle(&world.home.rig, &mut harness);
    assert_eq!(harness.state().0.workspace().focused_pane(), order[0]);
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Move to the next pane");
    let workspace = harness.state().0.workspace();
    let second = workspace.pane(order[1]).unwrap();
    assert!(
        second
            .tabs()
            .iter()
            .any(|tab| tab.visit().place.path.as_deref() == Some("a"))
    );
}

/// UX-028, UX-121: the Menu key opens a tab's menu, and closing it returns the focus to the tab.
#[test]
fn the_menu_key_opens_a_tabs_menu() {
    covers!(UI: "UX-028", "UX-121");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b"]);
    harness.get_by_role_and_label(Role::Tab, "a").focus();
    harness.run_ok();
    press(&mut harness, Key::Menu);
    harness.run_ok();
    assert!(menu_items(&harness).contains(&String::from("Close others")));
    press(&mut harness, Key::Escape);
    settle(&world.home.rig, &mut harness);
    assert!(menu_items(&harness).is_empty());
    assert_eq!(focused_tab_name(&harness).as_deref(), Some("a"));
}

// ----- the keyboard focus --------------------------------------------------------------------

fn focused_tab_name(harness: &Shell) -> Option<String> {
    harness
        .query_all_by_role(Role::Tab)
        .find(|node| node.is_focused())
        .and_then(|node| node.accesskit_node().label())
}

/// UX-121: closing a tab by keyboard, from its menu or by `Mod+W`, leaves the focus on the tab
/// that takes its place, never on nothing.
#[test]
fn closing_a_tab_by_keyboard_keeps_the_focus_on_a_tab() {
    covers!(UI: "UX-121", "UX-021");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b", "c"]);
    tab_menu(&mut harness, "c");
    choose(&world, &mut harness, "Close");
    settle(&world.home.rig, &mut harness);
    assert_eq!(focused_tab_name(&harness).as_deref(), Some("b"));
    press_with(&mut harness, Modifiers::COMMAND, Key::W);
    settle(&world.home.rig, &mut harness);
    assert_eq!(focused_tab_name(&harness).as_deref(), Some("a"));
    // Close others and Close to the right leave the focus on the tab whose menu was used.
    notes(&world, &mut harness, &["d", "e"]);
    tab_menu(&mut harness, "d");
    choose(&world, &mut harness, "Close others");
    settle(&world.home.rig, &mut harness);
    assert_eq!(focused_tab_name(&harness).as_deref(), Some("d"));
    // The last tab of a second pane: the focus goes to the tab of the pane that takes its
    // space.
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::W);
    settle(&world.home.rig, &mut harness);
    assert_eq!(harness.state().0.workspace().pane_count(), 1);
    assert_eq!(focused_tab_name(&harness).as_deref(), Some("d"));
    // The last tab: Home is shown, and its button in the rail takes the focus.
    tab_menu(&mut harness, "d");
    choose(&world, &mut harness, "Close");
    settle(&world.home.rig, &mut harness);
    assert_eq!(harness.state().0.destination(), Destination::Start);
    assert_eq!(focused_label(&harness).as_deref(), Some("Home"));
}

/// UX-121: a dialog opened from a tab's menu by keyboard gives the focus back to the tab when
/// it closes: Rename by Enter and by Escape, Change connection, and Cancel in the question
/// about unsaved edits.
#[test]
fn the_tabs_dialogs_give_the_focus_back_to_the_tab() {
    covers!(UI: "UX-121", "UX-307", "UX-309", "UX-365");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    tab_menu(&mut harness, "a");
    choose(&world, &mut harness, "Rename…");
    press_with(&mut harness, Modifiers::COMMAND, Key::A);
    harness.event(egui::Event::Text(String::from("Orders")));
    harness.run_ok();
    press(&mut harness, Key::Enter);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness), None);
    assert_eq!(focused_tab_name(&harness).as_deref(), Some("Orders"));
    tab_menu(&mut harness, "Orders");
    choose(&world, &mut harness, "Rename…");
    press(&mut harness, Key::Escape);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness), None);
    assert_eq!(focused_tab_name(&harness).as_deref(), Some("Orders"));
    tab_menu(&mut harness, "Orders");
    choose(&world, &mut harness, "Change connection…");
    harness.get_by_role_and_label(Role::Button, "Beta").focus();
    harness.run_ok();
    press(&mut harness, Key::Enter);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness), None);
    assert_eq!(focused_tab_name(&harness).as_deref(), Some("Orders"));
    world.log.borrow_mut().unsaved.insert(String::from("a"));
    settle(&world.home.rig, &mut harness);
    tab_menu(&mut harness, "Orders");
    choose(&world, &mut harness, "Close");
    assert_eq!(dialog(&harness).as_deref(), Some("Leave unsaved changes?"));
    // Cancel has the first focus.
    press(&mut harness, Key::Enter);
    settle(&world.home.rig, &mut harness);
    assert_eq!(dialog(&harness), None);
    assert_eq!(focused_tab_name(&harness).as_deref(), Some("Orders"));
}

// ----- panes, splitters and the one tab bar --------------------------------------------------

/// UX-022, UX-021: while the panes are shown one at a time in one tab bar, dragging a tab
/// within the bar puts it where it is dropped, in the pane of the tabs it is dropped among,
/// never into the focused pane by default.
#[test]
fn dragging_within_the_one_tab_bar_keeps_each_tab_in_its_pane() {
    covers!(UI: "UX-022", "UX-021");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    // Three panes side by side need 720 points: at 700 they are shown one at a time, in the
    // Medium class, where every tab of the bar is in view.
    resize(&mut harness, 700.0, HIGH);
    settle(&world.home.rig, &mut harness);
    assert!(panes(&harness).is_empty());
    // The focused third pane's b first, then the first pane's a and b, then the second's b.
    assert_eq!(names(&harness), ["b", "a", "b", "b"]);
    let from = harness
        .query_all_by_role_and_label(Role::Tab, "b")
        .nth(1)
        .unwrap()
        .rect()
        .center();
    let onto = harness.get_by_role_and_label(Role::Tab, "a").rect();
    let to = egui::pos2(onto.left() + 2.0, onto.center().y);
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
    let workspace = harness.state().0.workspace();
    assert_eq!(workspace.pane_count(), 3);
    let order = workspace.pane_order();
    let paths = |pane| -> Vec<String> {
        workspace
            .pane(pane)
            .unwrap()
            .tabs()
            .iter()
            .filter_map(|tab| tab.visit().place.path.clone())
            .collect()
    };
    assert_eq!(paths(order[0]), ["b", "a"]);
    assert_eq!(paths(order[1]), ["b"]);
    assert_eq!(paths(order[2]), ["b"]);
}

/// UX-022, UX-083: a split is refused with its reason whenever a pane would not keep its
/// minimum size, in every class: below 160 points high in the Expanded class, and in the
/// Medium class once three panes side by side no longer fit and are shown one at a time.
#[test]
fn a_split_is_refused_with_its_reason_under_the_minimum_size() {
    covers!(UI: "UX-022", "UX-083");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    resize(&mut harness, WIDE, 300.0);
    settle(&world.home.rig, &mut harness);
    tab_menu(&mut harness, "a");
    assert!(item_disabled(&harness, "Split below"));
    assert!(!item_disabled(&harness, "Split right"));
    assert!(shows_text(
        &harness,
        "This pane is too low to split: each pane needs at least 160 points"
    ));
    press(&mut harness, Key::Escape);
    resize(&mut harness, WIDE, HIGH);
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    assert_eq!(panes(&harness).len(), 3);
    resize(&mut harness, 700.0, HIGH);
    settle(&world.home.rig, &mut harness);
    assert!(
        panes(&harness).is_empty(),
        "three panes do not fit at 700 points"
    );
    for index in 0..3 {
        harness
            .query_all_by_role_and_label(Role::Tab, "a")
            .nth(index)
            .unwrap()
            .focus();
        harness.run_ok();
        press_with(&mut harness, Modifiers::SHIFT, Key::F10);
        harness.run_ok();
        assert!(item_disabled(&harness, "Split below"), "tab {index}");
        assert!(item_disabled(&harness, "Split right"), "tab {index}");
        press(&mut harness, Key::Escape);
        settle(&world.home.rig, &mut harness);
    }
}

/// UX-022: Home and End move a focused splitter to its limits, and it exposes its position
/// as a value within those limits.
#[test]
fn the_splitter_goes_to_its_limits_and_exposes_its_value() {
    covers!(UI: "UX-022");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    let name = "Between pane 1 and pane 2";
    harness.get_by_role_and_label(Role::Splitter, name).focus();
    harness.run_ok();
    let value = |harness: &Shell| {
        let node = harness.get_by_role_and_label(Role::Splitter, name);
        let node = node.accesskit_node();
        (
            node.numeric_value().unwrap(),
            node.min_numeric_value().unwrap(),
            node.max_numeric_value().unwrap(),
        )
    };
    let (start, min, max) = value(&harness);
    assert!(min < start && start < max, "{min} {start} {max}");
    assert!((min - 240.0).abs() < 1.0, "{min}");
    press(&mut harness, Key::Home);
    settle(&world.home.rig, &mut harness);
    assert!(
        (value(&harness).0 - min).abs() < 0.5,
        "{:?}",
        value(&harness)
    );
    press(&mut harness, Key::End);
    settle(&world.home.rig, &mut harness);
    assert!(
        (value(&harness).0 - max).abs() < 0.5,
        "{:?}",
        value(&harness)
    );
}

// ----- recently closed -------------------------------------------------------------------------

/// The label of the control that holds the keyboard focus.
fn focused_label(harness: &Shell) -> Option<String> {
    harness
        .root()
        .children_recursive()
        .find(|node| node.is_focused())
        .and_then(|node| node.accesskit_node().label())
}

/// UX-308, UX-121: **Recently closed** in a tab's menu is reached and used by keyboard alone:
/// the arrow keys walk the menu to it, Enter opens it, and Enter on an entry reopens that tab.
#[test]
fn recently_closed_is_used_by_keyboard_alone() {
    covers!(UI: "UX-308", "UX-121");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a", "b", "c"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::W);
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::W);
    settle(&world.home.rig, &mut harness);
    tab_menu(&mut harness, "a");
    let mut steps = 0_u32;
    while focused_label(&harness).as_deref() != Some("Recently closed") {
        press(&mut harness, Key::ArrowDown);
        harness.run_ok();
        steps = steps.saturating_add(1);
        assert!(
            steps < 40,
            "Recently closed not reached: {:?}",
            focused_label(&harness)
        );
    }
    press(&mut harness, Key::Enter);
    harness.run_ok();
    // The most recent first: b, closed last, then c.
    let entries: Vec<String> = menu_items(&harness)
        .into_iter()
        .filter(|item| item.contains(" · Alpha · "))
        .collect();
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert!(
        entries[0].starts_with("b · Alpha · Production"),
        "{entries:?}"
    );
    assert!(
        entries[1].starts_with("c · Alpha · Production"),
        "{entries:?}"
    );
    let mut steps = 0_u32;
    while focused_label(&harness).as_deref() != Some(entries[1].as_str()) {
        press(&mut harness, Key::ArrowDown);
        harness.run_ok();
        steps = steps.saturating_add(1);
        assert!(
            steps < 10,
            "the entry not reached: {:?}",
            focused_label(&harness)
        );
    }
    press(&mut harness, Key::Enter);
    settle(&world.home.rig, &mut harness);
    assert_eq!(names(&harness), ["a", "c"]);
    assert_eq!(selected(&harness), ["c"]);
}

/// UX-308: a tab reopened from **Recently closed** whose pane is gone opens in the focused pane.
#[test]
fn a_tab_whose_pane_is_gone_reopens_in_the_focused_pane() {
    covers!(UI: "UX-308");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    open(&world, &mut harness, note(&world.alpha, "b"), false);
    assert_eq!(panes(&harness).len(), 2);
    press_with(&mut harness, Modifiers::COMMAND, Key::W);
    settle(&world.home.rig, &mut harness);
    assert!(
        panes(&harness).is_empty(),
        "the second pane closed with its tab"
    );
    tab_menu(&mut harness, "a");
    open_recently_closed(&mut harness);
    let entry = menu_item_starting(&harness, "b · Alpha · Production");
    harness
        .get_by_role_and_label(Role::MenuItem, &entry)
        .click();
    settle(&world.home.rig, &mut harness);
    assert_eq!(harness.state().0.workspace().pane_count(), 1);
    assert_eq!(names(&harness), ["a", "b"]);
    assert_eq!(selected(&harness), ["b"]);
}

// ----- the palette and the chooser -----------------------------------------------------------

/// UX-025: the palette offers **Next tab**, **Previous tab** and **Go to last tab** only where
/// they would move the focus: within the focused pane.
#[test]
fn the_palette_offers_tab_cycling_only_where_it_moves_the_focus() {
    covers!(UI: "UX-025", "UX-310");
    let (world, mut harness) = world(WIDE);
    notes(&world, &mut harness, &["a"]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Backslash);
    settle(&world.home.rig, &mut harness);
    // Two panes of one tab each.
    press_with(&mut harness, Modifiers::COMMAND, Key::K);
    harness.run_ok();
    let entries = palette_entries(&harness);
    for absent in ["Next tab", "Previous tab", "Go to last tab"] {
        assert!(
            !entries.iter().any(|entry| entry.starts_with(absent)),
            "{absent} in {entries:?}"
        );
    }
    press(&mut harness, Key::Escape);
    settle(&world.home.rig, &mut harness);
    open(&world, &mut harness, note(&world.alpha, "b"), true);
    press_with(&mut harness, Modifiers::COMMAND, Key::Num1);
    settle(&world.home.rig, &mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::K);
    harness.run_ok();
    let entries = palette_entries(&harness);
    for present in ["Next tab", "Previous tab", "Go to last tab"] {
        assert!(
            entries.iter().any(|entry| entry.starts_with(present)),
            "{present} in {entries:?}"
        );
    }
}

/// UX-309: **Change connection** lists the connections of the same project first, then the
/// other connections tagged Local, then the rest, each with its environment tag.
#[test]
fn the_connection_chooser_lists_the_same_project_then_local_then_the_rest() {
    covers!(UI: "UX-309");
    let home = HomeRig::new();
    let alpha = home.add_key_in("Alpha", ACCOUNT, 3, Tag::Production, "demo-project");
    home.add_key_in("Other", ACCOUNT, 5, Tag::Development, "demo-other");
    home.add_key_in("Same", ACCOUNT, 7, Tag::Staging, "demo-project");
    home.add_emulator("Nearby", "demo-other");
    let log = Shared::default();
    let kept = Rc::clone(&log);
    let mut harness = home.mount_built(WIDE, HIGH, move |app| {
        app.with_tab_type(Rc::new(NoteType(kept)))
    });
    harness.state_mut().0.open_resource(note(&alpha, "a"), true);
    settle(&home.rig, &mut harness);
    tab_menu(&mut harness, "a");
    harness
        .get_by_role_and_label(Role::MenuItem, "Change connection…")
        .focus();
    harness.run_ok();
    press(&mut harness, Key::Enter);
    settle(&home.rig, &mut harness);
    let listed: Vec<String> = harness
        .query_all_by_role(Role::Button)
        .filter_map(|node| node.accesskit_node().label())
        .filter(|label| ["Other", "Same", "Nearby"].contains(&label.as_str()))
        .collect();
    assert_eq!(listed, ["Same", "Nearby", "Other"]);
    for tag in ["Staging", "Local", "Development"] {
        assert!(shows_text(&harness, tag), "{tag}");
    }
}
