//! Browser tests (W) of the app's store as the app opens it: the engine with the store's and
//! the network's adapters of `apps/firecraft-web/src/store.rs`, through the probe's `app`
//! functions (`apps/firecraft-web/examples/browser_probe.rs`).
//!
//! Each probe function answers one line, `pass: …` or `fail: …`, recorded for the run's notice as
//! `<verdict> <Browser> <function>: <what it found>`.

use firecraft_testkit::covers;

use super::adapters::passes;
use super::prototype::{reload, reload_problems};
use super::vault::{line_of, record, session_with};

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_apps_store_survives_a_reload() {
    // A new store with a setting written to it; after a reload, a new engine opens the store
    // that exists (`created: false`), whose keys are still in IndexedDB, and reads the setting.
    covers!(W: "LOC-067", "SEC-125");
    let mut session = session_with(Vec::new()).unwrap_or_else(|problem| panic!("{problem}"));
    let kept = line_of(&mut session, "app_store_keep", "fc-app");
    let kept = record(&session, "app_store_keep", &kept);
    let reloaded = reload(&mut session);
    let problems = reload_problems(&reloaded);
    let reopened = line_of(&mut session, "app_store_reopened", "fc-app");
    let reopened = if problems.is_empty() {
        reopened
    } else {
        format!("fail: {} | {reloaded} | {reopened}", problems.join("; "))
    };
    let reopened = record(&session, "app_store_reopened", &reopened);
    kept.and(reopened)
        .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_second_tab_cannot_write_and_a_tab_that_lost_the_store_drops_no_key() {
    // A second engine on the origin finds the store held (the Web Lock) and its change is
    // refused; the key protector's `forget` and `retain` under an epoch that no longer holds
    // delete nothing and fail with `kv.precondition.failed`, and under the epoch held delete
    // what they name (the test kit's rule, `firecraft_testkit::keys`).
    covers!(W: "ARC-045", "LOC-067");
    passes("app_second_tab").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn erasing_all_data_leaves_no_database_and_returns_to_a_new_store_without_a_reload() {
    // **Erase all data**, confirmed: the browser lists no `firecraft` database, the store is
    // closed, and opening it again in the same document makes a new one with the default
    // settings (SEC-092).
    covers!(W: "LOC-067");
    passes("app_erase").unwrap_or_else(|problem| panic!("{problem}"));
}
