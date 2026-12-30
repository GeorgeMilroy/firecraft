//! The queries that are kept: the history in a tab, the saved queries in the navigator and the
//! palette, their dialogs, and the values that a query asks for before it runs.

use std::time::Duration;

use firecraft_engine::commands::query_history;
use firecraft_engine::commands::saved_queries;
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeFileSink, FakeFileSource, FakeKvStore};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};

use crate::elsewhere::turned;
use crate::firestore::{ids, items, menu_of, says, stocked, tabs};
use crate::pictures::{first, pictures};
use crate::querying::{as_json, building, choose, condition, last, run, types};
use crate::rig::Rig;
use crate::shell::{Walked, is_sound, is_walked, is_walked_as_before, windows};

/// Adds the condition that the age is above 40.
pub fn older(rig: &Rig, stage: &mut Stage<AppView>) {
    condition(rig, stage, "age", ">", "");
    choose(rig, stage, "Type", "Integer");
    let value = last(stage, "TextInput", "Value");
    stage.click(&value);
    types(rig, stage, "40");
}

/// Three runs on `users`, some time apart, and the first is not the newest.
fn after_runs(rig: &Rig) -> Stage<AppView> {
    let mut stage = building(rig);
    condition(rig, &mut stage, "name", "==", "Ada Example");
    run(rig, &mut stage);
    rig.clock.advance(Duration::from_secs(3 * 3_600));
    rig.click(&mut stage, "Button", "Clear");
    older(rig, &mut stage);
    run(rig, &mut stage);
    rig.clock.advance(Duration::from_secs(12 * 60));
    rig.click(&mut stage, "Button", "Clear");
    condition(rig, &mut stage, "tags", "array-contains", "early");
    rig.click(&mut stage, "Button", "Add order");
    types(rig, &mut stage, "name");
    rig.press(&mut stage, "escape");
    run(rig, &mut stage);
    rig.clock.advance(Duration::from_secs(90));
    stage
}

/// Shows the history in the tab in front.
fn history(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "RadioButton", "History");
}

/// The names of the runs that are listed.
pub fn listed(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let list = tree.find("Group", "Query history").unwrap();
    let named = tree
        .all("Button")
        .filter(|it| it.name.starts_with("Actions for ") && tree.is_inside(it, list));
    named
        .map(|it| it.name.trim_start_matches("Actions for ").to_owned())
        .collect()
}

fn recorded(rig: &Rig) -> usize {
    let all = query_history::ListParams::default();
    let all = rig.call::<query_history::List>(all).unwrap();
    all.entries.len()
}

fn kept(rig: &Rig) -> Vec<saved_queries::SavedQueryView> {
    let all = saved_queries::ListParams::default();
    rig.call::<saved_queries::List>(all).unwrap().queries
}

/// Saves what is written as `name` in `folder`.
pub fn save(rig: &Rig, stage: &mut Stage<AppView>, name: &str, folder: &str) {
    rig.click(stage, "Button", "Save");
    types(rig, stage, name);
    if !folder.is_empty() {
        rig.click(stage, "TextInput", "Folder");
        types(rig, stage, folder);
    }
    rig.press(stage, "enter");
}

/// Has the value of the last condition asked for.
fn asked(rig: &Rig, stage: &mut Stage<AppView>) {
    let menu = last(stage, "Button", "Move the condition");
    stage.click(&menu);
    rig.click(stage, "MenuItem", "Ask for the value when it runs");
}

/// Takes away what was said.
pub fn dismissed(rig: &Rig, stage: &mut Stage<AppView>) {
    loop {
        let tree = stage.tree();
        let Some(button) = tree.all("Button").find(|it| it.name == "Dismiss") else {
            return;
        };
        Rig::comes(stage, "Dismiss");
        stage.click(button);
        rig.settle(stage);
    }
}

/// The text of the field `name`.
fn text_of(stage: &mut Stage<AppView>, name: &str) -> String {
    last(stage, "TextInput", name).value
}

fn dialog(stage: &mut Stage<AppView>) -> Option<String> {
    let tree = stage.tree();
    let mut nodes = tree.nodes.iter();
    nodes
        .find(|it| it.role == "Dialog" || it.role == "AlertDialog")
        .map(|it| it.name.clone())
}

// ----- what was written is kept --------------------------------------------------------------

#[test]
fn a_tab_that_goes_back_keeps_the_query_that_was_written_in_it() {
    covers!(UI: "UX-023");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    run(&rig, &mut stage);
    // The tab goes to a document and back.
    let row = stage.tree().starting("GridCell", "ada");
    stage.click(&row);
    rig.press(&mut stage, "enter");
    assert!(stage.tree().find("Button", "Run").is_none());
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Back");
    assert!(says(&mut stage, "runs its query again"));
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    rig.click(&mut stage, "Button", "Load");
    assert_eq!(ids(&mut stage), ["ada"]);
    assert_eq!(rig.network.sent().len(), 1);
    assert_eq!(text_of(&mut stage, "Value"), "Ada Example");
}

// ----- the history ---------------------------------------------------------------------------

#[test]
fn pictures_of_the_history() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = after_runs(&rig);
    history(&rig, &mut stage);
    pictures(&rig, &mut stage, "query-history", false);
    rig.click(&mut stage, "RadioButton", "This database");
    let run = last(&mut stage, "Button", "Actions for name == \"Ada Example\"");
    stage.click(&run);
    pictures(&rig, &mut stage, "query-history-menu", true);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Clear the history");
    rig.click(&mut stage, "MenuItem", "Clear the history of Shop, live");
    pictures(&rig, &mut stage, "query-history-clear", true);
}

#[test]
fn a_run_opens_in_the_builder_without_a_request_and_runs_again_with_one() {
    covers!(UI: "FS-055");
    let rig = stocked();
    let mut stage = after_runs(&rig);
    rig.network.forget_sent();
    history(&rig, &mut stage);
    assert_eq!(
        listed(&mut stage),
        [
            "tags array-contains \"early\" · ordered by name",
            "age > 40",
            "name == \"Ada Example\"",
        ]
    );
    let row = stage.tree().starting("Button", "age > 40, 13 minutes ago");
    stage.click(&row);
    rig.settle(&mut stage);
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    assert_eq!(text_of(&mut stage, "Value"), "40");
    assert!(says(&mut stage, "Changed since the last run"));
    // The keyboard goes on in the builder.
    assert!(stage.tree().focused().is_some());
    history(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Run name == \"Ada Example\"");
    assert_eq!(ids(&mut stage), ["ada"]);
    assert_eq!(rig.network.sent().len(), 1);
}

#[test]
fn the_history_of_a_collection_leaves_out_the_runs_of_others() {
    covers!(UI: "FS-055");
    let rig = stocked();
    let mut stage = after_runs(&rig);
    rig.click(&mut stage, "TreeItem", "teams");
    rig.click(&mut stage, "Button", "Query");
    history(&rig, &mut stage);
    assert_eq!(listed(&mut stage), Vec::<String>::new());
    assert!(says(&mut stage, "No query was run on this collection yet."));
    rig.network.forget_sent();
    rig.click(&mut stage, "RadioButton", "This database");
    assert_eq!(listed(&mut stage).len(), 3);
    // One of another collection opens there, not run.
    let row = stage.tree().starting("Button", "age > 40, users");
    stage.click(&row);
    rig.settle(&mut stage);
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    assert_eq!(text_of(&mut stage, "Value"), "40");
    assert!(says(&mut stage, "Not run yet"));
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["berto", "fumiko", "dana"]);
}

#[test]
fn a_run_is_deleted_and_the_history_cleared_once_it_is_confirmed() {
    covers!(UI: "FS-055");
    let rig = stocked();
    let mut stage = after_runs(&rig);
    history(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Actions for age > 40");
    rig.click(&mut stage, "MenuItem", "Delete from the history");
    assert_eq!(
        dialog(&mut stage).as_deref(),
        Some("Delete this run from the history?")
    );
    // The safe button has the focus.
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    rig.press(&mut stage, "enter");
    assert_eq!((dialog(&mut stage), recorded(&rig)), (None, 3));
    rig.click(&mut stage, "Button", "Actions for age > 40");
    rig.click(&mut stage, "MenuItem", "Delete from the history");
    rig.confirm(&mut stage);
    assert_eq!((listed(&mut stage).len(), recorded(&rig)), (2, 2));
    assert!(says(&mut stage, "The run was deleted from the history."));

    rig.click(&mut stage, "Button", "Clear the history");
    rig.click(
        &mut stage,
        "MenuItem",
        "Clear the history of every connection",
    );
    rig.click(&mut stage, "Button", "Clear 2 runs");
    assert_eq!(recorded(&rig), 0);
    assert!(says(&mut stage, "No query was run on this database yet."));
}

// ----- saved queries -------------------------------------------------------------------------

/// A few saved queries in folders, and the builder with one of them.
pub fn after_saves(rig: &Rig) -> Stage<AppView> {
    let mut stage = building(rig);
    older(rig, &mut stage);
    save(rig, &mut stage, "Over forty", "people/ages");
    rig.click(&mut stage, "Button", "Actions for the query");
    rig.click(&mut stage, "MenuItem", "Save as a new query");
    types(rig, &mut stage, "Everyone");
    rig.press(&mut stage, "enter");
    stage
}

#[test]
fn pictures_of_saved_queries() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = after_saves(&rig);
    dismissed(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Add order");
    types(&rig, &mut stage, "age");
    rig.press(&mut stage, "escape");
    pictures(&rig, &mut stage, "saved-queries", false);
    rig.click(&mut stage, "Button", "Actions for the query");
    rig.click(&mut stage, "MenuItem", "Save as a new query");
    types(&rig, &mut stage, "Over forty");
    rig.press(&mut stage, "enter");
    pictures(&rig, &mut stage, "saved-query-taken", true);
}

#[test]
fn a_query_is_saved_in_a_folder_opened_and_changed() {
    covers!(UI: "FS-056");
    let rig = stocked();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    rig.network.forget_sent();
    save(&rig, &mut stage, "Over forty", "people/ages");
    assert_eq!(dialog(&mut stage), None);
    assert!(says(&mut stage, "The query was saved."));
    let of = kept(&rig);
    assert_eq!(
        (of.len(), &*of[0].name, &*of[0].folder),
        (1, "Over forty", "people/ages")
    );
    let shown = items(&mut stage);
    let at = |name: &str| shown.iter().position(|it| it == name).unwrap();
    assert!(at("people") < at("ages") && at("ages") < at("Over forty"));
    // What it came from is said, and so is a change.
    let button = stage.node("Button", "Save");
    assert!(button.disabled && button.description.contains("Nothing changed"));
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "0");
    assert!(says(&mut stage, "Over forty · unsaved changes"));
    rig.click(&mut stage, "Button", "Save");
    assert!(says(&mut stage, "The changes were saved."));
    // It opens where nothing of the user's is lost, and sends nothing.
    rig.click(&mut stage, "TreeItem", "teams");
    rig.network.forget_sent();
    rig.click(&mut stage, "TreeItem", "Over forty");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    assert_eq!(text_of(&mut stage, "Value"), "400");
    assert!(says(&mut stage, "Not run yet"));
    // A folder folds.
    rig.click(&mut stage, "TreeItem", "people");
    assert!(!items(&mut stage).contains(&"Over forty".to_owned()));
}

/// A saved query whose connection only cannot be read now is not said to be without one: the
/// navigator, its menu and the palette say that it cannot be read.
#[test]
fn a_saved_query_whose_connection_cannot_be_read_says_so() {
    covers!(UI: "FS-056", "UX-083");
    let rig = stocked();
    let mut stage = after_saves(&rig);
    dismissed(&rig, &mut stage);
    stage.change(|view, _, cx| view.lose_connection("Shop, live", cx));
    rig.looks(&mut stage);
    rig.settle(&mut stage);
    let why = "The connection cannot be read, or it is not saved any more";
    let gone = "not here any more";
    let entry = stage.tree().starting("TreeItem", "Over forty");
    let said = format!("{} {} {}", entry.name, entry.value, entry.description);
    assert!(
        !said.contains(gone) && !said.contains("No connection"),
        "{said}"
    );
    assert!(said.contains(why), "{said}");
    menu_of(&rig, &mut stage, "TreeItem", "Over forty");
    for name in ["Open in the builder", "Run"] {
        let offer = last(&mut stage, "MenuItem", name);
        assert!(offer.disabled && offer.description.contains(why), "{offer}");
    }
    rig.press(&mut stage, "escape");
    // The palette has it too, and opening it from there says why it is not opened.
    rig.press(&mut stage, "secondary-k");
    stage.enter("Over forty");
    rig.settle(&mut stage);
    let tree = stage.tree();
    let found = tree.all("ListBoxOption").find(|it| {
        let said = format!("{} {}", it.name, it.description);
        said.contains("Over forty") && said.contains("Cannot be read")
    });
    let found = found.unwrap_or_else(|| panic!("{:?}", tree.nodes)).clone();
    rig.network.forget_sent();
    stage.click(&found);
    rig.settle(&mut stage);
    assert!(says(&mut stage, why));
    assert!(rig.network.sent().is_empty());
}

/// A query is saved for the connection that its tab was of when the form was opened. What was typed
/// stays, and the query can be saved for every connection instead.
#[test]
fn a_query_is_not_saved_for_a_connection_that_leads_elsewhere() {
    covers!(UI: "FS-056", "LOC-041");
    for before_it_is_seen in [false, true] {
        let rig = stocked();
        let mut stage = after_saves(&rig);
        let names = || -> Vec<String> { kept(&rig).into_iter().map(|it| it.name).collect() };
        let there = names();
        rig.click(&mut stage, "Button", "Actions for the query");
        rig.click(&mut stage, "MenuItem", "Save as a new query");
        types(&rig, &mut stage, "Mine");
        turned(&rig, "Shop, live");
        if !before_it_is_seen {
            rig.settle(&mut stage);
            assert!(says(&mut stage, "so the query is not saved for it"));
        }
        rig.confirm(&mut stage);
        assert_eq!(names(), there);
        assert!(says(&mut stage, "so the query is not saved for it"));
        assert_eq!(text_of(&mut stage, "Name"), "Mine");
        rig.click(&mut stage, "RadioButton", "Every connection");
        rig.confirm(&mut stage);
        assert_eq!(names().len(), there.len().saturating_add(1));
    }
}

#[test]
fn a_name_that_is_taken_keeps_what_was_typed_and_may_be_replaced() {
    covers!(UI: "FS-056");
    let rig = stocked();
    let mut stage = after_saves(&rig);
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "1");
    rig.click(&mut stage, "Button", "Actions for the query");
    rig.click(&mut stage, "MenuItem", "Save as a new query");
    types(&rig, &mut stage, "Over forty");
    rig.press(&mut stage, "enter");
    // Neither Enter once more nor the button that saves replaces it.
    let there = kept(&rig);
    rig.press(&mut stage, "enter");
    assert_eq!(kept(&rig), there);
    rig.confirm(&mut stage);
    assert_eq!(kept(&rig), there);
    assert_eq!(dialog(&mut stage).as_deref(), Some("Save the query"));
    assert_eq!(
        (text_of(&mut stage, "Name"), kept(&rig).len()),
        ("Over forty".into(), 2)
    );
    assert!(last(&mut stage, "TextInput", "Name").invalid);
    // A name that cannot be one is refused at its field too.
    rig.click(&mut stage, "TextInput", "Name");
    rig.press(&mut stage, "secondary-a");
    rig.press(&mut stage, "backspace");
    rig.press(&mut stage, "enter");
    assert!(says(&mut stage, "Enter a name of at most"));
    types(&rig, &mut stage, "Over forty");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Replace the saved query");
    assert_eq!((dialog(&mut stage), kept(&rig).len()), (None, 2));
}

#[test]
fn a_saved_query_is_renamed_duplicated_and_deleted_and_so_is_its_folder() {
    covers!(UI: "FS-056");
    let rig = stocked();
    let mut stage = after_saves(&rig);
    menu_of(&rig, &mut stage, "TreeItem", "Everyone");
    rig.click(&mut stage, "MenuItem", "Rename or move");
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "All");
    rig.press(&mut stage, "enter");
    assert!(items(&mut stage).contains(&"All".to_owned()));
    menu_of(&rig, &mut stage, "TreeItem", "All");
    rig.click(&mut stage, "MenuItem", "Duplicate");
    rig.press(&mut stage, "enter");
    assert_eq!(kept(&rig).len(), 3);
    menu_of(&rig, &mut stage, "TreeItem", "All (copy)");
    rig.click(&mut stage, "MenuItem", "Delete");
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    rig.confirm(&mut stage);
    assert_eq!(kept(&rig).len(), 2);
    menu_of(&rig, &mut stage, "TreeItem", "people");
    rig.click(&mut stage, "MenuItem", "Rename or move the folder");
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "crew");
    rig.press(&mut stage, "enter");
    assert!(items(&mut stage).contains(&"crew".to_owned()));
    menu_of(&rig, &mut stage, "TreeItem", "crew");
    rig.click(&mut stage, "MenuItem", "Delete the folder");
    rig.click(&mut stage, "Button", "Delete 1 query");
    let left = kept(&rig);
    assert_eq!((left.len(), &*left[0].name), (1, "All"));
}

#[test]
fn a_run_is_saved_from_the_history() {
    covers!(UI: "FS-055", "FS-056");
    let rig = stocked();
    let mut stage = after_runs(&rig);
    history(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Actions for age > 40");
    rig.click(&mut stage, "MenuItem", "Save as a query");
    types(&rig, &mut stage, "Older");
    rig.press(&mut stage, "enter");
    assert_eq!(kept(&rig)[0].name, "Older");
}

#[test]
fn a_query_that_cannot_be_saved_keeps_its_name_in_the_dialog() {
    covers!(UI: "FS-056");
    let rig = stocked();
    let mut stage = after_runs(&rig);
    rig.saved.kv.cut_after(0);
    save(&rig, &mut stage, "Those active", "people");
    assert!(dialog(&mut stage).is_some());
    assert_eq!(text_of(&mut stage, "Name"), "Those active");
    assert_eq!(text_of(&mut stage, "Folder"), "people");
    assert!(stage.tree().all("Alert").next().is_some());
    rig.saved.kv.restore();
    rig.confirm(&mut stage);
    assert_eq!((dialog(&mut stage), kept(&rig).len()), (None, 1));
}

#[test]
fn a_history_that_cannot_be_read_says_so_and_is_read_again() {
    covers!(UI: "FS-055");
    let rig = stocked();
    let mut stage = after_runs(&rig);
    let error = Error::new(Category::Internal, error_code!("test.unreadable"));
    rig.saved.kv.faults().fail_next(FakeKvStore::SCAN, error);
    history(&rig, &mut stage);
    assert!(says(&mut stage, "The history could not be read."));
    rig.click(&mut stage, "Button", "Try again");
    assert_eq!(listed(&mut stage).len(), 3);
}

// ----- what a query asks for -----------------------------------------------------------------

/// The builder with a condition that asks for a number, and one that may be left out.
pub fn that_asks(rig: &Rig) -> Stage<AppView> {
    let mut stage = building(rig);
    condition(rig, &mut stage, "age", ">", "");
    choose(rig, &mut stage, "Type", "Integer");
    asked(rig, &mut stage);
    condition(rig, &mut stage, "active", "==", "");
    choose(rig, &mut stage, "Type", "Boolean");
    asked(rig, &mut stage);
    let empty = last(&mut stage, "CheckBox", "May be left empty");
    stage.click(&empty);
    rig.settle(&mut stage);
    stage
}

#[test]
fn pictures_of_what_a_query_asks_for() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = that_asks(&rig);
    pictures(&rig, &mut stage, "query-asks", true);
    run(&rig, &mut stage);
    types(&rig, &mut stage, "forty");
    rig.confirm(&mut stage);
    pictures(&rig, &mut stage, "query-answers", false);
}

#[test]
fn a_query_asks_for_its_values_by_type_and_sends_nothing_before() {
    covers!(UI: "FS-057", "FS-208");
    let rig = stocked();
    let mut stage = that_asks(&rig);
    rig.network.forget_sent();
    run(&rig, &mut stage);
    assert_eq!(
        dialog(&mut stage).as_deref(),
        Some("What the query asks for")
    );
    assert!(says(&mut stage, "1. $age") && says(&mut stage, "2. $active"));
    // The first answer has the focus.
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "Enter a value."));
    types(&rig, &mut stage, "forty");
    rig.confirm(&mut stage);
    assert!(dialog(&mut stage).is_some());
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "40");
    // Nobody chose true or false yet, so its condition is out until the user puts it in.
    assert!(stage.tree().find("RadioButton", "true").is_none());
    rig.confirm(&mut stage);
    assert_eq!(dialog(&mut stage), None);
    assert_eq!(ids(&mut stage), ["berto", "fumiko", "dana"]);
    assert_eq!(rig.network.sent().len(), 1);
    run(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", "Leave its condition out");
    assert!(stage.tree().find("RadioButton", "true").is_some());
    rig.press(&mut stage, "escape");
    // The next run asks again, with what was answered to begin with; leaving it sends nothing.
    run(&rig, &mut stage);
    assert_eq!(last(&mut stage, "TextInput", "Value").value, "40");
    rig.press(&mut stage, "escape");
    assert_eq!((dialog(&mut stage), rig.network.sent().len()), (None, 1));
}

#[test]
fn how_a_value_is_asked_for_is_written_in_its_condition() {
    covers!(UI: "FS-208");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "x");
    asked(&rig, &mut stage);
    assert!(stage.tree().find("TextInput", "Value").is_none());
    assert_eq!(text_of(&mut stage, "Asked for as"), "name");
    let name = last(&mut stage, "TextInput", "Asked for as");
    stage.click(&name);
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "no name");
    assert!(stage.node("Button", "Run").disabled);
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "who");
    choose(&rig, &mut stage, "Type of the answer", "Integer");
    as_json(&rig, &mut stage);
    let json = last(&mut stage, "MultilineTextInput", "Query as JSON").value;
    assert!(
        json.contains("\"who\"") && json.contains("integerValue"),
        "{json}"
    );
    rig.click(&mut stage, "RadioButton", "Builder");
    let menu = last(&mut stage, "Button", "Move the condition");
    stage.click(&menu);
    rig.click(&mut stage, "MenuItem", "Write the value here");
    assert!(stage.tree().find("TextInput", "Value").is_some());
}

#[test]
fn an_id_in_the_path_is_asked_for_and_names_the_collection_that_is_read() {
    covers!(UI: "FS-057");
    let rig = stocked();
    let mut stage = building(&rig);
    // The orders below one person, through the navigator.
    let users = stage.node("TreeItem", "users");
    stage.click(&users);
    for key in ["right", "down", "right", "down", "enter"] {
        rig.press(&mut stage, key);
    }
    rig.click(&mut stage, "Button", "Query");
    rig.click(&mut stage, "Button", "Save");
    types(&rig, &mut stage, "Orders of one");
    rig.click(
        &mut stage,
        "CheckBox",
        "Ask for the document IDs in the path when it runs",
    );
    rig.confirm(&mut stage);
    rig.click(&mut stage, "TreeItem", "teams");
    rig.network.forget_sent();
    rig.click(&mut stage, "TreeItem", "Orders of one");
    assert_eq!(dialog(&mut stage).as_deref(), Some("Which collection?"));
    assert!(says(&mut stage, "1. {user_id}"));
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "Enter the ID of a document."));
    types(&rig, &mut stage, "ada");
    rig.press(&mut stage, "enter");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    assert!(tabs(&mut stage).iter().any(|it| it.contains("orders")));
    // Running it asks for the ID again, which is there already.
    run(&rig, &mut stage);
    rig.confirm(&mut stage);
    assert_eq!(ids(&mut stage), ["o-1"]);
}

// ----- the palette ---------------------------------------------------------------------------

fn search(rig: &Rig, stage: &mut Stage<AppView>, words: &str) {
    rig.press(stage, "secondary-k");
    types(rig, stage, words);
}

#[test]
fn the_palette_opens_a_saved_query_and_a_run_and_sends_nothing() {
    covers!(UI: "UX-025", "FS-056");
    let rig = stocked();
    let mut stage = after_runs(&rig);
    save(&rig, &mut stage, "Those active", "people");
    rig.click(&mut stage, "TreeItem", "teams");
    rig.network.forget_sent();
    search(&rig, &mut stage, "*those");
    let found = stage.tree().starting("ListBoxOption", "Those active");
    assert!(
        format!("{} {}", found.name, found.description).contains("Shop, live · Production"),
        "{found}"
    );
    pictures(&rig, &mut stage, "palette-kept", true);
    rig.press(&mut stage, "enter");
    assert!(says(&mut stage, "Not run yet"));
    search(&rig, &mut stage, "~name");
    rig.press(&mut stage, "enter");
    assert_eq!(text_of(&mut stage, "Value"), "Ada Example");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

// ----- every state ---------------------------------------------------------------------------

fn each_state(setups: &[Setup], look: impl Fn(&str, Setup, &mut Stage<AppView>)) {
    let rig = stocked();
    let mut stage = after_runs(&rig);
    let everywhere = |state: &str, stage: &mut Stage<AppView>| {
        for setup in setups {
            rig.adapt(stage, *setup);
            look(state, *setup, stage);
        }
        rig.adapt(stage, first());
    };
    save(&rig, &mut stage, "Those active", "people/active");
    everywhere("saved", &mut stage);
    history(&rig, &mut stage);
    rig.click(&mut stage, "RadioButton", "This database");
    everywhere("history", &mut stage);
    rig.click(&mut stage, "Button", "Actions for age > 40");
    rig.click(&mut stage, "MenuItem", "Delete from the history");
    everywhere("deleting", &mut stage);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Actions for age > 40");
    rig.click(&mut stage, "MenuItem", "Save as a query");
    types(&rig, &mut stage, "Those active");
    rig.press(&mut stage, "enter");
    everywhere("name taken", &mut stage);
    // The first takes away what the field says over the form.
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "RadioButton", "Builder");
    asked_twice(&rig, &mut stage);
    everywhere("asked", &mut stage);
    run(&rig, &mut stage);
    rig.confirm(&mut stage);
    everywhere("answers", &mut stage);
}

/// Conditions that ask for a list and for a text.
fn asked_twice(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Clear");
    condition(rig, stage, "tags", "array-contains-any", "");
    asked(rig, stage);
    condition(rig, stage, "name", "==", "");
    asked(rig, stage);
}

#[test]
fn every_state_speaks_and_its_targets_are_large_enough() {
    covers!(UI: "UX-044", "UX-120", "UX-126");
    each_state(&windows(&[Pointer::Fine, Pointer::Coarse]), is_sound);
}

#[test]
fn the_keyboard_walks_the_history_and_the_dialogs() {
    covers!(UI: "UX-121");
    let walked = Walked::default();
    each_state(&windows(&[Pointer::Fine]), |state, setup, stage| {
        is_walked_as_before(&walked, state, setup.width, stage);
    });
}

#[test]
fn drawing_and_resizing_the_history_sends_nothing() {
    covers!(UI: "FS-055");
    let rig = stocked();
    let mut stage = after_runs(&rig);
    history(&rig, &mut stage);
    rig.network.forget_sent();
    for setup in windows(&[Pointer::Fine]) {
        rig.adapt(&mut stage, setup);
        rig.settle(&mut stage);
        let row = stage.tree().all("Button").next().cloned().unwrap();
        stage.hover(&row);
    }
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

const TO_FILE: &str = "Save the query to a file…";
const FROM_FILE: &str = "Open a query from a file…";

/// Chooses the file that `bytes` are in, and opens the query of it.
fn from_file(rig: &Rig, stage: &mut Stage<AppView>, bytes: &[u8]) {
    let file = FakeFileSource::new("ages.json", bytes.to_vec());
    rig.picker.choose_files(vec![file]);
    rig.click(stage, "Button", "Actions for the query");
    rig.click(stage, "MenuItem", FROM_FILE);
}

/// The query above forty, saved to a file.
pub fn to_file(rig: &Rig, stage: &mut Stage<AppView>) -> Vec<u8> {
    let (sink, contents) = FakeFileSink::new();
    rig.picker.choose_save(Some(sink));
    rig.click(stage, "Button", "Actions for the query");
    rig.click(stage, "MenuItem", TO_FILE);
    contents.get().unwrap()
}

#[test]
fn pictures_of_a_query_and_its_file() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Actions for the query");
    pictures(&rig, &mut stage, "query-file-menu", false);
    rig.press(&mut stage, "escape");
    from_file(
        &rig,
        &mut stage,
        b"{\"firecraft\": \"query\", \"formatVersion\": 9}",
    );
    pictures(&rig, &mut stage, "query-file-refused", false);
}

#[test]
fn a_query_is_saved_to_a_file_and_opened_from_it() {
    covers!(UI: "FS-214");
    let rig = stocked();
    let mut stage = building(&rig);
    // What is not written to its end is no query to save.
    rig.click(&mut stage, "Button", "Add condition");
    rig.click(&mut stage, "Button", "Actions for the query");
    assert!(last(&mut stage, "MenuItem", TO_FILE).disabled);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Clear");

    older(&rig, &mut stage);
    rig.network.forget_sent();
    let file = to_file(&rig, &mut stage);
    assert_eq!(rig.picker.save_requests(), ["query-users.json"]);
    assert!(says(&mut stage, "The query was saved to the file."));
    rig.click(&mut stage, "Button", "Clear");
    from_file(&rig, &mut stage, &file);
    assert_eq!(text_of(&mut stage, "Value"), "40");
    assert_eq!(rig.network.sent(), Vec::<String>::new(), "it is not run");
    assert!(stage.tree().focused().is_some(), "the focus is somewhere");
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["berto", "fumiko", "dana"]);
}

#[test]
fn a_file_that_is_no_query_leaves_what_is_written_and_says_why() {
    covers!(UI: "FS-214");
    let rig = stocked();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    let deep = format!("{{\"firecraft\": {}{}}}", "[".repeat(65), "]".repeat(65));
    for bad in ["nothing of the kind", "{}", &deep] {
        from_file(&rig, &mut stage, bad.as_bytes());
        assert!(says(
            &mut stage,
            "ages.json was not opened, and nothing was changed."
        ));
        assert_eq!(text_of(&mut stage, "Value"), "40");
    }
}

/// Two saved queries, and the file they were written to: one of them is changed there, and one is
/// for a project that two connections have.
fn queries_file(rig: &Rig, stage: &mut Stage<AppView>) -> String {
    older(rig, stage);
    save(rig, stage, "Over forty", "people/ages");
    save_as(rig, stage, "Of the team");
    let (sink, contents) = FakeFileSink::new();
    rig.picker.choose_save(Some(sink));
    in_menu(rig, stage, "Export the saved queries to a file…");
    assert!(says(stage, "2 saved queries were written to the file."));
    let file = String::from_utf8(contents.get().unwrap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&file).unwrap();
    let mut set = |at: &str, value: &str| *file.pointer_mut(at).unwrap() = value.into();
    set("/savedQueries/0/id", "11111111-1111-4111-8111-111111111111");
    set("/savedQueries/0/name", "New here");
    set(
        "/savedQueries/0/scope/databases/0/connection/id",
        "99999999-9999-4999-8999-999999999999",
    );
    file.to_string()
}

fn save_as(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    rig.click(stage, "Button", "Actions for the query");
    rig.click(stage, "MenuItem", "Save as a new query");
    types(rig, stage, name);
    rig.press(stage, "enter");
}

fn in_menu(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    rig.click(stage, "Button", "Actions for the query");
    rig.click(stage, "MenuItem", "Saved queries");
    rig.click(stage, "MenuItem", name);
}

/// Another connection to the project of the one that is open, and the question about the file.
fn importing(rig: &Rig, stage: &mut Stage<AppView>) {
    let file = queries_file(rig, stage);
    dismissed(rig, stage);
    rig.add_token("Shop, second");
    rig.settle(stage);
    let file = FakeFileSource::new("team.json", file.into_bytes());
    rig.picker.choose_files(vec![file]);
    in_menu(rig, stage, "Import saved queries from a file…");
}

#[test]
fn pictures_of_saved_queries_of_a_file() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = building(&rig);
    importing(&rig, &mut stage);
    pictures(&rig, &mut stage, "queries-import", false);
}

#[test]
fn saved_queries_of_a_file_are_brought_in_with_the_keyboard_after_a_choice() {
    covers!(UI: "UX-121", "UX-044");
    let rig = stocked();
    let mut stage = building(&rig);
    importing(&rig, &mut stage);
    assert_eq!(
        dialog(&mut stage).as_deref(),
        Some("Import 2 saved queries from team.json?")
    );
    for setup in windows(&[Pointer::Fine]) {
        rig.adapt(&mut stage, setup);
        rig.settle(&mut stage);
        is_sound("importing", setup, &mut stage);
        is_walked("importing", setup.width, &mut stage);
    }
    assert!(last(&mut stage, "Button", "Import").disabled);
    rig.click(&mut stage, "RadioButton", "Add as a copy");
    rig.click(&mut stage, "RadioButton", "Shop, second · Staging");
    Rig::comes(&mut stage, "Import");
    let import = last(&mut stage, "Button", "Import");
    assert!(!import.disabled);
    stage.click(&import);
    rig.settle(&mut stage);
    assert_eq!(dialog(&mut stage), None);
    assert_eq!(kept(&rig).len(), 4);
    assert!(stage.tree().focused().is_some());
}

/// Each of many connections that could be several can be chosen, a page at a time, and what is new
/// in the file says what becomes of it.
#[test]
fn a_file_asks_about_every_connection_and_says_what_is_added() {
    covers!(UI: "UX-121");
    let rig = stocked();
    rig.add_token("Shop, second");
    let mut stage = building(&rig);
    let query = serde_json::json!({
        "firecraft": "query", "formatVersion": 1, "parent": "",
        "structuredQuery": {"from": [{"collectionId": "users"}]},
    });
    let entry = |at: usize| {
        serde_json::json!({
            "id": format!("33333333-3333-4333-8333-{at:012}"), "name": format!("Query {at:02}"),
            "scope": {"databases": [{"database": "(default)", "connection": {
                "id": format!("99999999-9999-4999-8999-{at:012}"),
                "projectId": "demo-project", "destination": "project"}}]},
            "query": query.to_string(),
        })
    };
    let entries: Vec<_> = (0..12).map(entry).collect();
    let file = serde_json::json!({
        "firecraft": "settings", "formatVersion": 2, "savedQueries": entries,
    });
    let source = FakeFileSource::new("team.json", file.to_string().into_bytes());
    rig.picker.choose_files(vec![source]);
    in_menu(&rig, &mut stage, "Import saved queries from a file…");
    assert!(says(&mut stage, "Is added"));
    assert!(says(&mut stage, "1 to 10 of 12"));
    assert!(says(&mut stage, "12 databases or connections"));
    let asked = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        tree.all("RadioButton")
            .filter(|it| it.name == "None of them for now")
            .count()
    };
    assert_eq!(asked(&mut stage), 10);
    pictures(&rig, &mut stage, "queries-import-many", false);
    rig.adapt(&mut stage, crate::rig::window(1_280.0, 4_000.0));
    rig.click(&mut stage, "Button", "Next connections");
    assert_eq!(asked(&mut stage), 2);
    assert!(stage.tree().focused().is_some());
    assert!(last(&mut stage, "Button", "Next connections").disabled);
    let choice = last(&mut stage, "RadioButton", "Shop, second · Staging");
    stage.click(&choice);
    rig.settle(&mut stage);
    assert!(says(&mut stage, "11 databases or connections"));
    Rig::comes(&mut stage, "Import");
    let import = last(&mut stage, "Button", "Import");
    stage.click(&import);
    rig.settle(&mut stage);
    assert_eq!(dialog(&mut stage), None);
    assert_eq!(kept(&rig).len(), 12);
}
