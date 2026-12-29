//! The emulators: how they are found, on this computer and from a page, what is said of each, and
//! what is said before anything is sent in clear to one that is reached over the network.

use firecraft_gui::app::AppView;
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::capability::{
    Browser, hub_and_database_unreached_notice, local_network_notice, loopback_blocked_notice,
};

use crate::adding::{ADD, only_firestore, open, paste, press, tall};
use crate::rig::network::Hub;
use crate::rig::{OTHER_PROJECT, PROJECT, Rig, Saved};
use crate::say::{assert_says, fill, has, says};

const FIELD: &str = "Cloud Firestore address";
const CONNECT: &str = "Connect to the emulators";
const FIRESTORE: &str = "127.0.0.1:8080";
const HOST: &str = "emulators.example.test";
const WARNING: &str = "Not encrypted: requests to http://emulators.example.test:8080";

/// The step with the Firestore emulator alone and the project typed.
fn typed(rig: &Rig, address: &str) -> Stage<AppView> {
    let mut stage = open(rig, tall(), CONNECT);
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
    // The row of Home behind the dialog says "not encrypted" as well, without the address.
    assert_says(&mut stage, WARNING);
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

/// Everything a page asked of this computer.
fn asked_here(rig: &Rig) -> Vec<String> {
    let mut sent = rig.network.ever_sent();
    sent.retain(|sent| sent.starts_with("127.0.0.1"));
    sent
}

fn page() -> Rig {
    Rig::over(PlatformKind::Web, Some(&Saved::new()))
}

#[test]
fn each_emulator_is_said_to_run_or_not_or_to_be_something_else() {
    covers!(UI: "CON-002", "CON-034");
    let rig = Rig::open();
    rig.network.emulator_runs(FIRESTORE, false);
    rig.network.something_else_runs("127.0.0.1:9099");
    let mut stage = open(&rig, tall(), CONNECT);
    paste(&rig, &mut stage, "Project ID", PROJECT);
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "Connection saved");
    let tree = stage.tree();
    let words = ["Reachable", "Something else answers", "Not running"];
    let count = |word: &str| tree.nodes.iter().filter(|it| it.name == word).count();
    assert_eq!(words.map(count), [1, 1, 2]);
    assert_says(&mut stage, "Another program answers there");
    assert_says(&mut stage, "the emulator is not running");
    assert_eq!(rig.connections()[0].emulators.len(), 4);
}

#[test]
fn another_project_than_that_of_the_emulators_is_refused_by_name() {
    covers!(UI: "CON-120");
    let rig = Rig::open();
    rig.network.emulator_runs(FIRESTORE, true);
    let mut stage = open(&rig, tall(), CONNECT);
    only_firestore(&rig, &mut stage);
    paste(&rig, &mut stage, "Project ID", OTHER_PROJECT);
    assert_says(
        &mut stage,
        "These emulators run for the project demo-project, not demo-other: adding saves nothing.",
    );
    press(&rig, &mut stage, ADD);
    assert_says(
        &mut stage,
        "Nothing was saved: these emulators run for the project demo-project, not demo-other.",
    );
    assert!(rig.connections().is_empty());
    fill(&rig, &mut stage, "Project ID", "");
    press(&rig, &mut stage, ADD);
    assert_eq!(rig.connections()[0].project_id, PROJECT);
}

#[test]
fn what_the_start_found_stands_on_home_and_is_added_only_when_asked() {
    covers!(UI: "CON-123", "CON-030");
    let rig = Rig::open();
    rig.set("behavior.find_emulators_at_start", true);
    rig.network.emulator_runs(FIRESTORE, true);
    let mut stage = rig.mount(tall());
    assert_says(&mut stage, "Emulators found on this computer");
    assert_says(&mut stage, "Runs for the project demo-project.");
    assert!(rig.connections().is_empty(), "listing adds nothing");
    press(
        &rig,
        &mut stage,
        "Add Cloud Firestore at http://127.0.0.1:8080",
    );
    assert!(has(&mut stage, "Dialog", "Add connection"));
    let on = |stage: &mut Stage<AppView>, service| {
        stage.node("CheckBox", service).toggled.as_deref() == Some("True")
    };
    assert!(on(&mut stage, "Cloud Firestore"));
    assert!(!on(&mut stage, "Authentication"));
    assert_eq!(stage.node("TextInput", FIELD).value, FIRESTORE);
    press(&rig, &mut stage, ADD);
    press(&rig, &mut stage, "Done");
    press(&rig, &mut stage, "Home");
    assert_says(&mut stage, "Already reached by demo-project.");
}

/// Home, behind the dialog, has the same button.
fn press_in_dialog(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    rig.read(stage);
    Rig::comes(stage, name);
    let tree = stage.tree();
    let last = tree.all("Button").filter(|it| it.name == name).last();
    stage.click(last.unwrap());
    rig.settle(stage);
}

#[test]
fn a_search_is_stopped_and_one_that_finds_nothing_of_use_says_what_to_do() {
    covers!(UI: "CON-127", "CON-030");
    let rig = Rig::open();
    rig.network.hub(Hub::Hangs);
    let mut stage = open(&rig, tall(), CONNECT);
    assert_says(&mut stage, "Looking for emulators on this computer");
    press_in_dialog(&rig, &mut stage, "Stop looking");
    assert_says(&mut stage, "Looking for emulators was stopped.");
    rig.network.hub(Hub::ListsHosting);
    press_in_dialog(&rig, &mut stage, "Find emulators again");
    for said in [
        "This run found 0 running emulators.",
        "1 emulator of another kind",
        "No running emulator found. Start the emulators",
        "firebase emulators:start",
    ] {
        assert_says(&mut stage, said);
    }
    assert!(!says(&mut stage, "Looking for emulators"));
}

/// The browser may ask the user whether the page may look, so the page looks when it is told to.
#[test]
fn a_page_says_what_the_browser_may_ask_and_looks_only_when_asked() {
    covers!(UI: "CON-030", "CON-035");
    let rig = page();
    let mut stage = open(&rig, tall(), CONNECT);
    let notice = local_network_notice();
    assert_says(&mut stage, &notice);
    assert_says(
        &mut stage,
        "its security policy is fixed when it is built, so it cannot reach another host",
    );
    assert_eq!(asked_here(&rig), Vec::<String>::new());
    press(&rig, &mut stage, "Find emulators");
    assert!(!asked_here(&rig).is_empty());
    assert!(!says(&mut stage, &notice));
}

#[test]
fn a_page_that_cannot_reach_this_computer_says_so_and_does_not_look() {
    covers!(UI: "CON-030");
    for (browser, over_https, reaches) in [
        (Browser::Safari, true, false),
        (Browser::Safari, false, true),
        (Browser::AsksOrAllows, true, true),
    ] {
        let mut rig = page();
        rig.page = Some((browser, over_https));
        let mut stage = open(&rig, tall(), CONNECT);
        let case = format!("{browser:?}, over HTTPS: {over_https}");
        assert_eq!(
            says(&mut stage, &loopback_blocked_notice()),
            !reaches,
            "{case}"
        );
        assert_eq!(
            has(&mut stage, "Button", "Find emulators"),
            reaches,
            "{case}"
        );
        assert_eq!(asked_here(&rig), Vec::<String>::new(), "{case}");
    }
}

/// The hub and the Realtime Database do not let every browser's page read them, and Firestore does.
#[test]
fn a_page_that_reaches_firestore_alone_says_that_the_browser_may_be_the_cause() {
    covers!(UI: "CON-030");
    let notice = hub_and_database_unreached_notice();
    assert!(notice.contains("desktop app"), "{notice}");
    for (is_page, hub, said) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
    ] {
        let rig = if is_page { page() } else { Rig::open() };
        rig.network.emulator_runs(FIRESTORE, hub);
        let mut stage = open(&rig, tall(), CONNECT);
        let case = format!("a page: {is_page}, the hub answers: {hub}");
        if is_page {
            assert!(!says(&mut stage, &notice), "{case}, before the search");
            press(&rig, &mut stage, "Find emulators");
        }
        assert_says(&mut stage, "This run found 1 running emulator.");
        assert_eq!(says(&mut stage, &notice), said, "{case}");
    }
}
