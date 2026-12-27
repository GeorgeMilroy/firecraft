//! The panels of a collection. Nothing offers them yet, so that the tab is given them.

use super::*;
use crate::below::deep;

#[test]
fn what_the_panels_ask_for() {
    covers!(UI: "PRD-010", "UX-121");
    let rig = deep();
    let mut walk = Walk::begin(&rig, "panels");
    let w = &mut walk;
    w.collection("users");
    w.stage
        .change(|view, window, cx| view.show_panels(window, cx));
    w.rig.settle(&mut w.stage);
    let opens = |w: &mut Walk| {
        w.goes("tab", "the lines", |it| it.role == "GridCell");
        w.goes_to("down", "GridCell", "ada");
        w.press("right");
    };
    w.does("Reading::Panel", opens, there("GridCell", "orders"));
    walk.end();
}
