//! Browser tests (W) of the passphrase of the web vault (SEC-078, SEC-129, SEC-130, ADR-0018),
//! through the probe's functions of `apps/firecraft-web/examples/browser_probe/web_vault.rs`: the
//! app's engine and adapters over three documents, and the adapters and the store on databases of
//! the probe's own. The unit tests show the same rules over the ports' fakes; these show that the
//! browser's WebCrypto and IndexedDB keep them.
//!
//! One part of SEC-130's browser test is not here: a remote write started while a passphrase is
//! being set, which must wait and whose activity entry must survive. No command of the app writes
//! remote data yet.
//!
//! Each probe function answers one line, recorded as `<verdict> <Browser> <function>: <rest>`.

use firecraft_testkit::covers;

use super::adapters::passes;
use super::prototype::{reload, reload_problems};
use super::session::secrets_file;
use super::vault::{line_of, record, session_with};

/// Runs `functions` one after the other, each in a document of its own, with the page loaded again
/// between them and the secrets the test made at hand, and records the line of each.
fn in_documents(functions: &[&str]) -> Result<(), String> {
    let mut session = session_with(vec![secrets_file()?])?;
    let mut outcome = Ok(());
    for (index, function) in functions.iter().enumerate() {
        let mut problems = Vec::new();
        if index > 0 {
            problems = reload_problems(&reload(&mut session));
        }
        let line = line_of(&mut session, function, "fc-web-vault");
        let line = if problems.is_empty() {
            line
        } else {
            format!("fail: {} | {line}", problems.join("; "))
        };
        outcome = outcome.and(record(&session, function, &line));
    }
    outcome
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_browser_makes_the_wrapped_key_of_the_vector_and_opens_it_under_its_name_alone() {
    // The derivation compiled to WebAssembly and WebCrypto's `wrapKey` give, byte for byte, what
    // the desktop's two implementations give (ADR-0018, decision 6).
    covers!(W: "SEC-078");
    passes("web_vault_vector").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_passphrase_is_the_same_in_every_form_it_can_be_typed_in() {
    covers!(W: "SEC-078");
    passes("web_vault_nfc").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_store_under_a_passphrase_is_locked_by_a_reload_and_opened_by_the_passphrase() {
    // Three documents. The first sets a passphrase over a store with a setting and a service
    // account connection and saves its key; the second finds the store locked, refuses a wrong
    // passphrase, unlocks, signs with the saved key and finds no secret in the database; the
    // third changes the passphrase and removes it.
    covers!(W: "SEC-078", "SEC-129", "SEC-130", "SEC-076");
    in_documents(&["web_vault_set", "web_vault_reloaded", "web_vault_changed"])
        .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_stored_cost_outside_the_bounds_is_refused() {
    covers!(W: "SEC-078", "SEC-129");
    passes("web_vault_costs").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_wrapped_key_put_under_another_name_opens_nothing() {
    covers!(W: "SEC-078");
    passes("web_vault_moved_key").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_passphrase_set_changed_or_removed_in_a_batch_that_does_not_commit_changes_nothing() {
    covers!(W: "SEC-130", "ARC-045");
    passes("web_vault_interrupted").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_copy_before_a_migration_follows_the_passphrase_and_goes_with_deleted_data() {
    covers!(W: "LOC-073", "SEC-130");
    passes("web_vault_copy").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn after_an_unlock_the_memory_holds_neither_the_derived_key_nor_a_block_of_the_derivation() {
    // Around the document's first derivation, and after a set and an unlock. The searches of the
    // memory are shown to find a key, a half of one and a block that are there.
    covers!(W: "SEC-078");
    passes("web_vault_memory").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn script_can_read_no_key_a_session_holds_and_the_derived_key_is_imported_per_use() {
    // After a set, a family's first write, a saved credential and an unlock.
    covers!(W: "SEC-078");
    in_documents(&["web_vault_handles"]).unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_passphrase_is_set_over_a_store_of_32_mib_and_no_record_is_lost() {
    covers!(W: "SEC-130");
    passes("web_vault_large").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_page_left_during_a_set_a_change_or_a_removal_leaves_the_store_as_it_was() {
    // Four documents. Each of the first three is left while the one batch of a set, a change and
    // a removal is in flight, and the next finds the store as it was before.
    covers!(W: "SEC-130");
    in_documents(&[
        "web_vault_left_set",
        "web_vault_left_change",
        "web_vault_left_removal",
        "web_vault_left_last",
    ])
    .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_store_taken_over_during_a_set_a_change_or_a_removal_is_in_one_state_or_the_other() {
    // The second tab is a second set of adapters in one document, with keys and a database
    // connection of its own.
    covers!(W: "SEC-130", "ARC-045");
    passes("web_vault_taken_over").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn another_tabs_change_or_removal_of_the_passphrase_is_taken_up_without_a_reload() {
    covers!(W: "SEC-129", "SEC-130");
    passes("web_vault_tabs").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_saved_key_is_left_alone_below_the_root_and_goes_from_the_signer_with_an_erasure() {
    // SEC-079 is not claimed: its web test serves the app below the root, which this one does not.
    covers!(W: "SEC-078");
    in_documents(&["web_vault_saved_keys"]).unwrap_or_else(|problem| panic!("{problem}"));
}
