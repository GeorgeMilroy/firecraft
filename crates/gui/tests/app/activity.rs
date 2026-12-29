//! The Activity view: the log of the changes, what narrows it down, an entry in full, its undo,
//! and the file and the clearing of the log.

use firecraft_engine::commands::activity::{Clear, ClearParams, List, ListParams, Undo};
use firecraft_engine::commands::connections::{Remove, RemoveParams, Update};
use firecraft_engine::commands::firestore_writes::{CreateDocument, CreateParams, UpdateMany};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeFileSink, FakeKvStore};
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::Stage;
use serde_json::{Value, json};

use crate::changing::act;
use crate::editing::{beside, has, held, others_set, wait};
use crate::firestore::{says, stocked};
use crate::pictures::{first, pictures};
use crate::querying::{choose, last};
use crate::rig::{Rig, window};
use crate::shell::{is_sound, is_walked, windows};

fn open(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Activity");
}

/// Creates the document `users/{id}` in the first project, as an earlier session did.
pub fn creates(rig: &Rig, id: &str, fields: Value) {
    let shop = rig.connections();
    let shop = shop.iter().find(|view| view.name == "Shop, live").unwrap();
    let params = CreateParams {
        connection: shop.id.clone(),
        database: String::from("(default)"),
        collection: String::from("users"),
        id: Some(id.to_owned()),
        fields: Some(fields),
    };
    rig.call_elsewhere::<CreateDocument>(params, "").unwrap();
}

#[test]
fn what_is_said_of_a_change_that_cannot_be_undone_leads_to_the_log() {
    covers!(UI: "FS-302", "UX-306");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    act(&rig, &mut stage, "chidi", "Delete the document…");
    rig.network.loses_the_next_commit(false);
    rig.click(&mut stage, "Button", "Delete the document");
    wait(&rig, &mut stage);
    rig.press(&mut stage, "ctrl-k");
    stage.enter("undo last");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Open Activity");
    assert!(has(&mut stage, "Grid", "Activity"));
    let tree = stage.tree();
    assert_eq!(tree.all("Dialog").count(), 0);
    assert!(held(&rig, "users/berto").is_none(), "nothing is undone");
}

/// The documents that are listed, from the newest on.
fn listed(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let cells = tree.all("GridCell");
    let paths = cells.filter(|cell| cell.name.starts_with("users/"));
    paths.map(|cell| cell.name.clone()).collect()
}

fn opens(rig: &Rig, stage: &mut Stage<AppView>, documents: &str) {
    let row = stage.tree().starting("GridCell", documents);
    stage.click(&row);
    rig.settle(stage);
}

fn searches(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    let field = stage
        .tree()
        .get("SearchInput", "Search by document path")
        .clone();
    stage.click(&field);
    stage.press("ctrl-a");
    stage.enter(text);
    rig.settle(stage);
}

/// `ada` was given another age, `berto` was deleted, and three were created before.
fn changed() -> (Rig, Stage<AppView>) {
    let rig = stocked();
    for id in ["gita", "hugo", "ines"] {
        creates(&rig, id, json!({"name": "Someone", "age": 20}));
    }
    let mut stage = beside(&rig, "ada");
    rig.click(&mut stage, "Button", "Edit");
    crate::editing::types(&rig, &mut stage, "age", "Value", "37");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    rig.adapt(&mut stage, first());
    open(&rig, &mut stage);
    (rig, stage)
}

#[test]
fn every_change_is_listed_with_the_newest_first_and_narrowed_down() {
    covers!(UI: "JOB-121", "UX-306", "UX-160");
    let (rig, mut stage) = changed();
    let all = [
        "users/berto",
        "users/ada",
        "users/ines",
        "users/hugo",
        "users/gita",
    ];
    assert_eq!(listed(&mut stage), all);
    assert!(says(&mut stage, "5 changes"));
    for part in ["Delete 1 document", "Save a document", "Can be undone"] {
        assert!(has(&mut stage, "GridCell", part), "{part}");
    }
    assert!(has(&mut stage, "GridCell", "Shop, live, Production"));
    searches(&rig, &mut stage, "BERT");
    assert_eq!(listed(&mut stage), all[..1]);
    searches(&rig, &mut stage, "nobody");
    assert!(says(&mut stage, "No change fits"));
    rig.click(&mut stage, "Button", "Show all changes");
    assert_eq!(listed(&mut stage), all);
    let field = stage
        .tree()
        .get("SearchInput", "Search by document path")
        .clone();
    assert_eq!(field.value, "");
    choose(&rig, &mut stage, "Outcome", "Failed");
    assert!(says(&mut stage, "No change fits"));
    choose(&rig, &mut stage, "Outcome", "Made");
    choose(&rig, &mut stage, "Connection", "Analytics");
    assert!(says(&mut stage, "No change fits"));
    choose(&rig, &mut stage, "Connection", "Shop, live");
    choose(&rig, &mut stage, "Service", "Firestore");
    choose(&rig, &mut stage, "Time", "Last 24 hours");
    assert_eq!(listed(&mut stage), all);
    // What is changed while it is open is listed at once.
    creates(&rig, "juno", json!({}));
    rig.settle(&mut stage);
    assert_eq!(listed(&mut stage)[0], "users/juno");
}

#[test]
fn it_is_opened_from_the_bar_the_menu_and_the_palette() {
    covers!(UI: "UX-306", "UX-121");
    for narrow in [false, true] {
        let rig = stocked();
        let setup = if narrow {
            window(360.0, 760.0)
        } else {
            first()
        };
        let mut stage = rig.mount(setup);
        assert_ne!(has(&mut stage, "Button", "Activity"), narrow);
        rig.click(&mut stage, "Button", "Menu");
        rig.click(&mut stage, "MenuItem", "Activity");
        assert!(says(&mut stage, "Nothing was changed yet"));
        rig.click(&mut stage, "Button", "Home");
        rig.press(&mut stage, "ctrl-k");
        stage.enter("activity");
        rig.settle(&mut stage);
        rig.press(&mut stage, "enter");
        assert!(says(&mut stage, "Nothing was changed yet"));
    }
}

#[test]
fn an_entry_says_in_full_what_it_did_and_the_focus_goes_in_and_comes_back() {
    covers!(UI: "JOB-121", "JOB-131", "UX-121", "UX-162");
    let (rig, mut stage) = changed();
    opens(&rig, &mut stage, "users/ada");
    assert!(has(&mut stage, "Heading", "Save a document"));
    for part in [
        "The change was made.",
        "Production",
        "Project: demo-project",
        "Database: (default)",
        "Command: firestore.documents.update",
        "Documents: 1 changed, 0 failed, 0 skipped",
    ] {
        assert!(says(&mut stage, part), "{part}");
    }
    assert!(has(&mut stage, "ListItem", "Changed: age"));
    assert!(says(&mut stage, "After the change: 37, Integer"));
    // Beside the list, which stays, another entry takes its place.
    opens(&rig, &mut stage, "users/ines");
    assert!(has(&mut stage, "Heading", "Create a document"));
    assert!(has(&mut stage, "ListItem", "Added: name"));
    assert!(says(&mut stage, "Before the change: there is no document."));
    assert!(!says(&mut stage, "After the change: there is no document."));
    rig.press(&mut stage, "enter");
    let tree = stage.tree();
    let focused = tree.focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some("Close the entry"));
    // The first one takes the tip of the button away.
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Heading", "Create a document"));
    let tree = stage.tree();
    let focused = tree.focused().map(|node| node.role.clone());
    assert!(
        matches!(focused.as_deref(), Some("Grid" | "GridCell")),
        "{focused:?}"
    );
    // Where there is no room for both it takes the place of the list.
    rig.adapt(&mut stage, window(360.0, 760.0));
    rig.press(&mut stage, "enter");
    assert!(listed(&mut stage).is_empty());
    let tree = stage.tree();
    let focused = tree.focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some("Back to the activity log"));
    rig.click(&mut stage, "Button", "Back to the activity log");
    assert!(has(&mut stage, "GridCell", "Delete 1 document"));
    let tree = stage.tree();
    let focused = tree.focused().map(|node| node.role.clone());
    assert!(matches!(focused.as_deref(), Some("Grid" | "GridCell")));
}

#[test]
fn an_entry_is_undone_and_made_again_with_the_questions_of_every_undo() {
    covers!(UI: "JOB-131", "FS-302", "UX-162", "SEC-052");
    let (rig, mut stage) = changed();
    let commits = rig.network.commits();
    // Not the newest one: the one that is shown.
    opens(&rig, &mut stage, "users/ada");
    rig.click(&mut stage, "Button", "Undo the change");
    let dialog = stage
        .tree()
        .get("Dialog", "Undo the change of 1 document?")
        .clone();
    for part in ["Shop, live", "Production", "users/ada"] {
        let tree = stage.tree();
        let mut labels = tree.all("Label");
        let named = labels.any(|label| label.name == part && tree.is_inside(label, &dialog));
        assert!(named, "{part}");
    }
    assert_eq!(rig.network.commits(), commits, "nothing is sent before");
    rig.confirm(&mut stage);
    let age = |rig: &Rig| held(rig, "users/ada").unwrap()["age"].clone();
    assert_eq!(age(&rig), json!({"integerValue": "36"}));
    assert!(held(&rig, "users/berto").is_none(), "another one is undone");
    // The entry says so now, and offers it no more.
    assert!(says(&mut stage, "it was undone already"));
    assert!(!has(&mut stage, "Button", "Undo the change"));
    assert_eq!(listed(&mut stage).len(), 6);
    // Its undo is an entry too, whose undo makes the change again.
    opens(&rig, &mut stage, "users/ada");
    assert!(has(&mut stage, "Heading", "Undo a change of 1 document"));
    rig.click(&mut stage, "Button", "Make it again");
    assert!(has(
        &mut stage,
        "Dialog",
        "Make the change of 1 document again?"
    ));
    rig.confirm(&mut stage);
    assert_eq!(age(&rig), json!({"integerValue": "37"}));
    // From the undo the change that it undid is one press away.
    rig.click(&mut stage, "Button", "Show the change that it undid");
    assert!(has(&mut stage, "Heading", "Save a document"));
}

#[test]
fn a_change_of_an_earlier_session_that_others_wrote_over_is_compared_first() {
    covers!(UI: "JOB-131", "FS-302", "UX-114");
    let rig = stocked();
    creates(&rig, "gita", json!({"age": 20}));
    others_set(&rig, "users/gita", &json!({"age": {"integerValue": "99"}}));
    let mut stage = rig.mount(first());
    open(&rig, &mut stage);
    opens(&rig, &mut stage, "users/gita");
    rig.click(&mut stage, "Button", "Undo the change");
    // Nothing is undone before both versions were shown.
    assert!(held(&rig, "users/gita").is_some());
    assert!(says(&mut stage, "99, Integer"));
    rig.click(&mut stage, "Button", "Leave it as it is");
    assert!(held(&rig, "users/gita").is_some());
}

#[test]
fn a_change_of_a_connection_that_is_gone_is_listed_and_not_undone() {
    covers!(UI: "JOB-131", "JOB-121");
    let (rig, mut stage) = changed();
    let kept = rig.connections();
    let shop = kept.iter().find(|view| view.name == "Shop, live").unwrap();
    let params = RemoveParams {
        connection: shop.id.clone(),
    };
    rig.call_confirming::<Remove>(params, "Shop, live").unwrap();
    rig.settle(&mut stage);
    assert_eq!(listed(&mut stage).len(), 5);
    assert!(says(&mut stage, "Shop, live (removed)"));
    opens(&rig, &mut stage, "users/ada");
    assert!(says(&mut stage, "its connection was removed"));
    assert!(!has(&mut stage, "Button", "Undo the change"));
    assert!(!has(&mut stage, "Button", "Open ada"));
    choose(&rig, &mut stage, "Connection", "Shop, live (removed)");
    assert_eq!(listed(&mut stage).len(), 5);
}

#[test]
fn a_change_whose_outcome_is_not_known_is_looked_up_from_its_entry() {
    covers!(UI: "JOB-121", "JOB-131");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    act(&rig, &mut stage, "chidi", "Delete the document…");
    rig.network.loses_the_next_commit(false);
    rig.click(&mut stage, "Button", "Delete the document");
    wait(&rig, &mut stage);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    rig.adapt(&mut stage, first());
    open(&rig, &mut stage);
    assert!(has(&mut stage, "GridCell", "Not known"));
    opens(&rig, &mut stage, "users/chidi");
    assert!(says(&mut stage, "the change may have been made or not"));
    rig.click(&mut stage, "Button", "Look it up: read 1 document");
    assert!(says(&mut stage, "It is as it was before the change"));
    assert!(held(&rig, "users/chidi").is_some());
}

/// The connection of the first project.
fn shop(rig: &Rig) -> String {
    let kept = rig.connections();
    let shop = kept.iter().find(|view| view.name == "Shop, live").unwrap();
    shop.id.clone()
}

#[test]
fn an_entry_names_its_connection_as_it_was_and_as_it_is_today() {
    covers!(UI: "UX-162", "JOB-121");
    let (rig, mut stage) = changed();
    opens(&rig, &mut stage, "users/ada");
    assert!(!says(&mut stage, "The connection is"));
    let change = json!({"connection": shop(&rig), "name": "Shop, old", "environment": "staging"});
    rig.call_confirming::<Update>(serde_json::from_value(change).unwrap(), "Shop, live")
        .unwrap();
    rig.settle(&mut stage);
    assert!(says(&mut stage, "Shop, live"));
    assert!(says(&mut stage, "Production"));
    assert!(says(&mut stage, "The connection is Shop, old today"));
    assert!(says(&mut stage, "Staging"));
    // The question about the undo is of what the connection is today.
    rig.click(&mut stage, "Button", "Undo the change");
    let tree = stage.tree();
    let dialog = tree.get("Dialog", "Undo the change of 1 document?");
    let mut labels = tree.all("Label");
    assert!(labels.any(|label| label.name == "Shop, old" && tree.is_inside(label, dialog)));
}

/// Changes a field in each of `documents`, whose changes are given, as another client of the
/// engine does.
fn changes_many(rig: &Rig, documents: &[(&str, Value)]) {
    let documents = documents.iter().map(|(path, change)| {
        let mut time = None;
        rig.network
            .firestore(|firestore| time = firestore.update_time("(default)", path));
        json!({"path": path, "update_time": time.unwrap(), "change": change})
    });
    let documents: Vec<Value> = documents.collect();
    let params = json!({
        "connection": shop(rig),
        "database": "(default)",
        "documents": documents,
    });
    let params = serde_json::from_value(params).unwrap();
    rig.call_elsewhere::<UpdateMany>(params, "demo-project")
        .unwrap();
}

#[test]
fn an_entry_of_several_documents_shows_what_each_gained_and_lost() {
    covers!(UI: "JOB-121");
    let rig = stocked();
    for (id, fields) in [("gita", json!({"old": 1})), ("hugo", json!({"other": 2}))] {
        creates(&rig, id, fields);
    }
    let mut stage = rig.mount(first());
    open(&rig, &mut stage);
    // A field that is added is shown with its value in every one of them.
    let add = json!({"add": {"field": "score", "value": {"$double": 36}}});
    changes_many(&rig, &[("users/gita", add.clone()), ("users/hugo", add)]);
    rig.settle(&mut stage);
    opens(&rig, &mut stage, "users/gita and 1 other");
    let added = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let rows = tree.all("ListItem");
        let rows = rows.filter(|row| row.name == "Added: score");
        rows.filter(|row| row.description.contains("After the change: 36.0, Double"))
            .count()
    };
    assert_eq!(added(&mut stage), 2);
    // What one loses and what another loses is no new name of a field.
    let each = [
        ("users/gita", json!({"remove": {"field": "old"}})),
        ("users/hugo", json!({"remove": {"field": "other"}})),
    ];
    changes_many(&rig, &each);
    rig.settle(&mut stage);
    opens(&rig, &mut stage, "users/gita and 1 other");
    assert!(has(&mut stage, "ListItem", "Removed: old"));
    assert!(has(&mut stage, "ListItem", "Removed: other"));
    assert!(!has(&mut stage, "ListItem", "Added: other"));
    assert!(!has(&mut stage, "ListItem", "Added: old"));
}

#[test]
fn an_open_entry_follows_what_another_window_does_to_it() {
    covers!(UI: "JOB-131", "JOB-123", "UX-160");
    let (rig, mut stage) = changed();
    opens(&rig, &mut stage, "users/ada");
    assert!(has(&mut stage, "Button", "Undo the change"));
    let entry = rig
        .call::<List>(ListParams {
            search: Some(String::from("users/ada")),
            ..ListParams::default()
        })
        .unwrap()
        .entries[0]
        .entry;
    let undo = json!({"connection": shop(&rig), "database": "(default)", "entry": entry});
    rig.call_elsewhere::<Undo>(serde_json::from_value(undo).unwrap(), "users/ada")
        .unwrap();
    rig.settle(&mut stage);
    assert!(says(&mut stage, "it was undone already"));
    assert!(!has(&mut stage, "Button", "Undo the change"));
    rig.call_confirming::<Clear>(ClearParams {}, "activity")
        .unwrap();
    rig.settle(&mut stage);
    assert!(says(
        &mut stage,
        "The entry could not be read. It may have been removed."
    ));
    assert!(!has(&mut stage, "Button", "Undo the change"));
}

#[test]
fn an_export_that_cannot_be_written_says_so() {
    covers!(UI: "JOB-122", "UX-160");
    let (rig, mut stage) = changed();
    let (sink, contents) = FakeFileSink::new();
    let full = Error::new(Category::Internal, error_code!("file.write_failed"));
    sink.faults().fail_next(FakeFileSink::WRITE, full);
    rig.picker.choose_save(Some(sink));
    rig.click(&mut stage, "Button", "Export…");
    rig.confirm(&mut stage);
    assert!(contents.get().is_none());
    assert!(says(&mut stage, "file.write_failed"));
    assert!(!says(&mut stage, "were exported"));
    assert_eq!(listed(&mut stage).len(), 5);
}

#[test]
fn the_log_is_exported_without_values_unless_they_are_asked_for() {
    covers!(UI: "JOB-122", "JOB-121");
    let (rig, mut stage) = changed();
    for with in [false, true] {
        let (sink, contents) = FakeFileSink::new();
        rig.picker.choose_save(Some(sink));
        rig.click(&mut stage, "Button", "Export…");
        assert!(has(&mut stage, "Dialog", "Export the activity log?"));
        assert!(says(
            &mut stage,
            "The values that were written and the earlier versions of the documents are left out."
        ));
        if with {
            for part in [
                "Include the values that were written",
                "Include the earlier versions of the documents",
            ] {
                rig.click(&mut stage, "CheckBox", part);
            }
            assert!(says(&mut stage, "is not encrypted"));
        }
        rig.confirm(&mut stage);
        let text = String::from_utf8(contents.get().unwrap()).unwrap();
        assert_eq!(text.lines().count(), 6, "a header and the entries");
        assert_eq!(text.contains("Berto Example"), with, "{text}");
        assert_eq!(text.contains("Someone"), with, "{text}");
        assert!(says(
            &mut stage,
            "5 entries of the activity log were exported."
        ));
        assert_eq!(says(&mut stage, "are left out"), !with);
    }
    // Nothing is written when the question is answered with no.
    let requests = rig.picker.save_requests().len();
    rig.click(&mut stage, "Button", "Export…");
    rig.press(&mut stage, "escape");
    assert_eq!(rig.picker.save_requests().len(), requests);
}

#[test]
fn the_log_is_cleared_only_after_its_confirmation() {
    covers!(UI: "JOB-123", "UX-160");
    let (rig, mut stage) = changed();
    rig.click(&mut stage, "Button", "Clear…");
    assert!(says(&mut stage, "This cannot be undone."));
    rig.press(&mut stage, "escape");
    assert_eq!(listed(&mut stage).len(), 5);
    rig.click(&mut stage, "Button", "Clear…");
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "Nothing was changed yet"));
    assert!(stage.tree().get("Button", "Clear…").disabled);
}

#[test]
fn a_log_that_cannot_be_read_says_so_and_is_read_again() {
    covers!(UI: "UX-160");
    let (rig, mut stage) = changed();
    rig.click(&mut stage, "Button", "Home");
    let broken = Error::new(Category::Internal, error_code!("store.read_failed"));
    rig.saved.kv.faults().fail_next(FakeKvStore::SCAN, broken);
    open(&rig, &mut stage);
    if !says(&mut stage, "The activity log could not be read.") {
        rig.click(&mut stage, "Button", "Read the log again");
    }
    assert!(says(&mut stage, "The activity log could not be read."));
    rig.click(&mut stage, "Button", "Try again");
    assert_eq!(listed(&mut stage).len(), 5);
}

#[test]
fn a_long_log_is_read_in_pages() {
    covers!(UI: "JOB-121");
    let rig = stocked();
    for number in 0..130 {
        creates(&rig, &format!("n{number:03}"), json!({}));
    }
    let mut stage = rig.mount(first());
    open(&rig, &mut stage);
    assert!(says(&mut stage, "The newest 100 of 130 changes"));
    rig.click(&mut stage, "Button", "Show older changes");
    assert!(says(&mut stage, "130 changes"));
    assert!(!has(&mut stage, "Button", "Show older changes"));
    // How many a search finds in all is not known before all were read, and not said.
    for number in 130..330 {
        creates(&rig, &format!("n{number:03}"), json!({}));
    }
    searches(&rig, &mut stage, "users/n");
    assert!(says(
        &mut stage,
        "The newest 100 changes, and there are more"
    ));
}

#[test]
fn what_a_document_is_called_is_drawn_inert() {
    covers!(UI: "SEC-128");
    let rig = stocked();
    let odd = "x\u{202e}gpj.exe";
    creates(&rig, odd, json!({"name\u{200b}": "a\u{200b}b"}));
    let mut stage = rig.mount(first());
    open(&rig, &mut stage);
    opens(&rig, &mut stage, "users/x");
    let tree = stage.tree();
    for node in &tree.nodes {
        let said = format!("{}{}{}", node.name, node.description, node.value);
        assert!(!said.contains(['\u{202e}', '\u{200b}']), "{node}");
    }
    assert!(says(&mut stage, "x□gpj.exe"));
    assert!(says(&mut stage, "name□"));
    let _ = last(&mut stage, "Button", "Open x□gpj.exe");
}

#[test]
fn the_view_speaks_and_is_walked_in_every_window() {
    covers!(UI: "UX-044", "UX-121");
    let (rig, mut stage) = changed();
    for entry in [false, true] {
        if entry {
            rig.adapt(&mut stage, first());
            opens(&rig, &mut stage, "users/ada");
        }
        for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
            rig.adapt(&mut stage, setup);
            is_sound("activity", setup, &mut stage);
        }
        for setup in windows(&[Pointer::Fine]) {
            rig.adapt(&mut stage, setup);
            is_walked("activity", setup.width, &mut stage);
        }
    }
}

#[test]
fn pictures_of_the_activity_view() {
    covers!(UI: "UX-046");
    let (rig, mut stage) = changed();
    pictures(&rig, &mut stage, "activity", false);
    rig.adapt(&mut stage, first());
    opens(&rig, &mut stage, "users/ada");
    pictures(&rig, &mut stage, "activity-entry", false);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Export…");
    rig.click(
        &mut stage,
        "CheckBox",
        "Include the values that were written",
    );
    pictures(&rig, &mut stage, "activity-export", true);
    rig.press(&mut stage, "escape");
    searches(&rig, &mut stage, "nobody");
    pictures(&rig, &mut stage, "activity-none-fits", true);
}
