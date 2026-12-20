//! `cargo xtask keychain` and the `keychain` row of `cargo xtask ci`: the contract tests of the
//! desktop vault against the operating system's real keychain (LOC-017).
//!
//! The tests write, read and delete keychain items of their own, under test-only service names
//! (the feature `keychain-test` of `firecraft-platform-native`). A developer's keychain is still
//! a keychain, and the item of an installed FireCraft lives in it, so the tests never run by
//! accident: every test is `#[ignore]`d, the `ci` profile leaves their binary out, and the row of
//! `cargo xtask ci` runs them only under `--strict`, which continuous integration uses on fresh
//! runners, or when they are asked for by name with `cargo xtask keychain`. A plain local
//! `cargo xtask ci` reports the row as "not run", as it does the emulators without Java.
//!
//! They run with nextest's `keychain` profile and `--no-capture`, so that the lines in which each
//! system's answers are printed (the register entries KC-358, KC-327 and KC-093) are in the job's
//! output.

use crate::ci::Ran;
use crate::e2e::{check_ran, read_optional};
use crate::{process, trace};

/// The nextest profile of the keychain contract tests (`.config/nextest.toml`).
pub const PROFILE: &str = "keychain";

/// The command the row runs, after `cargo`.
pub const ARGS: &[&str] = &[
    "nextest",
    "run",
    "--locked",
    "--package",
    "firecraft-platform-native",
    "--features",
    "keychain-test",
    "--profile",
    PROFILE,
    "--run-ignored",
    "only",
    "--no-capture",
];

/// Why the row does not run in a plain local `cargo xtask ci`.
pub const NOT_ASKED: &str = "the keychain contract tests touch this machine's keychain, so they \
                             run only under --strict (continuous integration) or as `cargo xtask \
                             keychain`";

/// `cargo xtask keychain`: the tests, asked for by name.
pub fn run() -> Result<Ran, String> {
    row(true, &nextest_installed, &run_tests, &read_report)
}

/// The `keychain` row of `cargo xtask ci`: run only when `strict`.
pub fn run_in_ci(strict: bool) -> Result<Ran, String> {
    row(strict, &nextest_installed, &run_tests, &read_report)
}

fn nextest_installed() -> bool {
    process::cargo_subcommand_installed("nextest")
}

fn run_tests() -> Result<(), String> {
    process::cargo(ARGS)
}

fn read_report() -> Result<Option<String>, String> {
    read_optional(&trace::junit_path(PROFILE))
}

/// The logic of the row, with the check for nextest, the test run and the reader of the report
/// given as values, so that its tests start nothing and touch no keychain.
fn row(
    asked: bool,
    nextest: &dyn Fn() -> bool,
    run: &dyn Fn() -> Result<(), String>,
    read_report: &dyn Fn() -> Result<Option<String>, String>,
) -> Result<Ran, String> {
    if !asked {
        return Ok(Ran::NotRun(NOT_ASKED.to_owned()));
    }
    if !nextest() {
        return Ok(Ran::NotRun(String::from(
            "cargo-nextest is not installed, and the keychain contract tests run only under it \
             (the `keychain` profile of .config/nextest.toml)",
        )));
    }
    run()?;
    let path = trace::junit_path(PROFILE);
    match read_report()? {
        Some(xml) => {
            check_ran(&path, &xml, "keychain contract test", PROFILE).map(|()| Ran::Passed)
        }
        None => Err(format!(
            "the keychain contract tests passed but wrote no report at {path}, so no test is \
             known to have run"
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{ARGS, NOT_ASKED, PROFILE, row};
    use crate::ci::Ran;
    use firecraft_testkit::covers;

    #[test]
    fn a_plain_local_run_never_touches_the_keychain() {
        covers!("QA-093", "LOC-017");
        let ran = Cell::new(false);
        let run = || {
            ran.set(true);
            Ok(())
        };
        let unread = || -> Result<Option<String>, String> { panic!("the report was read") };
        assert_eq!(
            row(false, &|| true, &run, &unread),
            Ok(Ran::NotRun(NOT_ASKED.to_owned()))
        );
        assert!(!ran.get());
        // Asked, but without nextest: not run either, and nothing started.
        assert!(matches!(
            row(true, &|| false, &run, &unread),
            Ok(Ran::NotRun(reason)) if reason.contains("cargo-nextest")
        ));
        assert!(!ran.get());
    }

    #[test]
    fn the_row_passes_only_when_its_report_shows_a_test_that_ran() {
        covers!("QA-093", "LOC-017");
        let ran = r#"<testsuites tests="1"><testsuite name="firecraft-platform-native::keychain">
            <testcase name="the_item_stays_on_this_device"/></testsuite></testsuites>"#;
        let none = r#"<testsuites tests="0"></testsuites>"#;
        let passed = || Ok(());
        let report = |xml: Option<&str>| {
            let xml = xml.map(str::to_owned);
            row(true, &|| true, &passed, &move || Ok(xml.clone()))
        };
        assert_eq!(report(Some(ran)), Ok(Ran::Passed));
        assert!(
            report(Some(none))
                .unwrap_err()
                .contains("no keychain contract test ran")
        );
        assert!(
            report(None)
                .unwrap_err()
                .contains("wrote no report at target/nextest/keychain/junit.xml")
        );
        // A failing run fails the row.
        let failed = || Err(String::from("2 tests failed"));
        assert_eq!(
            row(true, &|| true, &failed, &|| Ok(None)),
            Err(String::from("2 tests failed"))
        );
    }

    #[test]
    fn the_tests_run_with_their_feature_profile_and_output_and_only_the_ignored_ones() {
        // The feature gives the test-only item names (LOC-017); `--run-ignored only` because
        // every test of the binary is ignored; `--no-capture` puts each system's answers in the
        // job's output.
        covers!("QA-093", "LOC-017");
        let joined = ARGS.join(" ");
        assert!(joined.contains("--features keychain-test"), "{joined}");
        assert!(joined.contains(&format!("--profile {PROFILE}")), "{joined}");
        assert!(joined.contains("--run-ignored only"), "{joined}");
        assert!(joined.contains("--no-capture"), "{joined}");
        assert!(
            joined.contains("--package firecraft-platform-native"),
            "{joined}"
        );
        assert!(crate::trace::GATE_PROFILES.contains(&PROFILE));
        assert!(
            crate::trace::CI_EXCLUDED_BINARIES.contains(&("firecraft-platform-native", "keychain"))
        );
    }
}
