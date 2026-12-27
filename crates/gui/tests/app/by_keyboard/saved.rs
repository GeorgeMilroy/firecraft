//! Saved queries: their names, folders and files.

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeFileSink, FakeFileSource, FakeKvStore};

use super::*;

fn of(name: &'static str, entry: &'static str) -> impl Fn(&mut Walk) {
    move |w| {
        w.item(name);
        w.menu("shift-f10", entry);
    }
}

/// Types `text` as the name and confirms it.
fn names(open: impl Fn(&mut Walk), text: &'static str) -> impl Fn(&mut Walk) {
    move |w| {
        open(w);
        w.types(text);
        w.press("enter");
    }
}

#[test]
fn saved_queries_are_named_opened_and_taken_away() {
    covers!(UI: "PRD-010", "UX-121", "FS-056", "FS-210");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "saved");
    let w = &mut walk;
    w.collection("users");
    w.button("Query");
    w.does("Naming::Written", button("Save"), asks());
    w.does("Reading::StopSaving", press("escape"), |w| !asks()(w));
    let mine = there("TreeItem", "Mine");
    w.does("Reading::Save", names(button("Save"), "Mine"), &mine);
    w.tab_to("TextInput", "Limit");
    w.types("3");
    let saved = told_of("The changes were saved.");
    w.does("LibraryDeed::SaveChanges", button("Save"), saved);
    w.tab_to("TextInput", "Limit");
    w.types("4");
    let count = |w: &mut Walk| w.stage.tree().all("TreeItem").count();
    w.does("Naming::Rename", of("Mine", "Rename or move"), asks());
    w.types("Older");
    w.press("enter");
    let copies = names(of("Older", "Duplicate"), "Copy");
    w.does("Naming::Copy", copies, there("TreeItem", "Copy"));
    w.does("Doomed::Saved", of("Copy", "Delete"), asks());
    let removed = gone("TreeItem", "Copy");
    w.does("Reading::Delete", button("Delete the query"), removed);
    w.does("Reading::PeekSaved", of("Older", "Peek"), asks());
    w.press("escape");
    let two = status("3 documents");
    w.does("LibraryDeed::OpenSaved", of("Older", "Run"), two);
    let before = count(w);
    let now = menu("Actions for the query", "Save current query");
    w.button("Clear");
    w.does("LibraryDeed::SaveNow", now, move |w| count(w) > before);
    let (sink, written) = FakeFileSink::new();
    w.rig.picker.choose_save(Some(sink));
    let file = written.clone();
    w.does(
        "LibraryDeed::SaveToFile",
        of("Older", "Export to a file…"),
        move |_| file.get().is_some(),
    );
    let bytes = written.get().expect("the file was written");
    let file = FakeFileSource::new("mine.json", bytes);
    w.rig.picker.choose_files(vec![file]);
    let opens = |w: &mut Walk| {
        w.tab_to("Button", "Actions for the query");
        w.menu("enter", "Saved queries");
        w.goes_to("down", "MenuItem", "Import saved queries from a file…");
        w.press("enter");
    };
    w.does("LibraryDeed::OpenFromFile", opens, asks());
    let brings = |w: &mut Walk| {
        w.tab_to("RadioButton", "");
        w.goes_to("down", "RadioButton", "Add as a copy");
        w.press("space");
        w.button("Import");
    };
    w.does("Reading::Import", brings, |w| !asks()(w));
    walk.end();
}

/// The menu of the run that is in the history.
const RUN: &str = "Actions for The whole collection";

#[test]
fn folders_and_the_history() {
    covers!(UI: "PRD-010", "UX-121", "FS-055", "FS-056");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "history");
    let w = &mut walk;
    w.collection("users");
    w.button("Query");
    w.button("Save");
    w.types("Mine");
    w.tab_to("TextInput", "Folder");
    w.types("Work");
    w.press("enter");
    let fold = |w: &mut Walk| {
        w.item("Work");
        w.press("left");
    };
    w.does("LibraryDeed::Fold", fold, gone("TreeItem", "Mine"));
    let rename = names(of("Work", "Rename or move the folder"), "Play");
    w.does("Naming::Folder", rename, there("TreeItem", "Play"));
    w.does("Doomed::Folder", of("Play", "Delete the folder"), asks());
    w.press("escape");
    w.button("Run");
    let history = |w: &mut Walk| {
        w.goes("tab", "the ways of a query", |it| {
            matches!(it.name.as_str(), "Builder" | "JSON")
        });
        w.goes_to("right", "RadioButton", "History");
        w.rig.settle(&mut w.stage);
    };
    let error = Error::new(Category::Internal, error_code!("test.unreadable"));
    w.rig.saved.kv.faults().fail_next(FakeKvStore::SCAN, error);
    history(w);
    w.does(
        "LibraryDeed::ReadAgain",
        button("Try again"),
        gone("Button", "Try again"),
    );
    w.does("Naming::Run", menu(RUN, "Save as a query"), asks());
    w.press("escape");
    w.does("Doomed::Run", menu(RUN, "Delete from the history"), asks());
    w.press("escape");
    let clear = "Clear the history of every connection";
    let clears = menu("Clear the history", clear);
    w.does("Doomed::History", clears, asks());
    w.press("escape");
    let builder = there("Button", "Actions for the query");
    let opens = menu(RUN, "Open in the builder");
    w.does("LibraryDeed::OpenRun", opens, builder);
    walk.end();
}
