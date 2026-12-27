//! The tree of a collection, with what is below its documents.

use super::*;
use crate::below::{deep, tree};

#[test]
fn what_is_below_a_document() {
    covers!(UI: "PRD-010", "UX-121", "UX-110", "UX-208");
    let rig = deep();
    rig.set("behavior.expand_all_requests", 3);
    let mut walk = Walk::over(&rig, tree(&rig), "below");
    let w = &mut walk;
    w.row("ada");
    w.press("right");
    let load = |w: &mut Walk| {
        w.goes_to("down", "GridCell", "Collections");
        w.press("enter");
    };
    w.does("TreeDeed::Load", load, there("GridCell", "orders"));
    w.row("ada");
    let asks = there("Dialog", "Load everything below it?");
    let all = |w: &mut Walk| w.menu("shift-f10", "Expand all");
    w.does("TreeDeed::ExpandAll", all, asks);
    w.rig.network.gate.hold();
    let runs = told_of("Expanding: request");
    w.does("TreeDeed::GoOn", button("Load"), runs);
    w.does(
        "TreeDeed::Stop",
        button("Stop"),
        told_of("Loading was stopped"),
    );
    w.rig.network.gate.release();
    walk.end();
}
