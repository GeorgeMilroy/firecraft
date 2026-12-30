//! The first start: what FireCraft keeps and sends, and the ways on.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::{Mode, Pointer};
use firecraft_ports::PlatformKind;
use firecraft_ports::system::process::{NamedFile, SignInFiles};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::privacy::statement_texts;

use crate::appearance::{mode, system};
use crate::pictures::{first, pictures};
use crate::rig::{GCLOUD, Rig, Saved, window};
use crate::say::{assert_says, has, says};
use crate::shell::{WIDTHS, is_sound, is_walked, windows};

const WELCOME: &str = "Welcome to FireCraft";

#[test]
fn the_first_start_says_what_is_sent_and_is_seen_in_every_window() {
    covers!(UI: "UX-165", "SEC-093", "SEC-025", "UX-046", "UX-044", "UX-121");
    let rig = Rig::new();
    let mut stage = rig.mount(first());
    assert!(has(&mut stage, "Heading", WELCOME));
    // No control stands for the check for releases, which is not there yet.
    for role in ["CheckBox", "Switch", "RadioButton", "ComboBox"] {
        assert_eq!(stage.tree().all(role).count(), 0, "a {role}");
    }
    assert_says(&mut stage, "It sends requests only to Google");
    assert_says(&mut stage, "does not look for new versions by itself");
    // It looks for none when it is asked to either: nothing is offered that would.
    for role in ["Switch", "CheckBox"] {
        assert_eq!(stage.tree().all(role).count(), 0, "{role}");
    }
    assert_says(&mut stage, "risk-free");
    assert_says(&mut stage, "install the Firebase CLI");
    assert_says(&mut stage, "firebase emulators:start");
    pictures(&rig, &mut stage, "first-start", false);
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("first start", setup, &mut stage);
    }
    is_walked("first start", WIDTHS[3], &mut stage);
    rig.click(&mut stage, "Button", "Read the whole privacy statement");
    for text in statement_texts() {
        assert_says(&mut stage, &text);
    }
    assert!(has(&mut stage, "Heading", WELCOME), "without leaving it");
}

#[test]
fn it_is_left_with_skip_and_escape_and_does_not_come_back() {
    covers!(UI: "UX-165");
    for leave in ["escape", "Skip"] {
        let saved = Saved::new();
        let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
        let mut stage = rig.mount(first());
        if leave == "Skip" {
            rig.click(&mut stage, "Button", leave);
        } else {
            rig.press(&mut stage, leave);
        }
        assert!(has(&mut stage, "Heading", "No projects yet"), "{leave}");
        let again = Rig::over(PlatformKind::Desktop, Some(&saved.after_restart()));
        let mut stage = again.mount(first());
        assert!(!says(&mut stage, WELCOME), "{leave}");
    }
}

#[test]
fn leaving_it_moves_the_focus_to_the_way_on_that_home_has() {
    covers!(UI: "UX-121", "UX-165");
    let add = |rig: &Rig, stage: &mut Stage<AppView>, how: &str| {
        rig.settle(stage);
        assert!(!says(stage, WELCOME), "{how}");
        let focused = stage.tree().focused().cloned();
        let name = focused.map(|node| node.name).unwrap_or_default();
        assert_eq!(name, "Add project", "{how}");
    };
    for how in ["escape", "Skip", "Add project"] {
        let rig = Rig::new();
        let mut stage = rig.mount(first());
        match how {
            "escape" => rig.press(&mut stage, how),
            "Skip" => rig.click(&mut stage, "Button", how),
            // The dialog gives the focus to what stands where the button was.
            _ => {
                rig.click(&mut stage, "Button", how);
                rig.press(&mut stage, "escape");
            }
        }
        add(&rig, &mut stage, how);
    }
    // Where nothing can be added, the button says why.
    let rig = Rig::over(PlatformKind::Web, None);
    let mut stage = rig.mount(first());
    rig.press(&mut stage, "escape");
    add(&rig, &mut stage, "without saved data");
}

/// Where what `role` and `name` are is above another control.
pub fn is_above(stage: &mut Stage<AppView>, words: &str, role: &str, name: &str) -> bool {
    let tree = stage.tree();
    let said = tree.nodes.iter().find(|node| node.name.contains(words));
    let said = said.unwrap_or_else(|| panic!("nothing says {words}"));
    let [_, _, _, bottom] = said.bounds.unwrap();
    let [_, top, _, _] = tree.starting(role, name).bounds.unwrap();
    bottom <= top
}

pub const SAFER: &str = "is the safer choice";
pub const UNREAD: &str = "cannot read this web version yet";
/// Where that leads those who need it.
pub const READ_BY_THE_DESKTOP_APP: &str = "the desktop app works with them";

#[test]
fn the_web_says_first_where_production_is_safer_and_that_it_is_not_read_aloud() {
    covers!(UI: "SEC-074", "UX-132", "UX-165");
    let rig = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    assert_says(&mut stage, READ_BY_THE_DESKTOP_APP);
    for (words, before) in [(SAFER, "Add project"), (UNREAD, "Add project")] {
        assert!(is_above(&mut stage, words, "Button", before), "{words}");
    }
    // On a phone the two are one notice, which leaves the first screen to the welcome.
    let rig = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    let mut stage = rig.mount(window(360.0, 800.0));
    let tree = stage.tree();
    let mut told = tree.nodes.iter().filter(|node| node.role == "Status");
    let notice = told.find(|node| node.name.contains(SAFER)).unwrap();
    for said in [UNREAD, READ_BY_THE_DESKTOP_APP] {
        assert!(notice.name.contains(said), "{}", notice.name);
    }
    assert!(notice.height() < 200.0, "{}", notice.height());
    let rig = Rig::new();
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    assert!(!says(&mut stage, SAFER));
    assert!(!says(&mut stage, UNREAD));
}

#[test]
fn it_leads_to_the_methods_and_to_the_emulators() {
    covers!(UI: "UX-165");
    for (button, next) in [
        ("Add project", "Use a service account key"),
        ("Try it with the emulators", "Firestore"),
    ] {
        let rig = Rig::new();
        let mut stage = rig.mount(window(1_280.0, 2_000.0));
        rig.click(&mut stage, "Button", button);
        assert!(stage.tree().all("Dialog").next().is_some(), "{button}");
        assert_says(&mut stage, next);
        rig.press(&mut stage, "escape");
        assert!(!says(&mut stage, WELCOME), "{button}");
    }
}

#[test]
fn it_never_shows_before_the_saved_data_was_read() {
    covers!(UI: "UX-165");
    let saved = Saved::new();
    saved.gate.hold();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(first());
    assert!(!says(&mut stage, WELCOME));
    saved.gate.release();
    rig.settle(&mut stage);
    assert!(says(&mut stage, WELCOME));
}

#[test]
fn a_device_that_saves_nothing_says_so_and_offers_no_dead_button() {
    covers!(UI: "UX-165", "SEC-125");
    let rig = Rig::over(PlatformKind::Web, None);
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    assert!(has(&mut stage, "Heading", WELCOME));
    assert_says(&mut stage, "keeps nothing in this browser");
    assert!(stage.node("Button", "Add project").disabled);
    pictures(&rig, &mut stage, "first-start-session", true);
}

#[test]
fn a_sign_in_found_on_the_computer_is_offered_and_neither_run_nor_read() {
    covers!(UI: "CON-126");
    const KEY: &str = "/home/someone/keys/demo-project-key.json";
    let rig = Rig::new();
    rig.with_gcloud(false);
    rig.process.set_sign_in_files(SignInFiles {
        application_default_credentials: true,
        credentials_file: Some(NamedFile {
            path: KEY.to_owned(),
            exists: true,
        }),
    });
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    assert_says(&mut stage, "Found on this computer");
    assert_says(&mut stage, GCLOUD);
    assert_says(&mut stage, KEY);
    assert!(rig.process.runs().is_empty());
    rig.click(&mut stage, "Button", "Use the Google Cloud CLI found");
    assert!(has(&mut stage, "Button", "Run this program"));
    assert!(rig.process.runs().is_empty(), "it waits to be confirmed");
}

#[test]
fn the_first_start_follows_the_theme_of_the_system() {
    covers!(UI: "UX-165");
    let rig = Rig::new();
    let mut stage = rig.mount(first());
    assert!(has(&mut stage, "Heading", WELCOME));
    for now in [Mode::Dark, Mode::Light, Mode::Dark] {
        system(&mut stage, now);
        assert_eq!(mode(&mut stage), now);
    }
}
