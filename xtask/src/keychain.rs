//! `cargo xtask keychain` and the `keychain` row of `cargo xtask ci`: the contract tests that
//! change the machine they run on. They are those of the desktop vault against the operating
//! system's real keychain (LOC-017), and on Windows the one that maps drive letters with `subst`
//! and `net use` to see what the system gives as the real path behind them (SEC-126, KC-398).
//!
//! The keychain tests write, read and delete keychain items of their own, under test-only service
//! names (the feature `keychain-test` of `firecraft-platform-native`); the drive-letter test maps
//! two free letters and removes them again. A developer's keychain and drive letters are still
//! theirs, and the item of an installed FireCraft lives in that keychain, so the tests never run
//! by accident: every test is `#[ignore]`d, the `ci` profile leaves their binaries out, and the
//! row of `cargo xtask ci` runs them only under `--strict`, or when they are asked for by name with
//! `cargo xtask keychain`. A plain `cargo xtask ci`, the check before a push, reports the row as
//! "not proven here" and does not fail for it. No other machine runs them today (ADR-0020), so
//! these contracts are proven only by a run that the machine's owner asked for.
//!
//! Before the tests, the row builds the two shipped programs, `firecraft` and `firecraft-cli`,
//! with their test-only feature `keychain-test` ([`BUILD_ARGS`]): one contract test writes an
//! item with one program and reads it with the other, through a hidden argument that only such a
//! build has (LOC-017, KC-327, KC-093). Neither program is run here, and no release build has
//! the feature.
//!
//! They run with nextest's `keychain` profile and `--no-capture`, so that the lines in which the
//! system's answers are printed (the register entries KC-358, KC-327, KC-093 and, on Windows,
//! KC-398) are on the terminal, from which the register entries can be settled. The KC-358 and
//! KC-327 lines say only the system, the programs, what they could do, how long a read took and the
//! persistence's name; the KC-398 lines say only words of a closed set
//! (`firecraft_testkit::drives`), never a path.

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

/// The build the row makes before the tests, after `cargo`: the two shipped programs with their
/// test-only feature, which gives them the hidden argument of the contract test that uses both,
/// into the target folder the tests run from.
pub const BUILD_ARGS: &[&str] = &[
    "build",
    "--locked",
    "--package",
    "firecraft",
    "--package",
    "firecraft-cli",
    "--features",
    "keychain-test",
];

/// Why the row does not run in a plain local `cargo xtask ci`.
pub const NOT_ASKED: &str = "the contract tests of this row change this machine (its keychain, \
                             and on Windows its drive letters), so they run only under --strict \
                             or as `cargo xtask keychain`";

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
    // Without the programs, the test that uses both fails and says how to build them.
    process::cargo(BUILD_ARGS)?;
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
        return Ok(Ran::NotProvenHere(NOT_ASKED.to_owned()));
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

    use super::{ARGS, BUILD_ARGS, NOT_ASKED, PROFILE, row};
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
            Ok(Ran::NotProvenHere(NOT_ASKED.to_owned()))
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
        // every test of the binary is ignored; `--no-capture` puts the system's answers on the
        // terminal.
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
        // The two shipped programs, built with their test-only feature for the test that uses
        // both; built only, never run by the row itself.
        assert_eq!(
            BUILD_ARGS.join(" "),
            "build --locked --package firecraft --package firecraft-cli --features keychain-test"
        );
        for program in ["firecraft", "firecraft-cli"] {
            assert!(crate::layers::TEST_ONLY_FEATURES.contains(&(program, "keychain-test")));
        }
        assert!(
            crate::trace::CI_EXCLUDED_BINARIES.contains(&("firecraft-platform-native", "keychain"))
        );
    }
}
