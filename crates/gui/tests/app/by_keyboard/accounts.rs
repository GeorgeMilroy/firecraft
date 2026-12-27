//! The Google accounts and those of the Google Cloud CLI.

use std::time::Duration;

use super::*;
use crate::rig::network::Answer;
use crate::rig::window;

const PROJECTS: &str = "https://www.googleapis.com/auth/cloud-platform";

#[test]
fn the_accounts() {
    covers!(UI: "PRD-010", "UX-121", "UX-363", "CON-024", "CON-106", "CON-130");
    let rig = Rig::open();
    rig.sign_in();
    let mut walk = Walk::begin(&rig, "accounts");
    let w = &mut walk;
    let list = there("Button", "Type a project ID");
    w.does("Action::ListProjects", button("Show projects"), list);
    w.does(
        "Action::AddFromAccount",
        button("Type a project ID"),
        asks(),
    );
    w.press("escape");
    w.rig.network.gate.hold();
    w.button("Refresh the project list");
    w.does(
        "Action::CancelProjectList",
        button("Cancel the listing"),
        told_of("The listing was cancelled."),
    );
    w.rig.network.gate.release();
    w.tab_to("Button", "Sign out");
    let out = |w: &mut Walk| w.rig.accounts().is_empty();
    w.asks(
        "Action::SignOut",
        button("Sign out"),
        button("Sign out"),
        out,
    );

    // One that did not grant the listing.
    let narrow = Rig::open();
    let datastore = "https://www.googleapis.com/auth/datastore";
    narrow.network.signs_in("next@example.com", &[datastore]);
    narrow.sign_in();
    let mut walk = walk.goes_on(&narrow, narrow.mount(first()));
    walk.does("Action::GrantAccess", button("Grant access"), asks());

    // One whose sign-in ended, and one whose client is refused.
    let ended = Rig::open();
    let mut walk = walk.goes_on(&ended, refused(&ended, Answer::RefuseTokens));
    walk.does("Action::SignInAgain", button("Sign in again"), asks());
    let without = Rig::open();
    let mut walk = walk.goes_on(&without, refused(&without, Answer::RefuseClient));
    walk.does("Action::SupplyClient", button("Supply the client"), asks());

    let named = Rig::open();
    let mut walk = walk.goes_on(&named, named.mount(window(1_280.0, 1_600.0)));
    of_the_cli(&mut walk);
    let waits = Rig::open();
    let mut walk = walk.goes_on(&waits, waits.mount(window(1_280.0, 1_600.0)));
    unknown(&mut walk);
    let wait = button("Keep waiting");
    let later = gone("Button", "Keep waiting");
    walk.does("Action::KeepWaiting", wait, later);
    walk.end();
}

/// Home with an account that Google answers so from now on.
fn refused(rig: &Rig, answer: Answer) -> Stage<AppView> {
    rig.sign_in();
    rig.network.answer(answer);
    rig.clock.advance(Duration::from_secs(7_200));
    let mut stage = rig.mount(first());
    rig.click(&mut stage, "Button", "Show projects");
    rig.network.answer(Answer::Reachable);
    stage
}

/// The Google Cloud CLI names `address` from now on, or no account.
fn names(w: &mut Walk, address: &str) {
    w.rig.network.signs_in(address, &[PROJECTS]);
    w.rig.with_gcloud(true);
}

fn tests(w: &mut Walk) {
    w.rig.clock.advance(Duration::from_secs(7_200));
    w.button("Test again");
}

/// A connection of the Google Cloud CLI whose account was not known, and which it names now.
fn unknown(w: &mut Walk) {
    names(w, "");
    w.button("Add project");
    w.button("Use the Google Cloud CLI sign-in");
    w.button("Run this program");
    w.tab_to("TextInput", "Project ID");
    w.types(crate::rig::PROJECT);
    w.tab_to("RadioButton", "");
    w.goes_to("right", "RadioButton", "Development");
    w.button("Keep and test");
    w.button("Done");
    names(w, "two@example.com");
    tests(w);
}

fn of_the_cli(w: &mut Walk) {
    unknown(w);
    let account = |w: &mut Walk| {
        let mut all = w.rig.connections();
        let found = all.pop().and_then(|it| it.principal);
        found.map(|it| it.shown)
    };
    let uses = |name: &'static str| move |w: &mut Walk| account(w).as_deref() == Some(name);
    let two = uses("two@example.com");
    w.does("Action::ConfirmAccount", button("Use this account"), two);
    names(w, "three@example.com");
    tests(w);
    w.tab_to("Button", "Use this account");
    w.asks(
        "Action::SwitchAccount",
        button("Use this account"),
        button("Use this account"),
        uses("three@example.com"),
    );
    w.does(
        "Action::RefreshProjects",
        button("Refresh the project list"),
        told_of("The credential reaches 2 projects."),
    );
}
