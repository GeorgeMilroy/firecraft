//! The panels of a collection.

use super::*;
use crate::below::deep;
use crate::panels::heads;
use crate::panels_offered::{is_active, windows};

#[test]
fn what_the_panels_ask_for() {
    covers!(UI: "PRD-010", "UX-121");
    let rig = deep();
    let mut walk = Walk::begin(&rig, "panels");
    let w = &mut walk;
    w.collection("users");
    w.goes("tab", "the views", |it| it.role == "RadioButton");
    w.goes_to("right", "RadioButton", "Panels");
    let opens = |w: &mut Walk| {
        w.goes("tab", "the lines", |it| it.role == "GridCell");
        w.goes_to("down", "GridCell", "ada");
        w.press("right");
    };
    w.does("Reading::Panel", opens, there("GridCell", "orders"));
    walk.end();
}

#[test]
fn the_keys_alone_go_from_the_menu_to_a_change_in_the_second_panel_and_its_undo() {
    covers!(UI: "UX-214", "UX-121");
    for setup in windows() {
        let rig = deep();
        let mut walk = Walk::begin(&rig, "panels");
        let w = &mut walk;
        w.collection("users");
        rig.adapt(&mut w.stage, setup);
        w.tab_to("Button", "Actions for users");
        w.press("enter");
        w.goes_to("down", "MenuItem", "View as");
        w.press("right");
        w.goes_to("down", "MenuItemRadio", "Panels");
        w.press("enter");
        w.goes("tab", "the lines", |it| it.role == "GridCell");
        w.goes_to("down", "GridCell", "ada");
        w.press("right");
        assert_eq!(heads(&mut w.stage).last().unwrap(), "ada");
        w.goes("shift-tab", "the views of the panel", |it| {
            it.name == "View the panel ada as, now List"
        });
        w.press("enter");
        w.goes_to("down", "MenuItemRadio", "Tree");
        w.press("enter");
        w.goes("tab", "the tree", |it| it.role == "GridCell");
        w.goes("down", "the field", |it| it.name.starts_with("active"));
        w.press("enter");
        w.goes_to("right", "RadioButton", "false");
        w.press("secondary-s");
        assert!(is_active(&rig), "nothing is written before the question");
        w.button("Save");
        assert!(!is_active(&rig), "{}", setup.width);
        w.palette("Undo last change");
        w.button("Undo the change");
        assert!(is_active(&rig), "{}", setup.width);
        assert_eq!(rig.network.commits(), 2);
        assert!(walk.faults.is_empty(), "{:#?}", walk.faults);
    }
}
