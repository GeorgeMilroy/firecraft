//! The navigator: the databases, their marks, and what it lists below them.

use super::*;

/// Chooses `entry` in the menu of the item `name`.
fn of(name: &'static str, entry: &'static str) -> impl Fn(&mut Walk) {
    move |w| {
        w.item(name);
        w.menu("shift-f10", entry);
    }
}

fn unfolds(name: &'static str) -> impl Fn(&mut Walk) {
    move |w| {
        w.item(name);
        w.press("right");
    }
}

#[test]
fn what_the_navigator_holds() {
    covers!(UI: "PRD-010", "UX-121", "FS-001", "FS-005", "SEC-110", "CON-042");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "tree");
    let w = &mut walk;
    w.opens("Shop, live");
    w.button("Open Firestore");
    w.does(
        "Reading::OpenTyped",
        |w| {
            w.item("Open a database by its ID");
            w.press("enter");
            w.tab_to("TextInput", "Database ID");
            w.types("archive");
            w.press("enter");
        },
        there("Tab", "archive"),
    );
    let marked = |w: &mut Walk| {
        w.stage
            .node("TreeItem", "archive")
            .description
            .contains("ead-only")
    };
    w.does("MarkDeed::Mark", of("archive", "Mark as read-only"), marked);
    w.item("archive");
    w.asks(
        "MarkDeed::Unmark",
        of("archive", "Remove the read-only mark…"),
        button("Remove the mark"),
        move |w| !marked(w),
    );
    let off = of("archive", "Take off the list");
    w.does("MarkDeed::Remove", off, gone("TreeItem", "archive"));
    w.does(
        "Reading::Toggle",
        unfolds("(default)"),
        there("TreeItem", "orders"),
    );
    w.does(
        "Reading::Open",
        |w| {
            w.item("teams");
            w.press("enter");
        },
        there("Tab", "teams"),
    );
    let tabs = |w: &mut Walk| w.stage.tree().all("Tab").count();
    let before = tabs(w);
    let two = move |w: &mut Walk| tabs(w) > before;
    w.does(
        "Reading::OpenInNewTab",
        of("users", "Open in a new tab"),
        two,
    );
    unfolds("orders")(w);
    let more = |w: &mut Walk| {
        w.item("Load more");
        w.press("enter");
    };
    w.does("Reading::More", more, there("TreeItem", "0050"));
    w.item("orders");
    w.press("left");
    w.rig.network.gate.hold();
    unfolds("users")(w);
    w.does(
        "Reading::StopListing",
        of("users", "Stop loading"),
        gone("TreeItem", "Loading"),
    );
    w.rig.network.gate.release();
    let again = |w: &mut Walk| {
        w.item("Try again");
        w.press("enter");
    };
    w.does("Reading::ListAgain", again, there("TreeItem", "ada"));
    let sent = |w: &mut Walk| w.rig.network.sent().len();
    let before = sent(w);
    w.does(
        "Reading::ListDatabases",
        |w| {
            w.item("Open a database by its ID");
            w.press("enter");
            w.button("List the databases again");
        },
        move |w| sent(w) > before,
    );
    walk.end();
}
