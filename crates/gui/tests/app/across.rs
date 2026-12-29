//! Items of different documents and collections, selected together in the tree (UX-218).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "the steps of a test are few"
)]

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::below::{deep, expand, on, tree};
use crate::changing::{act, select_to, undo};
use crate::editing::{held, is_unsaved, select};
use crate::firestore::{DEFAULT, collection, menu_of};
use crate::meaning::deletions;
use crate::pictures::{everywhere, is_brief, picture};
use crate::rig::{PROJECT, Rig, window};
use crate::say::{assert_says, has, says};
use crate::shell::{is_sound, is_walked, windows};

pub const ACROSS: &str = "Select across parents";

const ONE_LEFT_OUT: &str = "1 selected path has no document and is left out.";

/// The tree of the users with everything below `ada`.
pub fn expanded(rig: &Rig) -> Stage<AppView> {
    let mut stage = tree(rig);
    expand(rig, &mut stage, "ada");
    stage
}

/// Clicks on `name` with the key held that adds.
pub fn add(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    let cell = stage.tree().starting("GridCell", name);
    let held = Modifiers {
        control: true,
        ..Modifiers::none()
    };
    stage.click_with(cell.middle(), MouseButton::Left, held);
    rig.settle(stage);
}

fn add_all(rig: &Rig, stage: &mut Stage<AppView>, names: &[&str]) {
    for name in names {
        add(rig, stage, name);
    }
}

pub fn selected(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let rows = tree.all("Row").filter(|row| row.selected == Some(true));
    rows.map(|row| row.name.clone()).collect()
}

fn is_on(stage: &mut Stage<AppView>) -> bool {
    stage.node("Button", ACROSS).toggled.as_deref() == Some("True")
}

#[test]
fn what_is_selected_is_under_one_parent_until_it_is_turned_on() {
    covers!(UI: "UX-218", "UX-207");
    let rig = deep();
    let mut stage = expanded(&rig);
    assert!(!is_on(&mut stage));
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "o-04");
    assert_eq!(selected(&mut stage), ["o-02", "o-04"]);
    // One under another parent begins the selection anew.
    add(&rig, &mut stage, "berto");
    assert_eq!(selected(&mut stage), ["berto"]);
    // A range over an open document takes none of what is in it.
    select_to(&rig, &mut stage, "ada", "chidi");
    assert_eq!(selected(&mut stage), ["ada", "berto", "chidi"]);
    select(&rig, &mut stage, "o-12");
    rig.press(&mut stage, "secondary-a");
    assert_eq!(selected(&mut stage).len(), 12);
    menu_of(&rig, &mut stage, "GridCell", "o-12");
    assert!(!has(&mut stage, "MenuItem", "Add to selection"));
    assert!(has(&mut stage, "MenuItem", "Delete 12 documents…"));
}

#[test]
fn every_action_on_it_is_for_each_path_and_a_change_is_one_commit() {
    covers!(UI: "UX-218", "FS-216", "SEC-052");
    let rig = deep();
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", ACROSS);
    assert!(is_on(&mut stage));
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "n-1");
    add(&rig, &mut stage, "berto");
    assert_eq!(selected(&mut stage), ["n-1", "o-02", "berto"]);
    assert_says(&mut stage, "3 items selected");
    let deletes = "Delete document at each of 3 selected paths…";
    assert_eq!(deletions(&rig, &mut stage), [deletes]);
    menu_of(&rig, &mut stage, "GridCell", "n-1");
    let tree = stage.tree();
    let offered: Vec<&str> = tree.all("MenuItem").map(|it| it.name.as_str()).collect();
    // Nothing that only one of them could do.
    assert_eq!(
        offered,
        [
            "At each of the 3 selected paths",
            deletes,
            "Copy each of the 3 selected items",
            "Take out of the selection",
            "Clear the selection",
        ]
    );
    rig.click(&mut stage, "MenuItem", deletes);
    assert_says(&mut stage, "It applies to each of the 3 selected paths");
    for path in [
        "users/ada/notes/n-1",
        "users/ada/orders/o-02",
        "users/berto",
    ] {
        assert_says(&mut stage, path);
    }
    assert_eq!(rig.network.commits(), 0);
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 3 documents");
    assert_eq!(rig.network.commits(), 1);
    assert!(held(&rig, "users/ada/orders/o-02").is_none());
    assert!(held(&rig, "users/ada/notes/n-1").is_none() && held(&rig, "users/berto").is_none());
    assert!(held(&rig, "users/ada").is_some() && held(&rig, "users/ada/orders/o-03").is_some());
    undo(&rig, &mut stage);
    assert!(held(&rig, "users/ada/orders/o-02").is_some());
}

#[test]
fn a_field_is_changed_at_each_selected_path() {
    covers!(UI: "UX-218", "FS-218");
    let rig = deep();
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", ACROSS);
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "berto");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    rig.click(&mut stage, "MenuItem", "At each of the 2 selected paths");
    rig.click(&mut stage, "MenuItem", "Remove a field…");
    assert_says(
        &mut stage,
        "At each of the 2 selected paths, which are of different collections.",
    );
    stage.enter("total");
    rig.settle(&mut stage);
    assert_says(&mut stage, "1 does not have the field");
}

#[test]
fn an_item_is_added_and_taken_out_from_its_menu_and_with_the_keyboard() {
    covers!(UI: "UX-218", "UX-028", "UX-121");
    let rig = deep();
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", ACROSS);
    select(&rig, &mut stage, "n-1");
    // The menu of another leaves the selection as it is, and is of that one.
    menu_of(&rig, &mut stage, "GridCell", "o-03");
    assert!(has(&mut stage, "MenuItem", "Delete the document…"));
    rig.click(&mut stage, "MenuItem", "Add to selection");
    assert_eq!(selected(&mut stage), ["n-1", "o-03"]);
    // From the keyboard: the menu key on the focused item.
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "shift-f10");
    rig.click(&mut stage, "MenuItem", "Add to selection");
    assert_eq!(selected(&mut stage).len(), 3);
    assert_eq!(stage.tree().focus_owner().unwrap().role, "TreeGrid");
    act(&rig, &mut stage, "o-03", "Take out of the selection");
    assert_eq!(selected(&mut stage).len(), 2);
    // Everything there is, are the documents of every parent.
    rig.press(&mut stage, "secondary-a");
    let all = selected(&mut stage);
    assert!(all.iter().any(|it| it == "l-1") && all.iter().any(|it| it == "ada"));
    assert!(!all.iter().any(|it| it == "orders" || it == "age"));
    act(&rig, &mut stage, "ada", "Clear the selection");
    assert_eq!(selected(&mut stage), [""; 0]);
}

#[test]
fn documents_are_not_changed_together_with_what_is_none() {
    covers!(UI: "UX-218");
    let rig = deep();
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", ACROSS);
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "age");
    // The key would have to mean one of the two.
    rig.press(&mut stage, "delete");
    assert_says(
        &mut stage,
        "Something else than documents is selected too. Take it out of the selection to change \
         the documents together.",
    );
    assert_eq!(stage.tree().all("AlertDialog").count(), 0);
    act(&rig, &mut stage, "age", "Copy each of the 2 selected items");
    assert!(stage.clipboard().unwrap().contains("o-02"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_document_that_is_not_there_any_more_is_left_out() {
    covers!(UI: "UX-218", "FS-205", "FS-216", "SEC-052");
    let rig = deep();
    let mut stage = expanded(&rig);
    for id in ["o-02", "n-1"] {
        act(&rig, &mut stage, id, "Delete the document…");
        rig.click(&mut stage, "Button", "Delete the document");
    }
    assert!(held(&rig, "users/ada/orders/o-02").is_none());
    let before = rig.network.commits();
    rig.click(&mut stage, "Button", ACROSS);
    // All there is: 7 users, 12 orders, a note and a line, without the two.
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "secondary-a");
    let deletes = "Delete document at each of 19 selected paths…";
    assert_eq!(deletions(&rig, &mut stage), [deletes]);
    // Neither is there.
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "n-1");
    rig.press(&mut stage, "delete");
    assert_says(&mut stage, "There is no document at the selected paths.");
    assert_eq!(stage.tree().all("AlertDialog").count(), 0);
    // The label, the fields and the question are of the two that are left.
    select(&rig, &mut stage, "berto");
    add(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "o-03");
    menu_of(&rig, &mut stage, "GridCell", "o-02");
    assert!(has(
        &mut stage,
        "MenuItem",
        "At each of the 2 selected paths"
    ));
    // A copy is of what is shown, as it is under one parent.
    rig.click(&mut stage, "MenuItem", "Copy each of the 3 selected items");
    assert_eq!(
        stage.clipboard().unwrap(),
        "o-02\to-03\tberto".replace('\t', "\n")
    );
    act(
        &rig,
        &mut stage,
        "o-03",
        "Delete document at each of 2 selected paths…",
    );
    assert_says(&mut stage, "It applies to each of the 2 selected paths");
    assert_says(&mut stage, ONE_LEFT_OUT);
    assert_says(&mut stage, "users/ada/orders/o-03");
    assert!(!says(&mut stage, "users/ada/orders/o-02"));
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 2 documents");
    assert_eq!(rig.network.commits(), before + 1);
    assert!(held(&rig, "users/ada/orders/o-03").is_none() && held(&rig, "users/berto").is_none());
}

#[test]
fn a_change_says_how_many_selected_paths_have_no_document() {
    covers!(UI: "UX-218", "FS-205", "FS-216", "FS-218");
    let rig = deep();
    let mut stage = expanded(&rig);
    for id in ["o-02", "o-04"] {
        act(&rig, &mut stage, id, "Delete the document…");
        rig.click(&mut stage, "Button", "Delete the document");
    }
    let two = "2 selected paths have no document and are left out.";
    // Under one parent: in the question, and in the preview of a field.
    select(&rig, &mut stage, "o-01");
    add_all(&rig, &mut stage, &["o-02", "o-03", "o-04"]);
    act(&rig, &mut stage, "o-03", "Delete 2 documents…");
    assert_says(&mut stage, two);
    rig.press(&mut stage, "escape");
    menu_of(&rig, &mut stage, "GridCell", "o-03");
    rig.click(&mut stage, "MenuItem", "In the 2 selected documents");
    rig.click(&mut stage, "MenuItem", "Remove a field…");
    assert_says(&mut stage, two);
    rig.press(&mut stage, "escape");
    // With one that is left, and across parents.
    select(&rig, &mut stage, "o-02");
    add_all(&rig, &mut stage, &["o-03"]);
    act(&rig, &mut stage, "o-03", "Delete the document…");
    assert_says(&mut stage, ONE_LEFT_OUT);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", ACROSS);
    add(&rig, &mut stage, "berto");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    rig.click(&mut stage, "MenuItem", "At each of the 2 selected paths");
    rig.click(&mut stage, "MenuItem", "Add a field…");
    assert_says(&mut stage, ONE_LEFT_OUT);
    rig.press(&mut stage, "escape");
    // Nothing is said where nothing is left out.
    act(&rig, &mut stage, "o-02", "Take out of the selection");
    act(
        &rig,
        &mut stage,
        "o-03",
        "Delete document at each of 2 selected paths…",
    );
    assert!(!says(&mut stage, "left out"));
    rig.press(&mut stage, "escape");
    // In the table it is the same.
    act(&rig, &mut stage, "berto", "Clear the selection");
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    rig.click(&mut stage, "RadioButton", "Table");
    select_to(&rig, &mut stage, "ada", "chidi");
    act(&rig, &mut stage, "ada", "Delete 2 documents…");
    assert_says(&mut stage, ONE_LEFT_OUT);
}

#[test]
fn what_is_of_a_page_that_is_taken_out_is_neither_selected_nor_edited() {
    covers!(UI: "UX-218", "UX-211", "UX-365", "FS-044");
    let rig = deep();
    rig.network.firestore(|firestore| {
        for number in 1..=5 {
            let fields = json!({"n": {"integerValue": "1"}});
            firestore.put(DEFAULT, &format!("users/zoe-{number}"), fields);
        }
        let fields = json!({"total": {"integerValue": "5"}});
        firestore.put(DEFAULT, "users/zoe-5/bills/b-1", fields);
    });
    let mut stage = tree(&rig);
    rig.click(&mut stage, "Button", "Load more");
    expand(&rig, &mut stage, "zoe-5");
    rig.click(&mut stage, "Button", ACROSS);
    select(&rig, &mut stage, "ada");
    add(&rig, &mut stage, "b-1");
    let deletes = "Delete document at each of 2 selected paths…";
    assert_eq!(deletions(&rig, &mut stage), [deletes]);
    // What is typed in a value below a document of the page is kept, and says where it is.
    on(&rig, &mut stage, "total", "enter");
    stage.press("ctrl-a");
    stage.enter("77");
    rig.settle(&mut stage);
    // The first press leaves the cell.
    select(&rig, &mut stage, "ada");
    select(&rig, &mut stage, "ada");
    add(&rig, &mut stage, "b-1");
    assert_eq!(selected(&mut stage), ["ada", "b-1"]);
    rig.click(&mut stage, "Button", "Previous");
    assert!(!has(&mut stage, "GridCell", "b-1"));
    assert_eq!(selected(&mut stage), ["ada"]);
    assert_eq!(deletions(&rig, &mut stage), ["Delete the document ada…"]);
    assert!(is_unsaved(&mut stage, "users"));
    // The page comes again without what was selected in it, and what is below it is not read.
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Load more");
    assert_eq!(rig.network.sent().len(), 1);
    assert_eq!(selected(&mut stage), ["ada"]);
    on(&rig, &mut stage, "zoe-5", "right");
    assert!(!has(&mut stage, "GridCell", "bills"));
    rig.press(&mut stage, "left");
    select(&rig, &mut stage, "ada");
    expand(&rig, &mut stage, "zoe-5");
    assert!(has(&mut stage, "GridCell", "b-1"));
    assert_eq!(selected(&mut stage), ["ada"]);
    assert!(is_unsaved(&mut stage, "users"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_document_that_stands_twice_in_a_group_is_one_document() {
    covers!(UI: "UX-218", "UX-211", "UX-110", "FS-005", "FS-046");
    let rig = deep();
    rig.network.firestore(|firestore| {
        for path in [
            "team/one",
            "team/one/team/two",
            "team/one/team/two/keys/k-1",
        ] {
            firestore.put(DEFAULT, path, json!({"size": {"integerValue": "1"}}));
        }
    });
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "team");
    menu_of(&rig, &mut stage, "TreeItem", "team");
    rig.click(
        &mut stage,
        "MenuItem",
        "Query the collection group with this ID",
    );
    rig.click(&mut stage, "RadioButton", "Tree");
    expand(&rig, &mut stage, "team/one");
    assert!(has(&mut stage, "GridCell", "k-1"));
    // What was loaded for the one is there at the other, and is not asked for again.
    rig.network.forget_sent();
    let count = |stage: &mut Stage<AppView>, name: &str| {
        let tree = stage.tree();
        let cells = tree.all("GridCell").filter(|cell| cell.name == name);
        cells.count()
    };
    assert_eq!(count(&mut stage, "k-1"), 1);
    expand(&rig, &mut stage, "team/one/team/two");
    assert_eq!(count(&mut stage, "k-1"), 2);
    assert!(rig.network.sent().is_empty());
    // A value is typed where it was begun: `size` is there of the first, the second, its key, and
    // of the two again.
    let sizes = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let cells = tree.all("GridCell").filter(|cell| cell.name == "size");
        cells.cloned().collect::<Vec<_>>()
    };
    assert_eq!(sizes(&mut stage).len(), 5);
    for at in [1, 3] {
        let size = sizes(&mut stage)[at].clone();
        stage.click(&size);
        rig.press(&mut stage, "enter");
        let editor = stage.node("Group", "size of two").bounds.unwrap();
        assert!((editor[1] - size.bounds.unwrap()[1]).abs() < 4.0, "{at}");
        rig.press(&mut stage, "escape");
    }
    // Selected at both, it is changed once.
    rig.click(&mut stage, "Button", ACROSS);
    select(&rig, &mut stage, "two");
    add(&rig, &mut stage, "team/one/team/two");
    assert_eq!(selected(&mut stage).len(), 2);
    let one = "Delete document at 1 selected path…";
    assert_eq!(deletions(&rig, &mut stage), [one]);
    act(&rig, &mut stage, "two", one);
    rig.click(&mut stage, "Button", "Delete the document");
    assert!(held(&rig, "team/one/team/two").is_none());
    // Deleted it is one that is left out, not two.
    select(&rig, &mut stage, "two");
    add(&rig, &mut stage, "team/one/team/two");
    add(&rig, &mut stage, "team/one");
    assert_eq!(selected(&mut stage).len(), 3);
    act(&rig, &mut stage, "team/one", one);
    assert_says(&mut stage, ONE_LEFT_OUT);
}

#[test]
fn what_is_folded_away_is_not_selected_again_once_it_is_off() {
    covers!(UI: "UX-218", "UX-207");
    let rig = deep();
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", ACROSS);
    select(&rig, &mut stage, "berto");
    add(&rig, &mut stage, "o-02");
    // Closes the document, goes to its collection and closes that.
    for key in ["left", "left", "left"] {
        rig.press(&mut stage, key);
    }
    assert!(!has(&mut stage, "GridCell", "o-02"));
    assert_eq!(selected(&mut stage), ["berto"]);
    rig.press(&mut stage, "down");
    rig.click(&mut stage, "Button", ACROSS);
    assert_eq!(selected(&mut stage), ["berto"]);
    on(&rig, &mut stage, "berto", "up");
    rig.press(&mut stage, "right");
    assert!(has(&mut stage, "GridCell", "o-02"));
    assert_eq!(selected(&mut stage), ["berto"]);
}

#[test]
fn it_is_not_kept() {
    covers!(UI: "UX-218", "UX-024", "UX-207");
    let rig = deep();
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", ACROSS);
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "berto");
    add(&rig, &mut stage, "o-05");
    // Off again, those beside the last stay.
    rig.click(&mut stage, "Button", ACROSS);
    assert_eq!(selected(&mut stage), ["o-02", "o-05"]);
    rig.click(&mut stage, "Button", ACROSS);
    add(&rig, &mut stage, "berto");
    rig.click(&mut stage, "Button", "Refresh");
    assert_eq!(selected(&mut stage), [""; 0]);
    assert!(is_on(&mut stage), "the tab shows the same");
    // Neither a new start nor another tab of the collection has it.
    rig.press(&mut stage, "secondary-w");
    rig.click(&mut stage, "TreeItem", "users");
    rig.click(&mut stage, "RadioButton", "Tree");
    assert!(!is_on(&mut stage));
}

#[test]
fn nothing_is_done_with_everything_while_a_document_below_cannot_be_read() {
    covers!(UI: "UX-218", "SEC-061");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let odd = json!({"x": {"laterValue": 1}});
        firestore.put(DEFAULT, "users/ada/notes/odd", odd);
    });
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", ACROSS);
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "secondary-a");
    assert_eq!(deletions(&rig, &mut stage), [""; 0]);
    for keys in ["delete", "secondary-c", "secondary-shift-c"] {
        rig.press(&mut stage, keys);
        assert_eq!(stage.tree().all("AlertDialog").count(), 0, "{keys}");
        assert_eq!(stage.clipboard(), None, "{keys}");
    }
    menu_of(&rig, &mut stage, "GridCell", "berto");
    let offers = [
        "Copy each of the",
        "At each of the",
        "Delete document at each of",
    ];
    for offer in offers {
        let offer = stage.tree().starting("MenuItem", offer).clone();
        assert!(offer.disabled, "{offer:?}");
        assert!(offer.description.contains("cannot be read"), "{offer:?}");
    }
    rig.click(&mut stage, "MenuItem", "Clear the selection");
    // Those that the user picks are known.
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "berto");
    assert_eq!(deletions(&rig, &mut stage).len(), 1);
}

#[test]
fn it_is_spoken_and_walked_at_every_width() {
    covers!(UI: "UX-044", "UX-121", "UX-218");
    let rig = deep();
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", ACROSS);
    select(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "berto");
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("across", setup, &mut stage);
        is_walked("across", setup.width, &mut stage);
    }
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    assert!(!says(&mut stage, "1 item selected"));
    on(&rig, &mut stage, "berto", "delete");
}

#[test]
fn pictures_of_a_selection_across_parents() {
    covers!(UI: "UX-046");
    // Where a menu opens depends on the window, so each opens it itself.
    for setup in everywhere().into_iter().filter(|setup| is_brief(*setup)) {
        let rig = deep();
        let mut stage = expanded(&rig);
        // The notice that all is there goes by itself.
        stage.advance(Duration::from_secs(60));
        rig.click(&mut stage, "Button", ACROSS);
        select(&rig, &mut stage, "ada");
        add(&rig, &mut stage, "n-1");
        rig.adapt(&mut stage, setup);
        rig.press(&mut stage, "shift-f10");
        picture(&mut stage, "tree-across", setup, true);
    }
}
