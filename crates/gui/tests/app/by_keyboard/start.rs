//! The first start, saved data that is locked or held elsewhere, and what protects it.

use firecraft_ports::fakes::block_on;
use firecraft_ports::system::process::SignInFiles;
use firecraft_ports::{InstanceLock as _, PlatformKind};

use super::*;
use crate::rig::{Saved, window};
use crate::vault::{PASS, protected, web};

#[test]
fn the_first_start_and_the_saved_data() {
    covers!(UI: "PRD-010", "UX-121", "UX-165", "SEC-129", "ARC-045");
    let new = Rig::new();
    let mut walk = Walk::begin(&new, "start");
    let home = there("Heading", "No projects yet");
    walk.does("Action::LeaveFirstStart", press("escape"), home);

    let found = Rig::new();
    found.with_gcloud(false);
    found.process.set_sign_in_files(SignInFiles {
        application_default_credentials: true,
        credentials_file: None,
    });
    let mut walk = walk.goes_on(&found, found.mount(first()));
    walk.does(
        "Action::AddFound",
        button("Use the Google Cloud CLI found"),
        there("Button", "Run this program"),
    );

    let saved = Saved::new();
    let other = block_on(saved.lock.try_acquire()).unwrap().unwrap();
    let held = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut walk = walk.goes_on(&held, held.mount(first()));
    drop(other);
    let is_open = |w: &mut Walk| w.rig.engine.store_state().is_open();
    walk.does("Action::TryStoreAgain", button("Try again"), is_open);

    let saved = Saved::in_browser();
    let other = block_on(saved.lock.try_acquire()).unwrap().unwrap();
    let held = Rig::over(PlatformKind::Web, Some(&saved));
    *held.other_tab.lock().unwrap() = other;
    let mut walk = walk.goes_on(&held, held.mount(first()));
    walk.does("Action::TakeStoreOver", button("Take over"), is_open);

    let saved = protected();
    let locked = web(&saved);
    let mut walk = walk.goes_on(&locked, locked.mount(first()));
    walk.does(
        "Action::GoOnWithoutSavedData",
        button("Continue without saved data"),
        told_of("You went on without the saved data"),
    );

    let saved = Saved::in_browser();
    let open = web(&saved);
    let mut walk = walk.goes_on(&open, open.mount(window(1_280.0, 3_000.0)));
    passphrases(&mut walk);
    walk.end();
}

const OTHER: &str = "synthetic passphrase two";

fn passphrases(w: &mut Walk) {
    let fills = |w: &mut Walk, all: &[(&str, &str)], send: &str| {
        for (label, text) in all {
            w.tab_to("PasswordInput", label);
            w.types(text);
        }
        w.button(send);
        w.rig.derive(&mut w.stage);
    };
    w.press("escape");
    w.press("secondary-,");
    w.button("Data");
    let set = |w: &mut Walk| {
        w.button("Set a passphrase");
        let all = [("New passphrase", PASS), ("New passphrase again", PASS)];
        fills(w, &all, "Set passphrase");
    };
    w.does("Deed::Set", set, told_of("The passphrase is set."));
    let change = |w: &mut Walk| {
        w.button("Change passphrase");
        let all = [
            ("Current passphrase", PASS),
            ("New passphrase", OTHER),
            ("New passphrase again", OTHER),
        ];
        fills(w, &all, "Change passphrase");
    };
    let changed = told_of("The passphrase was changed.");
    w.does("Deed::Change", change, changed);
    let remove = |w: &mut Walk| {
        w.button("Remove passphrase");
        fills(w, &[("Current passphrase", OTHER)], "Remove passphrase");
    };
    let removed = told_of("The passphrase was removed");
    w.does("Deed::Remove", remove, removed);
}
