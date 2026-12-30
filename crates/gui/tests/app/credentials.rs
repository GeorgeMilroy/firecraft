//! Keys and tokens as they are given, replaced and removed: what is refused and why, what is said
//! of the one before, how long the dialog holds one, and what becomes of a key at the end.

use firecraft_engine::SecretText;
use firecraft_engine::commands::connections::{AddServiceAccount, AddServiceAccountParams};
use firecraft_engine::connections::view::Tag;
use firecraft_gui::app::AppView;
use firecraft_ports::{PlatformKind, Table};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::adding::{
    ADD, OTHER_ACCOUNT, REPLACE, TOKEN, choose, holds, offer, open, paste, pick, press, tall,
    with_key, with_token,
};
use crate::questions::{copied, in_dialog};
use crate::rig::key::key_file;
use crate::rig::network::Answer;
use crate::rig::{ACCOUNT, CLIENT_ID, PROJECT, Rig, Saved, client_file};
use crate::say::{assert_says, enabled, everything, has, says};

/// The store's table of records, as the store names it.
const RECORDS: Table = Table::new("records");
const REMOVE_KEY: &str = "Remove key and its connections";
const STAYS: &str = "The old key stays saved on this device, because 1 other connection uses it.";

/// The account that the connection `name` was confirmed for.
fn account(rig: &Rig, name: &str) -> Option<String> {
    let mut all = rig.connections().into_iter();
    let principal = all.find(|it| it.name == name).unwrap().principal;
    principal.map(|principal| principal.shown)
}

/// Asks to remove the connection `name`.
fn removes(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    press(rig, stage, &format!("Actions for {name}"));
    rig.click(stage, "MenuItem", "Remove");
}

fn names(rig: &Rig) -> Vec<String> {
    rig.connections().into_iter().map(|it| it.name).collect()
}

/// A name with a sign that turns the text around, and with more letters than are shown.
fn hostile(name: &str) -> (String, String) {
    let given = format!("{name}{}", "x".repeat(300));
    let shown: String = given.chars().take(80).collect();
    (
        given,
        format!("{}\u{2026}", shown.replace('\u{202e}', "\u{25a1}")),
    )
}

#[test]
fn a_refused_key_names_its_field_or_the_place_and_nothing_it_holds() {
    covers!(UI: "CON-010", "SEC-128");
    let key = key_file(ACCOUNT, 1);
    let member = format!("\"client_email\":\"{ACCOUNT}\",");
    assert!(key.contains(&member));
    let place = "{\n  \"type\": ,\n}".to_owned();
    for (text, why) in [
        (
            key.replace(&member, ""),
            "its field “client_email” is missing",
        ),
        (
            key.replace(&member, "\"client_email\":7,"),
            "“client_email”",
        ),
        (place, "The problem is at line 2, column"),
    ] {
        let rig = Rig::open();
        let mut stage = open(&rig, tall(), "Use a service account key");
        pick(&rig, &mut stage, "Choose a key file", "mine.json", &text);
        assert_says(&mut stage, "The file was not used");
        assert_says(&mut stage, why);
        let shown = everything(&mut stage);
        assert!(!shown.contains("demo-project.iam"), "{why}");
        assert!(!shown.contains("PRIVATE KEY"), "{why}");
        assert!(rig.connections().is_empty());
    }
}

#[test]
fn the_name_of_a_file_is_shown_cleaned_and_cut() {
    covers!(UI: "SEC-128");
    let rig = Rig::open();
    let mut stage = rig.mount(tall());
    let (given, shown) = hostile("notes\u{202e}txt.");
    let path = format!("/home/someone/{given}");
    stage.drag_files(&[&path], (640.0, 500.0), true);
    rig.settle(&mut stage);
    let refused = format!("{shown} was not opened: only a JSON file");
    assert_says(&mut stage, &refused);
    assert!(!everything(&mut stage).contains("\\u{202e}"));

    let (given, shown) = hostile("key\u{202e}nosj.json");
    press(&rig, &mut stage, "Add project");
    press(&rig, &mut stage, "Use a service account key");
    pick(
        &rig,
        &mut stage,
        "Choose a key file",
        &given,
        &client_file(),
    );
    assert_says(&mut stage, &shown);
    let tree = stage.tree();
    for node in &tree.nodes {
        for text in [&node.name, &node.value, &node.description] {
            assert!(!text.contains('\u{202e}'), "{text:?}");
            assert!(!text.contains(&"x".repeat(100)), "{text:?}");
        }
    }
}

#[test]
fn a_token_is_copied_from_no_field_and_is_in_no_text_once_it_is_saved() {
    covers!(UI: "CON-026", "CON-029", "SEC-033");
    let rig = Rig::open();
    let mut stage = with_token(&rig, tall());
    stage.set_clipboard("other");
    stage.press("secondary-a");
    stage.press("secondary-c");
    stage.press("secondary-x");
    assert_eq!(stage.clipboard().as_deref(), Some("other"));
    paste(&rig, &mut stage, "Project ID", PROJECT);
    paste(&rig, &mut stage, "Principal label (optional)", "Ops laptop");
    choose(&rig, &mut stage, "Development");
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "Connection saved: demo-project.");
    assert_says(&mut stage, "Pasted token, not checked: Ops laptop");
    assert!(!everything(&mut stage).contains(TOKEN));
    press(&rig, &mut stage, "Done");
    assert!(!everything(&mut stage).contains(TOKEN));
    let label = rig.connections().remove(0).principal_label;
    assert_eq!(label.as_deref(), Some("Ops laptop"));
}

#[test]
fn a_token_is_held_until_another_project_was_tried_and_no_longer() {
    covers!(UI: "CON-012", "CON-102");
    let rig = Rig::open();
    let mut stage = with_token(&rig, tall());
    paste(&rig, &mut stage, "Project ID", "nobody-knows");
    choose(&rig, &mut stage, "Development");
    press(&rig, &mut stage, ADD);
    assert_says(&mut stage, "does not know the project nobody-knows");
    assert!(holds(&mut stage), "the next try needs it");
    paste(&rig, &mut stage, "Project ID", PROJECT);
    press(&rig, &mut stage, "Try again");
    assert_says(&mut stage, "Connection saved: demo-project.");
    assert!(!holds(&mut stage), "it is held after it was saved");
}

/// Of the old key it says on both sides of the answer what becomes of it.
#[test]
fn replacing_a_key_names_both_accounts_and_enter_keeps_the_one_there_is() {
    covers!(UI: "CON-101");
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Staging, PROJECT);
    copied(&rig, "Shop", "Twin", Tag::Development);
    let mut stage = rig.mount(tall());
    offer(&rig, &mut stage, "Shop", REPLACE);
    let next = key_file(OTHER_ACCOUNT, 7);
    let asks = |stage: &mut Stage<AppView>| {
        pick(&rig, stage, "Choose a key file", "next.json", &next);
        for shown in ["New key", ACCOUNT, OTHER_ACCOUNT, STAYS] {
            assert!(in_dialog(stage, shown), "{shown}");
        }
        assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    };
    asks(&mut stage);
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "The credential was not replaced.");
    assert_eq!(account(&rig, "Shop").as_deref(), Some(ACCOUNT));

    asks(&mut stage);
    press(&rig, &mut stage, "Replace the credential");
    assert_says(&mut stage, "Shop uses the new credential.");
    assert_says(&mut stage, STAYS);
    assert_eq!(account(&rig, "Shop").as_deref(), Some(OTHER_ACCOUNT));
    assert_eq!(account(&rig, "Twin").as_deref(), Some(ACCOUNT));
}

#[test]
fn the_next_token_of_an_unknown_account_is_taken_without_a_question() {
    covers!(UI: "CON-028", "CON-101");
    let rig = Rig::open();
    rig.add_token("Shop");
    assert_eq!(account(&rig, "Shop"), None);
    let mut stage = rig.mount(tall());
    offer(&rig, &mut stage, "Shop", "Paste token");
    assert_says(&mut stage, "needs the next access token");
    assert!(!enabled(&mut stage, "Use this token"));
    paste(&rig, &mut stage, "Access token", "synthetic-next-token");
    press(&rig, &mut stage, "Use this token");
    assert_says(&mut stage, "uses the new credential");
    assert!(!says(&mut stage, "Replace the credential"));
    assert_says(&mut stage, "Unknown (pasted token)");
}

#[test]
fn a_client_file_given_as_the_next_key_is_said_to_be_none() {
    covers!(UI: "CON-101", "CON-129");
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Staging, PROJECT);
    let mut stage = rig.mount(tall());
    offer(&rig, &mut stage, "Shop", REPLACE);
    let file = client_file();
    pick(&rig, &mut stage, "Choose a key file", "client.json", &file);
    let none = "client.json is an OAuth client file, not a service account key";
    assert_says(&mut stage, none);
    let instead = "A client is supplied when you add a connection with Sign in with a Google";
    assert_says(&mut stage, instead);
    assert!(!everything(&mut stage).contains(CLIENT_ID), "it is quoted");
    assert!(has(&mut stage, "Button", "Choose a key file"));
    assert_eq!(account(&rig, "Shop").as_deref(), Some(ACCOUNT));
}

#[test]
fn a_browser_without_a_passphrase_offers_no_saving_of_a_key_and_says_why() {
    covers!(UI: "SEC-076");
    let rig = Rig::over(PlatformKind::Web, Some(&Saved::in_browser()));
    let mut stage = with_key(&rig, tall());
    let save = stage.node("CheckBox", "Save on this device");
    assert!(save.disabled);
    assert!(save.description.contains("passphrase"), "{save}");
}

#[test]
fn the_overview_of_a_key_says_how_to_revoke_it() {
    covers!(UI: "SEC-009");
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Staging, PROJECT);
    let mut stage = rig.mount(tall());
    rig.open_project(&mut stage, "Shop");
    assert_says(&mut stage, "Service account key, kept by FireCraft");
    let how = "To revoke the key, delete it from its service account";
    assert_says(&mut stage, how);
    let stays = "Removing the connection does not do that: the key stays valid";
    assert_says(&mut stage, stays);
    assert!(rig.opener.opened().is_empty(), "a page opened by itself");
}

#[test]
fn the_sign_in_of_the_firebase_cli_is_said_to_be_left_alone_with_what_to_use() {
    covers!(UI: "CON-124");
    let why = "FireCraft does not use the Firebase CLI's sign-in, because that CLI gives no \
               short-lived token: ";
    let here = "use the Google Cloud CLI sign-in or a service account key instead.";
    let there = "use the Google Cloud CLI sign-in in the desktop app, or a service account key, \
                 instead.";
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "");
    assert_says(&mut stage, &format!("{why}{here}"));
    let web = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    let mut stage = open(&web, tall(), "");
    assert_says(&mut stage, &format!("{why}{there}"));
    assert!(!says(&mut stage, here));
}

#[test]
fn removing_a_connection_says_that_its_token_is_discarded() {
    covers!(UI: "CON-109");
    let rig = Rig::open();
    rig.add_token("Shop");
    let mut stage = rig.mount(tall());
    removes(&rig, &mut stage, "Shop");
    assert!(in_dialog(
        &mut stage,
        "Its pasted token is discarded with it."
    ));
}

#[test]
fn removing_a_key_destroys_it_with_its_connections_and_leaves_another_key() {
    covers!(UI: "CON-109", "SEC-124");
    let rig = Rig::open();
    rig.add_key("Alpha", Tag::Production, PROJECT);
    copied(&rig, "Alpha", "Alpha twin", Tag::Production);
    // Of another service account, so that it cannot be the same key.
    rig.call::<AddServiceAccount>(AddServiceAccountParams {
        key: SecretText::new(key_file(OTHER_ACCOUNT, 9)),
        project_id: None,
        name: Some(String::from("Beta")),
        environment: Some(Tag::Development),
        read_only: false,
        pasted: false,
    })
    .unwrap();
    let mut stage = rig.mount(tall());
    offer(&rig, &mut stage, "Alpha twin", REMOVE_KEY);
    let key = format!("The service account key {ACCOUNT} is destroyed on this device");
    assert!(in_dialog(&mut stage, "Remove the key of Alpha twin?"));
    assert_says(&mut stage, &key);
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    rig.press(&mut stage, "enter");
    assert_eq!(names(&rig).len(), 3);
    offer(&rig, &mut stage, "Alpha twin", REMOVE_KEY);
    rig.confirm(&mut stage);
    let done = "The credential was destroyed, with 2 connections: Alpha, Alpha twin.";
    assert_says(&mut stage, done);
    assert_eq!(names(&rig), ["Beta"]);
}

/// A connection that cannot be read may use the key, so it is kept, and that is said.
#[test]
fn a_key_that_an_unreadable_connection_may_use_is_said_to_be_kept() {
    covers!(UI: "CON-109");
    let rig = Rig::open();
    rig.add_key("Alpha", Tag::Production, PROJECT);
    let keys = || {
        rig.saved
            .kv
            .entries(RECORDS)
            .into_iter()
            .map(|(key, _)| key)
    };
    let before: Vec<Vec<u8>> = keys().collect();
    copied(&rig, "Alpha", "Twin", Tag::Production);
    let twin = keys()
        .find(|key| key.starts_with(b"connections/") && !before.contains(key))
        .unwrap();
    rig.saved.kv.tamper(RECORDS, twin, vec![1; 40]);
    let saved = rig.saved.after_restart();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(tall());
    assert_says(&mut stage, "cannot be read");
    removes(&rig, &mut stage, "Alpha");
    rig.confirm(&mut stage);
    let kept = "Alpha was removed. Its service account key was kept, because a saved connection \
                that cannot be read may still use it. Settings → Data lists what cannot be read.";
    assert_says(&mut stage, kept);
}

/// Google's answer to a request is how it is learned: nothing is asked about the token itself. What
/// was open with it stays, and goes on with the next one.
#[test]
fn a_token_that_google_takes_no_longer_is_asked_for_anew_and_its_tab_stays() {
    covers!(UI: "CON-028", "CON-053");
    let rig = crate::firestore::stocked();
    let name = "Shop, staging";
    let mut stage = rig.mount(tall());
    crate::firestore::browse(&rig, &mut stage, name);
    rig.click(&mut stage, "TreeItem", "(default)");
    rig.click(&mut stage, "TreeItem", "users");
    assert_says(&mut stage, "2024-02-11T09:30");
    let open = crate::firestore::tabs(&mut stage);
    rig.network.answer(Answer::RefuseAccess);
    rig.network.forget_sent();
    press(&rig, &mut stage, "Refresh");
    let sent = rig.network.sent();
    assert!(!sent.is_empty());
    assert!(
        sent.iter().all(|it| it.starts_with("firestore.")),
        "{sent:?}"
    );
    assert!(rig.network.came_with("synthetic-pasted-token"));
    assert_says(&mut stage, "Needs attention");
    assert_eq!(crate::firestore::tabs(&mut stage), open);

    rig.network.answer(Answer::Reachable);
    press(&rig, &mut stage, "Paste token");
    paste(&rig, &mut stage, "Access token", "synthetic-next-token");
    press(&rig, &mut stage, "Use this token");
    press(&rig, &mut stage, "Done");
    assert!(!says(&mut stage, "Needs attention"));
    assert_eq!(crate::firestore::tabs(&mut stage), open);
    rig.click(&mut stage, "Tab", "users");
    rig.network.forget_sent();
    press(&rig, &mut stage, "Refresh");
    assert!(!rig.network.sent().is_empty());
    assert!(rig.network.came_with("synthetic-next-token"));
    assert_says(&mut stage, "2024-02-11T09:30");
}
