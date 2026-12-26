//! Rows that others come before, or that go, while the user looks at them or has the menu of one
//! open: what was pointed at is what something is done with, and not the row in its place.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::changing::{act, select_to};
use crate::editing::{held, select};
use crate::firestore::{DEFAULT, collection, ids, menu_of, stocked};
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};

/// The orders with the highest number first, as far as they are loaded.
fn falling(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(rig, &mut stage, "orders");
    menu_of(rig, &mut stage, "ColumnHeader", "number");
    rig.click(&mut stage, "MenuItem", "Sort loaded rows only, falling");
    assert_eq!(ids(&mut stage).first().unwrap(), "0049");
    stage
}

/// Does `first`, and then has the next page come, whose rows all belong before those there are.
fn while_a_page_comes(
    rig: &Rig,
    stage: &mut Stage<AppView>,
    first: impl FnOnce(&mut Stage<AppView>),
) {
    rig.network.gate.hold();
    rig.click(stage, "Button", "Load more");
    first(stage);
    rig.network.gate.release();
    rig.settle(stage);
}

fn copied(rig: &Rig, stage: &mut Stage<AppView>, keys: &str) -> String {
    rig.press(stage, keys);
    stage.clipboard().unwrap()
}

#[test]
fn an_open_menu_stays_with_its_document_when_a_page_comes() {
    covers!(UI: "UX-105", "FS-009", "UX-107");
    let deeds: [(&str, &str, &[&str]); 6] = [
        ("49", "49", &["Copy the value"]),
        ("49", "49", &["Copy the value as Typed JSON"]),
        ("49", "49", &["Copy the document as Typed JSON"]),
        ("0049", "0049\t49", &["Copy 1 row as", "Tab-separated text"]),
        ("49", "number of 0049", &["Expand value"]),
        ("49", "number of 0049", &["Edit the value"]),
    ];
    for (cell, there, offers) in deeds {
        let rig = stocked();
        let mut stage = falling(&rig);
        while_a_page_comes(&rig, &mut stage, |stage| {
            menu_of(&rig, stage, "GridCell", cell);
        });
        assert_eq!(ids(&mut stage)[0], "0099");
        for offer in offers {
            rig.click(&mut stage, "MenuItem", offer);
        }
        let last = offers.last().unwrap();
        if last.starts_with(['E']) {
            assert_says(&mut stage, there);
            assert!(!says(&mut stage, "number of 0099"), "{last}");
        } else {
            let copied = stage.clipboard().unwrap();
            assert!(copied.contains(there), "{last}: {copied}");
            assert!(!copied.contains("99"), "{last}: {copied}");
        }
    }
}

#[test]
fn several_rows_are_copied_as_they_were_selected_when_a_page_comes() {
    covers!(UI: "UX-105", "UX-104");
    let rig = stocked();
    let mut stage = falling(&rig);
    while_a_page_comes(&rig, &mut stage, |stage| {
        select_to(&rig, stage, "0049", "0047");
        menu_of(&rig, stage, "GridCell", "0048");
    });
    rig.click(&mut stage, "MenuItem", "Copy 3 rows as");
    rig.click(&mut stage, "MenuItem", "Tab-separated text");
    let text = stage.clipboard().unwrap();
    let rows: Vec<&str> = text
        .lines()
        .filter_map(|row| row.split('\t').next())
        .collect();
    assert_eq!(rows, ["0049", "0048", "0047"]);
}

#[test]
fn a_menu_of_a_document_that_went_does_nothing_and_says_so() {
    covers!(UI: "UX-105");
    let offers: [(&str, &[&str], &str); 5] = [
        ("41", &["Copy the value"], "so nothing was done"),
        ("41", &["Edit the value"], "so nothing was done"),
        ("41", &["Expand value"], "so nothing was done"),
        (
            "berto",
            &["Copy the document as Typed JSON"],
            "so nothing was done",
        ),
        (
            "berto",
            &["Copy 3 rows as", "Typed JSON"],
            "so nothing was copied",
        ),
    ];
    for (cell, offers, said) in offers {
        let rig = stocked();
        let mut stage = rig.mount(window(1_280.0, 1_600.0));
        collection(&rig, &mut stage, "users");
        select_to(&rig, &mut stage, "berto", "dana");
        // Others delete it, and a refresh is on its way when the menu opens.
        rig.network
            .firestore(|firestore| firestore.remove(DEFAULT, "users/berto"));
        rig.network.gate.hold();
        rig.click(&mut stage, "Button", "Refresh");
        menu_of(&rig, &mut stage, "GridCell", cell);
        rig.network.gate.release();
        rig.settle(&mut stage);
        assert!(!has(&mut stage, "GridCell", "berto"));
        stage.set_clipboard("before");
        for offer in offers {
            rig.click(&mut stage, "MenuItem", offer);
        }
        assert_says(&mut stage, said);
        assert_eq!(stage.clipboard().unwrap(), "before", "{offers:?}");
        assert!(!says(&mut stage, "age of"), "{offers:?}");
    }
}

/// Shows the users in the view `view`, or as cards, and opens the menu of `on` while a refresh is
/// on its way that finds `gone` deleted by others.
fn menu_while_one_goes(
    rig: &Rig,
    view: &str,
    selected: Option<(&str, &str)>,
    on: &str,
    gone: &str,
) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(rig, &mut stage, "users");
    match view {
        "Cards" => {
            rig.adapt(&mut stage, window(400.0, 1_600.0));
            rig.settle(&mut stage);
        }
        "Table" => {}
        _ => rig.click(&mut stage, "RadioButton", view),
    }
    if let Some((first, last)) = selected {
        select_to(rig, &mut stage, first, last);
    }
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, &format!("users/{gone}")));
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    let role = if view == "Cards" {
        "ListItem"
    } else {
        "GridCell"
    };
    menu_of(rig, &mut stage, role, on);
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(!says(&mut stage, &format!("users/{gone}")));
    stage
}

/// The documents that the open question is about.
fn asked_about(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let named = tree.all("Label").map(|label| label.name.clone());
    named.filter(|name| name.starts_with("users/")).collect()
}

#[test]
fn an_open_menu_deletes_the_document_it_was_opened_on_in_every_view() {
    covers!(UI: "FS-091", "SEC-052", "FS-021");
    for view in ["Table", "Tree", "Cards"] {
        let rig = stocked();
        let mut stage = menu_while_one_goes(&rig, view, None, "chidi", "ada");
        rig.click(&mut stage, "MenuItem", "Delete the document…");
        assert!(has(&mut stage, "AlertDialog", "Delete chidi?"), "{view}");
        assert_eq!(asked_about(&mut stage), ["users/chidi"], "{view}");
        rig.click(&mut stage, "Button", "Delete the document");
        assert!(held(&rig, "users/chidi").is_none(), "{view}");
        assert!(held(&rig, "users/dana").is_some(), "{view}");
    }
    // The menu is of the documents that were selected, though they stand in other places now.
    let rig = stocked();
    let selected = Some(("berto", "dana"));
    let mut stage = menu_while_one_goes(&rig, "Table", selected, "chidi", "ada");
    rig.click(&mut stage, "MenuItem", "Delete 3 documents…");
    let three = ["users/berto", "users/chidi", "users/dana"];
    assert_eq!(asked_about(&mut stage), three);
}

#[test]
fn a_menu_changes_nothing_when_a_document_of_it_went_and_says_so() {
    covers!(UI: "FS-216", "FS-218", "FS-091");
    let three = Some(("berto", "dana"));
    let one = "Delete the document…";
    let field = "In the 3 selected documents";
    let cases = [
        ("Table", None, vec![one]),
        ("Tree", None, vec![one]),
        ("Cards", None, vec![one]),
        ("Table", None, vec!["Duplicate the document…"]),
        ("Table", three, vec!["Delete 3 documents…"]),
        ("Table", three, vec![field, "Remove a field…"]),
    ];
    for (view, selected, offers) in cases {
        let rig = stocked();
        let mut stage = menu_while_one_goes(&rig, view, selected, "chidi", "chidi");
        for offer in &offers {
            rig.click(&mut stage, "MenuItem", offer);
        }
        assert_says(&mut stage, "so nothing was done");
        let tree = stage.tree();
        let asks = tree.nodes.iter().any(|node| node.role.ends_with("Dialog"));
        assert!(!asks, "{view}, {offers:?}");
        assert_eq!(rig.network.commits(), 0);
    }
}

#[test]
fn a_value_that_went_meanwhile_is_not_copied_as_an_empty_one() {
    covers!(UI: "UX-105");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    rig.network.firestore(|firestore| {
        let name = json!({"name": {"stringValue": "Berto"}});
        firestore.change(DEFAULT, "users/berto", name);
    });
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    menu_of(&rig, &mut stage, "GridCell", "41");
    rig.network.gate.release();
    rig.settle(&mut stage);
    stage.set_clipboard("before");
    rig.click(&mut stage, "MenuItem", "Copy the value");
    assert_says(
        &mut stage,
        "The document does not have this field. Nothing was done.",
    );
    assert_eq!(stage.clipboard().unwrap(), "before");
}

#[test]
fn the_active_cell_and_the_start_of_a_range_stay_with_their_document() {
    covers!(UI: "UX-105", "UX-104", "FS-009");
    let rig = stocked();
    let mut stage = falling(&rig);
    while_a_page_comes(&rig, &mut stage, |stage| select(&rig, stage, "0049"));
    assert_eq!(ids(&mut stage)[0], "0099");
    assert_eq!(copied(&rig, &mut stage, "secondary-c"), "0049");
    let two = copied(&rig, &mut stage, "shift-down secondary-c");
    let rows: Vec<&str> = two
        .lines()
        .filter_map(|row| row.split('\t').next())
        .collect();
    assert_eq!(rows, ["0049", "0048"]);
    // Another order takes them along too.
    select(&rig, &mut stage, "0090");
    menu_of(&rig, &mut stage, "ColumnHeader", "number");
    rig.click(&mut stage, "MenuItem", "Back to the order as read");
    // The first in view may be so in part only.
    let first = ids(&mut stage)[1].clone();
    let shift = Modifiers {
        shift: true,
        ..Modifiers::none()
    };
    let cell = stage.tree().starting("GridCell", &first);
    stage.click_with(cell.middle(), MouseButton::Left, shift);
    let rows = copied(&rig, &mut stage, "secondary-c");
    let last = rows.lines().last().unwrap();
    assert!(
        rows.starts_with(&first) && last.starts_with("0090"),
        "{rows}"
    );
}

#[test]
fn the_active_cell_goes_with_its_document_when_one_before_it_goes() {
    covers!(UI: "UX-105", "FS-009");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
    select(&rig, &mut stage, "chidi");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "GridCell", "ada"));
    assert_eq!(copied(&rig, &mut stage, "secondary-c"), "chidi");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Heading", "chidi"));
}

#[test]
fn a_node_of_the_tree_stays_the_active_and_the_selected_one() {
    covers!(UI: "UX-105", "UX-110");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "Tree");
    act(&rig, &mut stage, "ada", "Delete the document…");
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Delete the document");
    select_to(&rig, &mut stage, "chidi", "dana");
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "GridCell", "ada"));
    rig.click(&mut stage, "MenuItem", "Copy the document as Typed JSON");
    let text = stage.clipboard().unwrap();
    assert!(text.contains("Chidi Example"), "{text}");
    let both = copied(&rig, &mut stage, "secondary-c");
    assert!(
        both.starts_with("chidi") && both.contains("\ndana"),
        "{both}"
    );
    assert_eq!(both.lines().count(), 2, "{both}");
}

#[test]
fn a_node_that_is_folded_away_gives_its_place_to_what_holds_it() {
    covers!(UI: "UX-110", "UX-105");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "Tree");
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "right");
    select(&rig, &mut stage, "address");
    rig.press(&mut stage, "right");
    select(&rig, &mut stage, "city");
    // The pointer folds the document, and leaves the active cell where it is.
    let ada = stage.node("GridCell", "ada");
    let chevron = (ada.bounds.unwrap()[0] + 12.0, ada.middle().1);
    stage.push(chevron, MouseButton::Left, Modifiers::none(), 1);
    stage.release(chevron, MouseButton::Left, Modifiers::none());
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "GridCell", "address"));
    assert_eq!(copied(&rig, &mut stage, "secondary-c"), "ada");
}

#[test]
fn a_line_of_the_json_stays_the_active_one_when_documents_come_before_it() {
    covers!(UI: "UX-105", "UX-111");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "orders");
    menu_of(&rig, &mut stage, "ColumnHeader", "number");
    rig.click(&mut stage, "MenuItem", "Sort on the server");
    rig.click(&mut stage, "MenuItem", "Falling");
    // The query, which opened, has a button for its JSON too.
    rig.click(&mut stage, "Button", "Query");
    rig.click(&mut stage, "RadioButton", "JSON");
    let begins = |id: &str| format!("  \"{id}\": {{");
    // Each document is shown on the same lines, and the later page holds the lower IDs.
    while_a_page_comes(&rig, &mut stage, |stage| {
        select_to(&rig, stage, &begins("0080"), &begins("0081"));
    });
    assert!(has(&mut stage, "GridCell", &begins("0030")));
    let text = copied(&rig, &mut stage, "secondary-c");
    assert!(text.starts_with(&begins("0080")), "{text}");
    assert!(text.ends_with(&begins("0081")), "{text}");
}

#[test]
fn a_card_stays_the_active_one() {
    covers!(UI: "FS-021");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    rig.adapt(&mut stage, window(400.0, 1_600.0));
    rig.settle(&mut stage);
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    menu_of(&rig, &mut stage, "ListItem", "chidi");
    rig.press(&mut stage, "escape");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(!says(&mut stage, "Ada Example"));
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Heading", "chidi"));
}
