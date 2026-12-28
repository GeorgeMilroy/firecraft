use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use firecraft_gui::components::toggle::{On, Toggle};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Setup;
use gpui::div;
use gpui::prelude::*;

use crate::scene;

#[test]
fn a_click_and_space_change_it_and_the_tree_says_so() {
    covers!(UI: "UX-081", "UX-083", "UX-121", "UX-126", "UX-129");
    let on = Rc::new(Cell::new(false));
    let state = on.clone();
    let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
        let set = |state: &Rc<Cell<bool>>| {
            let state = state.clone();
            move |on: bool, _: &mut gpui::Window, _: &mut gpui::App| state.set(on)
        };
        div()
            .child(Toggle::checkbox("wrap", "Wrap lines", state.get()).on_change(set(&state)))
            .child(Toggle::switch("live", "Listen for changes", state.get()).on_change(set(&state)))
            .child(Toggle::checkbox("some", "All fields", On::Partly))
            .child(
                Toggle::checkbox("off", "Follow links", false)
                    .disabled("There are none.")
                    .on_change(set(&state)),
            )
            .child(Toggle::checkbox("agree", "I understand", false).invalid("Confirm to go on."))
            .into_any_element()
    });
    let toggled = |stage: &mut firecraft_testkit::gui::Stage<_>| {
        let tree = stage.tree();
        [
            tree.get("CheckBox", "Wrap lines").toggled.clone().unwrap(),
            tree.get("Switch", "Listen for changes")
                .toggled
                .clone()
                .unwrap(),
        ]
    };
    assert_eq!(toggled(&mut stage), ["False", "False"]);
    stage.click_on("CheckBox", "Wrap lines");
    assert_eq!(toggled(&mut stage), ["True", "True"]);
    stage.press("tab space");
    assert_eq!(stage.tree().focused().unwrap().name, "Listen for changes");
    assert_eq!(toggled(&mut stage), ["False", "False"]);
    stage.click_on("CheckBox", "Follow links");
    assert!(!on.get());

    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    assert_eq!(
        tree.get("CheckBox", "All fields").toggled.as_deref(),
        Some("Mixed")
    );
    let agree = tree.get("CheckBox", "I understand");
    assert!(agree.invalid);
    assert_eq!(agree.description, "Confirm to go on.");
    let off = tree.get("CheckBox", "Follow links");
    assert!(off.disabled);
    assert_eq!(off.description, "There are none.");
    for node in &tree.nodes {
        assert!(node.height() >= 24.0 && node.width() >= 24.0, "{node}");
    }
}

/// A key that went down on another control, and repeats after the focus moved, was not pressed on
/// the one that has the focus when it is let go.
#[test]
fn a_key_that_went_down_elsewhere_changes_nothing() {
    covers!(UI: "UX-121");
    let on = Rc::new(Cell::new(0_i32));
    let state = on.clone();
    let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
        let state = state.clone();
        div()
            .child(Toggle::checkbox("wrap", "Wrap lines", false))
            .child(
                Toggle::checkbox("live", "Listen for changes", false)
                    .on_change(move |_, _, _| state.set(state.get().saturating_add(1))),
            )
            .into_any_element()
    });
    stage.press("tab");
    stage.hold("space");
    stage.change(|_, window, cx| window.focus_next(cx));
    assert_eq!(stage.tree().focused().unwrap().name, "Listen for changes");
    stage.repeat("space");
    stage.repeat("space");
    stage.let_go("space");
    assert_eq!(on.get(), 0);
    stage.advance(Duration::from_millis(600));
    stage.hold("space");
    stage.repeat("space");
    stage.let_go("space");
    assert_eq!(on.get(), 1, "one press changes it once");
}
