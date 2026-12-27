//! Reading a collection in its tab.

use firecraft_testkit::documents::Mood;

use super::*;

#[test]
fn a_collection_is_read_in_its_tab() {
    covers!(UI: "PRD-010", "UX-121", "FS-009", "FS-051");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "reading");
    let w = &mut walk;
    w.collection("orders");
    w.does(
        "Reading::MoreInTab",
        button("Load more"),
        status("100 documents"),
    );
    w.does(
        "Reading::PreviousInTab",
        button("Previous"),
        status("50 documents"),
    );
    w.does(
        "Reading::ShowMissing",
        palette("Show paths without documents"),
        status("50 documents loaded, more exist"),
    );
    w.does(
        "Reading::CountShown",
        palette("Count the documents"),
        status("Count 130"),
    );
    let hides = gone("Group", "Totals");
    w.does("Reading::HideTotals", button("Hide the totals"), hides);
    w.does(
        "Reading::Clear",
        button("Clear results"),
        there("Heading", "Not loaded"),
    );
    let refused = there("Button", "Try again");
    w.rig
        .network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    w.does("Reading::Load", button("Load"), &refused);
    w.rig
        .network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    w.does(
        "Reading::Again",
        button("Try again"),
        status("50 documents"),
    );
    w.rig
        .network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    w.does("Reading::Refresh", button("Refresh"), &refused);
    w.rig
        .network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    w.rig.network.gate.hold();
    w.button("Refresh");
    w.does(
        "Reading::Stop",
        button("Stop"),
        told_of("Reading was stopped"),
    );
    w.rig.network.gate.release();
    w.does(
        "Reading::Back",
        press("alt-left"),
        there("Heading", "(default)"),
    );
    w.does(
        "Reading::Forward",
        press("alt-right"),
        there("Heading", "orders"),
    );
    w.item("orders");
    let count = |w: &mut Walk| w.menu("shift-f10", "Count the documents");
    w.does("Reading::Count", count, told_of("Documents in orders: 130"));
    w.rig.network.gate.hold();
    w.item("teams");
    w.menu("shift-f10", "Count the documents");
    w.item("teams");
    let stop = |w: &mut Walk| w.menu("shift-f10", "Stop counting");
    w.does("Reading::StopCounting", stop, |w| !w.says("Counting"));
    w.rig.network.gate.release();
    w.item("users");
    w.press("enter");
    w.row("ada");
    let peek = |w: &mut Walk| w.menu("shift-f10", "Peek at the document");
    w.asks("Reading::Peek", peek, |_| (), told_of("newsletter"));
    w.does("Reading::ClosePeek", button("Close"), |w| {
        dialog(&w.stage.tree()).is_none()
    });
    peek(w);
    w.does(
        "Reading::OpenPeeked",
        button("Open in tab"),
        there("Heading", "ada"),
    );
    w.does(
        "Reading::List",
        button("List subcollections"),
        there("Button", "Collection orders"),
    );
    w.does(
        "Reading::OpenGroup",
        |w: &mut Walk| {
            w.item("orders");
            w.menu("shift-f10", "Query the collection group with this ID");
        },
        |w| w.has("CheckBox", "Every collection named orders"),
    );
    walk.end();
}
