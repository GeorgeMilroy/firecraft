//! A document that is edited, and what became of a save.

use firecraft_ports::fakes::FakeFileSink;
use firecraft_testkit::documents::Mood;
use serde_json::json;

use super::*;
use crate::editing::{held, others_set, wait};

impl Walk<'_> {
    /// Goes to the value of the field `name` and types `text` there.
    fn value(&mut self, name: &str, text: &str) {
        for _ in 0..MOST_KEYS {
            let tree = self.stage.tree();
            let (now, group) = (tree.focused(), tree.find("Group", name));
            if let (Some(now), Some(group)) = (now, group)
                && now.name == "Value"
                && tree.is_inside(now, group)
            {
                self.types(text);
                return;
            }
            self.stage.step("tab");
        }
        panic!("{}: Tab does not reach the value of {name}", self.step);
    }

    /// The age of `ada` on the server.
    fn age(&self) -> serde_json::Value {
        let held = held(self.rig, "users/ada").expect("ada is there");
        let age = held.pointer("/age/integerValue");
        age.expect("it has an age").clone()
    }
}

/// Chooses `entry` in the menu of the row of `ada`.
fn of_ada(entry: &'static str) -> impl Fn(&mut Walk) {
    move |w| {
        w.row("ada");
        w.menu("shift-f10", entry);
    }
}

#[test]
fn a_document_is_edited() {
    covers!(UI: "PRD-010", "UX-121", "FS-088", "UX-114");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "writes");
    let w = &mut walk;
    w.collection("users");
    let edits = there("Toolbar", "Editing ada");
    let edit = of_ada("Edit the document");
    w.does("WriteDeed::Edit", &edit, &edits);
    let close = button("Close the editor");
    w.does("WriteDeed::Discard", close, |w| !edits(w));
    // What was typed is let go only once that is said.
    edit(w);
    w.value("age", "37");
    w.button("Discard…");
    w.button("Discard the changes");
    assert!(!edits(w));
    edit(w);
    w.value("age", "37");
    w.does("WriteDeed::Review", press("secondary-s"), asks());
    w.does("WriteDeed::Answer", button("Save"), |w| w.age() == "37");
    let (sink, saved) = FakeFileSink::new();
    w.rig.picker.choose_save(Some(sink));
    let to_file = of_ada("Save the document to a file…");
    w.does("Reading::DocumentFile", to_file, move |_| {
        saved.get().is_some()
    });

    // Others changed it meanwhile.
    edit(w);
    w.value("age", "38");
    let theirs = json!({"age": {"integerValue": "50"}});
    others_set(w.rig, "users/ada", &theirs);
    w.press("secondary-s");
    w.button("Save");
    w.press("escape");
    let decide = button("Compare and decide");
    w.does("WriteDeed::Resolve", decide, asks());
    w.button("Overwrite with mine");
    w.button("Overwrite");
    assert_eq!(w.age(), "38");

    // The answer to a save was lost.
    edit(w);
    w.value("age", "39");
    w.rig.network.loses_the_next_commit(true);
    w.press("secondary-s");
    w.button("Save");
    wait(w.rig, &mut w.stage);
    w.rig
        .network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    let finds = button("Read it to find out");
    let known = gone("Button", "Read it to find out");
    w.does("WriteDeed::Check", finds, known);
    walk.end();
}
