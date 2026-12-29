//! Emulators that are reached over the network: what is said before anything is sent in clear, and
//! the mark that stays.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::adding::{ADD, only_firestore, open, paste, press, tall};
use crate::rig::{PROJECT, Rig};
use crate::say::{assert_says, has, says};

const FIELD: &str = "Cloud Firestore address";
const HOST: &str = "emulators.example.test";
const WARNING: &str = "Not encrypted: requests to http://emulators.example.test:8080";

/// The step with the Firestore emulator alone and the project typed.
fn typed(rig: &Rig, address: &str) -> Stage<AppView> {
    let mut stage = open(rig, tall(), "Connect to the emulators");
    only_firestore(rig, &mut stage);
    paste(rig, &mut stage, "Project ID", PROJECT);
    paste(rig, &mut stage, FIELD, address);
    stage
}

/// Whether anything was sent to [`HOST`].
fn is_asked(rig: &Rig) -> bool {
    let sent = rig.network.ever_sent();
    sent.iter().any(|sent| sent.starts_with(HOST))
}

#[test]
fn another_computer_is_sent_nothing_before_the_answer_and_stays_marked() {
    covers!(UI: "CON-035", "SEC-022");
    let rig = Rig::open();
    let at = format!("{HOST}:8080");
    rig.network.emulator_runs(&at, false);
    let mut stage = typed(&rig, &at);
    assert_says(&mut stage, WARNING);
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, WARNING);
    assert!(rig.connections().is_empty());
    assert!(!is_asked(&rig), "it was asked before the answer");
    press(&rig, &mut stage, "Add without encryption");
    assert_says(&mut stage, "Connection saved");
    assert!(is_asked(&rig));
    press(&rig, &mut stage, "Done");
    assert_says(&mut stage, "Not encrypted");
    press(&rig, &mut stage, "Home");
    let row = stage.tree().starting("Button", "demo-project, project ");
    assert!(row.name.contains("Local, not encrypted"), "{row}");
}

#[test]
fn an_address_behind_tls_is_added_without_the_warning_and_is_not_marked() {
    covers!(UI: "CON-122", "SEC-022");
    let rig = Rig::open();
    rig.network.emulator_runs(&format!("{HOST}:8443"), false);
    let mut stage = typed(&rig, &format!("{HOST}:8080"));
    assert_says(&mut stage, WARNING);
    let address = format!("https://{HOST}:8443");
    paste(&rig, &mut stage, FIELD, &address);
    assert!(!says(&mut stage, "Not encrypted"));
    assert!(!is_asked(&rig), "reading an address sends nothing to it");
    press(&rig, &mut stage, ADD);
    assert!(!has(&mut stage, "Button", "Add without encryption"));
    assert_says(&mut stage, "Connection saved");
    assert_says(&mut stage, &address);
    press(&rig, &mut stage, "Done");
    assert_says(&mut stage, &address);
    assert!(!says(&mut stage, "Not encrypted"));
}
