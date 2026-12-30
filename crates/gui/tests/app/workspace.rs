//! Tabs and panes: opening, naming, moving and closing tabs, splitting, what stays from one start
//! to the next, the path of a tab and changing its connection.

use std::time::Duration;

use firecraft_engine::commands::view_state::Service;
use firecraft_engine::commands::workspace_session::{Panes, Save, SaveParams, SessionView, Tab};
use firecraft_gui::app::AppView;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::FakeKvStore;
use firecraft_ports::{PlatformKind, Table};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::tokens::workspace::{SESSION_PAUSE, SESSION_TRIES};
use gpui::{Modifiers, MouseButton};

use crate::editing::{editing, has, is_unsaved, part, types};
use crate::elsewhere::changed;
use crate::firestore::{DEFAULT, browse, collection, ids, menu_of, says, select, stocked, tabs};
use crate::pictures::{first, furnished, pictures};
use crate::querying::{building, condition, run};
use crate::rig::{Rig, window};
use crate::shell::{is_sound, is_walked};

/// How many requests went to Firestore since the last look.
fn asked(rig: &Rig) -> usize {
    let sent = rig.network.sent();
    rig.network.forget_sent();
    let ours = sent.iter().filter(|sent| sent.starts_with("firestore."));
    ours.count()
}

/// Chooses `offer` in the menu of the tab `tab`.
fn choose(rig: &Rig, stage: &mut Stage<AppView>, tab: &str, offer: &str) {
    menu_of(rig, stage, "Tab", tab);
    rig.click(stage, "MenuItem", offer);
}

fn pane(stage: &mut Stage<AppView>, name: &str) -> Node {
    stage.node("Group", name)
}

/// The nodes of `role` named `name` in the pane `pane`.
fn within(stage: &mut Stage<AppView>, pane: &str, role: &str, name: &str) -> Vec<Node> {
    let tree = stage.tree();
    let outer = tree.get("Group", pane);
    let inside = tree.nodes.iter().filter(|node| tree.is_inside(node, outer));
    inside
        .filter(|node| node.role == role && node.name.starts_with(name))
        .cloned()
        .collect()
}

fn click_in(rig: &Rig, stage: &mut Stage<AppView>, pane: &str, role: &str, name: &str) {
    let nodes = within(stage, pane, role, name);
    let exact = nodes.iter().find(|node| node.name == name);
    let node = exact
        .or(nodes.first())
        .unwrap_or_else(|| panic!("{pane}: {role} {name}"));
    stage.click(node);
    rig.settle(stage);
}

fn tabs_of(stage: &mut Stage<AppView>) -> usize {
    tabs(stage).len()
}

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    tree.focused()
        .map(|node| node.name.clone())
        .unwrap_or_default()
}

/// Two panes with the collection `users`, the right one in use.
fn halves(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(rig, &mut stage, "users");
    rig.press(&mut stage, "secondary-\\");
    stage
}

#[test]
fn a_new_tab_asks_nothing_and_takes_a_path() {
    covers!(UI: "UX-020", "UX-026");
    let rig = stocked();
    let mut stage = rig.mount(first());
    // Without a connection there is only the list of them.
    rig.press(&mut stage, "secondary-t");
    assert!(has(&mut stage, "Dialog", "Connections"));
    stage.press("escape");
    assert!(tabs(&mut stage).is_empty());

    // The overview names no database, so that is asked for first.
    rig.open_project(&mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-t");
    assert!(has(&mut stage, "Dialog", "Databases"));
    stage.press("escape");
    assert_eq!(tabs(&mut stage).len(), 1, "closing the list opens no tab");
    rig.press(&mut stage, "secondary-t");
    rig.network.forget_sent();
    let row = stage.tree().starting("Button", "(default), ");
    stage.click(&row);
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage).len(), 2);
    assert!(has(&mut stage, "Dialog", "Go to path"));
    assert_eq!(focused(&mut stage), "Path");
    assert!(says(&mut stage, "Not loaded"));
    assert_eq!(asked(&rig), 0);

    stage.enter("users//ada");
    rig.press(&mut stage, "enter");
    assert!(says(&mut stage, "Segment 2 is empty."));
    assert!(says(&mut stage, "navigation.path_invalid"));
    assert_eq!(asked(&rig), 0);
    stage.press("ctrl-a");
    stage.enter("users/ada");
    rig.press(&mut stage, "enter");
    assert_eq!(tabs(&mut stage), ["Shop, live", "ada"]);
    assert!(asked(&rig) > 0);
    // From a tab of a database it opens at once, after that tab, and offers the names that were
    // seen before.
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.network.forget_sent();
    rig.press(&mut stage, "secondary-t");
    assert_eq!(tabs(&mut stage).len(), 3);
    stage.enter("use");
    rig.settle(&mut stage);
    let tree = stage.tree();
    let mut offered = tree.all("ListBoxOption");
    assert!(
        offered.any(|name| name.name.starts_with("users")),
        "nothing completes it"
    );
    assert_eq!(asked(&rig), 0);
    stage.press("escape");
    stage.press("escape");
    assert!(!has(&mut stage, "Dialog", "Go to path"));
    assert_eq!(tabs(&mut stage).len(), 3, "the tab stays");
}

#[test]
fn the_window_stays_when_something_is_typed_while_the_tabs_are_saved() {
    covers!(UI: "UX-365");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Edit");
    let field = crate::editing::part(&mut stage, "name", "TextInput", "Value");
    // The panes are not saved yet when the window is asked to close.
    stage.press("secondary-\\");
    let field = within(&mut stage, "Pane 1 of 2", "TextInput", "Value")
        .into_iter()
        .find(|node| node.value == field.value)
        .unwrap();
    stage.click(&field);
    let may = stage.change(|view, window, cx| view.may_close(window, cx));
    assert!(!may);
    stage.enter("Mine");
    rig.spawner.run_until_stalled();
    stage.settle();
    assert!(!stage.change(|view, _, _| view.front().quits()));
    assert!(says(&mut stage, "Close FireCraft with changes"));
    rig.press(&mut stage, "escape");
    assert!(!stage.change(|view, _, _| view.front().quits()));
    assert!(!says(&mut stage, "Close FireCraft with changes"));
}

#[test]
fn what_is_deleted_in_a_pane_is_what_is_selected_in_it() {
    covers!(UI: "UX-022", "SEC-052");
    let rig = stocked();
    let mut stage = halves(&rig);
    rig.click(&mut stage, "Button", "Load");
    click_in(&rig, &mut stage, "Pane 1 of 2", "GridCell", "ada");
    click_in(&rig, &mut stage, "Pane 2 of 2", "GridCell", "berto");
    let to = within(&mut stage, "Pane 2 of 2", "GridCell", "chidi")[0].middle();
    stage.click_with(to, MouseButton::Left, Modifiers::shift());
    rig.settle(&mut stage);
    // The menu of each pane is about its own selection, whichever was used last.
    for (pane, row, offer, named) in [
        (
            "Pane 1 of 2",
            "ada",
            "Delete the document…",
            vec!["users/ada"],
        ),
        (
            "Pane 2 of 2",
            "berto",
            "Delete 2 documents…",
            vec!["users/berto", "users/chidi"],
        ),
    ] {
        let at = within(&mut stage, pane, "GridCell", row)[0].middle();
        stage.click_with(at, MouseButton::Right, Modifiers::none());
        rig.settle(&mut stage);
        rig.click(&mut stage, "MenuItem", offer);
        let tree = stage.tree();
        let labels = tree.all("Label").map(|label| label.name.as_str());
        let mut paths: Vec<&str> = labels.filter(|name| name.starts_with("users/")).collect();
        paths.dedup();
        assert_eq!(paths, named, "{pane}");
        rig.press(&mut stage, "escape");
    }
}

/// What the palette offers whose name begins with `words`.
fn offered(rig: &Rig, stage: &mut Stage<AppView>, words: &str) -> Vec<String> {
    rig.press(stage, "secondary-k");
    stage.enter(&format!(">{words}"));
    rig.settle(stage);
    let tree = stage.tree();
    let named = tree.all("ListBoxOption").map(|node| node.name.clone());
    let mut found: Vec<String> = named.collect();
    found.retain(|name| name.starts_with(words));
    while has(stage, "Dialog", "Search or run a command") {
        rig.press(stage, "escape");
    }
    found
}

#[test]
fn each_pane_means_its_own_documents_in_its_own_view() {
    covers!(UI: "UX-022", "UX-028", "SEC-052");
    let rig = stocked();
    let mut stage = halves(&rig);
    let [left, right] = ["Pane 1 of 2", "Pane 2 of 2"];
    rig.click(&mut stage, "Button", "Load");
    click_in(&rig, &mut stage, right, "RadioButton", "Tree");
    click_in(&rig, &mut stage, right, "GridCell", "dana");
    click_in(&rig, &mut stage, left, "GridCell", "berto");
    let to = within(&mut stage, left, "GridCell", "chidi")[0].middle();
    stage.click_with(to, MouseButton::Left, Modifiers::shift());
    rig.settle(&mut stage);

    let table = ("Delete 2 documents…", vec!["users/berto", "users/chidi"]);
    let tree = ("Delete the document dana…", vec!["users/dana"]);
    for ((deletion, named), copied, peek) in [
        (table.clone(), "berto\t", "Peek at the document chidi"),
        (tree.clone(), "dana", "Peek at the document dana"),
        (table, "berto\t", "Peek at the document chidi"),
    ] {
        // The palette is about the pane in use, with what is marked in the view that it shows.
        assert_eq!(offered(&rig, &mut stage, "Delete "), [deletion]);
        assert_eq!(offered(&rig, &mut stage, "Peek "), [peek]);
        rig.press(&mut stage, "secondary-k");
        stage.enter(&format!(">{deletion}"));
        rig.settle(&mut stage);
        rig.click(&mut stage, "ListBoxOption", deletion);
        let labels = stage.tree();
        let labels = labels.all("Label").map(|label| label.name.as_str());
        let mut paths: Vec<&str> = labels.filter(|name| name.starts_with("users/")).collect();
        paths.dedup();
        assert_eq!(paths, named);
        rig.press(&mut stage, "escape");
        // So are the keys.
        rig.press(&mut stage, "secondary-c");
        let text = stage.clipboard().unwrap_or_default();
        assert!(text.contains(copied), "{text}");
        rig.press(&mut stage, "shift-space");
        let title = peek.replace("the document ", "");
        assert!(has(&mut stage, "Dialog", &title), "{title}");
        rig.press(&mut stage, "escape");
        rig.press(&mut stage, "secondary-alt-]");
    }
    // The menu of a row is about its own pane, whichever is in use.
    for (pane, row, offer) in [
        (left, "berto", "Delete 2 documents…"),
        (right, "dana", "Delete the document…"),
        (right, "chidi", "Delete the document…"),
        (left, "chidi", "Delete 2 documents…"),
    ] {
        let at = within(&mut stage, pane, "GridCell", row)[0].middle();
        stage.click_with(at, MouseButton::Right, Modifiers::none());
        rig.settle(&mut stage);
        assert!(has(&mut stage, "MenuItem", offer), "{pane}: {row}");
        rig.press(&mut stage, "escape");
    }
}

#[test]
fn a_deep_path_shows_its_ends_and_lists_what_is_between() {
    covers!(UI: "UX-027");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    let segments: Vec<String> = (0..200).map(|at| format!("s{at:03}")).collect();
    rig.click(&mut stage, "Button", "Edit the path");
    stage.press("ctrl-a");
    stage.enter(&segments.join("/"));
    rig.press(&mut stage, "enter");
    let tree = stage.tree();
    let parts = tree.all("Button").filter(|part| {
        let name = &part.name;
        name.starts_with("Collection s") || name.starts_with("Document s")
    });
    let parts: Vec<&str> = parts.map(|part| part.name.as_str()).collect();
    assert_eq!(
        parts,
        [
            "Collection s194",
            "Document s195",
            "Collection s196",
            "Document s197",
            "Collection s198"
        ]
    );
    rig.click(&mut stage, "Button", "194 more parts of the path");
    rig.click(&mut stage, "MenuItem", "s000");
    rig.click(&mut stage, "MenuItem", "Open");
    assert_eq!(tabs(&mut stage).last().unwrap(), "s000");
}

#[test]
fn a_bar_with_less_room_lists_more_of_the_path_in_its_menu() {
    covers!(UI: "UX-027");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Edit the path");
    stage.press("ctrl-a");
    stage.enter("users/ada/a-collection-with-a-long-name");
    rig.press(&mut stage, "enter");
    let least = |stage: &mut Stage<AppView>| stage.node("Button", "Document ada").width();
    let whole = least(&mut stage);
    assert!(has(&mut stage, "Button", "Collection users"));
    rig.adapt(&mut stage, window(800.0, 900.0));
    assert!((least(&mut stage) - whole).abs() < 1.0, "it is not cut");
    assert!(!has(&mut stage, "Button", "Collection users"));
    // The field of the path has the whole line.
    rig.click(&mut stage, "Button", "Edit the path");
    for wide in [1_280.0, 800.0] {
        rig.adapt(&mut stage, window(wide, 900.0));
        let field = stage.node("TextInput", "Path in the database");
        assert!(field.width() > 500.0, "{wide}: {field}");
    }
    stage.press("escape");
    rig.click(&mut stage, "Button", "1 more part of the path");
    rig.click(&mut stage, "MenuItem", "users");
    rig.click(&mut stage, "MenuItem", "Open");
    assert_eq!(tabs(&mut stage).last().unwrap(), "users");
}

#[test]
fn a_tab_whose_connection_cannot_be_read_stays_and_says_so() {
    covers!(UI: "UX-024");
    let rig = stocked();
    let mut stage = rig.mount(first());
    let records = Table::new("records");
    let is_of = |family: &str, key: &[u8]| key.starts_with(family.as_bytes());
    let known: Vec<_> = rig
        .saved
        .kv
        .entries(records)
        .into_iter()
        .map(|it| it.0)
        .collect();
    let _ = rig.add_emulator("Damaged");
    rig.settle(&mut stage);
    let new = rig.saved.kv.entries(records).into_iter();
    let mut new = new.filter(|(key, _)| is_of("connections/", key) && !known.contains(key));
    let (key, mut value) = new.next().unwrap();
    rig.open_project(&mut stage, "Damaged");
    rig.click(&mut stage, "Button", "Home");
    rig.open_project(&mut stage, "Shop, live");
    drop(stage);
    *value.last_mut().unwrap() ^= 1;
    rig.saved.kv.tamper(records, key, value);

    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    let mut stage = again.mount_again(first());
    assert_eq!(tabs(&mut stage), ["Connection", "Shop, live"]);
    let tab = stage.node("Tab", "Connection");
    let unknown = "Its connection cannot be read, and its environment is not known";
    assert_eq!(tab.description, unknown);
    again.click(&mut stage, "Tab", "Connection");
    assert!(says(
        &mut stage,
        "The connection of this tab cannot be read"
    ));
    let access = "Environment not known · Cannot be read";
    assert!(has(&mut stage, "Label", access));
    assert!(has(
        &mut stage,
        "Status",
        "Cannot be read · Environment not known"
    ));
    pictures(&again, &mut stage, "tab-connection-unreadable", true);
}

#[test]
fn the_path_is_typed_copied_and_opened_in_parts() {
    covers!(UI: "UX-027", "UX-020", "UX-314");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Copy path");
    assert_eq!(stage.clipboard().as_deref(), Some("users"));
    // On a collection the ID of a document is typed next.
    rig.click(&mut stage, "Button", "Edit the path");
    stage.enter("ada");
    rig.press(&mut stage, "enter");
    assert_eq!(tabs(&mut stage).last().unwrap(), "ada");
    // The ID of a document is selected, so that another takes its place.
    rig.click(&mut stage, "Button", "Edit the path");
    stage.enter("berto");
    rig.press(&mut stage, "enter");
    assert_eq!(tabs(&mut stage).last().unwrap(), "berto");

    let part = stage.node("Button", "Collection users");
    stage.click_with(part.middle(), MouseButton::Right, Modifiers::none());
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Copy the path up to here");
    assert_eq!(stage.clipboard().as_deref(), Some("users"));
    let after = tabs(&mut stage).len().saturating_add(1);
    let part = stage.node("Button", "Collection users");
    stage.click_with(part.middle(), MouseButton::Left, Modifiers::control());
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage).len(), after, "a tab of its own");
    // With the keyboard the part has the same menu.
    rig.click(&mut stage, "Tab", "berto");
    for _ in 0..60 {
        if focused(&mut stage) == "Collection users" {
            break;
        }
        stage.press("tab");
    }
    stage.press("shift-f10");
    assert!(has(&mut stage, "MenuItem", "Open in a new tab"));
    stage.press("escape");
    assert_eq!(focused(&mut stage), "Collection users");
}

#[test]
fn a_tab_is_duplicated_renamed_and_named_by_itself_again() {
    covers!(UI: "UX-021", "UX-306", "UX-307");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.forget_sent();
    choose(&rig, &mut stage, "users", "Duplicate tab");
    assert_eq!(tabs(&mut stage), ["Shop, live", "users", "users"]);
    assert!(says(&mut stage, "Not loaded"));
    assert_eq!(asked(&rig), 0);

    choose(&rig, &mut stage, "users", "Rename tab…");
    assert_eq!(focused(&mut stage), "Title");
    // What is there is selected, and hostile text stays what it is.
    stage.enter("People\u{202e}gnp");
    rig.press(&mut stage, "enter");
    let named = tabs(&mut stage);
    assert!(
        named[1].starts_with("People") && !named[1].contains('\u{202e}'),
        "{named:?}"
    );
    choose(&rig, &mut stage, "People", "Use the automatic title");
    assert_eq!(tabs(&mut stage), ["Shop, live", "users", "users"]);

    let tab = stage.tree().starting("Tab", "users");
    assert_eq!(tab.description, "Shop, live · Production · Collection");
    // The palette offers the same for the tab in front.
    stage.press("secondary-k");
    stage.enter("rename tab");
    assert!(says(&mut stage, "Rename tab…"));
}

#[test]
fn tabs_are_dragged_to_another_place_and_listed_where_they_do_not_fit() {
    covers!(UI: "UX-021");
    let rig = stocked();
    let mut stage = rig.mount(first());
    for name in [
        "Shop, live",
        "Shop, staging",
        "Analytics",
        "On this machine",
    ] {
        rig.click(&mut stage, "Button", "Home");
        rig.open_project(&mut stage, name);
    }
    let [from, onto] = ["Shop, live", "Analytics"].map(|name| stage.node("Tab", name).middle());
    stage.drag(from, onto);
    rig.settle(&mut stage);
    let order = [
        "Shop, staging",
        "Analytics",
        "Shop, live",
        "On this machine",
    ];
    assert_eq!(tabs(&mut stage), order);
    assert!(!has(&mut stage, "Button", "All tabs"));
    stage.resize(360.0, 800.0);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "All tabs");
    let tree = stage.tree();
    let listed: Vec<&str> = tree
        .all("MenuItem")
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(
        listed[0],
        "Shop, staging · Shop, staging · Staging · read-only"
    );
    assert_eq!(listed.len(), 4);
    let item = stage.tree().starting("MenuItem", "Analytics");
    stage.click(&item);
    rig.settle(&mut stage);
    assert!(stage.tree().get("Tab", "Analytics").selected == Some(true));
}

#[test]
fn closed_tabs_are_listed_and_results_are_cleared() {
    covers!(UI: "UX-311", "UX-023");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Clear results");
    assert!(says(&mut stage, "Not loaded"));
    assert!(!has(&mut stage, "GridCell", "ada"));
    assert!(stage.node("Button", "Clear results").disabled);
    rig.click(&mut stage, "Button", "Back");
    assert_eq!(asked(&rig), 0, "neither reads anything");
    rig.click(&mut stage, "Button", "Forward");
    rig.press(&mut stage, "secondary-w");
    rig.click(&mut stage, "Button", "Menu");
    rig.click(&mut stage, "MenuItem", "Recently closed");
    rig.click(&mut stage, "MenuItem", "users · Shop, live · Production");
    assert!(says(&mut stage, "Not loaded"));
    assert_eq!(asked(&rig), 0);
    rig.click(&mut stage, "Button", "Load");
    assert_eq!(asked(&rig), 1);
    assert!(ids(&mut stage).contains(&"ada".to_owned()));
}

#[test]
fn a_tab_has_a_page_size_of_its_own_that_is_there_again() {
    covers!(UI: "FS-009", "UX-024", "UX-084");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.network.forget_sent();
    let ask = |rig: &Rig, stage: &mut Stage<AppView>| {
        rig.click(stage, "Button", "Actions for orders");
        rig.click(stage, "MenuItem", "Page size…");
    };
    ask(&rig, &mut stage);
    assert_eq!(focused(&mut stage), "Documents on a page");
    assert!(says(
        &mut stage,
        "From 10 to 1000. Leave it empty for the number in Settings, 50."
    ));
    stage.enter("9");
    rig.press(&mut stage, "enter");
    assert!(says(&mut stage, "Enter a whole number from 10 to 1000."));
    assert_eq!(focused(&mut stage), "Documents on a page");
    stage.press("secondary-a");
    stage.enter("12");
    rig.click(&mut stage, "Button", "Set the page size");
    assert!(!has(&mut stage, "Dialog", "Page size of orders"));
    assert_eq!(asked(&rig), 0, "nothing is read for it");
    rig.click(&mut stage, "Button", "Refresh");
    assert_eq!(ids(&mut stage).last().map(String::as_str), Some("0011"));

    drop(stage);

    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    again.network.firestore(crate::firestore::shop);
    let mut stage = again.mount(first());
    let tab = stage.tree().starting("Tab", "orders").clone();
    stage.click(&tab);
    again.settle(&mut stage);
    assert!(says(&mut stage, "up to 12 documents"));
    assert_eq!(asked(&again), 0);
    again.click(&mut stage, "Button", "Load");
    assert_eq!(ids(&mut stage).last().map(String::as_str), Some("0011"));
}

/// The orders in view, scrolled down by `by` with the wheel.
fn scrolled(stage: &mut Stage<AppView>, by: f32) -> Vec<String> {
    let at = stage.node("Grid", "Documents of orders").middle();
    stage.scroll(at, (0.0, -by));
    ids(stage)
}

#[test]
fn a_reopened_tab_scrolls_back_once_it_is_loaded() {
    covers!(UI: "UX-308");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let reopened = |rig: &Rig, stage: &mut Stage<AppView>| {
        rig.press(stage, "secondary-w");
        rig.press(stage, "secondary-shift-t");
        assert!(says(stage, "Not loaded"));
        rig.click(stage, "Button", "Load");
    };
    let there = scrolled(&mut stage, 400.0);
    assert!(!there.contains(&"0000".to_owned()), "{there:?}");
    rig.network.forget_sent();
    reopened(&rig, &mut stage);
    assert_eq!(asked(&rig), 1, "only its first page is read");
    assert_eq!(ids(&mut stage), there);

    // What was on the second page is not there: it goes as far as the first one reaches.
    rig.click(&mut stage, "Button", "Load more");
    let there = scrolled(&mut stage, 9_000.0);
    assert!(there.contains(&"0099".to_owned()), "{there:?}");
    reopened(&rig, &mut stage);
    assert_eq!(ids(&mut stage).last().map(String::as_str), Some("0049"));

    // The rows of a query that is run anew are read from the first one on.
    rig.press(&mut stage, "secondary-w");
    rig.click(&mut stage, "TreeItem", "orders");
    assert_eq!(ids(&mut stage)[0], "0000");
}

#[test]
fn a_reopened_tab_scrolls_back_in_every_view() {
    covers!(UI: "UX-308");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 500.0));
    collection(&rig, &mut stage, "orders");
    let first_of = |stage: &mut Stage<AppView>, role: &str| {
        let grid = stage.tree();
        let grid = grid.nodes.iter().find(|it| it.role == role).unwrap();
        let [left, top, ..] = grid.bounds.unwrap();
        let tree = stage.tree();
        let cells = ["GridCell", "ListItem"].map(|role| tree.all(role).collect::<Vec<_>>());
        let inside = |node: &&&Node| {
            let at = node.bounds.unwrap();
            at[0] >= left && at[3] > top + 1.0
        };
        let first = cells.iter().flatten().find(inside);
        first.map(|node| node.name.clone()).unwrap()
    };
    for (view, role) in [
        ("Cards", "List"),
        ("Tree", "TreeGrid"),
        ("JSON", "TreeGrid"),
    ] {
        let narrow = view == "Cards";
        stage.resize(if narrow { 480.0 } else { 1_280.0 }, 500.0);
        rig.settle(&mut stage);
        if !narrow {
            rig.click(&mut stage, "RadioButton", view);
        }
        let node = stage.tree();
        let node = node.nodes.iter().find(|node| node.role == role).unwrap();
        let top = first_of(&mut stage, role);
        stage.scroll(node.middle(), (0.0, -350.0));
        let there = first_of(&mut stage, role);
        assert_ne!(there, top, "{view}");
        rig.press(&mut stage, "secondary-w");
        rig.press(&mut stage, "secondary-shift-t");
        rig.click(&mut stage, "Button", "Load");
        assert_eq!(first_of(&mut stage, role), there, "{view}");
    }

    // The list of a database, which has no rows of one height.
    stage.resize(1_280.0, 330.0);
    rig.click(&mut stage, "TreeItem", DEFAULT);
    let row = |stage: &mut Stage<AppView>| stage.node("Button", "Collection users");
    let top = row(&mut stage);
    stage.scroll(top.middle(), (0.0, -40.0));
    let there = row(&mut stage);
    assert_ne!(there.bounds, top.bounds);
    rig.press(&mut stage, "secondary-w");
    rig.press(&mut stage, "secondary-shift-t");
    rig.click(&mut stage, "Button", "Load");
    assert_eq!(row(&mut stage).bounds, there.bounds);
}

#[test]
fn a_pane_is_split_and_resized_and_left_with_the_keys() {
    covers!(UI: "UX-022", "UX-310", "UX-120");
    let rig = stocked();
    let mut stage = halves(&rig);
    let [left, right] = ["Pane 1 of 2", "Pane 2 of 2"].map(|name| pane(&mut stage, name));
    assert!((left.width() - right.width()).abs() < 2.0);
    assert!(right.description.contains("in use"));
    // The second shows the same and has read nothing.
    assert_eq!(within(&mut stage, "Pane 2 of 2", "Button", "Load").len(), 1);
    assert_eq!(
        within(&mut stage, "Pane 1 of 2", "GridCell", "ada").len(),
        1
    );

    rig.press(&mut stage, "secondary-alt-]");
    assert!(
        pane(&mut stage, "Pane 1 of 2")
            .description
            .contains("in use")
    );
    assert!(
        !pane(&mut stage, "Pane 2 of 2")
            .description
            .contains("in use")
    );
    // Tab goes on from the pane that was gone to.
    stage.press("tab");
    let owner = stage.tree().focus_owner().cloned().unwrap();
    let tree = stage.tree();
    assert!(
        tree.is_inside(&owner, tree.get("Group", "Pane 1 of 2")),
        "{owner}"
    );
    // Whatever brings the focus into a pane, it is the one in use.
    let load = within(&mut stage, "Pane 2 of 2", "Button", "Edit the path")[0].clone();
    stage.click(&load);
    rig.settle(&mut stage);
    assert!(
        pane(&mut stage, "Pane 2 of 2")
            .description
            .contains("in use")
    );
    stage.press("escape");

    let name = "Between pane 1 and pane 2";
    let bar = stage.node("Splitter", name);
    let (x, y) = bar.middle();
    stage.drag((x, y), (x + 100.0, y));
    let dragged = pane(&mut stage, "Pane 1 of 2").width();
    assert!((dragged - left.width() - 100.0).abs() < 3.0);
    for _ in 0..200 {
        if focused(&mut stage) == name {
            break;
        }
        stage.press("tab");
    }
    assert_eq!(focused(&mut stage), name);
    rig.press(&mut stage, "left");
    assert!((dragged - pane(&mut stage, "Pane 1 of 2").width() - 8.0).abs() < 2.0);
    rig.press(&mut stage, "shift-left");
    assert!((dragged - pane(&mut stage, "Pane 1 of 2").width() - 72.0).abs() < 2.0);
    rig.press(&mut stage, "home");
    assert!((pane(&mut stage, "Pane 1 of 2").width() - 240.0).abs() < 2.0);
    assert_eq!(focused(&mut stage), name);
    // It says where it is, and between what.
    let bar = stage.node("Splitter", name);
    let (least, most) = bar.range.unwrap();
    let is_near = |one: f64, other: f64| (one - other).abs() < 1.0;
    assert!(is_near(bar.number.unwrap(), least) && is_near(least, 240.0));
    rig.press(&mut stage, "end");
    let bar = stage.node("Splitter", name);
    assert!(is_near(bar.number.unwrap(), most) && most > least, "{bar}");
    let other = pane(&mut stage, "Pane 2 of 2").width();
    assert!((other - 240.0).abs() < 2.0, "{other}");

    // The tab goes to the other pane, and the pane it leaves closes.
    rig.click(&mut stage, "Button", "Load");
    // As the toolkit reports the key: the sign that it writes with Shift, and no Shift.
    rig.press(&mut stage, "secondary-alt-}");
    assert!(!says(&mut stage, "Pane 1 of"));
    assert_eq!(tabs(&mut stage), ["Shop, live", "users", "users"]);
}

#[test]
fn the_pane_that_tab_goes_into_is_the_one_in_use() {
    covers!(UI: "UX-022", "UX-120");
    let rig = stocked();
    let mut stage = halves(&rig);
    let used = |stage: &mut Stage<AppView>, name: &str| {
        let there = pane(stage, name);
        there.description.contains("in use")
    };
    assert!(used(&mut stage, "Pane 2 of 2"));
    for _ in 0..60 {
        let tree = stage.tree();
        let owner = tree.focus_owner().unwrap();
        if tree.is_inside(owner, tree.get("Group", "Pane 1 of 2")) {
            break;
        }
        rig.press(&mut stage, "shift-tab");
    }
    assert!(used(&mut stage, "Pane 1 of 2"));
    assert!(!used(&mut stage, "Pane 2 of 2"));
}

#[test]
fn a_key_that_types_a_sign_in_a_field_is_no_shortcut_there() {
    covers!(UI: "UX-140", "UX-310");
    let rig = stocked();
    let mut stage = halves(&rig);
    let before = tabs(&mut stage);
    let edit = within(&mut stage, "Pane 2 of 2", "Button", "Edit the path")[0].clone();
    stage.click(&edit);
    rig.settle(&mut stage);
    // Where `}` is typed without Shift, AltGr with its key writes a grave accent.
    for preferred in [true, false] {
        stage.compose("ctrl-alt-}", "`", preferred);
        rig.settle(&mut stage);
        assert_eq!(tabs(&mut stage), before);
        assert!(says(&mut stage, "Pane 1 of"));
    }
    // A key that writes nothing is the shortcut there too, and any is where nothing is typed.
    rig.press(&mut stage, "secondary-alt-[");
    let first = pane(&mut stage, "Pane 1 of 2").description;
    assert!(first.contains("in use"), "{first}");
    stage.compose("ctrl-alt-]", "~", true);
    rig.settle(&mut stage);
    let second = pane(&mut stage, "Pane 2 of 2").description;
    assert!(second.contains("in use"), "{second}");
    // A shortcut with Ctrl or Command acts from a field, and types nothing in it.
    let path = within(
        &mut stage,
        "Pane 2 of 2",
        "TextInput",
        "Path in the database",
    )[0]
    .clone();
    stage.advance(std::time::Duration::from_secs(1));
    stage.click(&path);
    rig.settle(&mut stage);
    let typed = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let field = tree.focused().unwrap();
        (field.role.clone(), field.value.clone())
    };
    let before = typed(&mut stage);
    assert_eq!(before.0, "TextInput");
    let shown = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        tree.find("Navigation", "Navigator").is_some()
    };
    let was = shown(&mut stage);
    rig.press(&mut stage, "secondary-b");
    assert_ne!(shown(&mut stage), was);
    assert_eq!(typed(&mut stage), before);
}

#[test]
fn a_tab_is_dragged_into_another_pane() {
    covers!(UI: "UX-022");
    let rig = stocked();
    let mut stage = halves(&rig);
    let from = within(&mut stage, "Pane 1 of 2", "Tab", "Shop, live")[0].middle();
    let onto = within(&mut stage, "Pane 2 of 2", "Tab", "users")[0].middle();
    stage.drag(from, onto);
    rig.settle(&mut stage);
    assert_eq!(within(&mut stage, "Pane 1 of 2", "Tab", "").len(), 1);
    let second = within(&mut stage, "Pane 2 of 2", "Tab", "");
    let second: Vec<&str> = second.iter().map(|tab| tab.name.as_str()).collect();
    assert_eq!(second, ["Shop, live", "users"]);
    assert!(
        pane(&mut stage, "Pane 2 of 2")
            .description
            .contains("in use")
    );
}

#[test]
fn a_narrow_window_shows_one_pane_and_the_split_comes_back() {
    covers!(UI: "UX-022", "UX-040");
    let rig = stocked();
    let mut stage = halves(&rig);
    let edit = within(&mut stage, "Pane 2 of 2", "Button", "Edit the path")[0].clone();
    for _ in 0..200 {
        if stage
            .tree()
            .focused()
            .is_some_and(|node| node.id == edit.id)
        {
            break;
        }
        stage.press("tab");
    }
    assert_eq!(focused(&mut stage), "Edit the path");
    // The first is wide enough for two panes, and of the narrow class.
    for width in [560.0, 360.0] {
        stage.resize(width, 800.0);
        rig.settle(&mut stage);
        assert!(!says(&mut stage, "Pane 1 of"), "{width}");
        assert_eq!(focused(&mut stage), "Edit the path", "{width}");
    }
    assert_eq!(tabs(&mut stage), ["users", "Shop, live", "users"]);
    assert_eq!(stage.tree().all("Splitter").count(), 0);
    menu_of(&rig, &mut stage, "Tab", "users");
    let split = stage.node("MenuItem", "Split right");
    assert!(split.disabled && split.description.contains("one pane at a time"));
    stage.press("escape");
    stage.resize(1_920.0, 1_000.0);
    rig.settle(&mut stage);
    assert!(says(&mut stage, "Pane 2 of 2"));
    assert_eq!(focused(&mut stage), "Edit the path");
    let tree = stage.tree();
    let owner = tree.focus_owner().unwrap();
    assert!(tree.is_inside(owner, tree.get("Group", "Pane 2 of 2")));
}

#[test]
fn a_tab_that_was_just_split_keeps_the_focus_in_a_narrow_window() {
    covers!(UI: "UX-022", "UX-040", "UX-121");
    let rig = stocked();
    let mut stage = halves(&rig);
    let has_focus = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let node = tree.focused().expect("something has the focus");
        (node.role.clone(), node.name.clone())
    };
    let pane = (String::from("Group"), String::from("Pane 2 of 2"));
    assert_eq!(has_focus(&mut stage), pane);
    for width in [560.0, 360.0] {
        stage.resize(width, 800.0);
        rig.settle(&mut stage);
        assert_eq!(has_focus(&mut stage).1, "Workspace", "{width}");
    }
    stage.resize(1_920.0, 1_000.0);
    rig.settle(&mut stage);
    assert_eq!(has_focus(&mut stage), pane);
    // Tab goes on from there.
    stage.resize(360.0, 800.0);
    rig.settle(&mut stage);
    stage.press("tab");
    assert_eq!(has_focus(&mut stage), ("Tab".into(), "users".into()));
}

#[test]
fn a_tab_keeps_the_focus_in_the_strip_of_all_panes_and_when_the_strips_change() {
    covers!(UI: "UX-022", "UX-040", "UX-121");
    let rig = stocked();
    let mut stage = halves(&rig);
    rig.click(&mut stage, "TreeItem", "orders");
    let tab_in_focus = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let node = tree.focused().expect("nothing has the focus");
        assert_eq!(node.role, "Tab", "{node}");
        node.name.clone()
    };
    let goes_to = |stage: &mut Stage<AppView>, name: &str| {
        for _ in 0..200 {
            let tree = stage.tree();
            if tree
                .focused()
                .is_some_and(|it| it.role == "Tab" && it.name == name)
            {
                return;
            }
            stage.press("tab");
        }
        panic!("the tab {name} is not reached");
    };
    let all = ["Shop, live", "users", "orders"];
    goes_to(&mut stage, "orders");
    for width in [560.0, 360.0] {
        // The strip of the pane gives way to one for all, and the focus stays on the tab.
        stage.resize(width, 800.0);
        rig.settle(&mut stage);
        assert!(!says(&mut stage, "Pane 1 of"), "{width}");
        assert_eq!(tab_in_focus(&mut stage), "orders", "{width}");
        let order = tabs(&mut stage);
        assert_eq!(order.len(), all.len());
        let last = order.last().unwrap().clone();
        // Every tab is reached from the one before it, whichever pane it is of.
        rig.press(&mut stage, "home");
        for name in &order {
            assert_eq!(tab_in_focus(&mut stage), *name, "{width}");
            rig.press(&mut stage, "right");
        }
        rig.press(&mut stage, "end");
        assert_eq!(tab_in_focus(&mut stage), last, "{width}");
        while tab_in_focus(&mut stage) != "orders" {
            rig.press(&mut stage, "left");
        }
        stage.resize(1_920.0, 1_000.0);
        rig.settle(&mut stage);
        assert_eq!(tab_in_focus(&mut stage), "orders", "{width}");
        let tree = stage.tree();
        let owner = tree.focused().unwrap();
        assert!(tree.is_inside(owner, tree.get("Group", "Pane 2 of 2")));
    }
}

/// The tab that has the focus.
fn tab_in_focus(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let node = tree.focused().expect("nothing has the focus");
    assert_eq!(node.role, "Tab", "{node}");
    node.name.clone()
}

/// Chooses `offer` in the menu of the tab `tab`, with the keyboard alone.
pub fn choose_with_keys(rig: &Rig, stage: &mut Stage<AppView>, tab: &str, offer: &str) {
    rig.click(stage, "Tab", tab);
    rig.press(stage, "shift-f10");
    let word = offer.split(' ').next().unwrap_or(offer);
    for letter in word.to_lowercase().chars() {
        stage.press(&letter.to_string());
    }
    rig.press(stage, "enter");
}

#[test]
fn closing_a_tab_with_the_keyboard_keeps_the_focus_on_a_tab() {
    covers!(UI: "UX-121", "UX-021");
    let rig = furnished();
    let mut stage = rig.mount(first());
    for name in ["Shop, live", "Analytics", "On this machine"] {
        rig.click(&mut stage, "Button", "Home");
        rig.open_project(&mut stage, name);
    }
    choose_with_keys(&rig, &mut stage, "On this machine", "Close tab");
    assert_eq!(tabs(&mut stage), ["Shop, live", "Analytics"]);
    assert_eq!(tab_in_focus(&mut stage), "Analytics");
    rig.press(&mut stage, "secondary-w");
    assert_eq!(tabs(&mut stage), ["Shop, live"]);
    assert_eq!(tab_in_focus(&mut stage), "Shop, live");
    // The last tab of a second pane: the tab of the pane that takes its place.
    rig.press(&mut stage, "secondary-\\");
    assert!(says(&mut stage, "Pane 2 of 2"));
    let second = within(&mut stage, "Pane 2 of 2", "Tab", "Shop, live");
    stage.click(&second[0]);
    rig.press(&mut stage, "secondary-w");
    assert!(!says(&mut stage, "Pane 2 of 2"));
    assert_eq!(tab_in_focus(&mut stage), "Shop, live");
    // The last of all: Home, which is shown then.
    rig.press(&mut stage, "secondary-w");
    assert_eq!(focused(&mut stage), "Home");
}

#[test]
fn the_menu_of_a_tab_gives_the_focus_back_to_it() {
    covers!(UI: "UX-028", "UX-372");
    let rig = furnished();
    let mut stage = three_tabs(&rig);
    for key in ["shift-f10", "menu"] {
        rig.press(&mut stage, key);
        assert!(has(&mut stage, "MenuItem", "Close tab"), "{key}");
        rig.press(&mut stage, "escape");
        assert_eq!(stage.tree().all("MenuItem").count(), 0);
        assert_eq!(tab_in_focus(&mut stage), "On this machine", "{key}");
    }
}

/// What is told of a tab, its connection with the environment, is shown below it as well.
#[test]
fn a_tab_shows_its_connection_and_environment_under_the_pointer_and_with_the_focus() {
    covers!(UI: "UX-004", "UX-083");
    let rig = furnished();
    let mut stage = three_tabs(&rig);
    let tab = stage.node("Tab", "Shop, live");
    assert!(tab.description.contains("Production"), "{tab:?}");
    stage.point_at((900.0, 500.0));
    stage.advance(std::time::Duration::from_secs(1));
    let rest = stage.picture();
    let [left, _, _, bottom] = tab.bounds.unwrap();
    let shown = |picture: &image::RgbaImage| {
        let below = |(x, y, pixel): (u32, u32, &image::Rgba<u8>)| {
            let (across, down) = (f64::from(x), f64::from(y));
            let is_near = across > f64::from(left) && across < f64::from(left) + 300.0;
            is_near && down > f64::from(bottom) + 4.0 && rest.get_pixel(x, y) != pixel
        };
        picture.enumerate_pixels().filter(|it| below(*it)).count()
    };
    stage.hover(&tab);
    stage.advance(std::time::Duration::from_secs(1));
    assert!(shown(&stage.picture()) > 1_000, "on hover");
    stage.point_at((900.0, 500.0));
    stage.advance(std::time::Duration::from_secs(1));
    assert_eq!(shown(&stage.picture()), 0);
    // The same tab, reached with the keyboard.
    rig.press(&mut stage, "home");
    assert_eq!(tab_in_focus(&mut stage), "Shop, live");
    let with_focus = stage.picture();
    rig.press(&mut stage, "escape");
    assert!(stage.picture() != with_focus, "Escape puts it away");
    assert_eq!(tab_in_focus(&mut stage), "Shop, live");
}

/// Three projects, each in a tab, with the focus on the last tab.
fn three_tabs(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    for name in ["Shop, live", "Analytics", "On this machine"] {
        rig.click(&mut stage, "Button", "Home");
        rig.open_project(&mut stage, name);
    }
    rig.click(&mut stage, "Tab", "On this machine");
    stage
}

/// The focus goes to the next tab, which nobody asked to close.
#[test]
fn a_quick_second_delete_on_a_tab_does_not_close_the_one_that_has_the_focus_then() {
    covers!(UI: "UX-369", "UX-021");
    let rig = furnished();
    let mut stage = three_tabs(&rig);
    let half = Duration::from_millis(400);
    rig.press(&mut stage, "delete delete delete");
    assert_eq!(tabs(&mut stage), ["Shop, live", "Analytics"]);
    assert_eq!(tab_in_focus(&mut stage), "Analytics");
    // Each one that does nothing lets the time begin again.
    for _ in 0..3 {
        stage.advance(half);
        rig.press(&mut stage, "delete");
        assert_eq!(tabs(&mut stage), ["Shop, live", "Analytics"]);
    }
    stage.advance(Duration::from_millis(600));
    rig.press(&mut stage, "delete");
    assert_eq!(tabs(&mut stage), ["Shop, live"]);
    // Another key, also one that brings the focus back, tells that the next one is meant.
    for between in ["right left", "tab shift-tab", "escape", "a"] {
        let rig = furnished();
        let mut stage = three_tabs(&rig);
        rig.press(&mut stage, "delete delete");
        assert_eq!(tabs(&mut stage), ["Shop, live", "Analytics"]);
        rig.press(&mut stage, between);
        assert_eq!(tab_in_focus(&mut stage), "Analytics", "{between}");
        rig.press(&mut stage, "delete");
        assert_eq!(tabs(&mut stage), ["Shop, live"], "{between}");
    }
    // So does a press of the pointer.
    let rig = furnished();
    let mut stage = three_tabs(&rig);
    rig.press(&mut stage, "delete");
    stage.click_on("Tab", "Analytics");
    stage.press("delete");
    assert_eq!(tabs(&mut stage), ["Shop, live"]);
    // One that is held closes one.
    let rig = furnished();
    let mut stage = three_tabs(&rig);
    stage.hold("delete");
    for _ in 0..20 {
        stage.advance(Duration::from_millis(50));
        stage.repeat("delete");
    }
    stage.let_go("delete");
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage), ["Shop, live", "Analytics"]);
    // The shortcut closes the tab in front, one for each press.
    let rig = furnished();
    let mut stage = three_tabs(&rig);
    rig.press(&mut stage, "secondary-w secondary-w");
    assert_eq!(tabs(&mut stage), ["Shop, live"]);
}

/// The question whether to drop what is not saved gives the focus back to what went with the tab.
#[test]
fn a_tab_closed_by_an_answer_leaves_the_focus_on_the_tab_shown_then() {
    covers!(UI: "UX-021", "UX-365", "UX-372");
    for (from, answer) in [
        ("tab", "Discard the changes"),
        ("field", "Discard the changes"),
        ("tab", "Save"),
        ("field", "Save"),
    ] {
        let rig = stocked();
        let mut stage = rig.mount(window(1_280.0, 1_600.0));
        collection(&rig, &mut stage, "users");
        menu_of(&rig, &mut stage, "GridCell", "ada");
        rig.click(&mut stage, "MenuItem", "Open in a new tab");
        let tab = stage.tree().starting("Tab", "ada");
        stage.click(&tab);
        rig.settle(&mut stage);
        rig.click(&mut stage, "Button", "Edit");
        types(&rig, &mut stage, "name", "Value", "Mine");
        if from == "tab" {
            let tab = stage.tree().starting("Tab", "ada");
            stage.click(&tab);
            rig.settle(&mut stage);
        }
        rig.press(&mut stage, "secondary-w");
        assert!(says(&mut stage, "Leave changes that are not saved?"));
        rig.click(&mut stage, "Button", answer);
        if has(&mut stage, "Button", "Save") {
            // What is written is asked for as ever.
            rig.click(&mut stage, "Button", "Save");
        }
        assert!(
            !tabs(&mut stage).iter().any(|name| name.starts_with("ada")),
            "{from}, {answer}"
        );
        assert_eq!(tab_in_focus(&mut stage), "users", "{from}, {answer}");
    }
}

#[test]
fn a_fifth_pane_and_one_too_small_are_refused_with_the_reason() {
    covers!(UI: "UX-022", "UX-083");
    let rig = stocked();
    let mut stage = halves(&rig);
    for _ in 0..2 {
        // The navigator has a splitter too.
        let count = stage.tree().all("Splitter").count();
        let name = format!("Pane {count} of {count}");
        let tab = within(&mut stage, &name, "Tab", "users")[0].middle();
        stage.click_with(tab, MouseButton::Right, Modifiers::none());
        rig.settle(&mut stage);
        rig.click(&mut stage, "MenuItem", "Split below");
    }
    let tab = within(&mut stage, "Pane 4 of 4", "Tab", "users")[0].middle();
    stage.click_with(tab, MouseButton::Right, Modifiers::none());
    rig.settle(&mut stage);
    let split = stage.node("MenuItem", "Split below");
    assert!(split.disabled && split.description.contains("four panes"));
}

#[test]
fn a_pane_too_low_is_not_split_below_and_says_so() {
    covers!(UI: "UX-022", "UX-083");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    rig.adapt(&mut stage, window(1_920.0, 340.0));
    menu_of(&rig, &mut stage, "Tab", "users");
    let [below, right] = ["Split below", "Split right"].map(|it| stage.node("MenuItem", it));
    assert!(below.disabled && !right.disabled);
    let why = "There is no room for another pane.";
    assert!(below.description.contains(why), "{}", below.description);
}

#[test]
fn a_document_that_two_panes_show_is_edited_in_one() {
    covers!(UI: "UX-022", "UX-365");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    rig.press(&mut stage, "secondary-\\");
    rig.click(&mut stage, "Button", "Load");
    click_in(&rig, &mut stage, "Pane 2 of 2", "Button", "Edit");
    types(&rig, &mut stage, "age", "Value", "37");
    assert_eq!(
        within(&mut stage, "Pane 2 of 2", "Button", "Save…").len(),
        1
    );
    assert!(within(&mut stage, "Pane 1 of 2", "Button", "Save…").is_empty());
    assert!(says(&mut stage, "ada is being edited in another pane"));
    let marked = |stage: &mut Stage<AppView>, pane: &str| {
        within(stage, pane, "Tab", "ada")[0]
            .description
            .contains("unsaved changes")
    };
    // Both are marked: either shows the edit when the other is not in view.
    assert!(marked(&mut stage, "Pane 2 of 2") && marked(&mut stage, "Pane 1 of 2"));

    // The tab that holds the edit asks first; the other goes without a question.
    click_in(
        &rig,
        &mut stage,
        "Pane 1 of 2",
        "Button",
        "Go to the editor",
    );
    assert!(
        pane(&mut stage, "Pane 2 of 2")
            .description
            .contains("in use")
    );
    rig.press(&mut stage, "secondary-w");
    assert!(says(&mut stage, "Leave changes that are not saved?"));
    rig.click(&mut stage, "Button", "Stay");
    assert!(marked(&mut stage, "Pane 2 of 2"));
    rig.press(&mut stage, "secondary-alt-]");
    rig.press(&mut stage, "secondary-w");
    assert!(!says(&mut stage, "Leave changes that are not saved?"));
}

#[test]
fn another_connection_takes_everything_of_the_old_one_away() {
    covers!(UI: "UX-309", "UX-365");
    let rig = stocked();
    let mut stage = crate::editing::editing(&rig, "ada");
    types(&rig, &mut stage, "age", "Value", "37");
    choose(&rig, &mut stage, "users", "Change connection…");
    let tree = stage.tree();
    let rows: Vec<String> = tree
        .all("Button")
        .filter(|row| row.name.contains(" · ") && row.name.contains(", demo"))
        .map(|row| row.name.clone())
        .collect();
    assert!(rows.len() >= 2, "{rows:?}");
    let local = rows.iter().find(|name| name.contains("Local")).unwrap();
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", local);
    assert!(says(&mut stage, "Leave changes that are not saved?"));
    rig.click(&mut stage, "Button", "Discard the changes");
    assert_eq!(
        asked(&rig),
        0,
        "nothing is asked for before the user loads it"
    );
    assert!(!is_unsaved(&mut stage, "users"));
    assert!(says(&mut stage, "Not loaded"));
    assert!(!has(&mut stage, "GridCell", "ada") && !says(&mut stage, "Ada Example"));
    let tab = stage.tree().starting("Tab", "users");
    assert!(tab.description.contains("Local"), "{}", tab.description);
    assert!(says(&mut stage, "Local · Read and write"));
}

#[test]
fn an_unknown_database_offers_those_of_the_connection() {
    covers!(UI: "UX-309");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", "reports");
    choose(&rig, &mut stage, "reports", "Change connection…");
    let tree = stage.tree();
    let local = tree
        .all("Button")
        .find(|row| row.name.starts_with("On this machine · "))
        .unwrap()
        .clone();
    rig.network.forget_sent();
    stage.click(&local);
    rig.settle(&mut stage);
    assert!(says(&mut stage, "not known to have the database reports"));
    rig.click(&mut stage, "Button", DEFAULT);
    assert!(!says(&mut stage, "not known to have the database"));
    assert!(says(&mut stage, "Not loaded"));
    assert_eq!(asked(&rig), 0);
}

#[test]
fn the_tabs_and_panes_are_there_again_and_read_nothing() {
    covers!(UI: "UX-024", "UX-307");
    let rig = stocked();
    let mut stage = halves(&rig);
    choose(&rig, &mut stage, "Shop, live", "Pin tab");
    let tab = within(&mut stage, "Pane 2 of 2", "Tab", "users")[0].middle();
    stage.click_with(tab, MouseButton::Right, Modifiers::none());
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Rename tab…");
    stage.enter("Everybody");
    rig.press(&mut stage, "enter");
    drop(stage);

    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    again.network.firestore(crate::firestore::shop);
    let mut stage = again.mount(window(1_920.0, 1_000.0));
    assert_eq!(tabs(&mut stage), ["Shop, live", "users", "Everybody"]);
    assert!(says(
        &mut stage,
        "Shop, live · Production · Overview · pinned"
    ));
    assert_eq!(
        within(&mut stage, "Pane 2 of 2", "Tab", "Everybody").len(),
        1
    );
    assert_eq!(asked(&again), 0);
    assert!(says(&mut stage, "up to 50 documents"));
    click_in(&again, &mut stage, "Pane 1 of 2", "Tab", "users");
    assert_eq!(asked(&again), 0, "looking at a tab reads nothing");
    click_in(&again, &mut stage, "Pane 1 of 2", "Button", "Load");
    assert_eq!(asked(&again), 1, "only the tab that was loaded");
    assert_eq!(within(&mut stage, "Pane 2 of 2", "Button", "Load").len(), 1);
}

#[test]
fn tabs_that_cannot_be_shown_or_read_say_so() {
    covers!(UI: "UX-024", "UX-306");
    let rig = stocked();
    let shop = rig.connections();
    let shop = shop.iter().find(|it| it.name == "Shop, live").unwrap();
    let tab = |tab_type: &str, path: &str, title: Option<&str>| Tab {
        connection: shop.id.clone(),
        database: Some(String::from("(default)")),
        service: Service::Firestore,
        tab_type: tab_type.to_owned(),
        path: path.to_owned(),
        page_size: None,
        query: None,
        view: None,
        saved_view: None,
        title: title.map(ToOwned::to_owned),
        pinned: false,
    };
    let tabs = vec![
        tab("later.type", "somewhere", Some("Later")),
        tab("firestore.collection", "a//../\u{202e}b", None),
    ];
    let session = SessionView {
        panes: Panes::Pane { tabs },
        focused: None,
    };
    let _ = rig.call::<Save>(SaveParams { session });
    let mut stage = rig.mount_again(first());
    assert_eq!(tabs_of(&mut stage), 2);
    rig.click(&mut stage, "Tab", "Later");
    assert!(says(&mut stage, "This version cannot show the tab"));
    for name in stage.tree().all("Tab").map(|tab| tab.name.clone()) {
        assert!(!name.contains('\u{202e}'), "{name:?}");
    }
    assert_eq!(asked(&rig), 0);
    pictures(&rig, &mut stage, "tab-of-later", true);
    drop(stage);

    let records = Table::new("records");
    let mut damaged = Vec::new();
    for (key, mut value) in rig.saved.kv.entries(records) {
        if key.starts_with(b"workspace_session/") {
            *value.last_mut().unwrap() ^= 1;
            damaged.push(key.clone());
            rig.saved.kv.tamper(records, key, value);
        }
    }
    assert_eq!(damaged.len(), 1);
    let mut stage = rig.mount_again(first());
    assert!(says(&mut stage, "The tabs of last time could not be read"));
    assert!(says(&mut stage, "workspace_session.unreadable"));
    assert_eq!(tabs_of(&mut stage), 0);
    pictures(&rig, &mut stage, "session-unreadable", true);
    rig.click(&mut stage, "Button", "Open Settings, Data");
    assert!(has(&mut stage, "Button", "Clear tabs and panes"));
}

/// A window whose tabs of the last time the store did not give.
pub fn without_tabs(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    drop(stage);
    let mut stage = rig.mount_waiting(first());
    let is_read = |stage: &mut Stage<AppView>| {
        stage.change(|view, _, _| matches!(view.front().connections.load(), Some(Load::Ready(_))))
    };
    for _ in 0..50 {
        if is_read(&mut stage) {
            break;
        }
        rig.spawner.run_until_stalled();
        stage.settle();
    }
    assert_eq!(tabs_of(&mut stage), 0, "they were read before");
    let faults = rig.saved.kv.faults();
    for _ in 0..SESSION_TRIES {
        let busy = Error::new(Category::Internal, error_code!("test.disk_busy"));
        faults.fail_next(FakeKvStore::GET, busy);
    }
    for _ in 0..SESSION_TRIES {
        assert!(!says(&mut stage, "could not be read"));
        rig.follow(&mut stage);
        rig.clock.advance(SESSION_PAUSE);
    }
    rig.follow(&mut stage);
    assert_eq!(faults.pending(), 0);
    assert!(says(&mut stage, "test.disk_busy"));
    stage
}

#[test]
fn tabs_that_the_store_did_not_give_are_asked_for_again() {
    covers!(UI: "UX-024");
    let rig = stocked();
    let mut stage = without_tabs(&rig);
    pictures(&rig, &mut stage, "session-unanswered", true);
    rig.click(&mut stage, "Button", "Try again");
    assert_eq!(tabs(&mut stage), ["Shop, live", "users"]);
    assert!(!says(&mut stage, "test.disk_busy"));
}

/// A tab of the last time whose query the store did not give.
pub fn without_its_query(rig: &Rig) -> Stage<AppView> {
    let mut stage = building(rig);
    condition(rig, &mut stage, "name", "==", "Ada");
    run(rig, &mut stage);
    drop(stage);
    let mut stage = rig.mount_waiting(first());
    for _ in 0..50 {
        if tabs_of(&mut stage) > 0 {
            break;
        }
        rig.spawner.run_until_stalled();
        stage.settle();
    }
    assert!(says(&mut stage, "Its query is being read"));
    let faults = rig.saved.kv.faults();
    for _ in 0..SESSION_TRIES {
        assert!(!says(&mut stage, "could not be read"));
        let busy = Error::new(Category::Internal, error_code!("test.disk_busy"));
        faults.fail_next(FakeKvStore::GET, busy);
        rig.follow(&mut stage);
        assert_eq!(faults.pending(), 0);
        rig.clock.advance(SESSION_PAUSE);
    }
    rig.settle(&mut stage);
    let _ = asked(rig);
    stage
}

#[test]
fn a_tab_whose_query_was_not_given_can_ask_for_it_again() {
    covers!(UI: "UX-024");
    let rig = stocked();
    let mut stage = without_its_query(&rig);
    assert!(says(&mut stage, "Its query could not be read"));
    assert!(says(&mut stage, "test.disk_busy"));
    assert!(!stage.node("Button", "Load").disabled);
    pictures(&rig, &mut stage, "tab-query-unread", true);
    rig.click(&mut stage, "Button", "Try again");
    assert!(says(&mut stage, "Loading it runs its query again"));
    assert!(!says(&mut stage, "test.disk_busy"));
    assert_eq!(asked(&rig), 0);
}

#[test]
fn a_pane_chosen_in_a_menu_or_the_palette_stays_the_one_in_use() {
    covers!(UI: "UX-310", "UX-121");
    let rig = stocked();
    let mut stage = halves(&rig);
    rig.click(&mut stage, "Button", "Load");
    let used = |stage: &mut Stage<AppView>, name: &str| {
        let used = pane(stage, name).description.contains("in use");
        let tree = stage.tree();
        used && tree
            .focus_owner()
            .is_some_and(|owner| tree.is_inside(owner, tree.get("Group", name)))
    };
    // The focus is on a row of the second pane, where the menu and the palette leave it.
    click_in(&rig, &mut stage, "Pane 2 of 2", "GridCell", "ada");
    assert!(used(&mut stage, "Pane 2 of 2"));
    stage.press("secondary-k");
    stage.enter("go to the next pane");
    rig.press(&mut stage, "enter");
    stage.press("tab");
    assert!(used(&mut stage, "Pane 1 of 2"));

    let tab = within(&mut stage, "Pane 1 of 2", "Tab", "users")[0].middle();
    stage.click_with(tab, MouseButton::Right, Modifiers::none());
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Go to the next pane");
    // What had the focus in that pane has it again.
    assert!(used(&mut stage, "Pane 2 of 2"));
    assert!(
        focused(&mut stage).starts_with("ada"),
        "{}",
        focused(&mut stage)
    );
}

#[test]
fn a_middle_click_opens_a_tab_of_its_own() {
    covers!(UI: "UX-020", "UX-305");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let item = stage.node("TreeItem", "orders");
    stage.click_with(item.middle(), MouseButton::Middle, Modifiers::none());
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage), ["Shop, live", "users", "orders"]);
    // One that is open already comes to the front.
    rig.click(&mut stage, "TreeItem", "users");
    assert_eq!(tabs(&mut stage).len(), 3);
    assert_eq!(stage.node("Tab", "users").selected, Some(true));
    rig.click(&mut stage, "TreeItem", "teams");
    assert_eq!(tabs(&mut stage), ["Shop, live", "teams", "orders"]);
}

#[test]
fn panes_speak_and_are_walked_in_every_window() {
    covers!(UI: "UX-044", "UX-121");
    let rig = stocked();
    let mut stage = halves(&rig);
    // Both tables have a cell that the keys act on; only the focused one says so.
    rig.click(&mut stage, "Button", "Load");
    for width in [360.0, 800.0, 1_280.0, 1_920.0] {
        let setup = window(width, 900.0);
        rig.adapt(&mut stage, setup);
        rig.settle(&mut stage);
        is_sound("panes", setup, &mut stage);
        is_walked("panes", width, &mut stage);
    }
}

#[test]
fn pictures_of_panes() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = halves(&rig);
    rig.click(&mut stage, "Button", "Load");
    select(&rig, &mut stage, "ada", Modifiers::none());
    pictures(&rig, &mut stage, "panes", false);
    rig.adapt(&mut stage, window(1_920.0, 1_000.0));
    rig.settle(&mut stage);
    for name in ["Pane 2 of 2", "Pane 1 of 3"] {
        let tab = within(&mut stage, name, "Tab", "users")[0].middle();
        stage.click_with(tab, MouseButton::Right, Modifiers::none());
        rig.settle(&mut stage);
        rig.click(&mut stage, "MenuItem", "Split below");
    }
    pictures(&rig, &mut stage, "panes-four", false);
}

#[test]
fn pictures_of_an_edit_in_another_pane() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    rig.press(&mut stage, "secondary-\\");
    rig.click(&mut stage, "Button", "Load");
    click_in(&rig, &mut stage, "Pane 2 of 2", "Button", "Edit");
    types(&rig, &mut stage, "age", "Value", "37");
    rig.press(&mut stage, "secondary-alt-[");
    pictures(&rig, &mut stage, "panes-edit-elsewhere", false);
}

#[test]
fn pictures_of_the_tabs_that_were_closed() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    rig.open_project(&mut stage, "Shop, staging");
    rig.click(&mut stage, "Button", "Home");
    collection(&rig, &mut stage, "users");
    for id in ids(&mut stage) {
        menu_of(&rig, &mut stage, "GridCell", &id);
        rig.click(&mut stage, "MenuItem", "Open in a new tab");
        rig.click(&mut stage, "Tab", "users");
    }
    for name in ["chidi", "Shop, staging", "ghost"] {
        rig.click(&mut stage, "Tab", name);
        rig.press(&mut stage, "secondary-w");
    }
    rig.click(&mut stage, "Tab", "users");
    rig.click(&mut stage, "Button", "Menu");
    rig.click(&mut stage, "MenuItem", "Recently closed");
    pictures(&rig, &mut stage, "tabs-closed", false);
}

#[test]
fn pictures_of_more_tabs_than_fit() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "orders");
    for id in ids(&mut stage).into_iter().take(18) {
        menu_of(&rig, &mut stage, "GridCell", &id);
        rig.click(&mut stage, "MenuItem", "Open in a new tab");
        rig.click(&mut stage, "Tab", "orders");
    }
    rig.click(&mut stage, "Button", "All tabs");
    pictures(&rig, &mut stage, "tabs-all", false);
}

#[test]
fn pictures_of_what_is_asked_of_a_tab() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "Tab", "users");
    pictures(&rig, &mut stage, "tab-menu", true);
    rig.click(&mut stage, "MenuItem", "Rename tab…");
    pictures(&rig, &mut stage, "tab-rename", true);
    stage.press("escape");
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", "Page size…");
    stage.enter("5");
    rig.press(&mut stage, "enter");
    pictures(&rig, &mut stage, "tab-page-size", true);
    stage.press("escape");
    rig.adapt(&mut stage, first());
    choose(&rig, &mut stage, "users", "Change connection…");
    pictures(&rig, &mut stage, "tab-connection", false);
    stage.press("escape");
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Edit the path");
    stage.enter("__x__");
    rig.press(&mut stage, "enter");
    pictures(&rig, &mut stage, "path-refused", false);
}

#[test]
fn pictures_of_an_unknown_database() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", "reports");
    choose(&rig, &mut stage, "reports", "Change connection…");
    let local = stage.tree().starting("Button", "On this machine · ");
    stage.click(&local);
    rig.settle(&mut stage);
    pictures(&rig, &mut stage, "tab-unknown-database", true);
}

/// A tab whose connection can no longer be read keeps its tag, its mark and what is in it, and
/// says why nothing can be read or saved.
#[test]
fn a_tab_keeps_its_tag_and_its_edit_while_its_connection_cannot_be_read() {
    covers!(UI: "UX-004", "UX-005", "UX-365");
    for (whole, why) in [
        (true, "Your saved connections could not be read."),
        (false, "The connection cannot be read, or it is not saved"),
    ] {
        let rig = stocked();
        let mut stage = editing(&rig, "ada");
        types(&rig, &mut stage, "age", "Value", "37");
        assert!(!says(&mut stage, why));
        stage.change(|view, _, cx| view.lose_connections(whole, cx));
        rig.settle(&mut stage);
        assert!(says(&mut stage, why), "{whole}");
        let tab = stage.tree().starting("Tab", "users");
        for part in [
            "Shop, live",
            "Production",
            "cannot be read",
            "unsaved changes",
        ] {
            assert!(tab.description.contains(part), "{}", tab.description);
        }
        let access = "Production · Cannot be read";
        assert!(has(&mut stage, "Label", access));
        let status = stage.tree().starting("Status", "Cannot be read").name;
        assert!(status.contains("Shop, live · Production"), "{status}");
        assert!(!has(&mut stage, "Button", "Test connection"));
        // What was typed is there, and a save of it says why it is not made.
        assert!(has(&mut stage, "GridCell", "ada"));
        let field = part(&mut stage, "age", "TextInput", "Value");
        assert_eq!(field.value, "37");
        rig.network.forget_sent();
        rig.press(&mut stage, "ctrl-s");
        assert!(says(&mut stage, "Nothing was saved."));
        assert!(rig.network.sent().is_empty());
        assert!(is_unsaved(&mut stage, "users"));
        if !whole {
            rig.click(&mut stage, "Button", "Dismiss");
            pictures(&rig, &mut stage, "tab-connection-lost", false);
        }
    }
}

/// While the saved data is not open nothing is known of what may be changed, and neither bar says
/// that something may.
#[test]
fn the_bars_claim_nothing_while_the_saved_data_is_not_open() {
    covers!(UI: "UX-004", "UX-005");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    assert!(has(&mut stage, "Label", "Production · Read and write"));
    stage.change(|view, _, cx| view.close_connections(cx));
    let tree = stage.tree();
    let claims = ["Read and write", "Read-only", "Online", "Cannot be read"];
    for claim in claims {
        let mut said = tree.nodes.iter();
        assert!(!said.any(|it| it.name.contains(claim)), "{claim}");
    }
    assert!(tree.find("Label", "Production").is_some());
    assert!(
        tree.starting("Status", "Not known now")
            .name
            .contains("Shop, live")
    );
    rig.looks(&mut stage);
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Label", "Production · Read and write"));
}

/// The colour of a connection is beside the tag of its environment, on each of its tabs, and
/// said there; a tab of another connection has none of it.
#[test]
fn the_tabs_of_a_connection_show_its_colour_beside_its_environment() {
    covers!(UI: "CON-112", "UX-306");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let described = |stage: &mut Stage<AppView>| -> Vec<String> {
        let tree = stage.tree();
        tree.all("Tab").map(|tab| tab.description.clone()).collect()
    };
    let before = described(&mut stage);
    assert!(before.len() > 1 && before.iter().all(|it| !it.contains("colour")));
    changed(&rig, "Shop, live", &serde_json::json!({"colour": 3}));
    rig.settle(&mut stage);
    let name = firecraft_ui_core::app::front::editing::colour_name(3);
    let after = described(&mut stage);
    for (before, after) in before.iter().zip(&after) {
        assert_eq!(*after, format!("{before}, colour {name}"));
    }
    pictures(&rig, &mut stage, "tabs-with-colour", true);
    rig.adapt(&mut stage, first());
    // Its switcher shows the same.
    let button = stage.tree().starting("Button", "Shop, live · ");
    stage.click(&button);
    rig.settle(&mut stage);
    assert!(says(&mut stage, &format!("colour {name}")));
    assert!(
        says(&mut stage, "Production"),
        "it stands for no environment"
    );
}
