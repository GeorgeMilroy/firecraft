//! What is asked for again after it could not be read or saved, and a peek at what is not loaded.

use super::*;
use crate::library::that_asks;
use crate::rig::key::key_file;
use crate::standing::{shop, with_key};
use crate::vault::PASS;
use crate::workspace::{without_its_query, without_tabs};

#[test]
fn what_was_not_read_is_asked_for_again() {
    covers!(UI: "PRD-010", "UX-121", "UX-024", "UX-312", "SEC-076", "FS-057");
    let tabs = stocked();
    let mut walk = Walk::over(&tabs, without_tabs(&tabs), "rest");
    let read = |w: &mut Walk| w.stage.tree().all("Tab").count() > 0;
    walk.does("Action::ReadTabsAgain", button("Try again"), read);

    let query = stocked();
    let stage = without_its_query(&query);
    let mut walk = walk.goes_on(&query, stage);
    let read = told_of("Loading it runs its query again");
    walk.does("Reading::ReadQueryAgain", button("Try again"), read);

    let peeks = stocked();
    let mut walk = walk.goes_on(&peeks, peeks.mount(first()));
    peeked(&mut walk);

    let asks_first = stocked();
    let mut walk = walk.goes_on(&asks_first, that_asks(&asks_first));
    let w = &mut walk;
    w.button("Run");
    let settles = |w: &mut Walk| {
        w.types("40");
        w.button("Run");
    };
    w.does("Reading::Settle", settles, status("3 documents"));

    let (keys, stage) = with_key();
    let mut walk = walk.goes_on(&keys, stage);
    let w = &mut walk;
    w.does("Action::SaveKey", button("Save on this device…"), asks());
    let key = key_file(
        &shop(w.rig).principal.expect("it has an account").details,
        1,
    );
    w.tab_to("PasswordInput", "Text of the key file");
    w.stage.set_clipboard(&key);
    w.press("secondary-v");
    w.tab_to("PasswordInput", "Passphrase");
    w.types(PASS);
    w.button("Save the key");
    w.rig.derive(&mut w.stage);
    assert!(w.says("is saved in this browser"));
    walk.end();
}

/// A document that is not loaded in the tab, and a typed database that was not saved.
fn peeked(w: &mut Walk) {
    w.collection("teams");
    w.item("users");
    w.press("right");
    w.item("ada");
    w.rig.network.gate.hold();
    w.menu("shift-f10", "Peek");
    let stop = gone("Button", "Stop");
    w.does("Reading::StopPeek", button("Stop"), stop);
    w.rig.network.gate.release();
    let read = button("Try again");
    w.does("Reading::ReadPeek", read, told_of("newsletter"));
    w.press("escape");
    let after = |w: &mut Walk| {
        w.item("ada");
        w.menu("shift-f10", "Start after this document");
    };
    w.does("Reading::StartAfterNamed", after, there("Group", "Start"));

    w.item("Open a database by its ID");
    w.press("enter");
    w.tab_to("TextInput", "Database ID");
    w.types("archive");
    w.rig.saved.kv.cut_after(0);
    w.press("enter");
    w.rig.saved.kv.restore();
    let again = |w: &mut Walk| {
        w.item("Save archive again");
        w.press("enter");
    };
    let saved = gone("TreeItem", "Save archive again");
    w.does("Reading::SaveTyped", again, saved);
}
