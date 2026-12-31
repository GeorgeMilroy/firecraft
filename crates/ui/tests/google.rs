//! Interface tests of signing in with a Google account (CON-080, CON-105, CON-106, CON-109,
//! CON-129 to CON-135, SEC-033, SEC-124, UX-360, UX-363, UX-364): inside Add connection, the
//! accounts on Home, their projects, signing out, and signing in again or granting a service from
//! each place that offers it. The engine has the sign-in ports; a stand-in browser answers its
//! listener and a stand-in Google its requests.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use std::time::Duration;

use common::adding::{Adding, dropped, key_file, open_add};
use common::google::{
    ADDRESS, Browsing, CLIENT_ID, CLIENT_SECRET, FIRESTORE_SCOPE, LIST_PERMISSION, OTHER_ADDRESS,
    PROJECT, PROJECT_NAME, PROJECTS_SCOPE, Projects, Revoke, Signing, client_file,
    client_file_without_secret, web_client_file,
};
use common::{Shell, activate, has};
use egui::accesskit::Role;
use egui::text_edit::TextEditState;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_ports::PlatformKind;
use firecraft_ports::fakes::FakeFileSource;
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::{AddStart, Destination, client_secret_fields};
use firecraft_ui::appearance::ThemeChoice;

/// Tall enough that a whole dialog is on screen.
const HEIGHT: f32 = 2000.0;
const WIDE: f32 = 1280.0;

/// The console's page of clients.
const CLIENTS_PAGE: &str = "https://console.developers.google.com/auth/clients";
/// The page of Personal mode.
const PERSONAL_PAGE: &str = "https://console.cloud.google.com/auth/overview/personal";
/// The API Library.
const LIBRARY_PAGE: &str = "https://console.cloud.google.com/apis/library";
/// The page of the Google Account where access is removed by hand.
const MANUAL_PAGE: &str = "https://myaccount.google.com/permissions";

/// The name the account's entry carries.
fn account_entry() -> String {
    format!("{ADDRESS}, Google account, client Mine")
}

/// The name of a listed project's entry.
fn project_entry() -> String {
    format!("{PROJECT_NAME}, project {PROJECT}, not added")
}

// ----- reading the tree ------------------------------------------------------------------------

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

/// Whether some text in the tree contains `fragment`.
fn says(harness: &Shell, fragment: &str) -> bool {
    everything(harness).contains(fragment)
}

/// The visible nodes with `role` and `label`; a disabled control has a hidden twin that holds
/// its reason.
fn all_visible<'h>(harness: &'h Shell, role: Role, label: &str) -> Vec<egui_kittest::Node<'h>> {
    let label = label.to_owned();
    harness
        .query_all_by(move |node| {
            node.role() == role
                && !node.is_hidden()
                && node.label().as_deref() == Some(label.as_str())
        })
        .collect()
}

fn visible<'h>(harness: &'h Shell, role: Role, label: &str) -> egui_kittest::Node<'h> {
    let mut nodes = all_visible(harness, role, label);
    assert!(
        !nodes.is_empty(),
        "no visible {role:?} named {label}:\n{}",
        everything(harness)
    );
    nodes.remove(0)
}

/// Whether the button `label` is there and can be pressed.
fn enabled(harness: &Shell, label: &str) -> bool {
    !visible(harness, Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

/// The label of the focused node.
fn focused(harness: &Shell) -> Option<String> {
    harness
        .query_all_by(|node| node.is_focused())
        .find_map(|node| node.accesskit_node().label())
}

// ----- acting ----------------------------------------------------------------------------------

/// Presses the (first) button `label` through the accessibility tree and lets everything
/// settle.
fn press(signing: &Signing, harness: &mut Shell, label: &str) {
    visible(harness, Role::Button, label).click_accesskit();
    harness.run_ok();
    signing.settle(harness);
}

/// Pastes `text` into the field `label`, whatever its role.
fn paste(signing: &Signing, harness: &mut Shell, label: &str, text: &str) {
    let label = label.to_owned();
    harness
        .query_all_by(move |node| {
            matches!(
                node.role(),
                Role::PasswordInput | Role::TextInput | Role::MultilineTextInput
            ) && node.label().as_deref() == Some(label.as_str())
        })
        .next()
        .expect("no field of that name")
        .focus();
    harness.run_ok();
    harness.event(egui::Event::Paste(text.to_owned()));
    harness.run_ok();
    signing.settle(harness);
}

/// Types `text` into the text field `label`.
fn type_into(harness: &mut Shell, label: &str, text: &str) {
    let field = harness.get_by_role_and_label(Role::TextInput, label);
    field.focus();
    field.type_text(text);
    harness.run_ok();
}

/// Opens Add connection at Google sign-in.
fn open_google(signing: &Signing, harness: &mut Shell) {
    open_add(harness);
    press(signing, harness, "Sign in with a Google account");
}

/// Types the client's ID and secret and goes on to the review.
fn type_client(signing: &Signing, harness: &mut Shell) {
    type_into(harness, "Client ID", CLIENT_ID);
    paste(signing, harness, "Client secret", CLIENT_SECRET);
    press(signing, harness, "Use this ID and secret");
}

/// Names the reviewed client Mine and saves it: the services step follows.
fn save_client(signing: &Signing, harness: &mut Shell) {
    type_into(harness, "Name of the client", "Mine");
    press(signing, harness, "Save the client");
}

/// From Home: Add connection, a client typed and saved, the services as they are, and the
/// browser's answer; the decision follows.
fn to_decision(signing: &Signing, harness: &mut Shell) {
    open_google(signing, harness);
    type_client(signing, harness);
    save_client(signing, harness);
    press(signing, harness, "Continue in your browser");
}

/// From Home: an account signed in and kept, and Add connection closed.
fn keep_account(signing: &Signing, harness: &mut Shell) {
    to_decision(signing, harness);
    press(signing, harness, "Keep this account");
    press(signing, harness, "Done");
}

/// The scopes of the last page the engine opened in the browser.
fn asked_scopes(signing: &Signing) -> Vec<String> {
    let opened = signing.browser.opened();
    let url = opened.last().expect("no page was opened");
    url.query_pairs()
        .find(|(name, _)| name == "scope")
        .map(|(_, value)| value.split(' ').map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Mounts the app with an account kept and its listing shown.
fn with_account(signing: &Signing, width: f32) -> Shell {
    let mut harness = signing.mount(width, HEIGHT);
    keep_account(signing, &mut harness);
    harness
}

// ----- the method ------------------------------------------------------------------------------

#[test]
fn the_method_is_offered_where_the_host_can_sign_in_and_arrives_later_on_the_web() {
    covers!(UI: "CON-001");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    open_add(&mut harness);
    assert!(enabled(&harness, "Sign in with a Google account"));

    let adding = Adding::on(PlatformKind::Web);
    let mut harness = adding.mount(WIDE, HEIGHT);
    open_add(&mut harness);
    assert!(!enabled(&harness, "Sign in with a Google account"));
    assert!(says(
        &harness,
        "This method arrives in the web version in a later release."
    ));
}

// ----- the client ------------------------------------------------------------------------------

#[test]
fn with_no_client_saved_the_guide_shows_each_console_page_and_opens_it_through_the_opener() {
    covers!(UI: "CON-134", "SEC-032");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    open_google(&signing, &mut harness);
    for page in [CLIENTS_PAGE, PERSONAL_PAGE, LIBRARY_PAGE] {
        assert!(says(&harness, page), "{page} is not shown in full");
    }
    assert!(says(&harness, "FireCraft has no OAuth client of its own"));
    assert!(says(&harness, "only the Google account that created it"));
    assert!(says(&harness, "sign in again every seven days"));
    press(&signing, &mut harness, "Open in your browser");
    let opened: Vec<String> = signing
        .opener
        .opened()
        .iter()
        .map(|url| url.as_str().to_owned())
        .collect();
    assert_eq!(opened, vec![CLIENTS_PAGE.to_owned()]);
    // The engine opened nothing: the sign-in has not started.
    assert!(signing.browser.opened().is_empty());
}

#[test]
fn each_refusal_of_a_client_has_its_sentence_and_never_quotes_the_file() {
    covers!(UI: "CON-129", "SEC-128");
    let refused = [
        (
            web_client_file(),
            "it is a client of the type Web application",
        ),
        (
            key_file("fc-test@demo-project.iam.gserviceaccount.com", 3),
            "it is a service account key, not an OAuth client",
        ),
        (String::from("shopping: milk, eggs"), "it is not JSON"),
        (
            String::from(r#"{"installed":{"client_id":"has spaces in it"}}"#),
            "the client ID must be 1 to 256",
        ),
    ];
    for (text, sentence) in refused {
        let signing = Signing::new();
        let mut harness = signing.mount(WIDE, HEIGHT);
        open_google(&signing, &mut harness);
        paste(&signing, &mut harness, "Client file text", &text);
        press(&signing, &mut harness, "Use the pasted client file");
        let shown = everything(&harness);
        assert!(shown.contains("The pasted text was not used"), "{shown}");
        assert!(shown.contains(sentence), "{sentence}: {shown}");
        for quoted in [CLIENT_ID, CLIENT_SECRET, "shopping", "has spaces"] {
            assert!(!shown.contains(quoted), "the file is quoted: {quoted}");
        }
        assert!(signing.clients().is_empty());
    }

    // The engine judges the client before it is shown for saving (CON-129): a file without a
    // secret, and a typed ID it refuses, are not used, in a sentence that quotes nothing.
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    open_google(&signing, &mut harness);
    signing.picker.choose_files(vec![FakeFileSource::new(
        "client.json",
        client_file_without_secret().into_bytes(),
    )]);
    press(&signing, &mut harness, "Choose the client file");
    let shown = everything(&harness);
    assert!(
        shown.contains("client.json was not used: its client has no secret"),
        "{shown}"
    );
    assert!(!shown.contains("Save the client"), "{shown}");
    assert!(signing.clients().is_empty());

    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    open_google(&signing, &mut harness);
    type_into(&mut harness, "Client ID", "not an id");
    paste(&signing, &mut harness, "Client secret", CLIENT_SECRET);
    press(&signing, &mut harness, "Use this ID and secret");
    let shown = everything(&harness);
    assert!(
        shown.contains("The typed client was not used: the client ID must be 1 to 256"),
        "{shown}"
    );
    assert!(!shown.contains(CLIENT_SECRET));
    assert!(signing.clients().is_empty());
}

#[test]
fn the_secret_is_masked_kept_out_of_the_tree_and_erased_with_its_undo_history() {
    covers!(UI: "CON-129", "CON-012", "SEC-033");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    open_google(&signing, &mut harness);
    type_into(&mut harness, "Client ID", CLIENT_ID);
    paste(&signing, &mut harness, "Client secret", CLIENT_SECRET);
    assert!(has(&harness, Role::PasswordInput, "Client secret"));
    assert!(has(&harness, Role::PasswordInput, "Client file text"));
    assert!(!says(&harness, CLIENT_SECRET), "the tree holds the secret");
    press(&signing, &mut harness, "Use this ID and secret");
    let [file_field, secret_field] = client_secret_fields();
    for field in [file_field, secret_field] {
        if let Some(state) = TextEditState::load(&harness.ctx, field) {
            assert!(!format!("{:?}", state.undoer()).contains(CLIENT_SECRET));
        }
    }
    assert!(!says(&harness, CLIENT_SECRET));
    save_client(&signing, &mut harness);
    // Pasted, it may be in the clipboard still: clearing it is offered.
    assert!(says(&harness, "it is still in the clipboard"));
    assert!(enabled(&harness, "Clear the clipboard"));

    // Escape closes Add connection and empties both fields with their history.
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    open_google(&signing, &mut harness);
    paste(&signing, &mut harness, "Client secret", CLIENT_SECRET);
    paste(&signing, &mut harness, "Client file text", &client_file());
    harness.key_press(Key::Escape);
    harness.run_ok();
    assert!(!has(&harness, Role::Dialog, "Add connection"));
    for field in client_secret_fields() {
        assert!(TextEditState::load(&harness.ctx, field).is_none());
    }
    assert!(signing.clients().is_empty());
}

#[test]
fn before_saving_the_client_id_is_shown_in_full_with_who_controls_the_client() {
    covers!(UI: "CON-129", "CON-133");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    open_google(&signing, &mut harness);
    signing.picker.choose_files(vec![FakeFileSource::new(
        "client.json",
        client_file().into_bytes(),
    )]);
    press(&signing, &mut harness, "Choose the client file");
    assert!(says(&harness, CLIENT_ID), "the ID is not shown in full");
    assert!(says(
        &harness,
        "whoever controls that project controls the client"
    ));
    assert!(!says(&harness, CLIENT_SECRET));
    assert!(!enabled(&harness, "Save the client"));
    assert!(signing.clients().is_empty());
    save_client(&signing, &mut harness);
    let clients = signing.clients();
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0].client_id, CLIENT_ID);
    assert_eq!(clients[0].name, "Mine");
    // A file chosen is not in the clipboard: nothing is offered.
    assert!(!says(&harness, "it is still in the clipboard"));
}

#[test]
fn with_clients_saved_one_is_chosen_another_added_and_one_in_use_cannot_be_removed() {
    covers!(UI: "CON-133");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    open_google(&signing, &mut harness);
    let chooser = format!("Mine ({}…)", signing.clients()[0].chooser_label);
    assert!(
        has(&harness, Role::RadioButton, &chooser),
        "{}",
        everything(&harness)
    );
    assert!(says(&harness, CLIENT_ID));
    assert!(!enabled(&harness, "Remove this client"));
    assert!(says(
        &harness,
        &format!("The client Mine is used by {ADDRESS}")
    ));
    press(&signing, &mut harness, "Add another client");
    assert!(says(&harness, "FireCraft has no OAuth client of its own"));
    press(&signing, &mut harness, "Back to the clients");
    press(&signing, &mut harness, "Continue");
    assert!(says(&harness, "Choose what the account lets FireCraft do"));
}

// ----- the services ----------------------------------------------------------------------------

#[test]
fn the_services_step_names_each_scope_says_the_two_sentences_and_asks_only_for_the_chosen() {
    covers!(UI: "CON-105");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    open_google(&signing, &mut harness);
    type_client(&signing, &mut harness);
    save_client(&signing, &mut harness);
    for label in [
        "Your Firebase projects (firebase.readonly)",
        "Cloud Firestore (datastore)",
        "Authentication (firebase)",
        "Realtime Database instances (firebase.readonly)",
        "Cloud Storage buckets (firebase)",
    ] {
        assert!(has(&harness, Role::CheckBox, label), "{label}");
    }
    assert!(says(
        &harness,
        "What you grant belongs to the Google account, not to one connection"
    ));
    assert!(says(
        &harness,
        "A read-only connection is kept from writing by FireCraft, not by Google"
    ));
    // The projects are always asked for.
    assert!(
        visible(
            &harness,
            Role::CheckBox,
            "Your Firebase projects (firebase.readonly)"
        )
        .accesskit_node()
        .is_disabled()
    );
    activate(&mut harness, Role::CheckBox, "Cloud Firestore (datastore)");
    signing.browser.browse(Browsing::Silent);
    press(&signing, &mut harness, "Continue in your browser");
    let scopes = asked_scopes(&signing);
    assert!(
        scopes.iter().any(|scope| scope == PROJECTS_SCOPE),
        "{scopes:?}"
    );
    assert!(
        scopes.iter().any(|scope| scope == FIRESTORE_SCOPE),
        "{scopes:?}"
    );
    assert!(
        !scopes
            .iter()
            .any(|scope| scope == "https://www.googleapis.com/auth/firebase"),
        "{scopes:?}"
    );
}

/// What a test sets up before the sign-in.
type Setting = fn(&Signing);

// ----- the browser -----------------------------------------------------------------------------

#[test]
fn each_ending_of_the_browser_step_is_said_in_words_of_its_own_and_saves_nothing() {
    covers!(UI: "UX-160", "CON-080", "CON-131");
    let endings: [(&str, Setting, &str); 6] = [
        (
            "refused",
            |s| s.browser.browse(Browsing::Refuses),
            "You did not allow access on Google's page",
        ),
        (
            "error",
            |s| s.browser.browse(Browsing::GoogleError),
            "Google's page answered with the error",
        ),
        (
            "unusable",
            |s| s.browser.browse(Browsing::Unusable),
            "could not be used, so nothing was saved",
        ),
        (
            "not opened",
            |s| s.browser.browse(Browsing::NotOpened),
            "The browser could not be opened",
        ),
        (
            "no refresh token",
            |s| s.google.without_refresh_token(),
            "Google's answer has no refresh token",
        ),
        (
            "timed out",
            |s| s.browser.browse(Browsing::Silent),
            "No answer came from the browser within five minutes",
        ),
    ];
    for (name, set, sentence) in endings {
        let signing = Signing::new();
        let mut harness = signing.mount(WIDE, HEIGHT);
        set(&signing);
        to_decision(&signing, &mut harness);
        if name == "timed out" {
            assert!(says(&harness, "Waiting for your answer in the browser"));
            signing.clock.advance(Duration::from_secs(5 * 60));
            signing.settle(&mut harness);
        }
        let shown = everything(&harness);
        assert!(shown.contains(sentence), "{name}: {shown}");
        if name == "no refresh token" {
            assert!(shown.contains(MANUAL_PAGE), "{name}: the page is not named");
        }
        assert!(enabled(&harness, "Sign in again"), "{name}");
        assert!(signing.accounts().is_empty(), "{name}");
        assert_eq!(signing.browser.listeners_open(), 0, "{name}");
    }
}

#[test]
fn stop_waiting_and_cancel_close_the_wait_and_save_nothing() {
    covers!(UI: "UX-160", "CON-080");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    signing.browser.browse(Browsing::Silent);
    to_decision(&signing, &mut harness);
    assert!(says(&harness, "Waiting for your answer in the browser"));
    assert_eq!(signing.browser.listeners_open(), 1);
    press(&signing, &mut harness, "Stop waiting");
    assert!(says(
        &harness,
        "The sign-in was cancelled. Nothing was saved."
    ));
    assert_eq!(signing.browser.listeners_open(), 0);

    press(&signing, &mut harness, "Sign in again");
    press(&signing, &mut harness, "Continue in your browser");
    assert_eq!(signing.browser.listeners_open(), 1);
    press(&signing, &mut harness, "Cancel");
    assert!(!has(&harness, Role::Dialog, "Add connection"));
    assert_eq!(signing.browser.listeners_open(), 0);
    assert!(signing.accounts().is_empty());
}

// ----- the decision ----------------------------------------------------------------------------

#[test]
fn keeping_the_account_lists_it_on_home_with_its_projects_listed_once() {
    covers!(UI: "CON-132", "UX-363");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    to_decision(&signing, &mut harness);
    assert!(says(
        &harness,
        &format!("{ADDRESS} signed in with the client Mine")
    ));
    assert!(says(&harness, "Nothing is saved until you choose"));
    assert!(signing.accounts().is_empty());
    press(&signing, &mut harness, "Keep this account");
    assert!(says(&harness, &format!("{ADDRESS} is kept")));
    press(&signing, &mut harness, "Done");
    assert_eq!(signing.accounts().len(), 1);
    assert!(has(&harness, Role::Button, &account_entry()));
    assert!(has(&harness, Role::Button, &project_entry()));
    assert_eq!(signing.google.sent_to("/v1beta1/projects"), 1);
    signing.settle(&mut harness);
    assert_eq!(signing.google.sent_to("/v1beta1/projects"), 1);
}

#[test]
fn declining_keeps_nothing_and_names_the_page_where_access_is_removed() {
    covers!(UI: "CON-132");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    to_decision(&signing, &mut harness);
    press(&signing, &mut harness, "Don't keep");
    assert!(says(&harness, "Nothing was kept."));
    assert!(says(&harness, MANUAL_PAGE));
    assert!(signing.accounts().is_empty());
    assert_eq!(signing.google.sent_to("/revoke"), 0);
}

#[test]
fn another_account_than_the_one_asked_for_shows_both_addresses() {
    covers!(UI: "CON-130", "CON-132");
    let signing = Signing::new();
    signing.google.grants(&[]);
    let mut harness = with_account(&signing, WIDE);
    signing.google.signs_in_as_other();
    signing.google.grants(&[PROJECTS_SCOPE]);
    press(&signing, &mut harness, "Grant access");
    let shown = everything(&harness);
    assert!(
        shown.contains(&format!(
            "You signed in as {OTHER_ADDRESS}, but this sign-in is for {ADDRESS}"
        )),
        "{shown}"
    );
    assert_eq!(signing.accounts().len(), 1);
    assert!(!signing.accounts()[0].lists_projects);
}

#[test]
fn an_expired_decision_says_so_and_offers_to_sign_in_again() {
    covers!(UI: "CON-132");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    to_decision(&signing, &mut harness);
    signing.clock.advance(Duration::from_secs(11 * 60));
    signing.settle(&mut harness);
    press(&signing, &mut harness, "Keep this account");
    assert!(says(&harness, "This choice waited too long"));
    assert!(enabled(&harness, "Sign in again"));
    assert!(signing.accounts().is_empty());
}

/// A client that was replaced while the question waited is told of, and the question is over.
#[test]
fn an_account_whose_client_went_meanwhile_is_not_kept_and_the_reason_is_said() {
    covers!(UI: "CON-132", "CON-133");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    to_decision(&signing, &mut harness);
    let client = signing.clients()[0].id.clone();
    signing.replaces_client(client);
    press(&signing, &mut harness, "Keep this account");
    assert!(says(
        &harness,
        "another one took its place, so nothing was saved"
    ));
    assert!(!has(&harness, Role::Button, "Keep this account"));
    assert!(enabled(&harness, "Sign in again"));
    assert!(signing.accounts().is_empty());
}

// ----- Home ------------------------------------------------------------------------------------

/// The names of the buttons in the tree, in order.
fn buttons(harness: &Shell) -> Vec<String> {
    harness
        .query_all_by_role(Role::Button)
        .filter(|node| !node.accesskit_node().is_hidden())
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// Adds the listed project from Home, tagged Development.
fn add_listed(signing: &Signing, harness: &mut Shell) {
    visible(harness, Role::Button, &project_entry()).click_accesskit();
    harness.run_ok();
    signing.settle(harness);
    activate(harness, Role::RadioButton, "Development");
    press(signing, harness, "Add and open");
}

#[test]
fn home_lists_a_kept_account_after_the_connections_and_showing_it_sends_nothing() {
    covers!(UI: "UX-360", "UX-363", "UX-362");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    assert!(!says(&harness, "No projects yet"));
    add_listed(&signing, &mut harness);
    drop(harness);
    let signing = signing.restarted();
    let before = signing.google.received().len();
    let mut harness = signing.mount(WIDE, HEIGHT);
    signing.settle(&mut harness);
    assert_eq!(
        signing.google.received().len(),
        before,
        "showing Home sent a request"
    );
    let order = buttons(&harness);
    let connection = signing.connections()[0].name.clone();
    let connection_at = order
        .iter()
        .position(|label| label.starts_with(&format!("{connection}, project ")))
        .unwrap();
    let account_at = order
        .iter()
        .position(|label| *label == account_entry())
        .unwrap();
    assert!(connection_at < account_at, "{order:#?}");

    // Show projects reads Google and stores nothing.
    let records = signing.records();
    let listings = signing.google.sent_to("/v1beta1/projects");
    press(&signing, &mut harness, "Show projects");
    assert_eq!(signing.google.sent_to("/v1beta1/projects"), listings + 1);
    assert_eq!(signing.records(), records, "the listing changed the store");
    // The project added is not offered again; the other is.
    assert!(!has(&harness, Role::Button, &project_entry()));
    assert!(says(&harness, "Other demo, project demo-other, not added"));
}

#[test]
fn the_listing_runs_and_can_be_cancelled() {
    covers!(UI: "UX-363", "CON-024");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    signing.google.gate.hold();
    press(&signing, &mut harness, "Refresh the project list");
    assert!(says(&harness, "Listing the account's projects"));
    press(&signing, &mut harness, "Cancel the listing");
    assert!(says(&harness, "The listing was cancelled."));
    signing.google.gate.release();
    signing.settle(&mut harness);
    assert!(says(&harness, "The listing was cancelled."));
    press(&signing, &mut harness, "Show projects");
    assert!(has(&harness, Role::Button, &project_entry()));
}

#[test]
fn a_refused_incomplete_or_not_granted_listing_says_so_and_offers_a_project_id() {
    covers!(UI: "UX-363", "CON-024", "CON-102", "CON-105");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    signing.google.listing(Projects::Refused);
    press(&signing, &mut harness, "Refresh the project list");
    assert!(says(
        &harness,
        &format!("the permission {LIST_PERMISSION} is missing")
    ));
    assert!(enabled(&harness, "Type a project ID"));

    signing.google.listing(Projects::Endless);
    press(&signing, &mut harness, "Refresh the project list");
    assert!(says(&harness, "The listing stopped after 100 pages"));
    assert!(enabled(&harness, "Type a project ID"));
    assert!(has(&harness, Role::Button, &project_entry()));

    let signing = Signing::new();
    signing.google.grants(&[]);
    let harness = with_account(&signing, WIDE);
    assert!(says(
        &harness,
        "The account did not grant the listing of its Firebase projects"
    ));
    assert_eq!(signing.google.sent_to("/v1beta1/projects"), 0);
    assert!(enabled(&harness, "Type a project ID"));
    assert!(enabled(&harness, "Grant access"));
}

#[test]
fn adding_a_listed_project_asks_only_for_the_tag_then_saves_and_opens_it() {
    covers!(UI: "UX-363", "CON-003");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    visible(&harness, Role::Button, &project_entry()).click_accesskit();
    harness.run_ok();
    signing.settle(&mut harness);
    assert!(has(&harness, Role::Dialog, &format!("Add {PROJECT}")));
    assert!(
        harness
            .query_by_role_and_label(Role::TextInput, "Project ID")
            .is_none()
    );
    // No tag is chosen at first.
    assert!(!enabled(&harness, "Add and open"));
    assert!(
        harness
            .query_all_by_role(Role::RadioButton)
            .all(|node| node.accesskit_node().toggled() != Some(egui::accesskit::Toggled::True))
    );
    activate(&mut harness, Role::RadioButton, "Development");
    press(&signing, &mut harness, "Add and open");
    let connections = signing.connections();
    assert_eq!(connections.len(), 1);
    assert_eq!(connections[0].project_id, PROJECT);
    assert_eq!(harness.state().0.destination(), Destination::Overview);
    assert_eq!(
        harness.state().0.active_connection(),
        Some(connections[0].id.as_str())
    );
    activate(&mut harness, Role::Button, "Home");
    signing.settle(&mut harness);
    assert!(!has(&harness, Role::Button, &project_entry()));
    assert!(says(&harness, "Other demo, project demo-other, not added"));
}

#[test]
fn a_project_id_typed_for_an_account_is_tested_before_it_is_saved() {
    covers!(UI: "CON-102");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    press(&signing, &mut harness, "Type a project ID");
    type_into(&mut harness, "Project ID", "demo-other");
    activate(&mut harness, Role::RadioButton, "Staging");
    press(&signing, &mut harness, "Add and open");
    let connections = signing.connections();
    assert_eq!(connections.len(), 1);
    assert_eq!(connections[0].project_id, "demo-other");
    assert_eq!(harness.state().0.destination(), Destination::Overview);
}

#[test]
fn search_covers_the_listed_projects_and_the_addresses() {
    covers!(UI: "UX-364", "SEC-128");
    let signing = Signing::new();
    signing.google.set_projects(9);
    let mut harness = with_account(&signing, WIDE);
    let field = harness.get_by_label("Search projects");
    field.focus();
    field.type_text("project-3");
    harness.run_ok();
    signing.settle(&mut harness);
    assert!(says(&harness, "project-3, not added"));
    assert!(!says(&harness, "project-4, not added"));
    let field = harness.get_by_label("Search projects");
    field.focus();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.key_press(Key::Backspace);
    harness
        .get_by_label("Search projects")
        .type_text("someone@");
    harness.run_ok();
    signing.settle(&mut harness);
    assert!(has(&harness, Role::Button, &account_entry()));
    assert!(says(&harness, "project-4, not added"));
}

// ----- signing out -----------------------------------------------------------------------------

/// Opens the sign-out confirmation of the account from its button.
fn ask_sign_out(signing: &Signing, harness: &mut Shell) {
    press(signing, harness, "Sign out");
    assert!(has(harness, Role::Dialog, &format!("Sign out {ADDRESS}?")));
}

#[test]
fn signing_out_states_what_it_ends_with_cancel_focused() {
    covers!(UI: "CON-106", "CON-109", "SEC-124");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    add_listed(&signing, &mut harness);
    activate(&mut harness, Role::Button, "Home");
    signing.settle(&mut harness);
    let name = signing.connections()[0].name.clone();
    ask_sign_out(&signing, &mut harness);
    let shown = everything(&harness);
    assert!(
        shown.contains("FireCraft asks Google to end its access"),
        "{shown}"
    );
    assert!(
        shown.contains("any client of the same Google Cloud project"),
        "{shown}"
    );
    assert!(
        shown.contains(&format!("1 connection is removed with it: {name}.")),
        "{shown}"
    );
    assert!(shown.contains("This cannot be undone."), "{shown}");
    assert_eq!(focused(&harness).as_deref(), Some("Cancel"));
    press(&signing, &mut harness, "Cancel");
    assert!(!has(
        &harness,
        Role::Dialog,
        &format!("Sign out {ADDRESS}?")
    ));
    assert_eq!(signing.accounts().len(), 1);
    assert_eq!(signing.connections().len(), 1);
    assert_eq!(signing.google.sent_to("/revoke"), 0);
}

/// The connections that go with an account are named with how many more there are when their names
/// are long, so that the words after them keep their place (SEC-128).
#[test]
fn signing_out_names_many_connections_in_a_bounded_list() {
    covers!(UI: "SEC-128");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    add_listed(&signing, &mut harness);
    let of = signing.connections()[0].id.clone();
    for letter in ["a", "b", "c", "d", "e"] {
        signing.duplicate(&of, letter.repeat(200));
    }
    activate(&mut harness, Role::Button, "Home");
    signing.settle(&mut harness);
    ask_sign_out(&signing, &mut harness);
    let shown = everything(&harness);
    let (_, listed) = shown
        .split_once("6 connections are removed with it: ")
        .unwrap();
    let (listed, _) = listed.split_once(" more.").unwrap();
    assert!(listed.chars().count() < 700, "{listed}");
}

#[test]
fn each_ending_of_signing_out_is_said_and_an_unconfirmed_one_names_the_page() {
    covers!(UI: "CON-106", "CON-109");
    for revoke in [Revoke::Confirms, Revoke::Refuses, Revoke::NeverAnswers] {
        let signing = Signing::new();
        let mut harness = with_account(&signing, WIDE);
        signing.google.revoke(revoke);
        ask_sign_out(&signing, &mut harness);
        let title = format!("Sign out {ADDRESS}?");
        let dialog = harness.get_by_role_and_label(Role::Dialog, &title);
        dialog
            .get_by_role_and_label(Role::Button, "Sign out")
            .click_accesskit();
        harness.run_ok();
        signing.settle(&mut harness);
        if revoke == Revoke::NeverAnswers {
            signing.clock.advance(Duration::from_secs(10));
            signing.settle(&mut harness);
        }
        let shown = everything(&harness);
        if revoke == Revoke::Confirms {
            assert!(
                shown.contains("Google confirmed that its access ended"),
                "{shown}"
            );
            assert!(!shown.contains(MANUAL_PAGE));
        } else {
            assert!(
                shown.contains("Google did not confirm that its access ended"),
                "{revoke:?}: {shown}"
            );
            assert!(shown.contains(MANUAL_PAGE), "{revoke:?}");
        }
        assert!(signing.accounts().is_empty(), "{revoke:?}");
        assert!(!has(&harness, Role::Button, &account_entry()));
    }

    // Google had ended the grant already: nothing is sent.
    let signing = Signing::new();
    let harness = with_account(&signing, WIDE);
    drop(harness);
    signing.google.ends_grants();
    let signing = signing.restarted();
    let mut harness = signing.mount(WIDE, HEIGHT);
    press(&signing, &mut harness, "Show projects");
    ask_sign_out(&signing, &mut harness);
    assert!(says(&harness, "Google has already ended the access"));
    let title = format!("Sign out {ADDRESS}?");
    let dialog = harness.get_by_role_and_label(Role::Dialog, &title);
    dialog
        .get_by_role_and_label(Role::Button, "Sign out")
        .click_accesskit();
    harness.run_ok();
    signing.settle(&mut harness);
    assert!(says(
        &harness,
        "Google had already ended its access, so nothing was sent"
    ));
    assert_eq!(signing.google.sent_to("/revoke"), 0);
}

/// The account could not be removed after the attempt to end its access: both are said, with the page
/// where the access is removed when Google did not confirm that it ended. Whether Google was reached is
/// not known then, and not claimed. Where it did confirm, a second try may puzzle, and that is said.
#[test]
fn a_sign_out_that_does_not_finish_says_what_google_answered() {
    covers!(UI: "CON-106");
    for revoke in [Revoke::Confirms, Revoke::Refuses] {
        let signing = Signing::new();
        let mut harness = with_account(&signing, WIDE);
        signing.google.revoke(revoke);
        ask_sign_out(&signing, &mut harness);
        signing.saved.kv.cut_after(0);
        let title = format!("Sign out {ADDRESS}?");
        let dialog = harness.get_by_role_and_label(Role::Dialog, &title);
        dialog
            .get_by_role_and_label(Role::Button, "Sign out")
            .click_accesskit();
        harness.run_ok();
        signing.settle(&mut harness);
        signing.saved.kv.restore();
        let shown = everything(&harness);
        let answered = if revoke == Revoke::Confirms {
            "Google confirmed that the access of"
        } else {
            "Google did not confirm that the access of"
        };
        assert!(shown.contains(answered), "{shown}");
        assert!(!shown.contains("Google was asked"), "{shown}");
        let again = "Google may not confirm it a second time";
        assert_eq!(shown.contains(again), revoke == Revoke::Confirms);
        assert!(shown.contains("could not remove the account from this device"));
        assert_eq!(shown.contains(MANUAL_PAGE), revoke == Revoke::Refuses);
        assert_eq!(signing.accounts().len(), 1);
    }
}

// ----- signing in again and granting -----------------------------------------------------------

/// An account kept with the projects listed and one connection, whose grant Google then ended,
/// on the next run of the program, where a listing found that out. Home shows it.
fn ended_grant() -> (Signing, Shell) {
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    add_listed(&signing, &mut harness);
    drop(harness);
    signing.google.ends_grants();
    let signing = signing.restarted();
    let mut harness = signing.mount(WIDE, HEIGHT);
    press(&signing, &mut harness, "Show projects");
    (signing, harness)
}

#[test]
fn sign_in_again_from_the_account_on_home() {
    covers!(UI: "CON-130", "UX-363");
    let (signing, mut harness) = ended_grant();
    assert!(says(&harness, "Needs attention: Google ended its sign-in"));
    let opened = signing.browser.opened().len();
    press(&signing, &mut harness, "Sign in again");
    assert_eq!(signing.browser.opened().len(), opened + 1);
    assert!(says(&harness, &format!("{ADDRESS} is signed in again")));
    press(&signing, &mut harness, "Done");
    assert!(!has(&harness, Role::Dialog, "Add connection"));
}

/// Google sign-in started from Home skips the method chooser, so its own steps say once that
/// FireCraft acts with the IAM permissions of the credential and that Security Rules do not
/// apply (CON-107).
#[test]
fn google_sign_in_from_home_says_that_security_rules_do_not_apply() {
    covers!(UI: "CON-107");
    let (signing, mut harness) = ended_grant();
    press(&signing, &mut harness, "Sign in again");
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
fn sign_in_again_from_a_connections_overview() {
    covers!(UI: "CON-130", "UX-361");
    let (signing, mut harness) = ended_grant();
    let name = signing.connections()[0].name.clone();
    let entry = buttons(&harness)
        .into_iter()
        .find(|label| label.starts_with(&format!("{name}, project ")))
        .unwrap();
    activate(&mut harness, Role::Button, &entry);
    signing.settle(&mut harness);
    assert_eq!(harness.state().0.destination(), Destination::Overview);
    // Its test finds that Google ended the sign-in.
    press(&signing, &mut harness, "Test again");
    let opened = signing.browser.opened().len();
    press(&signing, &mut harness, "Sign in again");
    assert_eq!(signing.browser.opened().len(), opened + 1);
    assert!(says(&harness, &format!("{ADDRESS} is signed in again")));
}

#[test]
fn grant_access_from_a_tests_not_granted_result() {
    covers!(UI: "CON-105", "UX-361");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    add_listed(&signing, &mut harness);
    press(&signing, &mut harness, "Test again");
    assert!(
        enabled(&harness, "Grant access to Cloud Firestore"),
        "{}",
        everything(&harness)
    );
    signing.google.grants(&[PROJECTS_SCOPE, FIRESTORE_SCOPE]);
    press(&signing, &mut harness, "Grant access to Cloud Firestore");
    let scopes = asked_scopes(&signing);
    assert!(
        scopes.iter().any(|scope| scope == FIRESTORE_SCOPE),
        "{scopes:?}"
    );
    assert!(has(&harness, Role::Dialog, "Add connection"));
}

#[test]
fn grant_access_from_the_account_on_home_asks_for_the_listing() {
    covers!(UI: "CON-105", "UX-363");
    let signing = Signing::new();
    signing.google.grants(&[]);
    let mut harness = with_account(&signing, WIDE);
    signing.google.grants(&[PROJECTS_SCOPE]);
    press(&signing, &mut harness, "Grant access");
    let scopes = asked_scopes(&signing);
    assert!(
        scopes.iter().any(|scope| scope == PROJECTS_SCOPE),
        "{scopes:?}"
    );
    assert!(signing.accounts()[0].lists_projects);
}

#[test]
fn a_refused_client_leads_to_supplying_it_again() {
    covers!(UI: "CON-133");
    let signing = Signing::new();
    let harness = with_account(&signing, WIDE);
    drop(harness);
    signing.google.refuses_client();
    let signing = signing.restarted();
    let mut harness = signing.mount(WIDE, HEIGHT);
    press(&signing, &mut harness, "Show projects");
    assert!(says(
        &harness,
        "Needs attention: Google refused its OAuth client"
    ));
    press(&signing, &mut harness, "Supply the client");
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert!(says(&harness, "FireCraft has no OAuth client of its own"));
    assert!(
        harness
            .query_by_role_and_label(Role::Button, "Back to the clients")
            .is_none()
    );
}

// ----- a dropped client file -------------------------------------------------------------------

#[test]
fn a_client_file_dropped_on_home_starts_add_connection_at_the_client() {
    covers!(UI: "UX-362", "CON-129");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    signing.picker.place_dropped(
        "/dropped/client.json",
        FakeFileSource::new("client.json", client_file().into_bytes()),
    );
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Dropped(dropped("/dropped/client.json")));
    harness.run_ok();
    signing.settle(&mut harness);
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert!(says(&harness, CLIENT_ID));
    assert!(says(&harness, "From the file client.json."));
    assert!(!says(&harness, CLIENT_SECRET));
    save_client(&signing, &mut harness);
    assert_eq!(signing.clients().len(), 1);
}

// ----- the keyboard ----------------------------------------------------------------------------

#[test]
fn the_arrow_keys_move_through_the_account_and_its_projects_and_enter_acts() {
    covers!(UI: "UX-364");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    harness
        .get_by_role_and_label(Role::Button, &account_entry())
        .focus();
    harness.run_ok();
    harness.key_press(Key::ArrowDown);
    harness.run_ok();
    assert_eq!(focused(&harness), Some(project_entry()));
    harness.key_press(Key::ArrowDown);
    harness.run_ok();
    assert_eq!(
        focused(&harness).as_deref(),
        Some("Other demo, project demo-other, not added")
    );
    harness.key_press(Key::ArrowUp);
    harness.run_ok();
    harness.key_press(Key::ArrowUp);
    harness.run_ok();
    assert_eq!(focused(&harness), Some(account_entry()));
    // Enter on the account lists its projects again.
    harness.key_press(Key::Enter);
    harness.run_ok();
    signing.settle(&mut harness);
    assert_eq!(signing.google.sent_to("/v1beta1/projects"), 2);
    // Enter on a project asks for its tag.
    harness
        .get_by_role_and_label(Role::Button, &project_entry())
        .focus();
    harness.run_ok();
    harness.key_press(Key::Enter);
    harness.run_ok();
    signing.settle(&mut harness);
    assert!(has(&harness, Role::Dialog, &format!("Add {PROJECT}")));
}

#[test]
fn in_the_compact_class_an_accounts_actions_are_in_a_menu() {
    covers!(UI: "UX-364");
    let signing = Signing::new();
    let mut harness = with_account(&signing, 360.0);
    assert!(all_visible(&harness, Role::Button, "Sign out").is_empty());
    press(&signing, &mut harness, &format!("Actions for {ADDRESS}"));
    let items: Vec<String> = harness
        .query_all_by_role(Role::MenuItem)
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    assert_eq!(items, ["Refresh the project list", "Sign out"]);
    harness
        .get_by_role_and_label(Role::MenuItem, "Sign out")
        .click();
    harness.run_ok();
    signing.settle(&mut harness);
    assert!(has(&harness, Role::Dialog, &format!("Sign out {ADDRESS}?")));
}

// ----- snapshots -------------------------------------------------------------------------------

type Screen = fn(&Signing, &mut Shell, f32);

fn screens() -> Vec<(&'static str, Screen)> {
    vec![
        ("home", |signing, harness, _| keep_account(signing, harness)),
        ("client", |signing, harness, _| {
            open_google(signing, harness)
        }),
        ("services", |signing, harness, _| {
            open_google(signing, harness);
            type_client(signing, harness);
            save_client(signing, harness);
        }),
        ("waiting", |signing, harness, _| {
            signing.browser.browse(Browsing::Silent);
            to_decision(signing, harness);
        }),
        ("decision", |signing, harness, _| {
            to_decision(signing, harness)
        }),
        ("sign-out", |signing, harness, width| {
            keep_account(signing, harness);
            if width < 600.0 {
                press(signing, harness, &format!("Actions for {ADDRESS}"));
                harness
                    .get_by_role_and_label(Role::MenuItem, "Sign out")
                    .click();
                harness.run_ok();
                signing.settle(harness);
            } else {
                press(signing, harness, "Sign out");
            }
        }),
    ]
}

#[test]
fn each_screen_in_both_themes_at_four_widths() {
    covers!(UI: "UX-363", "CON-105", "CON-129", "CON-132", "CON-106", "UX-120");
    let mut failures = Vec::new();
    for (subject, screen) in screens() {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in [360.0, 800.0, 1280.0, 1920.0] {
                let mut signing = Signing::new();
                signing.rig.preferences.theme = theme;
                let mut harness = signing.mount(width, 900.0);
                let mut preferences = harness.state().0.preferences();
                preferences.theme = theme;
                harness.state_mut().0.set_preferences(preferences);
                signing.settle(&mut harness);
                screen(&signing, &mut harness, width);
                harness.remove_cursor();
                harness.run_ok();
                let problems = firecraft_testkit::ui::tree::problems(&harness);
                assert!(problems.is_empty(), "{subject} {width}: {problems:#?}");
                let name = snapshot_name(
                    &format!("google-{subject}"),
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

#[test]
fn the_decision_says_how_long_it_waits_and_once_kept_done_stands_alone() {
    covers!(UI: "CON-080", "CON-132");
    let signing = Signing::new();
    let mut harness = signing.mount(WIDE, HEIGHT);
    to_decision(&signing, &mut harness);
    let shown = everything(&harness);
    // The engine's own time, ten minutes (CON-080).
    assert!(
        shown.contains("The choice waits up to 10 minutes; then it is dropped"),
        "{shown}"
    );
    press(&signing, &mut harness, "Keep this account");
    assert!(has(&harness, Role::Button, "Done"));
    assert!(
        !has(&harness, Role::Button, "Cancel"),
        "nothing is left to cancel"
    );
    assert_eq!(focused(&harness).as_deref(), Some("Done"));
}

#[test]
fn a_listing_does_not_read_the_accounts_again() {
    covers!(UI: "CON-132");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    // Once listed, the same action lists again (CON-110).
    visible(&harness, Role::Button, "Refresh the project list").click_accesskit();
    // Frame by frame: the listing runs as one task; once it has ended, no frame asks the engine
    // for anything more. What changed in the accounts, the engine announces.
    let mut finished = Vec::new();
    for _ in 0..12 {
        harness.run_ok();
        finished.push(signing.rig.spawner.run_until_stalled());
    }
    let listed = finished
        .iter()
        .position(|count| *count > 0)
        .expect("the listing ran");
    assert!(
        finished[listed + 1..].iter().all(|count| *count == 0),
        "the frames after the listing asked the engine again: {finished:?}"
    );
    assert!(has(&harness, Role::Button, &project_entry()));
}

#[test]
fn a_connection_imported_without_its_sign_in_begins_with_the_client() {
    covers!(UI: "LOC-041");
    let signing = Signing::new();
    let mut harness = with_account(&signing, WIDE);
    add_listed(&signing, &mut harness);
    let mut clearing = signing
        .engine
        .by(firecraft_engine::Caller::Interface)
        .call_with::<firecraft_engine::commands::data::Clear>(
        firecraft_engine::commands::data::ClearParams {
            family: firecraft_engine::commands::data::DataFamily::Credentials,
        },
        firecraft_engine::Options {
            confirm: Some(String::from("credentials")),
        },
    );
    signing.rig.spawner.run_until_stalled();
    assert!(common::adding::finished(&mut clearing).unwrap().is_ok());
    signing.settle(&mut harness);
    assert!(
        says(&harness, "Its Google sign-in is not on this device."),
        "{}",
        everything(&harness)
    );
    press(&signing, &mut harness, "Sign in");
    assert!(has(&harness, Role::Dialog, "Add connection"));
    // The method begins with the client: a client is supplied, or one saved is chosen.
    let shown = everything(&harness);
    assert!(
        shown.contains("Choose the client file") || shown.contains("Use this client"),
        "{shown}"
    );
}
