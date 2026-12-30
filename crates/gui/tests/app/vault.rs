//! The saved data of the web app: the unlock screen, the passphrase in Settings, and a tab that
//! saves nothing.

use firecraft_engine::commands::data::{Clear, ClearParams, DataFamily};
use firecraft_engine::commands::vault::{Remove, RemoveParams};
use firecraft_engine::{Caller, Given, SecretText, StatedChange, StoreState};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::PlatformKind;
use firecraft_ports::fakes::FakeVault;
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
    covers!(UI: "SEC-129", "SEC-033");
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
    // The error can be copied, and what was typed is not in it.
    rig.click(&mut stage, "Button", "Copy details");
    let copied = stage.clipboard().unwrap();
    assert!(copied.contains("That is not the passphrase."), "{copied}");
    assert!(!copied.contains(OTHER));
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

#[test]
fn a_locked_tab_whose_passphrase_another_tab_removed_says_so_and_can_try_again() {
    covers!(UI: "SEC-129", "SEC-130");
    let saved = protected();
    let tab = web(&saved);
    let mut stage = tab.mount(tall());
    let other = web(&saved.after_restart());
    let mut second = other.mount(tall());
    unlock(&other, &mut second, PASS);
    let given = Given::of(
        vec!["remove".to_owned()],
        vec![StatedChange::passphrase_removed(&[], 0)],
    );
    let params = RemoveParams {
        current_passphrase: SecretText::new(PASS.to_owned()),
    };
    let running = other
        .engine
        .by(Caller::Interface)
        .call_confirming::<Remove>(params, given);
    other.derive(&mut second);
    drop(running);

    unlock(&tab, &mut stage, PASS);
    assert!(!has(&mut stage, "Heading", "Unlock FireCraft"));
    assert_says(
        &mut stage,
        "Another tab set or removed the passphrase of your saved data",
    );
    pictures(&tab, &mut stage, "store-keys-changed", true);
    tab.adapt(&mut stage, tall());
    tab.click(&mut stage, "Button", "Try again");
    assert!(!has(&mut stage, "Button", "Try again"));
    assert!(matches!(tab.engine.store_state(), StoreState::Ready { .. }));
    assert_eq!(tab.setting("appearance.density"), "compact");
}

#[test]
fn the_passphrase_is_removed_only_once_it_was_said_what_goes_with_it() {
    covers!(UI: "SEC-129", "UX-083");
    let saved = protected();
    let rig = web(&saved);
    let mut stage = rig.mount(tall());
    unlock(&rig, &mut stage, PASS);
    let mut stage = data(&rig);
    let fail = || {
        let error = Error::new(Category::Internal, error_code!("fake.vault.state"));
        rig.saved
            .vault
            .as_ref()
            .unwrap()
            .faults()
            .fail_next(FakeVault::STATE, error);
    };
    rig.click(&mut stage, "Button", "Remove passphrase");
    fill(&rig, &mut stage, "Current passphrase", OTHER);
    // A wrong attempt has the state read again, which fails.
    rig.confirm(&mut stage);
    fail();
    rig.derive(&mut stage);
    assert_says(&mut stage, "fake.vault.state");
    fill(&rig, &mut stage, "Current passphrase", PASS);
    assert!(
        !enabled(&mut stage, "Remove passphrase"),
        "what goes is not known"
    );
    pictures(&rig, &mut stage, "passphrase-remove-unread", true);
    rig.adapt(&mut stage, tall());
    // Nor does Enter in the field remove it.
    let derived = || rig.saved.vault.as_ref().unwrap().derivations();
    let before = derived();
    rig.press(&mut stage, "enter");
    rig.derive(&mut stage);
    assert_eq!(derived(), before);
    assert!(has(&mut stage, "PasswordInput", "Current passphrase"));
    assert!(!says(&mut stage, "The passphrase was removed"));
    // Asked again, it is read again.
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Button", "Remove passphrase"));
    rig.click(&mut stage, "Button", "Try again");
    rig.click(&mut stage, "Button", "Remove passphrase");
    assert_says(
        &mut stage,
        "No connection has a credential saved in this browser.",
    );
    fill(&rig, &mut stage, "Current passphrase", PASS);
    rig.confirm(&mut stage);
    rig.derive(&mut stage);
    assert_says(&mut stage, "The passphrase was removed");
}

/// After a wrong passphrase, Enter in the field tries the next one at once, and the button takes a
/// press once 600 milliseconds went by since it was busy.
#[test]
fn the_right_passphrase_is_tried_by_the_next_press() {
    covers!(UI: "SEC-129", "UX-121");
    let saved = protected();
    for by_key in [true, false] {
        let rig = web(&saved);
        let mut stage = rig.mount(first());
        fill(&rig, &mut stage, "Passphrase", OTHER);
        let unlock = stage.node("Button", "Unlock");
        stage.click(&unlock);
        rig.derive(&mut stage);
        assert_says(&mut stage, "That is not the passphrase.");
        fill(&rig, &mut stage, "Passphrase", PASS);
        if by_key {
            stage.press("enter");
        } else {
            stage.advance(std::time::Duration::from_millis(600));
            let unlock = stage.node("Button", "Unlock");
            stage.click(&unlock);
        }
        rig.derive(&mut stage);
        assert!(has(&mut stage, "Heading", "Projects"), "by key: {by_key}");
    }
}

/// A passphrase is saved, though no kind of data is.
#[test]
fn a_browser_with_a_passphrase_and_nothing_else_does_not_say_that_nothing_is_saved() {
    covers!(UI: "CON-127");
    let rig = web(&Saved::in_browser());
    let mut stage = data(&rig);
    // That the first start is over was saved.
    let family = DataFamily::Settings;
    rig.call_confirming::<Clear>(ClearParams { family }, "settings")
        .unwrap();
    rig.settle(&mut stage);
    assert_says(&mut stage, "Nothing is saved yet");
    set(&rig, &mut stage, PASS);
    assert_says(&mut stage, "The passphrase is set.");
    let tree = stage.tree();
    let counted = tree.nodes.iter().filter(|it| it.name.contains("0 records"));
    assert!(counted.count() > 5);
    assert!(!says(&mut stage, "Nothing is saved yet"));
}
