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
//! row of `cargo xtask ci` runs them only under `--strict`, which continuous integration uses on
//! fresh runners, or when they are asked for by name with `cargo xtask keychain`. A plain local
//! `cargo xtask ci` reports the row as "not run", as it does the emulators without Java.
//!
//! Before the tests, the row builds the two shipped programs, `firecraft` and `firecraft-cli`,
//! with their test-only feature `keychain-test` ([`BUILD_ARGS`]): one contract test writes an
//! item with one program and reads it with the other, through a hidden argument that only such a
//! build has (LOC-017, KC-327, KC-093). Neither program is run here, and no release build has
//! the feature.
//!
//! They run with nextest's `keychain` profile and `--no-capture`, so that the lines in which each
//! system's answers are printed (the register entries KC-358, KC-327, KC-093 and, on Windows,
//! KC-398) are in the job's output. A job's output can be read only by someone signed in, so in
//! a workflow the row also leaves a public notice: how many tests ran and passed, the KC-358
//! line, the KC-327 lines (which program read the item another wrote, and on Windows the
//! persistence read back) and, on Windows, the KC-398 lines, from which the register entries can
//! be settled. The KC-358 and KC-327 lines say only the system, the programs, what they could do,
//! how long a read took and the persistence's name; the KC-398 lines say only words of a closed
//! set (`firecraft_testkit::drives`), never a path.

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
                             (continuous integration) or as `cargo xtask keychain`";

/// The register entries whose lines the notice repeats on `os`: KC-358 and KC-327 everywhere,
/// and on Windows KC-398, which only the drive-letter test prints.
fn noticed_entries(os: &str) -> &'static [&'static str] {
    if os == "windows" {
        &["KC-358", "KC-327", "KC-398"]
    } else {
        &["KC-358", "KC-327"]
    }
}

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
    // Without the programs, the test that uses both fails and says how to build them.
    if let Err(error) = process::cargo(BUILD_ARGS) {
        return (Err(error), Vec::new());
    }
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

/// The text of the notice on `os`: how many tests of the report `xml` ran and passed, then for
/// each entry of [`noticed_entries`] its lines of `records`, or why there is none. Nothing else
/// of the output is in it.
fn notice_text(os: &str, xml: Option<&str>, records: &[String]) -> String {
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
            format!("{ran} contract test(s) ran, {passed} passed")
        }
        Some(Err(_)) => String::from("the keychain report could not be read"),
        None => String::from("no keychain report was written"),
    };
    let mut text = counts;
    for entry in noticed_entries(os) {
        let prefix = format!("{entry} ");
        let lines: Vec<&str> = records
            .iter()
            .map(String::as_str)
            .filter(|line| line.starts_with(&prefix))
            .collect();
        text.push('\n');
        if lines.is_empty() {
            text.push_str(&format!(
                "no {entry} line was printed: the test that prints it did not get that far"
            ));
        } else {
            text.push_str(&lines.join("\n"));
        }
    }
    text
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
    let os = std::env::consts::OS;
    notice(
        &notice_title(os),
        &notice_text(
            os,
            report.as_ref().ok().and_then(Option::as_deref),
            &records,
        ),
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

    use super::{ARGS, BUILD_ARGS, NOT_ASKED, PROFILE, notice_text, notice_title, row};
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

    const KC_358: &str = "KC-358 (macos): the process that wrote the item read it back in 12 ms; a \
                          prompt would have held the call until the 30-second limit";

    const KC_327: &str = "KC-327 / KC-093 (macos): the CLI read the item the desktop app wrote \
                          (5 ms)";

    #[test]
    fn the_row_leaves_a_notice_of_the_count_and_the_register_lines_only() {
        // A job's output needs a sign-in; the notice is public, so it holds the counts and the
        // register lines, and nothing else the tests printed.
        covers!("QA-093", "LOC-017");
        let xml = r#"<testsuites tests="4"><testsuite name="firecraft-platform-native::keychain">
            <testcase name="a"/><testcase name="b"/>
            <testcase name="c"><failure message="no"/></testcase>
            <testcase name="d"><skipped/></testcase></testsuite></testsuites>"#;
        let records = vec![
            String::from(KC_327),
            String::from("cleanup by the desktop app: the test item was deleted"),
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
        let os = std::env::consts::OS;
        assert_eq!(
            notices.into_inner(),
            [(notice_title(os), notice_text(os, Some(xml), &records))]
        );
        assert_eq!(
            notice_text("macos", Some(xml), &records),
            format!("3 contract test(s) ran, 2 passed\n{KC_358}\n{KC_327}")
        );
        assert_eq!(notice_title("macos"), "keychain: what macos answered");
        // Without the lines or the report, the notice says so.
        assert_eq!(
            notice_text("macos", None, &[]),
            "no keychain report was written\nno KC-358 line was printed: the test that prints it \
             did not get that far\nno KC-327 line was printed: the test that prints it did not \
             get that far"
        );
        assert!(
            notice_text("macos", Some("<testsuites"), &[])
                .starts_with("the keychain report could not")
        );
        // Only a line that begins with the entry's ID: one that merely names it is left out.
        let quoted = [
            String::from("cleanup: KC-358 x"),
            String::from("KC-3580 x"),
            String::from("note: KC-327 x"),
        ];
        assert!(!notice_text("macos", None, &quoted).contains(" x"));
    }

    const KC_327_PERSISTENCE: &str = "KC-327 (windows): the item's persistence attribute, read \
                                      back from Credential Manager: Local";

    #[test]
    fn on_windows_the_notice_shows_the_persistence_read_back() {
        // The persistence the contract test reads back is in the public notice, next to the
        // line of the two programs, not only the fact that the test passed (LOC-017).
        covers!("QA-093", "LOC-017");
        let two = "KC-327 / KC-093 (windows): the CLI read the item the desktop app wrote (9 ms)";
        let records = vec![
            String::from(KC_358),
            String::from(KC_327_PERSISTENCE),
            String::from(
                "windows: persistence attribute Some(\"Local\"), found through the login \
                          keychain None",
            ),
            String::from(two),
            String::from(KC_398_SUBST),
        ];
        let text = notice_text("windows", None, &records);
        assert_eq!(
            text,
            format!(
                "no keychain report was written\n{KC_358}\n{KC_327_PERSISTENCE}\n{two}\n\
                 {KC_398_SUBST}"
            )
        );
        assert!(!text.contains("Some("), "{text}");
    }

    const KC_398_SUBST: &str = "KC-398 subst: other letter; inspect: real path on the target drive";
    const KC_398_MAPPED: &str =
        "KC-398 mapped: share; inspect: refused (auth.gcloud.location_not_local)";

    #[test]
    fn on_windows_the_notice_also_repeats_the_kc_398_lines() {
        // The drive-letter test runs in this row on Windows only (SEC-126); its lines settle
        // KC-398, and only the notice can be read without signing in.
        covers!("QA-093");
        let records = vec![
            String::from(KC_358),
            String::from(KC_327_PERSISTENCE),
            String::from("cleanup: the test item was deleted"),
            String::from(KC_398_SUBST),
            String::from(KC_398_MAPPED),
        ];
        assert_eq!(
            notice_text("windows", None, &records),
            format!(
                "no keychain report was written\n{KC_358}\n{KC_327_PERSISTENCE}\n{KC_398_SUBST}\n\
                 {KC_398_MAPPED}"
            )
        );
        // Without them, the notice says so, as it does for KC-358.
        assert_eq!(
            notice_text(
                "windows",
                None,
                &[String::from(KC_358), String::from(KC_327_PERSISTENCE)]
            ),
            format!(
                "no keychain report was written\n{KC_358}\n{KC_327_PERSISTENCE}\nno KC-398 line \
                 was printed: the test that prints it did not get that far"
            )
        );
        assert_eq!(
            notice_text("windows", None, &[]),
            "no keychain report was written\nno KC-358 line was printed: the test that prints it \
             did not get that far\nno KC-327 line was printed: the test that prints it did not \
             get that far\nno KC-398 line was printed: the test that prints it did not get that \
             far"
        );
        // On the other systems the test is not compiled, and its entry is not named.
        assert!(!notice_text("macos", None, &records).contains("KC-398"));
        assert!(!notice_text("linux", None, &[]).contains("KC-398"));
        // Only lines that begin with the entry's ID.
        let quoted = [String::from("note: KC-398 x"), String::from("KC-3980 x")];
        assert!(!notice_text("windows", None, &quoted).contains(" x"));
    }
}
