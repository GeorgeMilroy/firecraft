//! Browser tests (W) of the store's copy before a migration in its own database, the copy deleted
//! with the saved data a deletion removes (LOC-073), the bounded takeover and the signal that a
//! tab lost the store, through the probe's functions of that
//! section (`apps/firecraft-web/examples/browser_probe.rs`). Each test runs one function as
//! `web/adapters.rs` does and fails with its line unless the line starts with `pass:`; the line is
//! recorded for the run's notice either way.

use firecraft_testkit::covers;

use super::adapters::passes;

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_copy_is_made_and_removed_only_by_the_tab_that_holds_the_store() {
    // Two connections as two tabs: after the second raises the condition, the first can neither
    // make the copy nor remove the second's, and no call without a condition is admitted.
    covers!(W: "LOC-022", "ARC-045");
    passes("copy_under_condition").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_copy_cut_short_is_not_taken_for_whole_and_the_holder_replaces_it() {
    covers!(W: "LOC-022", "ARC-045");
    passes("copy_cut_short").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_tab_that_lost_the_store_neither_remakes_nor_removes_the_holder_s_copy() {
    // The store crate itself, with a migration: both ways in which a tab that lost the store
    // reached the copy of the tab that holds it.
    covers!(W: "LOC-022", "ARC-045");
    passes("copy_fence").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_database_of_the_build_before_is_upgraded_in_place_and_a_newer_one_refused() {
    covers!(W: "LOC-022");
    passes("upgrade_from_version_1").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn two_tabs_that_take_the_store_over_at_once_end_with_one_writer() {
    // Whether the two tabs actually met is recorded (the waits each made), not required: the
    // judgement is that each round ends, with no error but the one of a takeover given up, and
    // with exactly one tab able to write.
    covers!(W: "ARC-045");
    passes("bounded_takeover").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_tab_learns_that_its_lock_was_taken_over_and_not_before() {
    covers!(W: "ARC-045");
    passes("lock_lost_future").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_deletion_of_saved_data_deletes_the_copy_which_keeps_nothing_of_it() {
    // A record deleted, then a family cleared, each over a copy a migration left: the copy goes
    // with the deletion and holds no entry after it; a write that deletes nothing leaves it.
    covers!(W: "LOC-073");
    passes("copy_goes_with_deleted_data").unwrap_or_else(|problem| panic!("{problem}"));
}
