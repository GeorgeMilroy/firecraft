//! Home, opening a connection, its overview and the switcher, over an engine on fakes whose
//! connections the engine itself saved through its commands.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test reports a failed unwrap as its failure"
)]

mod common;

use common::home::{ACCOUNT, Answer, HomeRig, PROJECT, drop_files, entries, entry_label, open_add};
use common::{Saved, Shell, click, has, settle, shows};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::commands::data::{Clear, ClearParams, DataFamily};
use firecraft_engine::connections::view::{ConnectionState, CredentialNeed, Tag};
use firecraft_engine::{CredentialHome, StoreState};
use firecraft_ports::ClockHours;
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{press, press_with};
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::Destination;
use firecraft_ui::appearance::ThemeChoice;

const WIDE: f32 = 1280.0;
const NARROW: f32 = 360.0;
const HIGH: f32 = 900.0;

fn run(home: &HomeRig, harness: &mut Shell) {
    settle(&home.rig, harness);
}

/// Every label in the tree, for the message of a failed assertion.
fn labels(harness: &Shell) -> Vec<String> {
    harness
        .root()
        .children_recursive()
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// Whether any label contains `text`.
fn says(harness: &Shell, text: &str) -> bool {
    harness.query_all_by_label_contains(text).next().is_some()
}

/// The label of the button that has the keyboard focus.
fn focused_label(harness: &Shell) -> Option<String> {
    harness
        .root()
        .children_recursive()
        .find(|node| node.is_focused())
        .and_then(|node| node.accesskit_node().label())
}

/// Activates the menu item `label` of the menu that is open.
fn choose(home: &HomeRig, harness: &mut Shell, label: &str) {
    harness
        .get_by_role_and_label(Role::MenuItem, label)
        .click_accesskit();
    run(home, harness);
}

/// Opens the entry `name`, as a click does, wherever the list has scrolled it.
fn open(home: &HomeRig, harness: &mut Shell, name: &str) {
    let label = entry_label(harness, name);
    harness
        .get_by_role_and_label(Role::Button, &label)
        .click_accesskit();
    run(home, harness);
}

/// Three connections: two keys in a group and a token outside it, in an order of the user's.
fn three(home: &HomeRig) -> (String, String, String) {
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let beta = home.add_key("Beta", ACCOUNT, 5, Tag::Development);
    let gamma = home.add_token("Gamma", true);
    home.arrange(&[
        (gamma.as_str(), None),
        (beta.as_str(), Some("Team")),
        (alpha.as_str(), Some("Team")),
    ]);
    (alpha, beta, gamma)
}

/// The three connections after a restart, each in another state: Alpha is ready, Beta's key is
/// refused when it is tested, and Gamma's pasted token went with the previous run.
fn varied() -> HomeRig {
    let home = HomeRig::new();
    let (_, beta, _) = three(&home);
    let later = home.restarted(CredentialHome::Vault, true);
    later.network.answer(Answer::RefuseTokens);
    later.test(&beta);
    later.network.answer(Answer::Reachable);
    later
}

#[test]
fn home_lists_the_saved_connections_in_the_users_groups_and_order() {
    covers!(UI: "UX-360", "UX-120");
    let home = HomeRig::new();
    three(&home);
    let harness = home.mount(WIDE, HIGH);
    assert_eq!(harness.state().0.destination(), Destination::Start);
    assert_eq!(entries(&harness), ["Gamma", "Beta", "Alpha"]);
    assert!(shows(&harness, "Team"));
    // Each entry: name, project, tag, lock and principal, and its accessible name says so.
    assert!(has(
        &harness,
        Role::Button,
        &format!("Alpha, project {PROJECT}, Production")
    ));
    assert!(has(
        &harness,
        Role::Button,
        &format!("Gamma, project {PROJECT}, Staging, read-only")
    ));
    assert!(shows(&harness, ACCOUNT));
    assert!(shows(&harness, "Read-only"));
    assert!(shows(&harness, PROJECT));
    // The one primary action.
    assert!(has(&harness, Role::Button, "Add project"));
}

#[test]
fn showing_home_sends_no_request() {
    covers!(UI: "UX-360");
    let home = HomeRig::new();
    three(&home);
    let before = home.network.sent();
    let mut harness = home.mount(WIDE, HIGH);
    for _ in 0..4 {
        harness.run_ok();
        run(&home, &mut harness);
    }
    assert_eq!(home.network.sent(), before, "showing Home sent a request");
    assert!(before.is_empty());
}

#[test]
fn each_entry_says_its_state_and_the_next_step() {
    covers!(UI: "UX-360", "UX-006");
    let home = varied();
    let id = |name: &str| {
        home.list()
            .into_iter()
            .find(|view| view.name == name)
            .unwrap()
            .id
    };
    let (alpha, beta, gamma) = (id("Alpha"), id("Beta"), id("Gamma"));
    assert!(matches!(
        home.view(&beta).state,
        ConnectionState::NeedsAttention { .. }
    ));
    assert!(matches!(home.view(&alpha).state, ConnectionState::Ready));
    assert!(matches!(
        home.view(&gamma).state,
        ConnectionState::CredentialNeeded {
            reason: CredentialNeed::PasteToken
        }
    ));
    let harness = home.mount(WIDE, HIGH);
    assert!(has(
        &harness,
        Role::Button,
        &format!("Beta, project {PROJECT}, Development, Needs attention")
    ));
    assert!(has(
        &harness,
        Role::Button,
        &format!("Gamma, project {PROJECT}, Staging, read-only, Credential needed")
    ));
    assert!(says(
        &harness,
        "Needs attention: Its credential stopped working"
    ));
    assert!(says(
        &harness,
        "Credential needed: A pasted token is kept only while FireCraft runs. Paste the token \
         again, from its menu."
    ));
    // A ready entry says nothing more.
    assert_eq!(
        entry_label(&harness, "Alpha"),
        format!("Alpha, project {PROJECT}, Production")
    );
}

#[test]
fn a_missing_credential_and_no_network_are_said_on_the_entry() {
    covers!(UI: "UX-360", "UX-006");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.call::<Clear>(
        ClearParams {
            family: DataFamily::Credentials,
        },
        Some("credentials"),
    )
    .unwrap();
    let harness = home.mount(WIDE, HIGH);
    assert!(says(
        &harness,
        "Credential needed: Its credential is not on this device. Give it with Replace \
         credential, from its menu."
    ));
    drop(harness);

    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let offline = home.restarted(CredentialHome::Vault, false);
    let harness = offline.mount(WIDE, HIGH);
    assert!(says(
        &harness,
        "Unavailable: This copy of FireCraft cannot reach the network, so it cannot use it."
    ));
}

#[test]
fn search_appears_above_eight_entries_and_matches_name_project_tag_and_account() {
    covers!(UI: "UX-364", "SEC-128");
    let home = HomeRig::new();
    for index in 0..8 {
        home.add_token(&format!("Token {index}"), false);
    }
    let mut harness = home.mount(WIDE, HIGH);
    assert!(!has(&harness, Role::SearchInput, "Search projects"));
    assert!(harness.query_by_label("Search projects").is_none());
    drop(harness);

    home.add_key("Orders", ACCOUNT, 3, Tag::Production);
    let home = home.restarted(CredentialHome::Vault, true);
    harness = home.mount(WIDE, HIGH);
    assert_eq!(entries(&harness).len(), 9);
    let field = harness.get_by_label("Search projects");
    field.focus();
    harness.run_ok();
    field_type(&home, &mut harness, "orders");
    assert_eq!(entries(&harness), ["Orders"]);
    // The tag, as shown.
    field_type(&home, &mut harness, "production");
    assert_eq!(entries(&harness), ["Orders"]);
    // The account, as shown.
    field_type(&home, &mut harness, "fc-test@");
    assert_eq!(entries(&harness), ["Orders"]);
    // The project ID matches every entry.
    field_type(&home, &mut harness, PROJECT);
    assert_eq!(entries(&harness).len(), 9);
    field_type(&home, &mut harness, "nothing like it");
    assert!(entries(&harness).is_empty());
    assert!(shows(&harness, "No project matches"));
}

/// Replaces the text of the focused search field with `text`.
fn field_type(home: &HomeRig, harness: &mut Shell, text: &str) {
    let field = harness.get_by_label("Search projects");
    field.focus();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.key_press(Key::Backspace);
    harness.get_by_label("Search projects").type_text(text);
    run(home, harness);
}

#[test]
fn the_arrow_keys_move_between_entries_and_enter_opens_one() {
    covers!(UI: "UX-364", "UX-361");
    let home = HomeRig::new();
    three(&home);
    let mut harness = home.mount(WIDE, HIGH);
    let gamma = entry_label(&harness, "Gamma");
    harness.get_by_role_and_label(Role::Button, &gamma).focus();
    harness.run_ok();
    press(&mut harness, Key::ArrowDown);
    assert_eq!(focused_label(&harness), Some(entry_label(&harness, "Beta")));
    press(&mut harness, Key::End);
    assert_eq!(
        focused_label(&harness),
        Some(entry_label(&harness, "Alpha"))
    );
    press(&mut harness, Key::ArrowUp);
    assert_eq!(focused_label(&harness), Some(entry_label(&harness, "Beta")));
    press(&mut harness, Key::Home);
    assert_eq!(focused_label(&harness), Some(gamma));
    press(&mut harness, Key::ArrowDown);
    press(&mut harness, Key::Enter);
    run(&home, &mut harness);
    assert_eq!(harness.state().0.destination(), Destination::Overview);
    assert!(
        shows(&harness, "Beta · Development"),
        "{:#?}",
        labels(&harness)
    );
}

#[test]
fn an_entrys_menu_opens_from_its_button_from_the_keyboard_and_as_a_context_menu() {
    covers!(UI: "UX-364");
    let home = varied();
    let mut harness = home.mount(WIDE, HIGH);
    let items = |harness: &Shell| -> Vec<String> {
        harness
            .query_all_by_role(Role::MenuItem)
            .filter_map(|node| node.accesskit_node().label())
            .collect()
    };
    // Its button, always shown.
    click(&mut harness, "Actions for Alpha");
    assert_eq!(
        items(&harness),
        [
            "Open",
            "Test connection",
            "Add another project",
            "Replace credential",
            "Duplicate",
            "Settings",
            "Move up",
            "Move down",
            // A disabled item is named again by the stand-in that says why.
            "Move down",
            "Move to group…",
            "Remove from group",
            "Remove key and its connections",
            "Remove"
        ]
    );
    press(&mut harness, Key::Escape);
    assert!(harness.query_by_role(Role::Menu).is_none());
    // The keyboard: Shift+F10 on the focused entry.
    let gamma = entry_label(&harness, "Gamma");
    harness.get_by_role_and_label(Role::Button, &gamma).focus();
    harness.run_ok();
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    assert!(items(&harness).contains(&String::from("Paste token")));
    // A token cannot be tested until it is pasted again.
    assert!(
        harness
            .query_all_by_role_and_label(Role::MenuItem, "Test connection")
            .all(|node| node.accesskit_node().is_disabled())
    );
    press(&mut harness, Key::Escape);
    // A secondary click.
    let beta = entry_label(&harness, "Beta");
    harness
        .get_by_role_and_label(Role::Button, &beta)
        .click_secondary();
    harness.run_ok();
    assert!(items(&harness).contains(&String::from("Duplicate")));
    choose(&home, &mut harness, "Open");
    assert_eq!(harness.state().0.destination(), Destination::Overview);
}

#[test]
fn the_menu_starts_add_connection_with_the_connection() {
    covers!(UI: "UX-364", "UX-362");
    let home = HomeRig::new();
    three(&home);
    let mut harness = home.mount(WIDE, HIGH);
    click(&mut harness, "Actions for Alpha");
    choose(&home, &mut harness, "Replace credential");
    assert!(has(&harness, Role::Dialog, "Add connection"));
    // It starts where a credential is supplied, not at the method chooser.
    assert!(!has(&harness, Role::Button, "Use a pasted access token"));
    click(&mut harness, "Cancel");
    click(&mut harness, "Actions for Beta");
    choose(&home, &mut harness, "Add another project");
    assert!(says(
        &harness,
        "Another project with the credential of Beta"
    ));
}

#[test]
fn duplicating_is_one_action_and_the_copy_shares_the_credential() {
    covers!(UI: "CON-062");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    click(&mut harness, "Actions for Alpha");
    choose(&home, &mut harness, "Duplicate");
    run(&home, &mut harness);
    assert!(shows(
        &harness,
        "Alpha was duplicated: the copy shares its credential."
    ));
    assert_eq!(entries(&harness), ["Alpha", "Alpha"]);
    let listed = home.list();
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .all(|view| view.credential == home.view(&alpha).credential)
    );
}

/// Opens the remove confirmation of the entry `name` through its context menu.
fn ask_to_remove(home: &HomeRig, harness: &mut Shell, name: &str) {
    let label = entry_label(harness, name);
    harness
        .get_by_role_and_label(Role::Button, &label)
        .click_secondary();
    harness.run_ok();
    choose(home, harness, "Remove");
    run(home, harness);
}

#[test]
fn removing_states_the_connection_and_its_credential_and_cancel_has_the_focus() {
    covers!(UI: "CON-109", "SEC-124");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.duplicate(&alpha, "Alpha twin", true);
    let mut harness = home.mount(WIDE, HIGH);
    ask_to_remove(&home, &mut harness, "Alpha twin");
    assert!(has(&harness, Role::Dialog, "Remove Alpha twin?"));
    assert!(shows(
        &harness,
        "This removes the connection Alpha twin from this device, with its settings."
    ));
    assert!(shows(
        &harness,
        "Its credential is kept, because 1 other connection uses it."
    ));
    assert!(shows(&harness, "This cannot be undone."));
    assert_eq!(focused_label(&harness).as_deref(), Some("Cancel"));
    // Cancel changes nothing.
    press(&mut harness, Key::Enter);
    run(&home, &mut harness);
    assert!(!has(&harness, Role::Dialog, "Remove Alpha twin?"));
    assert_eq!(home.list().len(), 2);

    ask_to_remove(&home, &mut harness, "Alpha twin");
    click(&mut harness, "Remove connection");
    run(&home, &mut harness);
    assert!(shows(
        &harness,
        "Alpha twin was removed. Its service account key is still saved here, because 1 other \
         connection uses it."
    ));
    assert_eq!(entries(&harness), ["Alpha"]);
    // The shared key stays with Alpha.
    let left = home.view(&alpha);
    assert!(matches!(left.state, ConnectionState::Ready));

    // The last connection that uses the key takes it with it.
    ask_to_remove(&home, &mut harness, "Alpha");
    assert!(shows(
        &harness,
        "Its service account key is destroyed with it: no other connection uses it."
    ));
    click(&mut harness, "Remove connection");
    run(&home, &mut harness);
    assert!(home.list().is_empty());
    assert!(shows(&harness, "No projects yet"));
}

#[test]
fn removing_a_pasted_token_says_it_is_discarded() {
    covers!(UI: "CON-109");
    let home = HomeRig::new();
    home.add_token("Gamma", false);
    let mut harness = home.mount(WIDE, HIGH);
    ask_to_remove(&home, &mut harness, "Gamma");
    assert!(shows(&harness, "Its pasted token is discarded with it."));
}

#[test]
fn opening_makes_the_connection_active_and_sends_no_request() {
    covers!(UI: "UX-361", "UX-006");
    let home = HomeRig::new();
    three(&home);
    // A new run: the test each add ended with is not of this session.
    let home = home.restarted(CredentialHome::Vault, true);
    let mut harness = home.mount(WIDE, HIGH);
    open(&home, &mut harness, "Alpha");
    assert_eq!(harness.state().0.destination(), Destination::Overview);
    assert!(home.network.sent().is_empty(), "opening sent a request");
    // The rail, the status bar and the switcher show it.
    assert!(has(
        &harness,
        Role::Button,
        "Overview of Alpha · Production"
    ));
    assert!(shows(&harness, "Alpha · Production"));
    // The overview: name, project, tag, principal, and no result yet.
    assert!(shows(&harness, "Alpha"));
    assert!(shows(&harness, PROJECT));
    assert!(shows(&harness, ACCOUNT));
    assert!(says(&harness, "Not tested in this session."));
    // Home goes back; the connection stays active.
    click(&mut harness, "Home");
    assert_eq!(harness.state().0.destination(), Destination::Start);
    assert!(has(
        &harness,
        Role::Button,
        "Overview of Alpha · Production"
    ));
}

#[test]
fn test_again_shows_each_service_with_the_time_and_can_be_cancelled() {
    covers!(UI: "UX-361");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    open(&home, &mut harness, "Alpha");
    home.network.gate.hold();
    click(&mut harness, "Test again");
    run(&home, &mut harness);
    assert!(says(&harness, "Testing the connection"));
    click(&mut harness, "Cancel the test");
    run(&home, &mut harness);
    assert!(says(&harness, "The connection test did not finish."));
    home.network.gate.release();
    run(&home, &mut harness);

    click(&mut harness, "Test again");
    run(&home, &mut harness);
    assert!(!home.network.sent().is_empty());
    assert!(says(&harness, "Last tested "), "{:#?}", labels(&harness));
    assert!(says(&harness, " UTC"));
    for service in [
        "Cloud Firestore",
        "Authentication",
        "Cloud Storage",
        "Realtime Database",
    ] {
        assert!(
            shows(&harness, service),
            "{service}: {:#?}",
            labels(&harness)
        );
    }
    assert!(says(&harness, "Reachable"));
    // The result stays with the connection, as the engine keeps it.
    assert!(home.list()[0].last_test.is_some());
}

#[test]
fn a_refused_service_says_what_was_refused() {
    covers!(UI: "UX-361");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    open(&home, &mut harness, "Alpha");
    home.network.answer(Answer::Refused);
    click(&mut harness, "Test again");
    run(&home, &mut harness);
    assert!(says(&harness, "Refused"), "{:#?}", labels(&harness));
    assert!(says(&harness, "What to do:"), "{:#?}", labels(&harness));
}

#[test]
fn a_test_that_reaches_nothing_says_that_nothing_answered() {
    covers!(UI: "UX-361", "UX-006");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    open(&home, &mut harness, "Alpha");
    home.network.answer(Answer::Unreachable);
    click(&mut harness, "Test again");
    run(&home, &mut harness);
    assert!(
        says(
            &harness,
            "Nothing answered: no service could be reached over the network."
        ),
        "{:#?}",
        labels(&harness)
    );
}

#[test]
fn a_connection_that_is_not_ready_opens_with_its_reason_in_place_of_results() {
    covers!(UI: "UX-361", "UX-006");
    let home = varied();
    let mut harness = home.mount(WIDE, HIGH);

    open(&home, &mut harness, "Gamma");
    assert!(says(
        &harness,
        "Credential needed. A pasted token is kept only while FireCraft runs."
    ));
    assert!(has(&harness, Role::Button, "Paste token"));
    assert!(!has(&harness, Role::Button, "Test again"));
    click(&mut harness, "Paste token");
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert!(has(&harness, Role::Button, "Use this token"));
    click(&mut harness, "Cancel");

    click(&mut harness, "Home");
    open(&home, &mut harness, "Beta");
    assert!(says(
        &harness,
        "Needs attention. Its credential stopped working"
    ));
    // It needs attention but it can be tested again; the reason stands in place of the results.
    assert!(has(&harness, Role::Button, "Test again"));
    assert!(!says(&harness, "Last tested "));
    assert!(has(&harness, Role::Button, "Replace credential"));

    let offline = home.restarted(CredentialHome::Vault, false);
    let mut harness = offline.mount(WIDE, HIGH);
    open(&offline, &mut harness, "Beta");
    assert!(says(
        &harness,
        "Unavailable. This copy of FireCraft cannot reach the network"
    ));
    assert!(offline.network.sent().len() == home.network.sent().len());
}

#[test]
fn the_switcher_lists_the_connections_in_order_and_opens_one() {
    covers!(UI: "UX-003", "UX-361");
    let home = HomeRig::new();
    three(&home);
    let mut harness = home.mount(WIDE, HIGH);
    click(&mut harness, "Choose a connection");
    let items: Vec<String> = harness
        .query_all_by_role(Role::MenuItem)
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    assert_eq!(
        items,
        [
            "Gamma · Staging · read-only",
            "Beta · Development",
            "Alpha · Production"
        ]
    );
    assert!(shows(&harness, "Team"));
    assert!(harness.query_by_label("Search connections").is_none());
    choose(&home, &mut harness, "Beta · Development");
    assert_eq!(harness.state().0.destination(), Destination::Overview);
    assert!(has(&harness, Role::Button, "Beta · Development"));
    assert!(home.network.sent().is_empty());
}

#[test]
fn the_switcher_searches_above_eight_connections() {
    covers!(UI: "UX-003");
    let home = HomeRig::new();
    for index in 0..8 {
        home.add_token(&format!("Token {index}"), false);
    }
    // Eight are listed without a search.
    let mut harness = home.mount(WIDE, HIGH);
    click(&mut harness, "Choose a connection");
    assert!(harness.query_by_label("Search connections").is_none());
    drop(harness);

    home.add_key("Orders", ACCOUNT, 3, Tag::Production);
    let home = home.restarted(CredentialHome::Vault, true);
    let mut harness = home.mount(WIDE, HIGH);
    click(&mut harness, "Choose a connection");
    let field = harness.get_by_label("Search connections");
    field.focus();
    harness.run_ok();
    harness
        .get_by_label("Search connections")
        .type_text("orders");
    run(&home, &mut harness);
    let items: Vec<String> = harness
        .query_all_by_role(Role::MenuItem)
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    assert_eq!(items, ["Orders · Production"]);
}

#[test]
fn a_list_where_every_session_credential_ended_has_a_state_of_its_own() {
    covers!(UI: "CON-127");
    let home = HomeRig::over(
        &Saved::new(),
        &common::home::Network::default(),
        CredentialHome::Session,
        true,
    );
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.add_key("Beta", ACCOUNT, 5, Tag::Development);
    // The tab is reloaded: the credentials kept for the session are gone.
    let reloaded = home.restarted(CredentialHome::Session, true);
    assert!(reloaded.list().iter().all(|view| matches!(
        view.state,
        ConnectionState::CredentialNeeded {
            reason: CredentialNeed::SessionEnded
        }
    )));
    let mut harness = reloaded.mount(WIDE, HIGH);
    assert!(says(
        &harness,
        "Every connection needs its credential again."
    ));
    click(&mut harness, "Choose a connection");
    assert!(says(
        &harness,
        "Every connection needs its credential again."
    ));
}

#[test]
fn a_switcher_of_connections_that_all_need_attention_says_so() {
    covers!(UI: "CON-127");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.network.answer(Answer::RefuseTokens);
    home.test(&alpha);
    let mut harness = home.mount(WIDE, HIGH);
    assert!(says(&harness, "No connection can be used as it is."));
    click(&mut harness, "Choose a connection");
    assert!(
        harness
            .query_all_by_role(Role::Menu)
            .any(|_| says(&harness, "No connection can be used as it is."))
    );
}

#[test]
fn add_project_and_the_empty_state_open_add_connection() {
    covers!(UI: "UX-362", "UX-160");
    let home = HomeRig::new();
    let mut harness = home.mount(WIDE, HIGH);
    assert!(shows(&harness, "No projects yet"));
    open_add(&mut harness);
    assert!(has(&harness, Role::Dialog, "Add connection"));
    click(&mut harness, "Cancel");
    assert!(!has(&harness, Role::Dialog, "Add connection"));
    // The focus comes back to the action that opened it.
    assert_eq!(focused_label(&harness).as_deref(), Some("Add project"));
}

#[test]
fn a_dropped_json_file_starts_adding_and_any_other_file_is_refused() {
    covers!(UI: "UX-362");
    let home = HomeRig::new();
    let mut harness = home.mount(WIDE, HIGH);
    drop_files(&mut harness, &["key.JSON"]);
    run(&home, &mut harness);
    assert!(has(&harness, Role::Dialog, "Add connection"));
    click(&mut harness, "Cancel");
    assert!(!has(&harness, Role::Dialog, "Add connection"));

    drop_files(&mut harness, &["notes.txt"]);
    run(&home, &mut harness);
    assert!(!has(&harness, Role::Dialog, "Add connection"));
    assert!(shows(
        &harness,
        "notes.txt was not opened: only a JSON file, such as a service account key, starts \
         adding a project."
    ));
    drop_files(&mut harness, &["a.json", "b.json"]);
    run(&home, &mut harness);
    assert!(!has(&harness, Role::Dialog, "Add connection"));
    assert!(shows(
        &harness,
        "The files were not opened: drop one file at a time."
    ));
}

/// A dropped file's name is the system's: the message that refuses it shows it cleaned and cut
/// (SEC-128).
#[test]
fn a_dropped_files_name_is_shown_cleaned_and_cut() {
    covers!(UI: "SEC-128");
    let home = HomeRig::new();
    let mut harness = home.mount(WIDE, HIGH);
    let name = format!("notes\u{202E}txt.{}", "x".repeat(300));
    drop_files(&mut harness, &[name.as_str()]);
    run(&home, &mut harness);
    let mut shown: String = format!("notes\u{25A1}txt.{}", "x".repeat(300))
        .chars()
        .take(80)
        .collect();
    shown.push('\u{2026}');
    assert!(
        shows(
            &harness,
            &format!(
                "{shown} was not opened: only a JSON file, such as a service account key, \
                 starts adding a project."
            )
        ),
        "{:#?}",
        labels(&harness)
    );
    assert!(
        labels(&harness)
            .iter()
            .all(|label| !label.contains('\u{202E}'))
    );
}

#[test]
fn home_shows_the_stores_state_and_never_an_empty_list_while_it_is_not_open() {
    covers!(UI: "UX-360", "UX-160");
    // No store: nothing to list, and nothing can be added.
    let rig = common::Rig::new();
    let harness = rig.mount(WIDE);
    assert!(says(
        &harness,
        "This copy of FireCraft keeps no saved data, so it has no saved project to list."
    ));
    assert!(
        harness
            .query_all_by_role_and_label(Role::Button, "Add project")
            .next()
            .unwrap()
            .accesskit_node()
            .is_disabled()
    );
    // A store that cannot be read: its state, not an empty list.
    let saved = Saved::new();
    *saved.open_fails.lock().unwrap() = Some(firecraft_model::Error::new(
        firecraft_model::Category::Permission,
        firecraft_model::error_code!("fake.folder.denied"),
    ));
    let rig = common::Rig::with_saved(&saved);
    let mut harness = rig.mount(WIDE);
    settle(&rig, &mut harness);
    assert!(!matches!(
        harness.state().0.engine().store_state(),
        StoreState::Ready { .. }
    ));
    assert!(shows(&harness, "Your projects cannot be listed"));
    assert!(!shows(&harness, "No projects yet"));
}

#[test]
fn home_is_one_column_in_compact_and_its_actions_need_no_hover() {
    covers!(UI: "UX-364");
    let home = HomeRig::new();
    three(&home);
    let mut harness = home.mount(NARROW, HIGH);
    let alpha = harness
        .get_by_role_and_label(Role::Button, &entry_label(&harness, "Alpha"))
        .rect();
    let beta = harness
        .get_by_role_and_label(Role::Button, &entry_label(&harness, "Beta"))
        .rect();
    assert!(beta.max.y <= alpha.min.y, "the entries are not one column");
    assert!((alpha.min.x - beta.min.x).abs() < 1.0);
    // The menu button is there without a pointer over the entry.
    harness.remove_cursor();
    harness.run_ok();
    click(&mut harness, "Actions for Alpha");
    assert!(harness.query_by_role(Role::Menu).is_some());
}

/// A view to snapshot: its name and what brings it on screen.
type View = (&'static str, fn(&HomeRig, &mut Shell));

fn views() -> Vec<View> {
    vec![
        ("home-empty", |_, _| {}),
        ("home-list", |_, _| {}),
        ("home-remove", |home, harness| {
            ask_to_remove(home, harness, "Gamma");
        }),
        ("overview-untested", |home, harness| {
            open(home, harness, "Alpha");
        }),
        ("overview-tested", |home, harness| {
            open(home, harness, "Alpha");
            click(harness, "Test again");
            run(home, harness);
        }),
        ("overview-not-ready", |home, harness| {
            open(home, harness, "Gamma");
        }),
        ("switcher-open", |_, harness| {
            click(harness, "Choose a connection");
        }),
    ]
}

#[test]
fn home_the_overview_and_the_switcher_in_both_themes_at_the_narrowest_and_a_wide_width() {
    covers!(UI: "UX-360", "UX-361", "UX-003", "UX-120");
    let mut failures = Vec::new();
    for (subject, setup) in views() {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in [NARROW, WIDE] {
                let home = if subject == "home-empty" {
                    HomeRig::new()
                } else {
                    varied()
                };
                let mut harness = home.mount(width, HIGH);
                let mut preferences = harness.state().0.preferences();
                preferences.theme = theme;
                harness.state_mut().0.set_preferences(preferences);
                run(&home, &mut harness);
                setup(&home, &mut harness);
                harness.remove_cursor();
                harness.run_ok();
                let problems = firecraft_testkit::ui::tree::problems(&harness);
                assert!(problems.is_empty(), "{subject} {width}: {problems:#?}");
                let name = snapshot_name(subject, &Mount::new(width).theme(theme));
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

#[test]
fn needs_attention_says_why_in_words_and_the_next_step_on_home_the_switcher_and_the_overview() {
    covers!(UI: "CON-053");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.network.answer(Answer::RefuseTokens);
    home.test(&alpha);
    // A key Google refuses at the exchange: deleted, or the clock is wrong.
    let reason = "Google refused it: the key was deleted, or this computer's clock is wrong";
    let step = "check this computer's clock and set it if it is wrong, then test it again; if the \
                clock is right, the key was deleted: replace it with a new key, with Replace \
                credential, from its menu.";
    let mut harness = home.mount(WIDE, HIGH);
    assert!(says(&harness, reason), "on Home: {:?}", labels(&harness));
    assert!(says(&harness, step));
    assert!(
        !says(&harness, "invalid_grant"),
        "the wire word is not shown"
    );

    click(&mut harness, "Choose a connection");
    assert!(
        harness
            .query_all_by_role(Role::Menu)
            .any(|_| says(&harness, reason)),
        "in the switcher"
    );
    harness.key_press(egui::Key::Escape);
    run(&home, &mut harness);

    open(&home, &mut harness, "Alpha");
    assert!(says(&harness, reason), "on the overview");
    assert!(says(&harness, step));
    assert!(has(&harness, Role::Button, "Replace credential"));
}

/// A key connection whose token Google refused as `answer` says, its answer dated `skew` seconds
/// from the device's clock or not dated, tested once; and its ID.
fn refused_key(answer: Answer, skew: Option<i64>) -> (HomeRig, String) {
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.network.answer(answer);
    home.network.dated(skew.map(|skew| home.google_date(skew)));
    home.test(&alpha);
    (home, alpha)
}

/// The step `step` is said on Home's entry and on the overview, with **Replace credential**
/// offered there as `replace` says.
fn says_the_step_on_home_and_the_overview(home: &HomeRig, step: &str, replace: bool) {
    let mut harness = home.mount(WIDE, HIGH);
    assert!(says(&harness, step), "on Home: {:?}", labels(&harness));
    open(home, &mut harness, "Alpha");
    assert!(
        says(&harness, step),
        "on the overview: {:?}",
        labels(&harness)
    );
    assert_eq!(has(&harness, Role::Button, "Replace credential"), replace);
    assert!(has(&harness, Role::Button, "Test again"));
}

#[test]
fn a_refusal_that_may_be_the_clock_or_the_key_says_to_check_the_clock_then_replace_the_key() {
    covers!(UI: "CON-015", "CON-053");
    let (home, alpha) = refused_key(Answer::RefuseTokens, None);
    assert!(matches!(
        home.view(&alpha).state,
        ConnectionState::NeedsAttention {
            next: Some("set_clock_or_replace_key"),
            ..
        }
    ));
    says_the_step_on_home_and_the_overview(
        &home,
        "check this computer's clock and set it if it is wrong, then test it again; if the clock \
         is right, the key was deleted: replace it with a new key, with Replace credential, from \
         its menu.",
        true,
    );
}

#[test]
fn a_deleted_key_or_service_account_names_both_and_the_replacement_for_each() {
    covers!(UI: "CON-015", "CON-053");
    // Google's own date agrees with the device's: the clock is not the cause.
    let (home, alpha) = refused_key(Answer::RefuseTokens, Some(0));
    assert!(matches!(
        home.view(&alpha).state,
        ConnectionState::NeedsAttention {
            next: Some("replace_key_or_account"),
            ..
        }
    ));
    says_the_step_on_home_and_the_overview(
        &home,
        "the key, or its service account, was deleted. Replace the key with a new key of the \
         service account, or with a key of another service account if the account itself is \
         gone, with Replace credential, from its menu.",
        true,
    );
}

#[test]
fn a_disabled_service_account_says_to_enable_it_or_replace_the_key() {
    covers!(UI: "CON-015", "CON-053");
    let (home, alpha) = refused_key(Answer::DisableClient, None);
    assert!(matches!(
        home.view(&alpha).state,
        ConnectionState::NeedsAttention {
            next: Some("enable_or_replace_key"),
            ..
        }
    ));
    says_the_step_on_home_and_the_overview(
        &home,
        "enable the service account in the Google Cloud console, then test it again, or replace \
         the key with one of another service account, with Replace credential, from its menu.",
        true,
    );
}

#[test]
fn a_clock_an_hour_from_googles_is_said_on_the_overview_with_the_step_to_set_it() {
    covers!(UI: "CON-015", "UX-361");
    let first = HomeRig::new();
    first.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    // After a restart no token is held, so the test asks Google for one.
    let home = first.restarted(CredentialHome::Vault, true);
    home.network.answer(Answer::RefuseTokens);
    home.network.dated(Some(home.google_date(3_600)));
    let alpha = home.list()[0].id.clone();
    home.test(&alpha);
    let mut harness = home.mount(WIDE, HIGH);
    open(&home, &mut harness, "Alpha");
    assert!(
        says(
            &harness,
            "This computer's clock is too far from Google's: set it to the right time, with its \
             time zone, then test again."
        ),
        "{:?}",
        home.view(&alpha).last_test
    );
}

/// 2026-12-21 14:03:20 UTC, the device's time in the tests of the clock's times.
const DEVICE_NOW: i64 = 1_797_861_800_000;

/// A key connection whose token Google refused (`invalid_grant`) while the device's clock read
/// [`DEVICE_NOW`], the answer dated `skew` seconds from it or not dated; after a restart, so that
/// the test asks Google for a token. The system the interface runs on reports `offset`, and the
/// user's settings follow it.
fn refused_at_a_known_time(skew: Option<i64>, offset: Option<i32>) -> (HomeRig, Shell) {
    let first = HomeRig::new();
    first.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let home = first.restarted(CredentialHome::Vault, true);
    home.rig
        .clock
        .set_utc(firecraft_model::UtcTime::from_millis_since_epoch(
            DEVICE_NOW,
        ));
    home.network.answer(Answer::RefuseTokens);
    home.network.dated(skew.map(|skew| home.google_date(skew)));
    let alpha = home.list().first().unwrap().id.clone();
    home.test(&alpha);
    home.rig
        .time_format
        .set(offset, Some(ClockHours::TwentyFour));
    let mut harness = home.mount(WIDE, HIGH);
    let mut preferences = harness.state().0.preferences();
    preferences.time_zone = firecraft_engine::settings::TimeZone::System;
    preferences.clock = firecraft_engine::settings::ClockFormat::System;
    harness.state_mut().0.set_preferences(preferences);
    run(&home, &mut harness);
    (home, harness)
}

#[test]
fn a_refusal_that_may_be_the_clock_shows_the_devices_time_on_home_and_the_overview() {
    covers!(UI: "CON-015", "ARC-072");
    let (home, mut harness) = refused_at_a_known_time(None, None);
    let times = "This computer's clock: 2026-12-21 14:03 UTC. Google's time could not be read \
                 from its answer.";
    assert!(says(&harness, times), "on Home: {:?}", labels(&harness));
    open(&home, &mut harness, "Alpha");
    assert!(
        says(&harness, times),
        "on the overview: {:?}",
        labels(&harness)
    );
    assert!(says(&harness, "Needs attention."), "in the banner");
}

#[test]
fn a_clock_far_from_googles_shows_both_times_on_the_overview() {
    covers!(UI: "CON-015", "ARC-072");
    let (home, mut harness) = refused_at_a_known_time(Some(3_600), None);
    open(&home, &mut harness, "Alpha");
    assert!(
        says(
            &harness,
            "This computer's clock: 2026-12-21 14:03 UTC. Google's clock: 2026-12-21 15:03 UTC."
        ),
        "{:?}",
        labels(&harness)
    );
}

#[test]
fn the_clocks_times_follow_the_time_zone_the_system_reports() {
    covers!(UI: "CON-015", "ARC-072");
    let (home, mut harness) = refused_at_a_known_time(Some(-3_600), Some(240));
    open(&home, &mut harness, "Alpha");
    assert!(
        says(
            &harness,
            "This computer's clock: 2026-12-21 18:03 UTC+04:00. Google's clock: 2026-12-21 17:03 \
             UTC+04:00."
        ),
        "{:?}",
        labels(&harness)
    );
    let (_, harness) = refused_at_a_known_time(None, Some(240));
    assert!(
        says(
            &harness,
            "This computer's clock: 2026-12-21 18:03 UTC+04:00."
        ),
        "on Home: {:?}",
        labels(&harness)
    );
}

#[test]
fn an_imported_connection_without_its_credential_says_how_to_give_it() {
    covers!(UI: "LOC-041");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.add_token("Gamma", false);
    home.call::<Clear>(
        ClearParams {
            family: DataFamily::Credentials,
        },
        Some("credentials"),
    )
    .unwrap();
    let mut harness = home.mount(WIDE, HIGH);
    open(&home, &mut harness, "Alpha");
    assert!(says(&harness, "Its credential is not on this device."));
    click(&mut harness, "Replace credential");
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert!(has(&harness, Role::Button, "Choose a key file"));
}

#[test]
fn times_follow_the_time_zone_and_clock_settings() {
    covers!(UI: "SEC-009", "ARC-072");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.rig
        .clock
        .set_utc(firecraft_model::UtcTime::from_millis_since_epoch(
            1_797_861_800_000,
        ));
    home.test(&alpha);
    let mut harness = home.mount(WIDE, HIGH);
    let mut preferences = harness.state().0.preferences();
    preferences.clock = firecraft_engine::settings::ClockFormat::TwelveHour;
    harness.state_mut().0.set_preferences(preferences);
    run(&home, &mut harness);
    open(&home, &mut harness, "Alpha");
    assert!(
        says(&harness, "Last tested 2026-12-21 2:03 PM UTC"),
        "{:?}",
        labels(&harness)
    );
    assert!(says(&harness, "Last used"));
    assert!(says(&harness, "just now (2026-12-21 2:03 PM UTC)"));
    // Added at the epoch, the fake clock's start.
    assert!(says(&harness, "days ago (1970-01-01 12:00 AM UTC)"));
}

/// Alpha, tested at 2026-12-21 14:03:20 UTC, on a system whose readings the test sets.
fn tested_on_a_system(offset: Option<i32>, clock: Option<ClockHours>) -> (HomeRig, Shell) {
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.rig
        .clock
        .set_utc(firecraft_model::UtcTime::from_millis_since_epoch(
            1_797_861_800_000,
        ));
    home.test(&alpha);
    home.rig.time_format.set(offset, clock);
    let mut harness = home.mount(WIDE, HIGH);
    let mut preferences = harness.state().0.preferences();
    preferences.time_zone = firecraft_engine::settings::TimeZone::System;
    preferences.clock = firecraft_engine::settings::ClockFormat::System;
    harness.state_mut().0.set_preferences(preferences);
    run(&home, &mut harness);
    (home, harness)
}

#[test]
fn times_follow_the_time_zone_and_clock_the_system_reports() {
    covers!(UI: "ARC-072");
    let (home, mut harness) = tested_on_a_system(Some(240), Some(ClockHours::Twelve));
    open(&home, &mut harness, "Alpha");
    assert!(
        says(&harness, "Last tested 2026-12-21 6:03 PM UTC+04:00"),
        "{:?}",
        labels(&harness)
    );
    // West of UTC, half an hour, on a 24-hour clock.
    let (home, mut harness) = tested_on_a_system(Some(-210), Some(ClockHours::TwentyFour));
    open(&home, &mut harness, "Alpha");
    assert!(says(&harness, "Last tested 2026-12-21 10:33 UTC-03:30"));
    // A system that reports neither: UTC, named, and the 24-hour clock.
    let (home, mut harness) = tested_on_a_system(None, None);
    open(&home, &mut harness, "Alpha");
    assert!(says(&harness, "Last tested 2026-12-21 14:03 UTC"));
}

#[test]
fn settings_say_what_time_zone_the_system_reports_or_that_it_reports_none() {
    covers!(UI: "ARC-072");
    let (home, mut harness) = tested_on_a_system(Some(240), None);
    click(&mut harness, "Settings");
    run(&home, &mut harness);
    assert!(
        says(&harness, "Your system reports the time zone UTC+04:00 now."),
        "{:?}",
        labels(&harness)
    );
    let (home, mut harness) = tested_on_a_system(None, None);
    click(&mut harness, "Settings");
    run(&home, &mut harness);
    assert!(says(
        &harness,
        "This system does not report its time zone, so times are shown in UTC."
    ));
}

#[test]
fn the_overview_with_a_system_offset_and_a_twelve_hour_clock_in_both_themes() {
    covers!(UI: "ARC-072");
    let mut failures = Vec::new();
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (home, mut harness) = tested_on_a_system(Some(240), Some(ClockHours::Twelve));
        let mut preferences = harness.state().0.preferences();
        preferences.theme = theme;
        harness.state_mut().0.set_preferences(preferences);
        run(&home, &mut harness);
        open(&home, &mut harness, "Alpha");
        harness.remove_cursor();
        harness.run_ok();
        let name = snapshot_name("overview-system-time", &Mount::new(WIDE).theme(theme));
        if let Err(error) = snapshot(&harness, &name) {
            failures.push(format!("{name}: {error}"));
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}
