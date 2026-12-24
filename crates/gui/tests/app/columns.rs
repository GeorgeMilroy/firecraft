//! What the headers of the table do: sorting on the server, and the layout of the columns.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::Modifiers;

use crate::firestore::{collection, ids, menu_of, select, stocked, tabs};
use crate::pictures::{first, pictures};
use crate::querying::{as_json, condition, last, queries, run};
use crate::rig::Rig;
use crate::say::{assert_says, has};

fn sent(rig: &Rig) -> usize {
    rig.network.sent().len()
}

fn items(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    tree.all("MenuItem").map(|one| one.name.clone()).collect()
}

#[test]
fn a_header_offers_the_order_of_the_server_and_says_what_it_does() {
    covers!(UI: "UX-103");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let before = sent(&rig);
    // More may exist, so that a click sorts nothing without saying so.
    let header = stage.tree().starting("ColumnHeader", "number");
    stage.click(&header);
    rig.settle(&mut stage);
    let offered = items(&mut stage);
    assert_eq!(offered[0], "Sort loaded rows only, rising");
    let server = stage.node("MenuItem", "Sort on the server");
    for part in ["runs it", "first page is read again", "index"] {
        assert!(server.description.contains(part), "{}", server.description);
    }
    pictures(&rig, &mut stage, "sort-menu", true);
    assert_eq!(sent(&rig), before);
    rig.click(&mut stage, "MenuItem", "Sort on the server");
    rig.click(&mut stage, "MenuItem", "Falling");
    assert_eq!(sent(&rig), before.saturating_add(1));
    assert_eq!(ids(&mut stage)[0], "0129");
    assert_says(&mut stage, "Sorted by the server");
    // The order is in the query that is in view.
    assert!(has(&mut stage, "Button", "Run"));
    assert_says(
        &mut stage,
        "Documents without the field number are not returned.",
    );
    pictures(&rig, &mut stage, "sort-on-the-server", false);
}

#[test]
fn sorting_on_the_server_says_that_it_runs_what_was_written_since() {
    covers!(UI: "UX-103");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let note = |stage: &mut Stage<AppView>| {
        menu_of(&rig, stage, "ColumnHeader", "age");
        let server = stage.node("MenuItem", "Sort on the server");
        rig.press(stage, "escape");
        server.description
    };
    let written = "Runs the query as it is written now, which is not the one that was run last";
    assert!(!note(&mut stage).contains(written));
    rig.click(&mut stage, "Button", "Query");
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    let said = note(&mut stage);
    for part in [written, "first page is read again", "index"] {
        assert!(said.contains(part), "{said}");
    }
    menu_of(&rig, &mut stage, "ColumnHeader", "age");
    pictures(&rig, &mut stage, "sort-menu-unrun", true);
    rig.adapt(&mut stage, first());
    rig.press(&mut stage, "escape");
    // Once it was run there is nothing else in it.
    run(&rig, &mut stage);
    assert!(!note(&mut stage).contains(written));
    // It does what it says.
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    stage.press("secondary-a");
    stage.enter("Berto Example");
    rig.settle(&mut stage);
    assert!(note(&mut stage).contains(written));
    let before = queries(&rig);
    menu_of(&rig, &mut stage, "ColumnHeader", "age");
    rig.click(&mut stage, "MenuItem", "Sort on the server");
    rig.click(&mut stage, "MenuItem", "Falling");
    assert_eq!(queries(&rig), before.saturating_add(1));
    assert!(!note(&mut stage).contains(written));
}

#[test]
fn an_order_the_query_cannot_take_says_why() {
    covers!(UI: "UX-103", "FS-050");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.click(&mut stage, "Button", "Query");
    as_json(&rig, &mut stage);
    let text = stage.node("MultilineTextInput", "Query as JSON");
    stage.click(&text);
    stage.press("secondary-a");
    stage.enter("{ \"from\": ");
    rig.settle(&mut stage);
    menu_of(&rig, &mut stage, "ColumnHeader", "number");
    let server = stage.node("MenuItem", "Sort on the server");
    assert!(server.description.contains("Finish it or clear it"));
    assert!(server.disabled);
    rig.press(&mut stage, "escape");
    let text = stage.node("MultilineTextInput", "Query as JSON");
    assert_eq!(text.value, "{ \"from\": ");
}

/// A window that shows every column of the users.
pub fn wide() -> Setup {
    Setup::new(1_920.0, 1_080.0)
}

/// The headers in the order they are drawn, without the types.
pub fn headers(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let mut all: Vec<_> = tree.all("ColumnHeader").collect();
    all.sort_by(|a, b| a.middle().0.total_cmp(&b.middle().0));
    all.iter().map(|header| header.name.clone()).collect()
}

pub fn of_header(rig: &Rig, stage: &mut Stage<AppView>, column: &str, choice: &str) {
    menu_of(rig, stage, "ColumnHeader", column);
    rig.click(stage, "MenuItem", choice);
}

#[test]
fn a_header_moves_pins_and_hides_its_column() {
    covers!(UI: "UX-101", "UX-205");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let before = sent(&rig);
    assert_eq!(headers(&mut stage)[..4], ["ID", "active", "address", "age"]);
    menu_of(&rig, &mut stage, "ColumnHeader", "active");
    // Nothing is beside it that is not pinned.
    assert!(stage.node("MenuItem", "Move left").disabled);
    pictures(&rig, &mut stage, "column-menu", true);
    rig.click(&mut stage, "MenuItem", "Move right");
    assert_eq!(headers(&mut stage)[..4], ["ID", "address", "active", "age"]);
    of_header(&rig, &mut stage, "age", "Pin to the left edge");
    assert_eq!(headers(&mut stage)[..4], ["ID", "age", "address", "active"]);
    of_header(&rig, &mut stage, "address", "Hide the column");
    assert_eq!(headers(&mut stage)[..3], ["ID", "age", "active"]);
    assert_says(&mut stage, "1 column hidden");
    menu_of(&rig, &mut stage, "ColumnHeader", "ID");
    assert!(stage.node("MenuItem", "Hide the column").disabled);
    rig.press(&mut stage, "escape");
    assert_eq!(sent(&rig), before, "nothing was read");
    // The tab closed and opened again shows them so.
    rig.press(&mut stage, "secondary-w");
    assert!(!tabs(&mut stage).iter().any(|tab| tab.contains("users")));
    rig.click(&mut stage, "TreeItem", "users");
    assert_eq!(headers(&mut stage)[..3], ["ID", "age", "active"]);
}

#[test]
fn a_header_is_dragged_to_another_place_and_its_edge_twice_pressed_fits() {
    covers!(UI: "UX-101", "UX-201");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let middle = |stage: &mut Stage<AppView>, name: &str, share: f32| {
        let bounds = stage.node("ColumnHeader", name).bounds.unwrap();
        let x = bounds[0] + (bounds[2] - bounds[0]) * share;
        (x, f32::midpoint(bounds[1], bounds[3]))
    };
    let from = middle(&mut stage, "active", 0.5);
    let to = middle(&mut stage, "address", 0.8);
    stage.drag(from, to);
    rig.settle(&mut stage);
    assert_eq!(headers(&mut stage)[..3], ["ID", "address", "active"]);
    let sorted = stage.node("ColumnHeader", "active").sort.is_some();
    assert!(!sorted, "a drag is no click");
    // Back to where it was: no change, and a click after it counts.
    let from = middle(&mut stage, "active", 0.5);
    stage.drag(from, (from.0 + 20.0, from.1));
    rig.settle(&mut stage);
    assert_eq!(headers(&mut stage)[..3], ["ID", "address", "active"]);
    rig.click(&mut stage, "ColumnHeader", "active");
    assert!(stage.node("ColumnHeader", "active").sort.is_some());
    let width = stage.node("ColumnHeader", "address").width();
    let edge = stage.node("ColumnHeader", "address").bounds.unwrap()[2] - 3.0;
    stage.drag((edge, from.1), (edge + 60.0, from.1));
    rig.settle(&mut stage);
    let wide = stage.node("ColumnHeader", "address").width();
    assert!((wide - width - 60.0).abs() < 1.0, "{width} {wide}");
    let edge = (edge + 60.0, from.1);
    for clicks in [1, 2] {
        stage.push(edge, gpui::MouseButton::Left, Modifiers::default(), clicks);
        stage.release(edge, gpui::MouseButton::Left, Modifiers::default());
    }
    rig.settle(&mut stage);
    let fits = stage.node("ColumnHeader", "address").width();
    assert!((fits - width).abs() < 1.0, "{width} {fits}");
}

#[test]
fn the_chooser_finds_shows_and_orders_columns() {
    covers!(UI: "UX-101");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Columns");
    assert!(stage.node("CheckBox", "ID").disabled);
    rig.click(&mut stage, "CheckBox", "address");
    rig.click(&mut stage, "Button", "Move age left");
    rig.click(&mut stage, "Button", "Pin age");
    pictures(&rig, &mut stage, "columns", false);
    // The field takes what is typed, since there are more than eight.
    let search = stage.node("SearchInput", "Find a column");
    stage.click(&search);
    stage.enter("TEA");
    rig.settle(&mut stage);
    let tree = stage.tree();
    let listed: Vec<_> = tree.all("CheckBox").map(|it| it.name.clone()).collect();
    assert_eq!(listed, ["team"]);
    rig.press(&mut stage, "escape");
    assert_eq!(headers(&mut stage)[..3], ["ID", "age", "active"]);
    of_header(&rig, &mut stage, "age", "Columns…");
    rig.click(&mut stage, "Button", "Reset columns");
    rig.press(&mut stage, "escape");
    let focused = stage.tree().focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some("age"), "the focus is back");
    assert_eq!(headers(&mut stage)[..4], ["ID", "active", "address", "age"]);
}

#[test]
fn a_copy_and_a_deletion_say_what_the_table_hides() {
    covers!(UI: "UX-101", "UX-105");
    let rig = stocked();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    for name in ["address", "joined", "name", "note", "score", "tags", "team"] {
        of_header(&rig, &mut stage, name, "Hide the column");
    }
    select(&rig, &mut stage, "ada", Modifiers::default());
    select(&rig, &mut stage, "berto", Modifiers::shift());
    rig.press(&mut stage, "secondary-c");
    let copied = stage.clipboard().unwrap();
    assert_eq!(copied, "ada\ttrue\t36\nberto\tfalse\t41");
    assert_says(
        &mut stage,
        "The copy is without the 7 columns that are hidden.",
    );
    menu_of(&rig, &mut stage, "GridCell", "ada");
    let copy = stage.node("MenuItem", "Copy 2 rows as");
    assert!(
        copy.description.contains("7 columns"),
        "{}",
        copy.description
    );
    rig.click(&mut stage, "MenuItem", "Delete 2 documents…");
    assert_says(
        &mut stage,
        "The fields in the 7 columns that are hidden here are deleted too.",
    );
    pictures(&rig, &mut stage, "delete-hidden-columns", true);
}

#[test]
fn filtering_by_a_column_writes_a_condition_and_runs_nothing() {
    covers!(UI: "UX-205");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let before = sent(&rig);
    of_header(&rig, &mut stage, "age", "Filter by this column");
    let tree = stage.tree();
    let field = tree.nodes.iter().find(|node| node.value == "age");
    assert!(field.is_some(), "the condition is in view");
    assert_eq!(sent(&rig), before);
}

#[test]
fn cards_show_the_pinned_columns_first() {
    covers!(UI: "FS-021");
    let rig = stocked();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    of_header(&rig, &mut stage, "team", "Pin to the left edge");
    of_header(&rig, &mut stage, "active", "Hide the column");
    pictures(&rig, &mut stage, "cards-arranged", true);
}

#[test]
fn a_column_is_added_by_its_path_before_any_row_has_it() {
    covers!(UI: "UX-200", "UX-101");
    let rig = stocked();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    let before = sent(&rig);
    rig.click(&mut stage, "Button", "Columns");
    let add = |stage: &mut Stage<AppView>, path: &str| {
        let field = stage.node("TextInput", "Add a column");
        stage.click(&field);
        stage.press("secondary-a");
        stage.enter(path);
        rig.press(stage, "enter");
    };
    for (path, why) in [
        ("address..city", "A segment is empty"),
        ("a-b", "goes in backquotes"),
        ("__name__", "a column of its own"),
        ("team", "shows this column already"),
    ] {
        add(&mut stage, path);
        assert_says(&mut stage, why);
        let field = stage.node("TextInput", "Add a column");
        assert_eq!(field.value, path, "it is there to be put right");
    }
    pictures(&rig, &mut stage, "columns-add-refused", true);
    rig.adapt(&mut stage, wide());
    add(&mut stage, "address.city");
    let field = stage.node("TextInput", "Add a column");
    assert!(field.value.is_empty());
    let focused = stage.tree().focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some("Add a column"));
    add(&mut stage, "`not yet`.there");
    pictures(&rig, &mut stage, "columns-added", false);
    rig.adapt(&mut stage, wide());
    rig.press(&mut stage, "escape");
    let there = headers(&mut stage);
    let at = there.iter().position(|name| name == "address");
    let next = at.and_then(|at| there.get(at.saturating_add(1)));
    assert_eq!(next.map(String::as_str), Some("address.city"));
    let cells = stage.tree();
    let lisbon = cells
        .all("GridCell")
        .filter(|it| it.name.contains("Lisbon"));
    assert!(lisbon.count() >= 6);
    pictures(&rig, &mut stage, "columns-added-table", true);
    rig.adapt(&mut stage, wide());
    of_header(&rig, &mut stage, "address.city", "Remove the column");
    assert!(!headers(&mut stage).contains(&"address.city".to_owned()));
    rig.click(&mut stage, "Button", "Columns");
    assert!(has(&mut stage, "CheckBox", "`not yet`.there"));
    rig.click(&mut stage, "Button", "Remove `not yet`.there");
    assert!(!has(&mut stage, "CheckBox", "`not yet`.there"));
    assert_eq!(sent(&rig), before, "nothing is asked of the server");
}

#[test]
fn a_map_is_split_into_columns_and_put_together_again() {
    covers!(UI: "UX-106");
    let rig = stocked();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    let before = sent(&rig);
    menu_of(&rig, &mut stage, "ColumnHeader", "team");
    let split = "Split into a column for each field";
    assert!(!items(&mut stage).contains(&split.to_owned()), "no map");
    rig.press(&mut stage, "escape");
    of_header(&rig, &mut stage, "address", split);
    let there = headers(&mut stage);
    assert!(!there.contains(&"address".to_owned()));
    let at = there.iter().position(|name| name == "address.city");
    let next = at.and_then(|at| there.get(at.saturating_add(1)));
    assert_eq!(next.map(String::as_str), Some("address.geo"));
    assert!(!has(&mut stage, "Button", "1 column hidden"));
    pictures(&rig, &mut stage, "columns-split", false);
    rig.adapt(&mut stage, wide());
    menu_of(&rig, &mut stage, "ColumnHeader", "address.city");
    pictures(&rig, &mut stage, "columns-split-menu", true);
    rig.adapt(&mut stage, wide());
    rig.click(&mut stage, "MenuItem", "Show address as one column");
    let there = headers(&mut stage);
    assert!(there.contains(&"address".to_owned()));
    assert!(!there.iter().any(|name| name.starts_with("address.")));
    rig.click(&mut stage, "Button", "Columns");
    rig.click(&mut stage, "Button", "Split address into its fields");
    rig.press(&mut stage, "escape");
    assert!(headers(&mut stage).contains(&"address.geo".to_owned()));
    assert_eq!(sent(&rig), before, "nothing is asked of the server");
}
