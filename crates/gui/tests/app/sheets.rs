//! The tables of the panels: one layout for each collection path, an order and a selection for
//! each panel, and every action says which panel it is of.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};
use gpui::Modifiers;
use serde_json::{Value, json};

use crate::below::deep;
use crate::changing::{act, select_to};
use crate::columns::{headers, of_header};
use crate::editing::held;
use crate::firestore::{DEFAULT, collection, menu_of, select};
use crate::panels::{choose, drawn, heads, in_use, panels};
use crate::pictures::first;
use crate::rig::{PROJECT, Rig, window};
use crate::say::{assert_says, fill, has, says};

const ORDERS: &str = "users/ada/orders";
const REFUSED: &str = "1 document of this result cannot be read here, so nothing is done with all \
                       of it at once.";

fn wide() -> Setup {
    window(1_600.0, 900.0)
}

fn sent(rig: &Rig) -> usize {
    rig.network.sent().len()
}

/// The orders of ada as a table in the last of three panels, the others being lists.
fn orders(rig: &Rig, setup: Setup) -> Stage<AppView> {
    let mut stage = panels(rig, setup);
    choose(rig, &mut stage, "ada");
    choose(rig, &mut stage, "orders");
    stage.change(|view, window, cx| view.show_as_table(2, window, cx));
    rig.settle(&mut stage);
    rig.network.forget_sent();
    stage
}

/// The orders, the last page of which holds one that cannot be read.
fn with_unread() -> Rig {
    let rig = deep();
    rig.network.firestore(|firestore| {
        let held = json!({"x": {"heldType": 1}});
        firestore.put(DEFAULT, "users/ada/orders/z-held", held);
    });
    rig
}

/// The IDs of the orders from the first row of the table on.
fn rows(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let mut all: Vec<&Node> = tree
        .all("GridCell")
        .filter(|cell| cell.name.starts_with("o-"))
        .collect();
    all.sort_by(|a, b| a.middle().1.total_cmp(&b.middle().1));
    all.iter().map(|cell| cell.name.clone()).collect()
}

fn item(stage: &mut Stage<AppView>, name: &str) -> Node {
    stage.tree().starting("MenuItem", name).clone()
}

fn control() -> Modifiers {
    Modifiers {
        control: true,
        ..Modifiers::none()
    }
}

#[test]
fn a_panel_has_the_columns_that_its_path_has_in_a_tab() {
    covers!(UI: "UX-101", "UX-205");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let fields = json!({"paid": {"booleanValue": true}, "total": {"doubleValue": 1.0}});
        firestore.put(DEFAULT, "users/ada/orders/o-01", fields);
    });
    let mut stage = orders(&rig, wide());
    let edge = stage.node("Splitter", "Width of the panel orders").middle();
    stage.drag(edge, (edge.0 + 300.0, edge.1));
    rig.settle(&mut stage);
    assert_eq!(headers(&mut stage), ["ID", "paid", "total"]);
    assert_eq!(rows(&mut stage).len(), 10);
    of_header(&rig, &mut stage, "total", "Move left");
    assert_eq!(headers(&mut stage), ["ID", "total", "paid"]);
    // The tab of the same path has it at once, and gives it back changed.
    menu_of(&rig, &mut stage, "GridCell", "orders");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    assert_eq!(headers(&mut stage), ["ID", "total", "paid"]);
    of_header(&rig, &mut stage, "paid", "Hide the column");
    assert_eq!(headers(&mut stage), ["ID", "total"]);
    let users = stage.tree().starting("Tab", "users").clone();
    stage.click(&users);
    rig.settle(&mut stage);
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    assert_eq!(headers(&mut stage), ["ID", "total"]);
}

#[test]
fn a_header_of_a_panel_sorts_what_is_loaded_there() {
    covers!(UI: "UX-103", "FS-053");
    let rig = deep();
    let mut stage = orders(&rig, wide());
    // More may exist, so that a click asks; the server is not asked from a panel.
    menu_of(&rig, &mut stage, "ColumnHeader", "total");
    assert!(!has(&mut stage, "MenuItem", "Sort on the server"));
    rig.click(&mut stage, "MenuItem", "Sort loaded rows only, falling");
    assert_eq!(rows(&mut stage)[..2], ["o-10", "o-09"]);
    assert_eq!(sent(&rig), 0);
    rig.click(&mut stage, "Button", "Load more: orders");
    assert_eq!(rows(&mut stage)[..2], ["o-12", "o-11"]);
    // The next line of the path is told by its document, wherever that stands now.
    act(&rig, &mut stage, "o-11", "Show in the next panel");
    assert_eq!(heads(&mut stage).last().unwrap(), "o-11");
    act(&rig, &mut stage, "o-11", "Close the panels after this one");
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
}

#[test]
fn a_chosen_line_is_let_go_with_the_keys_the_pointer_and_the_menu() {
    covers!(UI: "UX-120", "UX-121");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    choose(&rig, &mut stage, "ada");
    assert_eq!(heads(&mut stage), ["users", "ada"]);
    rig.press(&mut stage, "space");
    assert_eq!(heads(&mut stage), ["users"]);
    assert_eq!(in_use(&mut stage), "users");
    rig.press(&mut stage, "space");
    assert_eq!(heads(&mut stage), ["users", "ada"]);
    select(&rig, &mut stage, "ada", control());
    assert_eq!(heads(&mut stage), ["users"]);
    choose(&rig, &mut stage, "ada");
    act(&rig, &mut stage, "ada", "Close the panels after this one");
    assert_eq!(heads(&mut stage), ["users"]);
    menu_of(&rig, &mut stage, "GridCell", "ada");
    assert!(has(&mut stage, "MenuItem", "Show in the next panel"));
}

#[test]
fn what_is_done_with_the_selection_is_of_the_panel_in_use_and_names_it() {
    covers!(UI: "UX-105", "FS-216");
    let rig = deep();
    let mut stage = orders(&rig, first());
    stage.change(|view, window, cx| view.show_as_table(0, window, cx));
    rig.settle(&mut stage);
    select(&rig, &mut stage, "berto", Modifiers::none());
    select(&rig, &mut stage, "chidi", control());
    assert_says(&mut stage, "2 selected");
    select_to(&rig, &mut stage, "o-02", "o-04");
    assert_eq!(in_use(&mut stage), "orders");
    assert_says(&mut stage, "3 selected");
    assert_says(&mut stage, "2 selected");
    // The selection of the other panel stays to be seen, and is not taken for this one.
    drawn(&rig, &mut stage, "panels-selected");
    rig.press(&mut stage, "secondary-shift-c");
    let copied: Value = serde_json::from_str(&stage.clipboard().unwrap()).unwrap();
    let copied: Vec<_> = copied.as_array().unwrap().iter().collect();
    assert_eq!(copied.len(), 3);
    assert_eq!(copied[0]["__id__"], "o-02");
    menu_of(&rig, &mut stage, "GridCell", "o-03");
    let selected = "In the 3 selected documents of users/ada/orders";
    rig.click(&mut stage, "MenuItem", selected);
    rig.click(&mut stage, "MenuItem", "Remove a field…");
    stage.enter("total");
    rig.settle(&mut stage);
    assert_says(&mut stage, "All are of the collection users/ada/orders.");
    drawn(&rig, &mut stage, "panels-field");
    rig.press(&mut stage, "escape");
    menu_of(&rig, &mut stage, "GridCell", "o-03");
    rig.click(
        &mut stage,
        "MenuItem",
        "Delete 3 documents of users/ada/orders…",
    );
    assert_says(&mut stage, "All are of the collection users/ada/orders.");
    drawn(&rig, &mut stage, "panels-delete");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 3 documents");
    for (path, left) in [("orders/o-01", true), ("orders/o-02", false)] {
        assert_eq!(held(&rig, &format!("users/ada/{path}")).is_some(), left);
    }
    assert!(held(&rig, "users/berto").is_some());
    // The other panel has its own still, once it is in use.
    menu_of(&rig, &mut stage, "GridCell", "berto");
    assert!(has(&mut stage, "MenuItem", "Delete 2 documents of users…"));
    rig.press(&mut stage, "escape");
    assert_eq!(in_use(&mut stage), "users");
}

#[test]
fn everything_in_a_panel_is_refused_while_documents_of_it_are_unread() {
    covers!(UI: "SEC-061", "FS-216", "FS-218");
    let rig = with_unread();
    let mut stage = orders(&rig, wide());
    stage.set_clipboard("before");
    rig.click(&mut stage, "Button", "Load more: orders");
    select(&rig, &mut stage, "o-02", Modifiers::none());
    rig.press(&mut stage, "secondary-a");
    assert_says(&mut stage, "12 selected");
    rig.press(&mut stage, "secondary-c");
    assert_eq!(stage.clipboard().unwrap(), "before");
    assert_says(&mut stage, REFUSED);
    menu_of(&rig, &mut stage, "GridCell", "o-02");
    for name in [
        "Copy 12 rows as",
        "Delete 12 documents of users/ada/orders…",
        "In the 12 selected documents of users/ada/orders",
    ] {
        let item = item(&mut stage, name);
        assert!(
            item.disabled && item.description.contains(REFUSED),
            "{name}: {item:?}"
        );
    }
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "delete");
    assert!(!has(&mut stage, "Button", "Delete 12 documents"));
    // Those that were picked go on.
    select_to(&rig, &mut stage, "o-02", "o-12");
    menu_of(&rig, &mut stage, "GridCell", "o-02");
    let picked = item(&mut stage, "Delete 11 documents of users/ada/orders…");
    assert!(!picked.disabled);
    rig.click(&mut stage, "MenuItem", "Copy 11 rows as");
    rig.click(&mut stage, "MenuItem", "Tab-separated text");
    assert_eq!(stage.clipboard().unwrap().lines().count(), 11);
    // The other panels are whole.
    stage.change(|view, window, cx| view.show_as_table(0, window, cx));
    rig.settle(&mut stage);
    select(&rig, &mut stage, "berto", Modifiers::none());
    rig.press(&mut stage, "secondary-a");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    assert!(!item(&mut stage, "Copy 7 rows as").disabled);
}

#[test]
fn everything_that_is_selected_is_what_the_filter_of_the_panel_shows() {
    covers!(UI: "FS-053", "FS-216");
    let rig = deep();
    let mut stage = orders(&rig, wide());
    rig.click(&mut stage, "Button", "Load more: orders");
    fill(&rig, &mut stage, "Filter orders", "o-1");
    assert_eq!(rows(&mut stage), ["o-10", "o-11", "o-12"]);
    assert_says(&mut stage, "3 of 12 loaded");
    select(&rig, &mut stage, "o-11", Modifiers::none());
    rig.press(&mut stage, "secondary-a");
    assert_says(&mut stage, "3 selected");
    rig.press(&mut stage, "secondary-shift-c");
    let copied: Value = serde_json::from_str(&stage.clipboard().unwrap()).unwrap();
    assert_eq!(copied.as_array().unwrap().len(), 3);
    // Those that it holds back are never selected without being seen.
    fill(&rig, &mut stage, "Filter orders", "o-12");
    fill(&rig, &mut stage, "Filter orders", "o-1");
    menu_of(&rig, &mut stage, "GridCell", "o-12");
    let one = item(&mut stage, "Copy 1 row as");
    assert!(!one.disabled);
    assert!(!says(&mut stage, "3 selected"));
    assert!(held(&rig, &format!("{ORDERS}/o-10")).is_some());
}

#[test]
fn the_first_panel_and_the_table_of_the_tab_have_the_same_rows() {
    covers!(UI: "FS-053", "UX-103");
    let rig = deep();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "orders");
    menu_of(&rig, &mut stage, "ColumnHeader", "number");
    rig.click(&mut stage, "MenuItem", "Sort loaded rows only, falling");
    let table = crate::firestore::ids(&mut stage);
    stage.change(|view, window, cx| view.show_panels(window, cx));
    rig.settle(&mut stage);
    assert_eq!(crate::firestore::ids(&mut stage), table);
}
