//! Documents that cannot be read: their number is shown wherever the others are, and nothing is
//! done with everything while they would be left out of it.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::changing::{act, select_to};
use crate::editing::held;
use crate::firestore::{DEFAULT, collection, ids, items, menu_of, says, select, stocked};
use crate::firestore_states::unfold;
use crate::pictures::{first, pictures};
use crate::querying::{last, run, types};
use crate::rig::{PROJECT, Rig, window};
use crate::shell::is_sound;

const NOTICE: &str = "1 document of this result is not shown: it holds something that this version \
                      of FireCraft cannot read.";
const REFUSED: &str = "1 document of this result cannot be read here, so nothing is done with all \
                       of it at once.";

/// The shop with one more user, whom this version cannot read.
fn with_unread() -> Rig {
    let rig = stocked();
    rig.network.firestore(|firestore| {
        firestore.put(
            DEFAULT,
            "users/held-id",
            json!({"heldField": {"heldType": "heldText"}}),
        );
    });
    rig
}

/// The users in the view `view`, with other text in the clipboard.
fn users(rig: &Rig, view: &str) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    if view != "Table" {
        rig.click(&mut stage, "RadioButton", view);
    }
    stage.set_clipboard("before");
    stage
}

fn clipboard(stage: &mut Stage<AppView>) -> String {
    stage.clipboard().unwrap_or_default()
}

fn node(stage: &mut Stage<AppView>, role: &str, name: &str) -> Node {
    stage.tree().get(role, name).clone()
}

/// Presses the first cell of the first row, so that the rows have the focus.
fn to_the_rows(rig: &Rig, stage: &mut Stage<AppView>) {
    let cell = stage.tree().all("GridCell").next().unwrap().clone();
    stage.click(&cell);
    rig.settle(stage);
}

#[test]
fn their_number_stays_over_the_rows_in_every_view() {
    covers!(UI: "SEC-061", "UX-161");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    assert_eq!(ids(&mut stage).len(), 7);
    assert!(says(&mut stage, "7 of 8 documents shown, all loaded"));
    for view in ["Table", "Tree", "JSON"] {
        rig.click(&mut stage, "RadioButton", view);
        assert!(says(&mut stage, NOTICE), "{view}");
        for held in ["held-id", "heldField", "heldType", "heldText"] {
            assert!(!says(&mut stage, held), "{view}: {held}");
        }
        is_sound(view, first(), &mut stage);
    }
    rig.adapt(&mut stage, window(360.0, 760.0));
    rig.click(&mut stage, "RadioButton", "Table");
    assert!(stage.tree().all("ListItem").count() > 0);
    assert!(says(&mut stage, NOTICE), "cards");
}

#[test]
fn a_query_a_refresh_and_a_result_of_nothing_else_say_their_number() {
    covers!(UI: "SEC-061", "FS-009");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    rig.click(&mut stage, "Button", "Query");
    run(&rig, &mut stage);
    assert!(says(&mut stage, NOTICE));

    // Once it can be read, nothing is said of it.
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/held-id", json!({})));
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage).len(), 8);
    assert!(!says(&mut stage, "cannot read"));

    // Alone in its collection.
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "teams/blue", json!({"x": {"laterValue": 1}}));
    });
    rig.click(&mut stage, "TreeItem", "teams");
    assert!(says(&mut stage, NOTICE));
    assert!(says(&mut stage, "Nothing to show"));
    assert!(!says(&mut stage, "No documents"));
}

#[test]
fn the_navigator_counts_them_below_the_others() {
    covers!(UI: "UX-161");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    unfold(&rig, &mut stage, "users");
    let shown = items(&mut stage);
    assert!(shown.contains(&"ada".to_owned()), "{shown:?}");
    let said = "1 document could not be read here".to_owned();
    assert!(shown.contains(&said), "{shown:?}");
    assert!(!shown.contains(&"held-id".to_owned()), "{shown:?}");
}

#[test]
fn the_filter_the_order_and_the_totals_say_what_they_leave_out() {
    covers!(UI: "FS-053", "UX-103");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    let beside = "Not in it: 1 document that cannot be read here";
    let header = stage.tree().starting("ColumnHeader", "age");
    stage.click(&header);
    rig.settle(&mut stage);
    // It asks first, since not every document is among the rows that it would sort.
    assert_eq!(ids(&mut stage)[0], "ada");
    assert!(!says(&mut stage, "Loaded rows only are sorted"));
    rig.click(&mut stage, "MenuItem", "Sort loaded rows only, rising");
    assert_eq!(ids(&mut stage)[0], "ghost");
    assert!(says(&mut stage, "Loaded rows only are sorted"));
    assert!(says(&mut stage, beside));

    let mut stage = users(&rig, "Table");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    types(&rig, &mut stage, "berto");
    assert_eq!(ids(&mut stage), ["berto"]);
    assert!(says(&mut stage, beside), "the open filter");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    let line = "Loaded rows only: 1 of 7 loaded rows";
    assert!(says(&mut stage, &format!("{line} · {beside}")), "folded");
}

#[test]
fn everything_is_not_copied_from_the_table() {
    covers!(UI: "SEC-061", "UX-105");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    to_the_rows(&rig, &mut stage);
    rig.press(&mut stage, "secondary-a");
    for keys in ["secondary-c", "secondary-shift-c"] {
        rig.press(&mut stage, keys);
        assert_eq!(clipboard(&mut stage), "before", "{keys}");
        assert!(says(&mut stage, REFUSED), "{keys}");
    }
    menu_of(&rig, &mut stage, "GridCell", "berto");
    for name in ["Copy 7 rows as", "Delete 7 documents…"] {
        let item = node(&mut stage, "MenuItem", name);
        assert!(
            item.disabled && item.description.contains(REFUSED),
            "{name}: {item:?}"
        );
    }
    // One of them is copied as it is without the selection.
    rig.click(&mut stage, "MenuItem", "Copy path");
    assert_eq!(clipboard(&mut stage), "users/berto");
}

#[test]
fn everything_is_not_copied_from_the_tree_or_the_json() {
    covers!(UI: "SEC-061", "UX-105");
    let rig = with_unread();
    for view in ["Tree", "JSON"] {
        let mut stage = users(&rig, view);
        to_the_rows(&rig, &mut stage);
        rig.press(&mut stage, "secondary-a");
        for keys in ["secondary-c", "secondary-shift-c"] {
            rig.press(&mut stage, keys);
            assert_eq!(clipboard(&mut stage), "before", "{view}: {keys}");
        }
        assert!(says(&mut stage, REFUSED), "{view}");
    }

    let mut stage = users(&rig, "JSON");
    let button = node(&mut stage, "Button", "Copy all");
    assert!(
        button.disabled && button.description.contains(REFUSED),
        "{button:?}"
    );
    let first_line = |stage: &mut Stage<AppView>, with: MouseButton| {
        let line = stage.tree().all("GridCell").next().unwrap().clone();
        stage.click_with(line.middle(), with, Modifiers::none());
        rig.settle(stage);
    };
    first_line(&mut stage, MouseButton::Right);
    for name in ["Copy this part", "Copy all"] {
        let item = node(&mut stage, "MenuItem", name);
        assert!(
            item.disabled && item.description.contains(REFUSED),
            "{name}: {item:?}"
        );
    }
    rig.press(&mut stage, "escape");
    // Folded, the first line holds the whole text.
    rig.click(&mut stage, "Button", "Fold all");
    first_line(&mut stage, MouseButton::Left);
    rig.press(&mut stage, "secondary-c");
    assert_eq!(clipboard(&mut stage), "before");
}

#[test]
fn rows_that_were_picked_are_copied_and_deleted() {
    covers!(UI: "SEC-061", "FS-216");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    // Every row that is there, picked as a range.
    select_to(&rig, &mut stage, "ada", "ghost");
    assert!(says(&mut stage, "7 selected"));
    rig.press(&mut stage, "secondary-shift-c");
    let copied: Value = serde_json::from_str(&clipboard(&mut stage)).unwrap();
    let of = |row: &Value| row["__id__"].as_str().unwrap().to_owned();
    let copied: Vec<String> = copied.as_array().unwrap().iter().map(of).collect();
    assert_eq!(copied, ids(&mut stage));

    select(&rig, &mut stage, "berto", Modifiers::none());
    let also = Modifiers {
        control: true,
        ..Modifiers::none()
    };
    select(&rig, &mut stage, "dana", also);
    rig.press(&mut stage, "secondary-c");
    let copied = clipboard(&mut stage);
    let starts: Vec<&str> = copied
        .lines()
        .filter_map(|it| it.split('\t').next())
        .collect();
    assert_eq!(starts, ["berto", "dana"]);
    assert!(!says(&mut stage, REFUSED));
    act(&rig, &mut stage, "dana", "Delete 2 documents…");
    assert!(says(&mut stage, "users/berto"));
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 2 documents");
    assert_eq!(rig.network.commits(), 1);
    let there: Vec<String> = ids(&mut stage);
    let there: Vec<&String> = there.iter().filter(|it| !it.contains("Deleted")).collect();
    assert_eq!(there, ["ada", "chidi", "emil", "fumiko", "ghost"]);
    for (id, left) in [
        ("ada", true),
        ("berto", false),
        ("dana", false),
        ("held-id", true),
    ] {
        assert_eq!(held(&rig, &format!("users/{id}")).is_some(), left, "{id}");
    }
    assert!(says(&mut stage, NOTICE));
}

#[test]
fn one_row_selected_all_at_once_is_neither_copied_nor_deleted() {
    covers!(UI: "SEC-061", "FS-216");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        firestore.put(
            DEFAULT,
            "teams/held-id",
            json!({"heldField": {"heldType": 1}}),
        );
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "teams");
    to_the_rows(&rig, &mut stage);
    rig.press(&mut stage, "secondary-a");
    menu_of(&rig, &mut stage, "GridCell", "blue");
    for name in ["Copy 1 row as", "Delete the document…"] {
        let item = node(&mut stage, "MenuItem", name);
        assert!(
            item.disabled && item.description.contains(REFUSED),
            "{name}: {item:?}"
        );
    }
    // Picked, the same row is deleted.
    rig.press(&mut stage, "escape");
    to_the_rows(&rig, &mut stage);
    menu_of(&rig, &mut stage, "GridCell", "blue");
    assert!(!node(&mut stage, "MenuItem", "Delete the document…").disabled);
}

#[test]
fn a_page_that_is_refused_says_so_and_offers_to_try_again() {
    covers!(UI: "SEC-061");
    for other in [Some("others/second"), None] {
        let rig = stocked();
        rig.network.firestore(|firestore| {
            firestore.put(DEFAULT, "odd/first", json!({}));
            firestore.put(DEFAULT, "odd/second", json!({}));
            firestore.misname(DEFAULT, "odd/second", other);
        });
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "odd");
        // What came before it is shown, and not as if it were all.
        assert_eq!(ids(&mut stage), ["first"]);
        let why = "without a name, or from another place";
        assert!(says(&mut stage, "This page was read only in part"));
        assert!(says(&mut stage, why));
        assert!(!says(&mut stage, "all loaded"));
        unfold(&rig, &mut stage, "odd");
        let shown = items(&mut stage).join(" | ");
        assert!(shown.contains("The documents were not listed"), "{shown}");
        assert!(shown.contains("Try again"), "{shown}");

        rig.network
            .firestore(|firestore| firestore.put(DEFAULT, "odd/second", json!({})));
        rig.click(&mut stage, "Button", "Try again");
        assert_eq!(ids(&mut stage), ["first", "second"]);
        assert!(!says(&mut stage, "This page was read only in part"));
        rig.click(&mut stage, "TreeItem", "Try again");
        let shown = items(&mut stage).join(" | ");
        assert!(
            !shown.contains("Try again") && !says(&mut stage, why),
            "{shown}"
        );
    }
}

#[test]
fn everything_is_copied_where_each_document_was_read() {
    covers!(UI: "UX-105");
    let rig = stocked();
    let mut stage = users(&rig, "JSON");
    rig.click(&mut stage, "Button", "Copy all");
    let copied = clipboard(&mut stage);
    assert!(copied.contains("Fumiko Example") && copied.contains("Ada Example"));
    let mut stage = users(&rig, "Table");
    to_the_rows(&rig, &mut stage);
    rig.press(&mut stage, "secondary-a secondary-c");
    assert_eq!(clipboard(&mut stage).lines().count(), 7);
}

#[test]
fn pictures_of_a_result_with_documents_that_cannot_be_read() {
    covers!(UI: "UX-161");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    unfold(&rig, &mut stage, "users");
    pictures(&rig, &mut stage, "firestore-unread", true);
}

#[test]
fn the_totals_say_that_they_count_them() {
    covers!(UI: "FS-047");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    rig.click(&mut stage, "Button", "Query");
    run(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Add total");
    let calculate = last(&mut stage, "Button", "Calculate");
    stage.click(&calculate);
    rig.settle(&mut stage);
    assert!(says(
        &mut stage,
        "With the documents that cannot be read here"
    ));
}

const LOADED: &str = "In the 7 loaded documents";
const SELECTED: &str = "In the 7 selected documents";

/// What the palette offers for `query`.
fn offered(rig: &Rig, stage: &mut Stage<AppView>, query: &str) -> Vec<String> {
    rig.press(stage, "ctrl-k");
    stage.enter(query);
    rig.settle(stage);
    let tree = stage.tree();
    let names = tree.all("ListBoxOption").map(|node| node.name.clone());
    names.collect()
}

#[test]
fn a_field_of_everything_is_not_changed_from_the_header_the_selection_or_the_palette() {
    covers!(UI: "SEC-061", "FS-218");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    menu_of(&rig, &mut stage, "ColumnHeader", "active");
    let item = node(&mut stage, "MenuItem", LOADED);
    assert!(
        item.disabled && item.description.contains(REFUSED),
        "{item:?}"
    );
    rig.press(&mut stage, "escape");

    to_the_rows(&rig, &mut stage);
    rig.press(&mut stage, "secondary-a");
    for (role, on) in [("GridCell", "berto"), ("ColumnHeader", "active")] {
        menu_of(&rig, &mut stage, role, on);
        let item = node(&mut stage, "MenuItem", SELECTED);
        assert!(
            item.disabled && item.description.contains(REFUSED),
            "{on}: {item:?}"
        );
        rig.press(&mut stage, "escape");
    }

    for query in ["loaded remove a field", "selected remove a field"] {
        let offers = offered(&rig, &mut stage, query);
        let found = offers.iter().any(|name| name.contains("Remove a field"));
        assert!(!found, "{query}: {offers:?}");
        rig.press(&mut stage, "escape");
        rig.press(&mut stage, "escape");
    }
    assert_eq!(rig.network.commits(), 0);

    // The palette offers it where each document was read.
    let rig = stocked();
    let mut stage = users(&rig, "Table");
    let offers = offered(&rig, &mut stage, "loaded remove a field");
    assert!(
        offers.iter().any(|name| name.contains("Remove a field")),
        "{offers:?}"
    );
}

#[test]
fn a_field_of_rows_that_were_picked_as_a_range_is_changed() {
    covers!(UI: "SEC-061", "FS-218");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    select_to(&rig, &mut stage, "ada", "ghost");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    rig.click(&mut stage, "MenuItem", SELECTED);
    rig.click(&mut stage, "MenuItem", "Remove a field…");
    stage.enter("active");
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Remove it from 6 documents");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Remove it from 6 documents");
    assert_eq!(rig.network.commits(), 1);
    assert!(says(&mut stage, "6 documents were changed."));
}

#[test]
fn a_question_about_everything_that_a_later_page_overtakes_says_so_and_sends_nothing() {
    covers!(UI: "SEC-061", "FS-218");
    let rig = stocked();
    let mut stage = users(&rig, "Table");
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/held-id", json!({"x": {"heldType": 1}}));
    });
    // What was asked for before the dialog arrives behind it.
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    menu_of(&rig, &mut stage, "ColumnHeader", "active");
    rig.click(&mut stage, "MenuItem", LOADED);
    rig.click(&mut stage, "MenuItem", "Remove this field…");
    rig.network.gate.release();
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Remove it from 6 documents");
    assert!(says(&mut stage, REFUSED));
    assert!(!says(&mut stage, "Type the project ID"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_copy_of_everything_that_a_refresh_overtakes_is_refused() {
    covers!(UI: "SEC-061");
    let rig = stocked();
    let mut stage = users(&rig, "Table");
    to_the_rows(&rig, &mut stage);
    rig.press(&mut stage, "secondary-a");
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/held-id", json!({"x": {"heldType": 1}}));
    });
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    rig.network.gate.release();
    rig.settle(&mut stage);
    stage.set_clipboard("before");
    rig.click(&mut stage, "MenuItem", "Copy 7 rows as");
    rig.click(&mut stage, "MenuItem", "Typed JSON");
    assert_eq!(clipboard(&mut stage), "before");
    assert!(says(&mut stage, REFUSED));
}

/// Opens the menu of `on` while a refresh is on its way that brings a document that cannot be
/// read, and chooses `offers` in it once that has come.
fn chosen_after_a_refresh(
    rig: &Rig,
    stage: &mut Stage<AppView>,
    (role, on): (&str, &str),
    offers: &[&str],
) {
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/held-id", json!({"x": {"heldType": 1}}));
    });
    rig.network.gate.hold();
    rig.click(stage, "Button", "Refresh");
    menu_of(rig, stage, role, on);
    rig.network.gate.release();
    rig.settle(stage);
    assert!(says(stage, NOTICE));
    for offer in offers {
        rig.click(stage, "MenuItem", offer);
    }
}

#[test]
fn a_deletion_or_a_change_of_everything_that_a_refresh_overtakes_is_refused() {
    covers!(UI: "SEC-061", "FS-216", "FS-218");
    let cell = ("GridCell", "berto");
    let header = ("ColumnHeader", "active");
    let offers: [((&str, &str), &[&str]); 4] = [
        (cell, &["Delete 7 documents…"]),
        (cell, &[SELECTED, "Remove a field…"]),
        (header, &[SELECTED, "Remove this field…"]),
        (header, &[LOADED, "Remove this field…"]),
    ];
    for (on, offers) in offers {
        for all in [true, false] {
            let rig = stocked();
            let mut stage = users(&rig, "Table");
            to_the_rows(&rig, &mut stage);
            if all {
                rig.press(&mut stage, "secondary-a");
            } else {
                select_to(&rig, &mut stage, "ada", "ghost");
            }
            chosen_after_a_refresh(&rig, &mut stage, on, offers);
            // The same rows picked as a range are what the user meant.
            let refused = all || offers[0] == LOADED;
            assert_eq!(says(&mut stage, REFUSED), refused, "{offers:?}, {all}");
            let tree = stage.tree();
            let asks = tree
                .nodes
                .iter()
                .any(|node| node.role == "AlertDialog" || node.role == "Dialog");
            assert_eq!(asks, !refused, "{offers:?}, {all}");
            assert_eq!(rig.network.commits(), 0);
        }
    }
}

#[test]
fn the_palette_offers_nothing_for_everything_once_a_page_came_while_it_was_open() {
    covers!(UI: "SEC-061", "FS-216", "FS-218");
    for query in [
        "Delete 50 documents",
        "50 selected documents remove a field",
    ] {
        let rig = stocked();
        rig.network.firestore(|firestore| {
            firestore.put(DEFAULT, "orders/0070", json!({"x": {"heldType": 1}}));
        });
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "orders");
        to_the_rows(&rig, &mut stage);
        rig.press(&mut stage, "secondary-a");
        rig.network.gate.hold();
        rig.click(&mut stage, "Button", "Load more");
        let is_offered = |stage: &mut Stage<AppView>| {
            let tree = stage.tree();
            let mut offers = tree.all("ListBoxOption");
            offers.any(|offer| offer.name.contains("50"))
        };
        offered(&rig, &mut stage, query);
        assert!(is_offered(&mut stage), "{query}");
        rig.network.gate.release();
        rig.settle(&mut stage);
        assert!(!is_offered(&mut stage), "{query}");
        rig.press(&mut stage, "enter");
        assert!(!says(&mut stage, "Type the project ID"));
        assert_eq!(rig.network.commits(), 0);
    }
}

#[test]
fn a_search_says_that_they_are_not_in_it() {
    covers!(UI: "SEC-061", "FS-053", "UX-108");
    let rig = with_unread();
    for view in ["Table", "Tree", "JSON"] {
        let mut stage = users(&rig, view);
        rig.press(&mut stage, "secondary-f");
        stage.enter("held");
        rig.settle(&mut stage);
        assert!(says(&mut stage, "No matches"), "{view}");
        assert!(
            says(&mut stage, "Not in it: 1 document that cannot be read here"),
            "{view}"
        );
    }
}
