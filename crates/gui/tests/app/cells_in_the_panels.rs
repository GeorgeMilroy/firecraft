//! Values edited in their cells of the tables and the trees of the panels (UX-214), as in those of
//! the tab: one edit of the document, saved after its question and against the version that was read.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use serde_json::{Value, json};

use crate::below::{deep, on};
use crate::cells::open;
use crate::changing::{act, undo};
use crate::editing::{held, is_unsaved, others_set, part};
use crate::firestore::{DEFAULT, menu_of};
use crate::guarded::mark;
use crate::menus::closes;
use crate::panel_views::{along, cells_in, shows, wide};
use crate::panels::{choose, drawn, heads, in_use};
use crate::querying::last;
use crate::rig::{Rig, window};
use crate::say::{assert_says, fill, has, says};
use crate::shell::is_sound;

const ORDER: &str = "users/ada/orders/o-03";

fn types(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    stage.press("ctrl-a");
    stage.enter(text);
    rig.settle(stage);
}

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let node = tree.focused().map(|node| node.name.clone());
    node.unwrap_or_default()
}

/// The panel that has the focus in it; empty when none has.
fn focused_panel(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let mut panels = tree.all("Group").filter(|it| it.name.starts_with("Panel "));
    let owner = tree.focus_owner();
    let panel = owner.and_then(|owner| panels.find(|it| tree.is_inside(owner, it)));
    let name = panel.map(|it| it.name.rsplit(": ").next().unwrap().to_owned());
    name.unwrap_or_default()
}

fn total(rig: &Rig) -> Value {
    held(rig, ORDER).unwrap().get("total").unwrap().clone()
}

/// The orders of ada as a table, with the total of the third being edited.
fn editing(rig: &Rig) -> Stage<AppView> {
    let mut stage = along(rig, &["ada", "orders"], PanelView::Table);
    open(rig, &mut stage, "3");
    assert!(has(&mut stage, "Group", "total of o-03"));
    stage
}

#[test]
fn a_value_is_edited_in_its_cell_of_a_table_in_a_panel() {
    covers!(UI: "FS-095", "UX-105");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    let cell = stage.tree().starting("GridCell", "3").clone();
    stage.click(&cell);
    for start in ["enter", "f2"] {
        rig.press(&mut stage, start);
        let field = part(&mut stage, "total of o-03", "TextInput", "Value");
        assert_eq!(field.value, "3", "{start}");
        assert_eq!(focused(&mut stage), "Value");
        types(&rig, &mut stage, "7.5");
        assert!(is_unsaved(&mut stage, "users"));
        rig.press(&mut stage, "escape");
        assert!(!has(&mut stage, "Group", "total of o-03"));
        assert!(!is_unsaved(&mut stage, "users"));
        assert_eq!(focused(&mut stage), "3.0");
        assert_eq!(in_use(&mut stage), "orders");
    }
    assert_eq!(rig.network.commits(), 0);
    rig.press(&mut stage, "enter");
    // It lies over its cell.
    let editor = stage.node("Group", "total of o-03").bounds.unwrap();
    let at = cell.bounds.unwrap();
    assert!((editor[0] - at[0]).abs() < 2.0, "{editor:?} {at:?}");
    types(&rig, &mut stage, "7.5");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Dialog", "Save o-03?"));
    assert!(has(&mut stage, "ListItem", "Changed: total"));
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(total(&rig), json!({"doubleValue": 7.5}));
    assert_eq!(rig.network.commits(), 1);
    assert_eq!(focused(&mut stage), "7.5", "the focus returns");
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    undo(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Undo the change");
    assert_eq!(total(&rig)["doubleValue"].as_f64(), Some(3.0));
    let shown = cells_in(&mut stage, "Documents of users/ada/orders");
    assert!(!shown.contains(&"7.5".to_owned()), "{shown:?}");
}

/// Two collections hold a document of the same ID: the one that is shown is the one that is written.
#[test]
fn the_document_of_the_panel_is_written_and_no_other_of_its_id() {
    covers!(UI: "FS-095");
    let rig = deep();
    rig.network.firestore(|firestore| {
        for path in ["users/o-03", "orders/o-03", "users/berto/orders/o-03"] {
            let fields = json!({"total": {"doubleValue": 100.0}});
            firestore.put(DEFAULT, path, fields);
        }
    });
    let mut stage = editing(&rig);
    types(&rig, &mut stage, "7.5");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(total(&rig), json!({"doubleValue": 7.5}));
    for path in ["users/o-03", "orders/o-03", "users/berto/orders/o-03"] {
        let there = held(&rig, path).unwrap();
        assert_eq!(
            there["total"]["doubleValue"].as_f64(),
            Some(100.0),
            "{path}"
        );
    }
}

#[test]
fn a_value_is_edited_in_the_tree_of_a_panel() {
    covers!(UI: "UX-211", "UX-105");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    on(&rig, &mut stage, "o-03", "right");
    on(&rig, &mut stage, "total", "enter");
    let field = part(&mut stage, "total of o-03", "TextInput", "Value");
    assert_eq!(field.value, "3");
    types(&rig, &mut stage, "7.5");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(total(&rig), json!({"doubleValue": 7.5}));
    assert_eq!(focused(&mut stage), "7.5");
    // In the tree of one document, also in a map, and from the menu.
    shows(&rig, &mut stage, 1, PanelView::Tree);
    on(&rig, &mut stage, "address", "right");
    act(&rig, &mut stage, "city", "Edit the value");
    assert!(has(&mut stage, "Group", "address.city of ada"));
    types(&rig, &mut stage, "Porto");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Save");
    let ada = held(&rig, "users/ada").unwrap();
    let city = &ada["address"]["mapValue"]["fields"]["city"];
    assert_eq!(*city, json!({"stringValue": "Porto"}));
    let shown = cells_in(&mut stage, "Tree of ada");
    assert!(shown.contains(&"Porto".to_owned()), "{shown:?}");
    // And in that of the map alone.
    act(&rig, &mut stage, "address", "Show in the next panel");
    shows(&rig, &mut stage, 1, PanelView::List);
    shows(&rig, &mut stage, 2, PanelView::Tree);
    act(&rig, &mut stage, "city", "Edit the value");
    types(&rig, &mut stage, "Faro");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Save");
    let ada = held(&rig, "users/ada").unwrap();
    let city = &ada["address"]["mapValue"]["fields"]["city"];
    assert_eq!(*city, json!({"stringValue": "Faro"}));
    assert_eq!(rig.network.commits(), 3);
}

#[test]
fn what_others_wrote_meanwhile_is_not_overwritten_from_a_panel() {
    covers!(UI: "FS-095", "UX-211");
    let rig = deep();
    for view in [PanelView::Table, PanelView::Tree] {
        let mut stage = along(&rig, &["ada", "orders"], view);
        if view == PanelView::Tree {
            on(&rig, &mut stage, "o-03", "right");
            on(&rig, &mut stage, "total", "enter");
        } else {
            open(&rig, &mut stage, "3");
        }
        types(&rig, &mut stage, "7.5");
        let theirs = json!({"total": {"integerValue": "9"}});
        others_set(&rig, ORDER, &theirs);
        rig.press(&mut stage, "enter");
        rig.click(&mut stage, "Button", "Save");
        let said = "o-03 changed while you edited it";
        assert!(has(&mut stage, "Dialog", said), "{view:?}");
        assert_eq!(total(&rig), theirs["total"]);
        let before = json!({"total": {"doubleValue": 3.0}});
        others_set(&rig, ORDER, &before);
    }
}

#[test]
fn a_read_only_database_is_not_written_from_a_panel() {
    covers!(UI: "FS-095", "UX-211");
    let rig = deep();
    for view in [PanelView::Table, PanelView::Tree] {
        mark(&rig, false);
        let mut stage = along(&rig, &["ada", "orders"], view);
        let cell = if view == PanelView::Tree {
            on(&rig, &mut stage, "o-03", "right");
            "total"
        } else {
            "3"
        };
        mark(&rig, true);
        rig.settle(&mut stage);
        for start in ["enter", "f2"] {
            on(&rig, &mut stage, cell, start);
            assert!(!has(&mut stage, "Group", "total of o-03"), "{view:?}");
        }
        menu_of(&rig, &mut stage, "GridCell", cell);
        let item = stage.tree().get("MenuItem", "Edit the value").clone();
        assert!(
            item.disabled && item.description.contains("read-only"),
            "{item:?}"
        );
        closes(&rig, &mut stage);
    }
    assert_eq!(rig.network.commits(), 0);
}

/// A press beside the cell that is edited.
fn leaves(rig: &Rig, stage: &mut Stage<AppView>) {
    let grid = stage.node("Grid", "Items of users").bounds.unwrap();
    stage.click_at((grid[0] + 50.0, grid[3] - 20.0));
    rig.settle(stage);
}

#[test]
fn what_was_typed_in_a_panel_is_kept_when_the_user_goes_elsewhere() {
    covers!(UI: "UX-365", "UX-105");
    let rig = deep();
    let mut stage = editing(&rig);
    // It is no number, so it is neither sent nor dropped.
    types(&rig, &mut stage, "seven");
    // The first press leaves the cell, as in the tab.
    leaves(&rig, &mut stage);
    choose(&rig, &mut stage, "berto");
    assert_eq!(heads(&mut stage), ["users", "berto"]);
    assert!(!has(&mut stage, "Group", "total of o-03"));
    assert!(is_unsaved(&mut stage, "users"));
    rig.click(&mut stage, "Button", "Go on editing o-03");
    let field = last(&mut stage, "TextInput", "Value");
    assert_eq!(field.value, "seven");
    assert_eq!(rig.network.commits(), 0);
    // Who goes on to another panel, as an assistive technology does, has the focus there.
    let mut stage = editing(&rig);
    types(&rig, &mut stage, "eight");
    for _ in 0..200 {
        stage.change(|_, window, cx| window.focus_next(cx));
        rig.settle(&mut stage);
        if !has(&mut stage, "Group", "total of o-03") {
            break;
        }
    }
    let there = focused_panel(&mut stage);
    assert!(["users", "ada"].contains(&there.as_str()), "{there}");
    assert!(!has(&mut stage, "Group", "total of o-03"));
    // One in which nothing was typed is left without a trace.
    let mut stage = editing(&rig);
    leaves(&rig, &mut stage);
    assert!(!has(&mut stage, "Group", "total of o-03"));
    assert!(!is_unsaved(&mut stage, "users"));
}

#[test]
fn a_cell_that_its_panel_does_not_show_is_named_and_led_back_to() {
    covers!(UI: "UX-105", "UX-108");
    let rig = deep();
    rig.network.firestore(|firestore| {
        for number in 13..80 {
            let fields = json!({"total": {"doubleValue": f64::from(number)}});
            firestore.put(DEFAULT, &format!("users/ada/orders/o-{number:02}"), fields);
        }
    });
    rig.set("behavior.firestore_page_size", 100);
    let mut stage = editing(&rig);
    types(&rig, &mut stage, "7.5");
    let line = "You are editing total of o-03, whose cell is not in view.";
    assert!(!says(&mut stage, line));
    rig.press(&mut stage, "secondary-f");
    stage.enter("o-79");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    assert!(!has(&mut stage, "Group", "total of o-03"));
    assert_says(&mut stage, line);
    rig.click(&mut stage, "Button", "Go on editing o-03");
    let field = part(&mut stage, "total of o-03", "TextInput", "Value");
    assert_eq!(field.value, "7.5");
    assert_eq!(focused(&mut stage), "Value");
    assert!(!says(&mut stage, line));
    // The filter of the panel takes its row away, and what was typed stays.
    rig.press(&mut stage, "secondary-f");
    fill(&rig, &mut stage, "Filter orders", "o-5");
    assert!(!has(&mut stage, "Group", "total of o-03"));
    let line = "You are editing total of o-03, which its panel does not show now.";
    assert_says(&mut stage, line);
    fill(&rig, &mut stage, "Filter orders", "");
    let field = part(&mut stage, "total of o-03", "TextInput", "Value");
    assert_eq!(field.value, "7.5");
}

/// A narrower window has no room for the panels before it.
#[test]
fn a_cell_stays_in_view_with_its_panel_in_a_narrower_window() {
    covers!(UI: "UX-105");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    let edge = stage.node("Splitter", "Width of the panel users").middle();
    stage.drag(edge, (edge.0 + 250.0, edge.1));
    rig.settle(&mut stage);
    open(&rig, &mut stage, "3");
    types(&rig, &mut stage, "7.5");
    rig.adapt(&mut stage, window(700.0, 900.0));
    rig.settle(&mut stage);
    let first = stage.node("Group", "Panel 1 of 3: users");
    assert!(first.bounds.unwrap()[0] < 0.0);
    let field = part(&mut stage, "total of o-03", "TextInput", "Value");
    assert_eq!(field.value, "7.5");
    let [left, _, right, _] = field.bounds.unwrap();
    assert!(left >= 0.0 && right <= 700.0);
    let line = "You are editing total of o-03, whose cell is not in view.";
    assert!(!says(&mut stage, line));
}

#[test]
fn a_cell_in_a_panel_is_sound_and_pictured() {
    covers!(UI: "UX-044", "UX-046");
    let rig = deep();
    let mut stage = editing(&rig);
    types(&rig, &mut stage, "7.5");
    is_sound("a cell in a panel", wide(), &mut stage);
    drawn(&rig, &mut stage, "panels-edit-cell");
    rig.adapt(&mut stage, window(360.0, 700.0));
    assert!(has(&mut stage, "Group", "total of o-03"));
    is_sound("a cell in one panel", window(360.0, 700.0), &mut stage);
}

#[test]
fn the_way_back_to_a_cell_scrolls_sideways_to_its_panel() {
    covers!(UI: "UX-105");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    let edge = stage.node("Splitter", "Width of the panel users");
    stage.click(&edge);
    rig.press(&mut stage, "end");
    open(&rig, &mut stage, "3");
    types(&rig, &mut stage, "7.5");
    assert!(is_unsaved(&mut stage, "users"));
    rig.adapt(&mut stage, window(850.0, 900.0));
    let right = stage.node("ScrollBar", "Panels").bounds.unwrap()[2];
    // Nothing behind the cell is scrolled while the focus is in it, as in the table of a tab.
    let there =
        |stage: &mut Stage<AppView>| stage.node("Group", "Panel 3 of 3: orders").bounds.unwrap()[0];
    let before = there(&mut stage);
    stage.scroll((100.0, 400.0), (5_000.0, 0.0));
    rig.settle(&mut stage);
    assert!((there(&mut stage) - before).abs() < 1.0);
    rig.press(&mut stage, "secondary-f");
    stage.scroll((100.0, 400.0), (5_000.0, 0.0));
    rig.settle(&mut stage);
    assert!(there(&mut stage) > right - 1.0);
    assert_says(&mut stage, "whose cell is not in view");
    rig.click(&mut stage, "Button", "Go on editing o-03");
    assert!(there(&mut stage) <= right - 259.0);
    assert_eq!(focused(&mut stage), "Value");
}

#[test]
fn a_value_of_a_document_that_was_deleted_is_not_edited_in_its_cell() {
    covers!(UI: "FS-095", "FS-205");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    act(&rig, &mut stage, "o-03", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    assert!(held(&rig, ORDER).is_none());
    open(&rig, &mut stage, "3");
    rig.press(&mut stage, "f2");
    assert!(!has(&mut stage, "TextInput", "Value"));
    shows(&rig, &mut stage, 2, PanelView::Tree);
    on(&rig, &mut stage, "o-03", "right");
    on(&rig, &mut stage, "total", "enter");
    assert!(!has(&mut stage, "Group", "total of o-03"));
    assert!(!has(&mut stage, "TextInput", "Value"));
}
