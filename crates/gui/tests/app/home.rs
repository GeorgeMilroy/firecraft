//! Home: what it lists, how it is searched, and what can be done with a connection and an
//! account.

use std::time::Duration;

use firecraft_engine::commands::activity::{List as Log, ListParams as LogParams};
use firecraft_engine::commands::connections::{
    Duplicate, RemoveConnection, Test, TestParams, Update,
};
use firecraft_engine::commands::data::{Clear, ClearParams, DataFamily};
use firecraft_engine::commands::google::{
    AddGoogle, AddGoogleParams, Answer as Keep, AnswerParams, AnswerSignIn, SignInOutput,
};
use firecraft_engine::commands::store::{Open, OpenParams};
use firecraft_engine::connections::view::Tag;
use firecraft_gui::app::AppView;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::activity::creates;
use crate::firestore::stocked;
use crate::first::{READ_BY_THE_DESKTOP_APP, SAFER, UNREAD, is_above};
use crate::pictures::{first, furnished, pictures};
use crate::querying::last;
use crate::rig::network::Answer;
use crate::rig::{ACCOUNT, ADDRESS, OTHER_PROJECT, PROJECT, Rig, Saved, window};
use crate::shell::switches;
use crate::vault::web;

/// The names of the connections listed, in their order.
fn listed(stage: &mut Stage<AppView>) -> Vec<String> {
    stage
        .tree()
        .all("Button")
        .filter_map(|node| node.name.split_once(", project "))
        .map(|(name, _)| name.to_owned())
        .collect()
}

/// Whether anything on the screen says `text`, in part.
fn says(stage: &mut Stage<AppView>, text: &str) -> bool {
    stage
        .tree()
        .nodes
        .iter()
        .any(|node| node.name.contains(text))
}

fn offer(rig: &Rig, stage: &mut Stage<AppView>, name: &str, offer: &str) {
    rig.click(stage, "Button", &format!("Actions for {name}"));
    rig.click(stage, "MenuItem", offer);
}

#[test]
fn a_new_device_says_how_to_begin() {
    covers!(UI: "UX-362", "UX-160");
    let rig = Rig::open();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    assert!(stage.tree().find("Heading", "No projects yet").is_some());
    assert!(stage.tree().find("Button", "Add project").is_some());
}

#[test]
fn saved_data_that_opens_slowly_is_said_to_open() {
    covers!(UI: "UX-160");
    let saved = Saved::new();
    saved.gate.hold();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(window(1_280.0, 800.0));
    assert!(!says(&mut stage, "Opening your saved data"));
    let place = |stage: &mut Stage<AppView>| {
        [("Main", "Workspace"), ("Button", "Add project")]
            .map(|(role, name)| stage.node(role, name).bounds)
    };
    let before = place(&mut stage);
    stage.advance(std::time::Duration::from_secs(2));
    assert!(says(&mut stage, "Opening your saved data"));
    assert_eq!(place(&mut stage), before, "nothing moves");
    assert!(stage.node("Button", "Add project").disabled);
    saved.gate.release();
    rig.settle(&mut stage);
    // Nothing is saved, so this is where a first start begins.
    assert!(says(&mut stage, "Welcome to FireCraft"));
}

#[test]
fn saved_data_that_does_not_open_can_be_tried_again() {
    covers!(UI: "UX-160");
    let saved = Saved::new();
    *saved.open_fails.lock().unwrap() = Some(Error::new(
        Category::Internal,
        error_code!("store.unreadable"),
    ));
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(window(1_280.0, 800.0));
    assert!(says(&mut stage, "store.unreadable"));
    assert!(says(&mut stage, "Your projects cannot be listed"));
    rig.click(&mut stage, "Button", "Try again");
    assert!(!says(&mut stage, "store.unreadable"));
    assert!(says(&mut stage, "Welcome to FireCraft"));
}

#[test]
fn the_web_without_a_store_says_that_nothing_is_kept() {
    covers!(UI: "SEC-125");
    let rig = Rig::over(PlatformKind::Web, None);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    assert!(says(&mut stage, "keeps nothing in this browser"));
}

#[test]
fn home_on_the_web_says_where_production_is_safer_and_that_it_is_not_read_aloud() {
    covers!(UI: "SEC-074", "UX-132");
    let rig = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.press(&mut stage, "escape");
    assert!(!says(&mut stage, "Welcome to FireCraft"));
    assert!(is_above(&mut stage, SAFER, "Button", "Add project"));
    assert!(says(&mut stage, UNREAD));
    assert!(says(&mut stage, READ_BY_THE_DESKTOP_APP));
    pictures(&rig, &mut stage, "home-web", true);
    rig.adapt(&mut stage, window(1_280.0, 800.0));
    // Not where nothing is added.
    rig.press(&mut stage, "secondary-,");
    assert!(!says(&mut stage, SAFER));

    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    assert!(!says(&mut stage, SAFER));
    assert!(!says(&mut stage, UNREAD));
}

#[test]
fn a_long_list_is_searched_by_name_project_and_tag() {
    covers!(UI: "UX-364", "CON-061");
    let rig = Rig::open();
    for at in 0..12 {
        rig.add_key(&format!("Project {at}"), Tag::Development, PROJECT);
    }
    rig.add_key("The live one", Tag::Production, OTHER_PROJECT);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    assert_eq!(listed(&mut stage).len(), 13);
    stage.click_on("SearchInput", "Search projects");
    stage.enter(OTHER_PROJECT);
    assert_eq!(listed(&mut stage), ["The live one"]);
    stage.press("secondary-a");
    stage.enter("project 7");
    assert_eq!(listed(&mut stage), ["Project 7"]);
    stage.press("secondary-a");
    stage.enter("production");
    assert_eq!(listed(&mut stage), ["The live one"]);
    stage.press("secondary-a");
    stage.enter("nothing like it");
    assert_eq!(listed(&mut stage), Vec::<String>::new());
    assert!(says(&mut stage, "No project matches"));
}

#[test]
fn arrows_move_between_the_rows_and_with_alt_move_the_row() {
    covers!(UI: "UX-364", "CON-061");
    let rig = Rig::open();
    for name in ["One", "Two", "Three"] {
        rig.add_key(name, Tag::Development, PROJECT);
    }
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let first = listed(&mut stage);
    while !stage
        .tree()
        .focused()
        .is_some_and(|node| node.name.contains(", project "))
    {
        stage.press("tab");
    }
    stage.press("down");
    let focused = stage.tree().focused().cloned().unwrap();
    assert!(focused.name.starts_with(&first[1]), "{focused}");
    rig.press(&mut stage, "alt-up");
    let moved = listed(&mut stage);
    assert_eq!(moved, [&*first[1], &*first[0], &*first[2]]);
    let focused = stage.tree().focused().cloned().unwrap();
    assert!(
        focused.name.starts_with(&first[1]),
        "{focused} lost the focus"
    );
}

/// A second move sent before the first is written would undo it: it is not made, and that is said.
#[test]
fn a_move_that_was_not_made_is_told() {
    covers!(UI: "CON-061");
    let rig = Rig::open();
    for name in ["One", "Two", "Three"] {
        rig.add_key(name, Tag::Development, PROJECT);
    }
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let first = listed(&mut stage);
    while !stage
        .tree()
        .focused()
        .is_some_and(|node| node.name.contains(", project "))
    {
        stage.press("tab");
    }
    stage.press("alt-down alt-down");
    rig.settle(&mut stage);
    assert_eq!(
        listed(&mut stage),
        [&*first[1], &*first[0], &*first[2]],
        "the first move is made"
    );
    assert!(says(&mut stage, "was moved down."));
    assert!(says(
        &mut stage,
        "The last change of the order was not made"
    ));
}

/// Two copies made one right after the other are both told.
#[test]
fn two_copies_at_once_are_both_told() {
    covers!(UI: "CON-062");
    let rig = Rig::open();
    for name in ["One", "Two"] {
        rig.add_key(name, Tag::Development, PROJECT);
    }
    let mut stage = rig.mount(window(1_280.0, 900.0));
    for name in ["One", "Two"] {
        stage.click_on("Button", &format!("Actions for {name}"));
        stage.click_on("MenuItem", "Duplicate");
    }
    rig.settle(&mut stage);
    for name in ["One", "Two"] {
        assert!(
            says(&mut stage, &format!("{name} was duplicated")),
            "{name}"
        );
    }
}

#[test]
fn a_connection_is_renamed_duplicated_grouped_and_removed() {
    covers!(UI: "CON-060", "CON-061", "CON-062", "UX-162", "UX-364");
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Development, PROJECT);
    let mut stage = rig.mount(window(1_280.0, 800.0));

    offer(&rig, &mut stage, "Shop", "Settings");
    stage.press("secondary-a");
    stage.enter("Store");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(listed(&mut stage), ["Store"]);
    assert!(stage.tree().all("Dialog").next().is_none());

    // Notes are of several lines, and stay when only something else is changed.
    offer(&rig, &mut stage, "Store", "Settings");
    let notes = stage.node("MultilineTextInput", "Notes");
    stage.click(&notes);
    stage.enter("Ask Ada");
    rig.press(&mut stage, "enter");
    stage.enter("before a release");
    rig.click(&mut stage, "Button", "Save");
    let kept = "Ask Ada\nbefore a release";
    assert_eq!(rig.connections()[0].notes, kept);
    offer(&rig, &mut stage, "Store", "Settings");
    assert_eq!(stage.node("MultilineTextInput", "Notes").value, kept);
    rig.press(&mut stage, "escape");

    offer(&rig, &mut stage, "Store", "Move to group…");
    stage.enter("Mine");
    rig.press(&mut stage, "enter");
    assert!(stage.tree().find("Heading", "Mine").is_some());

    offer(&rig, &mut stage, "Store", "Remove");
    assert!(says(&mut stage, "This cannot be undone."));
    // Nothing is removed until it is confirmed.
    stage.press("escape");
    assert_eq!(rig.connections().len(), 1);
    offer(&rig, &mut stage, "Store", "Duplicate");
    assert_eq!(listed(&mut stage).len(), 2);
    // Both have the name; either goes.
    let menu = stage.tree().starting("Button", "Actions for Store");
    stage.click(&menu);
    rig.click(&mut stage, "MenuItem", "Remove");
    rig.click(&mut stage, "Button", "Remove connection");
    assert_eq!(rig.connections().len(), 1);
}

/// A question that is open when its connection can no longer be read stays, says why it cannot be
/// answered with yes, and can be once the connection is there again.
#[test]
fn a_question_about_a_connection_that_cannot_be_read_waits_and_says_why() {
    covers!(UI: "UX-083");
    let rig = furnished();
    for (deed, button) in [
        ("Remove", "Remove connection"),
        ("Settings", "Save"),
        ("Move to group…", "Move"),
    ] {
        let mut stage = rig.mount(first());
        offer(&rig, &mut stage, "Shop, live", deed);
        assert!(!stage.node("Button", button).disabled, "{deed}");
        stage.change(|view, _, cx| view.lose_connection("Shop, live", cx));
        rig.looks(&mut stage);
        rig.settle(&mut stage);
        let why = "The connection cannot be read, or it is not saved any more";
        let shown = stage.node("Button", button);
        assert!(shown.disabled && shown.description.contains(why), "{shown}");
        assert!(says(&mut stage, "once it can be read again"), "{deed}");
        if deed != "Remove" {
            // The key of the main button does nothing either: the dialog stays.
            rig.press(&mut stage, "enter");
            assert!(stage.node("Button", button).disabled, "{deed}");
        }
        stage.change(|view, _, cx| view.close_connections(cx));
        rig.looks(&mut stage);
        rig.settle(&mut stage);
        assert!(!stage.node("Button", button).disabled, "{deed}");
        assert!(!says(&mut stage, "once it can be read again"), "{deed}");
        stage.press("escape");
    }
    assert!(rig.connections().iter().any(|it| it.name == "Shop, live"));
}

#[test]
fn a_removal_says_what_can_no_longer_be_undone_and_deletes_the_log_only_when_chosen() {
    covers!("CON-136");
    let entries = |rig: &Rig| {
        let params = LogParams::default();
        rig.call::<Log>(params).unwrap().entries.len()
    };
    for deletes in [false, true] {
        let rig = stocked();
        creates(&rig, "gita", json!({"age": 20}));
        creates(&rig, "hugo", json!({"age": 21}));
        let mut stage = rig.mount(window(1_280.0, 900.0));
        offer(
            &rig,
            &mut stage,
            "Shop, live",
            "Remove key and its connections",
        );
        assert!(says(
            &mut stage,
            "2 changes made with FireCraft can no longer be undone."
        ));
        rig.press(&mut stage, "escape");
        offer(&rig, &mut stage, "Shop, live", "Remove");
        assert!(says(
            &mut stage,
            "2 changes made with FireCraft can no longer be undone."
        ));
        let choice = "Delete its entries in the activity log too";
        if deletes {
            rig.click(&mut stage, "CheckBox", choice);
            pictures(&rig, &mut stage, "dialog-remove-undo", true);
            rig.adapt(&mut stage, window(1_280.0, 900.0));
            // Another question begins with the safe answer again.
            rig.press(&mut stage, "escape");
            offer(&rig, &mut stage, "Shop, live", "Remove");
            let chosen = stage.node("CheckBox", choice).toggled.clone();
            assert_ne!(chosen.as_deref(), Some("True"));
            rig.click(&mut stage, "CheckBox", choice);
        }
        assert_eq!(entries(&rig), 2);
        rig.click(&mut stage, "Button", "Remove connection");
        assert_eq!(entries(&rig), if deletes { 0 } else { 2 });
    }
}

/// Another connection `name` with the credential of `id`, as another window makes it.
fn copied(rig: &Rig, id: &str, name: &str) {
    let params = json!({ "connection": id, "name": name });
    rig.call::<Duplicate>(serde_json::from_value(params).unwrap())
        .unwrap();
}

/// The same key file was given for two connections, and a third shares the key of the first: what is
/// removed says each time whether the key is still there.
#[test]
fn removing_a_connection_or_a_key_says_who_keeps_the_same_key() {
    covers!(UI: "CON-054", "CON-109");
    let rig = Rig::open();
    // Names of one length get one key.
    let first = rig.add_key("Shop", Tag::Staging, PROJECT);
    rig.add_key("Stop", Tag::Staging, PROJECT);
    copied(&rig, &first, "Shop copy");
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let shared = "Its credential is kept, because 1 other connection uses it.";
    let same = "The same key stays saved here for 1 other connection";
    offer(&rig, &mut stage, "Shop", "Remove");
    assert!(says(&mut stage, shared) && says(&mut stage, same));
    rig.confirm(&mut stage);
    assert!(says(
        &mut stage,
        "Its service account key is still saved here, because 2 other connections use it."
    ));
    assert_eq!(rig.connections().len(), 2);

    // The key of the copy goes, and the other one stays.
    offer(
        &rig,
        &mut stage,
        "Shop copy",
        "Remove key and its connections",
    );
    assert!(says(&mut stage, same) && !says(&mut stage, "destroy"));
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "The credential was removed"));
    assert!(says(&mut stage, same) && !says(&mut stage, "destroy"));

    offer(&rig, &mut stage, "Stop", "Remove");
    assert!(says(&mut stage, "no other connection uses it"));
    assert!(!says(&mut stage, same));
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "Stop was removed."));
    assert!(!says(&mut stage, "still saved here"));
}

/// What the question says is asked anew when another connection begins to share the key.
#[test]
fn a_question_about_a_removal_says_what_holds_now() {
    covers!(UI: "CON-054", "CON-109");
    let rig = Rig::open();
    let id = rig.add_key("Shop", Tag::Staging, PROJECT);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    offer(&rig, &mut stage, "Shop", "Remove");
    assert!(says(&mut stage, "no other connection uses it"));
    copied(&rig, &id, "Second");
    rig.settle(&mut stage);
    assert!(says(&mut stage, "because 1 other connection uses it"));
    rig.press(&mut stage, "escape");

    // The same file for another connection, not seen yet: the key would stay on the device.
    offer(&rig, &mut stage, "Shop", "Remove");
    let button = last(&mut stage, "Button", "Remove connection");
    rig.read(&mut stage);
    let twin = rig.add_key("Stop", Tag::Staging, PROJECT);
    stage.click(&button);
    rig.settle(&mut stage);
    assert_eq!(rig.connections().len(), 3);
    assert!(says(&mut stage, "is not what you were shown any more"));
    let twin = json!({ "connection": twin });
    rig.call_confirming::<RemoveConnection>(serde_json::from_value(twin).unwrap(), "Stop")
        .unwrap();
    rig.settle(&mut stage);

    offer(&rig, &mut stage, "Shop", "Remove key and its connections");
    assert!(says(&mut stage, "2 connections are removed"));
    let button = last(&mut stage, "Button", "Remove key and its connections");
    rig.read(&mut stage);
    copied(&rig, &id, "Third");
    // Pressed before the window took it in: the third was not named, so nothing goes.
    stage.click(&button);
    rig.settle(&mut stage);
    assert_eq!(rig.connections().len(), 3);
    assert!(says(&mut stage, "is not what you were shown any more"));
}

#[test]
fn a_change_that_weakens_a_protection_is_asked_about() {
    covers!(UI: "SEC-131");
    let rig = Rig::open();
    rig.add_token("Shop");
    let mut stage = rig.mount(window(1_280.0, 800.0));
    offer(&rig, &mut stage, "Shop", "Settings");
    let read_only = stage.tree().starting("CheckBox", "Read-only");
    stage.click(&read_only);
    rig.click(&mut stage, "Button", "Save");
    assert!(
        rig.connections()[0].read_only,
        "it was changed without asking"
    );
    assert!(says(&mut stage, "Read-only: On to Off"));
    // Declined, the form is still there and nothing changed.
    rig.press(&mut stage, "escape");
    assert!(!says(&mut stage, "Read-only: On to Off"));
    assert!(rig.connections()[0].read_only);
    stage.advance(Duration::from_millis(600));
    rig.click(&mut stage, "Button", "Save");
    rig.confirm(&mut stage);
    assert!(!rig.connections()[0].read_only);
    assert!(says(&mut stage, "The settings of Shop were saved."));
}

/// What is copied of an error is what is read there: a character that cannot be seen is a mark,
/// and a text that is cut where it is drawn is whole.
#[test]
fn the_details_of_an_error_are_copied_as_they_are_read_and_whole() {
    covers!(UI: "SEC-128", "SEC-030");
    let rig = Rig::open();
    rig.add_token("invoice");
    let name = rig.rename_by_file(&format!("in\u{202e}voice {}the end", "long ".repeat(30)));
    assert!(name.starts_with("in\u{25a1}voice") && name.ends_with("the end"));
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let menu = stage.tree().starting("Button", "Actions for in");
    stage.click(&menu);
    rig.click(&mut stage, "MenuItem", "Settings");
    stage.enter("x");
    rig.saved.kv.cut_after(0);
    // The form is closed while it saves, so that Home says how that ended.
    let save = stage.node("Button", "Save");
    stage.click(&save);
    stage.press("escape");
    rig.settle(&mut stage);
    rig.saved.kv.restore();
    assert!(says(&mut stage, "were not saved."));
    rig.click(&mut stage, "Button", "Copy details");
    let copied = stage.clipboard().unwrap();
    assert!(copied.contains(&name), "{copied}");
    assert!(copied.contains("fake.kv.cut") && !copied.contains('\u{202e}'));
}

/// The connection changed while the question was open: what it says no longer holds, so it
/// closes and nothing is saved.
#[test]
fn a_question_about_a_connection_closes_when_the_connection_changes() {
    covers!(UI: "SEC-131");
    let rig = Rig::open();
    rig.add_token("Shop");
    let mut stage = rig.mount(window(1_280.0, 800.0));
    offer(&rig, &mut stage, "Shop", "Settings");
    let read_only = stage.tree().starting("CheckBox", "Read-only");
    stage.click(&read_only);
    rig.click(&mut stage, "Button", "Save");
    assert!(says(&mut stage, "Read-only: On to Off"));
    let change = serde_json::json!({
        "connection": rig.connections()[0].id, "environment": "production",
    });
    rig.call_confirming::<Update>(serde_json::from_value(change).unwrap(), "Shop")
        .unwrap();
    rig.settle(&mut stage);
    assert!(!says(&mut stage, "Read-only: On to Off"));
    assert!(says(
        &mut stage,
        "The connection changed while you were asked"
    ));
    let saved = rig.connections().remove(0);
    assert!(saved.read_only && saved.environment == Tag::Production);
}

/// Searching the list and the pages of a long one are proven where the listing is.
#[test]
fn an_account_lists_its_projects_and_one_is_added() {
    covers!(UI: "UX-363", "UX-360", "CON-024");
    let rig = Rig::open();
    rig.sign_in();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    rig.click(&mut stage, "Button", "Show projects");
    let project = stage.tree().starting("Button", "Demo project");
    stage.click(&project);
    rig.settle(&mut stage);
    // The tag is the user's to choose (CON-003).
    assert!(stage.tree().all("Dialog").next().is_some());
    rig.click(&mut stage, "RadioButton", "Development");
    rig.confirm(&mut stage);
    let connections = rig.connections();
    assert_eq!(connections.len(), 1);
    assert_eq!(connections[0].project_id, PROJECT);
    // Its overview opens.
    assert_eq!(stage.tree().all("Tab").count(), 1);
}

#[test]
fn an_account_that_may_not_list_its_projects_says_so() {
    covers!(UI: "UX-363", "CON-103");
    let rig = Rig::open();
    rig.sign_in();
    rig.network.refuses_to_list();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.click(&mut stage, "Button", "Show projects");
    assert!(says(&mut stage, "Google refused to list the projects"));
    assert!(says(&mut stage, "firebase.projects.list"));
}

#[test]
fn an_account_without_a_project_says_so_and_offers_to_type_one() {
    covers!(UI: "CON-127");
    let rig = Rig::open();
    rig.sign_in();
    rig.network.has_projects(0);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let none = "This account reaches no Firebase project.";
    assert!(!says(&mut stage, none), "nothing was asked yet");
    rig.click(&mut stage, "Button", "Show projects");
    assert!(says(&mut stage, none));
    rig.click(&mut stage, "Button", "Type a project ID");
    assert!(stage.tree().find("TextInput", "Project ID").is_some());
}

#[test]
fn signing_out_is_confirmed_and_says_when_google_did_not_confirm() {
    covers!(UI: "CON-106");
    let rig = Rig::open();
    rig.sign_in();
    rig.network.refuses_to_revoke();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.click(&mut stage, "Button", "Sign out");
    assert_eq!(rig.accounts().len(), 1);
    rig.confirm(&mut stage);
    assert!(rig.accounts().is_empty());
    assert!(says(&mut stage, ADDRESS));
    assert!(says(&mut stage, "Google did not confirm"));
}

#[test]
fn signing_out_says_that_the_copy_kept_before_an_upgrade_goes_too() {
    covers!(UI: "CON-106");
    covers!("LOC-073");
    let rig = Rig::open();
    rig.sign_in();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let goes = "The copy of your saved data kept before its last upgrade is deleted too";
    rig.click(&mut stage, "Button", "Sign out");
    assert!(!says(&mut stage, goes));
    rig.press(&mut stage, "escape");
    rig.make_copy();
    rig.click(&mut stage, "Button", "Sign out");
    assert!(says(&mut stage, goes));
    pictures(&rig, &mut stage, "sign-out-copy", true);
}

/// The account could not be removed after the attempt to end its access: both are said, with the page
/// where the access is removed when Google did not confirm that it ended. Whether Google was reached is
/// not known then, and not claimed. Where it did confirm, a second try may puzzle, and that is said.
#[test]
fn a_sign_out_that_does_not_finish_says_what_google_answered() {
    covers!(UI: "CON-106");
    for refuses in [false, true] {
        let rig = Rig::open();
        rig.sign_in();
        if refuses {
            rig.network.refuses_to_revoke();
        }
        let mut stage = rig.mount(window(1_280.0, 800.0));
        rig.click(&mut stage, "Button", "Sign out");
        rig.saved.kv.cut_after(0);
        rig.confirm(&mut stage);
        rig.saved.kv.restore();
        assert!(says(
            &mut stage,
            "could not remove the account from this device"
        ));
        let answered = if refuses {
            "Google did not confirm that the access of"
        } else {
            "Google confirmed that the access of"
        };
        assert!(says(&mut stage, answered), "{answered}");
        assert!(!says(&mut stage, "Google was asked"));
        let again = "Google may not confirm it a second time";
        assert_eq!(says(&mut stage, again), !refuses);
        let page = says(&mut stage, "myaccount.google.com/permissions");
        assert_eq!(page, refuses);
        assert_eq!(rig.accounts().len(), 1);
    }
}

/// While Google is asked to end an account's access, no project is added from it.
#[test]
fn no_project_is_added_from_an_account_that_is_being_signed_out() {
    covers!(UI: "CON-106", "UX-363");
    let rig = Rig::open();
    rig.sign_in();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    rig.click(&mut stage, "Button", "Show projects");
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Sign out");
    rig.confirm(&mut stage);
    let project = stage.tree().starting("Button", "Demo project");
    stage.click(&project);
    rig.settle(&mut stage);
    rig.click(&mut stage, "RadioButton", "Development");
    rig.confirm(&mut stage);
    assert!(says(
        &mut stage,
        "is being signed out, so no project can be added"
    ));
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(rig.connections().is_empty() && rig.accounts().is_empty());
}

/// A second account is signed out while Google has not answered for the first, and it confirms
/// neither: both are told, each with the page where the access is removed.
#[test]
fn two_sign_outs_at_once_are_both_told() {
    covers!(UI: "CON-106");
    const OTHER: &str = "next-longer@example.com";
    let rig = Rig::open();
    let first = rig.sign_in();
    rig.network
        .signs_in(OTHER, &["https://www.googleapis.com/auth/datastore"]);
    let signed = rig
        .call::<AddGoogle>(AddGoogleParams {
            client: Some(first.client.id),
            services: Vec::new(),
            account: None,
        })
        .unwrap();
    let SignInOutput::DecisionNeeded { decision, .. } = signed else {
        panic!("the second account is new");
    };
    rig.call::<AnswerSignIn>(AnswerParams {
        decision: decision.id,
        answer: Keep::Keep,
    })
    .unwrap();
    rig.network.refuses_to_revoke();
    let mut stage = rig.mount(window(1_280.0, 3_000.0));
    rig.network.gate.hold();
    for at in [0, 1] {
        let button = (stage.tree().all("Button"))
            .filter(|node| node.name.starts_with("Sign out"))
            .nth(at)
            .unwrap()
            .clone();
        stage.click(&button);
        rig.settle(&mut stage);
        rig.confirm(&mut stage);
    }
    rig.network.gate.release();
    rig.settle(&mut stage);
    for address in [ADDRESS, OTHER] {
        assert!(says(
            &mut stage,
            &format!("{address} is signed out of FireCraft, but Google did not confirm")
        ));
    }
}

#[test]
fn a_credential_that_stopped_working_is_said_on_its_row() {
    covers!(UI: "UX-360", "CON-053");
    let rig = furnished();
    rig.network.answer(Answer::RefuseTokens);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    offer(&rig, &mut stage, "Shop, live", "Test connection");
    rig.click(&mut stage, "Button", "Home");
    let row = stage.tree().starting("Button", "Shop, live, ");
    assert!(row.name.contains("Needs attention"), "{row}");
}

/// Saving failed, and the user corrects what was typed: Enter in the field saves at once, and so does
/// a press of the button once 600 milliseconds went by since it was busy.
#[test]
fn settings_that_were_not_saved_are_saved_by_the_next_press() {
    covers!(UI: "UX-121");
    for by_key in [true, false] {
        let rig = Rig::open();
        rig.add_token("Shop");
        let mut stage = rig.mount(window(1_280.0, 800.0));
        offer(&rig, &mut stage, "Shop", "Settings");
        stage.enter("One");
        rig.saved.kv.cut_after(0);
        let save = stage.node("Button", "Save");
        stage.click(&save);
        rig.settle(&mut stage);
        rig.saved.kv.restore();
        assert_eq!(rig.connections()[0].name, "Shop");
        let field = stage.node("TextInput", "Name");
        stage.click(&field);
        stage.press("end");
        stage.enter("Two");
        if by_key {
            stage.press("enter");
        } else {
            stage.advance(std::time::Duration::from_millis(600));
            let save = stage.node("Button", "Save");
            stage.click(&save);
        }
        rig.settle(&mut stage);
        assert!(
            rig.connections()[0].name.ends_with("Two"),
            "by key: {by_key}"
        );
    }
}

/// A row is one control, so what stands under its name is read after it (UX-120).
#[test]
fn a_row_says_why_it_needs_attention_and_what_to_do_to_a_screen_reader_too() {
    covers!(UI: "CON-053", "CON-130", "UX-120");
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Production, PROJECT);
    rig.sign_in();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    let row = |stage: &mut Stage<AppView>, name| stage.tree().starting("Button", name).description;
    let ready = format!("{ACCOUNT}, Used just now");
    assert_eq!(row(&mut stage, "Shop, project "), ready);
    assert_eq!(row(&mut stage, "someone@example.com, "), "");
    rig.network.answer(Answer::RefuseTokens);
    rig.clock.advance(std::time::Duration::from_secs(7_200));
    rig.click(&mut stage, "Button", "Show projects");
    rig.open_project(&mut stage, "Shop");
    rig.click(&mut stage, "Button", "Test again");
    rig.click(&mut stage, "Button", "Home");
    let shop = row(&mut stage, "Shop, project ");
    assert!(shop.starts_with("Its credential stopped working"), "{shop}");
    assert!(shop.contains("replace it with a new key"), "{shop}");
    // Then the account and the last use. The state is in the name, and is not said twice.
    let after = format!(" {ACCOUNT}, Used just now");
    assert!(shop.ends_with(&after), "{shop}");
    assert!(!shop.contains("Needs attention"), "{shop}");
    let account = stage.tree().starting("Button", "someone@example.com, ");
    assert!(account.name.ends_with(", needs attention"), "{account}");
    let why = account.description;
    assert!(why.starts_with("Google ended its sign-in"), "{why}");
    assert!(why.ends_with("sign in again to use them."), "{why}");
}

/// Alpha and Beta with a key each, in the group Team, and Gamma with a token, before them.
fn three() -> Rig {
    let rig = Rig::open();
    let alpha = rig.add_key("Alpha", Tag::Production, PROJECT);
    let beta = rig.add_key("Beta", Tag::Development, PROJECT);
    let gamma = rig.add_token("Gamma");
    let team = Some("Team");
    rig.arrange(&[(&gamma, None), (&beta, team), (&alpha, team)]);
    rig
}

/// The same after a restart: Alpha is ready, the key of Beta was refused, and the token of Gamma
/// went with the last run.
pub fn varied() -> Rig {
    let before = three();
    let rig = Rig::over(PlatformKind::Desktop, Some(&before.saved.after_restart()));
    rig.call::<Open>(OpenParams {}).unwrap();
    let mut listed = rig.connections().into_iter();
    let connection = listed.find(|view| view.name == "Beta").unwrap().id;
    rig.network.answer(Answer::RefuseTokens);
    rig.call::<Test>(TestParams { connection }).unwrap();
    rig.network.answer(Answer::Reachable);
    rig.network.forget_sent();
    rig
}

/// Whether the row that is named `name` says `text` after its name.
fn row_says(stage: &mut Stage<AppView>, name: &str, text: &str) -> bool {
    let row = stage.node("Button", name);
    row.description.contains(text)
}

const ALPHA: &str = "Alpha, project demo-project, Production";
const GAMMA: &str = "Gamma, project demo-project, Staging, read-only";

/// A row is one control: what is drawn in it is in its name or read after it.
#[test]
fn home_lists_the_connections_in_the_users_order_with_all_that_a_row_shows() {
    covers!(UI: "UX-360", "UX-120");
    let rig = three();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    assert_eq!(listed(&mut stage), ["Gamma", "Beta", "Alpha"]);
    let tree = stage.tree();
    let at = |name: &str| tree.nodes.iter().position(|it| it.name == name).unwrap();
    assert!(at(GAMMA) < at("Team") && at("Team") < at(ALPHA));
    assert_eq!(tree.nodes[at("Team")].role, "Heading");
    assert!(row_says(&mut stage, ALPHA, ACCOUNT));
    assert!(row_says(&mut stage, GAMMA, "Unknown (pasted token)"));
    assert!(!stage.node("Button", "Add project").disabled);
}

#[test]
fn each_row_that_is_not_ready_says_its_state_and_the_next_step() {
    covers!(UI: "UX-360", "UX-006", "CON-053");
    let rig = varied();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    let beta = "Beta, project demo-project, Development, Needs attention";
    let why = "Its credential stopped working";
    assert!(row_says(&mut stage, beta, why));
    let gamma = format!("{GAMMA}, Credential needed");
    let why = "A pasted token is kept only while FireCraft runs. Paste the \
               token again, from its menu.";
    assert!(row_says(&mut stage, &gamma, why));
    for state in ["Needs attention", "Credential needed", "Unavailable"] {
        assert!(!row_says(&mut stage, ALPHA, state), "{state}");
    }
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn a_credential_that_is_not_here_and_a_missing_network_are_said_on_the_row() {
    covers!(UI: "UX-360", "UX-006", "LOC-041");
    let rig = Rig::open();
    rig.add_key("Alpha", Tag::Production, PROJECT);
    let family = DataFamily::Credentials;
    rig.call_confirming::<Clear>(ClearParams { family }, "credentials")
        .unwrap();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    let row = format!("{ALPHA}, Credential needed");
    let why = "Its credential is not on this device. Give it with Replace \
               credential, from its menu.";
    assert!(row_says(&mut stage, &row, why));
    rig.open_project(&mut stage, "Alpha");
    assert!(says(&mut stage, "Its credential is not on this device."));
    rig.click(&mut stage, "Button", "Replace credential");
    assert!(stage.tree().find("Button", "Choose a key file").is_some());
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn a_copy_without_a_network_says_so_on_the_row() {
    covers!(UI: "UX-360", "UX-006");
    let before = Rig::open();
    before.add_key("Alpha", Tag::Production, PROJECT);
    let rig = Rig::without_network(&before.saved.after_restart());
    let mut stage = rig.mount(window(1_280.0, 900.0));
    let row = format!("{ALPHA}, Unavailable");
    let why = "This copy of FireCraft cannot reach the network, so it cannot use it.";
    assert!(row_says(&mut stage, &row, why));
}

#[test]
fn a_connection_is_found_by_its_account() {
    covers!(UI: "UX-364");
    let rig = three();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    stage.click_on("SearchInput", "Search projects");
    stage.enter("fc-test@");
    assert_eq!(listed(&mut stage), ["Beta", "Alpha"]);
    stage.press("secondary-a");
    stage.enter("pasted token");
    assert_eq!(listed(&mut stage), ["Gamma"]);
}

#[test]
fn a_rows_menu_opens_from_its_button_the_keyboard_and_the_right_button() {
    covers!(UI: "UX-364");
    let rig = varied();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    let offered = |stage: &mut Stage<AppView>| -> Vec<String> {
        let tree = stage.tree();
        tree.all("MenuItem").map(|it| it.name.clone()).collect()
    };
    rig.click(&mut stage, "Button", "Actions for Alpha");
    let expected = [
        "Open",
        "Test connection",
        "Add another project",
        "Replace credential",
        "Duplicate",
        "Settings",
        "Move up",
        "Move down",
        "Move to group…",
        "Remove from group",
        "Remove key and its connections",
        "Remove",
    ];
    assert_eq!(offered(&mut stage), expected);
    rig.press(&mut stage, "escape");
    assert_eq!(offered(&mut stage), Vec::<String>::new());

    while !(stage.tree().focused()).is_some_and(|it| it.name.starts_with(GAMMA)) {
        stage.press("tab");
    }
    rig.press(&mut stage, "shift-f10");
    assert!(offered(&mut stage).contains(&String::from("Paste token")));
    // A token is tested only once it is pasted again.
    let test = stage.node("MenuItem", "Test connection");
    assert!(test.disabled, "{test}");
    let why = "It cannot be tested until its state allows";
    assert!(test.description.contains(why), "{test}");
    rig.press(&mut stage, "escape");

    let beta = stage.tree().starting("Button", "Beta, project ");
    stage.click_with(beta.middle(), MouseButton::Right, Modifiers::none());
    rig.settle(&mut stage);
    assert!(offered(&mut stage).contains(&String::from("Duplicate")));
    rig.click(&mut stage, "MenuItem", "Open");
    assert!(stage.tree().find("Heading", "Beta").is_some());
}

#[test]
fn a_page_loaded_again_says_that_every_connection_needs_its_credential() {
    covers!(UI: "CON-127");
    let before = web(&Saved::in_browser());
    let mut stage = before.mount(first());
    before.click(&mut stage, "Button", "Skip");
    before.add_key("Alpha", Tag::Production, PROJECT);
    before.add_key("Beta", Tag::Development, PROJECT);
    drop(stage);
    let rig = web(&before.saved.after_restart());
    let mut stage = rig.mount(first());
    let whole = "Every connection needs its credential again. Their credentials were kept for the \
                 session only";
    assert!(says(&mut stage, whole));
    switches(&rig, &mut stage, "Alpha");
    assert!(crate::questions::in_dialog(&mut stage, whole));
}

#[test]
fn a_list_of_which_nothing_can_be_used_says_so_on_home_and_in_the_switcher() {
    covers!(UI: "CON-127");
    let rig = varied();
    let whole = "No connection can be used as it is. Every connection needs attention or its \
                 credential.";
    let mut stage = rig.mount(first());
    assert!(!says(&mut stage, whole), "Alpha can be used");
    drop(stage);
    let mut listed = rig.connections().into_iter();
    let connection = listed.find(|view| view.name == "Alpha").unwrap().id;
    let remove = json!({ "connection": connection });
    rig.call_confirming::<RemoveConnection>(serde_json::from_value(remove).unwrap(), "Alpha")
        .unwrap();
    let mut stage = rig.mount(first());
    assert!(says(&mut stage, whole));
    switches(&rig, &mut stage, "Beta");
    assert!(crate::questions::in_dialog(&mut stage, whole));
}
