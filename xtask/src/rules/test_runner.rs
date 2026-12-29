//! QA-070 and QA-030: the configuration of the test runner, `.config/nextest.toml`.
//!
//! No profile retries a test, each ends a test that hangs after the time it has today
//! ([`NEXTEST_LIMITS`]), and the profiles that run the ordinary tests leave out exactly the
//! binaries whose every test the trace requires to be ignored ([`trace::CI_EXCLUDED_BINARIES`]).
//! The tests that measure time run alone in the `ci` profile ([`TIMED`]), by the one override there is.
//! The file has only the keys used today ([`NEXTEST_TOP_KEYS`], [`NEXTEST_PROFILE_KEYS`]), so that
//! no setup script, no experimental feature and no other store of the reports comes in unseen.

use super::{Finding, printable};
use crate::{repo, trace};

const CONFIG: &str = ".config/nextest.toml";

/// The top-level keys of `.config/nextest.toml`: no `scripts`, `experimental` or `store`.
const NEXTEST_TOP_KEYS: &[&str] = &["profile"];

/// The profiles there may be, each with the `slow-timeout` it has: after how many periods of
/// how long a test is ended. Neither a longer limit nor another key comes in unseen: with
/// `on-timeout = "pass"` a test that was ended would be reported as one that passed.
const NEXTEST_LIMITS: &[(&str, &str, i64)] = &[
    ("ci", "60s", 4),
    ("coverage", "120s", 8),
    ("web", "60s", 4),
    ("bench", "60s", 10),
    ("e2e", "60s", 5),
    ("desktop", "60s", 3),
    ("keychain", "60s", 3),
];

/// The tests that hold times against each other or against a bound that is not far away, with the
/// files they are in. The `ci` profile runs each with no other test beside it.
const TIMED: &[(&str, &[&str])] = &[
    (
        "crates/gui/tests/app/frame_time.rs",
        &[
            "frame_time_of_json_in_one_long_line_grows_no_faster_than_the_line",
            "frame_time_of_a_caret_in_the_app_is_less_than_four_times_as_long_in_four_times_the_text",
            "frames_keep_their_time_while_a_command_runs_and_its_end_wakes_the_window",
        ],
    ),
    (
        "crates/gui/tests/components/field.rs",
        &[
            "frame_time_of_a_caret_in_a_long_text_is_that_of_a_short_one",
            "frame_time_of_a_caret_in_a_long_line_is_that_of_a_shorter_one",
            "frame_time_of_a_caret_in_a_text_that_is_told_grows_no_faster_than_the_text",
        ],
    ),
    (
        "crates/ui/tests/frame_time.rs",
        &[
            "frames_keep_their_time_while_a_command_runs_and_its_result_still_arrives",
            "frames_keep_their_time_while_the_window_is_resized_over_the_library_list",
        ],
    ),
    (
        "crates/ui/tests/table_frame_time.rs",
        &["scrolling_100000_rows_lays_out_only_what_is_in_view"],
    ),
    (
        "crates/ui/tests/tree_frame_time.rs",
        &["scrolling_100000_nodes_lays_out_only_what_is_in_view"],
    ),
    (
        "crates/ui-core/src/data_views/find.rs",
        &["a_long_line_that_nearly_matches_everywhere_takes_no_longer"],
    ),
];

/// The filter of the override that runs the tests of [`TIMED`] alone.
fn timed_filter() -> String {
    let names: Vec<&str> = TIMED
        .iter()
        .flat_map(|(_, names)| *names)
        .copied()
        .collect();
    format!("test(/(^|::)({})$/)", names.join("|"))
}

/// Each test of [`TIMED`] is in its file: one that got another name would run beside others again
/// without a word.
fn check_timed(read: impl Fn(&str) -> Result<String, String>) -> Result<Vec<Finding>, String> {
    let mut findings = Vec::new();
    for (file, names) in TIMED {
        let text = read(file)?;
        for name in *names {
            let start = format!("fn {name}() {{");
            if !text.lines().any(|line| line.trim() == start) {
                findings.push(Finding {
                    file: (*file).to_owned(),
                    line: 1,
                    requirement: "QA-070",
                    message: format!(
                        "there is no test `{name}`, which TIMED in \
                         xtask/src/rules/test_runner.rs names as one that measures time; change \
                         both together, and the override in {CONFIG}"
                    ),
                });
            }
        }
    }
    Ok(findings)
}

/// What a nextest profile may set. No `scripts`; `overrides` in `ci` only, and only the one that
/// [`check_alone`] asks for.
const NEXTEST_PROFILE_KEYS: &[&str] = &[
    "fail-fast",
    "retries",
    "slow-timeout",
    "default-filter",
    "test-threads",
    "junit",
];

pub fn run() -> Result<Vec<Finding>, String> {
    let mut findings = check(CONFIG, &repo::read(CONFIG)?);
    findings.extend(check_timed(repo::read)?);
    Ok(findings)
}

fn check(display: &str, text: &str) -> Vec<Finding> {
    let mut findings = check_profiles(display, text);
    findings.extend(check_keys(display, text));
    findings.extend(check_alone(display, text));
    findings
}

/// The `ci` profile has one override, which runs the tests of [`TIMED`] alone and sets nothing else:
/// an override could give a test another limit, or run it through another program.
fn check_alone(display: &str, text: &str) -> Option<Finding> {
    // `check_profiles` reports a file that does not parse.
    let table = text.parse::<toml::Table>().ok()?;
    let filter = timed_filter();
    let mut alone = toml::Table::new();
    alone.insert(String::from("filter"), toml::Value::from(filter.as_str()));
    alone.insert(
        String::from("threads-required"),
        toml::Value::from("num-cpus"),
    );
    // Before all others, so that the run does not wait for its other tests to end for each of them.
    alone.insert(String::from("priority"), toml::Value::from(100));
    let expected = toml::Value::from(vec![toml::Value::from(alone)]);
    let found = table
        .get("profile")
        .and_then(|profiles| profiles.get(trace::CI_PROFILE))
        .and_then(|profile| profile.get("overrides"));
    (found != Some(&expected)).then(|| Finding {
        file: display.to_owned(),
        line: header_line(text, trace::CI_PROFILE),
        requirement: "QA-070",
        message: format!(
            "the `ci` profile must have one override, with `filter = \"{filter}\"` and \
             `threads-required = \"num-cpus\"`, `priority = 100` and nothing else, built from \
             TIMED in xtask/src/rules/test_runner.rs: the tests that measure time run alone, first"
        ),
    })
}

/// Every profile is one of [`NEXTEST_LIMITS`] and states `retries = 0` and the `slow-timeout` it has
/// there, and the profiles that run the ordinary tests leave out
/// exactly the binaries of [`trace::CI_EXCLUDED_BINARIES`].
fn check_profiles(display: &str, text: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut add = |line: usize, message: String| {
        findings.push(Finding {
            file: display.to_owned(),
            line,
            requirement: "QA-070",
            message,
        });
    };
    let table: toml::Table = match text.parse() {
        Ok(table) => table,
        Err(error) => {
            add(1, format!("not valid TOML: {error}"));
            return findings;
        }
    };
    let Some(profiles) = table.get("profile").and_then(toml::Value::as_table) else {
        add(
            1,
            String::from("no `[profile.…]` table: the profiles must be stated"),
        );
        return findings;
    };
    for (name, profile) in profiles {
        let header = header_line(text, name);
        match profile.get("retries") {
            Some(toml::Value::Integer(0)) => {}
            Some(_) => add(
                retries_line(text, header),
                format!(
                    "the profile `{}` retries tests; a test that passes only on a retry is a \
                     defect to quarantine, not a pass (`retries = 0`)",
                    printable(name)
                ),
            ),
            None => add(
                header,
                format!(
                    "the profile `{}` does not state `retries = 0`",
                    printable(name)
                ),
            ),
        }
        // Without `terminate-after` nextest only says that a test is slow, and one that hangs holds
        // the gate for ever.
        let limit = NEXTEST_LIMITS.iter().find(|(known, ..)| known == name);
        if let Some((_, period, periods)) = limit {
            let mut expected = toml::Table::new();
            expected.insert(String::from("period"), toml::Value::from(*period));
            expected.insert(String::from("terminate-after"), toml::Value::from(*periods));
            if profile.get("slow-timeout") != Some(&toml::Value::from(expected)) {
                add(
                    header,
                    format!(
                        "the profile `{name}` does not end a test that hangs as it must: it needs \
                         `slow-timeout = {{ period = \"{period}\", terminate-after = {periods} }}` \
                         and no other key in it, as NEXTEST_LIMITS in \
                         xtask/src/rules/test_runner.rs has it"
                    ),
                );
            }
        } else {
            add(
                header,
                format!(
                    "the profile `{}` is not known: NEXTEST_LIMITS in \
                     xtask/src/rules/test_runner.rs lists the profiles there may be",
                    printable(name)
                ),
            );
        }
        let overrides = profile
            .get("overrides")
            .and_then(toml::Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for item in overrides {
            if item
                .get("retries")
                .is_some_and(|retries| retries.as_integer() != Some(0))
            {
                add(
                    retries_line(text, header),
                    format!(
                        "an override of the profile `{}` retries tests (`retries` must be 0)",
                        printable(name)
                    ),
                );
            }
        }
    }
    // The binaries the `ci` profile leaves out are the ones whose every test the trace requires
    // to be ignored (`trace::CI_EXCLUDED_BINARIES`); another filter would let a test that is not
    // ignored go unrun by every row, or run a whole binary of ignored tests by name.
    // The `coverage` profile measures the same tests (QA-069), so where it exists it has the
    // same filter; `cargo xtask coverage` has a test that it exists.
    let expected = trace::ci_default_filter();
    for name in [trace::CI_PROFILE, crate::coverage::PROFILE] {
        let profile = profiles.get(name);
        if profile.is_none() && name != trace::CI_PROFILE {
            continue;
        }
        let filter = profile
            .and_then(|profile| profile.get("default-filter"))
            .and_then(toml::Value::as_str);
        if filter != Some(expected.as_str()) {
            findings.push(Finding {
                file: display.to_owned(),
                line: header_line(text, name),
                requirement: "QA-030",
                message: format!(
                    "the `{name}` profile must have `default-filter = \"{expected}\"`, built \
                     from CI_EXCLUDED_BINARIES in xtask/src/trace.rs, whose tests the trace \
                     requires to be ignored; change both together"
                ),
            });
        }
    }
    findings
}

/// `.config/nextest.toml` has only the keys used today: no setup scripts, no experimental
/// features, no other store for the reports, and no profile setting beyond NEXTEST_PROFILE_KEYS.
fn check_keys(display: &str, text: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let Ok(table) = text.parse::<toml::Table>() else {
        // `check_profiles` reports a file that does not parse.
        return findings;
    };
    let mut add = |message: String| {
        findings.push(Finding {
            file: display.to_owned(),
            line: 1,
            requirement: "QA-070",
            message,
        });
    };
    for (key, value) in &table {
        if !NEXTEST_TOP_KEYS.contains(&key.as_str()) {
            let why = match key.as_str() {
                "scripts" => " (a setup script runs before the tests, outside their reports)",
                "experimental" => " (an experimental feature, such as setup scripts)",
                "store" => " (the reports would be written where the trace does not read them)",
                _ => "",
            };
            add(format!(
                "`{}` is not on NEXTEST_TOP_KEYS in xtask/src/rules/test_runner.rs{why}",
                printable(key)
            ));
            continue;
        }
        let Some(profiles) = value.as_table() else {
            continue;
        };
        for (profile, settings) in profiles {
            let Some(settings) = settings.as_table() else {
                continue;
            };
            for (setting, inner) in settings {
                if setting == "overrides" && profile == trace::CI_PROFILE {
                    // `check_alone` says what they are.
                    continue;
                }
                if !NEXTEST_PROFILE_KEYS.contains(&setting.as_str()) {
                    add(format!(
                        "the profile `{}` may not set `{}`: NEXTEST_PROFILE_KEYS in \
                         xtask/src/rules/test_runner.rs lists what a profile may set (a profile's \
                         `scripts` run setup scripts before its tests)",
                        printable(profile),
                        printable(setting)
                    ));
                }
                if setting == "junit"
                    && inner
                        .as_table()
                        .is_some_and(|junit| junit.keys().any(|key| key != "path"))
                {
                    add(format!(
                        "the `junit` table of the profile `{}` may set `path` only",
                        printable(profile)
                    ));
                }
            }
        }
    }
    findings
}

/// The line of the `[profile.<name>]` header, or 1.
fn header_line(text: &str, name: &str) -> usize {
    let header = format!("[profile.{name}]");
    text.lines()
        .position(|line| line.trim() == header)
        .map_or(1, |index| index.saturating_add(1))
}

/// The first line from `from` on that sets `retries`, or `from`.
fn retries_line(text: &str, from: usize) -> usize {
    text.lines()
        .enumerate()
        .skip(from.saturating_sub(1))
        .find(|(_, line)| line.trim_start().starts_with("retries"))
        .map_or(from, |(index, _)| index.saturating_add(1))
}

#[cfg(test)]
mod tests {
    use super::{NEXTEST_LIMITS, TIMED, check, check_profiles, check_timed, timed_filter};
    use crate::repo;
    use firecraft_testkit::covers;

    #[test]
    fn no_nextest_profile_retries() {
        covers!("QA-070");
        let good = format!(
            "[profile.ci]\nfail-fast = false\nretries = 0\n{LIMIT}default-filter = \"{CI_FILTER}\"\n\n\
             [profile.ci.junit]\npath = \"junit.xml\"\n"
        );
        let good = good.as_str();
        assert_eq!(check_profiles("nextest.toml", good), Vec::new());
        let retried = good.replace("retries = 0", "retries = 2");
        let found = check_profiles("nextest.toml", &retried);
        assert_eq!(found.len(), 1);
        assert!(
            found[0]
                .to_string()
                .starts_with("nextest.toml:3: the profile `ci` retries tests")
        );
        let missing = format!("{good}[profile.web]\nfail-fast = false\n{LIMIT}");
        let found = check_profiles("nextest.toml", &missing);
        assert_eq!(found.len(), 1);
        assert!(
            found[0]
                .to_string()
                .starts_with("nextest.toml:9: the profile `web` does not state")
        );
        let table = good.replace(
            "retries = 0",
            "retries = { backoff = \"fixed\", count = 3 }",
        );
        assert_eq!(check_profiles("nextest.toml", &table).len(), 1);
        let overridden =
            format!("{good}[[profile.ci.overrides]]\nfilter = \"all()\"\nretries = 1\n");
        assert_eq!(check_profiles("nextest.toml", &overridden).len(), 1);
    }

    /// The limit of the `ci` and the `web` profile.
    const LIMIT: &str = "slow-timeout = { period = \"60s\", terminate-after = 4 }\n";
    const COVERAGE_LIMIT: &str = "slow-timeout = { period = \"120s\", terminate-after = 8 }\n";

    #[test]
    fn every_profile_ends_a_test_that_hangs() {
        covers!("QA-070");
        let limits = REAL_NEXTEST
            .lines()
            .filter(|line| line.starts_with("slow-timeout"))
            .count();
        assert!(limits > 1, "{limits}");
        // Each limit of the real file, taken out by itself.
        for limit in 0..limits {
            let mut seen = 0_usize;
            let kept: String = REAL_NEXTEST
                .lines()
                .filter(|line| {
                    let is_limit = line.starts_with("slow-timeout");
                    seen = seen.saturating_add(usize::from(is_limit));
                    !(is_limit && seen == limit.saturating_add(1))
                })
                .flat_map(|line| [line, "\n"])
                .collect();
            let found = every(&kept);
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(
                found[0].contains("does not end a test that hangs"),
                "{found:?}"
            );
        }
        // A limit that only warns, or that never ends the test.
        for weak in [
            "\"60s\"",
            "{ period = \"60s\" }",
            "{ period = \"60s\", terminate-after = 0 }",
            // One that reports the test it ended as passed.
            "{ period = \"60s\", terminate-after = 4, on-timeout = \"pass\" }",
            "{ period = \"60s\", terminate-after = 4, on-timeout = \"fail\" }",
            "{ period = \"60s\", terminate-after = 4, grace-period = \"6000h\" }",
            // One that ends it after months.
            "{ period = \"6000h\", terminate-after = 4 }",
            "{ period = \"60s\", terminate-after = 4000 }",
        ] {
            let text = REAL_NEXTEST.replacen(
                "slow-timeout = { period = \"60s\", terminate-after = 4 }",
                &format!("slow-timeout = {weak}"),
                1,
            );
            assert_ne!(text, REAL_NEXTEST);
            assert_eq!(every(&text).len(), 1, "{weak}");
        }
        // Every profile has its own limit, and not that of another one.
        for (name, period, periods) in NEXTEST_LIMITS {
            let limit =
                format!("slow-timeout = {{ period = \"{period}\", terminate-after = {periods} }}");
            let (before, own) = REAL_NEXTEST
                .split_once(&format!("[profile.{name}]\n"))
                .expect("the profile is there");
            assert!(own.contains(&limit), "{name}");
            let own = own.replacen(&limit, &limit.replace(&format!("{periods} }}"), "7 }"), 1);
            let found = every(&format!("{before}[profile.{name}]\n{own}"));
            assert_eq!(found.len(), 1, "{name}: {found:?}");
            assert!(found[0].contains(&format!("the profile `{name}` does not end")));
        }
    }

    /// The settings of `default` hold for every profile that does not state its own.
    #[test]
    fn a_profile_that_is_not_known_is_refused() {
        covers!("QA-070", "QA-030");
        for name in ["default", "quick", "default-miri"] {
            let text = format!("{REAL_NEXTEST}\n[profile.{name}]\nretries = 0\n{LIMIT}");
            let found = every(&text);
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].contains(&format!("the profile `{name}` is not known")));
        }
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
        let good = format!("[profile.ci]\nretries = 0\n{LIMIT}default-filter = \"{CI_FILTER}\"\n");
        assert_eq!(check_profiles("nextest.toml", &good), Vec::new());
        // A filter that leaves out one binary more, or one fewer, or none at all.
        for filter in [
            CI_FILTER.replace(
                "binary(web))",
                "binary(web)) | (package(firecraft) & binary(gui))",
            ),
            CI_FILTER.replace(" | (package(firecraft) & binary(self_test))", ""),
            String::from("all()"),
        ] {
            let text = format!("[profile.ci]\nretries = 0\n{LIMIT}default-filter = \"{filter}\"\n");
            let found: Vec<String> = check_profiles("nextest.toml", &text)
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
        let unfiltered = format!("[profile.ci]\nretries = 0\n{LIMIT}");
        assert_eq!(check_profiles("nextest.toml", &unfiltered).len(), 1);
        // The profile that coverage is measured with runs the same tests.
        let measured = format!(
            "{good}\n[profile.coverage]\nretries = 0\n{COVERAGE_LIMIT}default-filter = \
             \"{CI_FILTER}\"\n"
        );
        assert_eq!(check_profiles("nextest.toml", &measured), Vec::new());
        let narrowed = measured.replace(
            &format!(
                "[profile.coverage]\nretries = 0\n{COVERAGE_LIMIT}default-filter = \"{CI_FILTER}\""
            ),
            &format!(
                "[profile.coverage]\nretries = 0\n{COVERAGE_LIMIT}default-filter = \
                 \"package(firecraft-model)\""
            ),
        );
        let found: Vec<String> = check_profiles("nextest.toml", &narrowed)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0]
                .starts_with("nextest.toml:6: the `coverage` profile must have `default-filter"),
            "{found:?}"
        );
    }

    const REAL_NEXTEST: &str = include_str!("../../../.config/nextest.toml");

    /// Every finding of the rule.
    fn every(text: &str) -> Vec<String> {
        check("nextest.toml", text)
            .iter()
            .map(ToString::to_string)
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
                format!(
                    "{REAL_NEXTEST}\n[[profile.ci.overrides]]\nfilter = \"all()\"\nretries = 0\n"
                ),
                "the `ci` profile must have one override",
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
            let found = every(&text);
            assert!(
                found.iter().any(|message| message.contains(finding)),
                "change {number}: expected {finding:?}, found {found:#?}"
            );
        }
    }

    /// The one override runs the timed tests alone. It is there, it is of these tests, and it does
    /// nothing else; no other profile has one.
    #[test]
    fn the_tests_that_measure_time_run_alone_and_nothing_else_is_overridden() {
        covers!("QA-070");
        let threads = "threads-required = \"num-cpus\"\n";
        let filter = format!("filter = \"{}\"\n", timed_filter());
        let first = "priority = 100\n";
        let whole = format!("[[profile.ci.overrides]]\n{filter}{threads}{first}");
        let changed = [
            (whole.as_str(), String::new()),
            (threads, String::new()),
            (threads, String::from("threads-required = 2\n")),
            (first, String::new()),
            (threads, format!("{threads}retries = 0\n")),
            (
                threads,
                format!("{threads}slow-timeout = {{ period = \"600s\" }}\n"),
            ),
            (threads, format!("{threads}run-wrapper = \"other\"\n")),
            (filter.as_str(), String::from("filter = \"all()\"\n")),
        ];
        for (old, new) in changed {
            assert_eq!(REAL_NEXTEST.matches(old).count(), 1, "{old}");
            let found = every(&REAL_NEXTEST.replace(old, &new));
            assert_eq!(found.len(), 1, "{old} as {new}: {found:?}");
            assert!(
                found[0].contains("the `ci` profile must have one override"),
                "{found:?}"
            );
        }
        let other = format!("{REAL_NEXTEST}\n[[profile.coverage.overrides]]\n{filter}{threads}");
        let found = every(&other);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("the profile `coverage` may not set `overrides`"));
    }

    /// Each name is looked for by itself: with any one of them changed in its file, the rule names it.
    #[test]
    fn each_test_that_measures_time_is_there_by_its_whole_name() {
        covers!("QA-070");
        assert_eq!(check_timed(repo::read), Ok(Vec::new()));
        for name in TIMED.iter().flat_map(|(_, names)| *names) {
            let renamed = |file: &str| {
                let text = repo::read(file)?;
                Ok(text.replace(&format!("fn {name}("), &format!("fn {name}_now(")))
            };
            let found = check_timed(renamed).expect("the files are there");
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].message.contains(&format!("no test `{name}`")));
        }
        assert!(check_timed(|_| Err(String::from("no such file"))).is_err());
    }

    #[test]
    fn the_nextest_configuration_of_the_repository_follows_the_rule() {
        covers!("QA-030", "QA-070");
        assert_eq!(every(REAL_NEXTEST), Vec::<String>::new());
    }
}
