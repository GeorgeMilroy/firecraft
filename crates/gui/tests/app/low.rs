//! When a low window leaves something out of the bars, and when the menu of the tab offers it: at
//! every scale, and as the buttons would (UX-042).

use firecraft_gui::app::AppView;
use firecraft_gui::components::drawn;
use firecraft_ports::fakes::FakeFileSource;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use gpui::Modifiers;
use serde_json::{Map, Value, json};

use crate::firestore::{DEFAULT, collection, menu_of, says, select, stocked};
use crate::library::{older, to_file};
use crate::pictures::first;
use crate::querying::{building, condition, run, types};
use crate::rig::{Rig, window};
use crate::say::has;
use crate::several::{asks_where, confirm};

/// The smallest window, where the bar of a tab is one line.
const SMALLEST: (f32, f32) = (360.0, 320.0);

/// The collection `id` in the smallest window, shown as `view`.
fn low(rig: &Rig, id: &str, view: &str) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, id);
    rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
    offered(rig, &mut stage, id, &["View as"]);
    rig.click(&mut stage, "MenuItemRadio", view);
    stage
}

/// Opens the menu of the tab `of` and in it the menus of `items`, one in the other.
fn offered(rig: &Rig, stage: &mut Stage<AppView>, of: &str, items: &[&str]) {
    rig.click(stage, "Button", &format!("Actions for {of}"));
    for item in items {
        rig.click(stage, "MenuItem", item);
    }
}

/// What the menu of the tab `of` says of `item`, which it offers; none where it does not.
fn offer(rig: &Rig, stage: &mut Stage<AppView>, of: &str, item: &str) -> Option<Node> {
    offered(rig, stage, of, &[]);
    let found = stage.tree().find("MenuItem", item).cloned();
    rig.press(stage, "escape");
    found
}

#[test]
fn a_window_is_low_by_its_height_at_the_scale_in_force() {
    covers!(UI: "UX-042", "UX-068");
    for (percent, heights) in [
        (100, [(479.0, true), (480.0, false)]),
        (150, [(700.0, true), (940.0, false)]),
        (200, [(940.0, true), (970.0, false)]),
    ] {
        let rig = stocked();
        rig.set("appearance.scale_percent", percent);
        let mut stage = rig.mount(window(2_600.0, 1_000.0));
        collection(&rig, &mut stage, "orders");
        for (height, is_low) in heights {
            rig.adapt(&mut stage, window(1_280.0, height));
            let offers = has(&mut stage, "Button", "Load more");
            assert_eq!(offers, !is_low, "{percent} %, {height}");
        }
    }
}

/// Each panel loads what is next in it. Only the first is what the tab shows, and where the panels
/// stand beside each other each has its own line.
#[test]
fn the_menu_loads_more_only_where_no_panel_does() {
    covers!(UI: "UX-042");
    let more = "Load more";
    let rig = stocked();
    let mut stage = low(&rig, "users", "Table");
    // Everything is loaded.
    assert!(offer(&rig, &mut stage, "users", more).is_none());
    let mut stage = low(&rig, "orders", "Table");
    assert!(offer(&rig, &mut stage, "orders", more).is_some());
    let mut stage = low(&rig, "orders", "Panels");
    assert!(offer(&rig, &mut stage, "orders", more).is_some());
    rig.adapt(&mut stage, window(1_280.0, SMALLEST.1));
    assert!(offer(&rig, &mut stage, "orders", more).is_none());
    rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
    let row = stage.tree().starting("GridCell", "0000");
    stage.click(&row);
    rig.press(&mut stage, "right");
    assert!(has(&mut stage, "Button", "Back to orders"));
    assert!(offer(&rig, &mut stage, "orders", more).is_none());
}

#[test]
fn the_menu_loads_nothing_while_a_page_is_read() {
    covers!(UI: "UX-042");
    let rig = stocked();
    let mut stage = low(&rig, "orders", "Table");
    offered(&rig, &mut stage, "orders", &["Load more"]);
    let both = ["Load more", "Previous page"];
    for item in both {
        let item = offer(&rig, &mut stage, "orders", item).unwrap();
        assert!(!item.disabled, "{item}");
    }
    rig.network.gate.hold();
    offered(&rig, &mut stage, "orders", &["Load more"]);
    for item in both {
        let item = offer(&rig, &mut stage, "orders", item).unwrap();
        assert!(item.disabled, "{item}");
        assert_eq!(item.description, "A page is being read.");
    }
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(says(&mut stage, "130 documents, all loaded"));
}

#[test]
fn the_menu_marks_the_json_that_is_shown() {
    covers!(UI: "UX-042", "UX-111");
    let rig = stocked();
    let mut stage = low(&rig, "users", "JSON");
    for (on, other) in [("Typed", "Plain"), ("Plain", "Typed")] {
        offered(&rig, &mut stage, "users", &["JSON as"]);
        let is_on = |stage: &mut Stage<AppView>, name| stage.node("MenuItemRadio", name).toggled;
        assert_eq!(is_on(&mut stage, on).as_deref(), Some("True"));
        assert_eq!(is_on(&mut stage, other).as_deref(), Some("False"));
        rig.click(&mut stage, "MenuItemRadio", other);
        assert!(says(&mut stage, &format!("{other} JSON")));
    }
}

#[test]
fn the_menu_refuses_what_the_line_over_json_refuses() {
    covers!(UI: "UX-042", "UX-111", "SEC-061");
    let refused = |id: &str, item: &str| {
        let rig = stocked();
        rig.network.firestore(|firestore| {
            let text = json!({"stringValue": "x".repeat(1_000)});
            let fields: Map<String, Value> = (0..600)
                .map(|at| (format!("field{at:03}"), text.clone()))
                .collect();
            for name in ["a", "b"] {
                firestore.put(
                    DEFAULT,
                    &format!("large/{name}"),
                    Value::Object(fields.clone()),
                );
            }
            // This version cannot read it.
            let unread = json!({"heldField": {"heldType": "heldText"}});
            firestore.put(DEFAULT, "teams/held", unread);
        });
        let mut stage = low(&rig, id, "JSON");
        let found = offer(&rig, &mut stage, id, item).unwrap();
        assert_eq!(found.disabled, !found.description.is_empty(), "{found}");
        // It says the same as the button in a higher window.
        rig.adapt(&mut stage, first());
        let button = stage.node("Button", item);
        assert_eq!(button.disabled, found.disabled, "{id}: {item}");
        assert_eq!(button.description, found.description, "{id}: {item}");
        found.disabled
    };
    for item in ["Fold all", "Unfold all"] {
        assert!(refused("large", item), "{item}");
        assert!(!refused("teams", item), "{item}");
    }
    assert!(refused("teams", "Copy all"));
    assert!(!refused("large", "Copy all"));
}

/// Under a deeper panel the line of the tab goes only where it has nothing more to say.
#[test]
fn a_deeper_panel_leaves_the_line_of_a_tab_that_reads_or_is_partial() {
    covers!(UI: "UX-042", "FS-045");
    let goes_deeper = |rig: &Rig, stage: &mut Stage<AppView>| {
        let ada = stage.tree().starting("GridCell", "ada");
        stage.click(&ada);
        rig.press(stage, "right");
        assert!(has(stage, "Button", "Back to users"));
    };
    let rig = stocked();
    let mut stage = low(&rig, "users", "Panels");
    goes_deeper(&rig, &mut stage);
    assert!(!says(&mut stage, "7 documents"));
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    assert!(says(&mut stage, "7 documents"));
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(!says(&mut stage, "7 documents"));

    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add field");
    types(&rig, &mut stage, "name");
    run(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Query");
    rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
    offered(&rig, &mut stage, "users", &["View as"]);
    rig.click(&mut stage, "MenuItemRadio", "Panels");
    goes_deeper(&rig, &mut stage);
    assert!(says(&mut stage, "Partial documents"));
}

#[test]
fn the_menu_of_a_result_filters_only_rows_that_are_there() {
    covers!(UI: "UX-042");
    for (people, is_offered) in [(true, true), (false, false)] {
        let rig = if people {
            crate::several::peopled()
        } else {
            stocked()
        };
        let mut stage = rig.mount(first());
        let of = if people { "users" } else { "teams" };
        collection(&rig, &mut stage, of);
        rig.click(&mut stage, "Button", "Query");
        older(&rig, &mut stage);
        asks_where(&rig, &mut stage);
        confirm(&rig, &mut stage);
        rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
        let filter = offer(&rig, &mut stage, "the result", "Filter loaded rows");
        assert_eq!(filter.is_some(), is_offered, "{of}");
        // In a higher window the line under the rows has the button.
        rig.adapt(&mut stage, window(SMALLEST.0, 700.0));
        let filter = offer(&rig, &mut stage, "the result", "Filter loaded rows");
        assert!(filter.is_none(), "{of}");
    }
}

#[test]
fn a_low_document_leaves_out_the_name_of_its_database() {
    covers!(UI: "UX-042", "PRD-009");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let words = "In the database (default)";
    rig.adapt(&mut stage, window(SMALLEST.0, 760.0));
    // The path of a collection has room for it.
    assert!(!says(&mut stage, words));
    rig.adapt(&mut stage, first());
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    for (size, is_said) in [
        ((SMALLEST.0, 760.0), true),
        ((SMALLEST.0, SMALLEST.1), false),
        ((1_280.0, 760.0), false),
    ] {
        rig.adapt(&mut stage, window(size.0, size.1));
        assert_eq!(says(&mut stage, words), is_said, "{size:?}");
    }
}

/// Under both of them there was no room for a single document.
#[test]
fn a_low_narrow_window_unfolds_the_query_or_the_filter_and_not_both() {
    covers!(UI: "UX-042", "UX-121");
    let has_room = |stage: &mut Stage<AppView>, least: f32| {
        let list = stage.node("List", "Documents of users");
        assert!(list.height() >= least, "{list}");
    };
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Filter loaded rows");
    types(&rig, &mut stage, "a");
    assert_eq!(unfolded(&mut stage), [true, true]);
    // The one with the focus stays when the window gets low, and what was typed in it.
    rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
    assert_eq!(unfolded(&mut stage), [false, true]);
    types(&rig, &mut stage, "d");
    let search = stage.tree().starting("TextInput", "Search the loaded rows");
    assert_eq!(search.value, "ad");
    assert_eq!(stage.rings().len(), 1);
    has_room(&mut stage, 48.0);
    // Unfolding one folds the other, wherever the focus is.
    offered(&rig, &mut stage, "users", &["Edit the query"]);
    assert_eq!(unfolded(&mut stage), [true, false]);
    // The line that says that the rows are filtered stands there too.
    has_room(&mut stage, 20.0);
    offered(&rig, &mut stage, "users", &["Filter loaded rows"]);
    assert_eq!(unfolded(&mut stage), [false, true]);
    // The focus is in what was unfolded.
    types(&rig, &mut stage, "a");
    let search = stage.tree().starting("TextInput", "Search the loaded rows");
    assert_eq!(search.value.len(), 3);
    // So it is where the focus comes back to the filter.
    rig.press(&mut stage, "secondary-k");
    stage.enter("Edit the query");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    assert_eq!(unfolded(&mut stage), [true, false]);
    // With room for both nothing is folded, and without the focus in the filter the query stays.
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Edit the filter");
    rig.click(&mut stage, "Tab", "users");
    assert_eq!(unfolded(&mut stage), [true, true]);
    rig.adapt(&mut stage, window(SMALLEST.0, 900.0));
    assert_eq!(unfolded(&mut stage), [true, true]);
    rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
    assert_eq!(unfolded(&mut stage), [true, false]);
}

/// With the bar over them and the notes under that, the conditions had no height at all.
#[test]
fn a_condition_of_the_filter_is_seen_whole_in_the_smallest_window_while_it_is_edited() {
    covers!(UI: "UX-042", "UX-121", "FS-053");
    /// The place of the condition that has the focus, all of which is in view, if one has it.
    #[track_caller]
    fn edited(stage: &mut Stage<AppView>) -> Option<usize> {
        let tree = stage.tree();
        let owner = tree.focus_owner().unwrap().clone();
        assert_eq!(stage.rings().len(), 1, "{owner}");
        let filter = tree.get("Form", "Filter of the loaded rows");
        let [_, top, _, bottom] = filter.bounds.unwrap();
        let end = tree.get("ContentInfo", "Status bar").bounds.unwrap()[1];
        assert!(bottom <= end, "{filter}");
        let at = (1..=3).find(|at| {
            let one = tree.find("Group", &format!("Condition {at}"));
            one.is_some_and(|one| tree.is_inside(&owner, one))
        })?;
        let one = tree.get("Group", &format!("Condition {at}"));
        let [_, from, _, to] = one.bounds.unwrap();
        let is_whole = from >= top && to <= bottom;
        assert!(is_whole, "{owner}: {one} in {filter}");
        Some(at)
    }
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    condition(&rig, &mut stage, "age", ">=", "30");
    condition(&rig, &mut stage, "name", "==", "Ada");
    rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
    let mut stops = Vec::new();
    for key in ["shift-tab", "tab"] {
        for _ in 0..14 {
            rig.press(&mut stage, key);
            stops.extend(edited(&mut stage));
        }
    }
    let of = |at| stops.iter().filter(|stop| **stop == at).count();
    assert!(of(1) >= 6 && of(2) >= 6, "{stops:?}");
    // One is added and written with the keys alone.
    for _ in 0..60 {
        let tree = stage.tree();
        if tree
            .focus_owner()
            .is_some_and(|it| it.name == "Add condition")
        {
            break;
        }
        rig.press(&mut stage, "tab");
    }
    rig.press(&mut stage, "enter");
    assert_eq!(edited(&mut stage), Some(3));
    types(&rig, &mut stage, "active");
    assert_eq!(edited(&mut stage), Some(3));
    stage.matches("smallest-filter-light-360");
}

/// There is less room than a condition of the query needs, so the control that has the focus is
/// what is seen.
#[test]
fn each_control_of_a_condition_of_the_query_is_seen_in_the_smallest_window() {
    covers!(UI: "UX-042", "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "age", ">=", "30");
    rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
    let mut names = Vec::new();
    for _ in 0..10 {
        rig.press(&mut stage, "shift-tab");
        let tree = stage.tree();
        let owner = tree.focus_owner().unwrap().clone();
        assert_eq!(stage.rings().len(), 1, "{owner}");
        if tree.is_inside(&owner, tree.get("Group", "Condition 1")) {
            names.push(owner.name);
        }
    }
    assert!(names.len() >= 2, "{names:?}");
    for _ in 0..12 {
        rig.press(&mut stage, "tab");
        let owner = stage.tree().focus_owner().unwrap().clone();
        assert_eq!(stage.rings().len(), 1, "{owner}");
        names.push(owner.name);
    }
    assert!(names.iter().any(|name| name == "Value"), "{names:?}");
}

/// Whether the query and the filter of the loaded rows are unfolded.
fn unfolded(stage: &mut Stage<AppView>) -> [bool; 2] {
    let tree = stage.tree();
    ["Query", "Filter of the loaded rows"].map(|name| tree.find("Form", name).is_some())
}

/// Chooses `command` in the command palette, with the keys alone.
fn commands(rig: &Rig, stage: &mut Stage<AppView>, command: &str) {
    rig.press(stage, "secondary-k");
    types(rig, stage, command);
    rig.press(stage, "enter");
}

/// What is brought to the query wins over the filter, whose search has the focus: else neither the
/// query nor why it is refused is seen.
#[test]
fn a_query_that_comes_from_elsewhere_is_seen_in_place_of_the_filter() {
    covers!(UI: "UX-042", "UX-121", "FS-210");
    let query = r#"{"structuredQuery": {
        "from": [{"collectionId": "users"}],
        "where": {"fieldFilter": {"field": {"fieldPath": "age"}, "op": "GREATER_THAN",
            "value": {"integerValue": "30"}}}}}"#;
    let refusal = "What was pasted is not a query";
    for (from, text) in [
        ("Paste a query", query),
        ("Paste a query", "not a query"),
        ("Open a query from a file", ""),
        ("~age", ""),
    ] {
        let rig = stocked();
        let mut stage = building(&rig);
        older(&rig, &mut stage);
        let saved = to_file(&rig, &mut stage);
        run(&rig, &mut stage);
        rig.click(&mut stage, "Button", "Clear");
        rig.click(&mut stage, "Button", "Query");
        rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
        offered(&rig, &mut stage, "users", &["Filter loaded rows"]);
        types(&rig, &mut stage, "a");
        assert_eq!(unfolded(&mut stage), [false, true]);
        stage.set_clipboard(text);
        let file = FakeFileSource::new("ages.json", saved);
        rig.picker.choose_files(vec![file]);
        commands(&rig, &mut stage, from);
        assert_eq!(unfolded(&mut stage), [true, false], "{from}: {text}");
        let tree = stage.tree();
        let form = tree.get("Form", "Query");
        let owner = tree.focus_owner().unwrap();
        assert!(
            owner.id == form.id || tree.is_inside(owner, form),
            "{from}: {owner}"
        );
        let is_refused = text == "not a query";
        assert_eq!(has(&mut stage, "TextInput", "Value"), !is_refused, "{from}");
        assert_eq!(says(&mut stage, refusal), is_refused);
        if is_refused {
            let tree = stage.tree();
            let end = tree.get("ContentInfo", "Status bar").bounds.unwrap()[1];
            let mut nodes = tree.nodes.iter();
            let said = nodes.find(|it| it.name.contains(refusal)).unwrap();
            let [_, top, _, bottom] = said.bounds.unwrap();
            assert!(top > 0.0 && bottom <= end, "{said}");
        }
        // The next key goes on in the query.
        rig.press(&mut stage, "tab");
        assert_eq!(unfolded(&mut stage), [true, false], "{from}");
        assert_eq!(stage.rings().len(), 1, "{from}");
        // What was typed in the filter is kept.
        offered(&rig, &mut stage, "users", &["Filter loaded rows"]);
        let search = stage.tree().starting("TextInput", "Search the loaded rows");
        assert_eq!(search.value, "a");
    }
}

/// Over the documents there may be no room for one of them, where nobody saw what the keys act on.
#[test]
fn what_is_unfolded_folds_when_a_key_leads_to_the_documents_in_the_smallest_window() {
    covers!(UI: "UX-042", "UX-121", "UX-390");
    for view in ["Cards", "Table", "Tree", "Panels"] {
        let rig = stocked();
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "users");
        for part in ["Query", "Filter loaded rows"] {
            rig.click(&mut stage, "Button", part);
            condition(&rig, &mut stage, "name", "!=", "x");
            rig.click(&mut stage, "Button", part);
        }
        rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
        match view {
            "Cards" => {}
            "Table" => offered(&rig, &mut stage, "users", &["Show as table"]),
            _ => {
                offered(&rig, &mut stage, "users", &["View as"]);
                rig.click(&mut stage, "MenuItemRadio", view);
            }
        }
        for part in ["Edit the query", "Filter loaded rows"] {
            // Beside other panels it says what it is of.
            let of = if view == "Panels" { " of users" } else { "" };
            let item = format!("{part}{of}");
            for key in ["tab", "shift-tab", "f6", "shift-f6"] {
                if unfolded(&mut stage) == [false, false] {
                    offered(&rig, &mut stage, "users", &[&item]);
                }
                assert_ne!(unfolded(&mut stage), [false, false], "{view}, {item}");
                leads_to_documents(&rig, &mut stage, key, &format!("{view}, {item}"));
            }
        }
    }
}

/// Presses `key` until the focus is in the documents, which is where what is unfolded folds. What
/// has the focus is seen all the while.
#[track_caller]
fn leads_to_documents(rig: &Rig, stage: &mut Stage<AppView>, key: &str, of: &str) {
    let documents = ["List", "Grid", "GridCell", "TreeGrid", "ListItem"];
    let mut is_there = false;
    for _ in 0..60 {
        rig.press(stage, key);
        let owner = stage.tree().focus_owner().unwrap().clone();
        assert_eq!(stage.rings().len(), 1, "{of}, {key}: {owner}");
        is_there = documents.contains(&owner.role.as_str());
        assert_eq!(unfolded(stage) == [false, false], is_there, "{owner}");
        if is_there {
            break;
        }
    }
    // A key between the areas may come back to the filter, which is in the area of the documents.
    if !is_there && key.ends_with("f6") {
        return;
    }
    assert!(is_there, "{of}, {key}");
    for key in ["down", "down", "down", "up"] {
        rig.press(stage, key);
        assert_eq!(stage.rings().len(), 1, "{of}: {key}");
    }
}

/// A press on a row that is still in view opens nothing else, and the rows stay under the pointer.
/// Nor does a key that leads away from them fold anything.
#[test]
fn a_press_on_a_row_folds_nothing_that_is_unfolded() {
    covers!(UI: "UX-042");
    let rig = stocked();
    let mut stage = low(&rig, "users", "Table");
    offered(&rig, &mut stage, "users", &["Show as table"]);
    offered(&rig, &mut stage, "users", &["Filter loaded rows"]);
    let is_in_rows = |stage: &mut Stage<AppView>| {
        let owner = stage.tree().focus_owner().unwrap().clone();
        ["Grid", "GridCell", "ColumnHeader"].contains(&owner.role.as_str())
    };
    let presses = |stage: &mut Stage<AppView>| {
        let header = stage.tree().starting("ColumnHeader", "ID");
        stage.click(&header);
        rig.settle(stage);
        assert_eq!(unfolded(stage), [false, true]);
        assert!(is_in_rows(stage));
    };
    for key in ["shift-tab", "tab", "f6", "secondary-k", "secondary-f"] {
        presses(&mut stage);
        rig.press(&mut stage, key);
        assert_eq!(unfolded(&mut stage), [false, true], "{key}");
        assert!(!is_in_rows(&mut stage), "{key}");
        // The palette has one around its field and one around the entry that the keys act on.
        assert!(!stage.rings().is_empty(), "{key}");
        if key == "secondary-k" {
            rig.press(&mut stage, "escape");
            // The focus is in the rows again, by a key.
            assert_eq!(unfolded(&mut stage), [false, false]);
            offered(&rig, &mut stage, "users", &["Filter loaded rows"]);
        }
    }
    rig.press(&mut stage, "escape");
    assert_eq!(unfolded(&mut stage), [false, false]);
    offered(&rig, &mut stage, "users", &["Filter loaded rows"]);
    presses(&mut stage);
    rig.press(&mut stage, "down");
    assert_eq!(unfolded(&mut stage), [false, false]);
    assert_eq!(stage.rings().len(), 1);
}

/// The key that leads to another pane draws the window before it does so, with the focus in the
/// rows of the first one, and the focus is in the documents of the other pane right after.
#[test]
fn a_key_that_leads_to_another_pane_folds_nothing_in_the_one_that_it_leaves() {
    covers!(UI: "UX-042", "UX-310");
    let [one, two] = ["Pane 1 of 2", "Pane 2 of 2"];
    let within = |stage: &mut Stage<AppView>, pane: &str, role: &str, name: &str| {
        let tree = stage.tree();
        let outer = tree.get("Group", pane);
        let mut nodes = tree.nodes.iter().filter(|node| tree.is_inside(node, outer));
        nodes
            .find(|node| node.role == role && node.name.starts_with(name))
            .cloned()
    };
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.press(&mut stage, "secondary-\\");
    rig.adapt(&mut stage, window(1_000.0, 400.0));
    let press = |stage: &mut Stage<AppView>, pane: &str, role: &str, name: &str| {
        let node = within(stage, pane, role, name);
        stage.click(&node.unwrap_or_else(|| panic!("{pane}: {role} {name}")));
        rig.settle(stage);
    };
    press(&mut stage, two, "Button", "Load");
    // A press on a card would open its document.
    for pane in [one, two] {
        press(&mut stage, pane, "Button", "Actions for users");
        rig.click(&mut stage, "MenuItem", "Show as table");
    }
    press(&mut stage, two, "GridCell", "ada");
    press(&mut stage, one, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", "Filter loaded rows");
    press(&mut stage, one, "GridCell", "ada");
    let has_filter = |stage: &mut Stage<AppView>| {
        let filter = within(stage, one, "Form", "Filter of the loaded rows");
        filter.is_some()
    };
    assert!(has_filter(&mut stage));
    rig.press(&mut stage, "secondary-alt-]");
    let tree = stage.tree();
    let owner = tree.focus_owner().unwrap();
    assert!(tree.is_inside(owner, tree.get("Group", two)), "{owner}");
    assert!(has_filter(&mut stage));
    // A key that stays in its documents folds it.
    press(&mut stage, one, "GridCell", "ada");
    rig.press(&mut stage, "down");
    assert!(!has_filter(&mut stage));
}

/// With all of its words the line left the table no row, and Tab came to it without a ring.
#[test]
fn the_line_of_a_cell_out_of_view_leaves_rows_to_the_smallest_window() {
    covers!(UI: "UX-042", "UX-105", "UX-121");
    let rig = stocked();
    let mut stage = low(&rig, "orders", "Table");
    offered(&rig, &mut stage, "orders", &["Show as table"]);
    let cell = stage.tree().starting("GridCell", "0000");
    stage.click(&cell);
    rig.press(&mut stage, "right enter");
    types(&rig, &mut stage, "77");
    rig.press(&mut stage, "secondary-f");
    stage.enter("0045");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter escape");
    let mut met = Vec::new();
    for _ in 0..30 {
        rig.press(&mut stage, "tab");
        let owner = stage.tree().focus_owner().unwrap().clone();
        assert_eq!(stage.rings().len(), 1, "{owner}");
        met.push(owner.role);
    }
    assert!(met.iter().any(|role| role == "Grid"), "{met:?}");
    let back = stage.node("Button", "Go on editing 0000");
    let said = "You are editing number of 0000, whose cell is not in view.";
    assert_eq!(back.description, said);
    rig.click(&mut stage, "Button", "Go on editing 0000");
    assert!(has(&mut stage, "Group", "number of 0000"));
}

/// The last column is wider than what the smallest window has beside the one that stays.
#[test]
fn every_cell_of_a_row_has_a_whole_ring_in_the_smallest_window() {
    covers!(UI: "UX-042", "UX-121");
    let rig = stocked();
    let mut stage = low(&rig, "users", "Table");
    offered(&rig, &mut stage, "users", &["Show as table"]);
    let cell = stage.tree().starting("GridCell", "ada");
    stage.click(&cell);
    let mut keys = vec!["end", "home"];
    keys.extend(["right"; 12]);
    keys.extend(["left"; 12]);
    keys.extend(["up", "end", "home"]);
    for key in keys {
        rig.press(&mut stage, key);
        let on = stage.tree().focused().cloned().unwrap();
        let rings = stage.rings();
        let [ring] = rings.as_slice() else {
            panic!("{key}: {on} has {rings:?}");
        };
        let [left, _, right, _] = on.bounds.unwrap();
        assert!(
            ring[0] >= left - 1.0 && ring[2] <= right + 1.0,
            "{key}: {on} {ring:?}"
        );
    }
}

/// The key that chooses it left the focus in the rows, which would fold the filter again.
#[test]
fn a_condition_that_a_key_adds_to_the_filter_of_a_result_is_seen_in_a_low_window() {
    covers!(UI: "UX-042", "UX-205");
    let rig = crate::several::peopled();
    let mut stage = crate::several::result(&rig);
    rig.adapt(&mut stage, window(SMALLEST.0, SMALLEST.1));
    menu_of(&rig, &mut stage, "ColumnHeader", "ID");
    let tree = stage.tree();
    let mut items = tree.all("MenuItem");
    let before = items.position(|item| item.name == "Filter by this column");
    for _ in 0..=before.unwrap() {
        rig.press(&mut stage, "down");
    }
    rig.press(&mut stage, "enter");
    assert_eq!(unfolded(&mut stage), [false, true]);
    rig.press(&mut stage, "tab");
    assert_eq!(unfolded(&mut stage), [false, true]);
    assert_eq!(stage.rings().len(), 1);
}

/// Under the line of the filter the smallest window has less room than a card needs.
#[test]
fn a_card_that_is_higher_than_the_list_is_seen_from_its_title_on_and_the_ring_is_around_the_list() {
    covers!(UI: "UX-042", "UX-043", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    condition(&rig, &mut stage, "name", "!=", "x");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    rig.adapt(&mut stage, window(SMALLEST.0, 700.0));
    for _ in 0..60 {
        let owner = stage.tree().focus_owner().cloned();
        if owner.is_some_and(|it| ["List", "ListItem"].contains(&it.role.as_str())) {
            break;
        }
        rig.press(&mut stage, "tab");
    }
    for (height, is_cut) in [(700.0, false), (SMALLEST.1, true)] {
        rig.adapt(&mut stage, window(SMALLEST.0, height));
        for name in ["berto", "chidi", "dana"] {
            rig.press(&mut stage, "down");
            let rings = stage.rings();
            let [[_, top, _, bottom]] = rings.as_slice() else {
                panic!("{height}, {name}: {rings:?}");
            };
            // Nor is there one that is cut off.
            stage.change(|_, window, _| window.refresh());
            let drawn = stage.change(|_, _, cx| drawn::take(cx));
            let first = drawn.first().unwrap().ring;
            let is_one = drawn.iter().all(|it| it.ring == first);
            assert!(is_one, "{height}, {name}: {drawn:?}");
            let tree = stage.tree();
            let [_, from, _, to] = tree.starting("ListItem", name).bounds.unwrap();
            assert!(from >= top - 8.0, "{height}, {name}: {from} {top}");
            assert_eq!(to > bottom + 8.0, is_cut, "{height}, {name}: {to} {bottom}");
        }
        if is_cut {
            stage.matches("smallest-card-light-360");
        }
        rig.press(&mut stage, "home");
    }
}
