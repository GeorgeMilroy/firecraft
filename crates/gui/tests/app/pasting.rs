//! Pasting into the cells of a table: what is on the clipboard is shown before it is sent, and
//! nothing is sent that does not fit. The clipboard is the one of the test.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};
use gpui::Modifiers;
use serde_json::{Value, json};

use crate::changing::undo;
use crate::columns::{headers, of_header};
use crate::editing::{has, held};
use crate::firestore::{DEFAULT, collection, ids, menu_of, says, select, stocked};
use crate::pictures::{first, pictures};
use crate::pressing::in_a_browser;
use crate::querying::{choose, condition, last, types};
use crate::rig::{PROJECT, Rig};
use crate::say::assert_says;
use crate::several::{peopled, result};

const DIALOG: &str = "Paste into the table";
const TYPE: &str = "Type of the values for fields that are not there yet";

fn people(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    rig.network.forget_sent();
    stage
}

/// Clicks the cell that begins with `cell` and pastes `text` there with the keys.
fn paste(rig: &Rig, stage: &mut Stage<AppView>, cell: &str, text: &str) {
    select(rig, stage, cell, Modifiers::none());
    stage.set_clipboard(text);
    rig.press(stage, "secondary-v");
}

fn age(rig: &Rig, id: &str) -> Value {
    held(rig, &format!("users/{id}"))
        .unwrap()
        .get("age")
        .cloned()
        .unwrap()
}

fn types_the_project(rig: &Rig, stage: &mut Stage<AppView>) {
    let field = stage.tree().starting("TextInput", "Type the project ID");
    stage.click(&field);
    stage.enter(PROJECT);
    rig.settle(stage);
}

#[test]
fn what_is_pasted_is_shown_and_agreed_to_before_it_is_sent() {
    covers!(UI: "UX-206", "FS-218", "SEC-052", "UX-114");
    let rig = stocked();
    let mut stage = people(&rig);
    paste(&rig, &mut stage, "36", "37\n41\n29\n");
    assert!(has(&mut stage, "Dialog", DIALOG));
    for part in ["Shop, live", "Production", "It falls on 3 documents."] {
        assert_says(&mut stage, part);
    }
    for part in ["users/ada", "36, Integer", "37, Integer", "29, Integer"] {
        assert_says(&mut stage, part);
    }
    assert_says(&mut stage, "1 holds what was pasted already");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    rig.click(&mut stage, "Button", "Paste into 2 documents");
    // Values that are there are replaced: on Production the project is typed for that.
    assert!(has(&mut stage, "AlertDialog", "Paste into 2 documents?"));
    assert_eq!(rig.network.commits(), 0);
    types_the_project(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Paste into 2 documents");
    assert_eq!(rig.network.commits(), 1);
    let ages = ["ada", "berto", "chidi", "dana"].map(|id| age(&rig, id));
    let number = |text: &str| json!({"integerValue": text});
    assert_eq!(ages, ["37", "41", "29", "52"].map(number));
    assert!(has(&mut stage, "GridCell", "37"));
    undo(&rig, &mut stage);
    rig.confirm(&mut stage);
}

#[test]
fn a_paste_into_one_document_is_saved_as_an_edit_of_it() {
    covers!(UI: "UX-206", "SEC-052", "FS-302");
    let rig = stocked();
    let mut stage = people(&rig);
    paste(&rig, &mut stage, "36", "37");
    assert_says(&mut stage, "37, Integer");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_eq!(rig.network.commits(), 0);
    let tree = stage.tree();
    assert_eq!(tree.focused().unwrap().role, "GridCell", "where it began");
    rig.press(&mut stage, "secondary-v");
    // What was shown is the confirmation of one document.
    rig.click(&mut stage, "Button", "Paste into 1 document");
    assert_eq!(rig.network.commits(), 1);
    assert_eq!(age(&rig, "ada"), json!({"integerValue": "37"}));
    assert_says(&mut stage, "The document was saved.");
    undo(&rig, &mut stage);
}

#[test]
fn a_paste_begins_at_the_first_cell_of_the_block_that_is_taken() {
    covers!(UI: "UX-206", "UX-105");
    let rig = stocked();
    let mut stage = people(&rig);
    select(&rig, &mut stage, "41", Modifiers::none());
    rig.press(&mut stage, "shift-right");
    rig.press(&mut stage, "shift-up");
    stage.set_clipboard("37");
    rig.press(&mut stage, "secondary-v");
    assert_says(&mut stage, "users/ada");
    assert_says(&mut stage, "37, Integer");
}

/// The documents that a paste falls on are those that are shown, in the order and with the columns
/// that are shown: not the next ones that were loaded, nor what is hidden between them.
#[test]
fn a_paste_falls_on_what_a_sorted_and_filtered_table_shows() {
    covers!(UI: "UX-206", "FS-216", "SEC-052");
    let rig = stocked();
    let mut stage = rig.mount(Setup::new(1920.0, 1080.0));
    collection(&rig, &mut stage, "users");
    of_header(&rig, &mut stage, "age", "Sort, falling");
    of_header(&rig, &mut stage, "score", "Move left");
    of_header(&rig, &mut stage, "joined", "Hide the column");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    condition(&rig, &mut stage, "age", ">", "");
    choose(&rig, &mut stage, "Type", "Integer");
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "40");
    assert_eq!(ids(&mut stage), ["dana", "fumiko", "berto"]);
    let shown = headers(&mut stage);
    let mut shown = shown.iter().skip_while(|it| *it != "age");
    let three = [shown.next(), shown.next(), shown.next()];
    assert_eq!(three.map(Option::unwrap), ["age", "score", "name"]);
    let all = ["ada", "berto", "chidi", "dana", "emil", "fumiko", "ghost"];
    let stored = |rig: &Rig| all.map(|id| held(rig, &format!("users/{id}")).unwrap());
    let mut wanted = stored(&rig);
    let mut writes = |id: &str, (age, name, score): (&str, &str, f64)| {
        let at = all.iter().position(|it| *it == id).unwrap();
        wanted[at]["age"] = json!({"integerValue": age});
        wanted[at]["name"] = json!({"stringValue": name});
        wanted[at]["score"] = json!({"doubleValue": score});
        wanted.clone()
    };
    rig.network.forget_sent();

    paste(
        &rig,
        &mut stage,
        "52",
        "53\t1.5\tDana D.\n48\t2.5\tFumiko F.",
    );
    assert!(has(&mut stage, "Dialog", DIALOG));
    assert_says(&mut stage, "It falls on 2 documents.");
    for part in ["users/dana", "users/fumiko", "53, Integer", "2.5, Double"] {
        assert_says(&mut stage, part);
    }
    assert!(!says(&mut stage, "users/berto"));
    rig.click(&mut stage, "Button", "Paste into 2 documents");
    types_the_project(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Paste into 2 documents");
    assert_eq!(rig.network.commits(), 1);
    writes("dana", ("53", "Dana D.", 1.5));
    let both = writes("fumiko", ("48", "Fumiko F.", 2.5));
    assert_eq!(stored(&rig), both);

    // The second row that is shown is the last one of the three that was loaded.
    paste(&rig, &mut stage, "48", "49\t3.5\tFumi");
    assert_says(&mut stage, "users/fumiko");
    assert_says(&mut stage, "49, Integer");
    for other in ["users/dana", "users/berto"] {
        assert!(!says(&mut stage, other), "{other}");
    }
    rig.click(&mut stage, "Button", "Paste into 1 document");
    assert_eq!(rig.network.commits(), 2);
    assert_eq!(stored(&rig), writes("fumiko", ("49", "Fumi", 3.5)));
}

#[test]
fn what_does_not_fit_is_named_and_nothing_is_sent() {
    covers!(UI: "UX-206", "FS-094");
    let rig = stocked();
    let mut stage = people(&rig);
    paste(&rig, &mut stage, "36", "37\nold\n");
    assert_says(&mut stage, "1 value cannot be written where it falls.");
    assert_says(
        &mut stage,
        "Row users/berto, field age: old is not of type Integer",
    );
    assert!(stage.node("Button", "Paste into 1 document").disabled);
    rig.press(&mut stage, "escape");
    // Larger than the rows there are.
    paste(&rig, &mut stage, "36", &"1\n".repeat(9));
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_says(&mut stage, "The pasted block is 9 rows by 1 columns");
    paste(&rig, &mut stage, "36", &"1\n".repeat(1_001));
    assert_says(&mut stage, "more than the 1,000 cells");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn the_type_of_a_field_that_is_not_there_is_chosen_by_the_user() {
    covers!(UI: "UX-206", "FS-218");
    let rig = stocked();
    let mut stage = people(&rig);
    // The last row has no "active", in which the others hold a Boolean.
    select(&rig, &mut stage, "ghost", Modifiers::none());
    rig.press(&mut stage, "right");
    stage.set_clipboard("true");
    rig.press(&mut stage, "secondary-v");
    assert_says(&mut stage, "Choose the type of the values");
    assert!(stage.node("Button", "Paste").disabled);
    choose(&rig, &mut stage, TYPE, "Boolean");
    assert_says(&mut stage, "true, Boolean");
    rig.click(&mut stage, "Button", "Paste into 1 document");
    let ghost = held(&rig, "users/ghost").unwrap();
    assert_eq!(ghost["active"], json!({"booleanValue": true}));
}

#[test]
fn pasting_is_in_the_menu_and_the_palette_and_not_offered_where_nothing_is_edited() {
    covers!(UI: "UX-206", "UX-028", "FS-211");
    let rig = peopled();
    let mut stage = people(&rig);
    stage.set_clipboard("37");
    menu_of(&rig, &mut stage, "GridCell", "36");
    assert_eq!(stage.node("MenuItem", "Paste here…").shortcut, "Ctrl+V");
    rig.click(&mut stage, "MenuItem", "Paste here…");
    assert!(has(&mut stage, "Dialog", DIALOG));
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "secondary-k");
    stage.enter(">paste here");
    rig.settle(&mut stage);
    let tree = stage.tree();
    let mut offered = tree.all("ListBoxOption");
    assert!(offered.any(|it| it.name.contains("Paste here")));
    rig.press(&mut stage, "escape");
    // The rows of several targets are read-only.
    let mut stage = result(&rig);
    rig.network.forget_sent();
    stage.set_clipboard("37");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "secondary-v");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_says(&mut stage, "This result is read-only.");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn a_text_that_is_typed_takes_a_paste_itself() {
    covers!(UI: "UX-206", "UX-105");
    let rig = stocked();
    let mut stage = people(&rig);
    select(&rig, &mut stage, "36", Modifiers::none());
    rig.press(&mut stage, "enter");
    stage.set_clipboard("37");
    rig.press(&mut stage, "secondary-v");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_browser_is_asked_for_the_clipboard_only_with_the_keys() {
    covers!(UI: "UX-206", "SEC-033");
    let rig = in_a_browser();
    let mut stage = people(&rig);
    stage.set_clipboard("37");
    menu_of(&rig, &mut stage, "GridCell", "36");
    rig.click(&mut stage, "MenuItem", "Paste here…");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_says(&mut stage, "to paste here.");
    // The key alone brings nothing either: the page hands the text over.
    rig.press(&mut stage, "secondary-v");
    assert!(!says(&mut stage, DIALOG));
    stage.change(|view, window, cx| view.hand_over("38", window, cx));
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Dialog", DIALOG));
}

#[test]
fn pictures_of_a_paste() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = people(&rig);
    paste(&rig, &mut stage, "36", "37\n41\n29\n");
    pictures(&rig, &mut stage, "paste-shown", false);
    rig.press(&mut stage, "escape");
    select(&rig, &mut stage, "fumiko", Modifiers::none());
    stage.set_clipboard("x\tno\nx\ttrue\n");
    rig.press(&mut stage, "secondary-v");
    pictures(&rig, &mut stage, "paste-refused", false);
}

/// The notice of a change offers to undo it and stays until it is dismissed. What is offered at the
/// foot of the table can be used meanwhile, and what it opens has the focus.
#[test]
fn a_notice_that_stays_leaves_the_foot_of_the_table_free() {
    covers!(UI: "UX-353", "UX-130", "FS-053");
    for size in [
        first(),
        Setup::new(360.0, 740.0),
        Setup::new(1920.0, 1080.0),
    ] {
        let rig = stocked();
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "users");
        paste(&rig, &mut stage, "36", "37");
        rig.click(&mut stage, "Button", "Paste into 1 document");
        stage.resize(size.width, size.height);
        rig.settle(&mut stage);
        assert!(has(&mut stage, "Button", "Undo"));
        let notice = stage.node("Status", "The document was saved.");
        let [_, _, _, bottom] = notice.bounds.unwrap();
        let [_, top, ..] = stage.node("Button", "Filter loaded rows").bounds.unwrap();
        assert!(bottom <= top, "{bottom}, {top}");
        rig.click(&mut stage, "Button", "Filter loaded rows");
        let tree = stage.tree();
        assert_eq!(tree.focused().unwrap().role, "TextInput");
        types(&rig, &mut stage, "berto");
        assert!(says(&mut stage, "1 of 7 loaded rows"));
        assert!(has(&mut stage, "Button", "Undo"), "it stays");
    }
}

/// The foot of the upper of two panes is not at the bottom of the window: a notice does not stand
/// on it in the middle, wherever the edge between the panes is.
#[test]
fn a_notice_stands_at_the_bottom_when_only_the_pane_above_has_a_foot() {
    covers!(UI: "UX-353", "UX-022");
    let rig = stocked();
    let mut stage = rig.mount(Setup::new(1920.0, 1000.0));
    collection(&rig, &mut stage, "users");
    paste(&rig, &mut stage, "36", "37");
    rig.click(&mut stage, "Button", "Paste into 1 document");
    let bottom = |stage: &mut Stage<AppView>| {
        let notice = stage.node("Status", "The document was saved.");
        notice.bounds.unwrap()[3]
    };
    let above_the_foot = bottom(&mut stage);
    menu_of(&rig, &mut stage, "Tab", "users");
    rig.click(&mut stage, "MenuItem", "Split below");
    // The pane below was not loaded, and has no foot.
    let (x, y) = stage.node("Splitter", "Between pane 1 and pane 2").middle();
    stage.drag((x, y), (x, y + 200.0));
    rig.settle(&mut stage);
    let [_, foot, ..] = stage.node("Button", "Filter loaded rows").bounds.unwrap();
    assert!(foot > 600.0 && foot < 850.0, "{foot}");
    let now = bottom(&mut stage);
    assert!(now > above_the_foot, "{now}, {above_the_foot}");
}

/// The notices that are there, the oldest first, and how far down the foot of the page begins.
fn notices(stage: &mut Stage<AppView>) -> (Vec<Node>, f32) {
    let tree = stage.tree();
    let notices = tree.all("Status");
    let notices = notices.filter(|it| it.name == "The document was saved.");
    let [_, foot, ..] = tree.get("Button", "Filter loaded rows").bounds.unwrap();
    (notices.cloned().collect(), foot)
}

fn is_in_view(node: &Node, foot: f32) -> bool {
    let [_, top, _, bottom] = node.bounds.unwrap();
    top >= 0.0 && bottom <= foot
}

/// Windows with too little room for four notices.
const LOW: [(f32, f32); 3] = [(360.0, 320.0), (360.0, 400.0), (1280.0, 320.0)];

/// Four notices that offer to undo a change, in a window of this size.
fn four_notices(rig: &Rig, (width, height): (f32, f32)) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    for (before, after) in [("36", "37"), ("41", "42"), ("28", "29"), ("52", "53")] {
        paste(rig, &mut stage, before, after);
        rig.click(&mut stage, "Button", "Paste into 1 document");
    }
    stage.resize(width, height);
    rig.settle(&mut stage);
    assert_eq!(notices(&mut stage).0.len(), 4);
    stage
}

/// Where everything is that is drawn beneath the notices.
fn beneath(stage: &mut Stage<AppView>) -> Vec<(String, Option<[f32; 4]>)> {
    let tree = stage.tree();
    let over = |node: &Node| {
        let mut notices = tree.all("Status").chain(tree.all("ScrollBar"));
        notices.any(|it| it.id == node.id || tree.is_inside(node, it))
    };
    let beneath = tree.nodes.iter().filter(|node| !over(node));
    beneath.map(|it| (it.id.clone(), it.bounds)).collect()
}

/// The bar beside notices that scroll lies on none of what takes them away.
#[test]
fn a_notice_that_scrolls_is_dismissed_at_either_edge_of_its_button() {
    covers!(UI: "UX-353");
    for size in LOW {
        for at_right in [false, true] {
            let rig = stocked();
            let mut stage = four_notices(&rig, size);
            let (all, _) = notices(&mut stage);
            let tree = stage.tree();
            let mut dismiss = tree.all("Button").filter(|it| it.name == "Dismiss");
            let dismiss = dismiss.find(|it| tree.is_inside(it, &all[3])).unwrap();
            let [left, _, right, _] = dismiss.bounds.unwrap();
            let x = if at_right { right - 2.0 } else { left + 2.0 };
            let at = (x, dismiss.middle().1);
            stage.click_at(at);
            rig.settle(&mut stage);
            let (left, _) = notices(&mut stage);
            assert_eq!(left.len(), 3, "{size:?}: a press at {at:?} does nothing");
        }
    }
}

/// The wheel over a notice, or between two, scrolls the notices alone, also at their end.
#[test]
fn the_wheel_over_the_notices_leaves_the_table_in_place() {
    covers!(UI: "UX-353");
    for size in LOW {
        let rig = stocked();
        let mut stage = four_notices(&rig, size);
        let before = beneath(&mut stage);
        let (all, _) = notices(&mut stage);
        let [over, last] = [&all[2], &all[3]].map(|it| it.bounds.unwrap());
        let between = (all[3].middle().0, f32::midpoint(over[3], last[1]));
        assert!(over[3] < between.1 && between.1 < last[1], "{size:?}");
        for at in [all[3].middle(), between] {
            for _ in 0..2 {
                stage.scroll(at, (0.0, -60.0));
                assert_eq!(beneath(&mut stage), before, "{size:?}: {at:?}");
            }
        }
    }
}

/// In a low window there is no room for every notice that offers to undo a change: the newest is
/// in view first, and the wheel and the keys bring each of them there.
#[test]
fn every_notice_can_be_reached_in_a_low_window() {
    covers!(UI: "UX-353", "UX-121", "UX-130");
    for size in LOW {
        let rig = stocked();
        let mut stage = four_notices(&rig, size);
        let size = format!("{size:?}");
        let (all, foot) = notices(&mut stage);
        assert!(is_in_view(&all[3], foot), "{size}: {}", all[3]);
        assert!(!is_in_view(&all[0], foot), "{size}: there is room for all");

        // The keys: each has its controls in view while they have the focus.
        let mut reached = Vec::new();
        for _ in 0..200 {
            stage.press("tab");
            rig.settle(&mut stage);
            let tree = stage.tree();
            let Some(now) = tree.focused().filter(|it| it.name == "Dismiss") else {
                continue;
            };
            if reached.contains(&now.id) {
                break;
            }
            assert!(is_in_view(now, foot), "{size}: {now}");
            reached.push(now.id.clone());
        }
        assert_eq!(reached.len(), 4, "{size}");

        // The wheel, over a notice that is in view: down to the newest and up to the oldest.
        let mut wheel = |by| {
            let (all, _) = notices(&mut stage);
            let there = all.iter().find(|it| is_in_view(it, foot)).unwrap();
            stage.scroll(there.middle(), (0.0, by));
            notices(&mut stage).0
        };
        let all = wheel(-2_000.0);
        assert!(is_in_view(&all[3], foot), "{size}: {}", all[3]);
        assert!(!is_in_view(&all[0], foot), "{size}");
        let all = wheel(2_000.0);
        assert!(is_in_view(&all[0], foot), "{size}: {}", all[0]);
        assert!(!is_in_view(&all[3], foot), "{size}");
        let tree = stage.tree();
        let mut dismiss = tree.all("Button").filter(|it| it.name == "Dismiss");
        let dismiss = dismiss.find(|it| tree.is_inside(it, &all[0])).unwrap();
        stage.click(&dismiss.clone());
        rig.settle(&mut stage);
        assert_eq!(notices(&mut stage).0.len(), 3, "{size}");
    }
}

/// A vector and a map with a reserved name take no text, whatever it reads as, and keep what would
/// fit beside them from being written.
#[test]
fn a_paste_over_values_that_are_not_edited_names_each_and_sends_nothing() {
    covers!(UI: "UX-206", "FS-094");
    let vector = json!({"mapValue": {"fields": {
        "__type__": {"stringValue": "__vector__"},
        "value": {"arrayValue": {"values": [{"doubleValue": 0.5}, {"doubleValue": 1.5}]}},
    }}});
    let reserved = json!({"mapValue": {"fields": {"__kind__": {"stringValue": "x"}}}});
    for (first_of, others, text, named) in [
        (
            json!({"integerValue": "5"}),
            [vector, reserved.clone()],
            "8\n[1.0, 2.0]\n{\"a\": 1}",
            vec!["e2", "e3"],
        ),
        (
            json!({"stringValue": "5"}),
            [reserved, json!({"stringValue": "b"})],
            "x\ny\nz",
            vec!["e2"],
        ),
    ] {
        let rig = stocked();
        let [second, third] = others;
        let there = [("e1", first_of), ("e2", second), ("e3", third)];
        rig.network.firestore(|firestore| {
            for (id, value) in &there {
                firestore.put(DEFAULT, &format!("kept/{id}"), json!({"tag": value}));
            }
        });
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "kept");
        rig.network.forget_sent();
        paste(&rig, &mut stage, "5, ", text);
        assert!(has(&mut stage, "Dialog", DIALOG));
        for (id, _) in &there {
            let said = format!("Row kept/{id}, field tag: holds a value FireCraft does not edit");
            assert_eq!(says(&mut stage, &said), named.contains(id), "{id}");
        }
        let tree = stage.tree();
        let mut buttons = tree.all("Button");
        let goes = buttons.find(|it| it.name.starts_with("Paste into"));
        assert!(goes.unwrap().disabled);
        rig.press(&mut stage, "secondary-enter");
        assert_eq!(rig.network.sent(), Vec::<String>::new());
        for (id, value) in there {
            assert_eq!(
                held(&rig, &format!("kept/{id}")),
                Some(json!({"tag": value}))
            );
        }
    }
}
