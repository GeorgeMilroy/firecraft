//! The theme, the density and the scale: that they follow the system or the user's choice at
//! once, and that nothing the user has open is lost by it.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::{Mode, Theme};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::editing::{editing, is_unsaved, part, types};
use crate::firestore::{collection, stocked};
use crate::pictures::{first, furnished};
use crate::rig::{Rig, window};
use crate::say::has;

pub fn mode(stage: &mut Stage<AppView>) -> Mode {
    stage.change(|_, _, cx| Theme::of(cx).mode)
}

pub fn system(stage: &mut Stage<AppView>, mode: Mode) {
    stage.change(|view, _, cx| view.set_system_mode(mode, cx));
}

#[test]
fn the_theme_follows_the_system_until_one_is_chosen() {
    covers!(UI: "UX-060", "PRD-008");
    let rig = furnished();
    assert_eq!(rig.setting("appearance.theme"), "system", "the default");
    let mut stage = rig.mount(first());
    for now in [Mode::Dark, Mode::Light, Mode::Dark] {
        system(&mut stage, now);
        assert_eq!(mode(&mut stage), now, "it follows while it runs");
    }
    rig.press(&mut stage, "secondary-,");
    for (choice, chosen) in [("Light", Mode::Light), ("Dark", Mode::Dark)] {
        rig.click(&mut stage, "RadioButton", choice);
        for now in [Mode::Dark, Mode::Light] {
            system(&mut stage, now);
            assert_eq!(mode(&mut stage), chosen, "{choice} on a {now:?} system");
        }
    }
    rig.click(&mut stage, "RadioButton", "System");
    assert_eq!(mode(&mut stage), Mode::Light, "the system's again");
}

#[test]
fn a_change_of_theme_density_or_scale_takes_effect_at_once_and_loses_nothing() {
    covers!(UI: "UX-061");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "age", "Value", "37");
    // A row of the table beside the editor.
    let height = |stage: &mut Stage<AppView>| stage.tree().starting("GridCell", "ada").height();
    let focus = stage.tree().focused().unwrap().id.clone();
    let before = height(&mut stage);
    let mut last = before;
    for (key, value) in [
        ("appearance.theme", serde_json::json!("dark")),
        ("appearance.density", serde_json::json!("compact")),
        ("appearance.scale_percent", serde_json::json!(150)),
    ] {
        rig.set(key, value);
        rig.settle(&mut stage);
        let field = part(&mut stage, "age", "TextInput", "Value");
        assert_eq!(field.value, "37", "{key}");
        assert_eq!(stage.tree().focused().unwrap().id, focus, "{key}");
        assert!(is_unsaved(&mut stage, "users"), "{key}");
        let now = height(&mut stage);
        match key {
            "appearance.theme" => assert_eq!(mode(&mut stage), Mode::Dark),
            "appearance.density" => assert!(now < last, "{now} is not lower than {last}"),
            _ => assert!(now > last, "{now} is not higher than {last}"),
        }
        last = now;
    }
    // What is typed next goes where it went before.
    stage.enter("8");
    rig.settle(&mut stage);
    let field = part(&mut stage, "age", "TextInput", "Value");
    assert_eq!(field.value, "378");
}

/// The names of everything that can be used.
fn controls(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let used = tree.nodes.iter().filter(|node| node.takes_focus());
    let mut names: Vec<String> = used
        .filter(|node| node.role != "ScrollBar")
        .map(|node| format!("{} {}", node.role, node.name))
        .collect();
    names.sort();
    names
}

/// The same layout at another scale offers the same, with nothing over another thing and nothing
/// cut off.
#[test]
fn no_scale_takes_a_control_away_or_lets_anything_overlap_or_be_cut() {
    covers!(UI: "UX-124");
    for width in [360.0, 800.0, 1_280.0] {
        let screens = |percent: u8| -> Vec<Vec<String>> {
            let rig: Rig = stocked();
            rig.set("appearance.scale_percent", percent);
            let scale = f32::from(percent) / 100.0;
            // High enough that nothing has to be scrolled to.
            let own = window(width * scale, 4_400.0 * scale);
            let mut screens = Vec::new();
            let mut looks = |stage: &mut Stage<AppView>| {
                let wrong = stage.tree().misplaced(width * scale, 4_400.0 * scale);
                assert_eq!(wrong, Vec::<String>::new(), "{width} at {percent}%");
                screens.push(controls(stage));
            };
            let mut stage = rig.mount(own);
            looks(&mut stage);
            rig.press(&mut stage, "secondary-,");
            looks(&mut stage);
            rig.press(&mut stage, "secondary-h");
            if !has(&mut stage, "Heading", "Projects") {
                rig.click(&mut stage, "Button", "Home");
            }
            // The navigator, which is not beside the content of a narrow window, leads there.
            rig.adapt(&mut stage, window(1_280.0 * scale, 4_400.0 * scale));
            collection(&rig, &mut stage, "users");
            rig.adapt(&mut stage, own);
            looks(&mut stage);
            assert_eq!(stage.tree().problems(), Vec::<String>::new());
            screens
        };
        let usual = screens(100);
        assert!(usual.iter().all(|names| names.len() > 5), "{usual:#?}");
        for percent in [80, 200] {
            assert_eq!(screens(percent), usual, "{width} at {percent}%");
        }
    }
}
