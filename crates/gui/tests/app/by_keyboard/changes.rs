//! Documents that are created and deleted, changed together, and what takes that back.

use super::*;
use crate::deciding::one_lost;
use crate::editing::held;

/// Chooses `entry` in the menu of the row of `name`.
fn of(name: &'static str, entry: &'static str) -> impl Fn(&mut Walk) {
    move |w| {
        w.row(name);
        w.menu("shift-f10", entry);
    }
}

/// Whether there is a document at `path` on the server.
fn stands(path: &'static str) -> impl Fn(&mut Walk) -> bool {
    move |w| held(w.rig, path).is_some()
}

#[test]
fn documents_are_created_and_deleted_and_come_back() {
    covers!(UI: "PRD-010", "UX-121", "FS-161", "FS-218", "FS-219", "FS-302", "UX-206");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "changes");
    let w = &mut walk;
    w.collection("users");
    w.does("WriteDeed::Create", button("Create a document"), asks());
    w.press("escape");
    let duplicate = of("ada", "Duplicate the document…");
    w.does("WriteDeed::Duplicate", duplicate, asks());
    w.press("escape");
    let collection = |w: &mut Walk| {
        w.item("(default)");
        w.menu("shift-f10", "Add a collection…");
    };
    w.does("WriteDeed::CreateNew", collection, asks());
    w.press("escape");
    let berto = stands("users/berto");
    let asked = there("AlertDialog", "Delete berto?");
    let delete = of("berto", "Delete the document…");
    w.does("WriteDeed::Delete", &delete, asked);
    w.press("escape");
    delete(w);
    w.button("Delete the document");
    assert!(!berto(w));
    let undo = |w: &mut Walk| {
        w.button("Undo");
        if asks()(w) {
            w.button("Undo");
        }
    };
    w.does("WriteDeed::Undo", undo, &berto);
    let field = |w: &mut Walk| {
        w.row("ada");
        w.press("up");
        w.goes_to("right", "ColumnHeader", "age");
        w.menu("shift-f10", "In the 7 loaded documents");
        w.goes_to("down", "MenuItem", "Remove this field…");
        w.press("enter");
    };
    w.does("WriteDeed::ChangeMany", field, asks());
    w.press("escape");
    let pastes = |w: &mut Walk| {
        w.row("ada");
        w.goes("right", "the age", |it| it.name == "36");
        w.stage.set_clipboard("37");
        w.menu("shift-f10", "Paste here…");
    };
    let shown = there("Dialog", "Paste into the table");
    w.does("WriteDeed::Paste", pastes, shown);
    w.press("escape");

    let lost = stocked();
    let mut walk = walk.goes_on(&lost, one_lost(&lost));
    let w = &mut walk;
    let deleted = told_of("1 document was deleted.");
    w.does("WriteDeed::LookUp", button("Look it up"), deleted);
    let last = palette("Undo last change");
    w.does(
        "WriteDeed::UndoLast",
        last,
        told_of("The change was undone."),
    );
    walk.end();
}
