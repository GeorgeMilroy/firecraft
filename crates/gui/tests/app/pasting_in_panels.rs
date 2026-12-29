//! Blocks of cells and pasting in the tables of the panels (UX-214): what is pasted goes to the
//! collection that it was asked for in, which the dialog names, and to no other. The clipboard is
//! the one of the test.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::below::deep;
use crate::blocks::drag;
use crate::changing::undo;
use crate::elsewhere::turned;
use crate::firestore::{DEFAULT, collection, menu_of, select, stocked};
use crate::guarded::mark;
use crate::menus::{closes, palette_offers};
use crate::panel_views::{along, cells_in, shows, wide};
use crate::panels::{choose, drawn, heads, panels};
use crate::pictures::first;
use crate::pressing::in_a_browser;
use crate::querying::last;
use crate::rig::{PROJECT, Rig, window};
use crate::say::{assert_says, has, says};
use crate::sheets::group_in_panels;

const DIALOG: &str = "Paste into the table";
const ELSEWHERE: &str = "Another place is shown or in use there now, so nothing was pasted.";
/// The collection of the panel in use, whose documents have the names of those of the tab.
const BELOW: &str = "users/ada/users";
const BESIDE: &str = "users/berto/users";

fn number(text: &str) -> Value {
    json!({"integerValue": text})
}

/// Users below two of the users, with the same IDs and the same field.
fn twins() -> Rig {
    let rig = stocked();
    users_below(&rig);
    rig
}

fn users_below(rig: &Rig) {
    rig.network.firestore(|firestore| {
        for (path, age) in [
            (format!("{BELOW}/ada"), "701"),
            (format!("{BELOW}/berto"), "702"),
            (format!("{BESIDE}/ada"), "703"),
            (format!("{BESIDE}/berto"), "704"),
        ] {
            firestore.put(DEFAULT, &path, json!({"age": number(age)}));
        }
    });
}

fn field(rig: &Rig, path: &str, name: &str) -> Option<Value> {
    crate::editing::held(rig, path)?.get(name).cloned()
}

/// The ages of all that have the names, those of the tab first.
fn ages(rig: &Rig) -> Vec<Value> {
    let all = ["users", BELOW, BESIDE].into_iter();
    let all = all.flat_map(|of| ["ada", "berto"].map(|id| format!("{of}/{id}")));
    all.map(|path| field(rig, &path, "age").unwrap()).collect()
}

fn paste(rig: &Rig, stage: &mut Stage<AppView>, cell: &str, text: &str) {
    select(rig, stage, cell, Modifiers::none());
    stage.set_clipboard(text);
    rig.press(stage, "secondary-v");
}

fn into(stage: &mut Stage<AppView>, path: &str) {
    assert!(has(stage, "Dialog", DIALOG), "{path}");
    assert_says(stage, &format!("It writes to the collection {path}."));
}

fn types_the_project(rig: &Rig, stage: &mut Stage<AppView>) {
    let typed = stage.tree().starting("TextInput", "Type the project ID");
    stage.click(&typed);
    stage.enter(PROJECT);
    rig.settle(stage);
}

/// Agrees to a paste into two documents of the live project.
fn agrees(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Paste into 2 documents");
    types_the_project(rig, stage);
    rig.click(stage, "Button", "Paste into 2 documents");
}

/// `few` in panels: two of them with a number, and two totals below the first of them, both
/// collections as tables.
fn few(rig: &Rig) -> Stage<AppView> {
    rig.network.firestore(|firestore| {
        for (id, count) in [("a", "36"), ("b", "41")] {
            firestore.put(
                DEFAULT,
                &format!("few/{id}"),
                json!({"count": number(count)}),
            );
        }
        for (id, total) in [("x", 2.0), ("y", 3.0)] {
            let fields = json!({"total": {"doubleValue": total}});
            firestore.put(DEFAULT, &format!("few/a/totals/{id}"), fields);
        }
    });
    let mut stage = rig.mount(wide());
    collection(rig, &mut stage, "few");
    rig.click(&mut stage, "RadioButton", "Panels");
    choose(rig, &mut stage, "a");
    choose(rig, &mut stage, "totals");
    shows(rig, &mut stage, 2, PanelView::Table);
    shows(rig, &mut stage, 0, PanelView::Table);
    rig.network.forget_sent();
    stage
}

#[test]
fn a_block_of_one_panel_is_copied_and_pasted_into_another_with_its_types() {
    covers!(UI: "UX-105", "UX-206", "FS-218", "UX-214", "FS-023");
    let rig = stocked();
    let mut stage = few(&rig);
    drag(&rig, &mut stage, "36", "41");
    assert_says(&mut stage, "2 × 1 cells");
    assert!(!says(&mut stage, "2 selected"));
    assert_eq!(stage.clipboard(), None, "taking it copies nothing");
    rig.press(&mut stage, "secondary-shift-c");
    let typed: Value = serde_json::from_str(&stage.clipboard().unwrap()).unwrap();
    assert_eq!(typed, json!([{"count": 36}, {"count": 41}]));
    menu_of(&rig, &mut stage, "GridCell", "41");
    rig.click(&mut stage, "MenuItem", "Copy 2 × 1 cells");
    assert_eq!(stage.clipboard().unwrap(), "36\n41");
    stage.set_clipboard("before");
    rig.press(&mut stage, "secondary-c");
    assert_eq!(stage.clipboard().unwrap(), "36\n41");

    // The totals are Double, and stay so.
    select(&rig, &mut stage, "2.0", Modifiers::none());
    rig.press(&mut stage, "secondary-v");
    into(&mut stage, "few/a/totals");
    assert_says(&mut stage, "It falls on 2 documents.");
    for part in ["few/a/totals/x", "36.0, Double", "41.0, Double"] {
        assert_says(&mut stage, part);
    }
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    agrees(&rig, &mut stage);
    assert_eq!(rig.network.commits(), 1);
    let totals = |rig: &Rig| {
        ["x", "y"].map(|id| {
            let total = field(rig, &format!("few/a/totals/{id}"), "total").unwrap();
            total["doubleValue"].as_f64().unwrap()
        })
    };
    assert_eq!(totals(&rig), [36.0, 41.0]);
    assert_eq!(field(&rig, "few/a", "count"), Some(number("36")));
    undo(&rig, &mut stage);
    types_the_project(&rig, &mut stage);
    rig.confirm(&mut stage);
    assert_eq!(totals(&rig), [2.0, 3.0]);
}

#[test]
fn a_block_in_a_panel_is_taken_and_given_up_as_in_a_table() {
    covers!(UI: "UX-105", "UX-206", "FS-216", "UX-207", "UX-028");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    select(&rig, &mut stage, "o-02", Modifiers::none());
    rig.press(&mut stage, "shift-right shift-down");
    assert_says(&mut stage, "2 × 2 cells");
    // It is said by the panel, and not of the documents of the tab.
    let tree = stage.tree();
    let said = tree.nodes.iter().filter(|it| it.name == "2 × 2 cells");
    let [_, bottom, ..] = tree
        .get("Button", "Filter loaded rows of users")
        .bounds
        .unwrap();
    let above = said
        .map(|it| it.bounds.unwrap()[3] < bottom)
        .collect::<Vec<_>>();
    assert_eq!(above, [true]);
    drop(tree);
    rig.press(&mut stage, "secondary-c");
    let copied = stage.clipboard().unwrap();
    assert!(
        copied.starts_with("o-02\t2") && copied.contains("\no-03\t3"),
        "{copied}"
    );
    let offers = ["Copy 2 × 2 cells", "Copy the value", "Paste here"].map(String::from);
    palette_offers(&rig, &mut stage, &offers.into_iter().collect());
    // Its documents are not deleted.
    rig.press(&mut stage, "delete");
    assert_says(&mut stage, "Cells are taken, and not the documents");
    assert_eq!(stage.tree().all("AlertDialog").count(), 0);
    // One value fills the first cell alone, whichever was reached last.
    drag(&rig, &mut stage, "3.0", "2.0");
    stage.set_clipboard("8");
    rig.press(&mut stage, "secondary-v");
    into(&mut stage, "users/ada/orders");
    assert_says(&mut stage, "It falls on 1 document.");
    assert_says(&mut stage, "users/ada/orders/o-02");
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "escape");
    assert!(!says(&mut stage, "2 × 1 cells"));
    // With Ctrl rows are selected, and no cells.
    let from = stage.tree().starting("GridCell", "o-02").middle();
    let to = stage.tree().starting("GridCell", "o-04").middle();
    stage.push(from, MouseButton::Left, Modifiers::control(), 1);
    stage.pull(to);
    stage.release(to, MouseButton::Left, Modifiers::control());
    rig.settle(&mut stage);
    assert_says(&mut stage, "3 selected");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_drag_in_a_panel_takes_rows_from_the_numbers_and_with_shift_and_cells_else() {
    covers!(UI: "UX-207", "UX-105", "FS-216");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    let mut drags = |numbers: bool, held: Modifiers| {
        let tree = stage.tree();
        let from = tree.starting("GridCell", "o-02").clone();
        let to = tree.starting("GridCell", "3.0").middle();
        let (x, y) = from.middle();
        // The numbers are before the first column.
        let from = if numbers {
            (from.bounds.unwrap()[0] - 8.0, y)
        } else {
            (x, y)
        };
        drop(tree);
        stage.push(from, MouseButton::Left, held, 1);
        stage.pull(to);
        stage.release(to, MouseButton::Left, held);
        rig.settle(&mut stage);
        let taken = ["2 × 2 cells", "2 selected", "3 selected"];
        taken.map(|it| says(&mut stage, it))
    };
    assert_eq!(drags(false, Modifiers::none()), [true, false, false]);
    assert_eq!(drags(true, Modifiers::none()), [false, true, false]);
    // The rows go from the one that was selected last, `o-02`, to the one that is reached.
    assert_eq!(drags(false, Modifiers::shift()), [false, true, false]);
}

/// What happens to the panels while the menu of a cell is open.
type Meanwhile = fn(&Rig, &mut Stage<AppView>);

fn choose_at(rig: &Rig, stage: &mut Stage<AppView>, level: usize, row: usize) {
    stage.change(|view, window, cx| view.choose_in_panel(level, row, window, cx));
    rig.settle(stage);
}

fn view_last(rig: &Rig, stage: &mut Stage<AppView>, view: PanelView) {
    stage.change(|app, window, cx| app.view_panel(2, view, window, cx));
    rig.settle(stage);
}

fn reads_again(rig: &Rig, stage: &mut Stage<AppView>, last: usize) {
    for level in 0..=last {
        stage.change(|view, window, cx| view.read_again(level, window, cx));
        rig.settle(stage);
    }
}

/// The panel of the same place under another of the users stands where the one was.
fn replaced(rig: &Rig, stage: &mut Stage<AppView>) {
    choose_at(rig, stage, 0, 1);
    choose_at(rig, stage, 1, 0);
    view_last(rig, stage, PanelView::Table);
    assert_eq!(heads(stage), ["users", "berto", "users"]);
}

#[test]
fn a_paste_goes_to_no_place_that_came_after_it_was_asked_for() {
    covers!(UI: "UX-206", "UX-214", "FS-218");
    let gone = "The row is not shown any more, so nothing was pasted.";
    let no_table = "The table is not shown there any more, so nothing was pasted.";
    let cases: [(&str, Meanwhile, &str); 12] = [
        (
            "of another project",
            |rig, stage| {
                turned(rig, "Shop, live");
                rig.settle(stage);
            },
            ELSEWHERE,
        ),
        (
            "closed",
            |rig, stage| choose_at(rig, stage, 0, 1),
            ELSEWHERE,
        ),
        ("replaced", replaced, ELSEWHERE),
        (
            "replaced and in use",
            |rig, stage| {
                replaced(rig, stage);
                stage.change(|view, window, cx| view.use_in_panels(2, window, cx));
                rig.settle(stage);
            },
            ELSEWHERE,
        ),
        (
            "not in use",
            |rig, stage| choose_at(rig, stage, 1, 0),
            ELSEWHERE,
        ),
        (
            "a list",
            |rig, stage| view_last(rig, stage, PanelView::List),
            no_table,
        ),
        (
            "a tree",
            |rig, stage| view_last(rig, stage, PanelView::Tree),
            no_table,
        ),
        (
            "a text",
            |rig, stage| view_last(rig, stage, PanelView::Json),
            no_table,
        ),
        (
            "not read again",
            |rig, stage| reads_again(rig, stage, 0),
            no_table,
        ),
        (
            "read again, with one before it",
            |rig, stage| {
                rig.network.firestore(|firestore| {
                    let fields = json!({"age": number("700")});
                    firestore.put(DEFAULT, &format!("{BELOW}/aaa"), fields);
                });
                reads_again(rig, stage, 2);
                assert!(has(stage, "GridCell", "aaa"));
            },
            "",
        ),
        (
            "the row is gone",
            |rig, stage| {
                let path = format!("{BELOW}/ada");
                rig.network
                    .firestore(|firestore| firestore.remove(DEFAULT, &path));
                reads_again(rig, stage, 2);
            },
            gone,
        ),
        (
            "the column is gone",
            |rig, stage| {
                rig.network.firestore(|firestore| {
                    for id in ["ada", "berto"] {
                        let fields = json!({"size": number("1")});
                        firestore.put(DEFAULT, &format!("{BELOW}/{id}"), fields);
                    }
                });
                reads_again(rig, stage, 2);
            },
            "The column is not shown any more, so nothing was pasted.",
        ),
    ];
    for (case, meanwhile, refused) in cases {
        let rig = twins();
        let mut stage = along(&rig, &["ada", "users"], PanelView::Table);
        stage.set_clipboard("9");
        menu_of(&rig, &mut stage, "GridCell", "701");
        meanwhile(&rig, &mut stage);
        assert!(has(&mut stage, "MenuItem", "Paste here…"), "{case}");
        rig.click(&mut stage, "MenuItem", "Paste here…");
        if refused.is_empty() {
            into(&mut stage, BELOW);
            assert_says(&mut stage, &format!("{BELOW}/ada"));
            assert!(!says(&mut stage, &format!("{BELOW}/aaa")));
            rig.press(&mut stage, "escape");
        } else {
            assert_says(&mut stage, refused);
        }
        assert!(!has(&mut stage, "Dialog", DIALOG), "{case}");
        // The key means what is in use now, and never the collection of the tab.
        rig.press(&mut stage, "secondary-v");
        assert!(
            !says(&mut stage, "It writes to the collection users."),
            "{case}"
        );
        assert_eq!(rig.network.commits(), 0, "{case}");
    }
}

#[test]
fn the_menu_over_any_cell_of_a_block_pastes_from_its_first_one() {
    covers!(UI: "UX-206", "UX-105");
    let rig = twins();
    rig.network.firestore(|firestore| {
        for (id, age, size) in [("ada", "701", "801"), ("berto", "702", "802")] {
            let fields = json!({"age": number(age), "size": number(size)});
            firestore.put(DEFAULT, &format!("{BELOW}/{id}"), fields);
        }
    });
    let mut stage = along(&rig, &["ada", "users"], PanelView::Table);
    drag(&rig, &mut stage, "701", "802");
    assert_says(&mut stage, "2 × 2 cells");
    stage.set_clipboard("9");
    menu_of(&rig, &mut stage, "GridCell", "802");
    rig.click(&mut stage, "MenuItem", "Paste here…");
    into(&mut stage, BELOW);
    rig.click(&mut stage, "Button", "Paste into 1 document");
    let now =
        |id: &str| ["age", "size"].map(|name| field(&rig, &format!("{BELOW}/{id}"), name).unwrap());
    assert_eq!(now("ada"), ["9", "801"].map(number));
    assert_eq!(now("berto"), ["702", "802"].map(number));
}

/// Types into the filter of the last panel, which has the name of the first one.
fn filters(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    let filter = last(stage, "SearchInput", "Filter users");
    stage.click(&filter);
    stage.press("secondary-a");
    stage.press("backspace");
    stage.enter(text);
    rig.settle(stage);
}

#[test]
fn a_block_in_a_panel_ends_when_its_cells_stand_elsewhere() {
    covers!(UI: "UX-105", "UX-207");
    let rig = twins();
    let mut stage = along(&rig, &["ada", "users"], PanelView::Table);
    let changes: [(&str, Meanwhile); 3] = [
        ("sorted", |rig, stage| {
            let tree = stage.tree();
            // The last one is of the panel in use.
            let header = tree.all("ColumnHeader").filter(|it| it.name == "age");
            let at = header.last().unwrap().middle();
            drop(tree);
            stage.click_with(at, MouseButton::Right, Modifiers::none());
            rig.settle(stage);
            let offers = stage.tree();
            let falling = offers
                .all("MenuItem")
                .find(|it| it.name.starts_with("Sort") && it.name.ends_with("falling"));
            let falling = falling.unwrap().clone();
            drop(offers);
            stage.click(&falling);
            rig.settle(stage);
        }),
        ("filtered", |rig, stage| {
            filters(rig, stage, "berto");
        }),
        ("read again", |rig, stage| {
            filters(rig, stage, "");
            drag(rig, stage, "702", "701");
            assert_says(stage, "2 × 1 cells");
            rig.click(stage, "Button", "Refresh");
            assert!(!says(stage, "2 × 1 cells"));
            rig.click(stage, "Button", "Load: users");
        }),
    ];
    for (case, change) in changes {
        if case != "read again" {
            drag(&rig, &mut stage, "701", "702");
            assert_says(&mut stage, "2 × 1 cells");
        }
        change(&rig, &mut stage);
        assert!(!says(&mut stage, "2 × 1 cells"), "{case}");
        if case == "filtered" {
            // What is pasted falls on what is shown now, and on the panel's own.
            paste(&rig, &mut stage, "702", "9");
            into(&mut stage, BELOW);
            assert_says(&mut stage, &format!("{BELOW}/berto"));
            assert!(!says(&mut stage, &format!("{BELOW}/ada")));
            rig.press(&mut stage, "escape");
        }
    }
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn the_columns_of_a_block_in_a_panel_are_copied_from_its_own_rows() {
    covers!(UI: "UX-217", "UX-105");
    let rig = twins();
    let mut stage = along(&rig, &["ada", "users"], PanelView::Table);
    drag(&rig, &mut stage, "701", "702");
    menu_of(&rig, &mut stage, "GridCell", "702");
    rig.click(&mut stage, "MenuItem", "Copy columns of 2 rows…");
    rig.click(&mut stage, "Button", "Copy");
    assert_eq!(stage.clipboard().unwrap(), "age\r\n701\r\n702\r\n");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn a_paste_over_a_row_without_a_document_is_refused_whole() {
    covers!(UI: "UX-206", "FS-008");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/ada2/notes/n", json!({}));
    });
    let mut stage = panels(&rig, wide());
    shows(&rig, &mut stage, 0, PanelView::Table);
    rig.click(&mut stage, "Button", "Actions for users");
    let offer = stage
        .tree()
        .starting("MenuItem", "Show paths without documents")
        .clone();
    stage.click(&offer);
    rig.settle(&mut stage);
    assert!(says(&mut stage, "ada2"));
    // From the document before it, over both.
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "right");
    stage.set_clipboard("false\nfalse");
    rig.press(&mut stage, "secondary-v");
    assert_says(
        &mut stage,
        "1 of the rows it falls on holds no document. Nothing was pasted.",
    );
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_paste_after_the_panel_was_changed_goes_to_what_is_shown_then() {
    covers!(UI: "UX-206", "UX-214");
    let rig = twins();
    let before = ages(&rig);
    let mut stage = along(&rig, &["ada", "users"], PanelView::Table);
    // Refreshed: until it is read again there is no table to paste into.
    rig.click(&mut stage, "Button", "Refresh");
    stage.set_clipboard("9");
    rig.press(&mut stage, "secondary-v");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    rig.click(&mut stage, "Button", "Load: users");
    paste(&rig, &mut stage, "701", "9");
    into(&mut stage, BELOW);
    rig.click(&mut stage, "Button", "Paste into 1 document");
    let mut wanted = before.clone();
    wanted[2] = number("9");
    assert_eq!(ages(&rig), wanted);
    // Replaced by one with the same documents.
    replaced(&rig, &mut stage);
    paste(&rig, &mut stage, "704", "8");
    into(&mut stage, BESIDE);
    rig.click(&mut stage, "Button", "Paste into 1 document");
    wanted[5] = number("8");
    assert_eq!(ages(&rig), wanted);
    // Another panel is used.
    shows(&rig, &mut stage, 0, PanelView::Table);
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "right right right");
    stage.set_clipboard("7");
    rig.press(&mut stage, "secondary-v");
    into(&mut stage, "users");
    rig.click(&mut stage, "Button", "Paste into 1 document");
    wanted[0] = number("7");
    assert_eq!(ages(&rig), wanted);
    assert_eq!(rig.network.commits(), 3);
}

#[test]
fn each_other_view_of_a_panel_says_where_a_paste_is_taken() {
    covers!(UI: "UX-206", "UX-160");
    let rig = twins();
    for view in [PanelView::List, PanelView::Tree, PanelView::Json] {
        let mut stage = along(&rig, &["ada", "users"], view);
        let line = match view {
            PanelView::Json => cells_in(&mut stage, "JSON of users").remove(1),
            _ => String::from("berto"),
        };
        // The last one is of the panel in use.
        let tree = stage.tree();
        let lines = tree.all("GridCell").filter(|it| it.name.starts_with(&line));
        stage.click(&lines.last().unwrap().clone());
        rig.settle(&mut stage);
        stage.set_clipboard("9");
        rig.press(&mut stage, "secondary-v");
        let said = "View the panel as a table to paste there.";
        assert_says(&mut stage, said);
        // A key that is held says it only once.
        let messages = |stage: &mut Stage<AppView>| {
            let tree = stage.tree();
            tree.all("Button").filter(|it| it.name == "Dismiss").count()
        };
        assert_eq!(messages(&mut stage), 1);
        stage.hold("secondary-v");
        stage.repeat("secondary-v");
        stage.repeat("secondary-v");
        stage.let_go("secondary-v");
        rig.settle(&mut stage);
        assert_eq!(messages(&mut stage), 2);
        assert!(!has(&mut stage, "Dialog", DIALOG));
    }
    // A document has no table, and that of its collection is named.
    let mut stage = along(&rig, &["ada"], PanelView::List);
    choose(&rig, &mut stage, "name: ");
    stage.set_clipboard("9");
    rig.press(&mut stage, "secondary-v");
    assert_says(
        &mut stage,
        "View the panel of its collection as a table to paste there.",
    );
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_read_only_database_takes_no_paste_into_a_panel() {
    covers!(UI: "UX-206", "SEC-050");
    let rig = twins();
    let mut stage = along(&rig, &["ada", "users"], PanelView::Table);
    select(&rig, &mut stage, "701", Modifiers::none());
    mark(&rig, true);
    rig.follow(&mut stage);
    stage.set_clipboard("9");
    rig.press(&mut stage, "secondary-v");
    assert_says(&mut stage, "The database is marked read-only");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    menu_of(&rig, &mut stage, "GridCell", "701");
    assert!(stage.node("MenuItem", "Paste here…").disabled);
    closes(&rig, &mut stage);
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn what_a_browser_hands_over_goes_into_the_table_of_the_panel_in_use() {
    covers!(UI: "UX-206", "SEC-033", "UX-214");
    let rig = in_a_browser();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    menu_of(&rig, &mut stage, "GridCell", "12.5");
    rig.click(&mut stage, "MenuItem", "Paste here…");
    assert_says(&mut stage, "to paste here.");
    let hands = |rig: &Rig, stage: &mut Stage<AppView>| {
        stage.change(|view, window, cx| view.hand_over("13", window, cx));
        rig.settle(stage);
    };
    hands(&rig, &mut stage);
    into(&mut stage, "users/ada/orders");
    assert_says(&mut stage, "13.0, Double");
    rig.press(&mut stage, "escape");
    // Nothing takes it where no table of documents has the focus.
    shows(&rig, &mut stage, 2, PanelView::List);
    hands(&rig, &mut stage);
    assert!(!has(&mut stage, "Dialog", DIALOG));
    // Nor on the desktop, where the key reads the clipboard itself.
    let rig = twins();
    let mut stage = along(&rig, &["ada", "users"], PanelView::Table);
    select(&rig, &mut stage, "701", Modifiers::none());
    hands(&rig, &mut stage);
    assert!(!has(&mut stage, "Dialog", DIALOG));
}

#[test]
fn a_browser_asks_for_no_text_for_a_place_that_is_not_there_any_more() {
    covers!(UI: "UX-206", "UX-214", "SEC-033");
    let cases: [(Meanwhile, &str); 3] = [
        (replaced, ELSEWHERE),
        (
            |rig, stage| {
                turned(rig, "Shop, live");
                rig.settle(stage);
            },
            ELSEWHERE,
        ),
        (
            |rig, stage| view_last(rig, stage, PanelView::List),
            "The table is not shown there any more, so nothing was pasted.",
        ),
    ];
    for (meanwhile, refused) in cases {
        let rig = in_a_browser();
        users_below(&rig);
        let mut stage = along(&rig, &["ada", "users"], PanelView::Table);
        menu_of(&rig, &mut stage, "GridCell", "701");
        meanwhile(&rig, &mut stage);
        rig.click(&mut stage, "MenuItem", "Paste here…");
        assert_says(&mut stage, refused);
        assert!(!says(&mut stage, "to paste here."), "{refused}");
    }
}

#[test]
fn a_paste_over_a_collection_group_says_that_it_is_of_several_collections() {
    covers!(UI: "UX-206", "FS-046");
    let rig = deep();
    let mut stage = group_in_panels(&rig);
    let cells: Vec<_> = stage.tree().all("GridCell").cloned().collect();
    let one = cells.iter().find(|it| it.name == "1").unwrap().clone();
    stage.click(&one);
    stage.set_clipboard("5\n6");
    rig.press(&mut stage, "secondary-v");
    assert!(has(&mut stage, "Dialog", DIALOG));
    assert_says(
        &mut stage,
        "It writes to several collections, which the paths below name.",
    );
    assert_says(&mut stage, "c/a0/c/a0b0");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn pictures_of_a_paste_into_a_panel() {
    covers!(UI: "UX-046");
    let rig = twins();
    let mut stage = panels(&rig, first());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "users");
    shows(&rig, &mut stage, 2, PanelView::Table);
    drag(&rig, &mut stage, "701", "702");
    drawn(&rig, &mut stage, "panels-block");
    stage.set_clipboard("9\n8");
    rig.press(&mut stage, "secondary-v");
    drawn(&rig, &mut stage, "panels-paste");
}

/// The table of the tab keeps the rule too: what is shown in its place is not meant.
#[test]
fn a_paste_into_the_table_of_a_tab_goes_into_no_panel() {
    covers!(UI: "UX-206", "UX-214");
    let rig = twins();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    stage.set_clipboard("9");
    menu_of(&rig, &mut stage, "GridCell", "36");
    stage.change(|view, window, cx| {
        view.show_panels(window, cx);
        view.view_panel(0, PanelView::Table, window, cx);
    });
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Paste here…");
    assert_says(&mut stage, ELSEWHERE);
    assert!(!has(&mut stage, "Dialog", DIALOG));
    // In a narrow window the panel that is shown takes one as well.
    let mut stage = panels(&rig, window(360.0, 900.0));
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "users");
    shows(&rig, &mut stage, 0, PanelView::Table);
    paste(&rig, &mut stage, "701", "9");
    into(&mut stage, BELOW);
}
