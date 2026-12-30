//! When a low window leaves something out of the bars, and when the menu of the tab offers it: at
//! every scale, and as the buttons would (UX-042).

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use gpui::Modifiers;
use serde_json::{Map, Value, json};

use crate::firestore::{DEFAULT, collection, says, select, stocked};
use crate::library::older;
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
    let (query, filter) = (("Form", "Query"), ("Form", "Filter of the loaded rows"));
    let unfolded = |stage: &mut Stage<AppView>| {
        [query, filter].map(|(role, name)| stage.tree().find(role, name).is_some())
    };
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
