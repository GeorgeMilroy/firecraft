//! How the connection in front stands, wherever that is said: the banner over its tabs, the status
//! bar, its overview; and what is done to a database in its list, and to its key in the browser.

use std::time::Duration;

use firecraft_engine::commands::connections::{
    AddResource, AddResourceParams, Duplicate, DuplicateParams, SetReadOnlyMark,
    SetReadOnlyMarkParams,
};
use firecraft_engine::connections::view::{ConnectionView, ResourceKindName, Tag};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Mode;
use firecraft_ports::PlatformKind;
use firecraft_ports::fakes::FakeFileSource;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::Stage;
use gpui::Keystroke;
use serde_json::json;

use crate::elsewhere::{changed, turned};
use crate::firestore::{browse, collection, stocked};
use crate::pictures::{first, furnished, pictures};
use crate::rig::key::key_file;
use crate::rig::network::Answer;
use crate::rig::{PROJECT, Rig, Saved, window};
use crate::say::{assert_says, enabled, everything, fill, has, says};
use crate::vault::{PASS, protected, unlock, web};

pub fn shop(rig: &Rig) -> ConnectionView {
    let mut listed = rig.connections().into_iter();
    listed.find(|view| view.name == "Shop, live").unwrap()
}

/// Whether the database `id` of the shop is marked and whether it was added, as saved.
fn kept(rig: &Rig, id: &str) -> (bool, bool) {
    let shop = shop(rig);
    let one = shop.resources.iter().find(|one| one.name == id);
    one.map_or((false, false), |one| (one.read_only, one.added_by_hand))
}

fn mark(rig: &Rig, id: &str) {
    let params = SetReadOnlyMarkParams {
        connection: shop(rig).id,
        kind: ResourceKindName::FirestoreDatabase,
        name: id.to_owned(),
        read_only: true,
    };
    rig.call_elsewhere::<SetReadOnlyMark>(params, "").unwrap();
}

/// Opens what can be done to the database `id` from the list of databases.
fn more(rig: &Rig, stage: &mut Stage<AppView>, id: &str) {
    rig.press(stage, "secondary-shift-p");
    fill(rig, stage, "Database ID", id);
    rig.click(stage, "Button", &format!("More for {id}"));
}

#[test]
fn a_database_is_marked_read_only_at_once_and_unmarked_only_when_confirmed() {
    covers!(UI: "SEC-110", "SEC-131");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.network.forget_sent();

    more(&rig, &mut stage, "reports");
    rig.click(&mut stage, "MenuItem", "Mark as read-only");
    assert_eq!(kept(&rig, "reports"), (true, false));
    assert_says(&mut stage, "reports is read-only now");

    more(&rig, &mut stage, "reports");
    rig.click(&mut stage, "MenuItem", "Remove the read-only mark…");
    assert!(has(
        &mut stage,
        "Dialog",
        "Remove the read-only mark of reports?"
    ));
    assert_says(&mut stage, "Read-only mark: On to Off");
    pictures(&rig, &mut stage, "database-unmark", true);
    rig.adapt(&mut stage, first());
    // The safe answer has the focus, and leaving changes nothing.
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    rig.press(&mut stage, "escape");
    assert_eq!(kept(&rig, "reports"), (true, false));

    // The same from the tab of the database.
    rig.press(&mut stage, "secondary-shift-p");
    let row = stage.tree().starting("Button", "reports, ");
    stage.click(&row);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Remove the read-only mark…");
    rig.click(&mut stage, "Button", "Remove the mark");
    assert_eq!(kept(&rig, "reports"), (false, false));
    assert_says(&mut stage, "reports has no read-only mark any more.");
    assert!(has(&mut stage, "Button", "Mark as read-only"));
}

#[test]
fn what_succeeded_is_said_where_and_as_long_as_the_settings_say() {
    covers!(UI: "UX-353");
    let rig = stocked();
    rig.set("interface.toast_position", "top_left");
    rig.set("interface.toast_seconds", 30);
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    let said = "reports is read-only now";
    more(&rig, &mut stage, "reports");
    rig.click(&mut stage, "MenuItem", "Mark as read-only");
    stage.advance(Duration::from_secs(20));
    let tree = stage.tree();
    let toast = tree.nodes.iter().find(|node| node.name.contains(said));
    let bounds = toast.and_then(|node| node.bounds).expect("it stays");
    assert!(bounds[0] < 640.0 && bounds[1] < 400.0, "{bounds:?}");
    stage.advance(Duration::from_secs(12));
    assert!(!says(&mut stage, said));

    // Turned off, only what failed is said.
    rig.set("interface.success_toasts", false);
    more(&rig, &mut stage, "(default)");
    rig.click(&mut stage, "MenuItem", "Mark as read-only");
    assert_eq!(kept(&rig, "(default)"), (true, false));
    assert!(!says(&mut stage, "(default) is read-only now"));
}

#[test]
fn a_database_added_by_hand_is_taken_off_the_list_and_asks_when_it_is_marked() {
    covers!(UI: "CON-042", "CON-104");
    let rig = stocked();
    for id in ["archive-x", "archive-y"] {
        let params = AddResourceParams {
            connection: shop(&rig).id,
            kind: ResourceKindName::FirestoreDatabase,
            name: id.to_owned(),
        };
        rig.call::<AddResource>(params).unwrap();
    }
    mark(&rig, "archive-y");
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    // Only what was added by hand can be taken off.
    more(&rig, &mut stage, "reports");
    assert!(!has(&mut stage, "MenuItem", "Take off the list"));
    rig.press(&mut stage, "escape");

    more(&rig, &mut stage, "archive-x");
    rig.click(&mut stage, "MenuItem", "Take off the list");
    assert_eq!(kept(&rig, "archive-x"), (false, false));
    assert!(!has(&mut stage, "Dialog", "Take archive-x off the list?"));

    more(&rig, &mut stage, "archive-y");
    rig.click(&mut stage, "MenuItem", "Take off the list");
    assert_eq!(kept(&rig, "archive-y"), (true, true), "it asks first");
    assert_says(&mut stage, "Its read-only mark goes with it");
    rig.click(&mut stage, "Button", "Take off the list");
    assert_eq!(kept(&rig, "archive-y"), (false, false));
    rig.press(&mut stage, "secondary-shift-p");
    let tree = stage.tree();
    let listed: Vec<&str> = tree.all("Button").map(|node| node.name.as_str()).collect();
    assert!(listed.iter().any(|name| name.starts_with("reports, ")));
    assert!(
        !listed.iter().any(|name| name.contains("archive-")),
        "{listed:?}"
    );
}

#[test]
fn a_project_without_a_database_says_so_and_offers_the_page_and_another_listing() {
    covers!(UI: "CON-115", "CON-111");
    // The project answers with an empty list.
    let rig = furnished();
    let opened = rig.browser.opened().len();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-shift-p");
    assert_says(&mut stage, "The project has no Firestore database yet.");
    let page = format!("https://console.firebase.google.com/project/{PROJECT}/firestore");
    assert_says(&mut stage, &page);
    pictures(&rig, &mut stage, "databases-none", true);
    rig.adapt(&mut stage, first());
    // A tab of it says the same, with what to do.
    rig.press(&mut stage, "enter");
    if has(&mut stage, "Dialog", "Databases") {
        rig.click(&mut stage, "Button", "Open");
    }
    assert!(has(&mut stage, "Heading", "No Firestore database"));
    pictures(&rig, &mut stage, "database-none", false);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Copy the address");
    assert!(stage.clipboard().unwrap().starts_with(&page));
    assert_eq!(rig.browser.opened().len(), opened, "nothing is opened");

    // Once there is one, listing again shows it.
    rig.network.firestore(crate::firestore::shop);
    rig.click(&mut stage, "Button", "List the databases again");
    assert!(!has(&mut stage, "Heading", "No Firestore database"));
}

#[test]
fn a_failed_credential_and_no_network_stay_said_over_the_tabs_with_the_next_step() {
    covers!(UI: "UX-006");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.answer(Answer::Unreachable);
    rig.click(&mut stage, "Button", "Test connection");
    assert_says(&mut stage, "Nothing answered: no service could be reached");
    assert_says(&mut stage, "a network that requires a proxy");
    pictures(&rig, &mut stage, "tab-offline", true);
    rig.adapt(&mut stage, first());
    rig.network.answer(Answer::Reachable);
    rig.click(&mut stage, "Button", "Test again");
    assert!(!says(&mut stage, "Nothing answered"));

    rig.network.answer(Answer::RefuseTokens);
    rig.click(&mut stage, "Button", "Test connection");
    pictures(&rig, &mut stage, "tab-credential", true);
}

#[test]
fn a_restored_tab_whose_credential_is_gone_says_so_with_its_next_step() {
    covers!(UI: "UX-006", "UX-024");
    let rig = furnished();
    rig.network.firestore(crate::firestore::shop);
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, staging");
    rig.click(&mut stage, "TreeItem", "(default)");
    rig.click(&mut stage, "TreeItem", "users");
    rig.settle(&mut stage);
    drop(stage);
    // A pasted token is not kept over a restart.
    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    let mut stage = again.mount(first());
    assert_says(&mut stage, "Not loaded");
    assert!(enabled(&mut stage, "Paste token"));
    assert_eq!(again.network.ever_sent(), Vec::<String>::new());
    again.click(&mut stage, "Button", "Paste token");
    assert!(stage.tree().all("Dialog").next().is_some());
    assert_eq!(again.network.ever_sent(), Vec::<String>::new());
}

#[test]
fn compact_lists_the_rest_of_the_status_bar_under_one_button() {
    covers!(UI: "UX-005", "FS-172");
    let rig = stocked();
    let compact = window(360.0, 760.0);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    assert!(!has(&mut stage, "Button", "Status"));
    assert!(!says(&mut stage, "Security Rules are not applied"));
    rig.adapt(&mut stage, compact);
    assert!(!has(&mut stage, "Button", "Test connection"));
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Status");
    assert_says(&mut stage, "from the database (default) in this session");
    assert!(!says(&mut stage, "Security Rules"));
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    rig.click(&mut stage, "MenuItem", "Test connection");
    assert!(!rig.network.sent().is_empty());

    // An emulator applies no rules, which the bar says, and the list where it has no room.
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "On this machine");
    assert_says(&mut stage, "Security Rules are not applied");
    rig.adapt(&mut stage, compact.mode(Mode::Dark));
    assert!(!says(&mut stage, "Security Rules are not applied"));
    rig.click(&mut stage, "Button", "Status");
    assert_says(&mut stage, "Security Rules are not applied");
    // A wider window has no such button.
    stage.matches("status-list-dark-360");
}

#[test]
fn a_refusal_in_the_overview_comes_with_its_command_and_its_page() {
    covers!(UI: "CON-103");
    let rig = furnished();
    let opened = rig.browser.opened().len();
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    rig.open_project(&mut stage, "Shop, live");
    let refuse = |mood| {
        rig.network.firestore(|documents| {
            documents.mood = mood;
            documents.listing = mood;
        });
    };
    refuse(Mood::Disabled);
    rig.click(&mut stage, "Button", "Test again");
    assert_says(
        &mut stage,
        "gcloud services enable firestore.googleapis.com",
    );
    refuse(Mood::Refuses);
    rig.click(&mut stage, "Button", "Test again");
    assert_says(&mut stage, "Missing permission: ");
    assert_says(&mut stage, "FireCraft never runs it for you");
    assert_says(&mut stage, "gcloud projects add-iam-policy-binding");
    rig.click(&mut stage, "Button", "Copy the command");
    assert!(stage.clipboard().unwrap().starts_with("gcloud "));
    pictures(&rig, &mut stage, "overview-remedy", true);
    assert_eq!(rig.browser.opened().len(), opened);
}

#[test]
fn the_emulators_are_asked_again_when_the_user_comes_back_to_them() {
    covers!(UI: "CON-034");
    let rig = stocked();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "On this machine");
    assert_says(&mut stage, "Stopped");
    rig.click(&mut stage, "Button", "Home");
    rig.network.emulator_runs("127.0.0.1:8080", false);
    rig.network.forget_sent();
    rig.click(&mut stage, "Tab", "On this machine");
    assert!(!rig.network.sent().is_empty(), "it asked again");
    assert_says(&mut stage, "Running");
    // Going from one tab of it to another asks nothing.
    rig.network.forget_sent();
    rig.click(&mut stage, "Tab", "On this machine");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    // A connection to Google is asked nothing.
    rig.click(&mut stage, "Button", "Home");
    rig.open_project(&mut stage, "Shop, live");
    rig.click(&mut stage, "Button", "Home");
    rig.network.forget_sent();
    rig.click(&mut stage, "Tab", "Shop, live");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

/// Where the first start was left.
fn begun(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    if has(&mut stage, "Button", "Skip") {
        rig.click(&mut stage, "Button", "Skip");
    }
    stage
}

#[test]
fn the_browser_always_shows_whether_its_saved_data_is_protected() {
    covers!(UI: "SEC-129", "UX-005");
    let rig = web(&Saved::in_browser());
    let mut stage = begun(&rig);
    let name = "No passphrase protects the data saved in this browser";
    assert!(has(&mut stage, "Button", name));
    pictures(&rig, &mut stage, "vault-state", true);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", name);
    assert!(has(&mut stage, "Button", "Set a passphrase"));

    let rig = web(&protected());
    let mut stage = rig.mount(first());
    unlock(&rig, &mut stage, PASS);
    let state = stage.tree().starting("Button", "Unlocked");
    assert!(state.name.starts_with("Unlocked with your passphrase"));
    let rig = web(&protected());
    let mut stage = rig.mount(first());
    rig.click(&mut stage, "Button", "Continue without saved data");
    let state = stage.tree().starting("Button", "Locked");
    assert!(state.name.starts_with("Locked: "));

    // A desktop has no such state.
    let mut stage = furnished().mount(first());
    assert!(!says(&mut stage, "saved in this browser"));
}

#[test]
fn a_browser_without_a_network_says_what_works_and_not_to_reload() {
    covers!(UI: "UX-006");
    let rig = web(&Saved::in_browser());
    let mut stage = begun(&rig);
    let offline = "Do not reload this page";
    assert!(!says(&mut stage, offline));
    stage.change(|view, _, cx| view.set_offline(true, cx));
    assert_says(&mut stage, offline);
    pictures(&rig, &mut stage, "browser-offline", true);
    rig.adapt(&mut stage, first());
    stage.change(|view, _, cx| view.set_offline(false, cx));
    assert!(!says(&mut stage, offline));

    // A desktop loads nothing, and is not told.
    let rig = furnished();
    let mut stage = rig.mount(first());
    stage.change(|view, _, cx| view.set_offline(true, cx));
    assert!(!says(&mut stage, offline));
}

const OTHER_ACCOUNT: &str = "another@demo-project.iam.gserviceaccount.com";

/// A browser with a passphrase, and the overview of a connection with a key.
pub fn with_key() -> (Rig, Stage<AppView>) {
    let rig = web(&protected());
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    unlock(&rig, &mut stage, PASS);
    rig.add_key("Shop, live", Tag::Production, PROJECT);
    rig.settle(&mut stage);
    if has(&mut stage, "Button", "Skip") {
        rig.click(&mut stage, "Button", "Skip");
    }
    rig.open_project(&mut stage, "Shop, live");
    (rig, stage)
}

/// Pastes the text of a key file into its field.
fn paste(rig: &Rig, stage: &mut Stage<AppView>, key: &str) {
    fill(rig, stage, "Text of the key file", "");
    stage.set_clipboard(key);
    stage.press("secondary-v");
    rig.settle(stage);
}

const SAVE: &str = "Save on this device…";
const FOR_NOW: &str = "The key is kept for this session only.";

#[test]
fn a_key_is_saved_in_the_browser_only_when_it_is_given_again_with_the_passphrase() {
    covers!(UI: "SEC-076", "SEC-078");
    let (rig, mut stage) = with_key();
    assert_says(&mut stage, "The key is kept for this session only.");
    rig.click(&mut stage, "Button", SAVE);
    assert!(!enabled(&mut stage, "Choose the file and save"));
    pictures(&rig, &mut stage, "save-key", false);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));

    // Nothing of what is typed is told, drawn or kept, also when it is refused.
    let account = shop(&rig).principal.unwrap().details;
    let key = key_file(&account, 1);
    let other = key_file(OTHER_ACCOUNT, 2);
    let hidden = |stage: &mut Stage<AppView>| {
        let all = everything(stage);
        assert!(!all.contains("PRIVATE KEY") && !all.contains(PASS), "{all}");
    };
    for (key, passphrase, said) in [
        (&other, PASS, "the key of another service account"),
        (
            &key,
            "synthetic passphrase two",
            "That is not the passphrase.",
        ),
        (&"{}".to_owned(), PASS, "was not used"),
    ] {
        paste(&rig, &mut stage, key);
        fill(&rig, &mut stage, "Passphrase", passphrase);
        hidden(&mut stage);
        rig.click(&mut stage, "Button", "Save the key");
        rig.derive(&mut stage);
        assert_says(&mut stage, said);
        // The fields are empty again.
        assert!(!enabled(&mut stage, "Choose the file and save"));
        hidden(&mut stage);
    }
    paste(&rig, &mut stage, &key);
    fill(&rig, &mut stage, "Passphrase", PASS);
    rig.click(&mut stage, "Button", "Save the key");
    rig.derive(&mut stage);
    assert_says(&mut stage, "The key of Shop, live is saved in this browser");
    assert_says(
        &mut stage,
        "The key is saved in this browser, protected by your passphrase.",
    );
    assert!(!has(&mut stage, "Button", SAVE));
    hidden(&mut stage);
}

/// The question names the connection as it is called now, also when another window renames it
/// while it is asked (SEC-128, SEC-076).
#[test]
fn the_question_about_a_key_names_the_connection_as_it_is_called_now() {
    covers!(UI: "SEC-128", "SEC-076");
    let (rig, mut stage) = with_key();
    rig.click(&mut stage, "Button", SAVE);
    let title = |name: &str| format!("Save the key of {name} on this device?");
    assert!(has(&mut stage, "Dialog", &title("Shop, live")));
    changed(&rig, "Shop, live", &json!({ "name": "Shop, \u{5d0}" }));
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Dialog", &title("Shop, \u{5d0}")));
    assert!(!has(&mut stage, "Dialog", &title("Shop, live")));
}

/// Removing the passphrase names the connections whose credentials go with it, with how many more
/// there are when their names are long (SEC-128, SEC-129).
#[test]
fn the_credentials_that_go_with_the_passphrase_are_named_in_a_bounded_list() {
    covers!(UI: "SEC-128", "SEC-129");
    let (rig, mut stage) = with_key();
    saving(&rig, &mut stage, PASS);
    rig.derive(&mut stage);
    let of = shop(&rig).id;
    for letter in ["a", "b", "c", "d", "e"] {
        rig.call::<Duplicate>(DuplicateParams {
            connection: of.clone(),
            name: Some(letter.repeat(200)),
            read_only: None,
            environment: None,
        })
        .unwrap();
    }
    rig.adapt(&mut stage, window(1_280.0, 3_000.0));
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Data");
    rig.click(&mut stage, "Button", "Remove passphrase");
    assert_says(&mut stage, "Their credentials are deleted");
    assert_says(&mut stage, " and 4 more");
    let tree = stage.tree();
    let longest = tree.nodes.iter().map(|node| node.name.chars().count());
    assert!(longest.max() < Some(1_000));
}

#[test]
fn a_key_file_is_chosen_after_the_passphrase_and_choosing_none_saves_nothing() {
    covers!(UI: "SEC-076");
    let (rig, mut stage) = with_key();
    let account = shop(&rig).principal.unwrap().details;
    rig.click(&mut stage, "Button", SAVE);
    fill(&rig, &mut stage, "Passphrase", PASS);
    rig.click(&mut stage, "Button", "Choose the file and save");
    rig.derive(&mut stage);
    assert_says(&mut stage, "No key file was chosen.");
    rig.picker.choose_files(vec![FakeFileSource::new(
        "key.json",
        key_file(&account, 1).into_bytes(),
    )]);
    fill(&rig, &mut stage, "Passphrase", PASS);
    rig.click(&mut stage, "Button", "Choose the file and save");
    rig.derive(&mut stage);
    assert_says(&mut stage, "The key of Shop, live is saved in this browser");
}

#[test]
fn a_key_that_is_added_is_saved_after_it_was_asked_for_again() {
    covers!(UI: "SEC-076");
    let rig = web(&protected());
    let mut stage = rig.mount(window(1_280.0, 3_000.0));
    unlock(&rig, &mut stage, PASS);
    if has(&mut stage, "Button", "Skip") {
        rig.click(&mut stage, "Button", "Skip");
    }
    rig.click(&mut stage, "Button", "Add project");
    rig.click(&mut stage, "Button", "Use a service account key");
    let key = key_file(OTHER_ACCOUNT, 2);
    let chosen = FakeFileSource::new("key.json", key.clone().into_bytes());
    rig.picker.choose_files(vec![chosen]);
    rig.click(&mut stage, "Button", "Choose a key file");
    let ticked = stage.node("CheckBox", "Save on this device");
    assert!(!ticked.disabled && !ticked.name.contains("needs a passphrase"));
    rig.click(&mut stage, "CheckBox", "Save on this device");
    assert_says(&mut stage, "asks for the key and your passphrase once");
    rig.click(&mut stage, "RadioButton", "Staging");
    rig.click(&mut stage, "Button", "Add and test");
    rig.click(&mut stage, "Button", "Done");
    // The connection is there, and nothing of the key is saved before it is given again.
    assert_eq!(rig.connections().len(), 1);
    assert!(!enabled(&mut stage, "Choose the file and save"));
    paste(&rig, &mut stage, &key);
    fill(&rig, &mut stage, "Passphrase", PASS);
    rig.click(&mut stage, "Button", "Save the key");
    rig.derive(&mut stage);
    assert_says(&mut stage, "is saved in this browser");
}

#[test]
fn without_a_passphrase_no_key_can_be_saved_and_the_reason_is_said() {
    covers!(UI: "SEC-076");
    let rig = web(&Saved::in_browser());
    let mut stage = begun(&rig);
    rig.add_key("Shop, live", Tag::Production, PROJECT);
    rig.settle(&mut stage);
    rig.open_project(&mut stage, "Shop, live");
    let save = stage.node("Button", SAVE);
    assert!(save.disabled);
    assert!(
        save.description.contains("Set one in Settings, Data."),
        "{}",
        save.description
    );
    // A desktop keeps keys in its own way.
    let rig = furnished();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, live");
    assert!(!has(&mut stage, "Button", SAVE));
}

/// Asks to save the key with everything typed, and leaves the work at the pause before the key
/// is derived.
fn saving(rig: &Rig, stage: &mut Stage<AppView>, passphrase: &str) {
    let account = shop(rig).principal.unwrap().details;
    rig.click(stage, "Button", SAVE);
    paste(rig, stage, &key_file(&account, 1));
    fill(rig, stage, "Passphrase", passphrase);
    rig.click(stage, "Button", "Save the key");
    assert_says(stage, "Saving the key");
}

#[test]
fn a_replaced_key_is_no_longer_said_to_be_saved_and_can_be_saved_again() {
    covers!(UI: "SEC-076", "CON-101");
    let (rig, mut stage) = with_key();
    saving(&rig, &mut stage, PASS);
    rig.derive(&mut stage);
    assert!(!has(&mut stage, "Button", SAVE));
    rig.click(&mut stage, "Button", "Actions for Shop, live");
    rig.click(&mut stage, "MenuItem", "Replace credential");
    assert_says(&mut stage, "The key saved in this browser is deleted");
    let chosen = FakeFileSource::new("next.json", key_file(OTHER_ACCOUNT, 2).into_bytes());
    rig.picker.choose_files(vec![chosen]);
    rig.click(&mut stage, "Button", "Choose a key file");
    // So does the question about the key of another account.
    assert!(has(&mut stage, "Button", "Replace the credential"));
    assert_says(&mut stage, "The key saved in this browser is deleted");
    pictures(&rig, &mut stage, "replace-saved-key", false);
    rig.adapt(&mut stage, window(1_280.0, 3_000.0));
    rig.click(&mut stage, "Button", "Replace the credential");
    rig.click(&mut stage, "Button", "Done");
    assert_says(&mut stage, FOR_NOW);
    assert!(enabled(&mut stage, SAVE));
    assert!(!says(&mut stage, "protected by your passphrase."));
}

/// Whoever replaces a key that leaked is not told that it is gone while another connection keeps
/// it: not before, not in the question and not afterwards.
#[test]
fn a_key_that_another_connection_uses_is_said_to_stay_when_it_is_replaced() {
    covers!(UI: "SEC-076", "CON-101");
    let (rig, mut stage) = with_key();
    saving(&rig, &mut stage, PASS);
    rig.derive(&mut stage);
    rig.click(&mut stage, "Button", "Actions for Shop, live");
    rig.click(&mut stage, "MenuItem", "Duplicate");
    assert_eq!(rig.connections().len(), 2);
    rig.click(&mut stage, "Button", "Actions for Shop, live");
    rig.click(&mut stage, "MenuItem", "Replace credential");
    let stays = "The old key stays saved in this browser, because 1 other connection uses it.";
    let goes = |stage: &mut Stage<AppView>| {
        ["is deleted when", "was deleted from"].map(|it| says(stage, it))
    };
    assert_says(&mut stage, stays);
    assert_eq!(goes(&mut stage), [false; 2]);
    let chosen = FakeFileSource::new("next.json", key_file(OTHER_ACCOUNT, 2).into_bytes());
    rig.picker.choose_files(vec![chosen]);
    rig.click(&mut stage, "Button", "Choose a key file");
    assert!(has(&mut stage, "Button", "Replace the credential"));
    assert_says(&mut stage, stays);
    assert_eq!(goes(&mut stage), [false; 2]);
    pictures(&rig, &mut stage, "replace-shared-key", false);
    rig.adapt(&mut stage, window(1_280.0, 3_000.0));
    rig.click(&mut stage, "Button", "Replace the credential");
    assert_says(&mut stage, "uses the new credential");
    assert_says(&mut stage, stays);
    assert_eq!(goes(&mut stage), [false; 2]);
}

/// The other connection goes while the question is open: the key now goes with the replacement, so
/// the question is asked again and says so.
#[test]
fn a_replacement_is_asked_about_again_when_what_becomes_of_the_old_key_changed() {
    covers!(UI: "SEC-076", "CON-101");
    let (rig, mut stage) = with_key();
    saving(&rig, &mut stage, PASS);
    rig.derive(&mut stage);
    rig.click(&mut stage, "Button", "Actions for Shop, live");
    rig.click(&mut stage, "MenuItem", "Replace credential");
    let chosen = FakeFileSource::new("next.json", key_file(OTHER_ACCOUNT, 2).into_bytes());
    rig.picker.choose_files(vec![chosen]);
    rig.click(&mut stage, "Button", "Choose a key file");
    assert_says(&mut stage, "The key saved in this browser is deleted");
    let before = shop(&rig);
    rig.call::<Duplicate>(DuplicateParams {
        connection: before.id.clone(),
        name: None,
        read_only: None,
        environment: None,
    })
    .unwrap();
    rig.click(&mut stage, "Button", "Replace the credential");
    assert_eq!(shop(&rig).principal, before.principal, "it was replaced");
    assert_says(&mut stage, "The old key stays saved in this browser");
    rig.click(&mut stage, "Button", "Replace the credential");
    assert_ne!(shop(&rig).principal, before.principal);
}

/// The key is asked for of the connection as it led then.
#[test]
fn a_key_is_not_saved_for_another_project() {
    covers!(UI: "SEC-076", "LOC-041");
    for before_it_is_seen in [false, true] {
        let (rig, mut stage) = with_key();
        let account = shop(&rig).principal.unwrap().details;
        rig.click(&mut stage, "Button", SAVE);
        paste(&rig, &mut stage, &key_file(&account, 1));
        fill(&rig, &mut stage, "Passphrase", PASS);
        turned(&rig, "Shop, live");
        if before_it_is_seen {
            stage.click_on("Button", "Save the key");
        }
        rig.derive(&mut stage);
        assert!(!has(&mut stage, "Button", "Save the key"));
        assert_says(&mut stage, "leads elsewhere now");
        assert!(!says(&mut stage, "protected by your passphrase."));
    }
}

#[test]
fn cancel_stops_the_saving_of_a_key_before_anything_is_written() {
    covers!(UI: "SEC-076");
    for leave in ["Cancel", "escape"] {
        let (rig, mut stage) = with_key();
        saving(&rig, &mut stage, PASS);
        if leave == "Cancel" {
            rig.click(&mut stage, "Button", leave);
        } else {
            rig.press(&mut stage, leave);
        }
        rig.derive(&mut stage);
        assert!(stage.tree().all("Dialog").next().is_none(), "{leave}");
        assert_says(&mut stage, FOR_NOW);
        assert!(enabled(&mut stage, SAVE));
        assert!(!says(&mut stage, "is saved in this browser"));
    }
}

/// Escape is pressed when the engine has gone on already, and the window has not heard of it.
#[test]
fn a_cancel_that_comes_too_late_says_what_became_of_which_key() {
    covers!(UI: "SEC-076");
    for (passphrase, said) in [
        (PASS, "The key of Shop, live was already being written"),
        (
            "synthetic passphrase two",
            "The key of Shop, live was not saved. That is not the passphrase.",
        ),
    ] {
        let (rig, mut stage) = with_key();
        saving(&rig, &mut stage, passphrase);
        stage.change(|_, window, cx| {
            rig.clock.advance(Duration::from_millis(50));
            rig.spawner.run_until_stalled();
            window.defer(cx, |window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
            });
        });
        rig.derive(&mut stage);
        assert!(stage.tree().all("Dialog").next().is_none());
        assert_says(&mut stage, said);
    }
}

#[test]
fn the_wish_to_save_a_key_is_kept_when_the_result_is_left_with_escape() {
    covers!(UI: "SEC-076");
    let rig = web(&protected());
    let mut stage = rig.mount(window(1_280.0, 3_000.0));
    unlock(&rig, &mut stage, PASS);
    if has(&mut stage, "Button", "Skip") {
        rig.click(&mut stage, "Button", "Skip");
    }
    rig.click(&mut stage, "Button", "Add project");
    rig.click(&mut stage, "Button", "Use a service account key");
    let chosen = FakeFileSource::new("key.json", key_file(OTHER_ACCOUNT, 2).into_bytes());
    rig.picker.choose_files(vec![chosen]);
    rig.click(&mut stage, "Button", "Choose a key file");
    rig.click(&mut stage, "CheckBox", "Save on this device");
    rig.click(&mut stage, "RadioButton", "Staging");
    rig.click(&mut stage, "Button", "Add and test");
    rig.press(&mut stage, "escape");
    assert_eq!(rig.connections().len(), 1);
    assert!(has(&mut stage, "Button", "Choose the file and save"));
}

#[test]
fn compact_offers_no_empty_list_of_the_status() {
    covers!(UI: "UX-005");
    let rig = furnished();
    // A pasted token is not kept over a restart, so there is nothing to test either.
    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    let mut stage = again.mount(first());
    again.open_project(&mut stage, "Shop, staging");
    again.adapt(&mut stage, window(360.0, 760.0));
    assert!(!has(&mut stage, "Button", "Status"));
}

/// What was said a moment ago lies over no answer of a question that follows, and is said once
/// the question is answered; what went wrong is seen all the while.
#[test]
fn no_message_covers_the_answers_of_a_question() {
    covers!(UI: "UX-353", "SEC-131");
    let said = "reports is read-only now";
    for setup in [
        window(360.0, 640.0),
        window(800.0, 500.0),
        window(1_280.0, 400.0),
    ] {
        let rig = stocked();
        let mut stage = rig.mount(first());
        rig.open_project(&mut stage, "Shop, live");
        rig.click(&mut stage, "Button", "Open Firestore");
        more(&rig, &mut stage, "reports");
        rig.click(&mut stage, "MenuItem", "Mark as read-only");
        assert_says(&mut stage, said);
        more(&rig, &mut stage, "reports");
        rig.click(&mut stage, "MenuItem", "Remove the read-only mark…");
        rig.adapt(&mut stage, setup);
        let tree = stage.tree();
        let answers = ["Cancel", "Remove the mark"].map(|name| {
            let bounds = tree.get("Button", name).bounds;
            bounds.expect("an answer is drawn")
        });
        for node in &tree.nodes {
            let message = node.role == "Status" && node.name.contains("read-only now");
            let Some([left, top, right, bottom]) = node.bounds.filter(|_| message) else {
                continue;
            };
            for [x0, y0, x1, y1] in answers {
                let apart = right <= x0 || x1 <= left || bottom <= y0 || y1 <= top;
                assert!(apart, "{} covers an answer", node.name);
            }
        }
        rig.press(&mut stage, "escape");
        assert_says(&mut stage, said);
    }
}
