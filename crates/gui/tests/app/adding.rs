//! Adding a connection with every method, giving one its next credential, and what each step says
//! when something goes wrong.

use std::sync::{Arc, Mutex};

use firecraft_engine::SecretText;
use firecraft_engine::commands::connections::{SetCredential, SetCredentialParams};
use firecraft_engine::connections::view::{MethodName, Tag};
use firecraft_gui::app::AppView;
use firecraft_gui::clipboard;
use firecraft_gui::theme::Pointer;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::FakeFileSource;
use firecraft_ports::system::process::SignInFiles;
use firecraft_ports::{BoxFuture, PlatformKind};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use serde_json::json;

use crate::elsewhere::{changed, turned};
use crate::first::{SAFER, is_above};
use crate::pictures::{everywhere, is_brief, picture};
use crate::rig::browser::Browsing;
use crate::rig::key::{key_file, key_file_in};
use crate::rig::network::Answer;
use crate::rig::{
    ACCOUNT, ADDRESS, CLIENT_ID, CLIENT_SECRET, GCLOUD, OTHER_PROJECT, PROJECT, Rig, Saved,
};
use crate::rig::{client_file, window};
use crate::shell::{WIDTHS, is_sound, is_walked, windows};

pub const TOKEN: &str = "synthetic-pasted-token";
pub const OTHER_ACCOUNT: &str = "fc-other@demo-project.iam.gserviceaccount.com";
pub const ADD: &str = "Add and test";
/// What is said once of every way to a real project (CON-107).
const RULES: &str = "FireCraft acts with the IAM permissions of the connection's credential in \
                     Google Cloud, so your Security Rules do not apply to what it reads or writes.";

/// A window tall enough to show every step whole, so that a click finds what it wants.
pub fn tall() -> Setup {
    window(1_280.0, 3_000.0)
}

/// Whether anything on the screen says `text`.
fn says(stage: &mut Stage<AppView>, text: &str) -> bool {
    stage.tree().nodes.iter().any(|node| {
        [&node.name, &node.value, &node.description]
            .iter()
            .any(|said| said.contains(text))
    })
}

#[track_caller]
fn assert_says(stage: &mut Stage<AppView>, text: &str) {
    if !says(stage, text) {
        let all: Vec<String> = stage
            .tree()
            .nodes
            .iter()
            .map(|node| node.name.clone())
            .filter(|name| !name.is_empty())
            .collect();
        panic!("nothing says {text:?} in {all:#?}");
    }
}

/// Everything the accessibility tree holds, as text.
fn everything(stage: &mut Stage<AppView>) -> String {
    format!("{:?}", stage.tree().nodes)
}

fn has(stage: &mut Stage<AppView>, button: &str) -> bool {
    stage.tree().find("Button", button).is_some()
}

fn enabled(stage: &mut Stage<AppView>, button: &str) -> bool {
    !stage.node("Button", button).disabled
}

pub fn press(rig: &Rig, stage: &mut Stage<AppView>, button: &str) {
    rig.click(stage, "Button", button);
}

/// Pastes `text` into the field `label`, of whatever kind it is.
pub fn paste(rig: &Rig, stage: &mut Stage<AppView>, label: &str, text: &str) {
    let tree = stage.tree();
    let field = tree
        .nodes
        .iter()
        .find(|node| node.name == label && node.role.ends_with("Input"))
        .unwrap_or_else(|| panic!("no field {label}"));
    stage.click(field);
    stage.press("secondary-a");
    stage.set_clipboard(text);
    stage.press("secondary-v");
    rig.settle(stage);
}

pub fn choose(rig: &Rig, stage: &mut Stage<AppView>, radio: &str) {
    rig.click(stage, "RadioButton", radio);
}

pub fn open(rig: &Rig, setup: Setup, method: &str) -> Stage<AppView> {
    let mut stage = rig.mount(setup);
    press(rig, &mut stage, "Add project");
    if !method.is_empty() {
        press(rig, &mut stage, method);
    }
    stage
}

pub fn pick(rig: &Rig, stage: &mut Stage<AppView>, button: &str, name: &str, text: &str) {
    rig.picker
        .choose_files(vec![FakeFileSource::new(name, text.as_bytes().to_vec())]);
    press(rig, stage, button);
}

pub fn with_key(rig: &Rig, setup: Setup) -> Stage<AppView> {
    let mut stage = open(rig, setup, "Use a service account key");
    let key = key_file(ACCOUNT, 1);
    pick(rig, &mut stage, "Choose a key file", "my-key.json", &key);
    stage
}

pub fn with_token(rig: &Rig, setup: Setup) -> Stage<AppView> {
    let mut stage = open(rig, setup, "Use a pasted access token");
    paste(rig, &mut stage, "Access token", TOKEN);
    stage
}

/// The dialog is gone and the overview of `name` is shown.
#[track_caller]
fn assert_opened(stage: &mut Stage<AppView>, name: &str) {
    let tree = stage.tree();
    assert!(tree.all("Dialog").next().is_none(), "the dialog is open");
    assert!(tree.find("Heading", name).is_some(), "{name} is not open");
}

#[track_caller]
fn assert_closed(stage: &mut Stage<AppView>) {
    assert!(stage.tree().all("Dialog").next().is_none());
}

#[test]
fn the_choice_says_what_each_method_needs_and_what_a_browser_cannot_do() {
    covers!(UI: "CON-001", "CON-107", "CON-124");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "");
    for method in [
        "Use a service account key",
        "Sign in with a Google account",
        "Use the Google Cloud CLI sign-in",
        "Use a pasted access token",
        "Connect to the emulators",
    ] {
        assert!(has(&mut stage, method), "{method}");
    }
    assert_says(&mut stage, "your Security Rules do not apply");

    let web = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    let mut stage = open(&web, tall(), "");
    assert!(has(&mut stage, "Use a service account key"));
    assert!(!has(&mut stage, "Sign in with a Google account"));
    assert!(!has(&mut stage, "Use the Google Cloud CLI sign-in"));
    assert_says(&mut stage, "arrives in the web version in a later release");
    assert_says(&mut stage, "Not available here:");
}

#[test]
fn the_web_says_where_production_is_safer_before_the_ways_to_add_a_credential() {
    covers!(UI: "SEC-074");
    let web = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    let mut stage = open(&web, tall(), "");
    // The first way, and the first of all that can be pressed.
    let first = "Use a service account key";
    assert!(is_above(&mut stage, SAFER, "Button", first));
}

#[test]
fn a_method_that_this_build_lacks_is_named_and_cannot_be_chosen() {
    covers!(UI: "CON-001");
    let rig = Rig::without_sign_in(&Saved::new());
    let mut stage = open(&rig, tall(), "");
    for method in [
        "Use a service account key",
        "Use a pasted access token",
        "Connect to the emulators",
    ] {
        assert!(enabled(&mut stage, method), "{method}");
    }
    for (method, name) in [
        ("Sign in with a Google account", "Google account"),
        (
            "Use the Google Cloud CLI sign-in",
            "Google Cloud CLI sign-in",
        ),
    ] {
        assert!(!has(&mut stage, method), "{method}");
        // It cannot be pressed, and is named to a screen reader all the same.
        assert!(stage.tree().find("Label", name).is_some(), "{name}");
    }
    let tree = stage.tree();
    let reason = "This build of FireCraft does not have this method yet.";
    let said = tree.nodes.iter().filter(|it| it.name == reason).count();
    assert_eq!(said, 2);
}

#[test]
fn no_tag_is_chosen_for_the_user_and_read_only_is_saved_as_it_is_chosen() {
    covers!(UI: "CON-003", "SEC-050");
    let rig = Rig::open();
    let mut stage = with_key(&rig, tall());
    for tag in ["Production", "Staging", "Development"] {
        let toggled = stage.node("RadioButton", tag).toggled;
        assert_ne!(toggled.as_deref(), Some("True"), "{tag}");
    }
    assert!(stage.tree().find("RadioButton", "Local").is_none());
    assert!(!enabled(&mut stage, ADD));
    assert_says(&mut stage, "Choose an environment tag first.");
    choose(&rig, &mut stage, "Staging");
    let read_only = "Read-only: refuse every change to this project's data";
    rig.click(&mut stage, "CheckBox", read_only);
    press(&rig, &mut stage, ADD);
    let saved = rig.connections().remove(0);
    assert_eq!((saved.environment, saved.read_only), (Tag::Staging, true));
}

#[test]
fn a_key_that_is_chosen_is_checked_added_tested_and_opened() {
    covers!(UI: "CON-010", "CON-002", "CON-003", "SEC-006", "UX-121", "UX-361");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Use a service account key");
    assert_says(&mut stage, "long-lived and powerful");
    let key = key_file(ACCOUNT, 1);
    pick(&rig, &mut stage, "Choose a key file", "my-key.json", &key);
    assert_says(&mut stage, "The key was accepted.");
    assert_says(&mut stage, ACCOUNT);
    assert!(rig.connections().is_empty(), "nothing is saved yet");
    assert!(
        rig.network.sent().is_empty(),
        "checking a key sends nothing"
    );
    assert!(
        !enabled(&mut stage, ADD),
        "no environment is chosen for the user"
    );
    choose(&rig, &mut stage, "Production");
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "Connection saved: demo-project.");
    assert_says(&mut stage, "FireCraft no longer needs the file my-key.json");
    assert_says(&mut stage, "Reachable");
    assert!(!has(&mut stage, "Cancel"), "only Done is left");
    assert_eq!(stage.tree().focused().unwrap().name, "Done");
    let saved = rig.connections();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].environment, Tag::Production);
    // The second Enter on Add does not close the dialog before it is read.
    rig.press_at_once(&mut stage, "enter");
    assert_says(&mut stage, "Connection saved: demo-project.");
    stage.advance(std::time::Duration::from_millis(600));
    rig.press(&mut stage, "enter");
    assert_opened(&mut stage, "demo-project");
}

#[test]
fn a_pasted_key_is_in_no_tree_and_its_field_is_a_new_one() {
    covers!(UI: "CON-012", "SEC-033");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Use a service account key");
    assert!(!enabled(&mut stage, "Use the pasted key"));
    let key = key_file(ACCOUNT, 1);
    paste(&rig, &mut stage, "Key file text", &key);
    let drawn = everything(&mut stage);
    assert!(!drawn.contains("PRIVATE KEY") && !drawn.contains("private_key"));
    // A masked field gives nothing to the clipboard.
    stage.set_clipboard("other");
    stage.press("secondary-a");
    stage.press("secondary-c");
    stage.press("secondary-x");
    assert_eq!(stage.clipboard().as_deref(), Some("other"));

    press(&rig, &mut stage, "Use the pasted key");
    assert_says(&mut stage, "The key was accepted.");
    assert!(stage.read(|view| view.front().adding.as_ref().unwrap().holds_secret()));
    stage.set_clipboard(&key);
    assert_says(&mut stage, "still in the clipboard");
    press(&rig, &mut stage, "Clear the clipboard");
    assert_eq!(stage.clipboard().unwrap_or_default(), "");
    assert_says(&mut stage, "The clipboard was emptied.");

    press(&rig, &mut stage, "Use another key");
    assert!(!stage.read(|view| view.front().adding.as_ref().unwrap().holds_secret()));
    assert!(
        !enabled(&mut stage, "Use the pasted key"),
        "the field is empty"
    );
    stage.press("secondary-z");
    assert!(
        !enabled(&mut stage, "Use the pasted key"),
        "and has no history"
    );
}

/// Whether the dialog itself holds a secret, beside its masked fields and the engine.
pub fn holds(stage: &mut Stage<AppView>) -> bool {
    stage.read(|view| {
        let adding = view.front().adding.as_ref();
        adding.is_some_and(|adding| adding.holds_secret())
    })
}

/// The dialog's own copy of the key is there from the check to the end of the add and no longer,
/// and none is left of a file that is refused.
#[test]
fn the_dialogs_own_copy_of_a_key_is_let_go_once_saved_or_refused() {
    covers!(UI: "CON-012");
    let key = key_file(ACCOUNT, 1);
    for pasted in [false, true] {
        let rig = Rig::open();
        let mut stage = open(&rig, tall(), "Use a service account key");
        pick(&rig, &mut stage, "Choose a key file", "bad.json", "{");
        assert_says(&mut stage, "The file was not used:");
        assert!(!holds(&mut stage), "of a refused file, pasted: {pasted}");
        if pasted {
            paste(&rig, &mut stage, "Key file text", &key);
            press(&rig, &mut stage, "Use the pasted key");
        } else {
            pick(&rig, &mut stage, "Choose a key file", "key.json", &key);
        }
        assert!(holds(&mut stage), "until the add, pasted: {pasted}");
        choose(&rig, &mut stage, "Development");
        press(&rig, &mut stage, ADD);
        assert_says(&mut stage, "Connection saved: demo-project.");
        assert!(!holds(&mut stage), "once saved, pasted: {pasted}");
    }
}

/// A secret that was pasted and not used is gone with the dialog: neither the next one has it, nor
/// what is undone there.
#[test]
fn escape_forgets_what_was_pasted_and_not_used() {
    covers!(UI: "CON-012", "UX-120");
    let key = key_file(ACCOUNT, 1);
    for (method, field, text, used) in [
        (
            "Use a service account key",
            "Key file text",
            key.as_str(),
            "Use the pasted key",
        ),
        (
            "Sign in with a Google account",
            "Client secret",
            CLIENT_SECRET,
            "Use this ID and secret",
        ),
    ] {
        let rig = Rig::open();
        let mut stage = open(&rig, tall(), method);
        if field == "Client secret" {
            paste(&rig, &mut stage, "Client ID", CLIENT_ID);
        }
        paste(&rig, &mut stage, field, text);
        assert!(enabled(&mut stage, used), "{field}");
        rig.press(&mut stage, "escape");
        assert_closed(&mut stage);
        assert_eq!(stage.tree().focused().unwrap().name, "Add project");
        press(&rig, &mut stage, "Add project");
        press(&rig, &mut stage, method);
        if field == "Client secret" {
            paste(&rig, &mut stage, "Client ID", CLIENT_ID);
        }
        assert!(!enabled(&mut stage, used), "{field}");
        let empty = stage.tree();
        let empty = empty.nodes.iter().find(|node| node.name == field).unwrap();
        stage.click(empty);
        rig.press(&mut stage, "secondary-z");
        assert!(!enabled(&mut stage, used), "{field}");
    }
}

/// The dialog's own copy of a client's secret is there until the client is saved, or another one is
/// asked for, or the dialog is closed.
#[test]
fn the_dialogs_own_copy_of_a_client_secret_is_let_go_once_used_or_cancelled() {
    covers!(UI: "CON-012", "CON-129");
    for typed in [true, false] {
        for end in ["Save the client", "Use another client", "Cancel"] {
            let rig = Rig::open();
            let mut stage = open(&rig, tall(), "Sign in with a Google account");
            assert!(!holds(&mut stage));
            if typed {
                paste(&rig, &mut stage, "Client ID", CLIENT_ID);
                paste(&rig, &mut stage, "Client secret", CLIENT_SECRET);
                press(&rig, &mut stage, "Use this ID and secret");
            } else {
                let file = client_file();
                pick(
                    &rig,
                    &mut stage,
                    "Choose the client file",
                    "client.json",
                    &file,
                );
            }
            assert!(holds(&mut stage), "typed: {typed}, {end}");
            paste(&rig, &mut stage, "Name of the client", "My client");
            press(&rig, &mut stage, end);
            assert!(!holds(&mut stage), "typed: {typed}, {end}");
            let is_open = stage.tree().all("Dialog").next().is_some();
            assert_eq!(is_open, end != "Cancel", "typed: {typed}, {end}");
        }
    }
}

/// A clipboard of the browser, which refuses what it is asked to write or takes it.
struct Browser {
    refuses: bool,
    written: Arc<Mutex<Vec<String>>>,
}

impl clipboard::Writer for Browser {
    fn write_text(&self, text: String) -> BoxFuture<'static, Result<(), Error>> {
        self.written.lock().unwrap().push(text);
        let refused = self
            .refuses
            .then(|| Error::new(Category::Unsupported, error_code!("clipboard.refused")));
        Box::pin(async move { refused.map_or(Ok(()), Err) })
    }
}

/// In a browser the clipboard is said to be empty only when the browser emptied it.
#[test]
fn a_browser_that_refuses_leaves_the_key_in_the_clipboard_and_that_is_said() {
    covers!(UI: "CON-012", "SEC-033");
    for refuses in [true, false] {
        let rig = Rig::over(PlatformKind::Web, Some(&Saved::new()));
        let mut stage = open(&rig, tall(), "Use a service account key");
        let written = Arc::new(Mutex::new(Vec::new()));
        let writer = Browser {
            refuses,
            written: written.clone(),
        };
        stage.change(|_, _, cx| clipboard::set_writer(Arc::new(writer), cx));
        paste(&rig, &mut stage, "Key file text", &key_file(ACCOUNT, 1));
        press(&rig, &mut stage, "Use the pasted key");
        assert_says(&mut stage, "still in the clipboard");
        assert!(written.lock().unwrap().is_empty(), "nobody asked for it");
        press(&rig, &mut stage, "Clear the clipboard");
        assert_eq!(*written.lock().unwrap(), [""]);
        let refused = "the browser refused, so it still holds the key.";
        assert_eq!(says(&mut stage, refused), refuses);
        assert_eq!(says(&mut stage, "was emptied"), !refuses);
    }
}

/// No step of adding, however often it is drawn and however long it stands, writes the clipboard.
#[test]
fn no_step_writes_the_clipboard_by_itself() {
    covers!(UI: "SEC-033");
    for (name, step) in STEPS {
        let rig = Rig::open();
        let mut stage = step(&rig, tall());
        stage.set_clipboard("the user's");
        for _ in 0..3 {
            stage.change(|_, _, cx| cx.notify());
            rig.settle(&mut stage);
            stage.wait(std::time::Duration::from_secs(2));
        }
        assert_eq!(stage.clipboard().as_deref(), Some("the user's"), "{name}");
    }
}

#[test]
fn a_refused_key_says_why_and_never_what_it_holds() {
    covers!(UI: "CON-010", "SEC-128");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Use a service account key");
    for (text, reason) in [
        ("{\"secret-text\": ", "it is not JSON"),
        (
            "{\"type\": \"secret-text\"}",
            "is not “service_account”, so it is not a service account key",
        ),
    ] {
        pick(&rig, &mut stage, "Choose a key file", "bad.json", text);
        assert_says(&mut stage, "The file was not used:");
        assert_says(&mut stage, reason);
        assert!(!everything(&mut stage).contains("secret-text"));
    }
    paste(&rig, &mut stage, "Key file text", "secret-text");
    press(&rig, &mut stage, "Use the pasted key");
    assert_says(&mut stage, "The pasted text was not used:");
    assert!(!everything(&mut stage).contains("secret-text"));
    assert!(!enabled(&mut stage, "Use the pasted key"));
    assert!(rig.connections().is_empty());

    paste(&rig, &mut stage, "Key file text", &"x".repeat(1 << 20));
    assert_says(&mut stage, "What you pasted was not taken");
}

/// How often the open window says the whole sentence.
fn rules(stage: &mut Stage<AppView>) -> usize {
    let tree = stage.tree();
    let texts = tree.nodes.iter().filter(|it| it.name.contains(RULES));
    texts.count()
}

#[test]
fn each_way_to_a_project_says_once_that_security_rules_do_not_apply() {
    covers!(UI: "CON-107");
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Staging, PROJECT);
    let mut stage = open(&rig, tall(), "");
    assert_eq!(rules(&mut stage), 1, "the choice of a method");
    for method in ["Use a service account key", "Use a pasted access token"] {
        press(&rig, &mut stage, method);
        assert_eq!(rules(&mut stage), 0, "again after the choice: {method}");
        rig.press(&mut stage, "escape");
        press(&rig, &mut stage, "Add project");
    }
    rig.press(&mut stage, "escape");
    for entry in [ANOTHER, REPLACE] {
        offer(&rig, &mut stage, "Shop", entry);
        assert_eq!(rules(&mut stage), 1, "{entry}");
        rig.press(&mut stage, "escape");
    }
    let file = FakeFileSource::new("key.json", key_file(ACCOUNT, 9).into_bytes());
    rig.picker.place_dropped("/home/someone/key.json", file);
    stage.drag_files(&["/home/someone/key.json"], (640.0, 500.0), true);
    rig.settle(&mut stage);
    assert_eq!(rules(&mut stage), 1, "a dropped key");

    // An account that signs in again.
    let rig = Rig::open();
    rig.sign_in();
    rig.network.answer(Answer::RefuseTokens);
    rig.clock.advance(std::time::Duration::from_secs(7_200));
    let mut stage = rig.mount(tall());
    press(&rig, &mut stage, "Show projects");
    rig.network.answer(Answer::Reachable);
    press(&rig, &mut stage, "Sign in again");
    assert_says(&mut stage, &format!("{ADDRESS} is signed in again"));
    assert_eq!(rules(&mut stage), 1, "a sign-in from Home");

    // Emulators that Home found.
    let rig = Rig::open();
    rig.network.emulator_runs("127.0.0.1:8080", true);
    let mut stage = open(&rig, tall(), "Connect to the emulators");
    rig.press(&mut stage, "escape");
    let found = stage.tree().starting("Button", "Add Cloud Firestore at");
    stage.click(&found);
    rig.settle(&mut stage);
    assert_eq!(rules(&mut stage), 1, "emulators from Home");

    // The first start, which skips the choice.
    let rig = Rig::new();
    rig.with_gcloud(false);
    rig.process.set_sign_in_files(SignInFiles {
        application_default_credentials: true,
        credentials_file: None,
    });
    let mut stage = rig.mount(tall());
    press(&rig, &mut stage, "Use the Google Cloud CLI found");
    assert_eq!(rules(&mut stage), 1, "found at the first start");
    let rig = Rig::new();
    let mut stage = rig.mount(tall());
    press(&rig, &mut stage, "Try it with the emulators");
    assert_eq!(rules(&mut stage), 1, "the emulators of the first start");

    // Home with nothing saved, which begins with a method.
    let rig = Rig::open();
    let mut stage = rig.mount(tall());
    press(&rig, &mut stage, "Add a key file");
    assert_eq!(rules(&mut stage), 1, "an empty Home");
    rig.press(&mut stage, "escape");

    // What was found is offered by the choice too, which says it then.
    rig.with_gcloud(false);
    rig.process.set_sign_in_files(SignInFiles {
        application_default_credentials: true,
        credentials_file: None,
    });
    press(&rig, &mut stage, "Add project");
    press(&rig, &mut stage, "Use the Google Cloud CLI found");
    assert_eq!(rules(&mut stage), 0, "again after what was found");
}

/// The keyboard was used last, and the pointer comes back with the file from another program.
#[test]
fn a_file_is_dropped_right_after_a_key_was_pressed() {
    covers!(UI: "UX-362");
    let rig = Rig::open();
    let path = "/home/someone/key.json";
    let place = |account: &str| {
        let file = FakeFileSource::new("key.json", key_file(account, 1).into_bytes());
        rig.picker.place_dropped(path, file);
    };
    let mut stage = open(&rig, tall(), "");
    rig.press(&mut stage, "escape");
    assert_closed(&mut stage);
    place(ACCOUNT);
    stage.drag_files(&[path], (640.0, 500.0), true);
    rig.settle(&mut stage);
    assert_says(&mut stage, "The key was accepted.");
    // The same over the open dialog.
    rig.press(&mut stage, "tab");
    place(OTHER_ACCOUNT);
    stage.drag_files(&[path], (640.0, 500.0), true);
    rig.settle(&mut stage);
    assert_says(&mut stage, OTHER_ACCOUNT);
}

#[test]
fn a_dropped_key_begins_adding_and_other_files_do_not() {
    covers!(UI: "UX-362", "SEC-061");
    let rig = Rig::open();
    let mut stage = rig.mount(tall());
    let at = (640.0, 500.0);
    let drop = |stage: &mut Stage<AppView>, paths: &[&str]| {
        stage.drag_files(paths, at, true);
        rig.settle(stage);
    };
    drop(
        &mut stage,
        &["/home/someone/a.json", "/home/someone/b.json"],
    );
    assert_says(&mut stage, "drop one file at a time");
    drop(&mut stage, &["/home/someone/notes.txt"]);
    assert_says(&mut stage, "notes.txt was not opened: only a JSON file");
    assert_closed(&mut stage);
    assert!(rig.picker.dropped_requests().is_empty());

    let place = |path: &str, text: String| {
        let name = path.rsplit('/').next().unwrap();
        rig.picker
            .place_dropped(path, FakeFileSource::new(name, text.into_bytes()));
    };
    place("/home/someone/key.json", key_file(ACCOUNT, 1));
    drop(&mut stage, &["/home/someone/key.json"]);
    assert_says(&mut stage, "The key was accepted.");
    assert_says(&mut stage, "your Security Rules do not apply");

    // On the open dialog, another key takes the place of the first.
    place("/home/someone/next.json", key_file(OTHER_ACCOUNT, 2));
    drop(&mut stage, &["/home/someone/next.json"]);
    assert_says(&mut stage, OTHER_ACCOUNT);
    drop(
        &mut stage,
        &["/home/someone/a.json", "/home/someone/b.json"],
    );
    assert_says(&mut stage, "Drop one key file at a time.");

    // Where no key is asked for, it is not taken; another dialog ignores it.
    stage.press("escape");
    press(&rig, &mut stage, "Add project");
    press(&rig, &mut stage, "Use a pasted access token");
    drop(&mut stage, &["/home/someone/key.json"]);
    assert_says(&mut stage, "The dropped file was not used");
}

#[test]
fn an_oauth_client_file_given_as_a_key_begins_a_sign_in() {
    covers!(UI: "CON-129");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Use a service account key");
    pick(
        &rig,
        &mut stage,
        "Choose a key file",
        "client.json",
        &client_file(),
    );
    assert_says(&mut stage, "The client ID, in full:");
    assert_says(&mut stage, CLIENT_ID);
    assert_says(&mut stage, "From the file client.json.");
    assert!(!everything(&mut stage).contains("synthetic-client-secret"));
}

#[test]
fn a_token_is_added_and_an_unknown_project_can_be_corrected() {
    covers!(UI: "CON-026", "CON-027", "CON-029", "CON-102", "SEC-051");
    let rig = Rig::open();
    let mut stage = with_token(&rig, tall());
    paste(&rig, &mut stage, "Principal label (optional)", "Ops laptop");
    assert!(!everything(&mut stage).contains(TOKEN));
    paste(&rig, &mut stage, "Project ID", "nobody-knows");
    choose(&rig, &mut stage, "Development");
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "Google does not know the project nobody-knows");
    assert!(rig.connections().is_empty());
    assert!(!has(&mut stage, "Done"));
    paste(&rig, &mut stage, "Project ID", PROJECT);
    press(&rig, &mut stage, "Try again");
    assert_says(&mut stage, "Connection saved: demo-project.");
    assert_says(&mut stage, "kept in memory only and never saved");
    assert_says(&mut stage, "Ops laptop (pasted token, not checked)");
    assert!(!stage.read(|view| view.front().adding.as_ref().unwrap().holds_secret()));
    press(&rig, &mut stage, "Done");
    assert_opened(&mut stage, "demo-project");
    let saved = rig.connections().remove(0);
    assert_eq!(saved.method, MethodName::PastedToken);
    assert_eq!(saved.principal_label.as_deref(), Some("Ops laptop"));
    assert!(!format!("{saved:?}").contains(TOKEN));
    assert!(!everything(&mut stage).contains(TOKEN));
}

#[test]
fn a_test_that_is_cancelled_saves_nothing() {
    covers!(UI: "CON-002");
    let rig = Rig::open();
    let mut stage = with_key(&rig, tall());
    choose(&rig, &mut stage, "Staging");
    rig.network.gate.hold();
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "Testing the connection to each service");
    press(&rig, &mut stage, "Cancel the test");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_says(&mut stage, "The test was cancelled. Nothing was saved.");
    assert!(rig.connections().is_empty());
    // The key is still held, so that it can be tried again.
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "Connection saved:");
}

#[test]
fn a_refused_service_says_what_is_missing_and_what_to_do() {
    covers!(UI: "CON-002", "CON-103");
    let rig = Rig::open();
    rig.network.answer(Answer::Refused);
    let mut stage = with_key(&rig, tall());
    choose(&rig, &mut stage, "Staging");
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "Google refused it: the permission");
    assert_says(&mut stage, &format!("Principal: {ACCOUNT}"));
    let details = stage.tree().starting("Button", "Details");
    stage.click(&details);
    assert_says(&mut stage, "Permission: ");
}

#[test]
fn a_device_that_is_offline_says_that_nothing_answered() {
    covers!(UI: "CON-002");
    let rig = Rig::open();
    rig.network.answer(Answer::Unreachable);
    let mut stage = with_key(&rig, tall());
    choose(&rig, &mut stage, "Staging");
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "network");
}

#[test]
fn escape_closes_and_forgets_and_gives_the_focus_back() {
    covers!(UI: "UX-120", "CON-012");
    let rig = Rig::open();
    let mut stage = rig.mount(tall());
    stage.walk(true);
    while stage.tree().focused().map(|node| node.name.clone()) != Some("Add project".to_owned()) {
        stage.press("tab");
    }
    rig.press(&mut stage, "enter");
    press(&rig, &mut stage, "Use a service account key");
    paste(&rig, &mut stage, "Key file text", &key_file(ACCOUNT, 1));
    press(&rig, &mut stage, "Use the pasted key");
    rig.press(&mut stage, "escape");
    assert_closed(&mut stage);
    assert!(stage.read(|view| view.front().adding.is_none()));
    assert_eq!(stage.tree().focused().unwrap().name, "Add project");
    assert!(rig.connections().is_empty());
}

#[test]
fn while_nothing_can_be_saved_no_way_to_add_is_offered() {
    covers!(UI: "CON-001", "LOC-016");
    let rig = Rig::over(PlatformKind::Desktop, None);
    let mut stage = rig.mount(tall());
    assert!(!enabled(&mut stage, "Add project"));
    stage.drag_files(&["/home/someone/key.json"], (640.0, 500.0), true);
    rig.settle(&mut stage);
    assert_says(&mut stage, "key.json was not opened:");
    assert_closed(&mut stage);
}

/// Opens the entry `offer` of the menu of the connection `name`.
pub fn offer(rig: &Rig, stage: &mut Stage<AppView>, name: &str, offer: &str) {
    press(rig, stage, &format!("Actions for {name}"));
    let entry = stage.tree().starting("MenuItem", offer);
    stage.click(&entry);
    rig.settle(stage);
}

pub const REPLACE: &str = "Replace credential";
const ANOTHER: &str = "Add another project";

#[test]
fn another_project_is_added_with_the_credential_of_a_connection() {
    covers!(UI: "CON-014");
    let rig = Rig::open();
    let _ = rig.add_key("Shop", Tag::Staging, PROJECT);
    let mut stage = rig.mount(tall());
    offer(&rig, &mut stage, "Shop", ANOTHER);
    assert_says(&mut stage, "Another project with the credential of Shop");
    assert!(!enabled(&mut stage, ADD));
    stage.enter(OTHER_PROJECT);
    rig.settle(&mut stage);
    choose(&rig, &mut stage, "Development");
    press(&rig, &mut stage, ADD);
    press(&rig, &mut stage, "Done");
    assert_opened(&mut stage, OTHER_PROJECT);
    assert_eq!(rig.connections().len(), 2);
}

/// The project named for the page of its keys does not have to be named again.
#[test]
fn a_project_named_before_its_key_is_the_one_that_is_added() {
    covers!(UI: "CON-100");
    let rig = Rig::open();
    let mut stage = rig.mount(tall());
    press(&rig, &mut stage, "Add project");
    press(&rig, &mut stage, "Use a service account key");
    rig.click(&mut stage, "TextInput", "Project ID");
    stage.enter(OTHER_PROJECT);
    rig.settle(&mut stage);
    let key = key_file(OTHER_ACCOUNT, 7);
    pick(&rig, &mut stage, "Choose a key file", "key.json", &key);
    assert_eq!(stage.node("TextInput", "Project ID").value, OTHER_PROJECT);
    choose(&rig, &mut stage, "Development");
    press(&rig, &mut stage, ADD);
    press(&rig, &mut stage, "Done");
    assert_eq!(rig.connections()[0].project_id, OTHER_PROJECT);
}

/// An ID may have been typed only to open the page.
#[test]
fn a_project_that_is_not_the_one_of_the_key_is_told() {
    covers!(UI: "CON-100");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Use a service account key");
    paste(&rig, &mut stage, "Project ID", OTHER_PROJECT);
    let key = key_file(ACCOUNT, 1);
    pick(&rig, &mut stage, "Choose a key file", "key.json", &key);
    let differs = format!("and not for {PROJECT}, which the key names");
    assert_says(&mut stage, &differs);
    for (typed, told) in [(PROJECT, false), ("demo-third", true), ("", false)] {
        rig.click(&mut stage, "TextInput", "Project ID");
        stage.press("ctrl-a backspace");
        stage.enter(typed);
        rig.settle(&mut stage);
        assert_eq!(stage.node("TextInput", "Project ID").value, typed);
        assert_eq!(says(&mut stage, &differs), told, "{typed:?}");
    }
}

/// The project is typed anew after Google did not know it, too.
#[test]
fn an_unknown_project_that_is_corrected_is_still_told_from_the_one_of_the_key() {
    covers!(UI: "CON-100", "CON-102");
    let rig = Rig::open();
    let mut stage = with_key(&rig, tall());
    let differs = format!("and not for {PROJECT}, which the key names");
    paste(&rig, &mut stage, "Project ID", "nobody-knows");
    choose(&rig, &mut stage, "Staging");
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "Google does not know the project nobody-knows");
    assert_says(&mut stage, &differs);
    for (typed, told) in [(PROJECT, false), ("demo-third", true)] {
        rig.click(&mut stage, "TextInput", "Project ID");
        stage.press("ctrl-a backspace");
        stage.enter(typed);
        rig.settle(&mut stage);
        assert_eq!(says(&mut stage, &differs), told, "{typed:?}");
    }
}

#[test]
fn a_project_that_cannot_be_one_is_told_where_it_is_typed() {
    covers!(UI: "CON-100");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Use a service account key");
    let field = |stage: &mut Stage<AppView>| stage.node("TextInput", "Project ID");
    assert!(field(&mut stage).description.contains("opens for this"));
    for typed in ["my project", "RV_UPPER"] {
        paste(&rig, &mut stage, "Project ID", typed);
        let refused = field(&mut stage).description;
        assert!(refused.contains("This is not a project ID"), "{refused}");
        assert!(!refused.contains("opens for this project"), "{refused}");
    }
    stage.press("ctrl-a");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    let taken = field(&mut stage).description;
    assert!(taken.contains("opens for this project"), "{taken}");
    assert!(!taken.contains("not a project ID"), "{taken}");
}

#[test]
fn a_key_of_another_account_replaces_only_after_a_question() {
    covers!(UI: "CON-101", "CON-012");
    let rig = Rig::open();
    let id = rig.add_key("Shop", Tag::Staging, PROJECT);
    let mut stage = rig.mount(tall());
    offer(&rig, &mut stage, "Shop", REPLACE);
    assert_says(&mut stage, "New credential for Shop");
    // The page where a key is made, for the project of the connection (CON-100).
    let page = "https://console.cloud.google.com/iam-admin/serviceaccounts?project=";
    assert_says(&mut stage, &format!("{page}{PROJECT}"));
    let next = key_file(OTHER_ACCOUNT, 7);
    pick(&rig, &mut stage, "Choose a key file", "next.json", &next);
    assert_says(&mut stage, "Replace the credential of Shop?");
    assert_says(&mut stage, OTHER_ACCOUNT);
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    press(&rig, &mut stage, "Cancel");
    assert_says(&mut stage, "The credential was not replaced.");
    assert!(!stage.read(|view| view.front().adding.as_ref().unwrap().holds_secret()));
    // The next Enter is not on the button that closes the form.
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "The credential was not replaced.");

    pick(&rig, &mut stage, "Choose a key file", "next.json", &next);
    press(&rig, &mut stage, "Replace the credential");
    assert_says(&mut stage, "Shop uses the new credential.");
    assert!(!stage.read(|view| view.front().adding.as_ref().unwrap().holds_secret()));
    press(&rig, &mut stage, "Done");
    assert_opened(&mut stage, "Shop");
    let saved = rig.connections().remove(0);
    assert_eq!(saved.id, id);
    assert_eq!(saved.principal.unwrap().shown, OTHER_ACCOUNT);
}

/// The connection was given a third credential while the question was open: the answer was about
/// another one, so it replaces nothing.
#[test]
fn an_answer_about_a_credential_that_has_changed_since_replaces_nothing() {
    covers!(UI: "CON-101");
    const THIRD_ACCOUNT: &str = "fc-third@demo-project.iam.gserviceaccount.com";
    let rig = Rig::open();
    let connection = rig.add_key("Shop", Tag::Staging, PROJECT);
    let mut stage = rig.mount(tall());
    offer(&rig, &mut stage, "Shop", REPLACE);
    let next = key_file(OTHER_ACCOUNT, 7);
    pick(&rig, &mut stage, "Choose a key file", "next.json", &next);
    assert_says(&mut stage, "Replace the credential of Shop?");
    let third = SetCredentialParams {
        connection,
        key: Some(SecretText::new(key_file(THIRD_ACCOUNT, 8))),
        token: None,
        account: None,
    };
    rig.call_confirming::<SetCredential>(third, "Shop").unwrap();
    press(&rig, &mut stage, "Replace the credential");
    assert!(!says(&mut stage, "Shop uses the new credential."));
    let saved = rig.connections().remove(0);
    assert_eq!(saved.principal.unwrap().shown, THIRD_ACCOUNT);
}

#[test]
fn a_key_of_the_same_account_replaces_without_a_question() {
    covers!(UI: "CON-101");
    let rig = Rig::open();
    let _ = rig.add_key("Shop", Tag::Staging, PROJECT);
    let mut stage = rig.mount(tall());
    offer(&rig, &mut stage, "Shop", REPLACE);
    let next = key_file(ACCOUNT, 9);
    pick(&rig, &mut stage, "Choose a key file", "next.json", &next);
    assert_says(&mut stage, "Shop uses the new credential.");
    assert_says(&mut stage, "FireCraft no longer needs the file next.json");
}

#[test]
fn a_pasted_key_that_replaces_one_is_said_to_be_in_the_clipboard() {
    covers!(UI: "CON-010");
    let rig = Rig::open();
    let _ = rig.add_key("Shop", Tag::Staging, PROJECT);
    let mut stage = rig.mount(tall());
    offer(&rig, &mut stage, "Shop", REPLACE);
    let next = key_file(ACCOUNT, 9);
    paste(&rig, &mut stage, "Key file text", &next);
    press(&rig, &mut stage, "Use the pasted key");
    assert_says(&mut stage, "Shop uses the new credential.");
    assert_says(&mut stage, "still in the clipboard");
    assert!(has(&mut stage, "Clear the clipboard"));
}

/// The user went back to the saved clients: the answer about the one left changes nothing.
#[test]
fn a_late_answer_does_not_bring_back_a_client_that_was_left() {
    covers!(UI: "CON-129");
    let rig = Rig::open();
    rig.save_client();
    let mut stage = open(&rig, tall(), "Sign in with a Google account");
    press(&rig, &mut stage, "Add another client");
    paste(&rig, &mut stage, "Client ID", CLIENT_ID);
    paste(&rig, &mut stage, "Client secret", "synthetic-client-secret");
    stage.click_on("Button", "Use this ID and secret");
    stage.click_on("Button", "Back to the clients");
    rig.settle(&mut stage);
    assert_says(&mut stage, "Choose the OAuth client to sign in with.");
}

/// A client being saved is waited for, so that what was pasted is still said.
#[test]
fn a_client_being_saved_is_not_left() {
    covers!(UI: "CON-129", "CON-010");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Sign in with a Google account");
    paste(&rig, &mut stage, "Client ID", CLIENT_ID);
    paste(&rig, &mut stage, "Client secret", "synthetic-client-secret");
    press(&rig, &mut stage, "Use this ID and secret");
    paste(&rig, &mut stage, "Name of the client", "My client");
    stage.click_on("Button", "Save the client");
    assert!(!enabled(&mut stage, "Use another client"));
    rig.settle(&mut stage);
    assert_says(&mut stage, "still in the clipboard");
}

/// The dialog closes on the question whether to keep the account: nothing is kept, and the page
/// where the access is removed is named.
#[test]
fn closing_on_an_unanswered_sign_in_declines_it() {
    covers!(UI: "CON-132");
    let rig = Rig::open();
    let mut stage = to_decision(&rig, tall());
    rig.press(&mut stage, "escape");
    assert_closed(&mut stage);
    assert_says(&mut stage, "so nothing was kept");
    assert!(rig.accounts().is_empty());
}

/// The user declines and closes the dialog before the answer has gone through: the page is still
/// named.
#[test]
fn a_decline_under_way_as_the_dialog_closes_is_still_told() {
    covers!(UI: "CON-132");
    let rig = Rig::open();
    let mut stage = to_decision(&rig, tall());
    stage.click_on("Button", "Don't keep");
    stage.press("escape");
    rig.settle(&mut stage);
    assert_closed(&mut stage);
    assert_says(&mut stage, "so nothing was kept");
    assert!(rig.accounts().is_empty());
}

/// The account is kept, the dialog closed before the answer, and the store cannot be written: the
/// user is told.
#[test]
fn an_account_that_could_not_be_kept_after_the_dialog_closed_is_told() {
    covers!(UI: "CON-132");
    let rig = Rig::open();
    let mut stage = to_decision(&rig, tall());
    rig.saved.kv.cut_after(0);
    stage.advance(std::time::Duration::from_millis(600));
    stage.click_on("Button", "Keep this account");
    stage.press("escape");
    rig.settle(&mut stage);
    assert_closed(&mut stage);
    assert_says(&mut stage, "The account was not kept");
}

/// Keeping an account lists its projects by itself, which takes away no word about another one.
#[test]
fn keeping_an_account_hides_no_word_about_a_sign_out() {
    covers!(UI: "CON-106");
    let rig = Rig::open();
    rig.sign_in();
    rig.network.signs_in(
        "next-longer@example.com",
        &["https://www.googleapis.com/auth/datastore"],
    );
    let mut stage = rig.mount(tall());
    rig.network.refuses_to_revoke();
    rig.network.gate.hold();
    press(&rig, &mut stage, "Sign out");
    rig.confirm(&mut stage);
    press(&rig, &mut stage, "Add project");
    press(&rig, &mut stage, "Sign in with a Google account");
    rig.network.gate.release();
    rig.settle(&mut stage);
    press(&rig, &mut stage, "Continue");
    press(&rig, &mut stage, "Continue in your browser");
    press(&rig, &mut stage, "Keep this account");
    press(&rig, &mut stage, "Done");
    assert_says(&mut stage, &format!("{ADDRESS} is signed out"));
}

/// The account the Google Cloud CLI names now is taken after the question, which then closes.
#[test]
fn switching_the_account_closes_its_question_and_says_so() {
    covers!(UI: "CON-021");
    let rig = Rig::open();
    let mut stage = to_account(&rig, tall());
    paste(&rig, &mut stage, "Project ID", PROJECT);
    choose(&rig, &mut stage, "Development");
    press(&rig, &mut stage, "Keep and test");
    press(&rig, &mut stage, "Done");
    rig.network.signs_in(
        "next@example.com",
        &["https://www.googleapis.com/auth/cloud-platform"],
    );
    rig.with_gcloud(true);
    rig.clock.advance(std::time::Duration::from_secs(7_200));
    press(&rig, &mut stage, "Test again");
    press(&rig, &mut stage, "Use this account");
    rig.confirm(&mut stage);
    assert_closed(&mut stage);
    assert_says(&mut stage, "now uses the account next@example.com");
}

/// The question which account to use is about the connection as it led when it was asked: it closes
/// when the connection leads elsewhere, and an answer given before that was seen switches nothing.
#[test]
fn the_account_is_not_switched_for_another_project() {
    covers!(UI: "CON-021", "LOC-041");
    for before_it_is_seen in [false, true] {
        let rig = Rig::open();
        let mut stage = to_account(&rig, tall());
        paste(&rig, &mut stage, "Project ID", PROJECT);
        choose(&rig, &mut stage, "Development");
        press(&rig, &mut stage, "Keep and test");
        press(&rig, &mut stage, "Done");
        rig.network.signs_in(
            "next@example.com",
            &["https://www.googleapis.com/auth/cloud-platform"],
        );
        rig.with_gcloud(true);
        rig.clock.advance(std::time::Duration::from_secs(7_200));
        press(&rig, &mut stage, "Test again");
        press(&rig, &mut stage, "Use this account");
        rig.read(&mut stage);
        turned(&rig, &rig.connections()[0].name);
        let before = rig.connections()[0].principal.clone();
        if before_it_is_seen {
            rig.confirm(&mut stage);
        } else {
            rig.settle(&mut stage);
        }
        assert_closed(&mut stage);
        assert_says(&mut stage, "leads elsewhere now");
        assert_eq!(rig.connections()[0].principal, before);
    }
}

/// The question which account to use shows the connection by its name and tag: it is asked anew when
/// they change, and an answer to the one before switches nothing.
#[test]
fn the_account_is_not_switched_for_what_became_production() {
    covers!(UI: "CON-021");
    for before_it_is_seen in [false, true] {
        let rig = Rig::open();
        let mut stage = to_account(&rig, tall());
        paste(&rig, &mut stage, "Project ID", PROJECT);
        choose(&rig, &mut stage, "Development");
        press(&rig, &mut stage, "Keep and test");
        press(&rig, &mut stage, "Done");
        rig.network.signs_in(
            "next@example.com",
            &["https://www.googleapis.com/auth/cloud-platform"],
        );
        rig.with_gcloud(true);
        rig.clock.advance(std::time::Duration::from_secs(7_200));
        press(&rig, &mut stage, "Test again");
        press(&rig, &mut stage, "Use this account");
        rig.read(&mut stage);
        let before = rig.connections().remove(0);
        let change = json!({"name": "Renamed", "environment": "production"});
        changed(&rig, &before.name, &change);
        if before_it_is_seen {
            rig.confirm(&mut stage);
            assert_closed(&mut stage);
            assert_says(&mut stage, "is not what you were shown any more");
            assert_eq!(rig.connections()[0].principal, before.principal);
        } else {
            rig.settle(&mut stage);
            let tree = stage.tree();
            let dialog = tree.nodes.iter().rfind(|it| it.role.ends_with("Dialog"));
            let dialog = dialog.unwrap();
            assert!(dialog.name.contains("Renamed"), "{dialog}");
            let mut inside = tree.nodes.iter().filter(|it| tree.is_inside(it, dialog));
            assert!(inside.any(|it| it.name.contains("Production")));
            rig.confirm(&mut stage);
            assert_ne!(rig.connections()[0].principal, before.principal);
        }
    }
}

/// The Google sign-in up to the choice of the services, with the client typed.
pub fn to_services(rig: &Rig, setup: Setup) -> Stage<AppView> {
    let mut stage = open(rig, setup, "Sign in with a Google account");
    paste(rig, &mut stage, "Client ID", CLIENT_ID);
    paste(rig, &mut stage, "Client secret", "synthetic-client-secret");
    press(rig, &mut stage, "Use this ID and secret");
    paste(rig, &mut stage, "Name of the client", "My client");
    press(rig, &mut stage, "Save the client");
    stage
}

pub fn to_decision(rig: &Rig, setup: Setup) -> Stage<AppView> {
    let mut stage = to_services(rig, setup);
    press(rig, &mut stage, "Continue in your browser");
    stage
}

#[test]
fn a_google_account_signs_in_and_is_kept() {
    covers!(UI: "CON-105", "CON-132", "CON-133");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Sign in with a Google account");
    assert_says(&mut stage, "FireCraft has no OAuth client of its own");
    assert!(!enabled(&mut stage, "Use this ID and secret"));
    pick(
        &rig,
        &mut stage,
        "Choose the client file",
        "client.json",
        &client_file(),
    );
    assert_says(&mut stage, CLIENT_ID);
    assert!(!enabled(&mut stage, "Save the client"));
    stage.enter("My client");
    rig.settle(&mut stage);
    press(&rig, &mut stage, "Save the client");
    assert_says(&mut stage, "Choose what the account lets FireCraft do.");
    assert!(rig.browser.opened().is_empty(), "no page opens by itself");
    let firestore = stage.tree().starting("CheckBox", "Cloud Firestore (");
    stage.click(&firestore);
    press(&rig, &mut stage, "Continue in your browser");
    let asked = rig.browser.opened()[0].to_string();
    assert!(asked.contains("datastore"), "{asked}");
    assert_says(
        &mut stage,
        &format!("{ADDRESS} signed in with the client My client."),
    );
    assert!(
        rig.accounts().is_empty(),
        "nothing is kept before the answer"
    );
    press(&rig, &mut stage, "Keep this account");
    assert_says(&mut stage, &format!("{ADDRESS} is kept."));
    assert_eq!(rig.accounts().len(), 1);
    press(&rig, &mut stage, "Done");
    assert_closed(&mut stage);
    assert_says(&mut stage, ADDRESS);
}

#[test]
fn a_client_secret_is_never_drawn_and_what_holds_it_is_offered_to_be_cleared() {
    covers!(UI: "CON-129", "CON-012");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Sign in with a Google account");
    paste(&rig, &mut stage, "Client ID", CLIENT_ID);
    paste(&rig, &mut stage, "Client secret", "synthetic-client-secret");
    assert!(!everything(&mut stage).contains("synthetic-client-secret"));
    let mut stage = to_services(&rig, tall());
    assert_says(&mut stage, "it is still in the clipboard");
    press(&rig, &mut stage, "Clear the clipboard");
    assert_says(&mut stage, "The clipboard was emptied.");
}

#[test]
fn a_file_that_is_no_client_says_why() {
    covers!(UI: "CON-129", "SEC-128");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Sign in with a Google account");
    let key = key_file(ACCOUNT, 1);
    pick(&rig, &mut stage, "Choose the client file", "a.json", &key);
    assert_says(
        &mut stage,
        "it is a service account key, not an OAuth client",
    );
    assert!(!everything(&mut stage).contains("PRIVATE KEY"));
}

#[test]
fn declining_an_account_keeps_nothing() {
    covers!(UI: "CON-132");
    let rig = Rig::open();
    let mut stage = to_decision(&rig, tall());
    press(&rig, &mut stage, "Don't keep");
    assert_says(&mut stage, "Nothing was kept.");
    assert!(rig.accounts().is_empty());
}

#[test]
fn each_end_of_the_browser_step_has_its_words_and_can_be_tried_again() {
    covers!(UI: "UX-160", "CON-080");
    for (browsing, words) in [
        (Browsing::Refuses, "You did not allow access"),
        (Browsing::NotOpened, "The browser could not be opened"),
    ] {
        let rig = Rig::open();
        rig.browser.browse(browsing);
        let mut stage = to_decision(&rig, tall());
        assert_says(&mut stage, words);
        assert!(rig.accounts().is_empty());
        rig.browser.browse(Browsing::Answers);
        press(&rig, &mut stage, "Sign in again");
        press(&rig, &mut stage, "Continue in your browser");
        assert!(has(&mut stage, "Keep this account"), "{browsing:?}");
    }
    let rig = Rig::open();
    rig.browser.browse(Browsing::Silent);
    let mut stage = to_decision(&rig, tall());
    assert_says(&mut stage, "Waiting for your answer in the browser");
    press(&rig, &mut stage, "Stop waiting");
    assert_says(&mut stage, "The sign-in was cancelled.");
    rig.settle(&mut stage);
    assert_eq!(rig.browser.listeners_open(), 0);
}

#[test]
fn a_saved_client_is_chosen_and_one_not_in_use_is_removed_after_a_question() {
    covers!(UI: "CON-133");
    let rig = Rig::open();
    rig.save_client();
    let mut stage = open(&rig, tall(), "Sign in with a Google account");
    assert_says(&mut stage, "Choose the OAuth client to sign in with.");
    press(&rig, &mut stage, "Add another client");
    press(&rig, &mut stage, "Back to the clients");
    press(&rig, &mut stage, "Remove this client");
    assert_says(&mut stage, "Its secret is destroyed.");
    press(&rig, &mut stage, "Keep the client");
    press(&rig, &mut stage, "Remove this client");
    press(&rig, &mut stage, "Remove the client");
    assert_says(&mut stage, "FireCraft has no OAuth client of its own");

    let rig = Rig::open();
    rig.sign_in();
    let mut stage = open(&rig, tall(), "Sign in with a Google account");
    assert!(!enabled(&mut stage, "Remove this client"));
    assert_says(&mut stage, &format!("is used by {ADDRESS}"));
}

#[test]
fn an_account_that_ended_signs_in_again_from_home() {
    covers!(UI: "CON-130");
    let rig = Rig::open();
    rig.sign_in();
    rig.network.answer(Answer::RefuseTokens);
    rig.clock.advance(std::time::Duration::from_secs(7_200));
    let mut stage = rig.mount(tall());
    let row = stage.tree().starting("Button", ADDRESS);
    stage.click(&row);
    rig.settle(&mut stage);
    rig.network.answer(Answer::Reachable);
    press(&rig, &mut stage, "Sign in again");
    assert_says(
        &mut stage,
        "is signed in again; its connections use the new grant.",
    );
    press(&rig, &mut stage, "Done");
    assert_closed(&mut stage);
}

/// The Google Cloud CLI up to the account it names.
pub fn to_account(rig: &Rig, setup: Setup) -> Stage<AppView> {
    rig.with_gcloud(true);
    let mut stage = open(rig, setup, "Use the Google Cloud CLI sign-in");
    press(rig, &mut stage, "Run this program");
    stage
}

/// Of CON-024, that the projects are listed and one is added; searching and paging are not here.
#[test]
fn the_google_cloud_cli_runs_only_once_confirmed_and_its_account_is_kept_with_a_project() {
    covers!(UI: "CON-020", "CON-024", "CON-125", "SEC-126");
    let rig = Rig::open();
    rig.with_gcloud(true);
    let mut stage = open(&rig, tall(), "Use the Google Cloud CLI sign-in");
    assert_says(&mut stage, GCLOUD);
    assert!(
        rig.process.runs().is_empty(),
        "nothing runs before the answer"
    );
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    press(&rig, &mut stage, "Run this program");
    assert!(!rig.process.runs().is_empty());
    assert_says(&mut stage, ADDRESS);
    assert!(!enabled(&mut stage, "Keep and test"));
    press(&rig, &mut stage, "List the account's projects");
    choose(&rig, &mut stage, PROJECT);
    choose(&rig, &mut stage, "Development");
    press(&rig, &mut stage, "Keep and test");
    assert_says(&mut stage, "Connection saved: demo-project.");
    press(&rig, &mut stage, "Done");
    assert_opened(&mut stage, "demo-project");
    assert_eq!(rig.connections()[0].method, MethodName::Gcloud);
}

#[test]
fn an_unknown_project_goes_back_to_the_account_and_declining_keeps_nothing() {
    covers!(UI: "CON-020");
    let rig = Rig::open();
    let mut stage = to_account(&rig, tall());
    paste(&rig, &mut stage, "Project ID", "nobody-knows");
    choose(&rig, &mut stage, "Development");
    press(&rig, &mut stage, "Keep and test");
    assert_says(&mut stage, "does not know the project nobody-knows");
    press(&rig, &mut stage, "Decline");
    assert_says(&mut stage, "Nothing was kept.");
    assert!(rig.connections().is_empty());
    press(&rig, &mut stage, "Start again");
    assert!(has(&mut stage, "Run this program"));
}

#[test]
fn a_google_cloud_cli_that_is_not_there_says_so_and_another_path_can_be_typed() {
    covers!(UI: "CON-022", "CON-125");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Use the Google Cloud CLI sign-in");
    assert_says(&mut stage, "The Google Cloud CLI was not found");
    assert!(!enabled(&mut stage, "Use this location"));
    rig.with_gcloud(true);
    paste(&rig, &mut stage, "Another location", GCLOUD);
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Run this program"));
    assert!(rig.process.runs().is_empty());
}

/// Leaves only the Firestore emulator chosen.
pub fn only_firestore(rig: &Rig, stage: &mut Stage<AppView>) {
    for service in ["Authentication", "Realtime Database", "Cloud Storage"] {
        rig.click(stage, "CheckBox", service);
    }
}

#[test]
fn an_emulator_is_added_as_local_whether_it_runs_or_not() {
    covers!(UI: "CON-031", "CON-034", "CON-120", "SEC-051");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Connect to the emulators");
    assert!(says(&mut stage, "Cloud Firestore address"));
    only_firestore(&rig, &mut stage);
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "Type the project ID: neither");
    assert!(rig.connections().is_empty());
    paste(&rig, &mut stage, "Project ID", PROJECT);
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "It is tagged Local.");
    assert_says(&mut stage, "the emulator is not running");
    press(&rig, &mut stage, "Done");
    assert_opened(&mut stage, "demo-project");
    assert_eq!(rig.connections()[0].environment, Tag::Local);
}

#[test]
fn an_address_is_judged_as_it_is_typed_and_another_computer_is_warned_of() {
    covers!(UI: "CON-035", "SEC-022");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Connect to the emulators");
    only_firestore(&rig, &mut stage);
    paste(&rig, &mut stage, "Project ID", PROJECT);
    paste(
        &rig,
        &mut stage,
        "Cloud Firestore address",
        "not an address",
    );
    assert_says(&mut stage, "The address of Cloud Firestore cannot be used");
    paste(&rig, &mut stage, "Cloud Firestore address", "10.0.0.5:8080");
    assert_says(&mut stage, "Not encrypted: requests to");
    rig.network.forget_sent();
    press(&rig, &mut stage, ADD);
    assert!(rig.connections().is_empty(), "the warning comes first");
    press(&rig, &mut stage, "Back");
    press(&rig, &mut stage, ADD);
    press(&rig, &mut stage, "Add without encryption");
    assert_eq!(rig.connections().len(), 1);
}

/// What is asked and trusted while looking for emulators is proven in the engine; here, that what
/// was found is offered.
#[test]
fn a_found_emulator_on_home_opens_the_method_prefilled() {
    covers!(UI: "CON-123", "CON-030");
    let rig = Rig::open();
    rig.network.emulator_runs("127.0.0.1:8080", true);
    let mut stage = open(&rig, tall(), "Connect to the emulators");
    rig.press(&mut stage, "escape");
    let add = stage.tree().starting("Button", "Add Cloud Firestore at");
    stage.click(&add);
    rig.settle(&mut stage);
    assert_says(&mut stage, "The emulators run for the project");
    press(&rig, &mut stage, ADD);
    assert_says(
        &mut stage,
        "Connection saved: demo-project. It is tagged Local.",
    );
}

/// Of the row, that emulators are looked for when the user asks and never continuously.
#[test]
fn drawing_a_step_sends_nothing() {
    covers!(UI: "CON-030");
    for (name, step) in STEPS {
        let rig = Rig::open();
        let mut stage = step(&rig, tall());
        rig.network.forget_sent();
        let runs = rig.process.runs().len();
        for _ in 0..3 {
            stage.change(|_, _, cx| cx.notify());
            rig.settle(&mut stage);
        }
        assert_eq!(rig.network.sent(), Vec::<String>::new(), "{name}");
        assert_eq!(rig.process.runs().len(), runs, "{name}");
    }
}

type Step = fn(&Rig, Setup) -> Stage<AppView>;

/// Every step, as a new rig reaches it.
const STEPS: &[(&str, Step)] = &[
    ("methods", |rig, setup| {
        rig.with_gcloud(true);
        open(rig, setup, "")
    }),
    ("key", |rig, setup| {
        open(rig, setup, "Use a service account key")
    }),
    ("key-refused", |rig, setup| {
        let mut stage = open(rig, setup, "Use a service account key");
        pick(rig, &mut stage, "Choose a key file", "bad.json", "{");
        stage
    }),
    ("key-details", |rig, setup| {
        let mut stage = open(rig, setup, "Use a service account key");
        paste(rig, &mut stage, "Key file text", &key_file(ACCOUNT, 1));
        press(rig, &mut stage, "Use the pasted key");
        choose(rig, &mut stage, "Production");
        stage
    }),
    ("saved", |rig, setup| {
        let mut stage = with_key(rig, setup);
        choose(rig, &mut stage, "Production");
        press(rig, &mut stage, ADD);
        stage
    }),
    ("refused", |rig, setup| {
        rig.network.answer(Answer::Refused);
        let mut stage = with_key(rig, setup);
        choose(rig, &mut stage, "Staging");
        press(rig, &mut stage, ADD);
        stage
    }),
    ("token", with_token),
    ("project-unknown", |rig, setup| {
        let mut stage = with_token(rig, setup);
        paste(rig, &mut stage, "Project ID", "nobody-knows");
        choose(rig, &mut stage, "Development");
        press(rig, &mut stage, ADD);
        stage
    }),
    ("replace", |rig, setup| {
        let _ = rig.add_key("Shop", Tag::Staging, PROJECT);
        let mut stage = rig.mount(setup);
        offer(rig, &mut stage, "Shop", REPLACE);
        let next = key_file_in(OTHER_ACCOUNT, 7, PROJECT);
        pick(rig, &mut stage, "Choose a key file", "next.json", &next);
        stage
    }),
    ("client", |rig, setup| {
        open(rig, setup, "Sign in with a Google account")
    }),
    ("clients", |rig, setup| {
        rig.sign_in();
        open(rig, setup, "Sign in with a Google account")
    }),
    ("client-review", |rig, setup| {
        let mut stage = open(rig, setup, "Sign in with a Google account");
        pick(
            rig,
            &mut stage,
            "Choose the client file",
            "client.json",
            &client_file(),
        );
        stage
    }),
    ("services", to_services),
    ("waiting", |rig, setup| {
        rig.browser.browse(Browsing::Silent);
        to_decision(rig, setup)
    }),
    ("decision", to_decision),
    ("location", |rig, setup| {
        rig.with_gcloud(true);
        open(rig, setup, "Use the Google Cloud CLI sign-in")
    }),
    ("account", |rig, setup| {
        let mut stage = to_account(rig, setup);
        press(rig, &mut stage, "List the account's projects");
        stage
    }),
    ("emulators", |rig, setup| {
        rig.network.emulator_runs("127.0.0.1:8080", true);
        open(rig, setup, "Connect to the emulators")
    }),
    ("emulators-open", |rig, setup| {
        let mut stage = open(rig, setup, "Connect to the emulators");
        only_firestore(rig, &mut stage);
        paste(rig, &mut stage, "Project ID", PROJECT);
        paste(rig, &mut stage, "Cloud Firestore address", "10.0.0.5:8080");
        press(rig, &mut stage, ADD);
        stage
    }),
];

/// Reaches each step once, in a tall window as wide as `first` and with its pointer, and sees it
/// as each of `setups`.
fn each_step(
    first: Setup,
    setups: &[Setup],
    mut check: impl FnMut(&str, Setup, &mut Stage<AppView>),
) {
    for (name, step) in STEPS {
        let rig = Rig::open();
        let mut stage = step(
            &rig,
            Setup {
                height: 3_000.0,
                ..first
            },
        );
        for setup in setups {
            rig.adapt(&mut stage, *setup);
            check(name, *setup, &mut stage);
        }
    }
}

#[test]
fn every_step_speaks_and_every_target_is_large_enough() {
    covers!(UI: "UX-044");
    // Reached in the narrowest window with a finger, and below in the widest.
    let first = window(WIDTHS[0], 900.0).pointer(Pointer::Coarse);
    let setups = windows(&[Pointer::Fine, Pointer::Coarse]);
    each_step(first, &setups, is_sound);
}

#[test]
fn the_keyboard_walks_every_step_round_and_back() {
    covers!(UI: "UX-121");
    let first = window(WIDTHS[3], 900.0);
    let setups = windows(&[Pointer::Fine]);
    each_step(first, &setups, |name, setup, stage| {
        is_walked(name, setup.width, stage);
    });
}

#[test]
fn pictures() {
    covers!(UI: "UX-046");
    let first = window(1_280.0, 900.0);
    each_step(first, &everywhere(), |name, setup, stage| {
        if name == "methods" || is_brief(setup) {
            picture(stage, &format!("add-{name}"), setup, is_brief(setup));
        }
    });
}
