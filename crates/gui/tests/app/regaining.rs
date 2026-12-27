//! A connection that lost its Google account is given one: a saved account or a new sign-in, which
//! the user chooses for this connection, and which is tested with its project before it is kept
//! (LOC-041, CON-101, CON-106).

use firecraft_engine::commands::connections::{AddProject, AddProjectParams};
use firecraft_engine::connections::view::{ConnectionState, ConnectionView, Tag};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use serde_json::json;

use crate::adding::paste;
use crate::elsewhere::{changed, imported, turned};
use crate::pictures::pictures;
use crate::questions::in_dialog;
use crate::rig::network::Answer;
use crate::rig::{ADDRESS, CLIENT_ID, OTHER_PROJECT, PROJECT, Rig, window};
use crate::say::{assert_says, enabled, has, says};
use crate::shell::{is_sound, is_walked, windows};

const SHOP: &str = "Shop";
const OTHER_ADDRESS: &str = "next-longer@example.com";
const DATA: &str = "https://www.googleapis.com/auth/datastore";
const GIVE: &str = "Test and use this account";
const FIRST: &str = "Sign in with a Google account";
const ANOTHER: &str = "Sign in with another account";
const SUPPLY: &str = "Supply the client";

/// The connection of an account that was signed out without it, since its tag changed meanwhile.
fn stranded(rig: &Rig) -> Stage<AppView> {
    let account = rig.sign_in();
    rig.call::<AddProject>(AddProjectParams {
        from: None,
        account: Some(account.id),
        project_id: PROJECT.to_owned(),
        name: Some(SHOP.to_owned()),
        environment: Some(Tag::Development),
        read_only: true,
    })
    .unwrap();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    rig.click(&mut stage, "Button", "Sign out");
    rig.network.gate.hold();
    rig.confirm(&mut stage);
    changed(rig, SHOP, &json!({"environment": "staging"}));
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(rig.accounts().is_empty());
    assert!(lacks_one(&only(rig)));
    rig.network.forget_sent();
    stage
}

fn only(rig: &Rig) -> ConnectionView {
    let mut all = rig.connections();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn lacks_one(view: &ConnectionView) -> bool {
    view.credential.is_none() && matches!(view.state, ConnectionState::CredentialNeeded { .. })
}

/// Opens the choice of an account from the connection's menu.
fn opens(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", &format!("Actions for {SHOP}"));
    rig.click(stage, "MenuItem", "Sign in");
    assert_says(stage, &format!("Google account for {SHOP}"));
}

/// Signs `address` in from the open dialog, and keeps the account.
fn signs_in(rig: &Rig, stage: &mut Stage<AppView>, address: &str) {
    rig.network.signs_in(address, &[DATA]);
    let is_first = rig.accounts().is_empty();
    rig.click(stage, "Button", if is_first { FIRST } else { ANOTHER });
    rig.click(stage, "Button", "Continue");
    rig.click(stage, "Button", "Continue in your browser");
    rig.click(stage, "Button", "Keep this account");
}

#[test]
fn a_connection_gets_the_account_that_signed_in_again_only_when_the_user_says_so() {
    covers!(UI: "LOC-041", "CON-106", "CON-101");
    let rig = Rig::open();
    let mut stage = stranded(&rig);
    let before = only(&rig);
    opens(&rig, &mut stage);
    for shown in [
        SHOP,
        PROJECT,
        "Staging",
        "It used someone@example.com before.",
    ] {
        assert_says(&mut stage, shown);
    }
    assert_says(&mut stage, "No Google account is signed in on this device.");
    assert!(!enabled(&mut stage, GIVE));
    assert!(rig.network.sent().is_empty());

    signs_in(&rig, &mut stage, ADDRESS);
    assert_eq!(rig.accounts().len(), 1);
    assert_eq!(only(&rig), before, "signing in gives it nothing");
    assert_says(&mut stage, &format!("Google account for {SHOP}"));
    assert!(has(
        &mut stage,
        "RadioButton",
        &format!("{ADDRESS} (client My client)")
    ));

    rig.click(&mut stage, "Button", GIVE);
    assert_says(&mut stage, "Shop uses the new credential.");
    let now = only(&rig);
    assert_eq!(now.state, ConnectionState::Ready);
    assert_eq!(now.credential.as_ref(), Some(&rig.accounts()[0].id));
    let settings = |view: &ConnectionView| {
        let project = view.project_id.clone();
        (view.name.clone(), project, view.environment, view.read_only)
    };
    assert_eq!(settings(&now), settings(&before));
    rig.click(&mut stage, "Button", "Done");
}

/// The dialog opens from the overview too, and any account can be chosen; one that is not the one
/// from before is asked about, with both addresses and the tag of the connection.
#[test]
fn another_account_is_asked_about_before_it_is_tested() {
    covers!(UI: "LOC-041", "CON-101", "SEC-051");
    let rig = Rig::open();
    let mut stage = stranded(&rig);
    let before = only(&rig);
    rig.open_project(&mut stage, SHOP);
    rig.click(&mut stage, "Button", "Sign in");
    pictures(&rig, &mut stage, "give-account-none", true);
    signs_in(&rig, &mut stage, ADDRESS);
    signs_in(&rig, &mut stage, OTHER_ADDRESS);
    pictures(&rig, &mut stage, "give-account", false);
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("give-account", setup, &mut stage);
        is_walked("give-account", setup.width, &mut stage);
    }
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    for give in [false, true] {
        rig.network.forget_sent();
        rig.click(&mut stage, "Button", GIVE);
        assert_says(&mut stage, "Give Shop this account?");
        for shown in [ADDRESS, OTHER_ADDRESS, "Staging", PROJECT] {
            assert_says(&mut stage, shown);
        }
        assert!(rig.network.sent().is_empty(), "nothing is tested before");
        if give {
            pictures(&rig, &mut stage, "give-account-asked", true);
            rig.confirm(&mut stage);
        } else {
            rig.press(&mut stage, "escape");
            assert_says(&mut stage, "The connection was not given the account.");
            assert_eq!(only(&rig), before);
        }
    }
    assert_says(&mut stage, "Shop uses the new credential.");
    pictures(&rig, &mut stage, "give-account-done", true);
    assert_eq!(only(&rig).principal.unwrap().shown, OTHER_ADDRESS);
}

#[test]
fn an_account_that_cannot_reach_the_project_leaves_the_connection_as_it_is() {
    covers!(UI: "LOC-041", "CON-101", "CON-103");
    let rig = Rig::open();
    let mut stage = stranded(&rig);
    let before = only(&rig);
    opens(&rig, &mut stage);
    signs_in(&rig, &mut stage, ADDRESS);
    const REFUSED: &str = "Google refused someone@example.com every service";
    for (answer, said, of_each) in [
        (
            Answer::Unreachable,
            "could not be reached with someone@example.com",
            "No usable answer",
        ),
        (
            Answer::RefuseTokens,
            "Sign in with this account again.",
            "auth.google.renewal.grant_ended",
        ),
        (
            Answer::Refused,
            REFUSED,
            "the permission firebase.projects.list is missing",
        ),
        (
            Answer::Disabled,
            REFUSED,
            "gcloud services enable firestore.googleapis.com --project=demo-project",
        ),
    ] {
        rig.network.answer(answer);
        rig.click(&mut stage, "Button", GIVE);
        assert_says(&mut stage, said);
        assert_says(&mut stage, "The test of each service");
        assert_says(&mut stage, of_each);
        assert_says(&mut stage, "The connection Shop was left as it is.");
        assert_eq!(only(&rig), before);
    }
    pictures(&rig, &mut stage, "give-account-refused", true);
    // The choice stays, to be tried again.
    rig.network.answer(Answer::Reachable);
    rig.click(&mut stage, "Button", GIVE);
    assert_says(&mut stage, "Shop uses the new credential.");
}

/// An account whose sign-in Google ended signs in again from the same dialog, and is given then.
#[test]
fn an_account_whose_sign_in_ended_signs_in_again_and_is_given() {
    covers!(UI: "CON-101", "CON-130");
    let rig = Rig::open();
    let mut stage = stranded(&rig);
    opens(&rig, &mut stage);
    signs_in(&rig, &mut stage, ADDRESS);
    rig.network.answer(Answer::RefuseTokens);
    rig.click(&mut stage, "Button", GIVE);
    assert_says(&mut stage, "Sign in with this account again.");
    assert!(!says(&mut stage, "could not be reached"));
    rig.network.answer(Answer::Reachable);
    rig.network.signs_in(ADDRESS, &[DATA]);
    rig.click(&mut stage, "Button", ANOTHER);
    rig.click(&mut stage, "Button", "Continue");
    rig.click(&mut stage, "Button", "Continue in your browser");
    assert_says(&mut stage, &format!("Google account for {SHOP}"));
    rig.click(&mut stage, "Button", GIVE);
    assert_says(&mut stage, "Shop uses the new credential.");
    assert_eq!(rig.accounts().len(), 1);
}

/// Presses the dialog's own offer to supply the client, which Home offers behind it too.
fn supply_here(rig: &Rig, stage: &mut Stage<AppView>) {
    let tree = stage.tree();
    let of_name = |node: &&Node| node.role == "Button" && node.name == SUPPLY;
    let offers: Vec<&Node> = tree.nodes.iter().filter(of_name).collect();
    let [_, in_dialog] = offers[..] else {
        panic!("one on Home and one in the dialog: {}", offers.len());
    };
    stage.click(in_dialog);
    rig.settle(stage);
}

/// Types the client again with its next secret, and saves it.
fn supplies(rig: &Rig, stage: &mut Stage<AppView>) {
    paste(rig, stage, "Client ID", CLIENT_ID);
    paste(rig, stage, "Client secret", "synthetic-next-secret");
    rig.click(stage, "Button", "Use this ID and secret");
    paste(rig, stage, "Name of the client", "My client");
    rig.click(stage, "Button", "Save the client");
}

/// An account whose client Google refused says so on Home, where the client is supplied, and in the
/// dialog that found it out, which offers the same and comes back to the account. Either way the
/// account can be given then. It says so also when it never granted the listing of its projects.
#[test]
fn an_account_whose_client_was_refused_is_given_once_the_client_is_supplied() {
    covers!(UI: "CON-101", "CON-130", "CON-133");
    for on_home in [true, false] {
        let rig = Rig::open();
        let mut stage = stranded(&rig);
        opens(&rig, &mut stage);
        signs_in(&rig, &mut stage, ADDRESS);
        assert!(!rig.accounts()[0].lists_projects);
        assert!(!has(&mut stage, "Button", SUPPLY));
        rig.network.answer(Answer::RefuseClient);
        rig.click(&mut stage, "Button", GIVE);
        assert_says(
            &mut stage,
            "Supply the client again, here or at the account on Home.",
        );
        assert!(lacks_one(&only(&rig)));
        if on_home {
            rig.press(&mut stage, "escape");
            let row = format!("{ADDRESS}, Google account, client My client");
            assert_says(&mut stage, &format!("{row}, needs attention"));
            rig.click(&mut stage, "Button", SUPPLY);
            supplies(&rig, &mut stage);
            rig.press(&mut stage, "escape");
            assert!(!says(&mut stage, &format!("{row}, needs attention")));
            opens(&rig, &mut stage);
            rig.click(
                &mut stage,
                "RadioButton",
                &format!("{ADDRESS} (client My client)"),
            );
        } else {
            pictures(&rig, &mut stage, "give-account-client", true);
            supply_here(&rig, &mut stage);
            rig.click(&mut stage, "Button", "Back to the accounts");
            assert_says(&mut stage, &format!("Google account for {SHOP}"));
            supply_here(&rig, &mut stage);
            supplies(&rig, &mut stage);
            assert_says(&mut stage, &format!("Google account for {SHOP}"));
            assert_says(&mut stage, "If you pasted the client file or its secret");
        }
        assert!(!has(&mut stage, "Button", SUPPLY));
        assert!(lacks_one(&only(&rig)), "nothing is given by itself");
        rig.click(&mut stage, "Button", GIVE);
        assert_says(&mut stage, "Shop uses the new credential.");
        assert_eq!(rig.accounts().len(), 1);
    }
}

/// The account is chosen for the connection as it is shown: with another tag or name it is chosen
/// anew, and one that leads elsewhere gets none. The engine refuses what was not seen in time.
#[test]
fn an_account_is_not_given_to_what_the_connection_was_changed_into() {
    covers!(UI: "LOC-041", "SEC-051");
    let production = json!({"environment": "production"});
    let writable = json!({"read_only": false});
    let quota = json!({"quota_project": {"kind": "project", "project_id": "demo-third"}});
    for seen in [true, false] {
        for (change, now) in [
            (None, ""),
            (Some(&production), "Production"),
            (Some(&writable), "Allowed, the connection is not read-only"),
            (Some(&quota), "demo-third"),
        ] {
            let elsewhere = change.is_none();
            let rig = Rig::open();
            let mut stage = stranded(&rig);
            opens(&rig, &mut stage);
            signs_in(&rig, &mut stage, ADDRESS);
            let button = stage.tree().starting("Button", GIVE);
            assert!(!button.disabled);
            rig.read(&mut stage);
            rig.network.forget_sent();
            if let Some(change) = change {
                changed(&rig, SHOP, change);
            } else {
                turned(&rig, SHOP);
            }
            if seen {
                rig.settle(&mut stage);
                assert!(!enabled(&mut stage, GIVE));
            } else {
                stage.click(&button);
                rig.settle(&mut stage);
            }
            assert!(lacks_one(&only(&rig)));
            assert!(rig.network.sent().is_empty());
            if elsewhere {
                assert_eq!(only(&rig).project_id, OTHER_PROJECT);
                assert_says(&mut stage, "leads elsewhere now");
            } else {
                assert_says(&mut stage, now);
                assert!(!enabled(&mut stage, GIVE));
                assert_says(&mut stage, "was changed meanwhile");
                rig.click(
                    &mut stage,
                    "RadioButton",
                    &format!("{ADDRESS} (client My client)"),
                );
                rig.click(&mut stage, "Button", GIVE);
                assert_says(&mut stage, "Shop uses the new credential.");
            }
        }
    }
}

/// The same for a connection that has another name by then, whether this window saw it or not.
#[test]
fn an_account_is_not_given_to_a_connection_of_another_name() {
    covers!(UI: "LOC-041", "CON-101");
    for seen in [true, false] {
        let rig = Rig::open();
        let mut stage = stranded(&rig);
        opens(&rig, &mut stage);
        signs_in(&rig, &mut stage, ADDRESS);
        let button = stage.tree().starting("Button", GIVE);
        assert!(!button.disabled);
        rig.read(&mut stage);
        rig.network.forget_sent();
        changed(&rig, SHOP, &json!({"name": "Store"}));
        if !seen {
            stage.click(&button);
        }
        rig.settle(&mut stage);
        assert!(lacks_one(&only(&rig)));
        assert!(rig.network.sent().is_empty());
        assert_says(&mut stage, "Store was changed meanwhile");
        assert!(!enabled(&mut stage, GIVE));
    }
}

/// A file can bring a connection that changes data and counts its requests against another project:
/// both are shown before an account is given to it, and in the question.
#[test]
fn what_an_imported_connection_lets_an_account_do_is_shown_first() {
    covers!(UI: "CON-101", "LOC-041");
    let (writes, quota) = ("Allowed, the connection is not read-only", "demo-billing");
    let rig = Rig::open();
    let mut stage = stranded(&rig);
    opens(&rig, &mut stage);
    assert_says(&mut stage, "Refused, the connection is read-only");
    assert!(!says(&mut stage, "Quota project"), "it is its own");
    rig.press(&mut stage, "escape");
    imported(
        &rig,
        SHOP,
        &json!({
            "readOnly": false, "principal": OTHER_ADDRESS,
            "quotaProject": {"kind": "project", "projectId": quota},
        }),
    );
    rig.settle(&mut stage);
    opens(&rig, &mut stage);
    for shown in [writes, "Quota project", quota] {
        assert_says(&mut stage, shown);
    }
    let claim = "It names next-longer@example.com, which for an imported connection is only what";
    assert_says(&mut stage, claim);
    assert!(!says(&mut stage, "It used"));
    // The very account that the file names is asked about too.
    signs_in(&rig, &mut stage, OTHER_ADDRESS);
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", GIVE);
    assert_says(&mut stage, "Give Shop this account?");
    for shown in [writes, quota, claim, "Not known"] {
        assert!(in_dialog(&mut stage, shown), "{shown}");
    }
    assert!(rig.network.sent().is_empty());
    pictures(&rig, &mut stage, "give-account-claimed", true);
    rig.confirm(&mut stage);
    assert_says(&mut stage, "Shop uses the new credential.");
}

/// The sign-in of another account can be left: the choice is as it was, and nothing is kept.
#[test]
fn a_sign_in_that_is_left_leads_back_to_the_accounts() {
    covers!(UI: "LOC-041", "CON-132");
    let rig = Rig::open();
    let mut stage = stranded(&rig);
    opens(&rig, &mut stage);
    rig.click(&mut stage, "Button", FIRST);
    assert_says(&mut stage, "Choose the OAuth client to sign in with.");
    rig.click(&mut stage, "Button", "Back to the accounts");
    assert_says(&mut stage, "No Google account is signed in on this device.");
    rig.click(&mut stage, "Button", FIRST);
    rig.click(&mut stage, "Button", "Continue");
    rig.click(&mut stage, "Button", "Continue in your browser");
    rig.click(&mut stage, "Button", "Don't keep");
    assert_says(&mut stage, "Nothing was kept.");
    assert!(!has(&mut stage, "Button", "Done"));
    rig.click(&mut stage, "Button", "Back to the accounts");
    assert!(!says(&mut stage, "Nothing was kept."));
    assert!(!enabled(&mut stage, GIVE));
    assert!(rig.accounts().is_empty());
    assert!(lacks_one(&only(&rig)));
}
