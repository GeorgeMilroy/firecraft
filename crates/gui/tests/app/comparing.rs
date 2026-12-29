//! Two versions compared by field and by line, side by side or one below the other (UX-114).

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::editing::{editing, types};
use crate::firestore::stocked;
use crate::pictures::pictures;
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};

/// The question about saving, with two fields of `ada` changed.
fn reviewed(rig: &Rig) -> Stage<AppView> {
    let mut stage = editing(rig, "ada");
    types(rig, &mut stage, "age", "Value", "37");
    types(rig, &mut stage, "name", "Value", "Ada Changed");
    rig.click(&mut stage, "Button", "Save…");
    stage
}

fn left_of(stage: &mut Stage<AppView>, role: &str, name: &str) -> f32 {
    stage.node(role, name).bounds.map_or(0.0, |[left, ..]| left)
}

#[test]
fn a_change_is_compared_line_by_line_and_side_by_side_as_the_user_chooses() {
    covers!(UI: "UX-114");
    let rig = stocked();
    let mut stage = reviewed(&rig);
    assert_says(&mut stage, "Changed: age");
    assert_eq!(
        stage.node("ListItem", "Changed: age").description,
        "As it was read: 36, Integer. Your version: 37, Integer"
    );
    rig.click(&mut stage, "RadioButton", "By line");
    // The text is what is written, with its numbers of lines and the lines around.
    assert_says(&mut stage, "Removed: line 12");
    assert_says(&mut stage, "Added: line 12");
    assert_says(&mut stage, "The same: line 13");
    assert!(!has(&mut stage, "ListItem", "The same: line 2"));
    assert_eq!(
        stage.node("ListItem", "Added: line 12").description,
        "\"age\": 37,"
    );
    let below = left_of(&mut stage, "ListItem", "Added: line 12");
    assert!((left_of(&mut stage, "ListItem", "Removed: line 12") - below).abs() < 1.0);
    rig.click(&mut stage, "Button", "Next difference");
    pictures(&rig, &mut stage, "compare-lines", true);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));

    rig.click(&mut stage, "RadioButton", "Side by side");
    let after = left_of(&mut stage, "ListItem", "Added: line 12");
    assert!(after > left_of(&mut stage, "ListItem", "Removed: line 12") + 100.0);
    pictures(&rig, &mut stage, "compare-lines-beside", false);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    rig.click(&mut stage, "RadioButton", "By field");
    assert_says(&mut stage, "Changed: name");
    pictures(&rig, &mut stage, "compare-fields-beside", true);

    // Where there is no room for two sides, they stand one below the other.
    rig.adapt(&mut stage, window(360.0, 800.0));
    assert!(!has(&mut stage, "RadioButton", "Side by side"));
    assert!(says(&mut stage, "Changed: age"));

    // The choice holds for the next comparison too.
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Save…");
    let node = stage.node("RadioButton", "Side by side");
    assert_eq!(node.toggled.as_deref(), Some("True"));
}

/// What the steps say, and whether it is announced.
fn step(stage: &mut Stage<AppView>, start: &str) -> (String, bool) {
    let tree = stage.tree();
    let mut nodes = tree.nodes.iter();
    let node = nodes.find(|node| node.name.starts_with(start));
    let node = node.unwrap_or_else(|| panic!("nothing says {start}"));
    (node.name.clone(), node.live.as_deref() == Some("Polite"))
}

#[test]
fn the_steps_go_round_and_say_which_difference_it_is() {
    covers!(UI: "UX-114", "UX-127", "UX-121");
    let rig = stocked();
    let mut stage = reviewed(&rig);
    // Nothing is announced before the user steps.
    let first = String::from("Difference 1 of 2: Changed: age");
    let second = String::from("Difference 2 of 2: Changed: name");
    assert_eq!(step(&mut stage, "Difference"), (first.clone(), false));
    rig.click(&mut stage, "Button", "Next difference");
    assert_eq!(step(&mut stage, "Difference"), (second.clone(), true));
    // The focus stays on the button, so that the keys go on: after the last comes the first.
    rig.press(&mut stage, "enter");
    assert_eq!(step(&mut stage, "Difference"), (first, true));
    rig.click(&mut stage, "Button", "Previous difference");
    assert_eq!(step(&mut stage, "Difference"), (second, true));
    rig.click(&mut stage, "RadioButton", "By line");
    let (said, _) = step(&mut stage, "Difference");
    assert!(said.contains("line "), "{said}");
}
