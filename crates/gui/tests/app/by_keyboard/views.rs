//! How a table is shown: its columns and the saved views.

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::FakeKvStore;

use super::*;

#[test]
fn the_columns_and_the_saved_views() {
    covers!(UI: "PRD-010", "UX-121", "UX-205", "UX-213");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "views");
    let w = &mut walk;
    w.collection("users");
    w.row("ada");
    let hide = |w: &mut Walk| {
        w.press("up");
        w.goes_to("right", "ColumnHeader", "active");
        w.menu("shift-f10", "Hide the column");
    };
    w.does("Reading::Arrange", hide, gone("ColumnHeader", "active"));
    let views = menu("Actions for users", "Saved views…");
    views(w);
    let save = |w: &mut Walk| {
        w.tab_to("TextInput", "Save this view as");
        w.types("Mine");
        w.press("enter");
    };
    w.does("ViewDeed::Save", save, there("Button", "Mine"));
    let rename = |w: &mut Walk| {
        w.button("Rename Mine");
        w.types("Older");
        w.press("enter");
    };
    w.does("ViewDeed::Rename", rename, there("Button", "Older"));
    let is_pressed = |name: &'static str| {
        move |w: &mut Walk| w.stage.node("Button", name).toggled.as_deref() == Some("True")
    };
    let star = "Open this collection path with Older";
    w.does("ViewDeed::Default", button(star), is_pressed(star));
    let usual = "No saved view";
    w.does("ViewDeed::Leave", button(usual), is_pressed(usual));
    w.does("ViewDeed::Apply", button("Older"), is_pressed("Older"));
    let asked = there("Button", "Delete the view");
    w.does("ViewDeed::AskDelete", button("Delete Older"), asked);
    let deleted = told_of("No view is saved");
    w.does("ViewDeed::Delete", button("Delete the view"), deleted);
    w.press("escape");
    w.item("teams");
    let broken = Error::new(Category::Internal, error_code!("store.read_failed"));
    rig.saved.kv.faults().fail_next(FakeKvStore::SCAN, broken);
    w.press("enter");
    menu("Actions for teams", "Saved views…")(w);
    let read = there("Button", "No saved view");
    w.does("ViewDeed::ReadAgain", button("Try again"), read);
    walk.end();
}
