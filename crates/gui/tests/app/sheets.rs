//! The tables of the panels: one layout for each collection path, an order and a selection for
//! each panel, and every action says which panel it is of.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};
use firecraft_ui_core::app::front::firestore::collection::PanelView;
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
    stage.change(|view, window, cx| view.view_panel(2, PanelView::Table, window, cx));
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
    stage.change(|view, window, cx| view.view_panel(0, PanelView::Table, window, cx));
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
    stage.change(|view, window, cx| view.view_panel(0, PanelView::Table, window, cx));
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

/// The documents of the collection group `c` in panels: two of the collection `c`, and one in the
/// collection `c` of each of them.
fn group_in_panels(rig: &Rig) -> Stage<AppView> {
    rig.network.firestore(|firestore| {
        for path in ["c/a0", "c/a0/c/a0b0", "c/a1", "c/a1/c/a1b0"] {
            firestore.put(DEFAULT, path, json!({"n": {"integerValue": "1"}}));
        }
    });
    let mut stage = rig.mount(wide());
    collection(rig, &mut stage, "c");
    menu_of(rig, &mut stage, "TreeItem", "c");
    let group = "Query the collection group with this ID";
    rig.click(&mut stage, "MenuItem", group);
    stage.change(|view, window, cx| {
        view.show_panels(window, cx);
        view.view_panel(0, PanelView::Table, window, cx);
    });
    rig.settle(&mut stage);
    stage
}

#[test]
fn what_is_chosen_in_a_collection_group_is_said_to_be_of_the_group() {
    covers!(UI: "UX-105", "FS-216", "FS-218");
    let rig = deep();
    let mut stage = group_in_panels(&rig);
    for goes_deeper in [false, true] {
        if goes_deeper {
            // The panel after it shows a collection of the same name.
            act(&rig, &mut stage, "c/a0", "Show in the next panel");
            let line = stage.node("GridCell", "c").clone();
            stage.click(&line);
            rig.settle(&mut stage);
            assert_eq!(heads(&mut stage), ["c", "c/a0", "c"]);
            stage.change(|view, window, cx| view.view_panel(2, PanelView::Table, window, cx));
            rig.settle(&mut stage);
        }
        select(&rig, &mut stage, "c/a0/c/a0b0", Modifiers::none());
        select(&rig, &mut stage, "c/a1/c/a1b0", control());
        menu_of(&rig, &mut stage, "GridCell", "c/a1/c/a1b0");
        for name in [
            "Delete 2 documents of the collection group c…",
            "In the 2 selected documents of the collection group c",
        ] {
            assert!(has(&mut stage, "MenuItem", name), "{goes_deeper}: {name}");
        }
        rig.click(
            &mut stage,
            "MenuItem",
            "Delete 2 documents of the collection group c…",
        );
        assert_says(
            &mut stage,
            "It applies to each of the 2 selected paths, which are of different collections.",
        );
        rig.press(&mut stage, "escape");
    }
}

#[test]
fn what_is_loaded_in_a_panel_is_what_a_field_is_changed_in() {
    covers!(UI: "FS-218", "UX-105");
    let rig = deep();
    let mut stage = orders(&rig, wide());
    menu_of(&rig, &mut stage, "ColumnHeader", "total");
    let loaded = "In the 10 loaded documents of users/ada/orders";
    rig.click(&mut stage, "MenuItem", loaded);
    rig.click(&mut stage, "MenuItem", "Remove this field…");
    assert_says(&mut stage, "10 documents are changed");
    assert_says(&mut stage, "All are of the collection users/ada/orders.");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.press(&mut stage, "escape");
    // The palette names the same.
    rig.press(&mut stage, "secondary-k");
    stage.enter("loaded documents");
    rig.settle(&mut stage);
    assert!(says(&mut stage, loaded));
}

#[test]
fn a_table_in_place_of_a_list_keeps_the_focus_in_the_rows() {
    covers!(UI: "UX-121");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    choose(&rig, &mut stage, "o-02");
    stage.change(|view, window, cx| view.view_panel(2, PanelView::Table, window, cx));
    rig.settle(&mut stage);
    let tree = stage.tree();
    let table = tree.get("Grid", "Documents of users/ada/orders");
    let owner = tree.focus_owner().expect("something has the focus");
    assert!(
        owner.id == table.id || tree.is_inside(owner, table),
        "{owner:?}"
    );
    rig.press(&mut stage, "secondary-a");
    assert_says(&mut stage, "10 selected");
}

#[test]
fn the_query_is_offered_for_the_documents_of_the_tab_alone() {
    covers!(UI: "UX-103", "FS-053");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let fields = json!({"active": {"booleanValue": true}});
        firestore.put(DEFAULT, "users/ada/orders/o-01", fields);
    });
    let mut stage = orders(&rig, wide());
    stage.change(|view, window, cx| view.view_panel(0, PanelView::Table, window, cx));
    rig.settle(&mut stage);
    // Both have the field, the users first.
    let headers = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let mut all: Vec<Node> = tree
            .all("ColumnHeader")
            .filter(|it| it.name == "active")
            .cloned()
            .collect();
        all.sort_by(|a, b| a.middle().0.total_cmp(&b.middle().0));
        all
    };
    for (of_tab, header) in [(true, 0), (false, 1)] {
        let header = headers(&mut stage)[header].clone();
        stage.push(
            header.middle(),
            gpui::MouseButton::Right,
            Modifiers::none(),
            1,
        );
        stage.release(header.middle(), gpui::MouseButton::Right, Modifiers::none());
        rig.settle(&mut stage);
        assert!(has(&mut stage, "MenuItem", "Hide the column"));
        for name in ["Sort on the server", "Filter by this column"] {
            let tree = stage.tree();
            let offered = tree.all("MenuItem").any(|it| it.name.starts_with(name));
            assert_eq!(offered, of_tab, "{name}");
        }
        rig.press(&mut stage, "escape");
        let line = if of_tab { "berto" } else { "o-02" };
        menu_of(&rig, &mut stage, "GridCell", line);
        let starts = has(&mut stage, "MenuItem", "Start after this document");
        assert_eq!(starts, of_tab);
        rig.press(&mut stage, "escape");
    }
}

#[test]
fn a_panel_says_which_of_its_own_columns_a_copy_is_without() {
    covers!(UI: "UX-101", "UX-105");
    let rig = deep();
    let mut stage = orders(&rig, wide());
    stage.change(|view, window, cx| view.view_panel(0, PanelView::Table, window, cx));
    rig.settle(&mut stage);
    of_header(&rig, &mut stage, "total", "Hide the column");
    select_to(&rig, &mut stage, "o-02", "o-03");
    menu_of(&rig, &mut stage, "GridCell", "o-03");
    let note = "without the 1 column that is hidden";
    assert!(
        item(&mut stage, "Copy 2 rows as")
            .description
            .contains(note)
    );
    let name = "Delete 2 documents of users/ada/orders…";
    rig.click(&mut stage, "MenuItem", name);
    assert_says(
        &mut stage,
        "The field in the 1 column that is hidden here is deleted too.",
    );
    rig.press(&mut stage, "escape");
    select_to(&rig, &mut stage, "berto", "chidi");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    let copy = item(&mut stage, "Copy 2 rows as");
    assert!(!copy.description.contains("hidden"), "{copy:?}");
    rig.click(&mut stage, "MenuItem", "Delete 2 documents of users…");
    assert!(!says(&mut stage, "hidden here"));
}

#[test]
fn the_column_chooser_goes_with_the_panel_it_is_of() {
    covers!(UI: "UX-101");
    let rig = deep();
    let mut stage = orders(&rig, wide());
    stage.change(|view, window, cx| view.view_panel(0, PanelView::Table, window, cx));
    rig.settle(&mut stage);
    // An assistive technology puts the focus into the first panel while it is open.
    of_header(&rig, &mut stage, "total", "Columns…");
    assert!(has(&mut stage, "CheckBox", "total"));
    // Forward and around, which does not come through the panel between the two.
    for _ in 0..200 {
        stage.change(|_, window, cx| window.focus_next(cx));
        rig.settle(&mut stage);
        // The columns of that panel are never shown in its place.
        assert!(!has(&mut stage, "CheckBox", "active"));
        if !has(&mut stage, "CheckBox", "total") {
            break;
        }
    }
    assert!(!has(&mut stage, "CheckBox", "total"));
    // While it is open, a refresh finds the document gone that the panel is below.
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    of_header(&rig, &mut stage, "total", "Columns…");
    assert!(has(&mut stage, "CheckBox", "total"));
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "CheckBox", "total"));
    // Nor does it show the columns of the panel that is in use now.
    assert!(!has(&mut stage, "CheckBox", "active"));
}

#[test]
fn a_header_is_judged_by_what_its_own_panel_has_loaded() {
    covers!(UI: "UX-103");
    let rig = deep();
    let mut stage = orders(&rig, wide());
    // All users are there and not all orders, so that one click sorts and the other asks.
    let header = stage.node("ColumnHeader", "total");
    stage.click(&header);
    rig.settle(&mut stage);
    assert!(has(
        &mut stage,
        "MenuItem",
        "Sort loaded rows only, falling"
    ));
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Load more: orders");
    assert_eq!(rows(&mut stage)[0], "o-01");
    for first in ["o-01", "o-12"] {
        let header = stage.node("ColumnHeader", "total");
        stage.click(&header);
        rig.settle(&mut stage);
        assert!(!has(
            &mut stage,
            "MenuItem",
            "Sort loaded rows only, falling"
        ));
        assert_eq!(rows(&mut stage)[0], first);
    }
}

#[test]
fn a_menu_goes_on_with_its_document_when_others_came_before_it() {
    covers!(UI: "UX-207", "UX-105");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    rig.network.gate.hold();
    rig.press(&mut stage, "secondary-r");
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/aaron", json!({})));
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(has(&mut stage, "GridCell", "aaron"));
    rig.click(&mut stage, "MenuItem", "Show in the next panel");
    assert_eq!(heads(&mut stage), ["users", "chidi"]);
}

#[test]
fn the_panel_that_the_focus_comes_into_is_the_one_in_use() {
    covers!(UI: "UX-105", "UX-120");
    let rig = deep();
    let mut stage = orders(&rig, wide());
    stage.change(|view, window, cx| view.view_panel(0, PanelView::Table, window, cx));
    rig.settle(&mut stage);
    let filter = stage.node("SearchInput", "Filter orders");
    stage.click(&filter);
    let offered = |rig: &Rig, stage: &mut Stage<AppView>| {
        rig.press(stage, "secondary-k");
        stage.enter("loaded documents");
        rig.settle(stage);
        let found = says(stage, "loaded documents of users/ada/orders");
        rig.press(stage, "escape");
        found
    };
    assert!(offered(&rig, &mut stage));
    for _ in 0..20 {
        if in_use(&mut stage) == "users" {
            break;
        }
        rig.press(&mut stage, "shift-tab");
    }
    assert_eq!(in_use(&mut stage), "users");
    assert!(!offered(&rig, &mut stage));
}
