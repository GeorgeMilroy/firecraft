//! What a panel holds, shown as a tree and as JSON (UX-214): the same nodes, texts and menus that
//! the views of a tab have, each of what that panel is of and of nothing else.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::below::{deep, on};
use crate::changing::{act, select_to};
use crate::editing::held;
use crate::firestore::{DEFAULT, collection, menu_of, tabs};
use crate::menus::{closes, palette_offers, usable};
use crate::panels::{choose, drawn, heads, in_use, panels, view_as};
use crate::rig::{PROJECT, Rig, window};
use crate::say::{assert_says, fill, has, says};
use crate::shell::{is_sound, is_walked, windows};

pub fn wide() -> Setup {
    window(1_600.0, 900.0)
}

fn sent(rig: &Rig) -> usize {
    rig.network.sent().len()
}

/// Shows what the panel at `level` holds as `view`.
pub fn shows(rig: &Rig, stage: &mut Stage<AppView>, level: usize, view: PanelView) {
    view_as(rig, stage, level, &view.name());
}

/// The panels along `names`, the last of them as `view`, with nothing sent since.
pub fn along(rig: &Rig, names: &[&str], view: PanelView) -> Stage<AppView> {
    let mut stage = panels(rig, wide());
    for name in names {
        choose(rig, &mut stage, name);
    }
    shows(rig, &mut stage, names.len(), view);
    rig.network.forget_sent();
    stage
}

/// The names of the cells of what is called `grid`.
pub fn cells_in(stage: &mut Stage<AppView>, grid: &str) -> Vec<String> {
    let tree = stage.tree();
    let found = tree.nodes.iter().find(|it| it.name == grid);
    let grid = found.unwrap_or_else(|| panic!("no {grid}"));
    let cells = tree.all("GridCell").filter(|it| tree.is_inside(it, grid));
    cells.map(|it| it.name.clone()).collect()
}

/// Opens the menu of a line of a text, which can be wider than its panel.
pub fn menu_of_line(rig: &Rig, stage: &mut Stage<AppView>, line: &str) {
    let [left, top, _, bottom] = stage.tree().starting("GridCell", line).bounds.unwrap();
    let at = (left + 20.0, f32::midpoint(top, bottom));
    stage.click_with(at, MouseButton::Right, Modifiers::none());
    rig.settle(stage);
}

pub fn in_text(rig: &Rig, stage: &mut Stage<AppView>, line: &str, offer: &str) {
    menu_of_line(rig, stage, line);
    rig.click(stage, "MenuItem", offer);
}

fn holds(stage: &mut Stage<AppView>, grid: &str, cell: &str) -> bool {
    cells_in(stage, grid).iter().any(|it| it.starts_with(cell))
}

#[test]
fn a_tree_in_a_panel_loads_what_is_below_when_it_is_opened() {
    covers!(UI: "UX-110", "FS-005", "FS-140");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    let tree = "Tree of orders";
    assert!(holds(&mut stage, tree, "o-10") && !holds(&mut stage, tree, "total"));
    on(&rig, &mut stage, "o-01", "right");
    assert!(holds(&mut stage, tree, "total"));
    assert_eq!(sent(&rig), 0, "its fields are there");
    on(&rig, &mut stage, "Collections", "enter");
    assert_eq!(sent(&rig), 1);
    on(&rig, &mut stage, "lines", "right");
    assert_eq!(sent(&rig), 2);
    assert!(holds(&mut stage, tree, "l-1"));
    // The same document in a panel of its own has them already.
    act(&rig, &mut stage, "o-01", "Show in the next panel");
    assert_eq!(heads(&mut stage), ["users", "ada", "orders", "o-01"]);
    assert!(holds(&mut stage, "Items of o-01", "lines"));
    assert_eq!(sent(&rig), 2);
    // More of its documents come as they do in a list, and what is open stays so.
    rig.click(&mut stage, "Button", "Load more: orders");
    assert!(holds(&mut stage, tree, "o-12") && holds(&mut stage, tree, "l-1"));
}

#[test]
fn everything_below_a_document_of_a_panel_is_expanded_at_once() {
    covers!(UI: "UX-110", "FS-140");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    let tree = "Tree of orders";
    act(&rig, &mut stage, "o-01", "Expand all");
    for _ in 0..6 {
        rig.settle(&mut stage);
    }
    assert!(holds(&mut stage, tree, "size"));
    assert!(sent(&rig) > 1);
    let before = sent(&rig);
    act(&rig, &mut stage, "o-01", "Collapse all");
    assert!(!holds(&mut stage, tree, "l-1") && !holds(&mut stage, tree, "total"));
    assert_eq!(sent(&rig), before);
}

#[test]
fn a_document_and_a_value_are_trees_of_what_they_hold() {
    covers!(UI: "UX-110", "FS-053", "FS-005");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::Tree);
    let tree = "Tree of ada";
    let shown = cells_in(&mut stage, tree);
    assert!(!shown.contains(&"ada".to_owned()), "{shown:?}");
    assert!(holds(&mut stage, tree, "age") && holds(&mut stage, tree, "orders"));
    // The filter is on the names in it, whatever is open below them.
    on(&rig, &mut stage, "address", "right");
    assert!(holds(&mut stage, tree, "city"));
    fill(&rig, &mut stage, "Filter ada", "addr");
    assert!(holds(&mut stage, tree, "city") && !holds(&mut stage, tree, "age"));
    fill(&rig, &mut stage, "Filter ada", "");
    // A line of it leads on as one of a list does.
    act(&rig, &mut stage, "address", "Show in the next panel");
    assert_eq!(heads(&mut stage), ["users", "ada", "address"]);
    shows(&rig, &mut stage, 2, PanelView::Tree);
    assert!(holds(&mut stage, "Tree of address", "city"));
    assert!(!holds(&mut stage, "Tree of address", "age"));
    act(&rig, &mut stage, "orders", "Show in the next panel");
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    // What is deeper than the lines of the panel leads nowhere.
    menu_of(&rig, &mut stage, "GridCell", "city");
    assert!(!has(&mut stage, "MenuItem", "Show in the next panel"));
    closes(&rig, &mut stage);
    assert_eq!(tabs(&mut stage).last().unwrap(), "users");
}

#[test]
fn documents_selected_in_the_tree_of_a_panel_are_deleted_from_its_collection() {
    covers!(UI: "UX-105", "SEC-061");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    select_to(&rig, &mut stage, "o-02", "o-03");
    menu_of(&rig, &mut stage, "GridCell", "o-02");
    // The query is of the documents of the tab.
    assert!(!has(&mut stage, "MenuItem", "Start after this document"));
    let delete = "Delete 2 documents of users/ada/orders…";
    rig.click(&mut stage, "MenuItem", delete);
    assert_says(&mut stage, "users/ada/orders/o-03");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 2 documents");
    for (path, there) in [("o-01", true), ("o-02", false), ("o-03", false)] {
        let path = format!("users/ada/orders/{path}");
        assert_eq!(held(&rig, &path).is_some(), there, "{path}");
    }
    assert!(held(&rig, "users/ada").is_some());
    // With one that cannot be read, nothing is done with all of it at once.
    rig.network.firestore(|firestore| {
        let held = json!({"x": {"heldType": 1}});
        firestore.put(DEFAULT, "users/ada/orders/z-held", held);
    });
    rig.click(&mut stage, "Button", "Load more: orders");
    rig.network.forget_sent();
    let line = stage.tree().starting("GridCell", "o-04").clone();
    stage.click(&line);
    rig.press(&mut stage, "secondary-a delete");
    assert_says(&mut stage, "cannot be read here");
    assert!(!has(&mut stage, "Dialog", "Delete 9 documents?"));
    assert_eq!(rig.network.commits(), 1);
    assert!(held(&rig, "users/ada/orders/o-04").is_some());
}

/// All of the lines of one document are not everything that a collection holds.
#[test]
fn a_document_whose_lines_are_all_selected_is_one_that_was_picked() {
    covers!(UI: "SEC-061", "UX-105");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let held = json!({"x": {"heldType": 1}});
        firestore.put(DEFAULT, "users/z-held", held);
    });
    let mut stage = along(&rig, &["ada"], PanelView::Tree);
    assert_says(&mut stage, "1 document cannot be read here");
    on(&rig, &mut stage, "age", "secondary-a");
    rig.press(&mut stage, "secondary-k");
    stage.enter(">delete the document");
    rig.settle(&mut stage);
    rig.click(&mut stage, "ListBoxOption", "Delete the document ada…");
    rig.click(&mut stage, "Button", "Delete the document");
    assert!(held(&rig, "users/ada").is_none());
}

/// The text of a tab, whose menu is open while the tab goes over to its panels.
#[test]
fn a_text_that_is_not_in_front_any_more_is_not_copied() {
    covers!(UI: "UX-111");
    let rig = deep();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "JSON");
    stage.set_clipboard("before");
    let line = stage.tree().all("GridCell").nth(1).unwrap().name.clone();
    menu_of_line(&rig, &mut stage, &line);
    assert!(has(&mut stage, "MenuItem", "Copy all"));
    stage.change(|view, window, cx| view.show_panels(window, cx));
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Copy all");
    assert_says(&mut stage, "It is not shown any more, so nothing was done.");
    assert_eq!(stage.clipboard().unwrap(), "before");
}

#[test]
fn the_names_in_the_tree_of_a_panel_are_as_wide_as_the_user_makes_them() {
    covers!(UI: "UX-208", "UX-101");
    let rig = deep();
    let wide_in = |stage: &mut Stage<AppView>, grid: &str| {
        let tree = stage.tree();
        let grid = tree.nodes.iter().find(|it| it.name == grid).unwrap();
        let mut heads = tree.all("ColumnHeader");
        let head = heads.find(|it| it.name == "Name" && tree.is_inside(it, grid));
        head.unwrap().bounds.unwrap()
    };
    let drag = |stage: &mut Stage<AppView>, grid: &str| {
        let [left, top, right, bottom] = wide_in(stage, grid);
        let at = (right - 3.0, f32::midpoint(top, bottom));
        stage.drag(at, (at.0 + 40.0, at.1));
        rig.settle(stage);
        let [now_left, _, now, _] = wide_in(stage, grid);
        let grown = (now - now_left) - (right - left);
        assert!((grown - 40.0).abs() < 1.0, "{grid}: {grown}");
        now - now_left
    };
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    shows(&rig, &mut stage, 1, PanelView::Tree);
    drag(&mut stage, "Tree of ada");
    // That of documents is of their path, in tabs too.
    let given = drag(&mut stage, "Tree of orders");
    menu_of(&rig, &mut stage, "GridCell", "orders");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    rig.click(&mut stage, "RadioButton", "Tree");
    let [left, _, right, _] = stage.node("ColumnHeader", "Name").bounds.unwrap();
    assert!((right - left - given).abs() < 1.0, "{given}");
}

#[test]
fn the_json_of_a_panel_is_read_folded_and_copied_there() {
    covers!(UI: "UX-111", "FS-053");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::Json);
    let text = "JSON of ada";
    assert_says(
        &mut stage,
        "Read-only. Typed JSON keeps the type of every value.",
    );
    assert!(cells_in(&mut stage, text).concat().contains("Lisbon"));
    assert!(!stage.tree().nodes.iter().any(|it| it.name == "Filter ada"));
    let line = cells_in(&mut stage, text).remove(1);
    in_text(&rig, &mut stage, &line, "Copy all");
    let copied = stage.clipboard().unwrap();
    assert!(copied.contains("Ada Example") && !copied.contains("Berto"));
    let all = cells_in(&mut stage, text).len();
    in_text(&rig, &mut stage, &line, "Fold all");
    let first = cells_in(&mut stage, text);
    assert!(first.len() < all, "{first:?}");
    in_text(&rig, &mut stage, &first[0], "Unfold all");
    assert_eq!(cells_in(&mut stage, text).len(), all);
    in_text(&rig, &mut stage, &line, "Show as plain JSON");
    assert_says(
        &mut stage,
        "Read-only. Plain JSON loses the types of values.",
    );
    in_text(&rig, &mut stage, &line, "Copy all");
    assert_ne!(stage.clipboard().unwrap(), copied);
    in_text(&rig, &mut stage, &line, "Show as Typed JSON");
    // The text of a value is of that alone, and the first stays as it is.
    shows(&rig, &mut stage, 1, PanelView::List);
    choose(&rig, &mut stage, "address: ");
    shows(&rig, &mut stage, 2, PanelView::Json);
    let value = cells_in(&mut stage, "JSON of address").concat();
    assert!(value.contains("Lisbon") && !value.contains("Ada Example"));
    assert_eq!(sent(&rig), 0);
    // A menu that is open does nothing with a text that is not shown any more.
    let line = cells_in(&mut stage, "JSON of address").remove(0);
    menu_of_line(&rig, &mut stage, &line);
    stage.change(|view, window, cx| view.view_panel(2, PanelView::List, window, cx));
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Copy all");
    assert_says(&mut stage, "It is not shown any more, so nothing was done.");
}

#[test]
fn the_json_of_documents_is_of_those_that_pass_and_all_is_refused_while_one_is_unread() {
    covers!(UI: "SEC-061", "FS-053", "UX-111");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let held = json!({"x": {"heldType": 1}});
        firestore.put(DEFAULT, "users/ada/orders/z-held", held);
    });
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Json);
    let text = "JSON of orders";
    fill(&rig, &mut stage, "Filter orders", "o-1");
    let shown = cells_in(&mut stage, text).concat();
    assert!(shown.contains("o-10") && !shown.contains("o-02"), "{shown}");
    fill(&rig, &mut stage, "Filter orders", "");
    let line = cells_in(&mut stage, text).remove(1);
    in_text(&rig, &mut stage, &line, "Copy all");
    let copied = stage.clipboard().unwrap();
    assert!(copied.contains("o-02"));
    rig.click(&mut stage, "Button", "Load more: orders");
    menu_of_line(&rig, &mut stage, &line);
    let tree = stage.tree();
    let all = tree.starting("MenuItem", "Copy all").clone();
    assert!(all.disabled, "{all:?}");
    closes(&rig, &mut stage);
}

#[test]
fn the_text_of_a_panel_leads_to_editing_its_document() {
    covers!(UI: "UX-111");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders", "o-01"], PanelView::Json);
    let line = cells_in(&mut stage, "JSON of o-01").remove(1);
    in_text(&rig, &mut stage, &line, "Edit as Typed JSON");
    let editor = stage.node("MultilineTextInput", "Fields as Typed JSON");
    assert!(editor.value.contains("total"), "{}", editor.value);
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn every_entry_of_a_menu_of_a_panel_is_in_the_palette() {
    covers!(UI: "UX-028", "FS-301");
    let rig = deep();
    for (view, line) in [
        (PanelView::Tree, "address"),
        (PanelView::Tree, "orders"),
        (PanelView::Tree, "age"),
        (PanelView::Json, "{"),
    ] {
        let mut stage = along(&rig, &["ada"], view);
        if view == PanelView::Json {
            menu_of_line(&rig, &mut stage, line);
        } else {
            menu_of(&rig, &mut stage, "GridCell", line);
        }
        let entries = usable(&rig, &mut stage);
        closes(&rig, &mut stage);
        palette_offers(&rig, &mut stage, &entries);
    }
}

/// A panel whose document went while a menu was open does nothing with what was meant in it.
#[test]
fn a_menu_of_what_went_does_nothing() {
    covers!(UI: "UX-105", "UX-160");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::Tree);
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    menu_of(&rig, &mut stage, "GridCell", "address");
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
    rig.network.gate.release();
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Expand all");
    assert_says(&mut stage, "nothing was done");
    assert!(!says(&mut stage, "Lisbon"));
}

#[test]
fn the_keys_open_what_a_tree_and_a_text_show() {
    covers!(UI: "UX-121", "UX-120");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    on(&rig, &mut stage, "o-02", "right down");
    assert_eq!(in_use(&mut stage), "orders");
    assert_eq!(stage.tree().focused().unwrap().name, "total");
    rig.press(&mut stage, "left left");
    assert!(!holds(&mut stage, "Tree of orders", "total"));
    // Enter opens a document, as in the tree of a tab.
    rig.press(&mut stage, "enter");
    assert_eq!(tabs(&mut stage).last().unwrap(), "o-02");
}

#[test]
fn a_place_without_a_document_has_no_text() {
    covers!(UI: "UX-160", "UX-111");
    let rig = deep();
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/zoe/orders/o-1", json!({}));
    });
    let mut stage = panels(&rig, wide());
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(
        &mut stage,
        "MenuItem",
        "Show paths without documents in users",
    );
    choose(&rig, &mut stage, "zoe");
    shows(&rig, &mut stage, 1, PanelView::Json);
    assert_says(&mut stage, "There is no document at this path.");
    assert!(!says(&mut stage, "Read-only."));
}

#[test]
fn trees_and_texts_of_panels_are_spoken_and_walked_at_every_width() {
    covers!(UI: "UX-044", "UX-121");
    let rig = deep();
    for (view, name) in [
        (PanelView::Tree, "panels-tree"),
        (PanelView::Json, "panels-json"),
    ] {
        let mut stage = along(&rig, &["ada", "orders"], view);
        for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
            rig.adapt(&mut stage, setup);
            is_sound(name, setup, &mut stage);
            is_walked(name, setup.width, &mut stage);
        }
    }
}

#[test]
fn pictures_of_trees_and_texts_in_panels() {
    covers!(UI: "UX-046");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    on(&rig, &mut stage, "o-01", "right");
    shows(&rig, &mut stage, 1, PanelView::Tree);
    drawn(&rig, &mut stage, "panels-tree");
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Json);
    shows(&rig, &mut stage, 1, PanelView::Json);
    let line = cells_in(&mut stage, "JSON of orders").remove(0);
    let node = stage.tree().starting("GridCell", &line).clone();
    stage.push(node.middle(), MouseButton::Left, Modifiers::none(), 1);
    rig.settle(&mut stage);
    drawn(&rig, &mut stage, "panels-json");
}

/// The menu of a line of a text goes on with the text that it was opened over, and no other.
#[test]
fn copy_all_of_a_text_takes_no_text_that_came_in_its_place() {
    covers!(UI: "UX-111");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::Json);
    stage.set_clipboard("before");
    let line = cells_in(&mut stage, "JSON of ada").remove(1);
    menu_of_line(&rig, &mut stage, &line);
    // The second of the users is berto.
    stage.change(|view, window, cx| {
        view.choose_in_panel(0, 1, window, cx);
        view.view_panel(1, PanelView::Json, window, cx);
    });
    rig.settle(&mut stage);
    assert!(!cells_in(&mut stage, "JSON of berto").is_empty());
    rig.click(&mut stage, "MenuItem", "Copy all");
    assert_says(&mut stage, "It is not shown any more, so nothing was done.");
    assert_eq!(stage.clipboard().unwrap(), "before");
}

#[test]
fn the_key_that_deletes_takes_no_more_than_the_panel_shows() {
    covers!(UI: "UX-105", "SEC-061");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "address"], PanelView::Json);
    let line = cells_in(&mut stage, "JSON of address").remove(1);
    let cell = stage.tree().starting("GridCell", &line);
    stage.click(&cell);
    rig.press(&mut stage, "delete");
    assert_says(&mut stage, "Show the panel as a tree to remove a field.");
    let asks = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        tree.all("Dialog").chain(tree.all("AlertDialog")).count()
    };
    assert_eq!(asks(&mut stage), 0);
    menu_of_line(&rig, &mut stage, &line);
    assert!(!has(&mut stage, "MenuItem", "Delete the document…"));
    closes(&rig, &mut stage);
    // As a tree, the field that is active goes, after its question.
    shows(&rig, &mut stage, 2, PanelView::Tree);
    on(&rig, &mut stage, "city", "delete");
    assert_says(&mut stage, "city");
    assert_eq!(asks(&mut stage), 1);
    rig.press(&mut stage, "escape");
    assert_eq!(asks(&mut stage), 0);
}

/// In the tree of a panel and in that of the tab alike.
#[test]
fn several_fields_are_not_removed_as_if_one_were_selected() {
    covers!(UI: "UX-104", "UX-105");
    let rig = deep();
    let of_panel = along(&rig, &["ada"], PanelView::Tree);
    let mut of_tab = crate::below::tree(&rig);
    on(&rig, &mut of_tab, "ada", "right");
    for mut stage in [of_panel, of_tab] {
        on(&rig, &mut stage, "age", "secondary-a delete");
        let said = "Several fields are selected, and they are removed one at a time.";
        assert_says(&mut stage, said);
        assert!(!has(&mut stage, "Dialog", "Remove a field"));
        on(&rig, &mut stage, "age", "delete");
        assert_says(&mut stage, "Remove");
        let tree = stage.tree();
        let asked = tree.all("Dialog").chain(tree.all("AlertDialog")).count();
        assert_eq!(asked, 1);
    }
    assert_eq!(rig.network.commits(), 0);
}
