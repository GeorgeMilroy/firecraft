//! The tests of the nextest configuration, which stay without the workflows.

use super::{check_nextest, exact};
use firecraft_testkit::covers;

#[test]
fn no_nextest_profile_retries() {
    covers!("QA-070");
    let good = format!(
        "[profile.ci]\nfail-fast = false\nretries = 0\ndefault-filter = \"{CI_FILTER}\"\n\n\
         [profile.ci.junit]\npath = \"junit.xml\"\n"
    );
    let good = good.as_str();
    assert_eq!(check_nextest("nextest.toml", good), Vec::new());
    let retried = good.replace("retries = 0", "retries = 2");
    let found = check_nextest("nextest.toml", &retried);
    assert_eq!(found.len(), 1);
    assert!(
        found[0]
            .to_string()
            .starts_with("nextest.toml:3: the profile `ci` retries tests")
    );
    let missing = format!("{good}[profile.web]\nfail-fast = false\n");
    let found = check_nextest("nextest.toml", &missing);
    assert_eq!(found.len(), 1);
    assert!(
        found[0]
            .to_string()
            .starts_with("nextest.toml:8: the profile `web` does not state")
    );
    let table = good.replace(
        "retries = 0",
        "retries = { backoff = \"fixed\", count = 3 }",
    );
    assert_eq!(check_nextest("nextest.toml", &table).len(), 1);
    let overridden = format!("{good}[[profile.ci.overrides]]\nfilter = \"all()\"\nretries = 1\n");
    assert_eq!(check_nextest("nextest.toml", &overridden).len(), 1);
}

/// The `ci` profile's filter, restated: every binary but the emulator tests, the web smoke tests,
/// the desktop self-test and the contract tests of the keychain row (the keychain's and the drive
/// letters').
const CI_FILTER: &str = "not ((package(firecraft-testkit) & binary(emulators)) | \
                         (package(firecraft-testkit) & binary(web)) | \
                         (package(firecraft) & binary(self_test)) | \
                         (package(firecraft-platform-native) & binary(keychain)) | \
                         (package(firecraft-platform-native) & binary(drives)))";

#[test]
fn the_ci_profile_leaves_out_exactly_the_binaries_whose_tests_must_be_ignored() {
    covers!("QA-030");
    assert_eq!(crate::trace::ci_default_filter(), CI_FILTER);
    let good = format!("[profile.ci]\nretries = 0\ndefault-filter = \"{CI_FILTER}\"\n");
    assert_eq!(check_nextest("nextest.toml", &good), Vec::new());
    // A filter that leaves out one binary more, or one fewer, or none at all.
    for filter in [
        CI_FILTER.replace(
            "binary(web))",
            "binary(web)) | (package(firecraft) & binary(gui))",
        ),
        CI_FILTER.replace(" | (package(firecraft) & binary(self_test))", ""),
        String::from("all()"),
    ] {
        let text = format!("[profile.ci]\nretries = 0\ndefault-filter = \"{filter}\"\n");
        let found: Vec<String> = check_nextest("nextest.toml", &text)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(found.len(), 1, "{filter}: {found:?}");
        assert!(
            found[0].starts_with("nextest.toml:1: the `ci` profile must have `default-filter")
                && found[0].ends_with("[QA-030]"),
            "{found:?}"
        );
    }
    let unfiltered = "[profile.ci]\nretries = 0\n";
    assert_eq!(check_nextest("nextest.toml", unfiltered).len(), 1);
    // The profile that coverage is measured with runs the same tests.
    let measured =
        format!("{good}\n[profile.coverage]\nretries = 0\ndefault-filter = \"{CI_FILTER}\"\n");
    assert_eq!(check_nextest("nextest.toml", &measured), Vec::new());
    let narrowed = measured.replace(
        &format!("[profile.coverage]\nretries = 0\ndefault-filter = \"{CI_FILTER}\""),
        "[profile.coverage]\nretries = 0\ndefault-filter = \"package(firecraft-model)\"",
    );
    let found: Vec<String> = check_nextest("nextest.toml", &narrowed)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("nextest.toml:5: the `coverage` profile must have `default-filter"),
        "{found:?}"
    );
}

const REAL_NEXTEST: &str = include_str!("../../../.config/nextest.toml");

/// Every finding of every rule for the nextest configuration.
fn every_nextest(text: &str) -> Vec<String> {
    check_nextest("nextest.toml", text)
        .into_iter()
        .chain(exact::check_nextest("nextest.toml", text))
        .map(|found| found.to_string())
        .collect()
}

#[test]
fn the_nextest_configuration_has_no_setup_script_experiment_or_other_store() {
    covers!("QA-030", "QA-070");
    for (number, text, finding) in [
        (
            24,
            format!("{REAL_NEXTEST}\n[store]\ndir = \"target/elsewhere\"\n"),
            "`store` is not on NEXTEST_TOP_KEYS",
        ),
        (
            25,
            format!("{REAL_NEXTEST}\n[scripts.setup.prepare]\ncommand = \"sh prepare.sh\"\n"),
            "`scripts` is not on NEXTEST_TOP_KEYS",
        ),
        (
            26,
            format!(
                "{REAL_NEXTEST}\n[[profile.ci.scripts]]\nfilter = \"all()\"\nsetup = \"prepare\"\n"
            ),
            "the profile `ci` may not set `scripts`",
        ),
        (
            27,
            format!("experimental = [\"setup-scripts\"]\n{REAL_NEXTEST}"),
            "`experimental` is not on NEXTEST_TOP_KEYS",
        ),
        (
            0,
            format!("{REAL_NEXTEST}\n[[profile.ci.overrides]]\nfilter = \"all()\"\nretries = 0\n"),
            "the profile `ci` may not set `overrides`",
        ),
        (
            0,
            REAL_NEXTEST.replace(
                "path = \"junit.xml\"",
                "path = \"junit.xml\"\nstore-success-output = true",
            ),
            "the `junit` table of the profile `ci` may set `path` only",
        ),
    ] {
        let found = every_nextest(&text);
        assert!(
            found.iter().any(|message| message.contains(finding)),
            "change {number}: expected {finding:?}, found {found:#?}"
        );
    }
}
