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
//! output. A job's output can be read only by someone signed in, so in a workflow the row also
//! leaves a public notice: how many tests ran and passed, and the KC-358 line, from which the
//! register entry can be settled. The line says only the system and how long a read took.

use crate::ci::Ran;
use crate::e2e::{check_ran, read_optional};
use crate::junit::{self, Outcome};
use crate::{annotations, process, trace};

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

/// The register entry whose line the notice repeats.
const NOTICED_ENTRY: &str = "KC-358";

/// `cargo xtask keychain`: the tests, asked for by name.
pub fn run() -> Result<Ran, String> {
    row(true, &nextest_installed, &run_tests, &read_report, &notice)
}

/// The `keychain` row of `cargo xtask ci`: run only when `strict`.
pub fn run_in_ci(strict: bool) -> Result<Ran, String> {
    row(
        strict,
        &nextest_installed,
        &run_tests,
        &read_report,
        &notice,
    )
}

fn nextest_installed() -> bool {
    process::cargo_subcommand_installed("nextest")
}

fn run_tests() -> (Result<(), String>, Vec<String>) {
    process::cargo_with_records(ARGS)
}

/// Outside a workflow nothing is kept: the tests printed their lines themselves.
fn notice(title: &str, text: &str) {
    annotations::defer_notice(title, text);
}

/// The title of the notice on `os`.
fn notice_title(os: &str) -> String {
    format!("keychain: what {os} answered")
}

/// The text of the notice: how many tests of the report `xml` ran and passed, and the lines of
/// `records` for [`NOTICED_ENTRY`], or why there is none. Nothing else of the output is in it.
fn notice_text(xml: Option<&str>, records: &[String]) -> String {
    let counts = match xml.map(junit::parse) {
        Some(Ok(results)) => {
            let ran = results
                .values()
                .filter(|outcome| **outcome != Outcome::Skipped)
                .count();
            let passed = results
                .values()
                .filter(|outcome| **outcome == Outcome::Passed)
                .count();
            format!("{ran} keychain contract test(s) ran, {passed} passed")
        }
        Some(Err(_)) => String::from("the keychain report could not be read"),
        None => String::from("no keychain report was written"),
    };
    let prefix = format!("{NOTICED_ENTRY} ");
    let lines: Vec<&str> = records
        .iter()
        .map(String::as_str)
        .filter(|line| line.starts_with(&prefix))
        .collect();
    if lines.is_empty() {
        format!(
            "{counts}\nno {NOTICED_ENTRY} line was printed: the test that prints it did not get \
             that far"
        )
    } else {
        format!("{counts}\n{}", lines.join("\n"))
    }
}

fn read_report() -> Result<Option<String>, String> {
    read_optional(&trace::junit_path(PROFILE))
}

/// The logic of the row, with the check for nextest, the test run and the reader of the report
/// given as values, so that its tests start nothing and touch no keychain.
fn row(
    asked: bool,
    nextest: &dyn Fn() -> bool,
    run: &dyn Fn() -> (Result<(), String>, Vec<String>),
    read_report: &dyn Fn() -> Result<Option<String>, String>,
    notice: &dyn Fn(&str, &str),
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
    let (ran, records) = run();
    // The notice is left whether the tests passed or not: a failure is when it is most needed.
    let report = read_report();
    notice(
        &notice_title(std::env::consts::OS),
        &notice_text(report.as_ref().ok().and_then(Option::as_deref), &records),
    );
    ran?;
    let path = trace::junit_path(PROFILE);
    match report? {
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
    use std::cell::{Cell, RefCell};

    use super::{ARGS, NOT_ASKED, PROFILE, notice_text, notice_title, row};
    use crate::ci::Ran;
    use firecraft_testkit::covers;

    #[test]
    fn a_plain_local_run_never_touches_the_keychain() {
        covers!("QA-093", "LOC-017");
        let ran = Cell::new(false);
        let run = || {
            ran.set(true);
            (Ok(()), Vec::new())
        };
        let unread = || -> Result<Option<String>, String> { panic!("the report was read") };
        assert_eq!(
            row(false, &|| true, &run, &unread, &|_, _| panic!("a notice")),
            Ok(Ran::NotRun(NOT_ASKED.to_owned()))
        );
        assert!(!ran.get());
        // Asked, but without nextest: not run either, and nothing started.
        assert!(matches!(
            row(true, &|| false, &run, &unread, &|_, _| panic!("a notice")),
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
        let passed = || (Ok(()), Vec::new());
        let report = |xml: Option<&str>| {
            let xml = xml.map(str::to_owned);
            row(
                true,
                &|| true,
                &passed,
                &move || Ok(xml.clone()),
                &|_, _| {},
            )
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
        let failed = || (Err(String::from("2 tests failed")), Vec::new());
        assert_eq!(
            row(true, &|| true, &failed, &|| Ok(None), &|_, _| {}),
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

    const KC_358: &str = "KC-358 (macos): the process that wrote the item read it back in 12 ms; a \
                          prompt would have held the call until the 30-second limit";

    #[test]
    fn the_row_leaves_a_notice_of_the_count_and_the_kc_358_line_only() {
        // A job's output needs a sign-in; the notice is public, so it holds the counts and the
        // register line, and nothing else the tests printed.
        covers!("QA-093", "LOC-017");
        let xml = r#"<testsuites tests="4"><testsuite name="firecraft-platform-native::keychain">
            <testcase name="a"/><testcase name="b"/>
            <testcase name="c"><failure message="no"/></testcase>
            <testcase name="d"><skipped/></testcase></testsuite></testsuites>"#;
        let records = vec![
            String::from(
                "KC-327 / KC-093 (macos): a second process of the same binary read the item (5 ms)",
            ),
            String::from(KC_358),
        ];
        let notices = RefCell::new(Vec::new());
        let notice = |title: &str, text: &str| {
            notices
                .borrow_mut()
                .push((title.to_owned(), text.to_owned()));
        };
        let run = || (Err(String::from("1 test failed")), records.clone());
        let ran = row(true, &|| true, &run, &|| Ok(Some(xml.to_owned())), &notice);
        // Left when the tests failed too, and the failure still fails the row.
        assert_eq!(ran, Err(String::from("1 test failed")));
        assert_eq!(
            notices.into_inner(),
            [(
                notice_title(std::env::consts::OS),
                format!("3 keychain contract test(s) ran, 2 passed\n{KC_358}")
            )]
        );
        assert_eq!(notice_title("macos"), "keychain: what macos answered");
        // Without the line or the report, the notice says so.
        assert_eq!(
            notice_text(None, &[]),
            "no keychain report was written\nno KC-358 line was printed: the test that prints it \
             did not get that far"
        );
        assert!(notice_text(Some("<testsuites"), &[]).starts_with("the keychain report could not"));
        // Only a line that begins with the entry's ID: one that merely names it is left out.
        let quoted = [String::from("cleanup: KC-358 x"), String::from("KC-3580 x")];
        assert!(!notice_text(None, &quoted).contains(" x"));
    }
}
