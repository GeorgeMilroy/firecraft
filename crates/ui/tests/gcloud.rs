//! Interface tests of the Google Cloud CLI method of Add connection (CON-001, CON-002, CON-003,
//! CON-020, CON-022, CON-125, SEC-010, SEC-118, SEC-121, SEC-126): the location, its
//! confirmation, the account, keeping or declining it, and each failure with its command. The
//! engine's `gcloud` is the ports' `FakeProcess`; no program is started and no host is reached.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use common::gcloud::{Clouding, GCLOUD, Info, OTHER, PROJECT, USER};
use common::{Shell, activate, copies, has};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::connections::view::{ConnectionState, MethodName, Tag};
use firecraft_ports::PlatformKind;
use firecraft_ports::system::process::{NamedFile, SignInFiles};
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::appearance::ThemeChoice;

const HEIGHT: f32 = 2400.0;
const WIDE: f32 = 1280.0;

fn everything(harness: &Shell) -> String {
    let mut text = String::new();
    for node in harness.root().children_recursive() {
        let node = node.accesskit_node();
        for part in [node.label(), node.value(), node.description()]
            .into_iter()
            .flatten()
        {
            text.push_str(&part);
            text.push('\n');
        }
    }
    text
}

fn says(harness: &Shell, fragment: &str) -> bool {
    everything(harness).contains(fragment)
}

fn visible<'h>(harness: &'h Shell, role: Role, label: &str) -> egui_kittest::Node<'h> {
    let wanted = label.to_owned();
    let mut nodes: Vec<_> = harness
        .query_all_by(move |node| {
            node.role() == role
                && !node.is_hidden()
                && node.label().as_deref() == Some(wanted.as_str())
        })
        .collect();
    assert!(!nodes.is_empty(), "no visible {role:?} labelled {label:?}");
    nodes.remove(0)
}

fn enabled(harness: &Shell, label: &str) -> bool {
    !visible(harness, Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

fn press(clouding: &Clouding, harness: &mut Shell, label: &str) {
    visible(harness, Role::Button, label).click_accesskit();
    harness.run_ok();
    clouding.settle(harness);
}

fn type_into(harness: &mut Shell, label: &str, text: &str) {
    visible(harness, Role::TextInput, label).focus();
    harness.run_ok();
    harness.event(egui::Event::Text(text.to_owned()));
    harness.run_ok();
}

/// Add connection open at the Google Cloud CLI method; the location is examined.
fn method(clouding: &Clouding) -> Shell {
    let mut harness = clouding.mount(WIDE, HEIGHT);
    press(clouding, &mut harness, "Add project");
    press(clouding, &mut harness, "Use the Google Cloud CLI sign-in");
    harness
}

/// Through the location's confirmation to the account.
fn to_account(clouding: &Clouding, harness: &mut Shell) {
    clouding.signed_in();
    press(clouding, harness, "Run this program");
}

#[test]
fn the_method_says_what_it_needs_and_on_the_web_that_it_needs_the_desktop_app() {
    covers!(UI: "CON-001");
    let clouding = Clouding::new();
    let mut harness = clouding.mount(WIDE, HEIGHT);
    press(&clouding, &mut harness, "Add project");
    assert!(says(
        &harness,
        "Needs the Google Cloud CLI on this computer, signed in to your account."
    ));
    assert!(enabled(&harness, "Use the Google Cloud CLI sign-in"));

    let web = common::adding::Adding::on(PlatformKind::Web);
    let mut harness = web.mount(WIDE, HEIGHT);
    common::adding::open_add(&mut harness);
    assert!(!enabled(&harness, "Use the Google Cloud CLI sign-in"));
    assert!(says(&harness, "Not available here:"));
}

#[test]
fn the_location_is_shown_in_full_and_nothing_runs_before_it_is_confirmed() {
    covers!(UI: "CON-125");
    let clouding = Clouding::new();
    clouding.group_can_write();
    let harness = method(&clouding);
    assert!(says(&harness, GCLOUD));
    assert!(says(
        &harness,
        "A group of users other than you can change this program"
    ));
    assert!(
        clouding.process.runs().is_empty(),
        "nothing runs before the confirmation"
    );
    assert!(has(&harness, Role::Button, "Run this program"));
}

#[test]
fn the_account_is_shown_then_kept_with_a_project_and_a_tag_and_tested() {
    covers!(UI: "CON-020", "CON-003", "CON-002");
    let clouding = Clouding::new();
    let mut harness = method(&clouding);
    to_account(&clouding, &mut harness);
    assert!(says(&harness, USER), "{}", everything(&harness));
    assert!(
        clouding.connections().is_empty(),
        "nothing before the user keeps it"
    );
    // No tag at first: keeping waits for one.
    type_into(&mut harness, "Project ID", PROJECT);
    assert!(!enabled(&harness, "Keep and test"));
    activate(&mut harness, Role::RadioButton, "Development");
    press(&clouding, &mut harness, "Keep and test");
    assert!(
        says(&harness, "Connection saved: demo-project."),
        "{}",
        everything(&harness)
    );
    let saved = clouding.connections();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].method, MethodName::Gcloud);
    assert_eq!(saved[0].environment, Tag::Development);
    press(&clouding, &mut harness, "Done");
    assert_eq!(
        harness.state().0.active_connection(),
        Some(saved[0].id.as_str())
    );
}

#[test]
fn the_account_s_projects_are_listed_and_one_is_chosen_from_the_list() {
    covers!(UI: "CON-020", "CON-024");
    let clouding = Clouding::new();
    let mut harness = method(&clouding);
    to_account(&clouding, &mut harness);
    clouding.prints();
    press(&clouding, &mut harness, "List the account's projects");
    activate(&mut harness, Role::RadioButton, PROJECT);
    clouding.settle(&mut harness);
    activate(&mut harness, Role::RadioButton, "Staging");
    press(&clouding, &mut harness, "Keep and test");
    assert_eq!(clouding.connections()[0].project_id, PROJECT);
}

#[test]
fn an_unknown_account_is_said_and_declining_keeps_nothing() {
    covers!(UI: "CON-020");
    let clouding = Clouding::new();
    clouding.info(Info::NoAddress);
    let mut harness = method(&clouding);
    to_account(&clouding, &mut harness);
    assert!(says(&harness, "could not be learned"));
    press(&clouding, &mut harness, "Decline");
    assert!(says(&harness, "Nothing was kept."));
    assert!(clouding.connections().is_empty());
}

#[test]
fn a_cli_that_is_not_found_or_not_signed_in_shows_the_command_to_run_and_never_its_output() {
    covers!(UI: "CON-022");
    let clouding = Clouding::new();
    clouding.without_gcloud();
    let mut harness = method(&clouding);
    assert!(says(
        &harness,
        "The Google Cloud CLI was not found on this computer."
    ));
    assert!(says(&harness, "gcloud"), "the command is shown");
    press(&clouding, &mut harness, "Copy the command");
    assert!(
        copies(&harness)
            .iter()
            .any(|copied| copied.starts_with("gcloud"))
    );

    let clouding = Clouding::new();
    let mut harness = method(&clouding);
    clouding.not_signed_in();
    press(&clouding, &mut harness, "Run this program");
    assert!(says(&harness, "The Google Cloud CLI is not signed in."));
    assert!(!says(&harness, "synthetic-output-that-must-not-show"));
    assert!(clouding.connections().is_empty());
}

#[test]
fn another_location_can_be_typed() {
    covers!(UI: "CON-125");
    let clouding = Clouding::new();
    let mut harness = method(&clouding);
    type_into(&mut harness, "Another location", "/opt/elsewhere/gcloud");
    press(&clouding, &mut harness, "Use this location");
    assert!(
        clouding
            .process
            .looked_at()
            .iter()
            .any(|place| place == "/opt/elsewhere/gcloud")
    );
}

#[test]
fn a_long_location_is_shown_whole_and_confirmed_by_its_whole_path() {
    covers!(UI: "SEC-126");
    let folders: Vec<String> = (0..24).map(|at| format!("folder-{at:02}")).collect();
    let long = format!("/home/someone/{}/gcloud", folders.join("/"));
    assert!(long.chars().count() > 200, "longer than a cut value");
    let clouding = Clouding::new();
    clouding.gcloud_at(&long);
    let mut harness = method(&clouding);
    type_into(&mut harness, "Another location", &long);
    press(&clouding, &mut harness, "Use this location");
    // The whole path, never a cut one, is shown where it is confirmed: as text, not only in the
    // field it was typed into.
    let wanted = long.clone();
    assert!(
        harness
            .query_all_by(move |node| {
                node.role() != Role::TextInput
                    && [node.label(), node.value()]
                        .into_iter()
                        .flatten()
                        .any(|text| text.contains(wanted.as_str()))
            })
            .next()
            .is_some(),
        "{}",
        everything(&harness)
    );
    // Confirming sends the whole path, which the engine compares exactly.
    to_account(&clouding, &mut harness);
    assert!(says(&harness, USER), "{}", everything(&harness));
}

// ----- snapshots -------------------------------------------------------------------------------

type Screen = fn(&Clouding, &mut Shell);

fn screens() -> Vec<(&'static str, Screen)> {
    vec![
        ("location", |clouding, harness| {
            clouding.group_can_write();
            press(clouding, harness, "Add project");
            press(clouding, harness, "Use the Google Cloud CLI sign-in");
        }),
        ("account", |clouding, harness| {
            press(clouding, harness, "Add project");
            press(clouding, harness, "Use the Google Cloud CLI sign-in");
            to_account(clouding, harness);
        }),
        ("failed", |clouding, harness| {
            press(clouding, harness, "Add project");
            press(clouding, harness, "Use the Google Cloud CLI sign-in");
            clouding.not_signed_in();
            press(clouding, harness, "Run this program");
        }),
        ("suggestions", |clouding, harness| {
            clouding.process.set_sign_in_files(SignInFiles {
                application_default_credentials: true,
                credentials_file: Some(NamedFile {
                    path: NAMED_KEY.to_owned(),
                    exists: true,
                }),
            });
            press(clouding, harness, "Add project");
        }),
        ("offered-account", |clouding, harness| {
            clouding.info(Info::NoAddress);
            kept(clouding, harness, PROJECT);
            clouding.info(Info::User);
            later(clouding);
            clouding.prints();
            press(clouding, harness, "Test again");
        }),
        ("location-again", |clouding, harness| {
            kept(clouding, harness, PROJECT);
            clouding.program_changed();
            later(clouding);
            press(clouding, harness, "Test again");
            press(clouding, harness, "Confirm the location again");
        }),
        ("switch-account", |clouding, harness| {
            kept(clouding, harness, PROJECT);
            clouding.info(Info::Other);
            later(clouding);
            clouding.prints();
            press(clouding, harness, "Test again");
            press(clouding, harness, "Use this account");
        }),
        ("project-gone", |clouding, harness| {
            kept(clouding, harness, PROJECT);
            clouding.project_deleted();
            press(clouding, harness, "Refresh the project list");
        }),
    ]
}

#[test]
fn each_screen_in_both_themes_at_two_widths() {
    covers!(UI: "CON-020", "CON-022", "CON-125", "UX-120");
    let mut failures = Vec::new();
    for (subject, screen) in screens() {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in [360.0, 1280.0] {
                let mut clouding = Clouding::new();
                clouding.rig.preferences.theme = theme;
                let mut harness = clouding.mount(width, 1400.0);
                let mut preferences = harness.state().0.preferences();
                preferences.theme = theme;
                harness.state_mut().0.set_preferences(preferences);
                clouding.settle(&mut harness);
                screen(&clouding, &mut harness);
                harness.remove_cursor();
                harness.run_ok();
                let problems = firecraft_testkit::ui::tree::problems(&harness);
                assert!(problems.is_empty(), "{subject} {width}: {problems:#?}");
                let name = snapshot_name(
                    &format!("gcloud-{subject}"),
                    &Mount::new(width).theme(theme),
                );
                if let Err(error) = snapshot(&harness, &name) {
                    failures.push(format!("{name}: {error}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}

// ----- the connection screens, completed --------------------------------------------------------

/// The key file `GOOGLE_APPLICATION_CREDENTIALS` names in the tests.
const NAMED_KEY: &str = "/home/someone/keys/demo-project-key.json";

/// A Google Cloud CLI connection to `project`, kept with the Development tag and tested, then
/// open on its overview.
fn kept(clouding: &Clouding, harness: &mut Shell, project: &str) {
    press(clouding, harness, "Add project");
    press(clouding, harness, "Use the Google Cloud CLI sign-in");
    to_account(clouding, harness);
    type_into(harness, "Project ID", project);
    activate(harness, Role::RadioButton, "Development");
    clouding.prints();
    press(clouding, harness, "Keep and test");
    assert!(
        has(harness, Role::Button, "Done"),
        "{}",
        everything(harness)
    );
    press(clouding, harness, "Done");
}

/// Two hours on: the token the CLI printed has expired, so the next use runs it again.
fn later(clouding: &Clouding) {
    clouding
        .rig
        .clock
        .advance(std::time::Duration::from_secs(2 * 60 * 60));
}

#[test]
fn what_the_device_holds_is_offered_and_nothing_is_run_or_read_before_it_is_confirmed() {
    covers!(UI: "CON-126");
    let clouding = Clouding::new();
    clouding.process.set_sign_in_files(SignInFiles {
        application_default_credentials: true,
        credentials_file: Some(NamedFile {
            path: NAMED_KEY.to_owned(),
            exists: true,
        }),
    });
    let mut harness = clouding.mount(WIDE, HEIGHT);
    press(&clouding, &mut harness, "Add project");
    assert!(
        says(&harness, "Found on this computer"),
        "{}",
        everything(&harness)
    );
    assert!(says(&harness, GCLOUD));
    assert!(says(&harness, NAMED_KEY));
    assert!(says(&harness, "Nothing of these was run or read"));
    assert!(clouding.process.sign_in_files_asked() > 0);
    assert!(
        clouding.process.runs().is_empty(),
        "nothing runs to find them"
    );

    // The Google Cloud CLI leads to its location, still not run.
    press(&clouding, &mut harness, "Use the Google Cloud CLI found");
    assert!(has(&harness, Role::Button, "Run this program"));
    assert!(clouding.process.runs().is_empty());

    // The key file leads to the key method, and is read only when the user asks.
    let clouding = Clouding::new();
    clouding.process.set_sign_in_files(SignInFiles {
        application_default_credentials: false,
        credentials_file: Some(NamedFile {
            path: NAMED_KEY.to_owned(),
            exists: true,
        }),
    });
    let picker_of = clouding.rig.files.clone().unwrap();
    let mut harness = clouding.mount(WIDE, HEIGHT);
    press(&clouding, &mut harness, "Add project");
    assert!(
        !says(&harness, "Use the Google Cloud CLI found"),
        "no sign-in, no offer"
    );
    press(&clouding, &mut harness, "Use the key file found");
    assert!(
        says(&harness, "It has not been read"),
        "{}",
        everything(&harness)
    );
    assert!(
        picker_of.dropped_requests().is_empty(),
        "read before the user asked"
    );
    press(&clouding, &mut harness, "Read this key file");
    assert_eq!(
        picker_of.dropped_requests(),
        vec![std::path::PathBuf::from(NAMED_KEY)]
    );
}

#[test]
fn nothing_is_offered_on_the_web() {
    covers!(UI: "CON-126");
    let web = common::adding::Adding::on(PlatformKind::Web);
    let mut harness = web.mount(WIDE, HEIGHT);
    common::adding::open_add(&mut harness);
    assert!(!says(&harness, "Found on this computer"));
}

#[test]
fn running_the_program_is_a_caution_and_cancel_has_the_focus() {
    covers!(UI: "SEC-126");
    let clouding = Clouding::new();
    let mut harness = clouding.mount(WIDE, HEIGHT);
    press(&clouding, &mut harness, "Add project");
    // From the keyboard: the method's button has the focus and goes with the step it opens.
    visible(&harness, Role::Button, "Use the Google Cloud CLI sign-in").focus();
    harness.run_ok();
    harness.key_press(egui::Key::Enter);
    harness.run_ok();
    clouding.settle(&mut harness);
    assert!(has(&harness, Role::Button, "Run this program"));
    // Enter, the next key pressed, acts on the focus: Cancel closes, and nothing was run.
    harness.key_press(egui::Key::Enter);
    harness.run_ok();
    clouding.settle(&mut harness);
    assert!(
        !has(&harness, Role::Dialog, "Add connection"),
        "Enter did not reach Cancel: {}",
        everything(&harness)
    );
    assert!(clouding.process.runs().is_empty(), "the program was run");
}

#[test]
fn the_decision_says_how_long_it_waits() {
    covers!(UI: "CON-132");
    let clouding = Clouding::new();
    let mut harness = method(&clouding);
    to_account(&clouding, &mut harness);
    let shown = everything(&harness);
    // The engine's own time, ten minutes (CON-132).
    assert!(
        shown.contains("The choice waits up to 10 minutes; then it is dropped"),
        "{shown}"
    );
}

#[test]
fn an_account_the_cli_now_names_is_offered_and_used_only_when_the_user_says_so() {
    // CON-021 has no UI in its Verify cell: a unit marker until it has.
    covers!(UI: "CON-021");
    // A connection kept while the account was unknown, tested once the CLI names one.
    let offered = || {
        let clouding = Clouding::new();
        clouding.info(Info::NoAddress);
        let mut harness = clouding.mount(WIDE, HEIGHT);
        kept(&clouding, &mut harness, PROJECT);
        assert_eq!(clouding.connections()[0].principal, None);
        clouding.info(Info::User);
        later(&clouding);
        clouding.prints();
        press(&clouding, &mut harness, "Test again");
        (clouding, harness)
    };

    let (clouding, mut harness) = offered();
    assert!(says(&harness, USER), "{}", everything(&harness));
    assert_eq!(
        clouding.connections()[0].principal,
        None,
        "used before the user said so"
    );
    press(&clouding, &mut harness, "Use this account");
    assert_eq!(
        clouding.connections()[0]
            .principal
            .as_ref()
            .map(|principal| principal.shown.as_str()),
        Some(USER)
    );

    // Keep waiting leaves the account unknown, and the same account is not offered again in
    // this session.
    let (clouding, mut harness) = offered();
    press(&clouding, &mut harness, "Keep waiting");
    assert!(!has(&harness, Role::Button, "Use this account"));
    assert!(says(
        &harness,
        "is not offered again until FireCraft starts again"
    ));
    later(&clouding);
    clouding.prints();
    press(&clouding, &mut harness, "Test again");
    assert!(!has(&harness, Role::Button, "Use this account"));
    assert_eq!(clouding.connections()[0].principal, None);
}

/// A connection confirmed for [`USER`], tested once the CLI is signed in to [`OTHER`]: its
/// overview names both accounts.
fn switched_away() -> (Clouding, Shell) {
    let clouding = Clouding::new();
    let mut harness = clouding.mount(WIDE, HEIGHT);
    kept(&clouding, &mut harness, PROJECT);
    assert_eq!(principal(&clouding).as_deref(), Some(USER));
    clouding.info(Info::Other);
    later(&clouding);
    clouding.prints();
    press(&clouding, &mut harness, "Test again");
    assert!(
        says(
            &harness,
            &format!("not to this connection's account {USER}")
        ),
        "{}",
        everything(&harness)
    );
    (clouding, harness)
}

fn principal(clouding: &Clouding) -> Option<String> {
    clouding.connections()[0]
        .principal
        .as_ref()
        .map(|principal| principal.shown.clone())
}

/// The dialog of the switch, by its title.
const SWITCH: &str = "Use this account for demo-project?";

#[test]
fn use_this_account_names_both_accounts_and_switches_only_once_confirmed() {
    // CON-021 has no UI in its Verify cell: a plain marker until it has.
    covers!("CON-021");
    let (clouding, mut harness) = switched_away();
    press(&clouding, &mut harness, "Use this account");
    // The engine was asked for both accounts, and nothing was saved.
    assert!(
        has(&harness, Role::Dialog, SWITCH),
        "{}",
        everything(&harness)
    );
    assert_eq!(
        principal(&clouding).as_deref(),
        Some(USER),
        "saved before the confirmation"
    );
    let shown = everything(&harness);
    assert!(
        shown.contains(&format!(
            "demo-project was confirmed for the account {USER}, and the Google Cloud CLI is now \
             signed in to {OTHER}."
        )),
        "{shown}"
    );
    assert!(shown.contains("FireCraft then uses its tokens"), "{shown}");
    // Cancel has the first focus, as in every caution.
    assert_eq!(
        harness
            .query_all_by_role(Role::Button)
            .find(|node| node.is_focused())
            .and_then(|node| node.accesskit_node().label()),
        Some("Cancel".to_owned())
    );
    let dialog_buttons: Vec<_> = harness
        .query_all_by_role(Role::Button)
        .filter(|node| node.accesskit_node().label().as_deref() == Some("Use this account"))
        .collect();
    dialog_buttons.last().unwrap().click_accesskit();
    harness.run_ok();
    clouding.settle(&mut harness);
    assert!(!has(&harness, Role::Dialog, SWITCH));
    assert_eq!(principal(&clouding).as_deref(), Some(OTHER));
    assert!(says(
        &harness,
        &format!("demo-project now uses the account {OTHER}.")
    ));
}

#[test]
fn cancelling_the_switch_sends_nothing_and_keeps_the_account() {
    covers!("CON-021");
    let (clouding, mut harness) = switched_away();
    press(&clouding, &mut harness, "Use this account");
    assert!(has(&harness, Role::Dialog, SWITCH));
    press(&clouding, &mut harness, "Cancel");
    assert!(!has(&harness, Role::Dialog, SWITCH));
    assert_eq!(principal(&clouding).as_deref(), Some(USER));
    assert!(says(
        &harness,
        &format!("not to this connection's account {USER}")
    ));
}

#[test]
fn accounts_that_changed_while_the_switch_was_asked_close_it_and_say_so() {
    covers!("CON-021");
    let (clouding, mut harness) = switched_away();
    press(&clouding, &mut harness, "Use this account");
    assert!(has(&harness, Role::Dialog, SWITCH));
    // Meanwhile the CLI is signed in to the connection's own account again.
    clouding.info(Info::User);
    later(&clouding);
    clouding.prints();
    let _ = clouding.engine_test();
    let dialog_buttons: Vec<_> = harness
        .query_all_by_role(Role::Button)
        .filter(|node| node.accesskit_node().label().as_deref() == Some("Use this account"))
        .collect();
    dialog_buttons.last().unwrap().click_accesskit();
    harness.run_ok();
    clouding.settle(&mut harness);
    assert!(!has(&harness, Role::Dialog, SWITCH));
    assert_eq!(principal(&clouding).as_deref(), Some(USER));
    assert!(
        says(
            &harness,
            "The accounts changed meanwhile, so the account was not switched."
        ),
        "{}",
        everything(&harness)
    );
}

#[test]
fn a_changed_program_is_not_run_and_its_location_is_confirmed_again() {
    covers!(UI: "CON-053", "SEC-126");
    let clouding = Clouding::new();
    let mut harness = clouding.mount(WIDE, HEIGHT);
    kept(&clouding, &mut harness, PROJECT);
    let runs = clouding.process.runs().len();
    clouding.program_changed();
    later(&clouding);
    press(&clouding, &mut harness, "Test again");
    assert_eq!(
        clouding.process.runs().len(),
        runs,
        "a changed program was run"
    );
    let shown = everything(&harness);
    assert!(shown.contains("Needs attention"), "{shown}");
    assert!(shown.contains("changed since you confirmed it"), "{shown}");
    press(&clouding, &mut harness, "Confirm the location again");
    assert!(says(
        &harness,
        "changed since you confirmed it, so it was not run"
    ));
    assert!(has(&harness, Role::Button, "Run this program"));
    clouding.signed_in();
    press(&clouding, &mut harness, "Run this program");
    assert!(
        says(
            &harness,
            "The location was confirmed again: 1 connection runs this program"
        ),
        "{}",
        everything(&harness)
    );
    assert!(has(&harness, Role::Button, "Done"));
    assert!(!has(&harness, Role::Button, "Cancel"), "Done stands alone");
}

/// An imported connection is given the program and its account in the same dialog, once both are
/// confirmed; what its file says of the account is told as that, and No leaves it as it was.
#[test]
fn an_imported_connection_is_given_the_account_only_when_the_user_says_so() {
    covers!(UI: "LOC-041", "CON-101", "CON-125");
    for answer in ["Decline", "Use this account"] {
        let clouding = Clouding::new();
        let mut harness = clouding.mount(WIDE, HEIGHT);
        clouding.import_one("Imported", OTHER);
        clouding.settle(&mut harness);
        let before = clouding.connections();
        visible(&harness, Role::Button, "Actions for Imported").click_accesskit();
        harness.run_ok();
        activate(&mut harness, Role::MenuItem, "Confirm the location");
        clouding.settle(&mut harness);
        assert!(says(&harness, GCLOUD), "{}", everything(&harness));
        assert!(clouding.process.runs().is_empty());
        to_account(&clouding, &mut harness);
        let shown = everything(&harness);
        for wanted in [
            "Give Imported this account?",
            "is only what its file says",
            "Not known",
            OTHER,
            USER,
            PROJECT,
            "Allowed, the connection is not read-only",
        ] {
            assert!(shown.contains(wanted), "{wanted}: {shown}");
        }
        assert_eq!(clouding.connections(), before);
        press(&clouding, &mut harness, answer);
        if answer == "Decline" {
            assert!(says(&harness, "Nothing was kept."));
            assert_eq!(clouding.connections(), before);
            continue;
        }
        assert!(says(&harness, "uses the Google Cloud CLI's sign-in"));
        assert!(has(&harness, Role::Button, "Done"));
        let now = clouding.connections().remove(0);
        assert_eq!(now.state, ConnectionState::Ready);
        assert_eq!(now.principal.unwrap().shown, USER);
    }
}

/// A connection that got another tag while the question was open is given nothing (SEC-051).
#[test]
fn an_imported_connection_that_changed_meanwhile_is_given_nothing() {
    covers!(UI: "LOC-041", "SEC-051");
    let clouding = Clouding::new();
    let mut harness = clouding.mount(WIDE, HEIGHT);
    clouding.import_one("Imported", OTHER);
    clouding.settle(&mut harness);
    visible(&harness, Role::Button, "Actions for Imported").click_accesskit();
    harness.run_ok();
    activate(&mut harness, Role::MenuItem, "Confirm the location");
    clouding.settle(&mut harness);
    to_account(&clouding, &mut harness);
    clouding.becomes_production("Imported");
    clouding.settle(&mut harness);
    assert!(says(&harness, "Imported was changed or removed meanwhile"));
    assert!(!has(&harness, Role::Button, "Use this account"));
    let now = clouding.connections().remove(0);
    assert!(now.credential.is_none());
}

#[test]
fn a_cli_that_is_signed_out_needs_attention_with_the_command_on_home() {
    covers!(UI: "CON-053");
    let clouding = Clouding::new();
    let mut harness = clouding.mount(WIDE, HEIGHT);
    kept(&clouding, &mut harness, PROJECT);
    later(&clouding);
    clouding.not_signed_in();
    press(&clouding, &mut harness, "Test again");
    activate(&mut harness, Role::Button, "Home");
    clouding.settle(&mut harness);
    let shown = everything(&harness);
    assert!(shown.contains("Needs attention"), "{shown}");
    assert!(
        shown.contains("gcloud auth application-default login"),
        "the next step names the command: {shown}"
    );
    assert!(!shown.contains("synthetic-output-that-must-not-show"));
}

#[test]
fn the_overview_says_the_credential_when_it_was_added_and_used_and_how_to_revoke_it() {
    covers!(UI: "SEC-009", "ARC-072");
    let clouding = Clouding::new();
    let mut harness = clouding.mount(WIDE, HEIGHT);
    kept(&clouding, &mut harness, PROJECT);
    clouding
        .rig
        .clock
        .advance(std::time::Duration::from_secs(2 * 60 * 60));
    harness.run_ok();
    let shown = everything(&harness);
    assert!(
        shown.contains("The Google Cloud CLI's application default sign-in"),
        "{shown}"
    );
    assert!(
        shown.contains("2 hours ago (1970-01-01 00:00 UTC)"),
        "{shown}"
    );
    assert!(
        shown.contains("gcloud auth application-default revoke"),
        "{shown}"
    );
    assert!(
        shown.contains("Last tested 1970-01-01 00:00 UTC"),
        "{shown}"
    );
}

#[test]
fn refreshing_the_project_list_marks_a_connection_whose_project_is_gone() {
    covers!(UI: "CON-110");
    let clouding = Clouding::new();
    let mut harness = clouding.mount(WIDE, HEIGHT);
    kept(&clouding, &mut harness, PROJECT);
    clouding.project_deleted();
    press(&clouding, &mut harness, "Refresh the project list");
    let shown = everything(&harness);
    assert!(
        shown.contains("The credential reaches 0 projects."),
        "{shown}"
    );
    assert!(
        shown.contains("1 connection of this credential has a project that is not in the list"),
        "{shown}"
    );
    assert!(
        shown.contains("Its project, demo-project, was not in the last list"),
        "{shown}"
    );
    assert!(clouding.connections()[0].project_gone, "marked");
    assert_eq!(clouding.connections().len(), 1, "never removed");
    activate(&mut harness, Role::Button, "Home");
    clouding.settle(&mut harness);
    assert!(says(&harness, "Not in the last project list"));
}

#[test]
fn first_run_offers_what_the_device_holds_and_leads_to_its_method() {
    covers!(UI: "CON-126", "UX-165");
    let mut clouding = Clouding::new();
    clouding.rig.first_run = true;
    clouding.process.set_sign_in_files(SignInFiles {
        application_default_credentials: true,
        credentials_file: None,
    });
    let mut harness = clouding.mount(WIDE, HEIGHT);
    clouding.settle(&mut harness);
    assert!(
        says(&harness, "Connect a real project"),
        "{}",
        everything(&harness)
    );
    assert!(says(&harness, "Found on this computer"));
    assert!(clouding.process.runs().is_empty());
    press(&clouding, &mut harness, "Use the Google Cloud CLI found");
    assert!(has(&harness, Role::Button, "Run this program"));
    assert!(clouding.process.runs().is_empty());
}

#[test]
fn from_first_run_add_connection_says_that_security_rules_do_not_apply() {
    covers!(UI: "CON-107");
    let mut clouding = Clouding::new();
    clouding.rig.first_run = true;
    clouding.process.set_sign_in_files(SignInFiles {
        application_default_credentials: true,
        credentials_file: None,
    });
    let mut harness = clouding.mount(WIDE, HEIGHT);
    clouding.settle(&mut harness);
    press(&clouding, &mut harness, "Use the Google Cloud CLI found");
    // The chooser was skipped: the method's first step says it, once.
    let shown = everything(&harness);
    assert_eq!(
        shown
            .matches("your Security Rules do not apply to what it reads or writes")
            .count(),
        1,
        "{shown}"
    );
}
