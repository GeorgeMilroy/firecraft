//! Interface tests of **Add connection** (CON-001 to CON-003, CON-010 to CON-014, CON-026 to
//! CON-029, CON-100 to CON-103, SEC-013, SEC-033, SEC-050, SEC-076, UX-362) over an engine on the
//! ports' fakes that reaches a Google played by a fake. Every flow ends where the engine says it
//! does: a connection `connections.list` returns, or nothing saved.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use std::sync::{Arc, Mutex, PoisonError};

use common::adding::{
    ACCOUNT, Adding, ENABLE_PAGE, OTHER_ACCOUNT, OTHER_PROJECT, PASTED, PERMISSION, PROJECT, Probe,
    dropped, finished, key_file, key_file_with_number_as_address, key_file_without,
    oauth_client_file, open_add, pem_of,
};
use common::{Shell, activate, click, copies, has};
use egui::accesskit::Role;
use egui::text_edit::TextEditState;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::Caller;
use firecraft_engine::commands::settings::{
    Choice, ConnectionChoice, FileSection, Import, ImportParams,
};
use firecraft_engine::connections::view::{ConnectionView, MethodName, Tag};
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::FakeFileSource;
use firecraft_ports::{BoxFuture, PlatformKind};
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::{AddStart, ClipboardWriter, secret_fields};
use firecraft_ui::appearance::ThemeChoice;

/// Tall enough that the whole dialog is on screen.
const HEIGHT: f32 = 2000.0;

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

/// The one visible node with `role` and `label`; a disabled control has a hidden twin that holds
/// its reason.
fn visible<'h>(harness: &'h Shell, role: Role, label: &str) -> egui_kittest::Node<'h> {
    let label = label.to_owned();
    let mut nodes: Vec<_> = harness
        .query_all_by(move |node| {
            node.role() == role
                && !node.is_hidden()
                && node.label().as_deref() == Some(label.as_str())
        })
        .collect();
    assert!(!nodes.is_empty(), "no visible {role:?} of that label");
    nodes.remove(0)
}

/// Whether the button `label` is there and can be pressed.
fn enabled(harness: &Shell, label: &str) -> bool {
    !visible(harness, Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

/// Presses the (first) button `label` through the accessibility tree and lets everything
/// settle.
fn press(adding: &Adding, harness: &mut Shell, label: &str) {
    visible(harness, Role::Button, label).click_accesskit();
    harness.run_ok();
    adding.settle(harness);
}

/// Presses the (first) button `label` and returns what the frame that handled the press copied.
fn press_and_copy(adding: &Adding, harness: &mut Shell, label: &str) -> Vec<String> {
    visible(harness, Role::Button, label).click_accesskit();
    harness.step();
    let copied = harness
        .output()
        .platform_output
        .commands
        .iter()
        .filter_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    harness.run_ok();
    adding.settle(harness);
    copied
}

/// Pastes `text` into the masked field `label`.
fn paste(adding: &Adding, harness: &mut Shell, label: &str, text: &str) {
    // Found by its name whatever its role, so that a field that is not masked is found too.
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
    adding.settle(harness);
}

/// Types `text` into the field `label`.
fn type_into(harness: &mut Shell, label: &str, text: &str) {
    let field = harness.get_by_role_and_label(Role::TextInput, label);
    field.focus();
    field.type_text(text);
    harness.run_ok();
}

/// Chooses the environment tag `tag`.
fn choose_tag(harness: &mut Shell, tag: &str) {
    activate(harness, Role::RadioButton, tag);
}

/// The app mounted, with Add connection open at its chooser.
fn opened(adding: &Adding, width: f32) -> Shell {
    let mut harness = adding.mount(width, HEIGHT);
    open_add(&mut harness);
    harness
}

/// Opens the key step and chooses `file` in the picker.
fn choose_key(adding: &Adding, harness: &mut Shell, name: &str, file: &str) {
    press(adding, harness, "Use a service account key");
    adding
        .picker
        .choose_files(vec![FakeFileSource::new(name, file.as_bytes().to_vec())]);
    press(adding, harness, "Choose a key file");
}

/// Adds a connection with a key of `account`, tagged Development, and closes Add connection.
fn add_with_key(adding: &Adding, harness: &mut Shell, account: &str, seed: u8) -> ConnectionView {
    open_add(harness);
    choose_key(adding, harness, "key.json", &key_file(account, seed));
    choose_tag(harness, "Development");
    press(adding, harness, "Add and test");
    press(adding, harness, "Done");
    adding.connections().pop().unwrap()
}

/// Adds a connection with the pasted token and closes Add connection.
fn add_with_token(adding: &Adding, harness: &mut Shell) -> ConnectionView {
    open_add(harness);
    press(adding, harness, "Use a pasted access token");
    paste(adding, harness, "Access token", PASTED);
    type_into(harness, "Project ID", PROJECT);
    choose_tag(harness, "Staging");
    press(adding, harness, "Add and test");
    press(adding, harness, "Done");
    adding.connections().pop().unwrap()
}

// ----- the chooser -----------------------------------------------------------------------------

#[test]
fn the_chooser_on_the_desktop_offers_a_key_and_a_token_and_says_the_rest_are_not_in_this_build() {
    covers!(UI: "CON-001", "UX-360");
    let adding = Adding::new();
    let harness = opened(&adding, 1280.0);
    for (button, works) in [
        ("Use a service account key", true),
        ("Use a pasted access token", true),
        ("Sign in with a Google account", false),
        ("Use the Google Cloud CLI sign-in", false),
        ("Connect to the emulators", true),
    ] {
        assert_eq!(enabled(&harness, button), works, "{button}");
    }
    let not_here = everything(&harness)
        .matches("This build of FireCraft does not have this method yet.")
        .count();
    assert!(not_here >= 2, "{not_here}");
}

#[test]
fn the_chooser_on_the_web_says_what_arrives_later_and_what_a_browser_cannot_do() {
    covers!(UI: "CON-001", "UX-362");
    let adding = Adding::on(PlatformKind::Web);
    let harness = opened(&adding, 1280.0);
    assert!(says(
        &harness,
        "This method arrives in the web version in a later release."
    ));
    assert!(says(&harness, "Not available here:"));
    assert!(!says(
        &harness,
        "This build of FireCraft does not have this method yet."
    ));
    assert!(!enabled(&harness, "Use the Google Cloud CLI sign-in"));
    // The web app of today keeps nothing yet: the store is not open there, so nothing can be
    // added and the store's reason is said.
}

// ----- a service account key -------------------------------------------------------------------

#[test]
fn a_key_chosen_in_the_picker_is_checked_added_tested_and_listed() {
    covers!(UI: "CON-010", "CON-002", "CON-003", "SEC-013", "UX-361");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    press(&adding, &mut harness, "Use a service account key");
    assert!(says(&harness, "long-lived") || says(&harness, "long lived"));
    adding.picker.choose_files(vec![FakeFileSource::new(
        "key.json",
        key_file(ACCOUNT, 3).into_bytes(),
    )]);
    press(&adding, &mut harness, "Choose a key file");
    assert!(says(
        &harness,
        "The key was accepted. Nothing is saved until you add the connection."
    ));
    // Checked, not saved.
    assert!(adding.connections().is_empty());
    // The picker was asked for key files only.
    let asked = adding.picker.open_requests();
    assert_eq!(asked.len(), 1);
    assert!(!asked[0].1, "one file at a time");

    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    assert!(says(&harness, "Connection saved: demo-project."));
    assert!(says(&harness, ACCOUNT));
    assert!(says(&harness, "Reachable") || says(&harness, "Listing works"));
    press(&adding, &mut harness, "Done");
    assert!(!has(&harness, Role::Dialog, "Add connection"));

    let saved = adding.connections();
    assert_eq!(saved.len(), 1);
    let connection = &saved[0];
    assert_eq!(connection.project_id, PROJECT);
    assert_eq!(connection.environment, Tag::Development);
    assert_eq!(connection.method, MethodName::ServiceAccountKey);
    assert_eq!(connection.principal.as_ref().unwrap().shown, ACCOUNT);
    // The saved connection opens at once (UX-361).
    assert_eq!(
        harness.state().0.active_connection(),
        Some(connection.id.as_str())
    );
}

#[test]
fn a_key_dropped_on_the_window_is_opened_from_its_path_through_the_picker() {
    covers!(UI: "CON-010", "UX-362", "SEC-061");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    press(&adding, &mut harness, "Use a service account key");
    adding.picker.place_dropped(
        "/dropped/key.json",
        FakeFileSource::new("key.json", key_file(ACCOUNT, 4).into_bytes()),
    );
    harness
        .input_mut()
        .dropped_files
        .push(dropped("/dropped/key.json"));
    harness.run_ok();
    adding.settle(&mut harness);
    assert_eq!(
        adding.picker.dropped_requests(),
        vec![std::path::PathBuf::from("/dropped/key.json")]
    );
    assert!(says(&harness, "The key was accepted."));
    choose_tag(&mut harness, "Production");
    press(&adding, &mut harness, "Add and test");
    press(&adding, &mut harness, "Done");
    let saved = adding.connections();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].environment, Tag::Production);
}

#[test]
fn a_key_dropped_before_add_connection_opens_it_at_the_key_step() {
    covers!(UI: "UX-362", "CON-010");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    adding.picker.place_dropped(
        "/dropped/key.json",
        FakeFileSource::new("key.json", key_file(ACCOUNT, 4).into_bytes()),
    );
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Dropped(dropped("/dropped/key.json")));
    harness.run_ok();
    adding.settle(&mut harness);
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert!(says(&harness, "The key was accepted."));
    choose_tag(&mut harness, "Staging");
    press(&adding, &mut harness, "Add and test");
    press(&adding, &mut harness, "Done");
    assert_eq!(adding.connections().len(), 1);
}

#[test]
fn a_pasted_key_leaves_nothing_in_the_field_its_undo_history_or_the_tree() {
    covers!(UI: "CON-010", "CON-012", "SEC-033");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    press(&adding, &mut harness, "Use a service account key");
    let key = key_file(ACCOUNT, 5);
    // A piece of the key's private part, as a screen reader would find it if it leaked.
    let pem = pem_of(5);
    let piece = pem.lines().nth(3).unwrap().to_owned();
    paste(&adding, &mut harness, "Key file text", &key);
    // While it is in the field, it is masked: the tree holds none of it.
    assert!(!says(&harness, &piece), "the key is in the tree");
    assert!(!says(&harness, "client_email"));
    press(&adding, &mut harness, "Use the pasted key");
    assert!(says(&harness, "The key was accepted."));

    // The field is emptied with its undo history (CON-012).
    let [key_field, _] = secret_fields();
    if let Some(state) = TextEditState::load(&harness.ctx, key_field) {
        let memory = format!("{:?}", state.undoer());
        assert!(!memory.contains(&piece), "the undo history keeps the key");
        assert!(!memory.contains("client_email"));
    }
    assert!(!says(&harness, &piece));

    // The key was pasted, so it may still be in the clipboard (SEC-033). Offering to clear it
    // writes nothing: only the press does, once, and with nothing.
    assert!(has(&harness, Role::Button, "Clear the clipboard"));
    assert_eq!(
        copies(&harness),
        Vec::<String>::new(),
        "a copy before the press"
    );
    let copied = press_and_copy(&adding, &mut harness, "Clear the clipboard");
    assert!(says(&harness, "The clipboard was emptied."));
    assert_eq!(copied, vec![String::new()]);
    assert_eq!(copies(&harness), vec![String::new()]);

    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    press(&adding, &mut harness, "Done");
    assert_eq!(adding.connections().len(), 1);
    assert!(TextEditState::load(&harness.ctx, key_field).is_none());
    assert_eq!(
        copies(&harness),
        vec![String::new()],
        "a copy after the press"
    );
}

/// A stand-in for the browser's clipboard: it records each write and refuses or does it, as
/// told. This machine's clipboard is never touched.
struct StandInClipboard {
    refuses: bool,
    written: Mutex<Vec<String>>,
}

impl ClipboardWriter for StandInClipboard {
    fn write_text(&self, text: String) -> BoxFuture<'static, Result<(), Error>> {
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(text);
        let refuses = self.refuses;
        Box::pin(async move {
            if refuses {
                Err(Error::new(
                    Category::Permission,
                    error_code!("clipboard.write_refused"),
                ))
            } else {
                Ok(())
            }
        })
    }
}

/// In the web app, emptying the clipboard goes through the browser's clipboard, and what is said
/// follows its answer: "emptied" only once the write was done; when the browser refuses, that
/// the clipboard still holds the key and that something else should be copied over it.
#[test]
fn on_the_web_the_clipboard_is_said_to_be_emptied_only_when_the_browser_did_it() {
    covers!(UI: "SEC-033", "CON-010");
    for refuses in [true, false] {
        let adding = Adding::on(PlatformKind::Web);
        let clipboard = Arc::new(StandInClipboard {
            refuses,
            written: Mutex::default(),
        });
        let port: Arc<dyn ClipboardWriter> = clipboard.clone();
        let mut harness = adding.mount_with(1280.0, HEIGHT, |app| app.with_clipboard(port));
        open_add(&mut harness);
        press(&adding, &mut harness, "Use a service account key");
        paste(
            &adding,
            &mut harness,
            "Key file text",
            &key_file(ACCOUNT, 5),
        );
        press(&adding, &mut harness, "Use the pasted key");
        assert!(
            says(&harness, "The key was accepted."),
            "{}",
            everything(&harness)
        );
        let copied = press_and_copy(&adding, &mut harness, "Clear the clipboard");
        // The browser's clipboard is written, not the toolkit's.
        assert_eq!(copied, Vec::<String>::new());
        assert_eq!(
            *clipboard
                .written
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            vec![String::new()]
        );
        let refused = "The clipboard could not be emptied: the browser refused, so it still holds \
                       the key. Copy something else over it, and clear the clipboard history if \
                       your system keeps one.";
        if refuses {
            assert!(says(&harness, refused), "{}", everything(&harness));
            assert!(!says(&harness, "The clipboard was emptied."));
        } else {
            assert!(says(&harness, "The clipboard was emptied."));
            assert!(!says(&harness, refused));
        }
        assert!(!has(&harness, Role::Button, "Clear the clipboard"));
    }
}

#[test]
fn a_copy_or_a_cut_in_a_secret_field_puts_nothing_in_the_clipboard() {
    covers!(UI: "SEC-033", "CON-010", "CON-026");
    let [key_field, token_field] = secret_fields();
    for (method, label, field, text) in [
        (
            "Use a service account key",
            "Key file text",
            key_field,
            key_file(ACCOUNT, 4),
        ),
        (
            "Use a pasted access token",
            "Access token",
            token_field,
            PASTED.to_owned(),
        ),
    ] {
        let adding = Adding::new();
        let mut harness = opened(&adding, 1280.0);
        press(&adding, &mut harness, method);
        paste(&adding, &mut harness, label, &text);
        for event in [egui::Event::Copy, egui::Event::Cut] {
            // The whole secret selected, as the shortcut to select all does, so that a field
            // that copied would have something to copy.
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            harness.run_ok();
            let state = TextEditState::load(&harness.ctx, field).expect("the field has a state");
            let selected = state.cursor.char_range().expect("the field has a cursor");
            assert!(!selected.is_empty(), "nothing is selected in {label}");
            harness.event(event);
            harness.run_ok();
            adding.settle(&mut harness);
        }
        assert_eq!(copies(&harness), Vec::<String>::new(), "{label} was copied");
    }
}

#[test]
fn no_frame_of_home_add_connection_settings_or_about_writes_the_clipboard_by_itself() {
    covers!(UI: "SEC-033");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    // Home, then each step of Add connection that a user reaches without a file or a paste.
    open_add(&mut harness);
    press(&adding, &mut harness, "Use a service account key");
    press(&adding, &mut harness, "Cancel");
    open_add(&mut harness);
    press(&adding, &mut harness, "Use a pasted access token");
    press(&adding, &mut harness, "Cancel");
    click(&mut harness, "Settings");
    adding.settle(&mut harness);
    click(&mut harness, "Menu");
    activate(&mut harness, Role::MenuItem, "About FireCraft");
    adding.settle(&mut harness);
    harness.get_by_label("Show the libraries").click_accesskit();
    harness.run_ok();
    adding.settle(&mut harness);
    assert_eq!(copies(&harness), Vec::<String>::new());
}

#[test]
fn each_refusal_of_a_key_names_the_field_or_the_place_and_never_the_file_text() {
    covers!(UI: "CON-010", "SEC-128");
    let cases = [
        (
            key_file_without("client_email"),
            "its field “client_email” is missing",
        ),
        (
            ["{", "\"type\": \"x\"", "}"].join(""),
            "is not “service_account”",
        ),
        (String::from("{ not json"), "it is not JSON"),
        (key_file_with_number_as_address(), "“client_email”"),
    ];
    for (file, expected) in cases {
        let adding = Adding::new();
        let mut harness = opened(&adding, 1280.0);
        choose_key(&adding, &mut harness, "mine.json", &file);
        let text = everything(&harness);
        assert!(text.contains(expected), "{expected}: {text}");
        assert!(text.contains("The file was not used"), "{text}");
        assert!(
            !text.contains("demo-project.iam"),
            "the file's text is shown"
        );
        assert!(!text.contains("not json"), "the file's text is shown");
        assert!(adding.connections().is_empty());
    }
}

#[test]
fn a_refusal_with_a_place_says_its_line_and_column() {
    covers!(UI: "CON-010");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "mine.json", "{\n  \"type\": ,\n}");
    assert!(says(&harness, "The problem is at line 2, column"));
}

#[test]
fn no_tag_is_chosen_at_first_and_add_waits_for_one_and_local_is_not_offered() {
    covers!(UI: "CON-003", "SEC-050");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    for tag in ["Production", "Staging", "Development"] {
        let node = harness.get_by_role_and_label(Role::RadioButton, tag);
        assert_eq!(
            node.accesskit_node().data().toggled(),
            Some(egui::accesskit::Toggled::False),
            "{tag} is chosen"
        );
    }
    assert!(!has(&harness, Role::RadioButton, "Local"));
    assert!(!enabled(&harness, "Add and test"));
    assert!(says(&harness, "Choose an environment tag first."));
    choose_tag(&mut harness, "Staging");
    assert!(enabled(&harness, "Add and test"));
    activate(
        &mut harness,
        Role::CheckBox,
        "Read-only: refuse every change to this project's data",
    );
    press(&adding, &mut harness, "Add and test");
    let saved = adding.connections();
    assert!(saved[0].read_only);
}

#[test]
fn the_project_typed_in_place_of_the_keys_is_the_one_saved() {
    covers!(UI: "CON-014");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    type_into(&mut harness, "Project ID", OTHER_PROJECT);
    type_into(&mut harness, "Name", "Other one");
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    let saved = adding.connections();
    assert_eq!(saved[0].project_id, OTHER_PROJECT);
    assert_eq!(saved[0].name, "Other one");
}

// ----- a pasted token --------------------------------------------------------------------------

#[test]
fn a_pasted_token_is_added_with_the_notices_the_engine_names() {
    covers!(UI: "CON-026", "CON-027", "CON-029", "SEC-051");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    press(&adding, &mut harness, "Use a pasted access token");
    assert!(!enabled(&harness, "Add and test"));
    assert!(says(&harness, "Paste the token first."));
    paste(&adding, &mut harness, "Access token", PASTED);
    assert!(!says(&harness, PASTED), "the token is in the tree");
    type_into(&mut harness, "Project ID", PROJECT);
    type_into(&mut harness, "Principal label (optional)", "Ops laptop");
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    assert!(says(&harness, "Connection saved: demo-project."));
    assert!(says(&harness, "Ops laptop (pasted token, not checked)"));
    let text = everything(&harness);
    assert!(text.contains("memory"), "{text}");
    assert!(!text.contains(PASTED));
    let [_, token_field] = secret_fields();
    if let Some(state) = TextEditState::load(&harness.ctx, token_field) {
        assert!(!format!("{:?}", state.undoer()).contains(PASTED));
    }
    press(&adding, &mut harness, "Done");
    let saved = adding.connections();
    assert_eq!(saved[0].method, MethodName::PastedToken);
    assert_eq!(saved[0].principal_label.as_deref(), Some("Ops laptop"));
}

// ----- the test and its result -----------------------------------------------------------------

#[test]
fn a_refused_service_shows_the_permission_the_role_the_steps_and_the_command_to_copy() {
    covers!(UI: "CON-002", "CON-103", "SEC-128");
    let adding = Adding::new();
    adding
        .google
        .probe("firestore.googleapis.com", Probe::Denied);
    adding
        .google
        .probe("firebasestorage.googleapis.com", Probe::Disabled);
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    let text = everything(&harness);
    assert!(text.contains("Refused"), "{text}");
    assert!(text.contains(PERMISSION), "{text}");
    assert!(text.contains("The smallest predefined role"), "{text}");
    assert!(text.contains("is not enabled for this project"), "{text}");
    assert!(text.contains(ENABLE_PAGE), "{text}");
    assert!(has(&harness, Role::Button, "Copy the command"));
    let copied = press_and_copy(&adding, &mut harness, "Copy the command");
    assert!(
        copied.iter().any(|text| text.starts_with("gcloud ")),
        "{copied:?}"
    );
    // A refused service does not keep the connection from being saved.
    assert_eq!(adding.connections().len(), 1);
}

/// 2026-12-21 14:03:20 UTC, the device's time when Google refuses the key in the tests of the
/// clock's times.
const DEVICE_NOW: i64 = 1_797_861_800_000;
/// Google's `Date` an hour after [`DEVICE_NOW`]: far enough that the clock is the cause.
const GOOGLE_AN_HOUR_LATER: &str = "Mon, 21 Dec 2026 15:03:20 GMT";

/// An Add connection whose key Google refuses at the token exchange while the device's clock
/// reads [`DEVICE_NOW`], its answer dated `date` or not dated; the system reports UTC and a
/// 24-hour clock, which the settings follow.
fn refused_at_a_known_time(date: Option<&str>) -> Adding {
    let adding = Adding::new();
    adding
        .rig
        .clock
        .set_utc(firecraft_model::UtcTime::from_millis_since_epoch(
            DEVICE_NOW,
        ));
    adding
        .rig
        .time_format
        .set(None, Some(firecraft_ports::ClockHours::TwentyFour));
    adding.google.refuse_tokens(date);
    adding
}

/// Adds the key and tests it at `width`, as the user does.
fn tested(adding: &Adding, width: f32) -> Shell {
    let mut harness = opened(adding, width);
    choose_key(adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    choose_tag(&mut harness, "Development");
    press(adding, &mut harness, "Add and test");
    harness
}

/// How many nodes are named `text` exactly, and how many name some time of the clocks: a label
/// wrapped at a narrow width keeps its whole text as its name.
fn named(harness: &Shell, text: &str) -> (usize, usize) {
    let exact = harness.query_all_by_label(text).count();
    let any = harness
        .query_all_by_label_contains("This computer's clock: ")
        .count();
    (exact, any)
}

/// The four services of the report, each refused at the token exchange; Home, behind the
/// dialog, may say the times of the connection's state too.
const SERVICES: usize = 4;

#[test]
fn a_clock_far_from_googles_shows_both_times_in_the_tests_report() {
    covers!(UI: "CON-015", "ARC-072");
    for width in [360.0, 1280.0] {
        let adding = refused_at_a_known_time(Some(GOOGLE_AN_HOUR_LATER));
        let harness = tested(&adding, width);
        // Every result that carries the times says them in the overview's words, and nothing
        // else names a time of the clocks.
        let (exact, any) = named(
            &harness,
            "This computer's clock: 2026-12-21 14:03 UTC. Google's clock: 2026-12-21 15:03 UTC.",
        );
        assert!(exact >= SERVICES, "{width}: {}", everything(&harness));
        assert_eq!(any, exact, "{width}");
    }
}

#[test]
fn a_refusal_without_googles_date_shows_the_devices_time_alone_in_the_tests_report() {
    covers!(UI: "CON-015", "ARC-072");
    // As on the web, where a page cannot read the answer's date.
    for width in [360.0, 1280.0] {
        let adding = refused_at_a_known_time(None);
        let harness = tested(&adding, width);
        let (exact, any) = named(
            &harness,
            "This computer's clock: 2026-12-21 14:03 UTC. Google's time could not be read from \
             its answer.",
        );
        assert!(exact >= SERVICES, "{width}: {}", everything(&harness));
        assert_eq!(any, exact, "{width}");
    }
}

#[test]
fn a_refusal_the_clock_did_not_cause_shows_no_times_in_the_tests_report() {
    covers!(UI: "CON-015");
    for width in [360.0, 1280.0] {
        let adding = Adding::new();
        adding
            .google
            .probe("firestore.googleapis.com", Probe::Denied);
        let harness = tested(&adding, width);
        assert!(says(&harness, "Refused"), "{width}");
        assert_eq!(named(&harness, "").1, 0, "{width}");
        assert!(!says(&harness, "Google's clock"), "{width}");
    }
}

#[test]
fn a_project_google_does_not_know_saves_nothing_and_another_project_can_be_tried() {
    covers!(UI: "CON-102");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    press(&adding, &mut harness, "Use a pasted access token");
    paste(&adding, &mut harness, "Access token", PASTED);
    type_into(&mut harness, "Project ID", "nobody-knows");
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    assert!(says(
        &harness,
        "Google does not know the project nobody-knows"
    ));
    assert!(says(&harness, "nothing was saved"));
    assert!(adding.connections().is_empty());
    assert!(!has(&harness, Role::Button, "Done"));

    let field = harness.get_by_role_and_label(Role::TextInput, "Project ID");
    field.focus();
    harness.run_ok();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run_ok();
    harness.event(egui::Event::Text(PROJECT.to_owned()));
    harness.run_ok();
    press(&adding, &mut harness, "Try again");
    assert!(says(&harness, "Connection saved: demo-project."));
    assert_eq!(adding.connections()[0].project_id, PROJECT);
}

#[test]
fn cancelling_while_the_test_runs_saves_nothing() {
    covers!(UI: "CON-002");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    choose_tag(&mut harness, "Development");
    adding.google.gate.hold();
    press(&adding, &mut harness, "Add and test");
    assert!(says(&harness, "Testing the connection to each service"));
    assert!(has(&harness, Role::Button, "Cancel the test"));
    press(&adding, &mut harness, "Cancel the test");
    adding.google.gate.release();
    adding.settle(&mut harness);
    assert!(says(&harness, "The test was cancelled. Nothing was saved."));
    assert!(adding.connections().is_empty());
    // The key is still kept: the test can be run again.
    press(&adding, &mut harness, "Add and test");
    assert!(says(&harness, "Connection saved"));
}

// ----- another project, another credential -----------------------------------------------------

#[test]
fn another_project_with_the_credential_of_a_connection() {
    covers!(UI: "CON-014");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let first = add_with_key(&adding, &mut harness, ACCOUNT, 3);
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Project(first.clone()));
    harness.run_ok();
    assert!(says(&harness, "Another project with the credential of"));
    assert!(!enabled(&harness, "Add and test"));
    type_into(&mut harness, "Project ID", OTHER_PROJECT);
    choose_tag(&mut harness, "Staging");
    press(&adding, &mut harness, "Add and test");
    assert!(says(&harness, "Connection saved: demo-other."));
    press(&adding, &mut harness, "Done");
    let saved = adding.connections();
    assert_eq!(saved.len(), 2);
    assert!(saved.iter().all(|view| view.credential == first.credential));
}

#[test]
fn a_new_key_for_the_same_service_account_replaces_the_credential_without_asking() {
    covers!(UI: "CON-101");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let first = add_with_key(&adding, &mut harness, ACCOUNT, 3);
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Credential(first.clone()));
    harness.run_ok();
    adding.picker.choose_files(vec![FakeFileSource::new(
        "rotated.json",
        key_file(ACCOUNT, 9).into_bytes(),
    )]);
    press(&adding, &mut harness, "Choose a key file");
    assert!(!has(
        &harness,
        Role::Dialog,
        "Replace the credential of demo-project?"
    ));
    assert!(says(&harness, "uses the new credential"));
    press(&adding, &mut harness, "Done");
    assert_eq!(adding.connections().len(), 1);
}

#[test]
fn a_key_of_another_service_account_asks_first_with_cancel_focused() {
    covers!(UI: "CON-101");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let first = add_with_key(&adding, &mut harness, ACCOUNT, 3);
    let replace = |harness: &mut Shell| {
        harness
            .state_mut()
            .0
            .add_connection(AddStart::Credential(first.clone()));
        harness.run_ok();
        adding.picker.choose_files(vec![FakeFileSource::new(
            "other.json",
            key_file(OTHER_ACCOUNT, 7).into_bytes(),
        )]);
        press(&adding, harness, "Choose a key file");
    };

    replace(&mut harness);
    let title = "Replace the credential of demo-project?";
    assert!(has(&harness, Role::Dialog, title));
    assert!(says(&harness, ACCOUNT), "the principal now is named");
    let cancel = harness
        .query_all_by_role_and_label(Role::Button, "Cancel")
        .find(|node| node.is_focused());
    assert!(cancel.is_some(), "Cancel has the first focus");
    // Cancelled: nothing changes.
    harness.key_press(egui::Key::Enter);
    harness.run_ok();
    adding.settle(&mut harness);
    assert!(!has(&harness, Role::Dialog, title));
    assert!(says(&harness, "The credential was not replaced."));
    assert_eq!(
        adding.connections()[0].principal.as_ref().unwrap().shown,
        ACCOUNT
    );
    activate(&mut harness, Role::Button, "Cancel");
    adding.settle(&mut harness);

    // Confirmed: the engine gets the confirmation it named. What becomes of the old key is said
    // before and after (SEC-076).
    click(&mut harness, "Home");
    harness.run_ok();
    let _ = add_with_key(&adding, &mut harness, ACCOUNT, 3);
    replace(&mut harness);
    let stays = "The old key stays saved on this device, because 1 other connection uses it.";
    assert!(says(&harness, stays));
    press(&adding, &mut harness, "Replace the credential");
    assert!(says(&harness, "uses the new credential") && says(&harness, stays));
    assert_eq!(
        adding.connections()[0].principal.as_ref().unwrap().shown,
        OTHER_ACCOUNT
    );
}

/// The key that replaces one was pasted: it is still in the clipboard, and emptying it is offered.
#[test]
fn a_pasted_key_that_replaces_one_is_said_to_be_in_the_clipboard() {
    covers!(UI: "CON-010");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let first = add_with_key(&adding, &mut harness, ACCOUNT, 5);
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Credential(first));
    harness.run_ok();
    let next = key_file(ACCOUNT, 9);
    paste(&adding, &mut harness, "Key file text", &next);
    press(&adding, &mut harness, "Use the pasted key");
    assert!(says(&harness, "uses the new credential"));
    assert!(says(&harness, "still in the clipboard"));
    assert!(enabled(&harness, "Clear the clipboard"));
}

#[test]
fn the_next_token_of_a_pasted_token_connection_whose_principal_is_not_known_asks_nothing() {
    covers!(UI: "CON-101", "CON-028");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let first = add_with_token(&adding, &mut harness);
    assert!(first.principal.is_none());
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Credential(first));
    harness.run_ok();
    assert!(says(&harness, "needs the next access token"));
    assert!(!enabled(&harness, "Use this token"));
    paste(
        &adding,
        &mut harness,
        "Access token",
        "synthetic-next-token",
    );
    press(&adding, &mut harness, "Use this token");
    assert!(says(&harness, "uses the new credential"));
    assert!(!says(&harness, "Replace the credential"));
    assert!(says(&harness, "Unknown (pasted token)"));
}

// ----- states ----------------------------------------------------------------------------------

#[test]
fn while_the_store_is_not_ready_nothing_that_would_be_refused_is_offered() {
    covers!(UI: "CON-001", "LOC-016");
    let adding = Adding::new();
    adding.saved.gate.hold();
    let mut harness = adding.mount(1280.0, HEIGHT);
    harness.state_mut().0.add_connection(AddStart::Methods);
    harness.run_ok();
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert!(!enabled(&harness, "Use a service account key"));
    assert!(!enabled(&harness, "Use a pasted access token"));
    adding.saved.gate.release();
    adding.settle(&mut harness);
    assert!(enabled(&harness, "Use a service account key"));
}

#[test]
fn on_the_web_save_on_this_device_is_shown_disabled_with_its_reason() {
    covers!(UI: "SEC-076");
    let adding = Adding::on(PlatformKind::Web);
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    let node = visible(&harness, Role::CheckBox, "Save on this device");
    assert!(node.accesskit_node().is_disabled());
    assert!(says(&harness, "needs a passphrase"));
}

#[test]
fn escape_closes_empties_every_secret_field_and_gives_the_focus_back() {
    covers!(UI: "UX-120", "CON-012");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    harness
        .get_by_role_and_label(Role::Button, "Add project")
        .focus();
    harness.run_ok();
    harness.key_press(egui::Key::Enter);
    harness.run_ok();
    assert!(has(&harness, Role::Dialog, "Add connection"));
    press(&adding, &mut harness, "Use a service account key");
    paste(
        &adding,
        &mut harness,
        "Key file text",
        &key_file(ACCOUNT, 3),
    );
    harness.key_press(egui::Key::Escape);
    harness.run_ok();
    assert!(!has(&harness, Role::Dialog, "Add connection"));
    let [key_field, token_field] = secret_fields();
    assert!(TextEditState::load(&harness.ctx, key_field).is_none());
    assert!(TextEditState::load(&harness.ctx, token_field).is_none());
    assert!(
        harness
            .get_by_role_and_label(Role::Button, "Add project")
            .is_focused()
    );
    assert!(harness.state().0.active_connection().is_none());
}

#[test]
fn cancel_closes_and_saves_nothing() {
    covers!(UI: "CON-001");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Cancel");
    assert!(!has(&harness, Role::Dialog, "Add connection"));
    assert!(adding.connections().is_empty());
}

// ----- dropped files ---------------------------------------------------------------------------

#[test]
fn a_dropped_oauth_client_file_is_recognised_and_another_file_is_refused_unquoted() {
    covers!(UI: "CON-129", "UX-362", "CON-010");
    for platform in [PlatformKind::Desktop, PlatformKind::Web] {
        let adding = Adding::on(platform);
        let mut harness = adding.mount(1280.0, HEIGHT);
        adding.picker.place_dropped(
            "/dropped/client.json",
            FakeFileSource::new("client.json", oauth_client_file().into_bytes()),
        );
        harness
            .state_mut()
            .0
            .add_connection(AddStart::Dropped(dropped("/dropped/client.json")));
        harness.run_ok();
        adding.settle(&mut harness);
        let text = everything(&harness);
        if platform == PlatformKind::Desktop {
            assert!(
                text.contains("client.json is an OAuth client file"),
                "{text}"
            );
            assert!(text.contains("not in this build"), "{text}");
        }
        assert!(!text.contains("googleusercontent"), "the file is quoted");
    }

    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    press(&adding, &mut harness, "Use a service account key");
    adding.picker.place_dropped(
        "/dropped/notes.txt",
        FakeFileSource::new("notes.txt", b"shopping: milk, eggs".to_vec()),
    );
    harness
        .input_mut()
        .dropped_files
        .push(dropped("/dropped/notes.txt"));
    harness.run_ok();
    adding.settle(&mut harness);
    let text = everything(&harness);
    assert!(text.contains("it is not JSON"), "{text}");
    assert!(!text.contains("shopping"), "the file is quoted");
    assert!(adding.connections().is_empty());
}

/// The name of a dropped or chosen file is the system's: a message about it shows it cleaned and
/// cut (SEC-128).
#[test]
fn a_key_files_name_is_shown_cleaned_and_cut() {
    covers!(UI: "SEC-128");
    let name = format!("client\u{202E}nosj.json{}", "x".repeat(300));
    let mut shown: String = format!("client\u{25A1}nosj.json{}", "x".repeat(300))
        .chars()
        .take(80)
        .collect();
    shown.push('\u{2026}');
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    adding.picker.place_dropped(
        "/dropped/client.json",
        FakeFileSource::new(&name, oauth_client_file().into_bytes()),
    );
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Dropped(dropped("/dropped/client.json")));
    harness.run_ok();
    adding.settle(&mut harness);
    let text = everything(&harness);
    assert!(
        text.contains(&format!("{shown} is an OAuth client file")),
        "{text}"
    );
    assert!(!text.contains('\u{202E}'), "{text}");
    assert!(!text.contains(&"x".repeat(100)), "{text}");
}

// ----- the console page ------------------------------------------------------------------------

#[test]
fn the_service_accounts_page_is_opened_through_the_opener_at_its_fixed_address_only() {
    covers!(UI: "CON-100", "SEC-032");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    press(&adding, &mut harness, "Use a service account key");
    let address = "https://console.cloud.google.com/iam-admin/serviceaccounts";
    assert!(says(&harness, address), "the address is shown in full");
    press(&adding, &mut harness, "Open in your browser");
    let opened: Vec<String> = adding
        .opener
        .opened()
        .iter()
        .map(|url| url.as_str().to_owned())
        .collect();
    assert_eq!(opened, vec![address.to_owned()]);

    // The rest of the flow opens nothing on its own.
    adding
        .google
        .probe("firebasestorage.googleapis.com", Probe::Disabled);
    adding.picker.choose_files(vec![FakeFileSource::new(
        "key.json",
        key_file(ACCOUNT, 3).into_bytes(),
    )]);
    press(&adding, &mut harness, "Choose a key file");
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    assert_eq!(adding.opener.opened().len(), 1);
}

// ----- snapshots -------------------------------------------------------------------------------

type Step = fn(&Adding, &mut Shell);

fn steps() -> Vec<(&'static str, Step)> {
    vec![
        ("methods", |_, _| {}),
        ("key", |adding, harness| {
            press(adding, harness, "Use a service account key");
        }),
        ("key-accepted", |adding, harness| {
            press(adding, harness, "Use a service account key");
            paste(adding, harness, "Key file text", &key_file(ACCOUNT, 3));
            press(adding, harness, "Use the pasted key");
        }),
        ("key-refused", |adding, harness| {
            choose_key(
                adding,
                harness,
                "mine.json",
                &key_file_without("client_email"),
            );
        }),
        ("token", |adding, harness| {
            press(adding, harness, "Use a pasted access token");
        }),
        ("running", |adding, harness| {
            choose_key(adding, harness, "key.json", &key_file(ACCOUNT, 3));
            choose_tag(harness, "Development");
            adding.google.gate.hold();
            press(adding, harness, "Add and test");
        }),
        ("result", |adding, harness| {
            adding
                .google
                .probe("firestore.googleapis.com", Probe::Denied);
            adding
                .google
                .probe("firebasestorage.googleapis.com", Probe::Disabled);
            choose_key(adding, harness, "key.json", &key_file(ACCOUNT, 3));
            choose_tag(harness, "Development");
            press(adding, harness, "Add and test");
        }),
        ("clock", |adding, harness| {
            // CON-015: a key Google refused while this computer's clock was an hour behind.
            adding
                .rig
                .clock
                .set_utc(firecraft_model::UtcTime::from_millis_since_epoch(
                    DEVICE_NOW,
                ));
            adding
                .rig
                .time_format
                .set(None, Some(firecraft_ports::ClockHours::TwentyFour));
            adding.google.refuse_tokens(Some(GOOGLE_AN_HOUR_LATER));
            choose_key(adding, harness, "key.json", &key_file(ACCOUNT, 3));
            choose_tag(harness, "Development");
            press(adding, harness, "Add and test");
        }),
        ("project-unknown", |adding, harness| {
            press(adding, harness, "Use a pasted access token");
            paste(adding, harness, "Access token", PASTED);
            type_into(harness, "Project ID", "nobody-knows");
            choose_tag(harness, "Development");
            press(adding, harness, "Add and test");
        }),
        ("replace", |adding, harness| {
            press(adding, harness, "Cancel");
            let first = add_with_key(adding, harness, ACCOUNT, 3);
            harness
                .state_mut()
                .0
                .add_connection(AddStart::Credential(first));
            harness.run_ok();
            adding.picker.choose_files(vec![FakeFileSource::new(
                "other.json",
                key_file(OTHER_ACCOUNT, 7).into_bytes(),
            )]);
            press(adding, harness, "Choose a key file");
        }),
    ]
}

#[test]
fn each_step_in_both_themes_at_the_narrowest_and_a_wide_width() {
    covers!(
        UI: "CON-001", "CON-002", "CON-010", "CON-015", "CON-026", "CON-101", "CON-102", "UX-120"
    );
    let mut failures = Vec::new();
    for (subject, step) in steps() {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in [360.0, 1280.0] {
                let mut adding = Adding::new();
                adding.rig.preferences.theme = theme;
                let mut harness = adding.mount(width, 900.0);
                let mut preferences = harness.state().0.preferences();
                preferences.theme = theme;
                harness.state_mut().0.set_preferences(preferences);
                adding.settle(&mut harness);
                open_add(&mut harness);
                step(&adding, &mut harness);
                harness.remove_cursor();
                harness.run_ok();
                let problems = firecraft_testkit::ui::tree::problems(&harness);
                assert!(problems.is_empty(), "{subject} {width}: {problems:#?}");
                let name =
                    snapshot_name(&format!("add-{subject}"), &Mount::new(width).theme(theme));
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
fn the_chooser_says_that_rules_do_not_apply_and_that_the_firebase_cli_sign_in_is_not_used() {
    covers!(UI: "CON-107", "CON-124");
    let adding = Adding::new();
    let harness = opened(&adding, 1280.0);
    assert!(says(
        &harness,
        "your Security Rules do not apply to what it reads or writes"
    ));
    assert!(says(
        &harness,
        "FireCraft does not use the Firebase CLI's sign-in, because that CLI gives no short-lived \
         token: use the Google Cloud CLI sign-in or a service account key instead."
    ));
}

/// How often the tree says that Security Rules do not apply (CON-107).
fn rules_said(harness: &Shell) -> usize {
    everything(harness)
        .matches("your Security Rules do not apply to what it reads or writes")
        .count()
}

#[test]
fn every_way_in_that_skips_the_chooser_says_that_rules_do_not_apply_once() {
    covers!(UI: "CON-107");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    // A key dropped on the window.
    adding.picker.place_dropped(
        "/dropped/key.json",
        FakeFileSource::new("key.json", key_file(ACCOUNT, 4).into_bytes()),
    );
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Dropped(dropped("/dropped/key.json")));
    harness.run_ok();
    adding.settle(&mut harness);
    assert!(says(&harness, "The key was accepted."));
    assert_eq!(rules_said(&harness), 1, "a dropped key");
    choose_tag(&mut harness, "Staging");
    press(&adding, &mut harness, "Add and test");
    press(&adding, &mut harness, "Done");
    let first = adding.connections().pop().unwrap();

    // Another project with the credential of a connection, from Home's menu.
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Project(first.clone()));
    harness.run_ok();
    assert_eq!(rules_said(&harness), 1, "another project");
    press(&adding, &mut harness, "Cancel");

    // A new credential for a connection, from Home's menu or the overview.
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Credential(first));
    harness.run_ok();
    assert_eq!(rules_said(&harness), 1, "a new credential");
    press(&adding, &mut harness, "Cancel");

    // Through the chooser it is said there, and not again on the method's step.
    harness.state_mut().0.add_connection(AddStart::Methods);
    harness.run_ok();
    assert_eq!(rules_said(&harness), 1, "the chooser");
    press(&adding, &mut harness, "Use a service account key");
    assert_eq!(rules_said(&harness), 0, "said again after the chooser");
}

#[test]
fn on_the_web_the_google_cloud_cli_sign_in_is_said_to_be_in_the_desktop_app() {
    covers!(UI: "CON-124");
    let adding = Adding::on(PlatformKind::Web);
    let harness = opened(&adding, 1280.0);
    assert!(says(
        &harness,
        "use the Google Cloud CLI sign-in in the desktop app, or a service account key, instead."
    ));
    assert!(!says(
        &harness,
        "use the Google Cloud CLI sign-in or a service account key instead."
    ));
}

#[test]
fn a_key_read_names_its_project_and_service_account_before_the_tag_is_chosen() {
    covers!(UI: "CON-010");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    let shown = everything(&harness);
    assert!(shown.contains("Project in the key"), "{shown}");
    assert!(shown.contains(PROJECT), "{shown}");
    assert!(shown.contains("Service account"), "{shown}");
    assert!(shown.contains(ACCOUNT), "{shown}");
    assert!(adding.connections().is_empty(), "nothing saved yet");
}

#[test]
fn replacing_with_a_key_of_another_service_account_names_both_accounts() {
    covers!(UI: "CON-101");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let first = add_with_key(&adding, &mut harness, ACCOUNT, 3);
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Credential(first));
    harness.run_ok();
    adding.picker.choose_files(vec![FakeFileSource::new(
        "other.json",
        key_file(OTHER_ACCOUNT, 7).into_bytes(),
    )]);
    press(&adding, &mut harness, "Choose a key file");
    assert!(has(
        &harness,
        Role::Dialog,
        "Replace the credential of demo-project?"
    ));
    let shown = everything(&harness);
    assert!(shown.contains("New key"), "{shown}");
    assert!(shown.contains(ACCOUNT), "{shown}");
    assert!(
        shown.contains(OTHER_ACCOUNT),
        "the new key's account: {shown}"
    );
    assert_eq!(
        adding.connections()[0].principal.as_ref().unwrap().shown,
        ACCOUNT,
        "nothing replaced before the confirmation"
    );
}

/// The account that a file names proves nothing: a key of that very account is asked about, and the
/// question tells what the file claims.
#[test]
fn a_key_for_an_imported_connection_is_asked_about_with_what_the_file_claims() {
    covers!(UI: "CON-101");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let id = "5a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
    let file = format!(
        "{{\"firecraft\": \"settings\", \"formatVersion\": 1, \"connections\": [{{\"id\": \"{id}\", \
         \"name\": \"Imported\", \"projectId\": \"{PROJECT}\", \"method\": \"serviceAccountKey\", \
         \"environment\": \"development\", \"principal\": \"{ACCOUNT}\", \"quotaProject\": \
         {{\"kind\": \"connectionProject\"}}, \"defaultDatabase\": \"(default)\", \
         \"requestConcurrency\": 8}}]}}"
    );
    let mut importing = adding
        .engine
        .by(Caller::Interface)
        .call::<Import>(ImportParams {
            contents: file,
            sections: vec![FileSection::Connections],
            apply: true,
            confirmed: Vec::new(),
            connections: vec![ConnectionChoice {
                id: id.to_owned(),
                choice: Choice::Add,
                name: None,
            }],
            queries: Default::default(),
        });
    adding.settle(&mut harness);
    finished(&mut importing).unwrap().unwrap();
    let imported = adding.connections().remove(0);
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Credential(imported));
    harness.run_ok();
    adding.picker.choose_files(vec![FakeFileSource::new(
        "key.json",
        key_file(ACCOUNT, 7).into_bytes(),
    )]);
    press(&adding, &mut harness, "Choose a key file");
    assert!(has(
        &harness,
        Role::Dialog,
        "Replace the credential of Imported?"
    ));
    let shown = everything(&harness);
    let claim =
        format!("It names {ACCOUNT}, which for an imported connection is only what its file");
    assert!(shown.contains(&claim), "{shown}");
    assert!(shown.contains("Not known"), "{shown}");
    assert!(adding.connections()[0].credential.is_none());
}

#[test]
fn a_new_key_of_the_same_service_account_is_read_first_and_replaces_without_asking() {
    covers!(UI: "CON-101");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let first = add_with_key(&adding, &mut harness, ACCOUNT, 3);
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Credential(first));
    harness.run_ok();
    adding.picker.choose_files(vec![FakeFileSource::new(
        "rotated.json",
        key_file(ACCOUNT, 5).into_bytes(),
    )]);
    press(&adding, &mut harness, "Choose a key file");
    // The engine read the new key and said replacing asks nothing: no confirmation is shown.
    assert!(!has(
        &harness,
        Role::Dialog,
        "Replace the credential of demo-project?"
    ));
    assert_eq!(
        adding.connections()[0].principal.as_ref().unwrap().shown,
        ACCOUNT
    );
    assert!(
        has(&harness, Role::Button, "Done"),
        "{}",
        everything(&harness)
    );
}

#[test]
fn once_a_key_is_kept_the_file_is_said_to_be_no_longer_needed() {
    covers!(UI: "SEC-006");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    assert!(!says(&harness, "FireCraft no longer needs the file"));
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    let shown = everything(&harness);
    assert!(
        shown.contains("FireCraft no longer needs the file key.json"),
        "{shown}"
    );
    assert!(
        shown.contains("The file was not changed or deleted"),
        "{shown}"
    );

    // A pasted token came from no file: nothing is said of one.
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    open_add(&mut harness);
    press(&adding, &mut harness, "Use a pasted access token");
    paste(&adding, &mut harness, "Access token", PASTED);
    type_into(&mut harness, "Project ID", PROJECT);
    choose_tag(&mut harness, "Staging");
    press(&adding, &mut harness, "Add and test");
    assert!(says(&harness, "Connection saved"));
    assert!(!says(&harness, "no longer needs the file"));
}

#[test]
fn the_overview_of_a_key_says_how_to_revoke_it_and_opens_nothing_by_itself() {
    covers!(UI: "SEC-009");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let _ = add_with_key(&adding, &mut harness, ACCOUNT, 3);
    let shown = everything(&harness);
    assert!(
        shown.contains("Service account key, kept by FireCraft"),
        "{shown}"
    );
    assert!(
        shown.contains("To revoke the key, delete it from its service account"),
        "{shown}"
    );
    assert!(
        shown.contains("console.cloud.google.com/iam-admin/serviceaccounts"),
        "{shown}"
    );
    assert!(shown.contains("Last used"), "{shown}");
    assert!(adding.opener.opened().is_empty(), "a page opened by itself");
}

// ----- how long a key or token is held (CON-012) ----------------------------------------------

/// Whether Add connection holds the text of a key or token beyond its fields.
fn holds(harness: &Shell) -> bool {
    harness.state().0.holds_credential_text()
}

#[test]
fn a_key_file_is_held_from_its_check_to_the_add_and_erased_once_saved() {
    covers!(UI: "CON-012");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    assert!(says(&harness, "The key was accepted."));
    assert!(holds(&harness), "the add needs the key");
    // The user goes on at once: the add has the key it needs.
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    assert!(says(&harness, "Connection saved"));
    assert!(!holds(&harness), "the key is held after the add saved it");
    assert_eq!(adding.connections().len(), 1);
}

#[test]
fn a_pasted_key_is_erased_once_saved() {
    covers!(UI: "CON-012");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    press(&adding, &mut harness, "Use a service account key");
    paste(
        &adding,
        &mut harness,
        "Key file text",
        &key_file(ACCOUNT, 4),
    );
    press(&adding, &mut harness, "Use the pasted key");
    assert!(holds(&harness));
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    assert!(says(&harness, "Connection saved"));
    assert!(!holds(&harness));
}

#[test]
fn another_key_chosen_or_a_key_refused_leaves_nothing_held() {
    covers!(UI: "CON-012");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    assert!(holds(&harness));
    press(&adding, &mut harness, "Use another key");
    assert!(!holds(&harness), "Use another key keeps the key");
    // A file that is not a key is refused, and nothing is held.
    adding
        .picker
        .choose_files(vec![FakeFileSource::new("notes.json", b"{}".to_vec())]);
    press(&adding, &mut harness, "Choose a key file");
    assert!(!holds(&harness), "a refused key is held");
    // The next key read is checked and added at once.
    adding.picker.choose_files(vec![FakeFileSource::new(
        "key.json",
        key_file(ACCOUNT, 5).into_bytes(),
    )]);
    press(&adding, &mut harness, "Choose a key file");
    assert!(holds(&harness));
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    assert!(says(&harness, "Connection saved"));
    assert!(!holds(&harness));
}

#[test]
fn closing_add_connection_leaves_nothing_held() {
    covers!(UI: "CON-012");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    choose_key(&adding, &mut harness, "key.json", &key_file(ACCOUNT, 3));
    assert!(holds(&harness));
    press(&adding, &mut harness, "Cancel");
    assert!(!has(&harness, Role::Dialog, "Add connection"));
    assert!(!holds(&harness));
}

#[test]
fn a_token_is_erased_once_saved_and_held_only_to_try_another_project() {
    covers!(UI: "CON-012", "CON-102");
    let adding = Adding::new();
    let mut harness = opened(&adding, 1280.0);
    press(&adding, &mut harness, "Use a pasted access token");
    paste(&adding, &mut harness, "Access token", PASTED);
    type_into(&mut harness, "Project ID", "nobody-knows");
    choose_tag(&mut harness, "Development");
    press(&adding, &mut harness, "Add and test");
    assert!(says(
        &harness,
        "Google does not know the project nobody-knows"
    ));
    // Nothing was saved: Try again needs the token.
    assert!(holds(&harness));
    let field = harness.get_by_role_and_label(Role::TextInput, "Project ID");
    field.focus();
    harness.run_ok();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run_ok();
    harness.event(egui::Event::Text(PROJECT.to_owned()));
    harness.run_ok();
    press(&adding, &mut harness, "Try again");
    assert!(says(&harness, "Connection saved: demo-project."));
    assert!(!holds(&harness), "the token is held after it was saved");
}

#[test]
fn a_new_credential_is_erased_once_the_connection_has_it() {
    covers!(UI: "CON-012", "CON-101");
    let adding = Adding::new();
    let mut harness = adding.mount(1280.0, HEIGHT);
    let first = add_with_key(&adding, &mut harness, ACCOUNT, 3);
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Credential(first));
    harness.run_ok();
    adding.picker.choose_files(vec![FakeFileSource::new(
        "rotated.json",
        key_file(ACCOUNT, 9).into_bytes(),
    )]);
    press(&adding, &mut harness, "Choose a key file");
    assert!(says(&harness, "uses the new credential"));
    assert!(!holds(&harness));
}

#[test]
fn an_oauth_client_file_given_for_a_new_key_says_it_is_not_a_key_where_google_sign_in_exists() {
    covers!(UI: "CON-129", "CON-101");
    let mut adding = Adding::new();
    // A desktop build that signs in with Google: its listener and opener are there (CON-080).
    for port in [
        firecraft_ports::PortKind::LocalListener,
        firecraft_ports::PortKind::Opener,
    ] {
        adding.rig.capabilities =
            adding
                .rig
                .capabilities
                .clone()
                .with(port, None, firecraft_ports::Support::Supported);
    }
    let mut harness = adding.mount(1280.0, HEIGHT);
    let first = add_with_key(&adding, &mut harness, ACCOUNT, 3);
    harness
        .state_mut()
        .0
        .add_connection(AddStart::Credential(first));
    harness.run_ok();
    adding.picker.choose_files(vec![FakeFileSource::new(
        "client.json",
        oauth_client_file().into_bytes(),
    )]);
    press(&adding, &mut harness, "Choose a key file");
    let text = everything(&harness);
    assert!(
        text.contains("client.json is an OAuth client file, not a service account key"),
        "{text}"
    );
    assert!(
        text.contains("A client is supplied when you add a connection with Sign in with a Google"),
        "{text}"
    );
    assert!(!text.contains("not in this build"), "{text}");
    assert!(!text.contains("googleusercontent"), "the file is quoted");
}
