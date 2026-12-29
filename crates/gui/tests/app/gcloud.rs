//! The sign-in of the Google Cloud CLI: what is said of the program before it runs, the account it
//! names now and later, and what a connection says once the program, its sign-in or its projects
//! changed.

use std::path::PathBuf;
use std::time::Duration;

use firecraft_engine::commands::connections::{Test, TestParams};
use firecraft_gui::app::AppView;
use firecraft_ports::PlatformKind;
use firecraft_ports::system::process::{NamedFile, SignInFiles};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::adding::{choose, open, paste, press, tall};
use crate::questions::in_dialog;
use crate::rig::{ADDRESS, GCLOUD, PROJECT, Rig, Saved};
use crate::say::{assert_says, everything, has, says};

const METHOD: &str = "Use the Google Cloud CLI sign-in";
const RUN: &str = "Run this program";
const KEEP: &str = "Keep and test";
const USE: &str = "Use this account";
const OTHER: &str = "next-longer@example.com";
const SCOPES: &[&str] = &["https://www.googleapis.com/auth/cloud-platform"];
/// What the program writes about itself, which is shown nowhere.
const SAID: &str = "synthetic-output-that-must-not-show";
/// The key file that `GOOGLE_APPLICATION_CREDENTIALS` names.
const KEY: &str = "/home/someone/keys/demo-project-key.json";

/// Whether a dialog is open.
fn asks(stage: &mut Stage<AppView>) -> bool {
    let tree = stage.tree();
    tree.nodes.iter().any(|node| node.role.ends_with("Dialog"))
}

/// Runs the program from the open step, which prints one token.
fn runs(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.gcloud_tells_its_version();
    rig.gcloud_prints();
    press(rig, stage, RUN);
}

/// A connection of the account that the program names, open on its overview.
fn kept(rig: &Rig) -> Stage<AppView> {
    rig.with_gcloud(false);
    let mut stage = open(rig, tall(), METHOD);
    runs(rig, &mut stage);
    paste(rig, &mut stage, "Project ID", PROJECT);
    choose(rig, &mut stage, "Development");
    rig.gcloud_prints();
    press(rig, &mut stage, KEEP);
    press(rig, &mut stage, "Done");
    assert!(!asks(&mut stage));
    assert_eq!(rig.connections().len(), 1);
    stage
}

/// The token is over, so that the next use runs the program again.
fn later(rig: &Rig) {
    rig.clock.advance(Duration::from_secs(7_200));
}

fn tests_again(rig: &Rig, stage: &mut Stage<AppView>) {
    later(rig);
    rig.gcloud_prints();
    press(rig, stage, "Test again");
}

/// The account that the connection was confirmed for.
fn account(rig: &Rig) -> Option<String> {
    let principal = rig.connections().remove(0).principal;
    principal.map(|principal| principal.shown)
}

fn found(rig: &Rig, sign_in: bool) {
    rig.process.set_sign_in_files(SignInFiles {
        application_default_credentials: sign_in,
        credentials_file: Some(NamedFile {
            path: KEY.to_owned(),
            exists: true,
        }),
    });
}

#[test]
fn a_program_that_others_can_change_is_said_so_and_enter_runs_nothing() {
    covers!(UI: "CON-125", "SEC-126");
    let rig = Rig::open();
    rig.with_gcloud(false);
    let mut stage = open(&rig, tall(), METHOD);
    assert!(!says(&mut stage, "A group of users other than you"));
    rig.press(&mut stage, "escape");

    rig.gcloud_at(GCLOUD, true, 4096);
    press(&rig, &mut stage, "Add project");
    press(&rig, &mut stage, METHOD);
    assert_says(&mut stage, GCLOUD);
    let group = "A group of users other than you can change this program";
    assert_says(&mut stage, group);
    assert!(has(&mut stage, "Button", RUN));
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    rig.press(&mut stage, "enter");
    assert!(!asks(&mut stage), "Enter did not reach Cancel");
    assert!(rig.process.runs().is_empty(), "the program was run");
}

/// It is confirmed by the path that is shown, so none of it is left out.
#[test]
fn a_long_location_is_shown_whole_where_it_is_confirmed() {
    covers!(UI: "SEC-126");
    let folders: Vec<String> = (0..24).map(|at| format!("folder-{at:02}")).collect();
    let long = format!("/home/someone/{}/gcloud", folders.join("/"));
    assert!(long.len() > 200, "longer than a cut value");
    let rig = Rig::open();
    rig.with_gcloud(false);
    rig.gcloud_at(&long, false, 4096);
    let mut stage = open(&rig, tall(), METHOD);
    paste(&rig, &mut stage, "Another location", &long);
    press(&rig, &mut stage, "Use this location");
    let tree = stage.tree();
    let mut texts = (tree.nodes.iter()).filter(|node| !node.role.ends_with("Input"));
    assert!(texts.any(|node| node.name.contains(&long) || node.value.contains(&long)));
    runs(&rig, &mut stage);
    let run = rig.process.runs();
    assert!(run.iter().all(|run| run.location.as_str() == long));
    assert_says(&mut stage, ADDRESS);
}

#[test]
fn an_account_that_could_not_be_learned_is_said_before_it_is_kept() {
    covers!(UI: "CON-020", "CON-132");
    let rig = Rig::open();
    rig.network.signs_in("", SCOPES);
    rig.with_gcloud(false);
    let mut stage = open(&rig, tall(), METHOD);
    runs(&rig, &mut stage);
    assert_says(&mut stage, "could not be learned");
    // The engine's own time.
    let waits = "The choice waits up to 10 minutes; then it is dropped";
    assert_says(&mut stage, waits);
    assert!(rig.connections().is_empty());
    press(&rig, &mut stage, "Decline");
    assert_says(&mut stage, "Nothing was kept.");
    assert!(rig.connections().is_empty());
}

#[test]
fn a_program_that_is_missing_or_signed_out_gives_the_command_and_none_of_its_output() {
    covers!(UI: "CON-022");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), METHOD);
    let missing = "The Google Cloud CLI was not found on this computer.";
    assert_says(&mut stage, missing);
    press(&rig, &mut stage, "Copy the command");
    let copied = stage.clipboard().unwrap();
    assert!(copied.starts_with("gcloud"), "{copied}");

    let rig = Rig::open();
    rig.with_gcloud(false);
    let mut stage = open(&rig, tall(), METHOD);
    rig.gcloud_tells_its_version();
    rig.gcloud_refuses(SAID);
    press(&rig, &mut stage, RUN);
    assert_eq!(rig.process.runs().len(), 2);
    assert_says(&mut stage, "The Google Cloud CLI is not signed in.");
    assert_says(&mut stage, "gcloud auth application-default login");
    press(&rig, &mut stage, "Copy the command");
    let copied = stage.clipboard().unwrap();
    assert_eq!(copied, "gcloud auth application-default login");
    assert!(!everything(&mut stage).contains(SAID));
    assert!(rig.connections().is_empty());
}

#[test]
fn what_the_computer_holds_is_offered_and_read_only_when_the_user_asks() {
    covers!(UI: "CON-126");
    let rig = Rig::open();
    rig.with_gcloud(false);
    found(&rig, true);
    let mut stage = open(&rig, tall(), "");
    for shown in [
        "Found on this computer",
        GCLOUD,
        KEY,
        "Nothing of these was run or read",
    ] {
        assert_says(&mut stage, shown);
    }
    press(&rig, &mut stage, "Use the Google Cloud CLI found");
    assert!(has(&mut stage, "Button", RUN));
    assert!(rig.process.runs().is_empty(), "it waits to be confirmed");

    let rig = Rig::open();
    rig.with_gcloud(false);
    found(&rig, false);
    let mut stage = open(&rig, tall(), "");
    let program = "Use the Google Cloud CLI found";
    assert!(!has(&mut stage, "Button", program), "it is not signed in");
    press(&rig, &mut stage, "Use the key file found");
    assert_says(&mut stage, "It has not been read");
    assert!(rig.picker.dropped_requests().is_empty());
    press(&rig, &mut stage, "Read this key file");
    assert_eq!(rig.picker.dropped_requests(), [PathBuf::from(KEY)]);

    // A browser looks for nothing.
    let web = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    found(&web, true);
    let mut stage = open(&web, tall(), "");
    assert!(!says(&mut stage, "Found on this computer"));
    assert_eq!(web.process.sign_in_files_asked(), 0);
}

#[test]
fn an_account_named_later_is_used_only_when_the_user_says_so() {
    covers!(UI: "CON-021");
    for uses in [true, false] {
        let rig = Rig::open();
        rig.network.signs_in("", SCOPES);
        let mut stage = kept(&rig);
        assert_eq!(account(&rig), None);
        rig.network.signs_in(ADDRESS, SCOPES);
        tests_again(&rig, &mut stage);
        assert_says(&mut stage, ADDRESS);
        assert_eq!(account(&rig), None, "used before the user said so");
        if uses {
            press(&rig, &mut stage, USE);
            assert_eq!(account(&rig).as_deref(), Some(ADDRESS));
            continue;
        }
        press(&rig, &mut stage, "Keep waiting");
        let waits = "is not offered again until FireCraft starts again";
        assert_says(&mut stage, waits);
        assert!(!has(&mut stage, "Button", USE));
        tests_again(&rig, &mut stage);
        assert!(!has(&mut stage, "Button", USE), "offered again");
        assert_eq!(account(&rig), None);
    }
}

/// A connection confirmed for [`ADDRESS`], with the question of using [`OTHER`] open, which the
/// program names now.
fn switching(rig: &Rig) -> Stage<AppView> {
    let mut stage = kept(rig);
    assert_eq!(account(rig).as_deref(), Some(ADDRESS));
    rig.network.signs_in(OTHER, SCOPES);
    tests_again(rig, &mut stage);
    assert_says(&mut stage, &not_its_own());
    press(rig, &mut stage, USE);
    assert!(in_dialog(&mut stage, "Use this account for demo-project?"));
    stage
}

fn not_its_own() -> String {
    format!("not to this connection's account {ADDRESS}")
}

#[test]
fn switching_the_account_names_both_and_cancel_keeps_the_one_it_has() {
    covers!(UI: "CON-021");
    let rig = Rig::open();
    let mut stage = switching(&rig);
    let both = format!(
        "demo-project was confirmed for the account {ADDRESS}, and the Google Cloud CLI is now \
         signed in to {OTHER}."
    );
    assert!(in_dialog(&mut stage, &both));
    assert!(in_dialog(&mut stage, "FireCraft then uses its tokens"));
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    assert_eq!(account(&rig).as_deref(), Some(ADDRESS));
    rig.press(&mut stage, "enter");
    assert!(!asks(&mut stage));
    assert_eq!(account(&rig).as_deref(), Some(ADDRESS));
    assert_says(&mut stage, &not_its_own());

    press(&rig, &mut stage, USE);
    rig.confirm(&mut stage);
    assert!(!asks(&mut stage));
    assert_eq!(account(&rig).as_deref(), Some(OTHER));
    let now = format!("demo-project now uses the account {OTHER}.");
    assert_says(&mut stage, &now);
}

/// The program is signed in to the connection's own account again before the answer.
#[test]
fn an_account_that_changed_back_is_not_switched() {
    covers!(UI: "CON-021");
    let rig = Rig::open();
    let mut stage = switching(&rig);
    rig.network.signs_in(ADDRESS, SCOPES);
    later(&rig);
    rig.gcloud_prints();
    let connection = rig.connections().remove(0).id;
    rig.call::<Test>(TestParams { connection }).unwrap();
    rig.confirm(&mut stage);
    assert!(!asks(&mut stage));
    let meanwhile = "The accounts changed meanwhile, so the account was not switched.";
    assert_says(&mut stage, meanwhile);
    assert_eq!(account(&rig).as_deref(), Some(ADDRESS));
}

/// The program is signed in to a third account before the answer, which is for the second alone.
#[test]
fn a_third_account_named_meanwhile_is_not_used() {
    covers!(UI: "CON-021");
    let rig = Rig::open();
    let mut stage = switching(&rig);
    rig.network.signs_in("third@example.com", SCOPES);
    later(&rig);
    rig.gcloud_prints();
    let connection = rig.connections().remove(0).id;
    rig.call::<Test>(TestParams { connection }).unwrap();
    rig.confirm(&mut stage);
    assert!(!asks(&mut stage));
    let meanwhile = "The accounts changed meanwhile, so the account was not switched.";
    assert_says(&mut stage, meanwhile);
    assert_eq!(account(&rig).as_deref(), Some(ADDRESS));
}

#[test]
fn a_changed_program_is_not_run_until_its_location_is_confirmed_again() {
    covers!(UI: "CON-053", "SEC-126");
    let rig = Rig::open();
    let mut stage = kept(&rig);
    let before = rig.process.runs().len();
    rig.gcloud_at(GCLOUD, false, 8192);
    tests_again(&rig, &mut stage);
    assert_eq!(rig.process.runs().len(), before, "a changed program ran");
    assert_says(&mut stage, "Needs attention");
    assert_says(&mut stage, "changed since you confirmed it");
    press(&rig, &mut stage, "Confirm the location again");
    let why = "changed since you confirmed it, so it was not run";
    assert!(in_dialog(&mut stage, why));
    assert!(in_dialog(&mut stage, GCLOUD));
    assert_eq!(rig.process.runs().len(), before, "it waits to be confirmed");
    runs(&rig, &mut stage);
    assert!(rig.process.runs().len() > before);
    let again = "The location was confirmed again: 1 connection runs this program";
    assert_says(&mut stage, again);
    assert!(has(&mut stage, "Button", "Done"));
    assert!(
        !has(&mut stage, "Button", "Cancel"),
        "there is nothing left"
    );
}

#[test]
fn a_program_that_signed_out_needs_attention_on_home_with_the_command() {
    covers!(UI: "CON-053");
    let rig = Rig::open();
    let mut stage = kept(&rig);
    later(&rig);
    rig.gcloud_refuses(SAID);
    press(&rig, &mut stage, "Test again");
    assert!(!everything(&mut stage).contains(SAID));
    press(&rig, &mut stage, "Home");
    assert_says(&mut stage, "Needs attention");
    assert_says(&mut stage, "gcloud auth application-default login");
    assert!(!everything(&mut stage).contains(SAID));
}

#[test]
fn the_overview_says_what_the_sign_in_is_when_it_was_used_and_how_to_end_it() {
    covers!(UI: "SEC-009");
    let rig = Rig::open();
    let mut stage = kept(&rig);
    later(&rig);
    stage.change(|_, _, cx| cx.notify());
    rig.settle(&mut stage);
    let of = "The Google Cloud CLI's application default sign-in";
    assert_says(&mut stage, of);
    assert_says(&mut stage, "2 hours ago (2025-12-19 00:00 UTC)");
    assert_says(&mut stage, "Last tested 2025-12-19 00:00 UTC");
    assert_says(&mut stage, "gcloud auth application-default revoke");
}

#[test]
fn a_project_that_left_the_list_is_marked_and_its_connection_stays() {
    covers!(UI: "CON-110");
    let rig = Rig::open();
    let mut stage = kept(&rig);
    rig.network.loses_the_project(PROJECT);
    press(&rig, &mut stage, "Refresh the project list");
    assert_says(&mut stage, "The credential reaches 1 project.");
    let one = "1 connection of this credential has a project that is not in the list";
    assert_says(&mut stage, one);
    let its = "Its project, demo-project, was not in the last list";
    assert_says(&mut stage, its);
    let connections = rig.connections();
    assert_eq!(connections.len(), 1, "it is never removed");
    assert!(connections[0].project_gone);
    press(&rig, &mut stage, "Home");
    assert_says(&mut stage, "Not in the last project list.");

    rig.open_project(&mut stage, "demo-project");
    rig.network.has_projects(0);
    press(&rig, &mut stage, "Refresh the project list");
    assert_says(&mut stage, "The credential reaches 0 projects.");
    assert_eq!(rig.connections().len(), 1);
}
