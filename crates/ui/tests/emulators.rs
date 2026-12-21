//! Interface tests of the Firebase emulators (CON-001, CON-002, CON-030, CON-031, CON-034,
//! CON-035, CON-120, CON-122, CON-123, CON-127, SEC-022, SEC-051): the method of Add connection,
//! the emulators discovery found on Home, an emulator connection's overview and the "not
//! encrypted" marker. The engine reaches emulators played by a fake that answers as each
//! emulator does; nothing real is started or reached.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use common::emulators::{AUTHENTICATION, Emulating, FIRESTORE, OTHER_HOST, OTHER_PROJECT, PROJECT};
use common::{Shell, activate, has};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::connections::emulators::Running;
use firecraft_engine::connections::view::{MethodName, Tag};
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::appearance::ThemeChoice;

/// Tall enough that the whole dialog is on screen.
const HEIGHT: f32 = 2400.0;
const WIDE: f32 = 1280.0;

// ----- helpers ---------------------------------------------------------------------------------

/// Every name, value and description in the accessibility tree, one per line.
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

/// The one visible node with `role` and `label`.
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

fn press(emulating: &Emulating, harness: &mut Shell, label: &str) {
    visible(harness, Role::Button, label).click_accesskit();
    harness.run_ok();
    emulating.settle(harness);
}

fn toggle(emulating: &Emulating, harness: &mut Shell, label: &str) {
    visible(harness, Role::CheckBox, label).click_accesskit();
    harness.run_ok();
    emulating.settle(harness);
}

fn checked(harness: &Shell, label: &str) -> bool {
    visible(harness, Role::CheckBox, label)
        .accesskit_node()
        .toggled()
        .is_some_and(|toggled| toggled == egui::accesskit::Toggled::True)
}

fn value_of(harness: &Shell, label: &str) -> String {
    visible(harness, Role::TextInput, label)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Replaces the text of the field `label` with `text`.
fn retype(harness: &mut Shell, label: &str, text: &str) {
    visible(harness, Role::TextInput, label).focus();
    harness.run_ok();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run_ok();
    harness.event(egui::Event::Text(text.to_owned()));
    harness.run_ok();
}

/// Add connection open at the emulators method; discovery has run.
fn method(emulating: &Emulating, width: f32) -> Shell {
    let mut harness = emulating.mount(width, HEIGHT);
    press(emulating, &mut harness, "Add project");
    assert!(has(&harness, Role::Dialog, "Add connection"));
    press(emulating, &mut harness, "Connect to the emulators");
    harness
}

/// Goes to Home, as its button in the rail does.
fn go_home(emulating: &Emulating, harness: &mut Shell) {
    activate(harness, Role::Button, "Home");
    emulating.settle(harness);
}

/// Leaves only Cloud Firestore chosen.
fn only_firestore(emulating: &Emulating, harness: &mut Shell) {
    for service in ["Authentication", "Realtime Database", "Cloud Storage"] {
        if checked(harness, service) {
            toggle(emulating, harness, service);
        }
    }
}

// ----- the method ------------------------------------------------------------------------------

#[test]
fn the_method_is_offered_on_both_platforms_prefilled_with_the_default_ports_and_tagged_local() {
    covers!(UI: "CON-001", "CON-031", "SEC-051");
    let emulating = Emulating::new();
    let harness = method(&emulating, WIDE);
    for (service, address) in [
        ("Cloud Firestore", "127.0.0.1:8080"),
        ("Authentication", "127.0.0.1:9099"),
        ("Realtime Database", "127.0.0.1:9000"),
        ("Cloud Storage", "127.0.0.1:9199"),
    ] {
        assert!(checked(&harness, service), "{service}");
        assert_eq!(value_of(&harness, &format!("{service} address")), address);
    }
    // The tag is shown, and no tag can be chosen.
    assert!(says(&harness, "always tagged Local"));
    assert!(
        harness
            .query_all_by_role(Role::RadioButton)
            .next()
            .is_none()
    );

    let web = Emulating::on(PlatformKind::Web);
    let mut harness = web.mount(WIDE, HEIGHT);
    press(&web, &mut harness, "Add project");
    assert!(enabled(&harness, "Connect to the emulators"));
}

#[test]
fn an_emulator_added_by_hand_is_saved_as_local_tested_and_opened() {
    covers!(UI: "CON-031", "CON-002", "SEC-051");
    let emulating = Emulating::new();
    emulating.suite.firestore_runs(FIRESTORE);
    let mut harness = method(&emulating, WIDE);
    only_firestore(&emulating, &mut harness);
    retype(&mut harness, "Project ID", PROJECT);
    press(&emulating, &mut harness, "Add and test");
    assert!(says(
        &harness,
        "Connection saved: demo-project. It is tagged Local."
    ));
    assert!(says(&harness, "Reachable"));
    assert!(says(&harness, "http://127.0.0.1:8080"));
    let saved = emulating.connections();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].method, MethodName::Emulator);
    assert_eq!(saved[0].environment, Tag::Local);
    assert_eq!(saved[0].emulators.len(), 1);
    press(&emulating, &mut harness, "Done");
    assert_eq!(
        harness.state().0.active_connection(),
        Some(saved[0].id.as_str())
    );
}

#[test]
fn a_stopped_emulator_is_saved_and_the_test_says_each_one_in_words() {
    covers!(UI: "CON-002", "CON-034");
    let emulating = Emulating::new();
    emulating.suite.firestore_runs(FIRESTORE);
    emulating.suite.something_else_at(AUTHENTICATION);
    let mut harness = method(&emulating, WIDE);
    retype(&mut harness, "Project ID", PROJECT);
    press(&emulating, &mut harness, "Add and test");
    assert!(says(&harness, "Connection saved"));
    assert!(says(&harness, "Reachable"));
    assert!(says(&harness, "Something else answers"));
    assert!(says(&harness, "Not running"));
    assert!(says(&harness, "the emulator is not running"));
    assert_eq!(emulating.connections()[0].emulators.len(), 4);
}

#[test]
fn the_project_the_emulators_run_for_is_used_and_another_typed_is_refused_by_name() {
    covers!(UI: "CON-120");
    let emulating = Emulating::new();
    emulating.suite.firestore_runs(FIRESTORE);
    emulating.suite.hub_lists_firestore();
    let mut harness = method(&emulating, WIDE);
    only_firestore(&emulating, &mut harness);
    retype(&mut harness, "Project ID", OTHER_PROJECT);
    emulating.settle(&mut harness);
    // The engine's reading of what is typed names the project before anything is sent.
    assert!(
        says(
            &harness,
            "These emulators run for the project demo-project, not demo-other: adding saves \
             nothing."
        ),
        "{}",
        everything(&harness)
    );
    press(&emulating, &mut harness, "Add and test");
    assert!(
        says(
            &harness,
            "these emulators run for the project demo-project, not demo-other"
        ),
        "{}",
        everything(&harness)
    );
    assert!(emulating.connections().is_empty());
    // Left empty, the project is the one the Emulator UI names.
    visible(&harness, Role::TextInput, "Project ID").focus();
    harness.run_ok();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.key_press(egui::Key::Backspace);
    harness.run_ok();
    press(&emulating, &mut harness, "Add and test");
    assert_eq!(emulating.connections()[0].project_id, PROJECT);
}

#[test]
fn without_a_project_named_anywhere_the_user_is_asked_to_type_it() {
    covers!(UI: "CON-120");
    let emulating = Emulating::new();
    emulating.suite.firestore_runs(FIRESTORE);
    let mut harness = method(&emulating, WIDE);
    only_firestore(&emulating, &mut harness);
    press(&emulating, &mut harness, "Add and test");
    assert!(says(&harness, "Type the project ID"));
    assert!(emulating.connections().is_empty());
}

// ----- found emulators -------------------------------------------------------------------------

#[test]
fn found_emulators_are_listed_on_home_and_add_leads_to_the_method_prefilled() {
    covers!(UI: "CON-123", "CON-030");
    let emulating = Emulating::new();
    emulating.suite.firestore_runs(FIRESTORE);
    emulating.suite.hub_lists_firestore();
    // The desktop app's run at start, which Home shows without any action of the user's.
    emulating.discover();
    let mut harness = emulating.mount(WIDE, HEIGHT);
    assert!(says(&harness, "Emulators found on this computer"));
    assert!(says(&harness, "Runs for the project demo-project."));
    assert!(emulating.connections().is_empty(), "listing adds nothing");
    press(
        &emulating,
        &mut harness,
        "Add Cloud Firestore at http://127.0.0.1:8080",
    );
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert!(checked(&harness, "Cloud Firestore"));
    assert!(!checked(&harness, "Authentication"));
    assert_eq!(value_of(&harness, "Cloud Firestore address"), FIRESTORE);
    press(&emulating, &mut harness, "Add and test");
    press(&emulating, &mut harness, "Done");
    // Home again: the found emulator names the connection that reaches it.
    go_home(&emulating, &mut harness);
    assert!(says(&harness, "Already reached by demo-project."));
}

/// The emulators method opened from a found emulator on Home skips the method chooser, so its
/// own step says once what the chooser says of Security Rules (CON-107).
#[test]
fn the_emulators_method_from_home_says_that_security_rules_do_not_apply() {
    covers!(UI: "CON-107");
    let emulating = Emulating::new();
    emulating.suite.firestore_runs(FIRESTORE);
    emulating.suite.hub_lists_firestore();
    emulating.discover();
    let mut harness = emulating.mount(WIDE, HEIGHT);
    press(
        &emulating,
        &mut harness,
        "Add Cloud Firestore at http://127.0.0.1:8080",
    );
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert_eq!(
        everything(&harness)
            .matches(
                "FireCraft acts with the IAM permissions of the connection's credential in Google \
                 Cloud, so your Security Rules do not apply to what it reads or writes."
            )
            .count(),
        1,
        "{}",
        everything(&harness)
    );
}

#[test]
fn finding_emulators_can_be_stopped_and_says_what_it_found_and_skipped() {
    covers!(UI: "CON-127", "CON-030");
    let emulating = Emulating::new();
    emulating.suite.hub_hangs();
    let mut harness = method(&emulating, WIDE);
    assert!(says(&harness, "Looking for emulators on this computer"));
    press(&emulating, &mut harness, "Stop looking");
    assert!(says(&harness, "Looking for emulators was stopped."));

    emulating.suite.hub_lists_hosting_only();
    press(&emulating, &mut harness, "Find emulators again");
    assert!(says(&harness, "This run found 0 running emulators."));
    assert!(says(&harness, "1 emulator of another kind"));
    // Discovery found nothing: a state of its own, with the next step (CON-127).
    // Said in the dialog, as one sentence with its next step.
    assert!(says(
        &harness,
        "No running emulator found. Start the emulators"
    ));
    assert!(says(&harness, "firebase emulators:start"));
}

// ----- an emulator connection ------------------------------------------------------------------

#[test]
fn an_emulator_connection_shows_whether_each_emulator_runs_and_checks_again_on_return() {
    covers!(UI: "CON-034", "CON-123");
    let emulating = Emulating::new();
    emulating.suite.firestore_runs(FIRESTORE);
    let mut harness = method(&emulating, WIDE);
    only_firestore(&emulating, &mut harness);
    retype(&mut harness, "Project ID", PROJECT);
    press(&emulating, &mut harness, "Add and test");
    press(&emulating, &mut harness, "Done");
    assert!(says(&harness, "Running"));

    emulating.suite.stops(FIRESTORE);
    go_home(&emulating, &mut harness);
    let entry = emulating.connections()[0].clone();
    assert_eq!(
        entry.emulators[0].running,
        Running::Running,
        "nothing polls"
    );
    harness
        .get_by_role_and_label(Role::Button, &common_name(&entry))
        .click();
    harness.run_ok();
    emulating.settle(&mut harness);
    assert!(says(&harness, "Stopped"), "{}", everything(&harness));
    assert!(says(&harness, "Nothing answers at http://127.0.0.1:8080"));
    assert!(says(&harness, "firebase emulators:start"));
}

/// The accessible name of a Home entry.
fn common_name(view: &firecraft_engine::connections::view::ConnectionView) -> String {
    format!("{}, project {}, Local", view.name, view.project_id)
}

#[test]
fn another_host_is_added_only_after_its_warning_and_keeps_a_not_encrypted_marker() {
    covers!(UI: "CON-035", "SEC-022");
    let emulating = Emulating::new();
    emulating.suite.firestore_runs(OTHER_HOST);
    let mut harness = method(&emulating, WIDE);
    only_firestore(&emulating, &mut harness);
    retype(&mut harness, "Project ID", PROJECT);
    retype(&mut harness, "Cloud Firestore address", OTHER_HOST);
    press(&emulating, &mut harness, "Add and test");
    assert!(says(
        &harness,
        "Not encrypted: requests to http://emulators.example.test:8080"
    ));
    assert!(
        emulating.connections().is_empty(),
        "nothing before the choice"
    );
    assert!(
        emulating
            .suite
            .sent()
            .iter()
            .all(|place| !place.starts_with("emulators."))
    );
    press(&emulating, &mut harness, "Add without encryption");
    assert!(says(&harness, "Connection saved"));
    assert!(says(&harness, "Not encrypted"));
    press(&emulating, &mut harness, "Done");
    // The overview, and Home, keep the marker.
    assert!(says(&harness, "Not encrypted"));
    go_home(&emulating, &mut harness);
    assert!(says(&harness, "Not encrypted"));
    assert!(says(&harness, "Local, not encrypted"));
}

#[test]
fn an_https_address_is_shown_with_its_scheme_and_needs_no_warning() {
    covers!(UI: "CON-122");
    let emulating = Emulating::new();
    emulating
        .suite
        .firestore_runs("emulators.example.test:8443");
    let mut harness = method(&emulating, WIDE);
    only_firestore(&emulating, &mut harness);
    retype(&mut harness, "Project ID", PROJECT);
    retype(
        &mut harness,
        "Cloud Firestore address",
        "https://emulators.example.test:8443",
    );
    press(&emulating, &mut harness, "Add and test");
    assert!(
        says(&harness, "Connection saved"),
        "{}",
        everything(&harness)
    );
    assert!(says(&harness, "https://emulators.example.test:8443"));
    assert!(!says(&harness, "Not encrypted"));
}

#[test]
fn each_address_is_read_by_the_engine_as_it_is_typed_and_the_form_says_what_it_read() {
    covers!(UI: "CON-035", "CON-122", "SEC-022");
    let emulating = Emulating::new();
    let mut harness = method(&emulating, WIDE);
    only_firestore(&emulating, &mut harness);
    // Loopback over plain HTTP is not warned of.
    assert!(!says(&harness, "Not encrypted"));
    // Another host over plain HTTP is, as soon as it is typed, before anything is added.
    retype(&mut harness, "Cloud Firestore address", OTHER_HOST);
    emulating.settle(&mut harness);
    assert!(
        says(
            &harness,
            "Not encrypted: requests to http://emulators.example.test:8080"
        ),
        "{}",
        everything(&harness)
    );
    assert!(emulating.connections().is_empty());
    // Behind TLS it is not.
    retype(
        &mut harness,
        "Cloud Firestore address",
        "https://emulators.example.test:8443",
    );
    emulating.settle(&mut harness);
    assert!(!says(&harness, "Not encrypted"));
    // An address the engine cannot read is refused by name, with where the problem is.
    retype(&mut harness, "Cloud Firestore address", "127.0.0.1:99999");
    emulating.settle(&mut harness);
    assert!(
        says(&harness, "The address of Cloud Firestore cannot be used"),
        "{}",
        everything(&harness)
    );
    assert!(emulating.connections().is_empty());
    assert!(
        emulating
            .suite
            .sent()
            .iter()
            .all(|place| !place.starts_with("emulators.")),
        "reading an address sends nothing to it"
    );
}

#[test]
fn on_the_web_the_page_says_what_the_browser_may_ask_and_looks_only_when_asked() {
    covers!(UI: "CON-030");
    let notice = firecraft_ui::app::capability::local_network_notice();
    let emulating = Emulating::on(PlatformKind::Web);
    let mut harness = method(&emulating, WIDE);
    assert!(says(&harness, &notice), "{}", everything(&harness));
    assert!(
        emulating.suite.sent().is_empty(),
        "nothing is sent before the user asks"
    );
    assert!(has(&harness, Role::Button, "Find emulators"));
    press(&emulating, &mut harness, "Find emulators");
    assert!(!emulating.suite.sent().is_empty());
    assert!(!says(&harness, &notice));
}

#[test]
fn a_browser_that_cannot_reach_this_computer_from_an_https_page_is_not_asked_to() {
    covers!(UI: "CON-030");
    use firecraft_ui::app::capability::{Browser, loopback_blocked_notice};
    let emulating = Emulating::on(PlatformKind::Web);
    let mut harness =
        emulating.mount_with(WIDE, HEIGHT, |app| app.with_browser(Browser::Safari, true));
    press(&emulating, &mut harness, "Add project");
    press(&emulating, &mut harness, "Connect to the emulators");
    assert!(says(&harness, &loopback_blocked_notice()));
    assert!(!has(&harness, Role::Button, "Find emulators"));
    assert!(emulating.suite.sent().is_empty());
    // The same browser over plain HTTP, and the others over HTTPS, are offered Find.
    for (browser, secure) in [(Browser::Safari, false), (Browser::AsksOrAllows, true)] {
        let emulating = Emulating::on(PlatformKind::Web);
        let mut harness =
            emulating.mount_with(WIDE, HEIGHT, |app| app.with_browser(browser, secure));
        press(&emulating, &mut harness, "Add project");
        press(&emulating, &mut harness, "Connect to the emulators");
        assert!(!says(&harness, &loopback_blocked_notice()), "{browser:?}");
        assert!(has(&harness, Role::Button, "Find emulators"), "{browser:?}");
    }
}

#[test]
fn on_the_web_a_run_that_reaches_firestore_but_not_the_hub_says_the_browser_may_be_the_cause() {
    covers!(UI: "CON-030");
    use firecraft_ui::app::capability::hub_and_database_unreached_notice;
    let notice = hub_and_database_unreached_notice();
    // No hub answers; the Firestore emulator answers at its default port, the Realtime Database
    // emulator does not.
    let emulating = Emulating::on(PlatformKind::Web);
    emulating.suite.firestore_runs(FIRESTORE);
    let mut harness = method(&emulating, WIDE);
    assert!(!says(&harness, &notice), "nothing is said before a run");
    press(&emulating, &mut harness, "Find emulators");
    assert!(says(&harness, &notice), "{}", everything(&harness));
    assert!(says(&harness, "desktop app"));
    // A hub that answers: the page reached it, and nothing is said.
    let emulating = Emulating::on(PlatformKind::Web);
    emulating.suite.hub_lists_firestore();
    emulating.suite.firestore_runs(FIRESTORE);
    let mut harness = method(&emulating, WIDE);
    press(&emulating, &mut harness, "Find emulators");
    assert!(says(&harness, "This run found 1 running emulator."));
    assert!(!says(&harness, &notice), "{}", everything(&harness));
    // The desktop app is not held back by a browser: nothing is said there.
    let emulating = Emulating::new();
    emulating.suite.firestore_runs(FIRESTORE);
    let harness = method(&emulating, WIDE);
    assert!(says(&harness, "This run found 1 running emulator."));
    assert!(!says(&harness, &notice), "{}", everything(&harness));
}

#[test]
fn the_web_says_it_reaches_emulators_on_this_computer_only_and_why() {
    covers!(UI: "CON-035");
    let emulating = Emulating::on(PlatformKind::Web);
    let harness = method(&emulating, WIDE);
    assert!(says(
        &harness,
        "its security policy is fixed when it is built, so it cannot reach another host"
    ));
}

// ----- snapshots -------------------------------------------------------------------------------

type Screen = fn(&Emulating, &mut Shell, f32);

fn screens() -> Vec<(&'static str, Screen)> {
    vec![
        ("method", |emulating, harness, _| {
            emulating.suite.hub_lists_firestore();
            emulating.suite.firestore_runs(FIRESTORE);
            press(emulating, harness, "Add project");
            press(emulating, harness, "Connect to the emulators");
        }),
        ("warning", |emulating, harness, _| {
            press(emulating, harness, "Add project");
            press(emulating, harness, "Connect to the emulators");
            only_firestore(emulating, harness);
            retype(harness, "Cloud Firestore address", OTHER_HOST);
            press(emulating, harness, "Add and test");
        }),
        ("result", |emulating, harness, _| {
            emulating.suite.firestore_runs(FIRESTORE);
            press(emulating, harness, "Add project");
            press(emulating, harness, "Connect to the emulators");
            retype(harness, "Project ID", PROJECT);
            press(emulating, harness, "Add and test");
        }),
        ("home", |emulating, harness, _| {
            emulating.suite.hub_lists_firestore();
            emulating.suite.firestore_runs(FIRESTORE);
            emulating.discover();
            emulating.settle(harness);
        }),
        ("overview", |emulating, harness, _| {
            emulating.suite.firestore_runs(OTHER_HOST);
            press(emulating, harness, "Add project");
            press(emulating, harness, "Connect to the emulators");
            retype(harness, "Project ID", PROJECT);
            retype(harness, "Cloud Firestore address", OTHER_HOST);
            press(emulating, harness, "Add and test");
            press(emulating, harness, "Add without encryption");
            press(emulating, harness, "Done");
        }),
    ]
}

#[test]
fn each_screen_in_both_themes_at_two_widths() {
    covers!(UI: "CON-031", "CON-034", "CON-035", "CON-123", "UX-120");
    let mut failures = Vec::new();
    for (subject, screen) in screens() {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in [360.0, 1280.0] {
                let mut emulating = Emulating::new();
                emulating.rig.preferences.theme = theme;
                let mut harness = emulating.mount(width, 1400.0);
                let mut preferences = harness.state().0.preferences();
                preferences.theme = theme;
                harness.state_mut().0.set_preferences(preferences);
                emulating.settle(&mut harness);
                screen(&emulating, &mut harness, width);
                harness.remove_cursor();
                harness.run_ok();
                let problems = firecraft_testkit::ui::tree::problems(&harness);
                assert!(problems.is_empty(), "{subject} {width}: {problems:#?}");
                let name = snapshot_name(
                    &format!("emulators-{subject}"),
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
