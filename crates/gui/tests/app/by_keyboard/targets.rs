//! A query on several targets, and the questions before a large read.

use super::*;
use crate::several::{LIVE, LOCAL, peopled, saved_for_three};

#[test]
fn a_query_runs_on_several_targets() {
    covers!(UI: "PRD-010", "UX-121", "FS-211", "PRD-015");
    let rig = peopled();
    rig.set("behavior.firestore_page_size", 10);
    rig.set("safety.large_read_items", 1_000);
    rig.network.emulated(|firestore| {
        for at in 0..60 {
            let fields = serde_json::json!({"age": {"integerValue": "50"}});
            firestore.put("(default)", &format!("users/p{at:02}"), fields);
        }
    });
    saved_for_three(&rig);
    let mut walk = Walk::begin(&rig, "targets");
    let w = &mut walk;
    w.collection("users");
    let everywhere = |w: &mut Walk| {
        w.item("Everywhere");
        w.menu("shift-f10", "Run on its databases…");
    };
    w.does("LibraryDeed::RunOnScope", everywhere, asks());
    w.press("escape");
    w.button("Query");
    let where_to = menu("Actions for the query", "Run on several targets…");
    w.does("Reading::ChooseTargets", where_to, asks());
    let run = |w: &mut Walk| {
        w.tab_to("CheckBox", LOCAL);
        w.press("space");
        w.button("Run");
    };
    let result = there("List", "Targets");
    w.does("Reading::RunOnTargets", run, result);
    let further = move |w: &mut Walk| w.button(&format!("Load more from {LOCAL}"));
    let twenty = told_of("20 documents loaded");
    w.does("Reading::MoreOf", further, twenty);

    let after = |w: &mut Walk| {
        // The first cell of a row names its target.
        w.tab_to("GridCell", "");
        w.press("ctrl-home");
        w.press("right");
        w.goes_to("down", "GridCell", "ada");
        w.menu("shift-f10", "Start after this document");
    };
    w.does("Reading::StartAfter", after, there("Group", "Start"));
    // That is a query of one of them, in a tab of its own.
    w.press("secondary-w");

    // One whose connection cannot be read is left out, and read by itself once it can.
    w.stage
        .change(|view, _, cx| view.lose_connection("Shop, live", cx));
    w.rig.looks(&mut w.stage);
    w.rig.settle(&mut w.stage);
    w.button("Refresh");
    w.stage.change(|view, _, cx| view.close_connections(cx));
    w.rig.looks(&mut w.stage);
    w.rig.settle(&mut w.stage);
    let alone = move |w: &mut Walk| w.button(&format!("Read {LIVE}"));
    let read = told_of("2 of 2 targets read");
    w.does("Reading::ReadTarget", alone, read);

    w.rig.set("safety.large_read_items", 1);
    w.rig.settle(&mut w.stage);
    w.tab_to("Button", "Refresh");
    w.rig.network.forget_sent();
    w.asks(
        "Reading::Answer",
        button("Refresh"),
        button("Read on"),
        |w| !w.rig.network.sent().is_empty(),
    );
    walk.end();
}
