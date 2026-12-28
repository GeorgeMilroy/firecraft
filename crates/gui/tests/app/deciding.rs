//! What the user decides about a change is decided once, on what was shown, and on purpose: two
//! questions that follow each other, two versions that look alike, many documents at once, and
//! what stays undecided.

use std::time::Duration;

use firecraft_engine::commands::activity::{
    EntryView, List, ListParams, LookUp, LookUpParams, Undo,
};
use firecraft_gui::app::AppView;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::FakeKvStore;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Node, Setup, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::changing::{act, select_to, undo};
use crate::editing::{beside, editing, has, held, is_unsaved, others_set, part, types, wait};
use crate::firestore::{DEFAULT, collection, menu_of, says, stocked};
use crate::pictures::{first, pictures};
use crate::querying::{choose, last};
use crate::rig::{Rig, window};

/// Presses twice where `name` is, as a double click does: the second press meets whatever is
/// there by then.
fn press_twice(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    rig.read(stage);
    let at = last(stage, "Button", name).middle();
    for count in [1, 2] {
        stage.push(at, MouseButton::Left, Modifiers::none(), count);
        stage.release(at, MouseButton::Left, Modifiers::none());
        rig.settle(stage);
    }
}

fn windows() -> [Setup; 5] {
    [
        (360.0, 760.0),
        (500.0, 700.0),
        (800.0, 600.0),
        (1_280.0, 760.0),
        (1_280.0, 1_600.0),
    ]
    .map(|(width, height)| window(width, height))
}

fn text(rig: &Rig, path: &str, field: &str) -> Option<Value> {
    held(rig, path)?.get(field).cloned()
}

/// The document `ada` with an edit that removes its score, and the review of it.
fn removing(rig: &Rig) -> Stage<AppView> {
    let mut stage = editing(rig, "ada");
    let remove = part(&mut stage, "score", "Button", "Remove score");
    stage.click(&remove);
    rig.settle(&mut stage);
    rig.press(&mut stage, "ctrl-s");
    stage
}

#[test]
fn one_question_says_that_a_change_cannot_be_undone() {
    covers!(UI: "FS-161", "SEC-052");
    let rig = stocked();
    rig.set("undo.capture", false);
    let mut stage = removing(&rig);
    assert!(has(&mut stage, "Dialog", "Save ada?"));
    assert!(says(&mut stage, "This cannot be undone"));
    rig.click(&mut stage, "Button", "Save");
    assert!(text(&rig, "users/ada", "score").is_none());
    assert_eq!(rig.network.commits(), 1);
    assert!(!has(&mut stage, "Dialog", "Save ada?"), "it is asked twice");
}

#[test]
fn a_double_press_answers_no_question_that_follows() {
    covers!(UI: "SEC-052", "FS-161");
    for setup in windows() {
        let rig = stocked();
        let mut stage = removing(&rig);
        // It is switched off while the difference is shown, which does not say it.
        rig.set("undo.capture", false);
        rig.adapt(&mut stage, setup);
        rig.settle(&mut stage);
        press_twice(&rig, &mut stage, "Save");
        let width = setup.width;
        assert_eq!(rig.network.commits(), 0, "{width}: it is answered unread");
        assert!(says(&mut stage, "This cannot be undone"), "{width}");
        let tree = stage.tree();
        let focused = tree.focused().map(|node| node.name.clone());
        assert_eq!(focused.as_deref(), Some("Cancel"), "{width}");
        // A press on purpose is taken, in the same place too.
        stage.advance(Duration::from_millis(600));
        rig.click(&mut stage, "Button", "Save");
        assert_eq!(rig.network.commits(), 1, "{width}");
    }
}

#[test]
fn a_slow_double_press_answers_no_question_that_follows() {
    covers!(UI: "SEC-052");
    let rig = stocked();
    let mut stage = removing(&rig);
    rig.set("undo.capture", false);
    rig.read(&mut stage);
    let at = last(&mut stage, "Button", "Save").middle();
    for count in [1, 2] {
        stage.push(at, MouseButton::Left, Modifiers::none(), count);
        stage.release(at, MouseButton::Left, Modifiers::none());
        rig.settle(&mut stage);
        // The first press opened the question, and the second one has not answered it.
        assert!(says(&mut stage, "This cannot be undone"), "{count}");
        stage.advance(Duration::from_millis(800));
    }
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_double_press_that_moves_answers_no_question_that_follows() {
    covers!(UI: "SEC-052");
    for away in [13.0, 24.0] {
        let rig = stocked();
        let mut stage = removing(&rig);
        rig.set("undo.capture", false);
        rig.read(&mut stage);
        let mut at = last(&mut stage, "Button", "Save").middle();
        for count in [1, 2] {
            stage.push(at, MouseButton::Left, Modifiers::none(), count);
            stage.release(at, MouseButton::Left, Modifiers::none());
            rig.settle(&mut stage);
            // As far as the first moment, and within the time of a slow double click.
            stage.advance(Duration::from_millis(700));
            at.0 -= away;
        }
        assert_eq!(rig.network.commits(), 0, "{away}");
        assert!(says(&mut stage, "This cannot be undone"), "{away}");
    }
}

#[test]
fn a_button_that_destroys_takes_no_press_before_it_can_be_read_and_the_keyboard_does_not_wait() {
    covers!(UI: "SEC-052", "UX-121");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    act(&rig, &mut stage, "ada", "Delete the document…");
    // The pointer is on the menu entry still, far from the button.
    let button = last(&mut stage, "Button", "Delete the document");
    stage.click(&button);
    rig.settle(&mut stage);
    assert!(held(&rig, "users/ada").is_some(), "it is taken unread");
    assert!(has(&mut stage, "AlertDialog", "Delete ada?"));
    stage.advance(Duration::from_millis(600));
    stage.click(&button);
    rig.settle(&mut stage);
    assert!(held(&rig, "users/ada").is_none());

    act(&rig, &mut stage, "berto", "Delete the document…");
    // The safe one takes a press at once, and the keyboard gets to the other at once.
    let cancel = last(&mut stage, "Button", "Cancel");
    stage.click(&cancel);
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "AlertDialog", "Delete berto?"));
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.press_at_once(&mut stage, "tab");
    rig.press_at_once(&mut stage, "enter");
    assert!(held(&rig, "users/berto").is_none(), "the keyboard waits");
}

#[test]
fn a_double_press_deletes_no_version_that_was_just_shown() {
    covers!(UI: "SEC-052", "FS-091");
    for setup in windows() {
        let rig = stocked();
        let mut stage = beside(&rig, "ada");
        others_set(&rig, "users/ada", &json!({"age": {"integerValue": "99"}}));
        act(&rig, &mut stage, "ada", "Delete the document…");
        rig.adapt(&mut stage, setup);
        rig.settle(&mut stage);
        press_twice(&rig, &mut stage, "Delete the document");
        assert!(has(&mut stage, "Button", "Delete the new version"));
        assert!(held(&rig, "users/ada").is_some());
    }
}

#[test]
fn an_overwrite_that_was_cancelled_is_still_to_be_decided() {
    covers!(UI: "SEC-057", "UX-365", "FS-088");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    others_set(&rig, "users/ada", &json!({"age": {"integerValue": "99"}}));
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    rig.click(&mut stage, "Button", "Overwrite with mine");
    rig.press(&mut stage, "escape");
    assert!(has(&mut stage, "Button", "Compare and decide"));
    let commits = rig.network.commits();
    rig.press(&mut stage, "ctrl-w");
    assert!(stage.tree().get("Button", "Save").disabled);
    rig.press(&mut stage, "escape");
    assert!(is_unsaved(&mut stage, "users"));
    assert_eq!(rig.network.commits(), commits);
    assert_eq!(
        text(&rig, "users/ada", "age"),
        Some(json!({"integerValue": "99"}))
    );
    rig.click(&mut stage, "Button", "Compare and decide");
    rig.click(&mut stage, "Button", "Overwrite with mine");
    rig.confirm(&mut stage);
    assert_eq!(
        text(&rig, "users/ada", "age"),
        Some(json!({"integerValue": "36"}))
    );
}

/// Presses the main button after a look at the question, wherever the pointer was.
fn decide(rig: &Rig, stage: &mut Stage<AppView>) {
    stage.advance(Duration::from_millis(600));
    rig.confirm(stage);
}

fn undo_last(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.press(stage, "ctrl-k");
    stage.enter("undo last");
    rig.settle(stage);
    rig.press(stage, "enter");
}

#[test]
fn a_change_that_was_made_again_is_the_last_one() {
    covers!(UI: "FS-302", "UX-162");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    crate::editing::select(&rig, &mut stage, "ada");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "age", "Value", "37");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    undo(&rig, &mut stage);
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "The change was undone."));
    let redo = last(&mut stage, "Button", "Redo");
    stage.click(&redo);
    rig.settle(&mut stage);
    // The notice that offered it is gone, and so is what it said.
    assert!(!says(&mut stage, "The change was undone."));
    assert!(says(&mut stage, "Make the change of 1 document again?"));
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "The change was made again."));
    assert!(!has(&mut stage, "Button", "Redo"));
    rig.press(&mut stage, "ctrl-k");
    stage.enter("undo last");
    rig.settle(&mut stage);
    assert!(says(
        &mut stage,
        "Undo last change: making a change again in Shop, live"
    ));
    rig.press(&mut stage, "enter");
    decide(&rig, &mut stage);
    assert_eq!(
        text(&rig, "users/ada", "age"),
        Some(json!({"integerValue": "36"}))
    );
    assert!(held(&rig, "users/berto").is_none(), "another was undone");
}

#[test]
fn a_notice_goes_when_what_it_says_holds_no_longer() {
    covers!(UI: "FS-302");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    act(&rig, &mut stage, "ada", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    assert!(says(&mut stage, "The document was deleted."));
    // It is undone from the palette, and its notice offers it no more.
    undo_last(&rig, &mut stage);
    assert!(!says(&mut stage, "The document was deleted."));
    assert!(!has(&mut stage, "Button", "Undo"));
    assert!(says(&mut stage, "The change was undone."));
    // An undo that fails stands alone, beside no word of the one before.
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    undo_last(&rig, &mut stage);
    if has(&mut stage, "Button", "Go on") || has(&mut stage, "Button", "Make it again") {
        decide(&rig, &mut stage);
    }
    wait(&rig, &mut stage);
    assert!(says(&mut stage, "The change was not made again."));
    assert!(!says(&mut stage, "The change was undone."));
    // What the failed one said goes when the next begins.
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    undo_last(&rig, &mut stage);
    if has(&mut stage, "Button", "Make it again") {
        decide(&rig, &mut stage);
    }
    assert!(says(&mut stage, "The change was made again."));
    assert!(!says(&mut stage, "The change was not made again."));
}

fn sets(rig: &Rig, path: &str, field: &str, value: &str) {
    others_set(rig, path, &json!({field: {"stringValue": value}}));
}

/// The names and descriptions of what differs, in one text.
fn read_out(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let said = tree.nodes.iter();
    said.map(|node| format!("{}\n{}\n", node.name, node.description))
        .collect()
}

#[test]
fn a_change_at_the_end_of_a_long_text_is_shown() {
    covers!(UI: "UX-114", "SEC-052");
    let rig = stocked();
    let long = "x".repeat(700);
    sets(&rig, "users/ada", "note", &format!("{long}a"));
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "note", "Value", &format!("{long}b"));
    rig.press(&mut stage, "ctrl-s");
    let item = stage.tree().get("ListItem", "Changed: note").clone();
    assert!(item.description.contains("xxa, String"), "{item:?}");
    assert!(item.description.contains("xxb, String"));
    assert!(says(&mut stage, "600 characters before this are not shown"));
    assert!(says(&mut stage, "The first difference is at character 701"));
    // All of it can be seen.
    for _ in 0..3 {
        rig.click(&mut stage, "Button", "Show more before");
    }
    assert!(!says(&mut stage, "before this are not shown"));
    assert!(!has(&mut stage, "Button", "Show more before"));
    rig.press(&mut stage, "escape");

    // The same where one of two versions is chosen.
    sets(&rig, "users/ada", "note", &format!("{long}c"));
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    let shown = read_out(&mut stage);
    for (name, end) in [("As it was read", "a"), ("Yours", "b"), ("Now", "c")] {
        let part = format!("{name}: 600 characters before this are not shown. ");
        let mut lines = shown.lines();
        let line = lines.find(|line| line.starts_with(&part));
        let line = line.unwrap_or_else(|| panic!("{shown}"));
        assert!(line.ends_with(&format!("x{end}, String")), "{line}");
    }
}

#[test]
fn versions_that_look_alike_are_told_apart_in_words() {
    covers!(UI: "UX-114", "SEC-128");
    let rig = stocked();
    sets(&rig, "users/ada", "note", "same");
    let mut stage = beside(&rig, "ada");
    others_set(
        &rig,
        "users/ada",
        &json!({"note": {"stringValue": "same\u{200b}"}, "age": {"doubleValue": 36.0}}),
    );
    act(&rig, &mut stage, "ada", "Delete the document…");
    rig.confirm(&mut stage);
    let shown = read_out(&mut stage);
    assert!(shown.contains("Now: same⟨U+200B⟩, String"), "{shown}");
    assert!(shown.contains("Now: U+200B."), "{shown}");
    // The integer and the double are not written alike, and each is named.
    assert!(shown.contains("36, Integer"), "{shown}");
    assert!(shown.contains("Now: 36.0, Double"), "{shown}");
    assert!(!shown.contains('\u{200b}'));
}

/// `rig` with the age of `ada` changed and the change undone, which others then wrote over, and
/// "Redo" pressed.
fn redone(rig: &Rig, others: &Value) -> Stage<AppView> {
    let mut stage = editing(rig, "ada");
    types(rig, &mut stage, "age", "Value", "37");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    undo(rig, &mut stage);
    rig.confirm(&mut stage);
    others_set(rig, "users/ada", others);
    let redo = last(&mut stage, "Button", "Redo");
    stage.click(&redo);
    rig.settle(&mut stage);
    if has(&mut stage, "Button", "Make it again") {
        rig.confirm(&mut stage);
    }
    stage
}

#[test]
fn a_change_that_is_made_again_over_that_of_others_is_not_called_an_undo() {
    covers!(UI: "FS-302", "UX-162", "UX-114");
    let rig = stocked();
    let mut stage = redone(&rig, &json!({"age": {"integerValue": "99"}}));
    let shown = read_out(&mut stage);
    assert!(shown.contains("The change was not made again: 1 document"));
    assert!(shown.contains("As the change made it: 37, Integer. Now: 99, Integer"));
    for wrong in [
        "Nothing was undone",
        "Before the change",
        "Undo it",
        "Undoing",
    ] {
        assert!(!shown.contains(wrong), "{wrong}");
    }
    pictures(&rig, &mut stage, "redo-conflict", true);
    rig.adapt(&mut stage, window(1_280.0, 3_000.0));
    rig.click(&mut stage, "Button", "Make it again all the same");
    assert!(says(&mut stage, "Make the change of 1 document again?"));
    rig.click(&mut stage, "Button", "Make it again");
    assert_eq!(
        text(&rig, "users/ada", "age"),
        Some(json!({"integerValue": "37"}))
    );
    assert!(says(&mut stage, "The change was made again."));
}

#[test]
fn several_that_are_made_again_over_those_of_others_are_not_called_an_undo() {
    covers!(UI: "FS-302", "UX-162", "UX-114");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select_to(&rig, &mut stage, "berto", "dana");
    act(&rig, &mut stage, "chidi", "Delete 3 documents…");
    stage.enter("demo-project");
    rig.settle(&mut stage);
    rig.confirm(&mut stage);
    undo(&rig, &mut stage);
    for id in ["berto", "chidi"] {
        sets(&rig, &format!("users/{id}"), "by", "others");
    }
    let redo = last(&mut stage, "Button", "Redo");
    // It came where "Undo" was pressed.
    stage.advance(std::time::Duration::from_millis(600));
    stage.click(&redo);
    rig.settle(&mut stage);
    let shown = read_out(&mut stage);
    for right in [
        "The change was not made again: 2 documents",
        "users/berto: as the change made it, and now",
        "Make the change of berto again all the same",
        "Make it again for all that are shown",
        "FireCraft makes a change again whole",
        "Make it again all the same",
    ] {
        assert!(shown.contains(right), "{right}: {shown}");
    }
    for wrong in ["ndone", "Put back", "back all the same", "efore the change"] {
        assert!(!shown.contains(wrong), "{wrong}");
    }
    pictures(&rig, &mut stage, "redo-several", true);
    rig.adapt(&mut stage, window(1_280.0, 3_000.0));
    rig.click(&mut stage, "Button", "Make it again for all that are shown");
    // One of the two changes once more: the other is decided already.
    sets(&rig, "users/chidi", "by", "others again");
    rig.click(&mut stage, "Button", "Make it again all the same");
    if !says(&mut stage, "You decided about") {
        stage.enter("demo-project");
        rig.settle(&mut stage);
        rig.confirm(&mut stage);
    }
    let shown = read_out(&mut stage);
    assert!(
        says(&mut stage, "You decided about 1 other document already."),
        "{shown}"
    );
    pictures(&rig, &mut stage, "redo-decided", true);
    rig.adapt(&mut stage, window(1_280.0, 3_000.0));
    let commits = rig.network.commits();
    rig.click(&mut stage, "Button", "Make it again all the same");
    stage.enter("demo-project");
    rig.settle(&mut stage);
    rig.confirm(&mut stage);
    assert_eq!(rig.network.commits().saturating_sub(commits), 1);
    for id in ["berto", "chidi", "dana"] {
        assert!(held(&rig, &format!("users/{id}")).is_none(), "{id}");
    }
}

#[test]
fn a_change_that_cannot_be_undone_as_things_are_leads_to_an_earlier_one() {
    covers!(UI: "FS-302", "UX-162");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    crate::editing::select(&rig, &mut stage, "ada");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "address.city", "Value", "Porto");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    others_set(
        &rig,
        "users/ada",
        &json!({"address": {"integerValue": "7"}}),
    );
    undo_last(&rig, &mut stage);
    if has(&mut stage, "Button", "Undo the change") {
        rig.confirm(&mut stage);
    }
    assert!(says(
        &mut stage,
        "This change cannot be undone as things are"
    ));
    assert!(says(
        &mut stage,
        "leads here again until you change something else"
    ));
    pictures(&rig, &mut stage, "undo-fixed", true);
    rig.adapt(&mut stage, window(1_280.0, 3_000.0));
    rig.click(&mut stage, "Button", "Go to an earlier change…");
    let shown = read_out(&mut stage);
    assert!(shown.contains("saving a document"), "{shown}");
    assert!(shown.contains("deleting 1 document"));
    assert!(held(&rig, "users/berto").is_none(), "it is undone unasked");
    rig.click(&mut stage, "Button", "Undo the earlier change");
    assert!(held(&rig, "users/berto").is_some());
    assert_eq!(
        text(&rig, "users/ada", "address"),
        Some(json!({"integerValue": "7"}))
    );
}

/// `berto` was deleted, and then `chidi`, whose answer was lost.
pub fn one_lost(rig: &Rig) -> Stage<AppView> {
    let mut stage = beside(rig, "ada");
    act(rig, &mut stage, "berto", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    act(rig, &mut stage, "chidi", "Delete the document…");
    rig.network.loses_the_next_commit(true);
    rig.click(&mut stage, "Button", "Delete the document");
    wait(rig, &mut stage);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    stage
}

/// The first button `name` outside of the dialog: the one of a notice.
fn in_notice(stage: &mut Stage<AppView>, name: &str) -> Node {
    let tree = stage.tree();
    let dialog = tree.nodes.iter().rfind(|node| node.role == "Dialog");
    let mut nodes = tree.nodes.iter();
    let node = nodes.find(|node| {
        let inside = dialog.is_some_and(|dialog| tree.is_inside(node, dialog));
        node.role == "Button" && node.name == name && !inside
    });
    node.unwrap_or_else(|| panic!("no notice has {name}"))
        .clone()
}

#[test]
fn the_earlier_change_is_undone_only_while_it_is_the_one_that_is_named() {
    covers!(UI: "FS-302", "SEC-052", "UX-162");
    let rig = stocked();
    let mut stage = one_lost(&rig);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    let look = in_notice(&mut stage, "Look it up");
    rig.network.gate.hold();
    stage.click(&look);
    rig.settle(&mut stage);
    undo_last(&rig, &mut stage);
    let shown = read_out(&mut stage);
    // Both changes say where they went.
    let place = "Project demo-project, database (default)";
    assert_eq!(shown.matches(place).count(), 2, "{shown}");
    assert!(shown.matches("Production").count() >= 2, "{shown}");
    let earlier = last(&mut stage, "Button", "Undo the earlier change");
    rig.read(&mut stage);
    // The answer to what was asked before the question arrives while it is open.
    let commits = rig.network.commits();
    rig.network.gate.release();
    rig.settle(&mut stage);
    stage.click(&earlier);
    rig.settle(&mut stage);
    assert_eq!(rig.network.commits(), commits);
    for id in ["berto", "chidi"] {
        assert!(held(&rig, &format!("users/{id}")).is_none(), "{id}");
    }
    assert!(says(&mut stage, "The last change can be undone now"));
    assert!(says(&mut stage, "Something changed while this was open"));
    assert!(!has(&mut stage, "Button", "Undo the earlier change"));
    pictures(&rig, &mut stage, "undo-again", true);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    rig.click(&mut stage, "Button", "Undo the change");
    assert!(held(&rig, "users/chidi").is_some());
    assert!(held(&rig, "users/berto").is_none());
}

/// The newest entry of the log, as another part of the program reads it.
fn newest(rig: &Rig) -> EntryView {
    let listed = rig.call::<List>(ListParams::default()).unwrap();
    listed.entries.into_iter().next().unwrap()
}

/// Has the engine look up the newest change, which nothing in the window asked for.
fn found_out_elsewhere(rig: &Rig) {
    let entry = newest(rig);
    let params = LookUpParams {
        connection: entry.connection,
        database: entry.database.unwrap(),
        entry: entry.entry,
    };
    let found = rig.call::<LookUp>(params).unwrap();
    assert_eq!(found.made, Some(true));
}

#[test]
fn nothing_is_undone_while_the_log_cannot_say_that_the_change_is_as_it_is_named() {
    covers!(UI: "FS-302", "SEC-052");
    let rig = stocked();
    let mut stage = one_lost(&rig);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    undo_last(&rig, &mut stage);
    let commits = rig.network.commits();
    let broken = || Error::new(Category::Internal, error_code!("store.read_failed"));
    for _ in 0..2 {
        rig.read(&mut stage);
        let faults = rig.saved.kv.faults();
        faults.fail_next(FakeKvStore::SCAN, broken());
        let earlier = last(&mut stage, "Button", "Undo the earlier change");
        stage.click(&earlier);
        rig.settle(&mut stage);
        assert_eq!(rig.network.commits(), commits, "it was undone unasked");
        assert!(held(&rig, "users/berto").is_none());
        assert!(says(&mut stage, "Nothing was undone: the activity log"));
        assert!(says(&mut stage, "store.read_failed"));
    }
    // The question is still there, and the next press asks the log again.
    rig.click(&mut stage, "Button", "Undo the earlier change");
    assert!(held(&rig, "users/berto").is_some());
    assert!(held(&rig, "users/chidi").is_none());
}

#[test]
fn an_open_question_asks_anew_when_the_last_change_was_found_out_elsewhere() {
    covers!(UI: "FS-302", "SEC-052");
    for before_it_is_seen in [false, true] {
        let rig = stocked();
        let mut stage = one_lost(&rig);
        rig.adapt(&mut stage, window(1_280.0, 1_600.0));
        undo_last(&rig, &mut stage);
        let earlier = last(&mut stage, "Button", "Undo the earlier change");
        rig.read(&mut stage);
        let commits = rig.network.commits();
        found_out_elsewhere(&rig);
        if before_it_is_seen {
            // The press comes before the window has taken in anything.
            stage.click(&earlier);
            rig.settle(&mut stage);
        } else {
            rig.settle(&mut stage);
            assert!(!has(&mut stage, "Button", "Undo the earlier change"));
            stage.click(&earlier);
            rig.settle(&mut stage);
        }
        assert_eq!(rig.network.commits(), commits, "nothing is undone");
        assert!(says(&mut stage, "The last change can be undone now"));
        assert!(says(&mut stage, "Something changed while this was open"));
        rig.click(&mut stage, "Button", "Undo the change");
        assert!(held(&rig, "users/chidi").is_some());
        assert!(held(&rig, "users/berto").is_none());
    }
}

#[test]
fn a_change_that_was_found_out_elsewhere_is_undone_as_the_last_one() {
    covers!(UI: "FS-302");
    let rig = stocked();
    let mut stage = one_lost(&rig);
    found_out_elsewhere(&rig);
    rig.settle(&mut stage);
    undo_last(&rig, &mut stage);
    assert!(held(&rig, "users/chidi").is_some());
    assert!(held(&rig, "users/berto").is_none());
}

#[test]
fn an_open_question_offers_no_earlier_change_that_was_undone_elsewhere() {
    covers!(UI: "FS-302", "SEC-052");
    let rig = stocked();
    let mut stage = one_lost(&rig);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    undo_last(&rig, &mut stage);
    let earlier = last(&mut stage, "Button", "Undo the earlier change");
    rig.read(&mut stage);
    let listed = rig.call::<List>(ListParams::default()).unwrap().entries;
    let first = listed.into_iter().find(|it| it.targets == ["users/berto"]);
    let first = first.unwrap();
    let params = serde_json::from_value(json!({
        "connection": first.connection, "database": first.database, "entry": first.entry,
    }));
    rig.call_elsewhere::<Undo>(params.unwrap(), DEFAULT)
        .unwrap();
    assert!(held(&rig, "users/berto").is_some());
    let commits = rig.network.commits();
    stage.click(&earlier);
    rig.settle(&mut stage);
    assert_eq!(rig.network.commits(), commits);
    assert!(says(&mut stage, "it was undone already"));
    assert!(!has(&mut stage, "Button", "Undo the earlier change"));
}

#[test]
fn many_changes_that_cannot_be_undone_are_counted_and_not_all_listed() {
    covers!(UI: "FS-302");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for at in 0..23 {
            firestore.put(DEFAULT, &format!("many/m{at:02}"), json!({}));
        }
    });
    rig.set("undo.capture", false);
    let mut stage = rig.mount(window(1_280.0, 6_000.0));
    collection(&rig, &mut stage, "many");
    for at in 0..23 {
        act(
            &rig,
            &mut stage,
            &format!("m{at:02}"),
            "Delete the document…",
        );
        rig.confirm(&mut stage);
    }
    assert!(held(&rig, "many/m22").is_none());
    undo_last(&rig, &mut stage);
    let shown = read_out(&mut stage);
    assert!(
        shown.contains("many/m22") && shown.contains("many/m03"),
        "{shown}"
    );
    assert!(!shown.contains("many/m02"), "{shown}");
    assert!(shown.contains("and 3 more changes that cannot be undone"));
    assert!(shown.contains("There is no earlier change that can be undone from here."));
}

#[test]
fn an_earlier_change_that_cannot_be_undone_is_not_called_the_last_one() {
    covers!(UI: "FS-302");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "address.city", "Value", "Porto");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    others_set(
        &rig,
        "users/ada",
        &json!({"address": {"integerValue": "7"}}),
    );
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    let undo = in_notice(&mut stage, "Undo");
    stage.click(&undo);
    rig.settle(&mut stage);
    if has(&mut stage, "Button", "Undo the change") {
        rig.confirm(&mut stage);
    }
    let shown = read_out(&mut stage);
    assert!(
        shown.contains("This change cannot be undone as things are"),
        "{shown}"
    );
    assert!(!shown.contains("It stays the last change"), "{shown}");
    assert!(!has(&mut stage, "Button", "Go to an earlier change…"));
}

#[test]
fn a_change_without_an_answer_is_told_apart_and_looked_up_from_the_palette() {
    covers!(UI: "FS-302", "UX-162");
    let rig = stocked();
    let mut stage = one_lost(&rig);
    rig.press(&mut stage, "ctrl-k");
    stage.enter("undo last");
    rig.settle(&mut stage);
    assert!(says(
        &mut stage,
        "Undo last change: deleting 1 document in Shop, live, without an answer"
    ));
    rig.press(&mut stage, "enter");
    assert!(
        held(&rig, "users/berto").is_none(),
        "an earlier one was undone"
    );
    assert!(says(
        &mut stage,
        "It is not known what became of the last change"
    ));
    pictures(&rig, &mut stage, "undo-unanswered", true);
    rig.adapt(&mut stage, window(1_280.0, 3_000.0));
    let tree = stage.tree();
    let dialog = tree.nodes.iter().rfind(|node| node.role == "Dialog");
    let mut nodes = tree.nodes.iter();
    let look =
        nodes.rfind(|node| node.name == "Look it up" && tree.is_inside(node, dialog.unwrap()));
    stage.click(look.unwrap());
    rig.settle(&mut stage);
    assert!(says(&mut stage, "1 document was deleted."));
    undo_last(&rig, &mut stage);
    assert!(held(&rig, "users/chidi").is_some());
    assert!(held(&rig, "users/berto").is_none());
}

#[test]
fn yours_and_now_look_different_where_one_of_them_is_chosen() {
    covers!(UI: "UX-114", "SEC-052");
    let rig = stocked();
    let long = "x".repeat(700);
    sets(&rig, "users/ada", "note", &format!("a{long}0"));
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "note", "Value", &format!("b{long}1"));
    sets(&rig, "users/ada", "note", &format!("b{long}2"));
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    let shown = read_out(&mut stage);
    let of = |name: &str| {
        let start = format!("{name}: ");
        let mut lines = shown
            .lines()
            .filter(|line| line.contains("x, ") || line.contains("String"));
        let line = lines.find(|line| line.starts_with(&start) && line.contains("not shown"));
        line.unwrap_or_else(|| panic!("{name}: {shown}")).to_owned()
    };
    assert!(of("Yours").ends_with("x1, String"), "{}", of("Yours"));
    assert!(of("Now").ends_with("x2, String"), "{}", of("Now"));
    assert!(
        says(&mut stage, "Yours and Now first differ at character 702."),
        "{shown}"
    );
    pictures(&rig, &mut stage, "edit-three", true);
}

#[test]
fn a_second_place_that_differs_is_said_and_can_be_seen() {
    covers!(UI: "UX-114", "SEC-052");
    let rig = stocked();
    let long = "x".repeat(900);
    sets(&rig, "users/ada", "note", &format!("a{long}first"));
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "note", "Value", &format!("b{long}other"));
    rig.press(&mut stage, "ctrl-s");
    let compared = |stage: &mut Stage<AppView>| {
        let item = stage.tree().get("ListItem", "Changed: note").clone();
        item.description
    };
    let shown = compared(&mut stage);
    assert!(shown.contains("They differ in 1 further place that is not shown."));
    assert!(!shown.contains("first") || !shown.contains("other"));
    pictures(&rig, &mut stage, "diff-places", true);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    rig.click(&mut stage, "Button", "Show the next place that differs");
    let shown = compared(&mut stage);
    assert!(shown.contains("xfirst, String") && shown.contains("xother, String"));
    assert!(shown.contains("characters between these are not shown"));
    assert!(!shown.contains("further place"));
    assert!(!has(
        &mut stage,
        "Button",
        "Show the next place that differs"
    ));
}

/// Thirty documents that were deleted, written anew by others, and are to come back.
fn thirty(rig: &Rig) -> Stage<AppView> {
    rig.network.firestore(|firestore| {
        for at in 0..30 {
            let fields = json!({"n": {"integerValue": at.to_string()}});
            firestore.put(DEFAULT, &format!("many/m{at:02}"), fields);
        }
    });
    let mut stage = rig.mount(window(1_280.0, 6_000.0));
    collection(rig, &mut stage, "many");
    select_to(rig, &mut stage, "m00", "m29");
    act(rig, &mut stage, "m03", "Delete 30 documents…");
    stage.enter("demo-project");
    rig.settle(&mut stage);
    rig.confirm(&mut stage);
    assert!(held(rig, "many/m00").is_none());
    for at in 0..30 {
        sets(rig, &format!("many/m{at:02}"), "by", "others");
    }
    undo(rig, &mut stage);
    stage
}

#[test]
fn every_document_is_shown_and_decided_on_before_it_is_put_back() {
    covers!(UI: "FS-302", "UX-114", "SEC-052");
    let rig = stocked();
    let mut stage = thirty(&rig);
    let anyway = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        tree.get("Button", "Undo it all the same").clone()
    };
    let boxes = |stage: &mut Stage<AppView>| stage.tree().all("CheckBox").count();
    assert_eq!(boxes(&mut stage), 20);
    assert!(anyway(&mut stage).disabled);
    assert!(says(&mut stage, "30 documents are not decided"));
    assert!(says(&mut stage, "nothing is undone"));
    let commits = rig.network.commits();
    rig.click(&mut stage, "Button", "Put back all that are shown");
    assert!(says(&mut stage, "10 documents are not decided"));
    assert!(anyway(&mut stage).disabled, "ten were never shown");
    rig.click(
        &mut stage,
        "Button",
        "Show more of the 10 documents that are left",
    );
    assert_eq!(boxes(&mut stage), 30);
    rig.click(&mut stage, "Button", "Put back all that are shown");
    rig.click(&mut stage, "CheckBox", "Put m07 back all the same");
    assert!(anyway(&mut stage).disabled);
    assert!(says(&mut stage, "1 document is not decided"));
    assert_eq!(rig.network.commits(), commits);
    rig.click(&mut stage, "CheckBox", "Put m07 back all the same");
    rig.click(&mut stage, "Button", "Undo it all the same");
    if rig.network.commits() == commits {
        stage.enter("demo-project");
        rig.settle(&mut stage);
        decide(&rig, &mut stage);
    }
    for at in [0, 7, 29] {
        let path = format!("many/m{at:02}");
        let n = json!({"integerValue": at.to_string()});
        assert_eq!(held(&rig, &path), Some(json!({"n": n})));
    }
}

fn may_close(rig: &Rig, stage: &mut Stage<AppView>) -> bool {
    let may = stage.change(|view, window, cx| view.may_close(window, cx));
    rig.settle(stage);
    may
}

#[test]
fn the_question_before_the_window_closes_is_in_front_of_every_dialog() {
    covers!(UI: "UX-365", "UX-121");
    let closing = "Close FireCraft with changes that are not saved?";
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    rig.click(&mut stage, "Button", "Create a document");
    choose(&rig, &mut stage, "Add a field of this type", "String");
    stage.enter("title");
    rig.settle(&mut stage);
    assert!(!may_close(&rig, &mut stage));
    assert!(has(&mut stage, "Dialog", closing), "it is hidden");
    assert!(says(&mut stage, "A new document"));
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", closing));
    // What was typed is there, and the focus where it was.
    assert!(has(&mut stage, "TextInput", "Name of title"));
    stage.enter("s");
    rig.settle(&mut stage);
    assert!(has(&mut stage, "TextInput", "Name of titles"));
    // Once it was created there is nothing to ask about.
    rig.confirm(&mut stage);
    assert!(!has(&mut stage, "Dialog", closing));
    assert!(may_close(&rig, &mut stage));

    // The same over a dialog that has nothing to do with documents.
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    act(&rig, &mut stage, "berto", "Delete the document…");
    assert!(!may_close(&rig, &mut stage));
    assert!(has(&mut stage, "Dialog", closing));
    rig.press(&mut stage, "escape");
    assert!(has(&mut stage, "AlertDialog", "Delete berto?"));
    rig.press(&mut stage, "escape");
    assert!(is_unsaved(&mut stage, "users"));
}

/// An ID that writes lines of its own into a question, when it is drawn as it is.
const LINES: &str = "aa\nThis document is empty.\nYou can undo it";

#[test]
fn an_id_writes_no_lines_of_its_own_into_a_question() {
    covers!(UI: "SEC-128", "SEC-052");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, &format!("odd/{LINES}"), json!({}));
        firestore.put(DEFAULT, &format!("odd/{}", "b".repeat(1_200)), json!({}));
    });
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    collection(&rig, &mut stage, "odd");
    act(&rig, &mut stage, "aa", "Delete the document…");
    let marked = LINES.replace('\n', "□");
    assert!(has(&mut stage, "AlertDialog", &format!("Delete {marked}?")));
    assert!(has(&mut stage, "Label", &format!("odd/{marked}")));
    let tree = stage.tree();
    let height = |name: &str| {
        let [_, top, _, bottom] = tree.get("Label", name).bounds.unwrap();
        bottom - top
    };
    let lines = height(&format!("odd/{marked}")) / height("Production");
    assert!(lines < 2.0, "it is drawn on several lines");
    pictures(&rig, &mut stage, "delete-odd-id", true);
    rig.press(&mut stage, "escape");
    // A long one is short in the title and whole below it.
    act(&rig, &mut stage, "bbb", "Delete the document…");
    let tree = stage.tree();
    let dialog = tree.nodes.iter().find(|node| node.role == "AlertDialog");
    assert!(dialog.unwrap().name.chars().count() < 80);
    assert!(says(&mut stage, &format!("odd/{}", "b".repeat(1_200))));
}

#[test]
fn a_large_read_is_asked_about_before_the_change() {
    covers!(UI: "SEC-052", "FS-161");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    select_to(&rig, &mut stage, "berto", "dana");
    act(&rig, &mut stage, "chidi", "Delete 3 documents…");
    stage.enter("demo-project");
    rig.settle(&mut stage);
    rig.confirm(&mut stage);
    assert!(held(&rig, "users/berto").is_none());
    rig.set("safety.large_read_items", 2);
    rig.settle(&mut stage);
    rig.network.forget_sent();
    undo(&rig, &mut stage);
    assert!(has(&mut stage, "Dialog", "Make 3 reads first?"));
    assert!(says(&mut stage, "3 reads, which are billed"));
    assert!(!says(&mut stage, "You can undo it afterwards."));
    assert!(rig.network.sent().is_empty());
    pictures(&rig, &mut stage, "undo-large-read", true);
    rig.click(&mut stage, "Button", "Go on");
    // They are read, and nothing more is to be asked: what is put back overwrites nothing.
    assert!(held(&rig, "users/berto").is_some());
}

#[test]
fn pictures_of_deciding() {
    covers!(UI: "UX-046");
    let rig = stocked();
    rig.set("undo.capture", false);
    let mut stage = removing(&rig);
    pictures(&rig, &mut stage, "edit-lasts", true);

    let rig = stocked();
    let mut stage = thirty(&rig);
    pictures(&rig, &mut stage, "undo-many", true);

    let rig = stocked();
    let long = "x".repeat(700);
    sets(&rig, "users/ada", "note", &format!("{long}a"));
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    others_set(
        &rig,
        "users/ada",
        &json!({"note": {"stringValue": format!("{long}\u{200b}")}, "age": {"stringValue": "36"}}),
    );
    menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Delete the document…");
    rig.confirm(&mut stage);
    pictures(&rig, &mut stage, "diff-alike", true);
}
