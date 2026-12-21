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

use common::gcloud::{Clouding, GCLOUD, Info, PROJECT, USER};
use common::{Shell, activate, copies, has};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::connections::view::{MethodName, Tag};
use firecraft_ports::PlatformKind;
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
