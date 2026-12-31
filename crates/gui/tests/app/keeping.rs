//! Settings of what a change does: above how many documents a change on Production asks, and
//! whether what a change replaces is kept, with what becomes of what is kept already.

use std::time::Duration;

use firecraft_engine::commands::activity::{List, ListParams};
use firecraft_engine::commands::data::{Clear, ClearParams, DataFamily, Summary, SummaryParams};
use firecraft_gui::app::AppView;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeFileSink, FakeFileSource, FakeKvStore};
use firecraft_ports::{PlatformKind, Table};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use serde_json::json;

use crate::activity::creates;
use crate::fields::is_disabled;
use crate::firestore::stocked;
use crate::pictures::pictures;
use crate::rig::{Rig, window};
use crate::say::{assert_says, fill, has, says};

const RECORDS: Table = Table::new("records");
const CAPTURE: &str = "Keep what a change replaces, for Undo";
const ASKS: &str = "Documents a change on Production may write before it asks";
const KEEP: &str = "Keep them until their entries expire";
const DELETE: &str = "Delete them at once";
const CHOOSE: &str = "Choose what becomes of what is kept already.";
const TWO: &str = "Of the changes made so far, 2 undo snapshots are kept on this device.";
const LOGGED: &str = "Every change is still written to the activity log";
const UNLOGGED: &str = "No document can be changed for now, whether this is on or off";

fn tall() -> Setup {
    window(1_280.0, 4_000.0)
}

fn opens(rig: &Rig, section: &str) -> Stage<AppView> {
    let mut stage = rig.mount(tall());
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", section);
    stage
}

/// A device where two changes are logged with what they replaced.
fn changed() -> Rig {
    let rig = stocked();
    creates(&rig, "gina", json!({}));
    creates(&rig, "hugo", json!({}));
    assert_eq!(snapshots(&rig), 2);
    rig
}

/// The same after a restart that finds `family` in a form this version refuses.
fn refusing(family: &str) -> Rig {
    let rig = changed();
    let pointer = format!("_meta/g1/current/{family}").into_bytes();
    rig.saved.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
    Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()))
}

fn snapshots(rig: &Rig) -> u64 {
    let summary = rig.call::<Summary>(SummaryParams {}).unwrap();
    let kept = summary.families.iter();
    kept.filter(|one| one.family == DataFamily::UndoSnapshots)
        .map(|one| one.records)
        .sum()
}

fn entries(rig: &Rig) -> usize {
    let listed = rig.call::<List>(ListParams::default()).unwrap();
    listed.entries.len()
}

fn turns(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Switch", CAPTURE);
}

fn no_dialog(stage: &mut Stage<AppView>) -> bool {
    let tree = stage.tree();
    tree.all("Dialog").chain(tree.all("AlertDialog")).count() == 0
}

#[test]
fn turning_off_what_undo_needs_asks_what_becomes_of_what_is_kept() {
    covers!(UI: "JOB-136", "SEC-131");
    let rig = changed();
    let mut stage = opens(&rig, "Data");
    turns(&rig, &mut stage);
    assert_says(&mut stage, &format!("{CAPTURE}: On to Off"));
    assert_says(&mut stage, "so no new change can be undone.");
    assert_says(&mut stage, TWO);
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    // Neither is chosen for the user, and Enter confirms nothing.
    assert!(is_disabled(&mut stage, "Change setting"));
    assert_says(&mut stage, CHOOSE);
    rig.press(&mut stage, "escape");
    assert!(no_dialog(&mut stage));
    assert_eq!(
        (rig.setting("undo.capture"), snapshots(&rig)),
        (json!(true), 2)
    );

    // What was chosen in a question that was left is not chosen in the next.
    turns(&rig, &mut stage);
    rig.click(&mut stage, "RadioButton", DELETE);
    rig.press(&mut stage, "escape");
    turns(&rig, &mut stage);
    assert!(is_disabled(&mut stage, "Change setting"));
    rig.click(&mut stage, "RadioButton", KEEP);
    assert_says(&mut stage, "can still be undone, until their entries");
    pictures(&rig, &mut stage, "keeping-stays", true);
    rig.adapt(&mut stage, tall());
    rig.click(&mut stage, "Button", "Change setting");
    assert!(no_dialog(&mut stage));
    assert_eq!(
        (rig.setting("undo.capture"), snapshots(&rig)),
        (json!(false), 2)
    );
    assert!(!says(&mut stage, "removed."));

    // On again: nothing is asked.
    turns(&rig, &mut stage);
    assert!(no_dialog(&mut stage));
    assert_eq!(rig.setting("undo.capture"), true);
}

#[test]
fn what_is_kept_is_deleted_at_once_only_when_that_was_chosen_and_the_setting_was_saved() {
    covers!(UI: "JOB-136", "UX-162", "UX-046");
    let rig = changed();
    let mut stage = opens(&rig, "Data");
    turns(&rig, &mut stage);
    rig.click(&mut stage, "RadioButton", DELETE);
    assert_says(&mut stage, "Every undo snapshot is removed");
    assert_says(&mut stage, "This cannot be undone.");
    pictures(&rig, &mut stage, "keeping-goes", false);
    rig.adapt(&mut stage, tall());
    assert_eq!(snapshots(&rig), 2, "nothing goes before it is confirmed");

    // The setting cannot be saved, so what undo still needs stays.
    // Everything after it could be: nothing but the refusal keeps them.
    let broken = Error::new(Category::Internal, error_code!("store.write_failed"));
    rig.saved.kv.faults().fail_next(FakeKvStore::WRITE, broken);
    rig.click(&mut stage, "Button", "Change and delete");
    assert!(no_dialog(&mut stage));
    assert_eq!(
        (rig.setting("undo.capture"), snapshots(&rig)),
        (json!(true), 2)
    );
}

#[test]
fn what_was_chosen_to_go_is_gone_and_its_entries_stay() {
    covers!(UI: "JOB-136");
    let rig = changed();
    let mut stage = opens(&rig, "Data");
    turns(&rig, &mut stage);
    rig.click(&mut stage, "RadioButton", DELETE);
    // The window looks at the engine while the setting is still on its way.
    rig.read(&mut stage);
    stage.click_on("Button", "Change and delete");
    rig.looks(&mut stage);
    assert_eq!(snapshots(&rig), 2);
    rig.settle(&mut stage);
    assert_eq!(
        (rig.setting("undo.capture"), snapshots(&rig)),
        (json!(false), 0)
    );
    assert_eq!(entries(&rig), 2);
    assert_says(&mut stage, "Undo snapshots: 2 saved entries removed.");
    rig.click(&mut stage, "Button", "Activity");
    assert!(has(&mut stage, "Grid", "Activity"));

    // With nothing kept there is nothing to choose.
    rig.set("undo.capture", true);
    let mut stage = opens(&rig, "Data");
    turns(&rig, &mut stage);
    assert_says(&mut stage, "Nothing is kept of the changes made so far.");
    assert!(!has(&mut stage, "RadioButton", DELETE));
    rig.click(&mut stage, "Button", "Change setting");
    assert_eq!(rig.setting("undo.capture"), false);
}

/// Exports the settings, turns the capture off in the file, and chooses it for an import.
fn imports_it_off(rig: &Rig, stage: &mut Stage<AppView>) {
    let (sink, contents) = FakeFileSink::new();
    rig.picker.choose_save(Some(sink));
    rig.click(stage, "Button", "Export settings");
    rig.click(stage, "Button", "Choose the file…");
    let file = String::from_utf8(contents.get().unwrap()).unwrap();
    let file = file.replace("\"undo.capture\": true", "\"undo.capture\": false");
    let source = FakeFileSource::new("laptop.json", file.into_bytes());
    rig.picker.choose_files(vec![source]);
    rig.click(stage, "Button", "Import settings");
    assert_says(stage, &format!("{CAPTURE}: On to Off"));
}

#[test]
fn an_import_that_turns_it_off_says_that_what_is_kept_stays() {
    covers!(UI: "JOB-136");
    let rig = changed();
    let mut stage = opens(&rig, "Data");
    imports_it_off(&rig, &mut stage);
    assert_says(&mut stage, "The undo snapshots kept already stay until");
}

/// Where they or the log are refused, it does not send the user to clear them where nothing can.
#[test]
fn an_import_that_turns_it_off_says_when_what_is_kept_cannot_be_cleared() {
    covers!(UI: "JOB-136", "LOC-023");
    for refused in ["activity", "undo_snapshots"] {
        let rig = refusing(refused);
        let mut stage = opens(&rig, "Data");
        imports_it_off(&rig, &mut stage);
        assert_says(
            &mut stage,
            "The undo snapshots kept already stay as they are",
        );
        assert_says(&mut stage, "it cannot clear them");
        assert!(!says(&mut stage, "Settings, Data clears them"), "{refused}");
    }
}

#[test]
fn when_a_change_on_production_asks_is_a_number_from_1_to_1000() {
    covers!(UI: "SEC-052", "UX-164", "SEC-131");
    let key = "safety.production_confirm_items";
    let rig = Rig::open();
    let mut stage = opens(&rig, "Safety");
    assert_eq!(stage.node("TextInput", ASKS).value, "25");
    for wrong in ["0", "1001", "many"] {
        fill(&rig, &mut stage, ASKS, wrong);
        rig.press(&mut stage, "enter");
        assert_says(&mut stage, "Enter a whole number from 1 to 1000.");
        assert_eq!(rig.setting(key), 25);
    }
    // Asking sooner protects more; asking later is confirmed.
    fill(&rig, &mut stage, ASKS, "3");
    rig.press(&mut stage, "enter");
    assert!(no_dialog(&mut stage));
    assert_eq!(rig.setting(key), 3);
    fill(&rig, &mut stage, ASKS, "1000");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, &format!("{ASKS}: 3 to 1000"));
    assert!(!has(&mut stage, "RadioButton", KEEP));
    assert_eq!(rig.setting(key), 3);
    rig.click(&mut stage, "Button", "Change setting");
    assert_eq!(rig.setting(key), 1_000);
    rig.click(
        &mut stage,
        "Button",
        "Reset when a change on Production asks",
    );
    assert_eq!(rig.setting(key), 25);
}

#[test]
fn the_question_is_answered_with_the_keyboard_and_goes_when_it_is_answered_elsewhere() {
    covers!(UI: "UX-121", "SEC-131", "JOB-136");
    let rig = changed();
    let mut stage = opens(&rig, "Data");
    turns(&rig, &mut stage);
    // Cleared by another window while the question is open: there is nothing left to delete, so
    // what is confirmed deletes nothing.
    rig.click(&mut stage, "RadioButton", DELETE);
    let family = DataFamily::UndoSnapshots;
    rig.call_confirming::<Clear>(ClearParams { family }, "undo_snapshots")
        .unwrap();
    rig.settle(&mut stage);
    assert_says(&mut stage, "Nothing is kept of the changes made so far.");
    // The choice that had the focus is gone, so the focus starts over.
    rig.press(&mut stage, "tab");
    rig.press(&mut stage, "tab");
    assert_eq!(stage.tree().focused().unwrap().name, "Change setting");
    rig.press(&mut stage, "enter");
    assert_eq!(rig.setting("undo.capture"), false);
    assert!(!says(&mut stage, "saved entries removed."));
}

/// While the log or its snapshots are refused, FireCraft can still be told to keep nothing more.
/// What is kept cannot be deleted then, and is not touched.
#[test]
fn it_is_turned_off_also_while_what_is_kept_is_not_read() {
    covers!(UI: "JOB-136", "LOC-023");
    for refused in ["activity", "undo_snapshots"] {
        let rig = refusing(refused);
        let kept = || {
            let mut entries = rig.saved.kv.entries(RECORDS);
            entries.retain(|(key, _)| {
                let key = String::from_utf8_lossy(key);
                key.contains("activity") || key.contains("undo_snapshots")
            });
            entries
        };
        let before = kept();
        assert!(before.len() > 4, "{refused}");
        let mut stage = opens(&rig, "Data");
        turns(&rig, &mut stage);
        // Without its log nothing is changed; without the snapshots alone, everything is (SEC-055).
        let (said, unsaid) = if refused == "activity" {
            (UNLOGGED, LOGGED)
        } else {
            (LOGGED, UNLOGGED)
        };
        assert_says(&mut stage, said);
        assert!(!says(&mut stage, unsaid), "{refused}");
        rig.click(&mut stage, "RadioButton", DELETE);
        assert_says(
            &mut stage,
            "it can neither delete the snapshots nor undo a change",
        );
        let confirm = stage.node("Button", "Change and delete");
        assert!(confirm.disabled, "{confirm}");
        assert!(
            confirm.description.contains("cannot delete them"),
            "{confirm}"
        );
        rig.click(&mut stage, "RadioButton", KEEP);
        assert!(!says(&mut stage, "can still be undone"));
        rig.click(&mut stage, "Button", "Change setting");
        assert!(no_dialog(&mut stage));
        assert_eq!(rig.setting("undo.capture"), false, "{refused}");
        assert_eq!(kept(), before, "{refused}");
        // A clean-up says what it leaves out, and the settings can be cleared.
        let left = if refused == "activity" {
            "as it is stored: Activity log, Undo snapshots."
        } else {
            "as it is stored: Undo snapshots. The entries of the activity log that belong to"
        };
        assert_says(&mut stage, left);
        rig.click(&mut stage, "Button", "Clear settings");
        rig.confirm(&mut stage);
        assert_eq!(rig.setting("undo.capture"), true, "{refused}");
        assert_eq!(kept(), before, "{refused}");
    }
}

/// Where a log is cleared beside its list, a refusal is said before anything is asked.
#[test]
fn a_log_that_is_not_read_says_why_it_is_not_cleared() {
    covers!(UI: "LOC-023", "LOC-042");
    for (refused, place) in [
        ("activity", "Activity"),
        ("undo_snapshots", "Activity"),
        ("usage_history", "Usage history"),
    ] {
        let rig = changed();
        rig.clock.advance(Duration::from_secs(120));
        let mut stage = rig.mount(tall());
        rig.settle(&mut stage);
        drop(stage);
        let pointer = format!("_meta/g1/current/{refused}").into_bytes();
        rig.saved.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
        let rig = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
        let before = rig.saved.kv.entries(RECORDS);
        let mut stage = rig.mount(tall());
        if place == "Activity" {
            rig.click(&mut stage, "Button", place);
        } else {
            rig.click(&mut stage, "Button", "Menu");
            rig.click(&mut stage, "MenuItem", place);
        }
        rig.click(&mut stage, "Button", "Clear…");
        assert_says(
            &mut stage,
            "This version does not read a part of your saved data",
        );
        assert!(!says(&mut stage, "This platform cannot do this"));
        let clear = format!(
            "Clear {}",
            if place == "Activity" {
                "activity log"
            } else {
                "usage history"
            }
        );
        let confirm = stage.node("Button", &clear);
        assert!(confirm.disabled, "{confirm}");
        assert!(
            confirm
                .description
                .starts_with("Nothing can be removed now"),
            "{confirm}"
        );
        assert_eq!(rig.saved.kv.entries(RECORDS), before, "{refused}");
    }
}
