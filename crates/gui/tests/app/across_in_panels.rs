//! Items of different documents and collections, selected together in the tree of a panel (UX-214,
//! UX-218): of the panel in use alone, whose name every action on them says.

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::below::{deep, expand, on};
use crate::changing::{act, undo};
use crate::editing::{held, select};
use crate::firestore::{DEFAULT, menu_of};
use crate::meaning::deletions;
use crate::panel_views::{along, cells_in, shows, wide};
use crate::panels::{choose, drawn, heads, in_use, panels};
use crate::querying::last;
use crate::rig::{PROJECT, Rig, window};
use crate::say::{assert_says, has, says};
use crate::shell::{is_sound, is_walked};

/// The button of the panel `name`.
fn across(name: &str) -> String {
    format!("Select across parents in {name}")
}

/// The users in one panel as a tree, with everything below `ada`.
fn expanded(rig: &Rig) -> Stage<AppView> {
    let mut stage = panels(rig, window(1_600.0, 1_600.0));
    shows(rig, &mut stage, 0, PanelView::Tree);
    expand(rig, &mut stage, "ada");
    stage
}

pub fn add(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    let cell = stage.tree().starting("GridCell", name);
    let held = Modifiers {
        control: true,
        ..Modifiers::none()
    };
    stage.click_with(cell.middle(), MouseButton::Left, held);
    rig.settle(stage);
}

/// The rows that are selected in what is called `grid`.
fn selected(stage: &mut Stage<AppView>, grid: &str) -> Vec<String> {
    let tree = stage.tree();
    let found = tree.nodes.iter().find(|it| it.name == grid);
    let grid = found.unwrap_or_else(|| panic!("no {grid}"));
    let rows = tree.all("Row").filter(|row| row.selected == Some(true));
    let rows = rows.filter(|row| tree.is_inside(row, grid));
    rows.map(|row| row.name.clone()).collect()
}

fn offered(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    tree.all("MenuItem").map(|it| it.name.clone()).collect()
}

const USERS: &str = "Tree of users";

#[test]
fn it_is_off_at_first_and_each_action_names_the_panel_and_the_count() {
    covers!(UI: "UX-218", "UX-214", "FS-216", "SEC-052");
    let rig = deep();
    let mut stage = expanded(&rig);
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "berto");
    assert_eq!(selected(&mut stage, USERS), ["berto"]);
    let button = stage.node("Button", &across("users"));
    assert_eq!(button.toggled.as_deref(), Some("False"));
    rig.click(&mut stage, "Button", &across("users"));
    let button = stage.node("Button", &across("users"));
    assert_eq!(button.toggled.as_deref(), Some("True"));
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "n-1");
    add(&rig, &mut stage, "berto");
    assert_eq!(selected(&mut stage, USERS), ["n-1", "o-02", "berto"]);
    assert_says(&mut stage, "3 items selected");
    let deletes = "Delete document at each of 3 selected paths in users…";
    assert_eq!(deletions(&rig, &mut stage), [deletes]);
    menu_of(&rig, &mut stage, "GridCell", "n-1");
    let there = offered(&mut stage);
    for offer in [
        "At each of the 3 selected paths in users",
        deletes,
        "Copy each of the 3 selected items in users",
        "Take out of the selection",
        "Clear the selection",
    ] {
        assert!(there.contains(&offer.to_owned()), "{offer}: {there:?}");
    }
    // Nothing that only one of them could do.
    assert!(!there.iter().any(|it| it.contains("Edit the document")));
    rig.click(&mut stage, "MenuItem", deletes);
    assert_says(&mut stage, "It applies to each of the 3 selected paths");
    assert_eq!(rig.network.commits(), 0);
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 3 documents");
    assert_eq!(rig.network.commits(), 1);
    for path in [
        "users/ada/orders/o-02",
        "users/ada/notes/n-1",
        "users/berto",
    ] {
        assert!(held(&rig, path).is_none(), "{path}");
    }
    assert!(held(&rig, "users/ada").is_some() && held(&rig, "users/ada/orders/o-03").is_some());
    undo(&rig, &mut stage);
    assert!(held(&rig, "users/ada/orders/o-02").is_some());
}

#[test]
fn in_the_tree_of_a_document_it_is_named_by_its_path() {
    covers!(UI: "UX-218", "UX-214", "FS-218");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::Tree);
    on(&rig, &mut stage, "orders", "right");
    on(&rig, &mut stage, "notes", "right");
    rig.click(&mut stage, "Button", &across("ada"));
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "n-1");
    let deletes = "Delete document at each of 2 selected paths in users/ada…";
    assert_eq!(deletions(&rig, &mut stage), [deletes]);
    menu_of(&rig, &mut stage, "GridCell", "o-02");
    let menu = "At each of the 2 selected paths in users/ada";
    rig.click(&mut stage, "MenuItem", menu);
    rig.click(&mut stage, "MenuItem", "Remove a field…");
    assert_says(&mut stage, "At each of the 2 selected paths");
    stage.enter("total");
    rig.settle(&mut stage);
    assert_says(&mut stage, "1 does not have the field");
    rig.press(&mut stage, "escape");
    // With a value beside them, only the copy is offered, and the key says why.
    add(&rig, &mut stage, "age");
    rig.press(&mut stage, "delete");
    assert_says(&mut stage, "Something else than documents is selected too.");
    assert_eq!(stage.tree().all("AlertDialog").count(), 0);
    let copies = "Copy each of the 3 selected items in users/ada";
    act(&rig, &mut stage, "age", copies);
    let copied = stage.clipboard().unwrap();
    assert!(copied.contains("o-02") && copied.contains("n-1") && copied.contains("36"));
}

/// The users as a tree with two selected under different parents, and beside it ada's orders with
/// two of their own.
fn both(rig: &Rig) -> Stage<AppView> {
    let line = json!({"size": {"integerValue": "3"}});
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/berto/bills/b-1", line.clone());
        firestore.put(DEFAULT, "users/ada/orders/o-02/lines/l-2", line);
    });
    let mut stage = panels(rig, wide());
    choose(rig, &mut stage, "ada");
    choose(rig, &mut stage, "orders");
    shows(rig, &mut stage, 0, PanelView::Tree);
    shows(rig, &mut stage, 2, PanelView::Tree);
    rig.click(&mut stage, "Button", &across("users"));
    expand(rig, &mut stage, "berto");
    select(rig, &mut stage, "b-1");
    add(rig, &mut stage, "chidi");
    rig.click(&mut stage, "Button", &across("orders"));
    expand(rig, &mut stage, "o-02");
    select(rig, &mut stage, "l-2");
    add(rig, &mut stage, "o-03");
    stage
}

const ORDERS: &str = "Tree of orders";

#[test]
fn only_what_is_selected_in_the_panel_in_use_is_meant() {
    covers!(UI: "UX-218", "UX-214", "FS-216");
    let rig = deep();
    let mut stage = both(&rig);
    assert_eq!(selected(&mut stage, USERS), ["b-1", "chidi"]);
    assert_eq!(selected(&mut stage, ORDERS), ["l-2", "o-03"]);
    assert_eq!(in_use(&mut stage), "orders");
    let of_orders = "Delete document at each of 2 selected paths in users/ada/orders…";
    let of_users = "Delete document at each of 2 selected paths in users…";
    assert_eq!(deletions(&rig, &mut stage), [of_orders]);
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    let there = offered(&mut stage);
    assert!(there.contains(&of_users.to_owned()), "{there:?}");
    assert!(!there.contains(&of_orders.to_owned()), "{there:?}");
    rig.press(&mut stage, "escape");
    assert_eq!(in_use(&mut stage), "users");
    assert_eq!(deletions(&rig, &mut stage), [of_users]);
    // The key that copies takes what the panel in use shows.
    rig.press(&mut stage, "secondary-c");
    assert_eq!(stage.clipboard().unwrap(), "b-1\nchidi");
    // What is turned off in one stays on in the other.
    rig.click(&mut stage, "Button", &across("users"));
    assert_eq!(selected(&mut stage, ORDERS), ["l-2", "o-03"]);
    assert_eq!(selected(&mut stage, USERS).len(), 1);
    rig.press(&mut stage, "delete");
    assert!(!says(&mut stage, "users/ada/orders"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_menu_acts_on_nothing_once_another_panel_is_in_use() {
    covers!(UI: "UX-218", "UX-214");
    let rig = deep();
    for offer in [
        "Copy each of the 2 selected items in users",
        "Take out of the selection",
        "Clear the selection",
    ] {
        let mut stage = both(&rig);
        menu_of(&rig, &mut stage, "GridCell", "chidi");
        stage.change(|view, window, cx| view.use_in_panels(2, window, cx));
        let before = stage.clipboard();
        rig.click(&mut stage, "MenuItem", offer);
        assert_says(&mut stage, "nothing was done");
        assert_eq!(stage.clipboard(), before, "{offer}");
        assert_eq!(selected(&mut stage, USERS), ["b-1", "chidi"], "{offer}");
        assert_eq!(selected(&mut stage, ORDERS), ["l-2", "o-03"], "{offer}");
    }
    // A deletion is of the documents that the entry counted and named, wherever the user is.
    let mut stage = both(&rig);
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    stage.change(|view, window, cx| view.use_in_panels(2, window, cx));
    let deletes = "Delete document at each of 2 selected paths in users…";
    rig.click(&mut stage, "MenuItem", deletes);
    assert_says(&mut stage, "users/berto/bills/b-1");
    assert!(!says(&mut stage, "users/ada/orders/o-03"));
    assert_eq!(rig.network.commits(), 0);
    // So is a change of a field.
    let mut stage = both(&rig);
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    rig.click(
        &mut stage,
        "MenuItem",
        "At each of the 2 selected paths in users",
    );
    stage.change(|view, window, cx| view.use_in_panels(2, window, cx));
    rig.click(&mut stage, "MenuItem", "Remove a field…");
    assert_says(&mut stage, "At each of the 2 selected paths");
    // Chidi has one, and neither of the two that are selected in the other panel.
    stage.enter("age");
    rig.settle(&mut stage);
    assert_says(&mut stage, "1 document is changed");
    assert_says(&mut stage, "1 does not have the field");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_copy_is_of_the_items_that_its_entry_counted() {
    covers!(UI: "UX-218");
    let rig = deep();
    let mut stage = both(&rig);
    let copies = "Copy each of the 2 selected items in users/ada/orders";
    act(&rig, &mut stage, "o-03", copies);
    assert_eq!(stage.clipboard().unwrap(), "l-2\no-03");
    menu_of(&rig, &mut stage, "GridCell", "o-03");
    // The panel is read again while the menu is open, which ends what was selected.
    for level in 0..=2 {
        stage.change(|view, window, cx| view.read_again(level, window, cx));
        rig.settle(&mut stage);
    }
    assert_eq!(selected(&mut stage, ORDERS), [""; 0]);
    stage.set_clipboard("before");
    rig.click(&mut stage, "MenuItem", copies);
    assert_says(&mut stage, "nothing was copied");
    assert_eq!(stage.clipboard().unwrap(), "before");
}

#[test]
fn an_item_is_added_and_taken_out_from_its_menu_in_a_panel() {
    covers!(UI: "UX-218", "UX-028", "UX-121");
    let rig = deep();
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", &across("users"));
    select(&rig, &mut stage, "n-1");
    act(&rig, &mut stage, "o-03", "Add to selection");
    assert_eq!(selected(&mut stage, USERS), ["n-1", "o-03"]);
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "shift-f10");
    rig.click(&mut stage, "MenuItem", "Add to selection");
    assert_eq!(selected(&mut stage, USERS).len(), 3);
    assert_eq!(stage.tree().focus_owner().unwrap().role, "TreeGrid");
    act(&rig, &mut stage, "o-03", "Take out of the selection");
    assert_eq!(selected(&mut stage, USERS).len(), 2);
    // Everything there is, are the documents of every parent.
    rig.press(&mut stage, "secondary-a");
    let all = selected(&mut stage, USERS);
    assert!(all.iter().any(|it| it == "l-1") && all.iter().any(|it| it == "ada"));
    assert!(!all.iter().any(|it| it == "orders" || it == "age"));
    act(&rig, &mut stage, "ada", "Clear the selection");
    assert_eq!(selected(&mut stage, USERS), [""; 0]);
}

/// Neither a key, nor the palette, nor the menu of `row` deletes, changes or copies what is selected.
fn nothing_is_done(rig: &Rig, stage: &mut Stage<AppView>, row: &str) {
    assert_eq!(deletions(rig, stage), [""; 0]);
    for keys in ["delete", "secondary-c", "secondary-shift-c"] {
        rig.press(stage, keys);
        assert_eq!(stage.tree().all("AlertDialog").count(), 0, "{keys}");
        assert_eq!(stage.clipboard(), None, "{keys}");
    }
    menu_of(rig, stage, "GridCell", row);
    for offer in [
        "Copy each of the",
        "At each of the",
        "Delete document at each of",
    ] {
        let offer = stage.tree().starting("MenuItem", offer).clone();
        assert!(offer.disabled, "{offer:?}");
        assert!(offer.description.contains("cannot be read"), "{offer:?}");
    }
    rig.press(stage, "escape");
}

#[test]
fn a_copy_of_one_collection_is_judged_as_its_deletion() {
    covers!(UI: "UX-218", "UX-105", "SEC-061");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let odd = json!({"x": {"laterValue": 1}});
        firestore.put(DEFAULT, "users/ada/notes/odd", odd);
    });
    let mut stage = panels(&rig, window(1_600.0, 1_600.0));
    shows(&rig, &mut stage, 0, PanelView::Tree);
    expand(&rig, &mut stage, "ada");
    // The users are all there: what cannot be read is not among them.
    select(&rig, &mut stage, "berto");
    rig.press(&mut stage, "secondary-a");
    let all = "Delete 7 documents of users…";
    assert_eq!(deletions(&rig, &mut stage), [all]);
    rig.press(&mut stage, "secondary-c");
    let copied = stage.clipboard().unwrap();
    assert_eq!(copied.lines().count(), 7, "{copied}");
    assert!(!copied.contains("n-1"), "{copied}");
    stage.set_clipboard("before");
    rig.press(&mut stage, "secondary-shift-c");
    let copied = stage.clipboard().unwrap();
    assert_eq!(copied.matches("\"__id__\"").count(), 7, "{copied}");
    assert!(!copied.contains("n-1"), "{copied}");
    // It is among the notes.
    stage.set_clipboard("before");
    select(&rig, &mut stage, "n-1");
    rig.press(&mut stage, "secondary-a");
    assert_eq!(deletions(&rig, &mut stage), [""; 0]);
    for keys in ["delete", "secondary-c", "secondary-shift-c"] {
        rig.press(&mut stage, keys);
        assert_eq!(stage.tree().all("AlertDialog").count(), 0, "{keys}");
        assert_eq!(stage.clipboard().unwrap(), "before", "{keys}");
    }

    // The tree of the tab stands for all that it shows, for the one as for the other.
    rig.click(&mut stage, "RadioButton", "Tree");
    select(&rig, &mut stage, "berto");
    rig.press(&mut stage, "secondary-a");
    assert_eq!(deletions(&rig, &mut stage), [""; 0]);
    for keys in ["secondary-c", "secondary-shift-c"] {
        rig.press(&mut stage, keys);
        assert_eq!(stage.clipboard().unwrap(), "before", "{keys}");
    }
}

#[test]
fn nothing_is_done_with_everything_while_a_document_below_a_panel_cannot_be_read() {
    covers!(UI: "UX-218", "SEC-061");
    // Beside others that are selected, and under a parent of which nothing else is there.
    for unread in ["users/ada/notes/odd", "users/ada/odds/odd"] {
        let rig = deep();
        rig.network.firestore(|firestore| {
            let odd = json!({"x": {"laterValue": 1}});
            firestore.put(DEFAULT, unread, odd);
        });
        let mut stage = along(&rig, &["ada"], PanelView::Tree);
        rig.click(&mut stage, "Button", &across("ada"));
        let group = unread.split('/').nth(2).unwrap();
        on(&rig, &mut stage, "orders", "right");
        on(&rig, &mut stage, group, "right");
        select(&rig, &mut stage, "o-02");
        rig.press(&mut stage, "secondary-a");
        nothing_is_done(&rig, &mut stage, "o-02");
        // Those that the user picks are known.
        select(&rig, &mut stage, "o-02");
        add(&rig, &mut stage, "o-03");
        assert_eq!(deletions(&rig, &mut stage).len(), 1, "{unread}");
    }
}

#[test]
fn it_goes_with_its_panel_and_is_not_kept() {
    covers!(UI: "UX-218", "UX-024", "UX-207");
    let rig = deep();
    let mut stage = expanded(&rig);
    let is_on = |stage: &mut Stage<AppView>, name: &str| {
        stage.node("Button", &across(name)).toggled.as_deref() == Some("True")
    };
    rig.click(&mut stage, "Button", &across("users"));
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "berto");
    add(&rig, &mut stage, "o-05");
    // Off again, those beside the last stay.
    rig.click(&mut stage, "Button", &across("users"));
    assert_eq!(selected(&mut stage, USERS), ["o-02", "o-05"]);
    // A list has no such button.
    shows(&rig, &mut stage, 0, PanelView::List);
    assert!(!has(&mut stage, "Button", &across("users")));
    // The panel of another document begins anew.
    choose(&rig, &mut stage, "ada");
    shows(&rig, &mut stage, 1, PanelView::Tree);
    rig.click(&mut stage, "Button", &across("ada"));
    assert!(is_on(&mut stage, "ada"));
    choose(&rig, &mut stage, "berto");
    assert_eq!(heads(&mut stage), ["users", "berto"]);
    shows(&rig, &mut stage, 1, PanelView::Tree);
    assert!(!is_on(&mut stage, "berto"));
    choose(&rig, &mut stage, "ada");
    shows(&rig, &mut stage, 1, PanelView::Tree);
    assert!(!is_on(&mut stage, "ada"));
    // Neither does another tab have it.
    rig.click(&mut stage, "Button", &across("ada"));
    rig.press(&mut stage, "secondary-w");
    rig.click(&mut stage, "TreeItem", "users");
    rig.click(&mut stage, "RadioButton", "Panels");
    choose(&rig, &mut stage, "ada");
    shows(&rig, &mut stage, 1, PanelView::Tree);
    assert!(!is_on(&mut stage, "ada"));
    // The tree of the tab has its own.
    rig.click(&mut stage, "Button", &across("ada"));
    rig.click(&mut stage, "RadioButton", "Tree");
    let own = stage.node("Button", "Select across parents");
    assert_eq!(own.toggled.as_deref(), Some("False"));
}

#[test]
fn it_is_spoken_walked_and_pictured_in_the_panels() {
    covers!(UI: "UX-044", "UX-046", "UX-121", "UX-218");
    let rig = deep();
    let mut stage = both(&rig);
    is_sound("across in panels", wide(), &mut stage);
    is_walked("across in panels", 1_600.0, &mut stage);
    // What told of the reads would lie over the panels.
    let notices = stage
        .tree()
        .all("Button")
        .filter(|it| it.name == "Dismiss")
        .count();
    for _ in 0..notices {
        let notice = last(&mut stage, "Button", "Dismiss");
        stage.click(&notice);
        rig.settle(&mut stage);
        stage.advance(Duration::from_millis(600));
    }
    drawn(&rig, &mut stage, "panels-across");
    let narrow = window(360.0, 700.0);
    rig.adapt(&mut stage, narrow);
    is_sound("across in one panel", narrow, &mut stage);
    is_walked("across in one panel", 360.0, &mut stage);
    let shown = cells_in(&mut stage, ORDERS);
    assert!(shown.iter().any(|it| it == "l-2"), "{shown:?}");
}
