//! Find in what is loaded: the table, the cards, the tree, the JSON and the details.

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use serde_json::json;

use crate::editing::{editing, part};
use crate::firestore::{DEFAULT, collection, ids, menu_of, stocked};
use crate::pictures::{first, pictures};
use crate::querying::building;
use crate::rig::Rig;
use crate::say::{assert_says, fill, has, says};
use crate::shell::{WIDTHS, is_sound, is_walked, windows};

/// Opens Find with the keyboard and types `text`.
pub fn find(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    rig.press(stage, "secondary-f");
    assert!(stage.tree().focused().unwrap().role.ends_with("Input"));
    stage.enter(text);
    rig.settle(stage);
}

/// What the bar says of where the current match is.
pub fn position(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let bar = tree.all("Search").next().unwrap().clone();
    let mut inside = tree.all("Status").filter(|node| tree.is_inside(node, &bar));
    inside.next().unwrap().name.clone()
}

/// The cells that say that they are the current match.
pub fn current(stage: &mut Stage<AppView>, role: &str) -> Vec<String> {
    let tree = stage.tree();
    let cells = tree.all(role);
    cells
        .filter(|cell| cell.description.contains("Current match"))
        .map(|cell| cell.name.clone())
        .collect()
}

#[test]
fn the_cells_of_the_table_are_stepped_through_without_a_read() {
    covers!(UI: "UX-108", "UX-315");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let ada = stage.node("GridCell", "ada");
    stage.click(&ada);
    let before = rig.network.sent().len();
    // The status has a name before there is anything to say.
    rig.press(&mut stage, "secondary-f");
    assert_eq!(position(&mut stage), "Nothing is searched yet");
    assert_eq!(stage.tree().problems(), Vec::<String>::new());
    rig.press(&mut stage, "escape");
    find(&rig, &mut stage, " exam");
    assert_eq!(position(&mut stage), "1 of 6");
    assert_says(&mut stage, "Searches loaded content only");
    pictures(&rig, &mut stage, "find-table", false);
    let name = |stage: &mut Stage<AppView>| current(stage, "GridCell").join(" ");
    rig.press(&mut stage, "enter");
    assert_eq!(position(&mut stage), "2 of 6");
    assert!(name(&mut stage).starts_with("Berto"));
    rig.press(&mut stage, "f3 f3");
    assert_eq!(position(&mut stage), "4 of 6");
    rig.press(&mut stage, "shift-f3 shift-enter");
    assert_eq!(position(&mut stage), "2 of 6");
    rig.press(&mut stage, "shift-f3 shift-f3");
    assert_eq!(position(&mut stage), "6 of 6", "round and round");
    // What is selected is not what is found, and it is still shown so.
    let selected = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let rows = tree.all("Row").filter(|row| row.selected == Some(true));
        rows.map(|row| row.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(selected(&mut stage), ["ada"]);
    rig.click(&mut stage, "Button", "Match case");
    assert_eq!(position(&mut stage), "No matches");
    assert!(stage.node("Button", "Next match").disabled);
    rig.click(&mut stage, "Button", "Match case");
    // Escape leaves nothing marked, and the table has the focus, at the match.
    rig.press(&mut stage, "f3 escape");
    assert_eq!(stage.tree().all("Search").count(), 0);
    assert!(current(&mut stage, "GridCell").is_empty());
    let owner = stage.tree().focus_owner().unwrap().name.clone();
    assert_eq!(owner, "Documents of users");
    let focused = stage.tree().focused().unwrap().name.clone();
    assert!(focused.ends_with("Example"), "{focused}");
    assert_eq!(selected(&mut stage), ["ada"]);
    assert_eq!(rig.network.sent().len(), before);
}

#[test]
fn a_number_is_found_as_it_is_shown_and_enter_in_the_table_still_edits() {
    covers!(UI: "UX-108", "UX-212", "UX-105");
    let rig = stocked();
    rig.set("appearance.number_grouping", true);
    rig.network.firestore(|firestore| {
        let fields = json!({"n": {"integerValue": "1234567"}});
        firestore.put(DEFAULT, "large/one", fields);
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "large");
    find(&rig, &mut stage, "1,234,567");
    assert_eq!(position(&mut stage), "1 of 1");
    let found = current(&mut stage, "GridCell");
    assert!(found[0].starts_with("1,234,567"), "{found:?}");
    let cell = stage.node("GridCell", &found[0]);
    stage.click(&cell);
    rig.press(&mut stage, "enter");
    assert_eq!(stage.tree().all("Search").count(), 1, "Find is still open");
    let on = stage.tree().focused().unwrap().clone();
    assert!(on.role.ends_with("Input") && on.value == "1234567", "{on}");
}

/// Enter and Shift+Enter go on while they are held, but not when they went down in another window.
#[test]
fn a_held_enter_goes_from_match_to_match() {
    covers!(UI: "UX-108", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    find(&rig, &mut stage, " exam");
    let mut holds = |key: &str, from_elsewhere: bool| {
        if from_elsewhere {
            stage.go_away_and_back();
        } else {
            stage.hold(key);
        }
        for _ in 0..3 {
            stage.repeat(key);
        }
        stage.let_go(key);
        rig.settle(&mut stage);
        position(&mut stage)
    };
    assert_eq!(holds("enter", false), "5 of 6");
    assert_eq!(holds("enter", true), "5 of 6");
    assert_eq!(holds("shift-enter", true), "5 of 6");
    assert_eq!(holds("shift-enter", false), "1 of 6");
}

#[test]
fn the_current_match_stays_on_its_cell_when_rows_come_and_the_order_changes() {
    covers!(UI: "UX-108");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    // Far below what is drawn.
    find(&rig, &mut stage, "0045");
    assert_eq!(position(&mut stage), "1 of 1");
    assert_eq!(current(&mut stage, "GridCell"), ["0045"]);
    fill(&rig, &mut stage, "Find", "004");
    rig.press(&mut stage, "f3 f3");
    assert_eq!(position(&mut stage), "3 of 11");
    assert_eq!(current(&mut stage, "GridCell"), ["0041"]);
    rig.click(&mut stage, "Button", "Load more");
    assert!(
        ids(&mut stage).contains(&"0041".to_owned()),
        "the view stays"
    );
    assert_eq!(current(&mut stage, "GridCell"), ["0041"]);
    menu_of(&rig, &mut stage, "ColumnHeader", "ID");
    let tree = stage.tree();
    let falling = tree
        .all("MenuItem")
        .find(|item| item.name.ends_with("falling"))
        .unwrap()
        .clone();
    stage.click(&falling);
    rig.settle(&mut stage);
    let at = position(&mut stage);
    assert_ne!(at, "3 of 11", "it has another place now");
    assert!(!at.starts_with("1 of"), "{at}");
    rig.press(&mut stage, "f3 shift-f3");
    assert_eq!(current(&mut stage, "GridCell"), ["0041"]);
}

#[test]
fn the_tree_is_searched_in_closed_nodes_which_open() {
    covers!(UI: "UX-108");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "Tree");
    find(&rig, &mut stage, "lisbon");
    assert_eq!(position(&mut stage), "1 of 6");
    let found = current(&mut stage, "GridCell");
    assert!(found.len() == 1 && found[0].contains("Lisbon"), "{found:?}");
    pictures(&rig, &mut stage, "find-tree", true);
    rig.press(&mut stage, "f3");
    assert_eq!(position(&mut stage), "2 of 6");
    assert_eq!(current(&mut stage, "GridCell").len(), 1);
    // A name counts too, once for each document.
    fill(&rig, &mut stage, "Find", "address");
    assert_eq!(position(&mut stage), "1 of 6");
}

#[test]
fn each_occurrence_in_the_json_is_framed_and_folds_open() {
    covers!(UI: "UX-108", "UX-111");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "JSON");
    rig.click(&mut stage, "Button", "Fold all");
    find(&rig, &mut stage, "lisbon");
    assert_eq!(position(&mut stage), "1 of 6");
    let found = current(&mut stage, "GridCell");
    assert!(
        found.len() == 1 && found[0].contains("\"Lisbon\""),
        "{found:?}"
    );
    fill(&rig, &mut stage, "Find", "e");
    pictures(&rig, &mut stage, "find-json", true);
    // Enter goes on to the next one, and back with Shift.
    fill(&rig, &mut stage, "Find", "lisbon");
    assert_eq!(position(&mut stage), "1 of 6");
    let marked = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let cells = tree.all("GridCell");
        let marked = cells.filter(|it| it.description.contains("Current match"));
        marked.map(|it| it.row).collect::<Vec<_>>()
    };
    let one = marked(&mut stage);
    rig.press(&mut stage, "enter");
    assert_eq!(position(&mut stage), "2 of 6");
    let two = marked(&mut stage);
    assert!(two.len() == 1 && two > one, "{one:?} {two:?}");
    rig.press(&mut stage, "shift-enter");
    assert_eq!(position(&mut stage), "1 of 6");
    // Another view of the same tab is searched for the same text.
    rig.click(&mut stage, "RadioButton", "Table");
    assert!(position(&mut stage).starts_with("1 of "));
}

#[test]
fn the_details_are_searched_when_they_have_the_focus() {
    covers!(UI: "UX-108");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let ada = stage.node("GridCell", "ada");
    stage.click(&ada);
    rig.click(&mut stage, "Button", "Details");
    let filter = stage
        .tree()
        .nodes
        .iter()
        .find(|node| node.name == "Filter fields and values" && node.role.ends_with("Input"))
        .unwrap()
        .clone();
    stage.click(&filter);
    find(&rig, &mut stage, "ada");
    assert_eq!(position(&mut stage), "1 of 1");
    assert_says(&mut stage, "Searches the fields in the details");
    assert_eq!(current(&mut stage, "Label"), ["name"]);
    assert!(current(&mut stage, "GridCell").is_empty());
    pictures(&rig, &mut stage, "find-details", true);
    // The details' own filter leaves less to search.
    fill(&rig, &mut stage, "Filter fields and values", "active");
    assert_eq!(position(&mut stage), "No matches");
    rig.press(&mut stage, "escape");
    assert_eq!(stage.tree().all("Search").count(), 0);
}

/// A value from the right is found as it is stored, in the table, the JSON and the details, and what
/// leads its line where it is drawn is no part of what is searched.
#[test]
fn a_value_from_the_right_is_found_as_it_is_stored() {
    covers!(UI: "UX-108", "SEC-128");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        let fields = json!({"title": {"stringValue": "אבג דה ו"}});
        firestore.put(DEFAULT, "words/one", fields);
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "words");
    let search = |stage: &mut Stage<AppView>| {
        find(&rig, stage, "\u{200e}");
        assert_eq!(position(stage), "No matches");
        fill(&rig, stage, "Find", "ג ד");
        assert_eq!(position(stage), "1 of 1");
    };
    search(&mut stage);
    assert_eq!(current(&mut stage, "GridCell"), ["אבג דה ו"]);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "RadioButton", "JSON");
    search(&mut stage);
    let found = current(&mut stage, "GridCell");
    assert!(
        found.len() == 1 && found[0].contains("\"אבג דה ו\""),
        "{found:?}"
    );
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "RadioButton", "Table");
    let one = stage.node("GridCell", "one");
    stage.click(&one);
    rig.click(&mut stage, "Button", "Details");
    let tree = stage.tree();
    let mut fields = tree.nodes.iter();
    let filter = fields
        .find(|node| node.name == "Filter fields and values" && node.role.ends_with("Input"))
        .unwrap()
        .clone();
    stage.click(&filter);
    search(&mut stage);
    assert_says(&mut stage, "Searches the fields in the details");
    assert_eq!(current(&mut stage, "Label"), ["title"]);
}

#[test]
fn hidden_columns_are_not_searched_and_that_is_said() {
    covers!(UI: "UX-108", "UX-101");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    find(&rig, &mut stage, "lisbon");
    assert_eq!(position(&mut stage), "1 of 6");
    assert!(!says(&mut stage, "hidden column"));
    menu_of(&rig, &mut stage, "ColumnHeader", "address");
    rig.click(&mut stage, "MenuItem", "Hide the column");
    assert_eq!(position(&mut stage), "No matches");
    assert_says(&mut stage, "1 hidden column is not searched");
}

#[test]
fn a_range_selected_after_find_begins_at_the_match() {
    covers!(UI: "UX-108", "UX-104");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let top = stage.node("GridCell", "0000");
    stage.click(&top);
    find(&rig, &mut stage, "0045");
    rig.press(&mut stage, "escape shift-down");
    let tree = stage.tree();
    let rows = tree.all("Row").filter(|row| row.selected == Some(true));
    let selected: Vec<_> = rows.map(|row| row.name.clone()).collect();
    assert_eq!(selected, ["0045", "0046"]);
    assert_says(&mut stage, "2 selected");
}

#[test]
fn a_card_shows_the_field_of_the_current_match_which_it_has_no_room_for() {
    covers!(UI: "UX-108", "FS-021");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.adapt(&mut stage, Setup::new(360.0, 800.0));
    let cards = |stage: &mut Stage<AppView>, text: &str| {
        let tree = stage.tree();
        let cards = tree.all("ListItem").filter(|card| card.name.contains(text));
        cards.map(|card| card.name.clone()).collect::<Vec<_>>()
    };
    assert!(cards(&mut stage, "Example").is_empty(), "no room for names");
    find(&rig, &mut stage, "berto ex");
    assert_eq!(position(&mut stage), "1 of 1");
    let shown = cards(&mut stage, "name: Berto Example");
    assert!(
        shown.len() == 1 && shown[0].starts_with("berto"),
        "{shown:?}"
    );
    assert_eq!(current(&mut stage, "ListItem"), shown);
    assert!(!says(&mut stage, "not searched"));
    pictures(&rig, &mut stage, "find-card", true);
}

#[test]
fn the_current_match_in_the_json_stays_in_its_document_and_field() {
    covers!(UI: "UX-108");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "JSON");
    find(&rig, &mut stage, "lisbon");
    rig.press(&mut stage, "f3 f3");
    assert_eq!(position(&mut stage), "3 of 6");
    let own = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let mut cells: Vec<_> = tree.all("GridCell").collect();
        cells.sort_by(|a, b| a.middle().1.total_cmp(&b.middle().1));
        let at = cells
            .iter()
            .position(|cell| cell.description.contains("Current match"))
            .unwrap();
        let documents = ["ada", "berto", "chidi", "dana", "aaron"];
        let heads = cells[..at].iter().rev().map(|cell| cell.name.clone());
        let mut heads = heads.filter_map(|name| {
            let is_it = |id: &&&str| name.contains(&format!("\"{id}\": {{"));
            documents.iter().find(is_it).copied()
        });
        heads.next()
    };
    assert_eq!(own(&mut stage), Some("chidi"));
    // One comes before it, with the same city.
    rig.network.firestore(|documents| {
        let city = json!({"mapValue": {"fields": {"city": {"stringValue": "Lisbon"}}}});
        // It takes so many lines that others stand where those of the match were.
        let tags = vec![json!({"stringValue": "tag"}); 60];
        let fields = json!({"address": city, "tags": {"arrayValue": {"values": tags}}});
        documents.put(DEFAULT, "users/aaron", fields);
    });
    rig.click(&mut stage, "Button", "Refresh");
    assert_eq!(position(&mut stage), "4 of 7");
    // The view did not move by itself; from above, the match comes in at its lower edge.
    rig.press(&mut stage, "shift-f3 f3");
    assert_eq!(own(&mut stage), Some("chidi"));
}

#[test]
fn a_large_result_is_searched_between_frames() {
    covers!(UI: "UX-108");
    let rig = stocked();
    rig.network.firestore(|documents| {
        for at in 0..6 {
            let text = format!("{} needle", "hay ".repeat(60_000));
            let fields = json!({"text": {"stringValue": text}});
            documents.put(DEFAULT, &format!("notes/n{at}"), fields);
        }
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "notes");
    find(&rig, &mut stage, "needle");
    // Whatever the clock did, a slice is not all of it before time passes.
    let early = position(&mut stage);
    for _ in 0..20 {
        stage.advance(Duration::from_millis(2));
    }
    assert_eq!(position(&mut stage), "1 of 6");
    assert_ne!(early, "1 of 6", "it was not all done at once");
    // Closing it ends it, and another text begins again.
    fill(&rig, &mut stage, "Find", "hay");
    rig.press(&mut stage, "escape");
    assert_eq!(stage.tree().all("Search").count(), 0);
}

#[test]
fn a_document_is_searched_and_the_menu_offers_it() {
    covers!(UI: "UX-108");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Open the document");
    find(&rig, &mut stage, "lisbon");
    assert_eq!(position(&mut stage), "1 of 1");
    assert_eq!(current(&mut stage, "GridCell").len(), 1);
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Search", "Find"));
    // What is known of the document besides its data is no such view.
    rig.click(&mut stage, "RadioButton", "Metadata");
    rig.press(&mut stage, "secondary-f");
    assert!(!has(&mut stage, "Search", "Find"));
}

#[test]
fn it_speaks_and_can_be_walked_in_every_window() {
    covers!(UI: "UX-044", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    find(&rig, &mut stage, "a");
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("find", setup, &mut stage);
    }
    is_walked("find", WIDTHS[3], &mut stage);
}

/// Find that is opened from a value that is being written searches the table, and Escape goes back
/// to the value, with its text as it was.
#[test]
fn escape_goes_back_to_the_value_that_was_being_written() {
    covers!(UI: "UX-372", "UX-108");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    let field = part(&mut stage, "name", "TextInput", "Value");
    stage.click(&field);
    stage.enter("!");
    let on = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let now = tree.focused().unwrap();
        (now.id.clone(), now.value.clone())
    };
    let before = on(&mut stage);
    find(&rig, &mut stage, "berto");
    assert_eq!(position(&mut stage), "1 of 2");
    rig.press(&mut stage, "escape");
    assert_eq!(on(&mut stage), before);
}

/// Find was opened from a field of the builder, and the builder was closed since. Escape gives the
/// focus to what was searched, and to that field when it is still there.
#[test]
fn escape_goes_to_the_documents_when_the_field_before_is_gone() {
    covers!(UI: "UX-108", "UX-372");
    for (closes, typed) in [(true, true), (true, false), (false, true)] {
        let rig = stocked();
        let mut stage = building(&rig);
        let limit = stage.node("TextInput", "Limit");
        stage.click(&limit);
        rig.press(&mut stage, "secondary-f");
        if typed {
            stage.enter("exam");
            rig.settle(&mut stage);
        }
        if closes {
            rig.click(&mut stage, "Button", "Query");
            assert!(stage.tree().find("TextInput", "Limit").is_none());
            let field = stage.node("SearchInput", "Find");
            stage.click(&field);
        }
        rig.press(&mut stage, "escape");
        assert_eq!(stage.tree().all("Search").count(), 0);
        let tree = stage.tree();
        let owner = tree.focus_owner().map(|it| it.name.clone());
        let wanted = if closes {
            "Documents of users"
        } else {
            "Limit"
        };
        assert_eq!(owner.as_deref(), Some(wanted), "{closes} {typed}");
    }
}
