//! Browser tests (W) of what a host of the interface needs of the page beside its canvas
//! (`firecraft_platform_web`), through the probe (`apps/firecraft-web/examples/browser_probe/host.rs`).
//!
//! Not proven here: what a browser shows when a page with the request is left (KC-581), a file
//! dragged in from the system, a real loss of the network, and the machine's clipboard. The events
//! are the page's own, and what a page cannot cause is replaced by a stand-in.

use firecraft_testkit::covers;

use super::adapters::passes;

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_page_asks_before_it_is_left_only_while_an_edit_is_unsaved() {
    covers!(W: "ARC-048");
    passes("host_unsaved").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_page_shown_again_with_an_unsaved_edit_loads_again_without_a_question() {
    covers!(W: "LOC-069", "ARC-048");
    passes("host_shown_again").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_lock_whose_request_was_given_up_stays_with_nobody() {
    covers!(W: "ARC-045");
    passes("host_lock_given_up").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_file_dropped_on_the_page_is_opened_once_and_read_in_pieces() {
    covers!(W: "ARC-048");
    passes("host_drops").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn going_offline_and_coming_back_are_each_told_once() {
    covers!(W: "ARC-048");
    passes("host_online").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_copy_is_written_within_the_click_and_nothing_reads_the_clipboard() {
    covers!(W: "SEC-033");
    passes("host_clipboard").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_change_of_the_browsers_preferences_is_told() {
    covers!(W: "UX-125");
    passes("host_preferences").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_second_tab_takes_the_store_over_only_when_asked_to_and_the_first_lets_go() {
    covers!(W: "ARC-045");
    passes("host_take_over").unwrap_or_else(|problem| panic!("{problem}"));
}
