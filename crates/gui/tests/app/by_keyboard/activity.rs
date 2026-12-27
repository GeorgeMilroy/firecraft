//! The log of the changes.

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::FakeKvStore;
use firecraft_testkit::documents::Mood;
use serde_json::json;

use super::*;
use crate::activity::creates;
use crate::changing::act;
use crate::editing::{beside, held, wait};

#[test]
fn the_log_of_the_changes() {
    covers!(UI: "PRD-010", "UX-121", "JOB-121", "JOB-131");
    let rig = stocked();
    for number in 0..100 {
        creates(&rig, &format!("n{number:03}"), json!({"age": 20}));
    }
    // One whose answer was lost.
    let mut stage = beside(&rig, "ada");
    act(&rig, &mut stage, "chidi", "Delete the document…");
    rig.network.loses_the_next_commit(false);
    rig.click(&mut stage, "Button", "Delete the document");
    wait(&rig, &mut stage);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    rig.adapt(&mut stage, first());

    let mut walk = Walk::over(&rig, stage, "activity");
    let w = &mut walk;
    // The notice about it offers to look it up as well.
    w.button("Dismiss");
    w.palette("Activity");
    let more = button("Show older changes");
    w.does(
        "ActivityDeed::More",
        more,
        gone("Button", "Show older changes"),
    );
    let failed = there("Heading", "No change fits");
    w.does("ActivityDeed::Filter", pick("Outcome", "Failed"), failed);
    w.button("Show all changes");
    let broken = Error::new(Category::Internal, error_code!("store.read_failed"));
    rig.saved.kv.faults().fail_next(FakeKvStore::SCAN, broken);
    w.does(
        "ActivityDeed::ReadAgain",
        button("Read the log again"),
        there("Button", "Try again"),
    );
    w.button("Try again");
    let show = |name: &'static str| {
        move |w: &mut Walk| {
            w.tab_to("GridCell", "");
            w.press("ctrl-home");
            w.press("right");
            w.press("right");
            w.goes("down", name, |it| it.name == name);
            w.press("enter");
        }
    };
    let created = there("Heading", "Create a document");
    w.does("ActivityDeed::Show", show("users/n099"), created);
    w.tab_to("Button", "Undo the change");
    w.asks(
        "ActivityDeed::Undo",
        button("Undo the change"),
        button("Undo"),
        |w| held(w.rig, "users/n099").is_none(),
    );
    let left = gone("Button", "Close the entry");
    w.does("ActivityDeed::Leave", button("Close the entry"), left);
    show("users/chidi")(w);
    w.does(
        "ActivityDeed::LookUp",
        button("Look it up"),
        told_of("It is as it was before the change"),
    );
    w.does("ActivityDeed::AskExport", button("Export…"), |w| {
        dialog(&w.stage.tree()).is_some()
    });
    walk.end();
}
