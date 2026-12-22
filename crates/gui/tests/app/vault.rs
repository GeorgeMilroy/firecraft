//! The saved data of the web app: the unlock screen, the passphrase in Settings, and a tab that
//! saves nothing.

use firecraft_engine::StoreState;
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};

use crate::pictures::{first, pictures};
use crate::rig::{Rig, Saved, window};
use crate::say::{assert_says, enabled, everything, fill, has, says};
use crate::shell::{WIDTHS, is_sound, is_walked, windows};

pub const PASS: &str = "synthetic passphrase one";
const OTHER: &str = "synthetic passphrase two";

fn tall() -> Setup {
    window(1_280.0, 3_000.0)
}

pub fn web(saved: &Saved) -> Rig {
    Rig::over(PlatformKind::Web, Some(saved))
}

/// Settings, Data of a browser where the first start was left.
fn data(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(tall());
    if has(&mut stage, "Button", "Skip") {
        rig.click(&mut stage, "Button", "Skip");
    }
    rig.click(&mut stage, "Button", "Menu");
    rig.click(&mut stage, "MenuItem", "Settings");
    rig.click(&mut stage, "Button", "Data");
    stage
}

fn set(rig: &Rig, stage: &mut Stage<AppView>, passphrase: &str) {
    rig.click(stage, "Button", "Set a passphrase");
    fill(rig, stage, "New passphrase", passphrase);
    fill(rig, stage, "New passphrase again", passphrase);
    rig.confirm(stage);
    rig.derive(stage);
}

/// A browser whose saved data a passphrase protects, with compact density saved in it.
pub fn protected() -> Saved {
    let saved = Saved::in_browser();
    let rig = web(&saved);
    let mut stage = data(&rig);
    rig.set("appearance.density", "compact");
    set(&rig, &mut stage, PASS);
    assert_says(&mut stage, "The passphrase is set.");
    saved.after_restart()
}

pub fn unlock(rig: &Rig, stage: &mut Stage<AppView>, passphrase: &str) {
    fill(rig, stage, "Passphrase", passphrase);
    rig.click(stage, "Button", "Unlock");
    rig.derive(stage);
}

#[test]
fn a_locked_tab_shows_the_unlock_screen_and_nothing_else() {
    covers!(UI: "SEC-129", "UX-046", "UX-044", "UX-121");
    let saved = protected();
    let rig = web(&saved);
    let mut stage = rig.mount(first());
    assert!(has(&mut stage, "Heading", "Unlock FireCraft"));
    for gone in ["Menu", "Home", "Add project", "Skip"] {
        assert!(!has(&mut stage, "Button", gone), "{gone}");
    }
    assert_eq!(stage.tree().focused().unwrap().name, "Passphrase");
    // No shortcut reaches what lies behind it.
    rig.press(&mut stage, "secondary-,");
    rig.press(&mut stage, "secondary-k");
    assert!(has(&mut stage, "Heading", "Unlock FireCraft"));
    assert!(!says(&mut stage, "Settings"));
    pictures(&rig, &mut stage, "unlock", false);
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("unlock", setup, &mut stage);
        is_walked("unlock", setup.width, &mut stage);
    }
}

#[test]
fn a_wrong_passphrase_is_said_and_forgotten_and_the_right_one_unlocks() {
    covers!(UI: "SEC-129");
    let saved = protected();
    let rig = web(&saved);
    let mut stage = rig.mount(first());
    assert!(!enabled(&mut stage, "Unlock"));
    fill(&rig, &mut stage, "Passphrase", OTHER);
    assert!(!everything(&mut stage).contains(OTHER), "it is not told");
    stage.press("enter");
    rig.settle(&mut stage);
    assert_says(&mut stage, "Working out the key.");
    assert!(!enabled(&mut stage, "Continue without saved data"));
    pictures(&rig, &mut stage, "unlock-working", true);
    rig.derive(&mut stage);
    assert_says(&mut stage, "That is not the passphrase.");
    // The field is empty and ready for the next attempt.
    assert!(!enabled(&mut stage, "Unlock"));
    assert_eq!(stage.tree().focused().unwrap().name, "Passphrase");
    pictures(&rig, &mut stage, "unlock-wrong", true);
    rig.adapt(&mut stage, first());
    unlock(&rig, &mut stage, PASS);
    assert!(has(&mut stage, "Heading", "Projects"));
    assert_eq!(rig.setting("appearance.density"), "compact");
}

#[test]
fn going_on_without_the_saved_data_saves_nothing_and_says_so() {
    covers!(UI: "SEC-129", "SEC-125");
    let saved = protected();
    let rig = web(&saved);
    let mut stage = rig.mount(first());
    let before = saved.kv.committed();
    rig.click(&mut stage, "Button", "Continue without saved data");
    assert!(!has(&mut stage, "Heading", "Unlock FireCraft"));
    assert_says(&mut stage, "You went on without the saved data");
    pictures(&rig, &mut stage, "session-only", true);
    rig.adapt(&mut stage, tall());
    if has(&mut stage, "Button", "Skip") {
        rig.click(&mut stage, "Button", "Skip");
    }
    rig.click(&mut stage, "Button", "Menu");
    rig.click(&mut stage, "MenuItem", "Settings");
    rig.click(&mut stage, "RadioButton", "Compact");
    assert_eq!(saved.kv.committed(), before, "nothing was written");
}

#[test]
fn a_forgotten_passphrase_leaves_erasing_which_asks_for_the_word() {
    covers!(UI: "SEC-129", "SEC-124");
    let saved = protected();
    let rig = web(&saved);
    let mut stage = rig.mount(tall());
    assert_says(&mut stage, "Nobody can recover a passphrase");
    rig.click(&mut stage, "Button", "Erase all data");
    fill(&rig, &mut stage, "Type erase to confirm", "erase");
    rig.confirm(&mut stage);
    assert!(has(&mut stage, "Heading", "Welcome to FireCraft"));
    assert!(matches!(
        rig.engine.store_state(),
        StoreState::Ready { created: true }
    ));
}

#[test]
fn a_passphrase_is_set_only_when_it_is_long_enough_and_typed_twice() {
    covers!(UI: "SEC-129", "UX-129");
    let saved = Saved::in_browser();
    let rig = web(&saved);
    let mut stage = data(&rig);
    rig.click(&mut stage, "Button", "Set a passphrase");
    assert_says(&mut stage, "nobody can recover it");
    assert!(!enabled(&mut stage, "Set passphrase"));
    fill(&rig, &mut stage, "New passphrase", "too short");
    fill(&rig, &mut stage, "New passphrase again", "another");
    rig.confirm(&mut stage);
    assert_says(&mut stage, "Use at least 12 characters.");
    assert_says(&mut stage, "The two are not the same.");
    pictures(&rig, &mut stage, "passphrase-set", true);
    rig.adapt(&mut stage, tall());
    let widest = window(WIDTHS[3], 900.0);
    rig.adapt(&mut stage, widest);
    is_sound("passphrase", widest, &mut stage);
    is_walked("passphrase", WIDTHS[3], &mut stage);
    fill(&rig, &mut stage, "New passphrase", PASS);
    fill(&rig, &mut stage, "New passphrase again", PASS);
    assert!(!everything(&mut stage).contains(PASS));
    rig.confirm(&mut stage);
    assert!(stage.node("Button", "Set passphrase").busy, "one at a time");
    rig.derive(&mut stage);
    assert_says(&mut stage, "The passphrase is set.");
    assert!(has(&mut stage, "Button", "Change passphrase"));
}

#[test]
fn a_passphrase_is_changed_and_removed_only_with_the_one_that_is_set() {
    covers!(UI: "SEC-129");
    let saved = protected();
    let rig = web(&saved);
    let mut stage = rig.mount(tall());
    unlock(&rig, &mut stage, PASS);
    let mut stage = data(&rig);
    rig.click(&mut stage, "Button", "Change passphrase");
    for (label, text) in [
        ("Current passphrase", OTHER),
        ("New passphrase", OTHER),
        ("New passphrase again", OTHER),
    ] {
        fill(&rig, &mut stage, label, text);
    }
    rig.confirm(&mut stage);
    rig.derive(&mut stage);
    assert_says(&mut stage, "That is not the passphrase.");
    for (label, text) in [
        ("Current passphrase", PASS),
        ("New passphrase", OTHER),
        ("New passphrase again", OTHER),
    ] {
        fill(&rig, &mut stage, label, text);
    }
    rig.confirm(&mut stage);
    rig.derive(&mut stage);
    assert_says(&mut stage, "The passphrase was changed.");

    rig.click(&mut stage, "Button", "Remove passphrase");
    assert_says(
        &mut stage,
        "No connection has a credential saved in this browser.",
    );
    pictures(&rig, &mut stage, "passphrase-remove", true);
    rig.adapt(&mut stage, tall());
    fill(&rig, &mut stage, "Current passphrase", OTHER);
    rig.confirm(&mut stage);
    rig.derive(&mut stage);
    assert_says(&mut stage, "The passphrase was removed");
    let rig = web(&saved.after_restart());
    let mut stage = rig.mount(first());
    assert!(!has(&mut stage, "Heading", "Unlock FireCraft"));
}

#[test]
fn an_attempt_whose_question_was_closed_is_still_answered() {
    covers!(UI: "SEC-129");
    let saved = protected();
    let rig = web(&saved);
    let mut stage = rig.mount(tall());
    unlock(&rig, &mut stage, PASS);
    let mut stage = data(&rig);
    rig.click(&mut stage, "Button", "Remove passphrase");
    fill(&rig, &mut stage, "Current passphrase", OTHER);
    rig.confirm(&mut stage);
    rig.press(&mut stage, "escape");
    assert!(stage.tree().all("Dialog").next().is_none());
    rig.derive(&mut stage);
    assert_says(&mut stage, "That is not the passphrase.");
}
