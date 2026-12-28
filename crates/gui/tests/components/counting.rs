//! Whether the tests that count what is read do count.

use firecraft_testkit::covers;
use firecraft_ui_core::data_views::list::{touch, touched};

/// Reads are counted with debug assertions only, and without them the tests that compare counts
/// pass with nothing compared. The benchmarks are measured in such a build, with a profile of their
/// own. Nextest names its profile to each test; without nextest there is no gate to hold.
#[test]
fn the_tests_of_the_gate_are_built_with_debug_assertions() {
    covers!("QA-093");
    if std::env::var_os("NEXTEST_PROFILE").is_none_or(|profile| profile != "ci") {
        return;
    }
    let before = touched();
    touch(1);
    // Of the crate that counts, and of the one that is tested here: each can have its own setting.
    let counts = touched() > before && cfg!(debug_assertions);
    assert!(
        counts,
        "The tests of the `ci` profile are built without debug assertions, so those that count \
         what is read prove nothing: remove what turns them off, such as \
         CARGO_PROFILE_DEV_DEBUG_ASSERTIONS in the environment or `debug-assertions = false` in a \
         cargo configuration file."
    );
}
