//! What the application does while nobody does anything: it draws nothing, and it leaves the
//! clipboard alone.

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::appearance::Motion;

use crate::editing::editing;
use crate::firestore::{collection, stocked};
use crate::pictures::{first, furnished};
use crate::rig::{Rig, window};
use crate::settings::SECTIONS;

/// The frames of `seconds` in which neither the user nor the engine has anything to do.
fn frames(rig: &Rig, stage: &mut Stage<AppView>, seconds: u32) -> usize {
    // What came before is over: a hover, a message that goes away, a pause in typing.
    stage.wait(Duration::from_secs(30));
    rig.settle(stage);
    (0..seconds)
        .map(|_| stage.wait(Duration::from_secs(1)))
        .sum()
}

#[test]
fn no_screen_is_drawn_again_while_nothing_happens() {
    covers!(UI: "ARC-043", "ARC-062");
    for motion in [Motion::Reduced, Motion::Full] {
        let mut rig = stocked();
        rig.system.motion = Some(motion);
        let mut setup = first();
        if motion == Motion::Full {
            setup = setup.moving();
        }
        let mut stage = rig.mount(setup);
        assert_eq!(frames(&rig, &mut stage, 60), 0, "Home, {motion:?}");
        rig.press(&mut stage, "secondary-,");
        assert_eq!(frames(&rig, &mut stage, 60), 0, "Settings, {motion:?}");
        rig.click(&mut stage, "Button", "Home");
        collection(&rig, &mut stage, "users");
        for view in ["Table", "Tree", "JSON", "Panels"] {
            rig.click(&mut stage, "RadioButton", view);
            assert_eq!(frames(&rig, &mut stage, 60), 0, "{view}, {motion:?}");
        }
        rig.press(&mut stage, "secondary-k");
        assert_eq!(frames(&rig, &mut stage, 60), 0, "palette, {motion:?}");
    }
    for width in [360.0, 800.0] {
        let rig = stocked();
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "users");
        rig.adapt(&mut stage, window(width, 800.0));
        assert_eq!(frames(&rig, &mut stage, 60), 0, "a collection, {width}");
        rig.press(&mut stage, "secondary-b");
        assert_eq!(frames(&rig, &mut stage, 60), 0, "the navigator, {width}");
        rig.press(&mut stage, "secondary-,");
        assert_eq!(frames(&rig, &mut stage, 60), 0, "Settings, {width}");
    }
    // A field that is typed in, whose caret does not blink.
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    crate::editing::types(&rig, &mut stage, "age", "Value", "37");
    assert_eq!(frames(&rig, &mut stage, 60), 0, "an edit");
}

/// While something runs its progress moves, unless the user wants no motion; once it ended, the
/// window rests again.
#[test]
fn a_window_is_drawn_while_something_moves_and_rests_after_it() {
    covers!(UI: "ARC-043", "ARC-062", "UX-125");
    for motion in [Motion::Reduced, Motion::Full] {
        let mut rig = stocked();
        rig.system.motion = Some(motion);
        let mut setup = first();
        if motion == Motion::Full {
            setup = setup.moving();
        }
        let mut stage = rig.mount(setup);
        collection(&rig, &mut stage, "users");
        rig.network.gate.hold();
        rig.click(&mut stage, "Button", "Refresh");
        let drawn = frames(&rig, &mut stage, 2);
        assert_eq!(drawn > 0, motion == Motion::Full, "{motion:?}: {drawn}");
        rig.network.gate.release();
        rig.settle(&mut stage);
        assert_eq!(frames(&rig, &mut stage, 60), 0, "{motion:?}");
    }
}

#[test]
fn nothing_but_a_copy_writes_the_clipboard() {
    covers!(UI: "SEC-033");
    let rig = stocked();
    let mut stage = rig.mount(first());
    stage.set_clipboard("the user's");
    collection(&rig, &mut stage, "users");
    let document = stage.tree().starting("GridCell", "ada");
    stage.click(&document);
    for keys in ["enter", "secondary-k", "escape", "secondary-,"] {
        rig.press(&mut stage, keys);
        stage.wait(Duration::from_secs(2));
        assert_eq!(stage.clipboard().as_deref(), Some("the user's"), "{keys}");
    }
}

/// The same of Home, with what it lists, and of every section of Settings.
#[test]
fn neither_home_nor_settings_writes_the_clipboard() {
    covers!(UI: "SEC-033");
    let rig = furnished();
    let mut stage = rig.mount(first());
    stage.set_clipboard("the user's");
    let rests = |stage: &mut Stage<AppView>, what: &str| {
        for _ in 0..3 {
            stage.change(|_, _, cx| cx.notify());
            rig.settle(stage);
            stage.wait(Duration::from_secs(2));
        }
        assert_eq!(stage.clipboard().as_deref(), Some("the user's"), "{what}");
    };
    rests(&mut stage, "Home");
    rig.press(&mut stage, "secondary-,");
    for section in SECTIONS {
        rig.click(&mut stage, "Button", section);
        rests(&mut stage, section);
    }
}
