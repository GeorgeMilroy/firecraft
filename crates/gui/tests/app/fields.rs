//! Adding, renaming and removing a field in several documents.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Node, Setup, Stage};
use serde_json::{Value, json};

use crate::changing::{select_to, undo};
use crate::editing::{beside, has, held, others_set, wait};
use crate::firestore::{collection, menu_of, says, stocked};
use crate::pictures::{first, pictures};
use crate::querying::{building, choose, run, types};
use crate::rig::{PROJECT, Rig, window};
use crate::shell::{is_sound, is_walked, windows};

const LOADED: &str = "In the 7 loaded documents";
const PEOPLE: [&str; 6] = ["ada", "berto", "chidi", "dana", "emil", "fumiko"];

/// Chooses `offer` for the loaded documents from the header of `column`.
pub fn from_header(rig: &Rig, stage: &mut Stage<AppView>, column: &str, offer: &str) {
    menu_of(rig, stage, "ColumnHeader", column);
    rig.click(stage, "MenuItem", LOADED);
    rig.click(stage, "MenuItem", offer);
}

/// Types `text` in place of what the field named `name` holds.
fn fill(rig: &Rig, stage: &mut Stage<AppView>, name: &str, text: &str) {
    let field = stage.tree().get("TextInput", name).clone();
    stage.click(&field);
    stage.press("ctrl-a");
    types(rig, stage, text);
}

pub fn is_disabled(stage: &mut Stage<AppView>, name: &str) -> bool {
    stage.tree().get("Button", name).disabled
}

fn field(rig: &Rig, id: &str, name: &str) -> Option<Value> {
    let fields = held(rig, &format!("users/{id}")).unwrap();
    fields.get(name).cloned()
}

#[test]
fn a_field_is_renamed_from_its_header_after_all_that_changes_was_shown() {
    covers!(UI: "FS-218", "UX-114", "UX-162", "SEC-052", "FS-161");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let sent = rig.network.sent().len();
    from_header(&rig, &mut stage, "age", "Rename this field…");
    assert_eq!(stage.tree().get("TextInput", "Field").value, "age");
    let tree = stage.tree();
    let focused = tree.focused().map(|node| node.name.as_str());
    assert_eq!(focused, Some("New name"));
    assert!(is_disabled(&mut stage, "Rename the field"));
    stage.enter("years");
    rig.settle(&mut stage);
    for part in [
        "Shop, live",
        "Production",
        "Project demo-project, database (default)",
        "7 documents are changed",
    ] {
        assert!(has(&mut stage, "Label", part), "{part}");
    }
    assert!(says(&mut stage, "You can undo it afterwards."));
    assert!(says(&mut stage, "users/ada"));
    // Enter in a field sends nothing.
    rig.press(&mut stage, "enter");
    assert_eq!(
        rig.network.sent().len(),
        sent,
        "it is shown without a request"
    );
    rig.click(&mut stage, "Button", "Rename it in 7 documents");
    // On a production connection the project is typed as well.
    assert!(has(
        &mut stage,
        "AlertDialog",
        "Rename a field in 7 documents?"
    ));
    assert!(says(&mut stage, "The field age becomes years."));
    assert!(is_disabled(&mut stage, "Rename it in 7 documents"));
    assert_eq!(rig.network.commits(), 0);
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Rename it in 7 documents");
    assert_eq!(rig.network.commits(), 1);
    for id in PEOPLE {
        assert!(field(&rig, id, "age").is_none(), "{id}");
        assert!(field(&rig, id, "years").is_some(), "{id}");
    }
    assert!(says(&mut stage, "7 documents were changed."));
    undo(&rig, &mut stage);
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.confirm(&mut stage);
    assert_eq!(
        field(&rig, "ada", "age"),
        Some(json!({"integerValue": "36"}))
    );
}

#[test]
fn a_field_is_added_to_the_selected_documents_alone() {
    covers!(UI: "FS-218", "UX-114");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    select_to(&rig, &mut stage, "berto", "dana");
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    rig.click(&mut stage, "MenuItem", "In the 3 selected documents");
    rig.click(&mut stage, "MenuItem", "Add a field…");
    assert!(says(&mut stage, "In the 3 selected documents."));
    stage.enter("address.zip");
    rig.settle(&mut stage);
    choose(&rig, &mut stage, "Type", "Integer");
    assert!(is_disabled(&mut stage, "Add the field"));
    fill(&rig, &mut stage, "Value", "1100");
    assert!(says(&mut stage, "3 documents are changed"));
    assert!(says(&mut stage, "1100, Integer"));
    // Three are fewer than a production connection asks about once more.
    rig.click(&mut stage, "Button", "Add it to 3 documents");
    assert!(!has(&mut stage, "Dialog", "Add a field"));
    assert_eq!(rig.network.commits(), 1);
    for id in PEOPLE {
        let address = field(&rig, id, "address").unwrap();
        let zip = address.pointer("/mapValue/fields/zip").cloned();
        let named = ["berto", "chidi", "dana"].contains(&id);
        assert_eq!(zip, named.then(|| json!({"integerValue": "1100"})), "{id}");
        // What is beside it stays.
        assert!(address.pointer("/mapValue/fields/geo").is_some(), "{id}");
    }
}

#[test]
fn documents_that_are_left_as_they_are_are_named_with_the_reason() {
    covers!(UI: "FS-218");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    from_header(&rig, &mut stage, "active", "Remove this field…");
    assert!(says(&mut stage, "6 documents are changed"));
    assert!(says(&mut stage, "1 is left as it is"));
    assert!(says(&mut stage, "1 does not have the field"));
    assert!(has(&mut stage, "Label", "users/ghost"));
    // A field in which others hold something else than a map.
    fill(&rig, &mut stage, "Field", "note");
    assert!(says(&mut stage, "1 document is changed"));
    assert!(says(&mut stage, "6 do not have the field"));
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", "Remove a field"));
    from_header(
        &rig,
        &mut stage,
        "age",
        "Add this field where it is missing…",
    );
    assert!(says(&mut stage, "7 have the field already"));
    assert!(is_disabled(&mut stage, "Add the field"));
    rig.click(
        &mut stage,
        "CheckBox",
        "Replace the value where the field is there already",
    );
    assert!(says(&mut stage, "7 documents are changed"));
    fill(&rig, &mut stage, "Field", "age.months");
    assert!(says(
        &mut stage,
        "hold a value above the field that is no map"
    ));
    assert!(is_disabled(&mut stage, "Add the field"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_document_changed_by_others_keeps_all_of_them_from_being_changed() {
    covers!(UI: "FS-218");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    from_header(&rig, &mut stage, "active", "Remove this field…");
    others_set(&rig, "users/dana", &json!({"age": {"integerValue": "99"}}));
    rig.click(&mut stage, "Button", "Remove it from 6 documents");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Remove it from 6 documents");
    assert!(has(&mut stage, "Dialog", "Nothing was changed"));
    assert!(says(
        &mut stage,
        "1 of the documents changed after it was read"
    ));
    assert!(says(&mut stage, "users/dana"));
    for id in PEOPLE {
        assert!(field(&rig, id, "active").is_some(), "{id}");
    }
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", "Nothing was changed"));
}

#[test]
fn a_change_of_many_without_an_answer_is_not_said_to_be_not_made() {
    covers!(UI: "FS-218");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    from_header(&rig, &mut stage, "active", "Remove this field…");
    let mut theirs = held(&rig, "users/dana").unwrap();
    theirs["active"] = json!({"stringValue": "Eve"});
    rig.network.loses_the_next_commit_to("users/dana", theirs);
    rig.click(&mut stage, "Button", "Remove it from 6 documents");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Remove it from 6 documents");
    wait(&rig, &mut stage);
    let title = "It is not known whether anything was changed";
    assert!(has(&mut stage, "Dialog", title));
    assert!(says(
        &mut stage,
        "1 of the documents is not as the change would have left it"
    ));
    assert!(!says(&mut stage, "Nothing was changed"));
}

#[test]
fn documents_known_in_part_are_read_whole_when_the_user_agrees() {
    covers!(UI: "FS-218");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add field");
    types(&rig, &mut stage, "name");
    run(&rig, &mut stage);
    let sent = rig.network.sent().len();
    from_header(&rig, &mut stage, "name", "Remove this field…");
    assert!(says(
        &mut stage,
        "Only some fields of 7 documents were loaded"
    ));
    assert!(says(&mut stage, "That is billed."));
    assert!(is_disabled(&mut stage, "Remove the field"));
    assert_eq!(rig.network.sent().len(), sent);
    fill(&rig, &mut stage, "Field", "score");
    rig.click(&mut stage, "Button", "Make 7 reads");
    assert_eq!(rig.network.sent().len(), sent.saturating_add(7));
    assert!(says(&mut stage, "6 documents are changed"));
    assert!(says(&mut stage, "1 does not have the field"));
}

#[test]
fn a_field_is_removed_from_the_palette_and_looked_up_when_the_answer_is_lost() {
    covers!(UI: "FS-218", "UX-121");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    rig.press(&mut stage, "ctrl-k");
    stage.enter("loaded remove a field");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    stage.enter("score");
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Remove it from 6 documents");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.network.loses_the_next_commit(true);
    rig.press(&mut stage, "enter");
    wait(&rig, &mut stage);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    assert!(says(
        &mut stage,
        "It is not known whether anything was changed: no answer came."
    ));
    let commits = rig.network.commits();
    rig.click(&mut stage, "Button", "Look it up");
    assert_eq!(rig.network.commits(), commits);
    assert!(says(&mut stage, "6 documents were changed."));
    assert!(field(&rig, "ada", "score").is_none());
}

#[test]
fn a_refusal_leaves_what_was_typed() {
    covers!(UI: "FS-218");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    select_to(&rig, &mut stage, "berto", "dana");
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    rig.click(&mut stage, "MenuItem", "In the 3 selected documents");
    rig.click(&mut stage, "MenuItem", "Add a field…");
    stage.enter("nick");
    rig.settle(&mut stage);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    rig.click(&mut stage, "Button", "Add it to 3 documents");
    assert!(says(&mut stage, "Nothing was changed."));
    assert!(says(&mut stage, "datastore.entities.update"));
    assert_eq!(stage.tree().get("TextInput", "Field").value, "nick");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    rig.click(&mut stage, "Button", "Add it to 3 documents");
    assert_eq!(
        field(&rig, "dana", "nick"),
        Some(json!({"stringValue": ""}))
    );
}

/// Shows each state of the dialog in windows of every width, to `check` each.
fn each_state(setups: &[Setup], check: impl Fn(&str, Setup, &mut Stage<AppView>)) {
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let every = |name: &str, stage: &mut Stage<AppView>| {
        for setup in setups {
            rig.adapt(stage, *setup);
            rig.settle(stage);
            check(name, *setup, stage);
        }
        rig.adapt(stage, first());
        rig.settle(stage);
    };
    from_header(
        &rig,
        &mut stage,
        "active",
        "Add this field where it is missing…",
    );
    every("a field to add", &mut stage);
    fill(&rig, &mut stage, "Field", "age..x");
    every("a path that is none", &mut stage);
    rig.press(&mut stage, "escape");
    from_header(&rig, &mut stage, "active", "Rename this field…");
    stage.enter("points");
    rig.settle(&mut stage);
    every("a field to rename", &mut stage);
}

#[test]
fn every_state_of_a_field_speaks_and_its_targets_are_large_enough() {
    covers!(UI: "UX-044");
    each_state(&windows(&[Pointer::Fine, Pointer::Coarse]), is_sound);
}

#[test]
fn the_keyboard_walks_every_state_of_a_field() {
    covers!(UI: "UX-121");
    each_state(&windows(&[Pointer::Fine]), |state, setup, stage| {
        is_walked(state, setup.width, stage);
    });
}

#[test]
fn the_first_comparison_holds_the_choice_for_all_documents() {
    covers!(UI: "UX-114");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    from_header(
        &rig,
        &mut stage,
        "age",
        "Add this field where it is missing…",
    );
    choose(&rig, &mut stage, "Type", "Double");
    fill(&rig, &mut stage, "Value", "36");
    rig.click(
        &mut stage,
        "CheckBox",
        "Replace the value where the field is there already",
    );
    let tree = stage.tree();
    let choices = tree.all("RadioButton");
    let choices = choices.filter(|it| it.name == "Side by side").count();
    assert_eq!(choices, 1);
    let heights = |stage: &mut Stage<AppView>| -> Vec<f32> {
        let tree = stage.tree();
        let changed = tree.all("ListItem").filter(|it| it.name == "Changed: age");
        changed.map(Node::height).collect()
    };
    let below = heights(&mut stage);
    assert!(below.len() > 1, "several documents are compared");
    rig.click(&mut stage, "RadioButton", "Side by side");
    // The two values share a row in every one of them.
    let beside = heights(&mut stage);
    assert_eq!(beside.len(), below.len());
    let lower = beside.iter().zip(&below).all(|(now, was)| *now < was - 5.0);
    assert!(lower, "{below:?} {beside:?}");
}

#[test]
fn pictures_of_changing_a_field() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "ColumnHeader", "active");
    rig.click(&mut stage, "MenuItem", LOADED);
    pictures(&rig, &mut stage, "field-menu", true);
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "escape");
    from_header(&rig, &mut stage, "active", "Rename this field…");
    stage.enter("points");
    rig.settle(&mut stage);
    pictures(&rig, &mut stage, "field-rename", false);
    rig.click(&mut stage, "Button", "Rename it in 6 documents");
    pictures(&rig, &mut stage, "field-question", true);
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "escape");
    from_header(
        &rig,
        &mut stage,
        "age",
        "Add this field where it is missing…",
    );
    choose(&rig, &mut stage, "Type", "Double");
    fill(&rig, &mut stage, "Value", "36");
    rig.click(
        &mut stage,
        "CheckBox",
        "Replace the value where the field is there already",
    );
    pictures(&rig, &mut stage, "field-add", false);
    fill(&rig, &mut stage, "Field", "age.months");
    pictures(&rig, &mut stage, "field-blocked", true);
}

#[test]
fn pictures_of_documents_known_in_part() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add field");
    types(&rig, &mut stage, "name");
    run(&rig, &mut stage);
    from_header(&rig, &mut stage, "name", "Remove this field…");
    pictures(&rig, &mut stage, "field-partial", true);
}

fn columns(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let headers = tree.all("ColumnHeader");
    headers.map(|header| header.name.clone()).collect()
}

#[test]
fn the_columns_are_the_fields_of_the_documents_after_a_change() {
    covers!(UI: "FS-022", "FS-218");
    let rig = stocked();
    let mut stage = rig.mount(crate::rig::window(2_600.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    // A document that comes in between the others brings a field of its own.
    rig.click(&mut stage, "Button", "Create a document");
    choose(&rig, &mut stage, "Add a field of this type", "String");
    stage.enter("zeta");
    rig.settle(&mut stage);
    let id = stage.tree().get("TextInput", "Document ID").clone();
    stage.click(&id);
    stage.press("secondary-a");
    stage.enter("bea");
    rig.settle(&mut stage);
    rig.confirm(&mut stage);
    assert!(held(&rig, "users/bea").is_some());
    menu_of(&rig, &mut stage, "ColumnHeader", "age");
    rig.click(&mut stage, "MenuItem", "In the 8 loaded documents");
    rig.click(&mut stage, "MenuItem", "Rename this field…");
    stage.enter("years");
    rig.settle(&mut stage);
    // The new one has no such field.
    rig.click(&mut stage, "Button", "Rename it in 7 documents");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Rename it in 7 documents");
    assert_eq!(rig.network.commits(), 2);
    let shown = columns(&mut stage);
    let named = |name: &str| shown.iter().any(|header| header.starts_with(name));
    assert!(named("years") && named("zeta"), "{shown:?}");
    assert!(!named("age"), "{shown:?}");
    // They are those of a collection that is read now.
    rig.click(&mut stage, "Button", "Refresh");
    assert_eq!(columns(&mut stage), shown);
}
