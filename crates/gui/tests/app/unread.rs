//! Documents that cannot be read: their number is shown wherever the others are, and nothing is
//! done with everything while they would be left out of it.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::changing::{act, select_to};
use crate::firestore::{DEFAULT, collection, ids, items, menu_of, says, select, stocked};
use crate::firestore_states::unfold;
use crate::pictures::{first, pictures};
use crate::querying::{last, run, types};
use crate::rig::{Rig, window};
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
    covers!(UI: "FS-053");
    let rig = with_unread();
    let mut stage = users(&rig, "Table");
    let beside = "Not in it: 1 document that cannot be read here";
    let header = stage.tree().starting("ColumnHeader", "age");
    stage.click(&header);
    rig.settle(&mut stage);
    // It asks first, since not every document is among the rows that it would sort.
    if stage
        .tree()
        .find("MenuItem", "Sort loaded rows only, rising")
        .is_some()
    {
        rig.click(&mut stage, "MenuItem", "Sort loaded rows only, rising");
    }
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
    assert_eq!(copied.as_array().unwrap().len(), 7);

    select(&rig, &mut stage, "berto", Modifiers::none());
    let also = Modifiers {
        control: true,
        ..Modifiers::none()
    };
    select(&rig, &mut stage, "dana", also);
    rig.press(&mut stage, "secondary-c");
    assert_eq!(clipboard(&mut stage).lines().count(), 2);
    assert!(!says(&mut stage, REFUSED));
    act(&rig, &mut stage, "dana", "Delete 2 documents…");
    assert!(says(&mut stage, "users/berto"));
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
