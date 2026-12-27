//! Creating, duplicating and deleting Firestore documents, and undoing a change.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::editing::{beside, has, held, others_set, select, types, wait};
use crate::firestore::{DEFAULT, collection, menu_of, says, stocked};
use crate::pictures::{first, pictures};
use crate::querying::{choose, last};
use crate::rig::{PROJECT, Rig, window};
use crate::shell::{is_sound, is_walked, windows};

/// Selects the rows from `first` to `last` of the table.
pub fn select_to(rig: &Rig, stage: &mut Stage<AppView>, first: &str, last: &str) {
    select(rig, stage, first);
    let row = stage.tree().starting("GridCell", last);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::none()
    };
    stage.click_with(row.middle(), MouseButton::Left, shift);
    rig.settle(stage);
}

pub fn act(rig: &Rig, stage: &mut Stage<AppView>, on: &str, offer: &str) {
    menu_of(rig, stage, "GridCell", on);
    rig.click(stage, "MenuItem", offer);
}

/// Presses the undo of the notice that came last.
pub fn undo(rig: &Rig, stage: &mut Stage<AppView>) {
    let undo = last(stage, "Button", "Undo");
    stage.click(&undo);
    rig.settle(stage);
}

/// Fields as the service writes them, which it spells in one way.
fn exact(fields: Option<Value>) -> Option<Value> {
    let mut fields = fields?;
    if let Some(time) = fields.pointer_mut("/joined/timestampValue") {
        let whole = time.as_str().unwrap().replace(":00Z", ":00.000000Z");
        *time = Value::from(whole);
    }
    // The same double without its point.
    if let Some(score) = fields.pointer_mut("/score/doubleValue") {
        assert_eq!(*score, json!(9.0));
        *score = json!(9);
    }
    Some(fields)
}

fn button(stage: &mut Stage<AppView>, name: &str) -> firecraft_testkit::gui::Node {
    stage.tree().get("Button", name).clone()
}

#[test]
fn a_document_is_created_beside_the_others_and_replaces_none() {
    covers!(UI: "FS-161", "UX-162", "FS-081");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    rig.click(&mut stage, "Button", "Create a document");
    let id = stage.tree().get("TextInput", "Document ID").clone();
    assert_eq!(id.value.len(), 20);
    for part in ["Shop, live", "Production", "In the collection users"] {
        assert!(has(&mut stage, "Label", part), "{part}");
    }
    let types_id = |rig: &Rig, stage: &mut Stage<AppView>, id: &str| {
        let field = stage.tree().get("TextInput", "Document ID").clone();
        stage.click(&field);
        stage.press("ctrl-a");
        stage.enter(id);
        rig.settle(stage);
    };
    choose(&rig, &mut stage, "Add a field of this type", "String");
    stage.enter("name");
    rig.settle(&mut stage);
    types(&rig, &mut stage, "name", "Value", "Gita");
    types_id(&rig, &mut stage, "a/b");
    rig.confirm(&mut stage);
    assert_eq!(rig.network.commits(), 0, "an ID with a slash is sent");
    // There is one already: nothing of it is replaced, and what was typed stays.
    let ada = held(&rig, "users/ada");
    types_id(&rig, &mut stage, "ada");
    rig.confirm(&mut stage);
    assert_eq!(held(&rig, "users/ada"), ada);
    assert!(has(
        &mut stage,
        "Button",
        "Open the document that has this ID"
    ));
    types_id(&rig, &mut stage, "gita");
    rig.confirm(&mut stage);
    assert_eq!(
        held(&rig, "users/gita"),
        Some(json!({"name": {"stringValue": "Gita"}}))
    );
    assert!(has(&mut stage, "GridCell", "gita"));
    assert!(!has(&mut stage, "Dialog", "Create a document in users"));
    let tree = stage.tree();
    let focused = tree.focused().map(|node| node.name.as_str());
    assert_eq!(focused, Some("Create a document"));
}

#[test]
fn a_new_document_that_was_typed_is_not_dropped_by_escape() {
    covers!(UI: "UX-365");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    rig.click(&mut stage, "Button", "Create a document");
    choose(&rig, &mut stage, "Add a field of this type", "String");
    stage.enter("name");
    rig.settle(&mut stage);
    rig.press(&mut stage, "escape");
    assert!(says(&mut stage, "Drop what you typed?"));
    rig.click(&mut stage, "Button", "Go on");
    let tree = stage.tree();
    let focused = tree.focused().map(|node| node.name.as_str());
    assert_eq!(focused, Some("Document ID"));
    assert!(has(&mut stage, "TextInput", "Name of name"));
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Drop it");
    assert!(!has(&mut stage, "Dialog", "Create a document in users"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_document_is_duplicated_as_it_is_now() {
    covers!(UI: "FS-090");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    others_set(&rig, "users/ada", &json!({"age": {"integerValue": "99"}}));
    act(&rig, &mut stage, "ada", "Duplicate the document…");
    assert!(says(&mut stage, "Collections below it are not copied"));
    let id = last(&mut stage, "TextInput", "Document ID").value;
    rig.confirm(&mut stage);
    assert_eq!(
        held(&rig, &format!("users/{id}")),
        exact(held(&rig, "users/ada"))
    );
    assert!(says(&mut stage, "8 documents, all loaded"));
    assert!(held(&rig, &format!("users/{id}/orders/o-1")).is_none());
}

#[test]
fn a_document_is_deleted_only_after_its_confirmation_and_comes_back_whole() {
    covers!(UI: "FS-091", "FS-161", "SEC-052", "FS-302");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let ada = held(&rig, "users/ada");
    act(&rig, &mut stage, "ada", "Delete the document…");
    for part in [
        "Shop, live",
        "Production",
        "Project demo-project, database (default)",
        "users/ada",
    ] {
        assert!(has(&mut stage, "Label", part), "{part}");
    }
    // What an undo does not bring back is said before.
    assert!(says(
        &mut stage,
        "You can undo it afterwards. That puts the fields back, but not"
    ));
    assert!(says(
        &mut stage,
        "It has collections below it. They are not deleted"
    ));
    // What has the focus deletes nothing.
    rig.press(&mut stage, "enter");
    assert!(!has(&mut stage, "AlertDialog", "Delete ada?"));
    assert_eq!(rig.network.commits(), 0);
    let tree = stage.tree();
    let focused = tree.focused().map(|node| node.name.as_str());
    assert_eq!(focused, Some("ada"));
    act(&rig, &mut stage, "ada", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    assert!(held(&rig, "users/ada").is_none());
    assert!(!has(&mut stage, "GridCell", "ada"));
    assert!(held(&rig, "users/ada/orders/o-1").is_some());
    undo(&rig, &mut stage);
    assert_eq!(held(&rig, "users/ada"), exact(ada));
    assert!(has(&mut stage, "GridCell", "ada"));
}

#[test]
fn a_version_that_was_not_shown_is_not_deleted() {
    covers!(UI: "FS-091", "SEC-057");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    others_set(&rig, "users/ada", &json!({"age": {"integerValue": "99"}}));
    act(&rig, &mut stage, "ada", "Delete the document…");
    rig.confirm(&mut stage);
    assert!(held(&rig, "users/ada").is_some());
    assert!(says(&mut stage, "Nothing was deleted"));
    assert!(says(&mut stage, "Now: 99, Integer"));
    rig.click(&mut stage, "Button", "Leave it as it is");
    assert!(held(&rig, "users/ada").is_some());
    assert!(has(&mut stage, "GridCell", "99"));
}

#[test]
fn several_documents_of_production_are_deleted_by_typing_the_project() {
    covers!(UI: "FS-216", "SEC-052", "FS-161", "FS-302");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    select_to(&rig, &mut stage, "berto", "dana");
    act(&rig, &mut stage, "chidi", "Delete 3 documents…");
    for part in ["users/berto", "users/chidi", "users/dana", "Production"] {
        assert!(has(&mut stage, "Label", part), "{part}");
    }
    assert!(button(&mut stage, "Delete 3 documents").disabled);
    stage.enter("demo-projec");
    rig.settle(&mut stage);
    assert!(button(&mut stage, "Delete 3 documents").disabled);
    rig.press(&mut stage, "enter");
    assert_eq!(rig.network.commits(), 0);
    let field = stage.tree().starting("TextInput", "Type the project ID");
    stage.click(&field);
    stage.press("ctrl-a");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 3 documents");
    assert_eq!(rig.network.commits(), 1);
    for (id, left) in [
        ("ada", true),
        ("berto", false),
        ("chidi", false),
        ("dana", false),
    ] {
        assert_eq!(held(&rig, &format!("users/{id}")).is_some(), left, "{id}");
        assert_eq!(has(&mut stage, "GridCell", id), left, "{id}");
    }
    undo(&rig, &mut stage);
}

/// An Enter that is held was pressed for something else, maybe in another window. Its repeats
/// answer nothing, though the project ID is typed; the next press does, at once.
#[test]
fn an_enter_that_is_held_deletes_nothing() {
    covers!(UI: "SEC-052", "FS-216", "UX-121");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    select_to(&rig, &mut stage, "berto", "dana");
    act(&rig, &mut stage, "chidi", "Delete 3 documents…");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    for _ in 0..3 {
        stage.repeat("enter");
        rig.settle(&mut stage);
    }
    stage.let_go("enter");
    rig.settle(&mut stage);
    assert_eq!(rig.network.commits(), 0);
    assert!(held(&rig, "users/berto").is_some());
    assert!(!button(&mut stage, "Delete 3 documents").disabled);
    stage.hold("enter");
    rig.settle(&mut stage);
    assert_eq!(rig.network.commits(), 1);
    assert!(held(&rig, "users/berto").is_none());
}

#[test]
fn the_selected_documents_are_deleted_together_or_not_at_all() {
    covers!(UI: "FS-216");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    select_to(&rig, &mut stage, "berto", "dana");
    others_set(&rig, "users/chidi", &json!({"age": {"integerValue": "99"}}));
    act(&rig, &mut stage, "chidi", "Delete 3 documents…");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 3 documents");
    for id in ["berto", "chidi", "dana"] {
        assert!(held(&rig, &format!("users/{id}")).is_some(), "{id}");
    }
    assert!(says(
        &mut stage,
        "1 of the documents changed after it was read"
    ));
    assert!(says(&mut stage, "users/chidi"));
}

#[test]
fn the_last_change_is_undone_from_the_palette() {
    covers!(UI: "FS-302");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let ada = held(&rig, "users/ada");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "age", "Value", "37");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    assert_ne!(held(&rig, "users/ada"), ada);
    rig.press(&mut stage, "ctrl-k");
    stage.enter("undo last");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    rig.confirm(&mut stage);
    assert_eq!(held(&rig, "users/ada"), ada);
    assert!(has(&mut stage, "GridCell", "36"));
}

#[test]
fn a_notice_with_an_undo_does_not_lie_over_a_question_in_a_narrow_window() {
    covers!(UI: "FS-302");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    act(&rig, &mut stage, "ada", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    rig.adapt(&mut stage, window(360.0, 760.0));
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Button", "Undo"));
    menu_of(&rig, &mut stage, "ListItem", "berto");
    rig.click(&mut stage, "MenuItem", "Delete the document…");
    assert!(has(&mut stage, "AlertDialog", "Delete berto?"));
    assert!(!has(&mut stage, "Button", "Undo"));
    rig.press(&mut stage, "escape");
    assert!(has(&mut stage, "Button", "Undo"));
}

#[test]
fn a_change_that_others_wrote_over_is_undone_only_after_both_versions_were_shown() {
    covers!(UI: "FS-302", "UX-114");
    for again in [false, true] {
        let rig = stocked();
        let mut stage = beside(&rig, "ada");
        rig.click(&mut stage, "Button", "Edit");
        types(&rig, &mut stage, "age", "Value", "37");
        rig.press(&mut stage, "ctrl-s");
        rig.click(&mut stage, "Button", "Save");
        others_set(&rig, "users/ada", &json!({"age": {"integerValue": "99"}}));
        undo(&rig, &mut stage);
        let age = |rig: &Rig| held(rig, "users/ada").unwrap()["age"].clone();
        assert_eq!(age(&rig), json!({"integerValue": "99"}));
        assert!(has(&mut stage, "Dialog", "It changed again since"));
        assert!(says(&mut stage, "99, Integer"));
        if again {
            rig.click(&mut stage, "Button", "Undo it all the same");
            assert_eq!(age(&rig), json!({"integerValue": "99"}), "it asks first");
            rig.confirm(&mut stage);
            assert_eq!(age(&rig), json!({"integerValue": "36"}));
        } else {
            rig.press(&mut stage, "escape");
            assert_eq!(age(&rig), json!({"integerValue": "99"}));
        }
    }
}

#[test]
fn a_new_document_whose_answer_was_lost_is_looked_up() {
    covers!(UI: "FS-161", "UX-365");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    rig.click(&mut stage, "Button", "Create a document");
    let id = last(&mut stage, "TextInput", "Document ID").value;
    rig.network.loses_the_next_commit(true);
    rig.confirm(&mut stage);
    wait(&rig, &mut stage);
    let commits = rig.network.commits();
    assert!(button(&mut stage, "Create").disabled);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    rig.click(&mut stage, "Button", "Read it to find out");
    assert_eq!(rig.network.commits(), commits);
    assert!(held(&rig, &format!("users/{id}")).is_some());
    assert!(!has(&mut stage, "Dialog", "Create a document in users"));
}

#[test]
fn pictures_of_a_new_document() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Create a document");
    choose(&rig, &mut stage, "Add a field of this type", "String");
    stage.enter("name");
    rig.settle(&mut stage);
    types(&rig, &mut stage, "name", "Value", "Gita");
    pictures(&rig, &mut stage, "create-document", false);
    rig.press(&mut stage, "escape");
    pictures(&rig, &mut stage, "create-leaving", true);
    rig.click(&mut stage, "Button", "Drop it");
    act(&rig, &mut stage, "ada", "Duplicate the document…");
    pictures(&rig, &mut stage, "duplicate-document", true);
}

#[test]
fn pictures_of_deleting_and_undoing() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select_to(&rig, &mut stage, "berto", "dana");
    act(&rig, &mut stage, "chidi", "Delete 3 documents…");
    pictures(&rig, &mut stage, "delete-documents", false);
    rig.press(&mut stage, "escape");
    act(&rig, &mut stage, "ada", "Delete the document…");
    pictures(&rig, &mut stage, "delete-document", true);
    rig.click(&mut stage, "Button", "Delete the document");
    pictures(&rig, &mut stage, "deleted-document", true);
    undo(&rig, &mut stage);
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "age", "Value", "37");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    undo(&rig, &mut stage);
    pictures(&rig, &mut stage, "undo-question", true);
    others_set(&rig, "users/ada", &json!({"age": {"integerValue": "99"}}));
    rig.confirm(&mut stage);
    pictures(&rig, &mut stage, "undo-conflict", true);
}

/// Asks to delete the fifty orders of the first page.
fn fifty(rig: &Rig, setup: Setup) -> Stage<AppView> {
    let mut stage = rig.mount(setup);
    collection(rig, &mut stage, "orders");
    select(rig, &mut stage, "0000");
    rig.press(&mut stage, "secondary-a");
    act(rig, &mut stage, "0001", "Delete 50 documents…");
    stage
}

#[test]
fn the_question_before_a_deletion_leads_to_every_document() {
    covers!(UI: "FS-216", "SEC-052", "UX-120", "UX-121", "UX-128");
    let rig = stocked();
    let mut stage = fifty(&rig, first());
    let tree = stage.tree();
    let list = tree.get("List", "All 50 documents").clone();
    let first = tree.get("ListItem", "orders/0000");
    assert_eq!((first.position, first.set_size), (Some(1), Some(50)));
    assert!(tree.all("ListItem").count() < 50, "all are built");
    // The list leaves room for what else the question says.
    assert!(tree.is_inside(&list, tree.get("AlertDialog", "Delete 50 documents?")));
    assert!(list.height() < 400.0);
    // Nothing is deleted from the list, and the project is typed first as before.
    let field = tree.starting("TextInput", "Type the project ID");
    assert_eq!(tree.focused().unwrap().id, field.id);
    stage.press("shift-tab");
    let on = |stage: &mut Stage<AppView>| stage.tree().focused().unwrap().name.clone();
    assert_eq!(on(&mut stage), "orders/0000");
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..50 {
        seen.push(on(&mut stage));
        stage.press("down");
    }
    let all: Vec<String> = (0..50).map(|at| format!("orders/{at:04}")).collect();
    assert_eq!(seen, all);
    rig.press(&mut stage, "enter");
    assert_eq!(rig.network.commits(), 0);
    stage.press("tab");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 50 documents");
    assert_eq!(rig.network.commits(), 1);
    assert!(held(&rig, "orders/0049").is_none() && held(&rig, "orders/0050").is_some());
}

/// Opens the dialog that removes a field from fifty orders, twelve of which do not have it.
fn field_of_fifty(rig: &Rig) -> Stage<AppView> {
    rig.network.firestore(|firestore| {
        for at in 0..12 {
            firestore.put(DEFAULT, &format!("orders/{at:04}"), json!({}));
        }
    });
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "orders");
    menu_of(rig, &mut stage, "ColumnHeader", "number");
    rig.click(&mut stage, "MenuItem", "In the 50 loaded documents");
    rig.click(&mut stage, "MenuItem", "Remove this field…");
    stage
}

#[test]
fn the_question_before_a_change_of_many_leads_to_every_document() {
    covers!(UI: "FS-218", "SEC-052", "UX-121");
    let rig = stocked();
    let mut stage = field_of_fifty(&rig);
    let is_last = |stage: &mut Stage<AppView>, list: &str, count: u64, last: &str| {
        let list = stage.tree().get("List", list).clone();
        assert!(list.name.contains(&count.to_string()));
        let tree = stage.tree();
        let mut items = tree.all("ListItem");
        let item = items.find(|item| item.set_size == Some(count));
        let item = item.unwrap().clone();
        stage.click(&item);
        stage.press("end");
        assert_eq!(stage.tree().focused().unwrap().name, last);
    };
    is_last(&mut stage, "All 12 documents", 12, "orders/0011");
    rig.click(&mut stage, "Button", "Remove it from 38 documents");
    is_last(&mut stage, "All 38 documents", 38, "orders/0049");
    stage.press("home");
    assert_eq!(stage.tree().focused().unwrap().name, "orders/0012");
}

#[test]
fn a_question_with_many_documents_speaks_and_is_walked_in_every_window() {
    covers!(UI: "UX-120", "UX-121", "UX-044");
    let rig = stocked();
    let mut stage = fifty(&rig, first());
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        rig.settle(&mut stage);
        is_sound("delete-many", setup, &mut stage);
        if setup.pointer == Pointer::Fine {
            is_walked("delete-many", setup.width, &mut stage);
        }
    }
}

#[test]
fn pictures_of_many_documents() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = fifty(&rig, first());
    pictures(&rig, &mut stage, "delete-many", false);
    stage.press("shift-tab end");
    rig.settle(&mut stage);
    pictures(&rig, &mut stage, "delete-many-end", true);
    let rig = stocked();
    let mut stage = field_of_fifty(&rig);
    pictures(&rig, &mut stage, "field-many-skipped", true);
}

/// Chooses the deletion of `count` documents in the palette. The documents that its question names.
fn doomed(rig: &Rig, stage: &mut Stage<AppView>, count: usize) -> Vec<String> {
    rig.press(stage, "secondary-k");
    stage.enter(&format!("Delete {count}"));
    rig.settle(stage);
    rig.press(stage, "enter");
    let tree = stage.tree();
    let named = tree.all("Label").map(|label| label.name.clone());
    named.filter(|name| name.starts_with("users/")).collect()
}

#[test]
fn what_is_deleted_after_a_visit_to_another_view_is_what_was_selected_in_the_table() {
    covers!(UI: "FS-216", "SEC-052");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    select_to(&rig, &mut stage, "berto", "dana");
    rig.click(&mut stage, "RadioButton", "Tree");
    act(&rig, &mut stage, "ada", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    assert!(held(&rig, "users/ada").is_none());
    // The tree does not show what is selected in the table.
    assert_eq!(doomed(&rig, &mut stage, 3), [""; 0]);
    rig.press(&mut stage, "escape escape");
    rig.click(&mut stage, "RadioButton", "Table");
    // Each stands in the place of another now.
    let named = doomed(&rig, &mut stage, 3);
    assert_eq!(named, ["users/berto", "users/chidi", "users/dana"]);
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 3 documents");
    for id in ["berto", "chidi", "dana"] {
        assert!(held(&rig, &format!("users/{id}")).is_none(), "{id}");
    }
    for id in ["emil", "fumiko", "ghost"] {
        assert!(held(&rig, &format!("users/{id}")).is_some(), "{id}");
    }
}

#[test]
fn what_a_filter_hides_is_not_deleted_with_what_was_selected() {
    covers!(UI: "FS-216", "FS-053");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    select_to(&rig, &mut stage, "ada", "dana");
    rig.click(&mut stage, "RadioButton", "Tree");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    // It leaves two of the four.
    stage.enter("a example");
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "GridCell", "berto"));
    assert_eq!(doomed(&rig, &mut stage, 4), [""; 0]);
    assert!(!says(&mut stage, "Delete 4 documents"));
    rig.press(&mut stage, "escape escape");
    rig.click(&mut stage, "RadioButton", "Table");
    assert_eq!(doomed(&rig, &mut stage, 2), ["users/ada", "users/dana"]);
    assert_eq!(rig.network.commits(), 0);
}
