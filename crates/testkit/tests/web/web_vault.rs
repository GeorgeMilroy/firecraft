//! Browser tests (W) of the passphrase of the web vault (SEC-078, SEC-129, SEC-130, ADR-0018),
//! through the probe's functions of `apps/firecraft-web/examples/browser_probe/web_vault.rs`: the
//! app's engine and adapters over three documents, and the adapters and the store on databases of
//! the probe's own. The unit tests show the same rules over the ports' fakes; these show that the
//! browser's WebCrypto and IndexedDB keep them.
//!
//! Each probe function answers one line, recorded as `<verdict> <Browser> <function>: <rest>`.

use firecraft_testkit::covers;

use super::adapters::passes;
use super::prototype::{reload, reload_problems};
use super::session::secrets_file;
use super::vault::{line_of, record, session_with};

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
    let secrets = secrets_file().unwrap_or_else(|problem| panic!("{problem}"));
    let mut session = session_with(vec![secrets]).unwrap_or_else(|problem| panic!("{problem}"));
    let mut outcome = Ok(());
    for (index, function) in ["web_vault_set", "web_vault_reloaded", "web_vault_changed"]
        .into_iter()
        .enumerate()
    {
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
    outcome.unwrap_or_else(|problem| panic!("{problem}"));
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
fn a_passphrase_set_or_changed_in_a_batch_that_does_not_commit_changes_nothing() {
    covers!(W: "SEC-130", "ARC-045");
    passes("web_vault_interrupted").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_copy_before_a_migration_follows_the_passphrase_and_goes_with_deleted_data() {
    covers!(W: "LOC-073", "SEC-130");
    passes("web_vault_copy").unwrap_or_else(|problem| panic!("{problem}"));
}
