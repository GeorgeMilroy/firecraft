//! `cargo xtask trace`: the matrix from requirement to tests to result (QA-030, QA-037, QA-038).
//!
//! - The `covers!` markers come from the workspace's Rust sources (see `markers.rs`); each is
//!   attributed to its test by full name. A marker outside a test, or naming a requirement that
//!   does not exist, is an error. The markers of a binary compiled on one system only
//!   ([`SYSTEM_BINARIES`]) count on that system alone.
//! - Test results come from the JUnit reports of nextest's profiles in [`PROFILES`], at
//!   `target/nextest/<profile>/junit.xml`: `ci` for the ordinary tests, `web` for the web smoke
//!   tests (W), `bench` for benchmarks with a budget (B), `e2e` for the tests against the
//!   emulators (C), `desktop` for the desktop app's self-test (E) and `keychain` for the contract
//!   tests that change the machine they run on (C): against the real keychain, and on Windows
//!   the drive letters'. A report that does not exist is not an error by itself:
//!   the requirements that need its tests stay unverified. `cargo xtask trace` reads the reports the last runs
//!   left and refuses one older than the newest Rust source; `cargo xtask trace --run` runs the
//!   `ci` tests first. `cargo xtask ci` removes every report, runs the tests once and then reads
//!   their report. A test that was skipped, or that is missing from the reports, does not count.
//! - Every test case in the reports must carry a marker (QA-030: every test names its
//!   requirements). A test that cannot be mapped to the sources is reported as such, never
//!   passed over.
//! - Requirements verified by review (R) or manual script (M) take the newest evidence record in
//!   `docs/evidence/<ID>/` (see `evidence.rs`): the latest date, and within a day the highest
//!   number (`<date>-<n>.md`). A record dated after today is an error and never decides a
//!   requirement, so that a made-up future date cannot hide the real records.
//! - A committed record must keep the content the commit that added it gave it, and must not be
//!   removed ([`evidence::check_history`], through git). Where the history cannot be read (no
//!   git, not a repository, a shallow clone) that check does not run, and the trace reports "not
//!   run" (exit code 3) unless something failed.
//! - The review records of `docs/reviews/` are held to the same, and a completed milestone fails
//!   while a commit made before it was completed is covered by none of them (see `reviews.rs`).
//!
//! The matrix is written to `target/trace/trace.md` and `target/trace/trace.json`. The check
//! fails when a requirement due in a completed milestone (`docs/specs/milestones.toml`) lacks a
//! passing test of each kind its Verify column names, or a passing evidence record; and when a
//! marker, a test or an evidence record is malformed. It fails too on every marker of a kind
//! its requirement's Verify cell does not name, whatever the milestone: such a marker counts for
//! nothing, so either the marker or the cell is wrong.
//!
//! One gap is not a failure but **not judged**: the tests of E, W and B need tools a contributor
//! may not have (Java and the Firebase CLI, a browser, a quiet machine), and their reports are
//! often absent. A kind is not judged when it is a test kind without a passing test, a report its
//! results can come from is absent ([`report_profiles`]), and at least one test names the
//! requirement with that kind but has no result in the reports read, so the absent report could
//! still prove it. The contract tests (C) are bound tighter, by the binary each is in
//! ([`profile_of`]): most run in the `ci` profile everywhere, those against the emulators in
//! `e2e` and those that change the machine (the real keychain, and on Windows the drive letters)
//! in `keychain`. A C kind is not judged only when every C test of it without a result belongs to
//! an `e2e` or `keychain` report that is absent, so that a test missing from a report that was
//! read is never excused by another one's absence; and a C test whose binary another profile runs
//! counts for nothing and is a problem. A requirement whose every unproven kind is not judged has
//! the status "not judged", and so has one with a passing test of every kind while another of its
//! tests waits for an absent report: how much of it is proven is not known then. When it is due,
//! the check reports "not run" (exit code 3) instead of failing, naming the absent reports. Any
//! other gap of a due requirement, including a kind with no test at all, stays a failure, and a
//! failure outranks "not run". `cargo xtask ci` fails a "not run".
//!
//! In that gate a report can be absent because its row ended "not proven here" (QA-024). A
//! requirement that waits only for such reports is **unverified**, and a due one is named: the
//! trace then ends "not proven here" as well, unless something failed or did not run. So the gate
//! can pass once the milestone is completed, and the matrix does not read as if it were proven.
//!
//! Another gap is **not applicable**: a proof that cannot be made on this platform yet, listed
//! with its reason in [`PLATFORM_BOUND`] (the desktop app's E proof on Linux, until M11). Such a
//! kind is not held against the requirement here: it is never counted as satisfied, never fails,
//! and a requirement whose every other kind is satisfied has the status "not applicable", which
//! is not "verified". The exemption covers only a kind none of whose tests ran in any report
//! read: a test of it that ran is judged as on every other platform, and one that failed or was
//! flaky is a problem. The entry ends by itself once its milestone is completed, and from then on
//! the trace reports it as a problem until it is removed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::catalog::{Catalog, Milestone, Problem, Requirement, Verify};
use crate::ci::Ran;
use crate::date::Date;
use crate::evidence::{self, Record};
use crate::junit::{self, Outcome, Results};
use crate::markers::{self, Marker, SystemBinary, Target};
use crate::rules::printable;
use crate::{process, repo, reviews};

pub const OUTPUT_DIR: &str = "target/trace";

/// The nextest profiles whose JUnit reports hold test results (`.config/nextest.toml`): `ci` for
/// the ordinary tests, `web` for web smoke tests (W), `bench` for benchmarks with a budget (B),
/// `e2e` for the tests against the emulators (C), `desktop` for the desktop app's self-test (E),
/// `keychain` for the contract tests that change the machine they run on (C): against the
/// operating system's keychain (LOC-017), and on Windows the drive letters' (SEC-126, KC-398).
/// A new profile is one more name here.
pub const PROFILES: [&str; 6] = ["ci", "web", "bench", "e2e", "desktop", "keychain"];

/// The profiles whose reports `cargo xtask ci` writes, each in a row of its own: `tests`,
/// `emulators`, `web smoke`, `desktop` and `keychain`.
#[cfg(test)]
pub const GATE_PROFILES: [&str; 5] = ["ci", "e2e", "web", "desktop", "keychain"];

/// A proof that cannot be made on one platform yet. On that platform the row of `cargo xtask ci`
/// that makes it is "not applicable", and the trace does not hold the proof against the
/// requirement; it is never counted as made. The entry ends when `until` is completed: from then
/// on the proof is required there like everywhere else.
#[derive(Debug)]
pub struct PlatformBound {
    /// The row of `cargo xtask ci` that makes the proof.
    pub check: &'static str,
    /// The report that row writes, which is never written on this platform.
    pub profile: &'static str,
    pub requirement: &'static str,
    pub verify: Verify,
    /// The platform, as `std::env::consts::OS` names it.
    pub os: &'static str,
    pub until: Milestone,
    pub reason: &'static str,
}

/// Every proof bound to a platform, with the reason. Everything not listed here is required on
/// every platform that runs the checks.
pub const PLATFORM_BOUND: &[PlatformBound] = &[
    PlatformBound {
        check: "desktop",
        profile: "desktop",
        requirement: "PRD-002",
        verify: Verify::E,
        os: "linux",
        until: Milestone::Stage(11),
        reason: "Linux is not a tier-1 desktop platform until M11 (PRD-060; spec 001, section 7), \
                 and nothing here opens the window there",
    },
    PlatformBound {
        check: "keychain",
        profile: "keychain",
        requirement: "LOC-017",
        verify: Verify::C,
        os: "linux",
        until: Milestone::Stage(11),
        reason: "the desktop vault has no keychain store on Linux until M11 (KC-178, SEC-114), so \
                 there is no keychain item to test",
    },
];

/// Problems for the entries of `table` whose milestone is completed: they exempt nothing any
/// more, and an entry left in the table would read as if the proof were still bound.
pub fn stale_bounds(table: &[PlatformBound], completed: &[Milestone]) -> Vec<Problem> {
    table
        .iter()
        .filter(|entry| completed.contains(&entry.until))
        .map(|entry| {
            Problem::new(
                "xtask/src/trace.rs",
                0,
                format!(
                    "PLATFORM_BOUND exempts the {} proof of {} on {} until {}, which is \
                     completed: the proof is required there now, so remove the entry",
                    entry.verify, entry.requirement, entry.os, entry.until
                ),
            )
        })
        .collect()
}

/// The entries of [`PLATFORM_BOUND`] in force on `os` with the milestones `completed`.
pub fn bound_here<'a>(
    table: &'a [PlatformBound],
    os: &str,
    completed: &[Milestone],
) -> Vec<&'a PlatformBound> {
    table
        .iter()
        .filter(|entry| entry.os == os && !completed.contains(&entry.until))
        .collect()
}

impl PlatformBound {
    /// How the trace and the table of `cargo xtask ci` say it.
    pub fn describe(&self) -> String {
        format!(
            "not applicable on {} until {}: {}",
            self.os, self.until, self.reason
        )
    }
}

/// The profile `cargo xtask ci` and `cargo xtask trace --run` run.
pub const CI_PROFILE: &str = "ci";

/// The test binaries the `ci` profile leaves out, as (package, binary): the emulator tests, the
/// web smoke tests, the desktop self-test, and the contract tests that change the machine they
/// run on (the keychain's, and on Windows the drive letters'), each run by a row of its own with
/// `--run-ignored only`. Every test in them must therefore be `#[ignore]`d, or no row would run
/// it; the trace checks that ([`markers::not_ignored`]), and `cargo xtask rules` checks that
/// the profile's filter is [`ci_default_filter`].
pub const CI_EXCLUDED_BINARIES: &[(&str, &str)] = &[
    ("firecraft-testkit", "emulators"),
    ("firecraft-testkit", "web"),
    ("firecraft", "self_test"),
    ("firecraft-platform-native", "keychain"),
    ("firecraft-platform-native", "drives"),
];

/// The test binaries compiled on one system only: the root file of each begins with
/// `#![cfg(…)]`, which the scan of the markers otherwise refuses (a test that may not compile
/// where the tests run cannot prove a requirement). Their markers count only on that system;
/// elsewhere the binary is empty and its markers are left out of the matrix, so they neither
/// prove nor ask for anything there.
pub const SYSTEM_BINARIES: &[SystemBinary] = &[
    SystemBinary {
        binary: "firecraft-platform-native::drives",
        condition: "#[cfg(windows)]",
        os: "windows",
    },
    SystemBinary {
        binary: "firecraft-platform-native::second_start_windows",
        condition: "#[cfg(windows)]",
        os: "windows",
    },
];

/// The markers that count on `os`: every marker of a test compiled everywhere, and those of the
/// [`SYSTEM_BINARIES`] compiled for `os`.
pub fn markers_here(scan: &markers::Scan, os: &str) -> Vec<Marker> {
    scan.markers
        .iter()
        .cloned()
        .chain(
            scan.system_markers
                .iter()
                .filter(|(_, system)| *system == os)
                .map(|(marker, _)| marker.clone()),
        )
        .collect()
}

/// The `default-filter` of the `ci` profile: everything but [`CI_EXCLUDED_BINARIES`].
pub fn ci_default_filter() -> String {
    let parts: Vec<String> = CI_EXCLUDED_BINARIES
        .iter()
        .map(|(package, binary)| format!("(package({package}) & binary({binary}))"))
        .collect();
    format!("not ({})", parts.join(" | "))
}

/// [`CI_EXCLUDED_BINARIES`] as the trace names binaries: `package::binary`.
pub fn ci_excluded_binary_ids() -> Vec<String> {
    CI_EXCLUDED_BINARIES
        .iter()
        .map(|(package, binary)| format!("{package}::{binary}"))
        .collect()
}

/// The profiles whose reports can hold the results of the tests of `verify`, when a contributor
/// may lack what those tests need: E (the emulators, the desktop app) from `ci`, `e2e` or
/// `desktop`, C (the emulators, the operating system's keychain and drive letters) from `e2e` or
/// `keychain`, W from `web`, B from `bench`. Which of them a test waits for is decided by its
/// binary ([`profile_of`]). The other test kinds, and the tests of these kinds in every other
/// binary, run everywhere, in the `ci` profile, so a gap in them is never excused by a missing
/// report.
pub const fn report_profiles(verify: Verify) -> &'static [&'static str] {
    match verify {
        Verify::E => &["ci", "e2e", "desktop"],
        Verify::C => &["e2e", "keychain"],
        Verify::W => &["web"],
        Verify::B => &["bench"],
        Verify::U | Verify::P | Verify::Ui | Verify::R | Verify::M => &[],
    }
}

/// The profile whose report holds the results of the tests of `binary`, as the trace names
/// binaries (`package::binary`): the profile of a binary that the `ci` profile leaves out
/// ([`CI_EXCLUDED_BINARIES`]), `bench` for a bench target, which `ci` does not build, and `ci` for
/// every other.
pub fn profile_of(binary: &str) -> &'static str {
    match binary {
        _ if binary.contains("::bench/") => "bench",
        "firecraft-testkit::emulators" => "e2e",
        "firecraft-testkit::web" => "web",
        "firecraft::self_test" => "desktop",
        "firecraft-platform-native::keychain" | "firecraft-platform-native::drives" => "keychain",
        _ => CI_PROFILE,
    }
}

/// The binary of a test named `binary test::path`.
fn binary_of(test: &str) -> &str {
    test.split_once(' ').map_or(test, |(binary, _)| binary)
}

/// Whether a C test of `binary` can have its result: only the `ci` report and those of
/// [`report_profiles`] for C hold contract tests.
fn c_report(binary: &str) -> bool {
    let profile = profile_of(binary);
    profile == CI_PROFILE || report_profiles(Verify::C).contains(&profile)
}

/// The JUnit report of a nextest profile.
pub fn junit_path(profile: &str) -> String {
    format!("target/nextest/{profile}/junit.xml")
}

/// What is known about one Verify code of one requirement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KindResult {
    /// Tests naming the requirement with this kind, with their outcome; `None` when the report
    /// does not list them.
    pub tests: Vec<(String, Option<Outcome>)>,
    /// The newest evidence record, for R and M.
    pub evidence: Option<Record>,
    /// When the kind is not judged: the absent reports that could still prove it. Empty
    /// otherwise.
    pub absent: Vec<String>,
    /// The absent reports for which further tests of the kind wait, though one of its tests
    /// passed: the kind is satisfied, and not all of its proof was made.
    pub waiting: Vec<String>,
    /// When the kind is unproven and cannot be proven on this platform: why
    /// ([`PlatformBound::describe`]).
    pub not_applicable: Option<String>,
}

impl KindResult {
    pub fn passing(&self) -> usize {
        self.tests
            .iter()
            .filter(|(_, outcome)| *outcome == Some(Outcome::Passed))
            .count()
    }

    pub fn satisfied(&self, verify: Verify) -> bool {
        if verify.is_test() {
            self.passing() > 0
        } else {
            self.evidence
                .as_ref()
                .is_some_and(|record| record.verdict.passes())
        }
    }

    /// Unproven only because a report that could prove it is absent.
    pub fn not_judged(&self) -> bool {
        !self.absent.is_empty()
    }

    /// Unproven, and not held against the requirement on this platform.
    pub fn not_applicable(&self) -> bool {
        self.not_applicable.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Every Verify code is satisfied.
    Verified,
    /// Some are.
    Partial,
    /// None is; or, whatever is satisfied, what is missing waits only for tests of rows that are
    /// not proven here ([`Matrix::not_proven_here`]).
    Unverified,
    /// Every Verify code not satisfied is not judged, because a report that could prove it is
    /// absent; or every one is satisfied, and further tests wait for an absent report.
    NotJudged,
    /// Every Verify code not satisfied cannot be proven on this platform ([`PLATFORM_BOUND`]).
    /// Never counted as verified.
    NotApplicable,
    /// Withdrawn; nothing to verify.
    Withdrawn,
}

impl Status {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Partial => "partial",
            Self::Unverified => "unverified",
            Self::NotJudged => "not judged",
            Self::NotApplicable => "not applicable",
            Self::Withdrawn => "withdrawn",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    pub milestone: Milestone,
    pub due: bool,
    pub kinds: Vec<(Verify, KindResult)>,
    pub status: Status,
    /// Tests that name the requirement with a kind its Verify column does not list.
    pub other_kinds: Vec<(Verify, String)>,
}

#[derive(Debug, Default)]
pub struct Matrix {
    pub rows: Vec<Row>,
    pub problems: Vec<Problem>,
    pub markers: usize,
    pub tests: usize,
    /// The due requirements that are not judged.
    pub not_judged: Vec<String>,
    /// The absent reports that the requirements of `not_judged` wait for.
    pub absent_reports: BTreeSet<String>,
    /// The due requirements of which everything else is proven and that wait for reports of rows
    /// that are not proven here.
    pub not_proven_here: Vec<String>,
}

/// Inputs of the matrix, all as values.
pub struct Input<'a> {
    pub catalog: &'a Catalog,
    pub completed: &'a [Milestone],
    pub markers: &'a [Marker],
    /// `None` when there is no report.
    pub results: Option<&'a Results>,
    /// The profiles of [`PROFILES`] whose report was not read because it does not exist.
    pub absent: &'a [&'a str],
    /// Those of `absent` whose row of `cargo xtask ci` ended "not proven here" in this run.
    pub unproven: &'a [&'a str],
    pub evidence: &'a [Record],
    /// Today's date: an evidence record cannot be dated after it.
    pub today: Date,
    /// Every test function in the sources, `binary test::path`, with its file and line.
    pub tests: &'a BTreeMap<String, (String, usize)>,
    /// The binaries whose sources were scanned.
    pub binaries: &'a BTreeSet<String>,
    /// The proofs that cannot be made on this platform ([`bound_here`]).
    pub bound: &'a [&'a PlatformBound],
}

/// Problems for the test cases of the reports that carry no marker (QA-030). A binary whose
/// sources were not scanned is named once, since none of its tests can be judged. A name that only
/// the report gives is shown escaped: another job may have written it.
fn unmarked_tests(input: &Input<'_>, marked: &BTreeSet<&str>) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut unknown_binaries: BTreeSet<&str> = BTreeSet::new();
    for name in input.results.into_iter().flat_map(BTreeMap::keys) {
        if marked.contains(name.as_str()) {
            continue;
        }
        let binary = name
            .split_once(' ')
            .map_or(name.as_str(), |(binary, _)| binary);
        if let Some((path, line)) = input.tests.get(name) {
            problems.push(Problem::new(
                path,
                *line,
                format!(
                    "the test {name} carries no covers! marker; every test names the \
                     requirements it proves (QA-030)"
                ),
            ));
        } else if input.binaries.contains(binary) {
            problems.push(Problem::new(
                &printable(binary),
                0,
                format!(
                    "the test report lists {}, which is not a test function in the sources \
                     of its binary, so its markers are unknown (QA-030)",
                    printable(name)
                ),
            ));
        } else {
            unknown_binaries.insert(binary);
        }
    }
    for binary in unknown_binaries {
        problems.push(Problem::new(
            &printable(binary),
            0,
            "the test report lists tests of this binary, but no workspace target has its name, \
             so they cannot be mapped to sources and their markers are unknown (QA-030)",
        ));
    }
    problems
}

pub fn build(input: &Input<'_>) -> Matrix {
    let mut matrix = Matrix {
        markers: input.markers.len(),
        ..Matrix::default()
    };
    let mut tests_by_requirement: BTreeMap<&str, BTreeMap<Verify, BTreeSet<&str>>> =
        BTreeMap::new();
    let mut tests: BTreeSet<&str> = BTreeSet::new();
    // Where each marker stands, by test, kind and requirement, so that a marker of a kind the
    // Verify cell does not name can be reported at its line.
    let mut places: BTreeMap<(&str, Verify, &str), (&str, usize)> = BTreeMap::new();
    for marker in input.markers {
        tests.insert(&marker.test);
        for id in &marker.ids {
            if !input.catalog.requirements.contains_key(id) {
                matrix.problems.push(Problem::new(
                    &marker.path,
                    marker.line,
                    format!("covers! names {id}, which is not a requirement in the specifications"),
                ));
                continue;
            }
            places
                .entry((&marker.test, marker.kind, id))
                .or_insert((&marker.path, marker.line));
            tests_by_requirement
                .entry(id)
                .or_default()
                .entry(marker.kind)
                .or_default()
                .insert(&marker.test);
        }
    }
    matrix.tests = tests.len();
    matrix.problems.extend(unmarked_tests(input, &tests));
    for entry in input.bound {
        let listed = input
            .catalog
            .requirements
            .get(entry.requirement)
            .is_some_and(|requirement| requirement.verify.contains(&entry.verify));
        if !listed {
            matrix.problems.push(Problem::new(
                "xtask/src/trace.rs",
                0,
                format!(
                    "PLATFORM_BOUND exempts the {} proof of {}, which is not a Verify code of \
                     that requirement in the specifications",
                    entry.verify, entry.requirement
                ),
            ));
        }
    }
    let mut newest: BTreeMap<&str, &Record> = BTreeMap::new();
    for record in input.evidence {
        if record.date > input.today {
            matrix.problems.push(Problem::new(
                &record.path,
                0,
                format!(
                    "the record is dated {}, after today ({}); a record cannot be written before \
                     its check, and it does not count (QA-038)",
                    record.date, input.today
                ),
            ));
            continue;
        }
        let entry = newest.entry(&record.requirement).or_insert(record);
        if record.order() > entry.order() {
            *entry = record;
        }
    }
    // In the order of requirement, kind and test, after every other problem.
    let mut unlisted_kinds: Vec<Problem> = Vec::new();
    for requirement in input.catalog.requirements.values() {
        let found = tests_by_requirement.get(requirement.id.as_str());
        let kinds: Vec<(Verify, KindResult)> = requirement
            .verify
            .iter()
            .map(|verify| {
                let tests: Vec<(String, Option<Outcome>)> = found
                    .and_then(|kinds| kinds.get(verify))
                    .map(|tests| {
                        tests
                            .iter()
                            .map(|test| {
                                // A contract test's result comes only from a report that
                                // holds contract tests; one run by another profile counts
                                // for nothing.
                                let outcome = input
                                    .results
                                    .filter(|_| *verify != Verify::C || c_report(binary_of(test)))
                                    .and_then(|results| results.get(*test).copied());
                                ((*test).to_owned(), outcome)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if *verify == Verify::C {
                    for (test, _) in &tests {
                        let binary = binary_of(test);
                        if c_report(binary) {
                            continue;
                        }
                        let (path, line) = places
                            .get(&(test.as_str(), *verify, requirement.id.as_str()))
                            .copied()
                            .unwrap_or((requirement.path.as_str(), requirement.line));
                        matrix.problems.push(Problem::new(
                            path,
                            line,
                            format!(
                                "covers!(C: ...) in {test} names {}, but the {} profile runs \
                                     the binary {binary}, and a C test's result comes only from \
                                     the ci, e2e or keychain report, so the marker counts for \
                                     nothing (QA-030); give the marker the kind of the tests that \
                                     profile runs, or move the test",
                                requirement.id,
                                profile_of(binary)
                            ),
                        ));
                    }
                }
                let evidence = (!verify.is_test())
                    .then(|| {
                        newest
                            .get(requirement.id.as_str())
                            .map(|record| (*record).clone())
                    })
                    .flatten();
                let mut result = KindResult {
                    tests,
                    evidence,
                    absent: Vec::new(),
                    waiting: Vec::new(),
                    not_applicable: None,
                };
                let bound = input
                    .bound
                    .iter()
                    .find(|entry| entry.requirement == requirement.id && entry.verify == *verify);
                // A test that ran here is judged as on any platform: the exemption is for a
                // proof that cannot be made here, not for one that was made and failed.
                let ran = result
                    .tests
                    .iter()
                    .any(|(_, outcome)| outcome.is_some_and(|outcome| outcome != Outcome::Skipped));
                if let Some(entry) = bound {
                    for (test, outcome) in &result.tests {
                        if matches!(outcome, Some(Outcome::Failed | Outcome::Flaky)) {
                            matrix.problems.push(Problem::new(
                                &requirement.path,
                                requirement.line,
                                format!(
                                    "the {verify} test {test} of {} {} on {}, where \
                                     PLATFORM_BOUND exempts that proof only while no test of it \
                                     runs; a test that ran is judged as everywhere (QA-030, \
                                     QA-070)",
                                    requirement.id,
                                    if *outcome == Some(Outcome::Failed) {
                                        "failed"
                                    } else {
                                        "was flaky"
                                    },
                                    entry.os
                                ),
                            ));
                        }
                    }
                }
                if let Some(entry) = bound.filter(|_| !ran) {
                    result.not_applicable = Some(entry.describe());
                } else if verify.is_test() {
                    // Each test by its binary's report, whatever the kind of its marker.
                    let waiting: BTreeSet<&str> = result
                        .tests
                        .iter()
                        .filter(|(_, outcome)| outcome.is_none())
                        .map(|(test, _)| profile_of(binary_of(test)))
                        .collect();
                    // A report that is never written on this platform cannot prove anything.
                    let could_prove = |profile: &str| {
                        report_profiles(*verify).contains(&profile)
                            && input.absent.contains(&profile)
                            && !input.bound.iter().any(|entry| entry.profile == profile)
                    };
                    if result.satisfied(*verify) {
                        result.waiting = waiting
                            .iter()
                            .filter(|profile| could_prove(profile))
                            .map(|profile| junit_path(profile))
                            .collect();
                    } else if waiting.iter().all(|profile| could_prove(profile)) {
                        // Not judged only when every test without a result waits for an absent
                        // report that could prove it.
                        result.absent = waiting.iter().map(|profile| junit_path(profile)).collect();
                    }
                }
                (*verify, result)
            })
            .collect();
        let other_kinds: Vec<(Verify, String)> = found
            .into_iter()
            .flatten()
            .filter(|(kind, _)| !requirement.verify.contains(kind))
            .flat_map(|(kind, tests)| tests.iter().map(|test| (*kind, (*test).to_owned())))
            .collect();
        // A marker that counts for nothing is a mistake in the marker or in the row, whatever
        // the milestone: it hides a kind the row is short of, or passes for a proof it is not.
        for (kind, test) in &other_kinds {
            let (path, line) = places
                .get(&(test.as_str(), *kind, requirement.id.as_str()))
                .copied()
                .unwrap_or((requirement.path.as_str(), requirement.line));
            unlisted_kinds.push(Problem::new(
                path,
                line,
                unlisted_kind_message(requirement, *kind, test),
            ));
        }
        let satisfied = kinds
            .iter()
            .filter(|(verify, result)| result.satisfied(*verify))
            .count();
        // Whether every unproven kind waits for an absent report, and whether each such report is
        // of a row that is not proven here.
        let waits = kinds.iter().all(|(verify, result)| {
            result.satisfied(*verify) || result.not_judged() || result.not_applicable()
        });
        let unproven: Vec<String> = input.unproven.iter().copied().map(junit_path).collect();
        let unproven_here = waits
            && kinds
                .iter()
                .flat_map(|(_, result)| result.absent.iter().chain(&result.waiting))
                .all(|report| unproven.contains(report));
        // A kind is satisfied by one passing test. That does not make the requirement verified
        // while another test of it waits for an absent report.
        let complete = kinds.iter().all(|(_, result)| result.waiting.is_empty());
        let status = if requirement.withdrawn {
            Status::Withdrawn
        } else if complete && satisfied == kinds.len() {
            Status::Verified
        } else if complete
            && kinds
                .iter()
                .all(|(verify, result)| result.satisfied(*verify) || result.not_applicable())
        {
            Status::NotApplicable
        } else if waits {
            // Never "partial" or "verified": nothing on this machine is going to prove the rest.
            if unproven_here {
                Status::Unverified
            } else {
                Status::NotJudged
            }
        } else if satisfied > 0 {
            Status::Partial
        } else {
            Status::Unverified
        };
        let due = !requirement.withdrawn && input.completed.contains(&requirement.milestone);
        if due && status == Status::NotJudged {
            matrix.not_judged.push(requirement.id.clone());
            matrix.absent_reports.extend(
                kinds
                    .iter()
                    .flat_map(|(_, result)| result.absent.iter().chain(&result.waiting).cloned()),
            );
        } else if due && status == Status::Unverified && unproven_here {
            matrix.not_proven_here.push(requirement.id.clone());
        } else if due && !matches!(status, Status::Verified | Status::NotApplicable) {
            let missing: Vec<String> = kinds
                .iter()
                .filter(|(verify, result)| !result.satisfied(*verify) && !result.not_applicable())
                .map(|(verify, result)| {
                    if result.not_judged() {
                        format!(
                            "a passing {verify} test (not judged: {} absent)",
                            result.absent.join(", ")
                        )
                    } else if verify.is_test() {
                        format!("a passing {verify} test")
                    } else {
                        format!("a passing {verify} evidence record")
                    }
                })
                .collect();
            matrix.problems.push(Problem::new(
                &requirement.path,
                requirement.line,
                format!(
                    "{} is due in the completed milestone {} but lacks {} (QA-030, QA-038)",
                    requirement.id,
                    requirement.milestone,
                    missing.join(" and ")
                ),
            ));
        }
        matrix.rows.push(Row {
            id: requirement.id.clone(),
            milestone: requirement.milestone,
            due,
            kinds,
            status,
            other_kinds,
        });
    }
    matrix.problems.extend(unlisted_kinds);
    matrix
}

/// The problem for a test that names `requirement` with a kind its Verify cell does not list:
/// what is wrong and the three ways to settle it, in one line.
fn unlisted_kind_message(requirement: &Requirement, kind: Verify, test: &str) -> String {
    let listed: Vec<&str> = requirement
        .verify
        .iter()
        .map(|verify| verify.code())
        .collect();
    let id = &requirement.id;
    let marker = if kind == Verify::U {
        String::from("covers! without a kind (U)")
    } else {
        format!("covers!({kind}: ...)")
    };
    format!(
        "{marker} in {test} names {id}, whose Verify cell lists only {}, so the marker counts \
         for nothing (QA-030); settle it: if the test is not a {kind} test as \
         docs/specs/012-quality-engineering.md defines the kinds, give the marker the kind the \
         test has; if it is and {id} needs that proof, add {kind} to the Verify cell of {id} in \
         {}; if the test does not prove {id}, remove {id} from the marker",
        listed.join(", "),
        requirement.path
    )
}

/// Totals per milestone: requirements, verified, partial, unverified, not judged, not
/// applicable.
pub fn totals(matrix: &Matrix) -> BTreeMap<Milestone, [usize; 6]> {
    let mut totals: BTreeMap<Milestone, [usize; 6]> = BTreeMap::new();
    for row in &matrix.rows {
        if row.status == Status::Withdrawn {
            continue;
        }
        let counts = totals.entry(row.milestone).or_insert([0; 6]);
        let slot = match row.status {
            Status::Verified => 1,
            Status::Partial => 2,
            Status::NotJudged => 4,
            Status::NotApplicable => 5,
            Status::Unverified | Status::Withdrawn => 3,
        };
        for index in [0, slot] {
            if let Some(count) = counts.get_mut(index) {
                *count = count.saturating_add(1);
            }
        }
    }
    totals
}

fn describe(verify: Verify, result: &KindResult, have_results: bool) -> String {
    if !verify.is_test() {
        return match &result.evidence {
            Some(record) => format!("{verify}: {} ({})", record.verdict, record.path),
            None => format!("{verify}: no record"),
        };
    }
    if let Some(reason) = &result.not_applicable {
        return format!("{verify}: {} test(s), {reason}", result.tests.len());
    }
    if result.tests.is_empty() {
        return format!("{verify}: no test");
    }
    if result.not_judged() {
        return format!(
            "{verify}: {} test(s), not judged (no {})",
            result.tests.len(),
            result.absent.join(", ")
        );
    }
    if !have_results {
        return format!("{verify}: {} test(s), no results", result.tests.len());
    }
    let passing = format!(
        "{verify}: {}/{} passing",
        result.passing(),
        result.tests.len()
    );
    if result.waiting.is_empty() {
        passing
    } else {
        format!(
            "{passing}, the rest waits for {}",
            result.waiting.join(", ")
        )
    }
}

pub fn markdown(matrix: &Matrix, completed: &[Milestone], have_results: bool) -> String {
    // The gate runs on one machine (ADR-0020), and which proofs are possible differs by system.
    let mut out = format!(
        "# Trace matrix\n\nGenerated by `cargo xtask trace` (QA-030) on {}.\n",
        std::env::consts::OS
    );
    let completed_text = if completed.is_empty() {
        String::from("none")
    } else {
        completed
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let _ = writeln!(out, "\nCompleted milestones: {completed_text}.");
    if !matrix.not_proven_here.is_empty() {
        let _ = writeln!(
            out,
            "\nNot fully proven on this machine: {}.",
            not_proven_reason(matrix)
        );
    }
    if !have_results {
        let _ = writeln!(
            out,
            "\nNo test report was read: test results are not included."
        );
    }
    out.push_str("\n| Milestone | Requirements | Verified | Partial | Unverified | Not judged | Not applicable |\n| --- | --- | --- | --- | --- | --- | --- |\n");
    for (
        milestone,
        [
            all,
            verified,
            partial,
            unverified,
            not_judged,
            not_applicable,
        ],
    ) in totals(matrix)
    {
        let _ = writeln!(
            out,
            "| {milestone} | {all} | {verified} | {partial} | {unverified} | {not_judged} | \
             {not_applicable} |"
        );
    }
    let mut current: Option<Milestone> = None;
    for row in &matrix.rows_by_milestone() {
        if current != Some(row.milestone) {
            current = Some(row.milestone);
            let due = if completed.contains(&row.milestone) {
                " (due)"
            } else {
                ""
            };
            let _ = write!(
                out,
                "\n## {}{due}\n\n| Requirement | Status | Results | Tests |\n| --- | --- | --- | --- |\n",
                row.milestone
            );
        }
        let results: Vec<String> = row
            .kinds
            .iter()
            .map(|(verify, result)| describe(*verify, result, have_results))
            .collect();
        let mut tests: Vec<String> = row
            .kinds
            .iter()
            .flat_map(|(_, result)| result.tests.iter().map(|(test, _)| format!("`{test}`")))
            .collect();
        tests.extend(
            row.other_kinds
                .iter()
                .map(|(kind, test)| format!("`{test}` ({kind}, not in Verify)")),
        );
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} |",
            row.id,
            row.status.name(),
            results.join("; "),
            tests.join("<br>")
        );
    }
    out
}

impl Matrix {
    fn rows_by_milestone(&self) -> Vec<&Row> {
        let mut rows: Vec<&Row> = self.rows.iter().collect();
        rows.sort_by(|a, b| a.milestone.cmp(&b.milestone).then_with(|| a.id.cmp(&b.id)));
        rows
    }
}

pub fn to_json(matrix: &Matrix, completed: &[Milestone], have_results: bool) -> Value {
    let requirements: Vec<Value> = matrix
        .rows
        .iter()
        .map(|row| {
            let kinds: serde_json::Map<String, Value> = row
                .kinds
                .iter()
                .map(|(verify, result)| {
                    let tests: Vec<Value> = result
                        .tests
                        .iter()
                        .map(|(test, outcome)| {
                            json!({
                                "test": test,
                                "outcome": match outcome {
                                    Some(Outcome::Passed) => "passed",
                                    Some(Outcome::Failed) => "failed",
                                    Some(Outcome::Skipped) => "skipped",
                                    Some(Outcome::Flaky) => "flaky",
                                    None => "not run",
                                },
                            })
                        })
                        .collect();
                    let evidence = result.evidence.as_ref().map(|record| {
                        json!({
                            "path": record.path,
                            "date": record.date.to_string(),
                            "number": record.number,
                            "examined": record.examined,
                            "by": record.by,
                            "result": record.verdict.to_string(),
                        })
                    });
                    (
                        verify.code().to_owned(),
                        json!({
                            "satisfied": result.satisfied(*verify),
                            "not_judged": result.not_judged(),
                            "not_applicable": result.not_applicable,
                            "absent_reports": result.absent,
                            "waits_for": result.waiting,
                            "tests": tests,
                            "evidence": evidence,
                        }),
                    )
                })
                .collect();
            json!({
                "id": row.id,
                "milestone": row.milestone.to_string(),
                "due": row.due,
                "status": row.status.name(),
                "verify": kinds,
                // Markers of a kind the Verify cell does not name: they count for nothing, and
                // the trace reports each as a problem.
                "other_kinds": row
                    .other_kinds
                    .iter()
                    .map(|(kind, test)| json!({ "kind": kind.code(), "test": test }))
                    .collect::<Vec<Value>>(),
            })
        })
        .collect();
    json!({
        "system": std::env::consts::OS,
        "completed": completed.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "test_results": have_results,
        "markers": matrix.markers,
        "tests": matrix.tests,
        "not_judged": matrix.not_judged,
        "absent_reports": matrix.absent_reports,
        "not_proven_here": matrix.not_proven_here,
        "requirements": requirements,
    })
}

/// The test targets of the workspace, from `cargo metadata`, with nextest's binary IDs.
fn targets() -> Result<Vec<Target>, String> {
    let output =
        process::cargo_output(&["metadata", "--format-version", "1", "--no-deps", "--locked"])?;
    let json: Value = serde_json::from_slice(&output)
        .map_err(|error| format!("cannot parse the output of `cargo metadata`: {error}"))?;
    let mut targets = Vec::new();
    for package in json
        .get("packages")
        .and_then(Value::as_array)
        .ok_or("`cargo metadata` lists no packages")?
    {
        let name = package
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        for target in package
            .get("targets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let target_name = target
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let kinds: Vec<&str> = target
                .get("kind")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let binary = match kinds.first().copied() {
                Some("bin") => format!("{name}::bin/{target_name}"),
                Some("test") => format!("{name}::{target_name}"),
                Some("bench") => format!("{name}::bench/{target_name}"),
                Some("example") => format!("{name}::example/{target_name}"),
                Some("custom-build") | None => continue,
                Some(_) => name.to_owned(),
            };
            let Some(root) = target.get("src_path").and_then(Value::as_str) else {
                continue;
            };
            targets.push(Target {
                binary,
                root: root.into(),
            });
        }
    }
    Ok(targets)
}

fn evidence_records(
    catalog: &Catalog,
    files: &[String],
) -> Result<(Vec<Record>, Vec<Problem>), String> {
    let mut records = Vec::new();
    let mut problems = evidence::misplaced(files);
    problems.extend(evidence::missing_earlier(files));
    for path in files {
        if !path.starts_with(evidence::DIR) || evidence::record_path(path).is_none() {
            continue;
        }
        let text = repo::read(path)?;
        match evidence::parse(path, &text, &|id| catalog.requirements.contains_key(id)) {
            Ok(record) => records.push(record),
            Err(problem) => problems.push(problem),
        }
    }
    Ok((records, problems))
}

/// When a report may be older than the sources it reports on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Age {
    /// Every report present was written by this run: `cargo xtask ci` removes them all first.
    Fresh,
    /// A report other than these profiles' must not be older than the newest Rust source.
    CheckExcept(&'static [&'static str]),
}

/// The newest modification time among the tracked Rust sources, with that file.
fn newest_source() -> Result<Option<(std::time::SystemTime, String)>, String> {
    let mut newest: Option<(std::time::SystemTime, String)> = None;
    for path in repo::files()? {
        if !path.ends_with(".rs") {
            continue;
        }
        let modified = std::fs::metadata(repo::path(&path)?)
            .and_then(|meta| meta.modified())
            .map_err(|error| format!("cannot read the time of {path}: {error}"))?;
        if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
            newest = Some((modified, path));
        }
    }
    Ok(newest)
}

/// The results of every report that exists, merged, and the reports read. A report older than
/// the newest Rust source is refused, unless `age` says it was just written.
pub fn read_reports(age: Age) -> Result<(Option<Results>, Vec<String>), String> {
    let mut merged: Option<Results> = None;
    let mut read = Vec::new();
    let newest = match age {
        Age::Fresh => None,
        Age::CheckExcept(_) => newest_source()?,
    };
    for profile in PROFILES {
        let path = junit_path(profile);
        let absolute = repo::path(&path)?;
        if !absolute.exists() {
            continue;
        }
        if let (Age::CheckExcept(fresh), Some((source_time, source))) = (age, &newest)
            && !fresh.contains(&profile)
        {
            let written = std::fs::metadata(&absolute)
                .and_then(|meta| meta.modified())
                .map_err(|error| format!("cannot read the time of {path}: {error}"))?;
            if written < *source_time {
                return Err(format!(
                    "{path} is older than {source}, so it may not report the tests as they are \
                     now; refresh it with `cargo xtask trace --run` (profile ci) or `cargo \
                     nextest run --workspace --all-features --locked --profile {profile}`, or \
                     delete it"
                ));
            }
        }
        let xml = repo::read(&path)?;
        let results = junit::parse(&xml).map_err(|error| format!("{path}: {error}"))?;
        junit::merge(merged.get_or_insert_with(Results::new), results);
        read.push(path);
    }
    Ok((merged, read))
}

/// Removes every report, so that the trace of an earlier run cannot stand in for this one.
pub fn remove_reports() -> Result<(), String> {
    for profile in PROFILES {
        let path = junit_path(profile);
        let absolute = repo::path(&path)?;
        if absolute.exists() {
            std::fs::remove_file(&absolute)
                .map_err(|error| format!("cannot remove {path}: {error}"))?;
        }
    }
    Ok(())
}

pub fn run(run_tests: bool, today: Date) -> Result<Ran, String> {
    if run_tests {
        run_nextest()?;
    }
    let fresh: &'static [&'static str] = if run_tests { &[CI_PROFILE] } else { &[] };
    let (results, read) = read_reports(Age::CheckExcept(fresh))?;
    report(results.as_ref(), &read, &[], today)
}

/// Runs the tests with the `ci` profile, which writes the JUnit report. An old report is removed
/// first, so that a run that fails to write one cannot leave stale results behind.
pub fn run_nextest() -> Result<(), String> {
    let path = junit_path(CI_PROFILE);
    let junit = repo::path(&path)?;
    if junit.exists() {
        std::fs::remove_file(&junit).map_err(|error| format!("cannot remove {path}: {error}"))?;
    }
    process::cargo(&[
        "nextest",
        "run",
        "--workspace",
        "--all-features",
        "--locked",
        "--profile",
        CI_PROFILE,
    ])
}

/// Builds and writes the matrix from the results given, read from the reports `read` that were
/// written on this machine, and prints the summary. "Not run" when no problem was found but a due
/// requirement is not judged; "not proven here" when the due ones that lack a proof wait only for
/// the reports of the profiles `unproven`.
pub fn report(
    results: Option<&Results>,
    read: &[String],
    unproven: &[&str],
    today: Date,
) -> Result<Ran, String> {
    let (_, catalog) = repo::catalog()?;
    let completed = repo::completed()?;
    let scan = markers::scan(
        &targets()?,
        SYSTEM_BINARIES,
        &|path| std::fs::read_to_string(path).ok(),
        &|path| repo::relative(path).unwrap_or_else(|| path.to_string_lossy().into_owned()),
    );
    let files = repo::files()?;
    let (evidence, mut problems) = evidence_records(&catalog, &files)?;
    let root = process::workspace_root()?;
    let history = evidence::check_history(&evidence::FOLDER, &root, &files)?;
    let history_not_run = match history {
        evidence::Checked::Ran {
            records,
            problems: found,
        } => {
            println!(
                "trace: {records} evidence records compared with the commits that added them \
                 ({} changed or removed)",
                found.len()
            );
            problems.extend(found);
            None
        }
        evidence::Checked::NotRun(reason) => {
            println!("trace: evidence records not compared with their history: {reason}");
            Some(format!(
                "the evidence records were not compared with the commits that added them: \
                 {reason}"
            ))
        }
    };
    let reviews_not_run = match reviews::check(&root, &files, &repo::read, &completed, today)? {
        evidence::Checked::Ran {
            problems: found, ..
        } => {
            problems.extend(found);
            None
        }
        evidence::Checked::NotRun(reason) => {
            println!("trace: review records not checked: {reason}");
            Some(format!("the review records were not checked: {reason}"))
        }
    };
    problems.extend(scan.problems.iter().cloned());
    problems.extend(markers::not_ignored(&scan, &ci_excluded_binary_ids()));
    problems.extend(stale_bounds(PLATFORM_BOUND, &completed));
    let absent: Vec<&str> = PROFILES
        .into_iter()
        .filter(|profile| !read.contains(&junit_path(profile)))
        .collect();
    let os = std::env::consts::OS;
    let bound = bound_here(PLATFORM_BOUND, os, &completed);
    let markers = markers_here(&scan, os);
    let matrix = build(&Input {
        catalog: &catalog,
        completed: &completed,
        markers: &markers,
        results,
        absent: &absent,
        unproven,
        evidence: &evidence,
        today,
        tests: &scan.tests,
        binaries: &scan.binaries,
        bound: &bound,
    });
    problems.extend(matrix.problems.iter().cloned());

    let have_results = results.is_some();
    let dir = repo::path(OUTPUT_DIR)?;
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("cannot create {OUTPUT_DIR}: {error}"))?;
    let json = serde_json::to_string_pretty(&to_json(&matrix, &completed, have_results))
        .map_err(|error| format!("cannot write the trace as JSON: {error}"))?;
    for (name, content) in [
        ("trace.md", markdown(&matrix, &completed, have_results)),
        ("trace.json", json),
    ] {
        std::fs::write(dir.join(name), content)
            .map_err(|error| format!("cannot write {OUTPUT_DIR}/{name}: {error}"))?;
    }

    println!(
        "trace: {} source files, {} markers in {} tests; test results: {}",
        scan.files,
        matrix.markers,
        matrix.tests,
        match results {
            Some(results) => format!("{} tests in {}", results.len(), read.join(", ")),
            None => format!(
                "none (no report exists; run `cargo xtask trace --run`, which writes {})",
                junit_path(CI_PROFILE)
            ),
        }
    );
    let missing: Vec<String> = PROFILES
        .iter()
        .map(|profile| junit_path(profile))
        .filter(|path| !read.contains(path))
        .collect();
    if !missing.is_empty() && results.is_some() {
        println!(
            "trace: not read, because they do not exist: {}; the requirements that need their \
             tests stay unverified",
            missing.join(", ")
        );
    }
    println!(
        "trace: {:<9} {:>12} {:>9} {:>8} {:>11} {:>11} {:>15}",
        "Milestone",
        "Requirements",
        "Verified",
        "Partial",
        "Unverified",
        "Not judged",
        "Not applicable"
    );
    for (
        milestone,
        [
            all,
            verified,
            partial,
            unverified,
            not_judged,
            not_applicable,
        ],
    ) in totals(&matrix)
    {
        let due = if completed.contains(&milestone) {
            " due"
        } else {
            ""
        };
        println!(
            "trace: {:<9} {all:>12} {verified:>9} {partial:>8} {unverified:>11} {not_judged:>11} \
             {not_applicable:>15}",
            format!("{milestone}{due}")
        );
    }
    println!("trace: wrote {OUTPUT_DIR}/trace.md and {OUTPUT_DIR}/trace.json");
    for id in &matrix.not_judged {
        println!("trace: not judged: {id}");
    }
    for id in &matrix.not_proven_here {
        println!("trace: not proven here: {id}");
    }
    for entry in &bound {
        println!(
            "trace: the {} proof of {} is {}",
            entry.verify,
            entry.requirement,
            entry.describe()
        );
    }
    repo::report("trace", &problems)?;
    let not_run: Vec<String> = history_not_run.into_iter().chain(reviews_not_run).collect();
    if let Some(ran) = incomplete(&matrix, not_run) {
        return Ok(ran);
    }
    println!(
        "trace: passed ({})",
        if completed.is_empty() {
            String::from("no milestone is completed, so no requirement is due yet")
        } else {
            String::from("every requirement due is verified")
        }
    );
    Ok(Ran::Passed)
}

/// How the trace ends when nothing failed but something is missing. What did not run, `not_run`
/// or a due requirement that is not judged, outranks what is not proven here.
fn incomplete(matrix: &Matrix, not_run: Vec<String>) -> Option<Ran> {
    let not_run: Vec<String> = (!matrix.not_judged.is_empty())
        .then(|| not_judged_reason(matrix))
        .into_iter()
        .chain(not_run)
        .collect();
    if !not_run.is_empty() {
        return Some(Ran::NotRun(not_run.join("; ")));
    }
    (!matrix.not_proven_here.is_empty()).then(|| Ran::NotProvenHere(not_proven_reason(matrix)))
}

/// Which due requirements wait only for rows that are not proven here.
fn not_proven_reason(matrix: &Matrix) -> String {
    format!(
        "{} requirement(s) of completed milestones wait only for tests that this machine did not \
         run, and stay unverified: {}",
        matrix.not_proven_here.len(),
        matrix.not_proven_here.join(", ")
    )
}

/// Why the check did not run: how many due requirements are not judged, and which absent
/// reports they wait for.
fn not_judged_reason(matrix: &Matrix) -> String {
    let reports: Vec<&str> = matrix.absent_reports.iter().map(String::as_str).collect();
    format!(
        "{} requirement(s) due are not judged ({}): the reports that could prove them are \
         absent: {}",
        matrix.not_judged.len(),
        matrix.not_judged.join(", "),
        reports.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::{
        CI_EXCLUDED_BINARIES, CI_PROFILE, Input, Matrix, PLATFORM_BOUND, PROFILES, PlatformBound,
        SYSTEM_BINARIES, Status, bound_here, build, incomplete, markdown, markers_here,
        not_judged_reason, profile_of, stale_bounds, to_json, totals,
    };
    use crate::catalog::tests::{build as catalog, doc};
    use crate::catalog::{Milestone, Verify};
    use crate::ci::Ran;
    use crate::date::Date;
    use crate::evidence::{Record, Verdict};
    use crate::junit::{Outcome, Results};
    use crate::markers::Marker;
    use firecraft_testkit::covers;
    use std::collections::{BTreeMap, BTreeSet};

    const SPEC: &str = "\
| QA-001 | It MUST a. | M0 | U |
| QA-002 | It MUST b. | M0 | U, P, R |
| QA-003 | It MUST c. | M1 | UI |
| QA-004 | *Withdrawn*: merged. | M0 | U |
";

    fn marker(test: &str, kind: Verify, ids: &[&str]) -> Marker {
        Marker {
            test: test.to_owned(),
            kind,
            ids: ids.iter().map(|id| (*id).to_owned()).collect(),
            path: String::from("src/lib.rs"),
            line: 3,
        }
    }

    fn record(date: &str, verdict: Verdict) -> Record {
        numbered(date, 1, verdict)
    }

    /// Record `number` of its day: 1 is the plain `<date>.md`.
    fn numbered(date: &str, number: u32, verdict: Verdict) -> Record {
        Record {
            requirement: String::from("QA-002"),
            date: Date::parse(date).unwrap(),
            number,
            path: crate::evidence::path_of("QA-002", date, number),
            examined: String::from("abc"),
            method: String::from("read it"),
            by: String::from("someone"),
            verdict,
        }
    }

    /// A fixed date, so that no test depends on when it runs.
    fn today() -> Date {
        Date::parse("2026-12-19").unwrap()
    }

    /// The test functions of the synthetic sources: `pkg a` to `pkg c` carry markers, `pkg d`
    /// does not.
    fn sources() -> BTreeMap<String, (String, usize)> {
        ["a", "b", "c", "d", "x"]
            .iter()
            .zip(1..)
            .map(|(name, line)| (format!("pkg {name}"), (String::from("src/lib.rs"), line)))
            .collect()
    }

    fn binaries() -> BTreeSet<String> {
        BTreeSet::from([String::from("pkg")])
    }

    fn messages(completed: &[Milestone], results: &Results, evidence: &[Record]) -> Vec<String> {
        let (catalog, problems) = catalog(&[doc("docs/specs/012-quality.md", SPEC)]);
        assert_eq!(problems, Vec::<String>::new());
        let markers = [
            marker("pkg a", Verify::U, &["QA-001", "QA-002"]),
            marker("pkg b", Verify::P, &["QA-002"]),
            marker("pkg c", Verify::Ui, &["QA-003", "QA-999"]),
        ];
        let matrix = build(&Input {
            catalog: &catalog,
            completed,
            markers: &markers,
            results: Some(results),
            absent: &[],
            unproven: &[],
            evidence,
            today: today(),
            tests: &sources(),
            binaries: &binaries(),
            bound: &[],
        });
        matrix.problems.iter().map(ToString::to_string).collect()
    }

    fn results(outcomes: &[(&str, Outcome)]) -> Results {
        outcomes
            .iter()
            .map(|(name, outcome)| ((*name).to_owned(), *outcome))
            .collect()
    }

    const UNKNOWN: &str = "src/lib.rs:3: covers! names QA-999, which is not a requirement in the \
                           specifications";

    #[test]
    fn passes_with_no_completed_milestone() {
        covers!("QA-030", "QA-037");
        assert_eq!(messages(&[], &Results::new(), &[]), [UNKNOWN]);
    }

    #[test]
    fn a_due_requirement_needs_a_passing_test_of_each_kind_and_its_evidence() {
        covers!("QA-030", "QA-037", "QA-038");
        let all_pass = results(&[
            ("pkg a", Outcome::Passed),
            ("pkg b", Outcome::Passed),
            ("pkg c", Outcome::Passed),
        ]);
        let m0 = [Milestone::Stage(0)];
        assert_eq!(
            messages(&m0, &all_pass, &[]),
            [
                UNKNOWN.to_owned(),
                "docs/specs/012-quality.md:2: QA-002 is due in the completed milestone M0 but \
                 lacks a passing R evidence record (QA-030, QA-038)"
                    .to_owned(),
            ]
        );
        // The newest record decides.
        let records = [
            record("2026-12-01", Verdict::Pass),
            record("2026-12-10", Verdict::Fail),
        ];
        assert_eq!(messages(&m0, &all_pass, &records).len(), 2);
        let records = [
            record("2026-12-10", Verdict::Fail),
            record("2026-12-11", Verdict::PassWithFindings),
        ];
        assert_eq!(messages(&m0, &all_pass, &records), [UNKNOWN]);
    }

    #[test]
    fn within_a_day_the_record_with_the_highest_number_is_the_newest() {
        covers!("QA-038");
        let m0 = [Milestone::Stage(0)];
        let all_pass = results(&[
            ("pkg a", Outcome::Passed),
            ("pkg b", Outcome::Passed),
            ("pkg c", Outcome::Passed),
        ]);
        let lacks = "docs/specs/012-quality.md:2: QA-002 is due in the completed milestone M0 \
                     but lacks a passing R evidence record (QA-030, QA-038)";
        // A later check of the same day decides over the first, in whatever order they come,
        // and a later day decides over every record of an earlier one.
        let cases = [
            (
                vec![
                    numbered("2026-12-11", 2, Verdict::Fail),
                    numbered("2026-12-11", 1, Verdict::Pass),
                ],
                false,
            ),
            (
                vec![
                    numbered("2026-12-11", 1, Verdict::Fail),
                    numbered("2026-12-11", 10, Verdict::Pass),
                    numbered("2026-12-11", 9, Verdict::Fail),
                ],
                true,
            ),
            (
                vec![
                    numbered("2026-12-10", 3, Verdict::Fail),
                    numbered("2026-12-11", 1, Verdict::Pass),
                ],
                true,
            ),
        ];
        for (records, passes) in cases {
            let found = messages(&m0, &all_pass, &records);
            let expected: Vec<String> = [UNKNOWN]
                .into_iter()
                .chain((!passes).then_some(lacks))
                .map(String::from)
                .collect();
            assert_eq!(found, expected, "{records:?}");
        }
        // The matrix names the record that counted by its path.
        let (catalog, _) = catalog(&[doc("docs/specs/012-quality.md", SPEC)]);
        let records = [
            numbered("2026-12-11", 1, Verdict::Fail),
            numbered("2026-12-11", 2, Verdict::Pass),
        ];
        let matrix = build(&Input {
            catalog: &catalog,
            completed: &m0,
            markers: &[],
            results: None,
            absent: &[],
            unproven: &[],
            evidence: &records,
            today: today(),
            tests: &sources(),
            binaries: &binaries(),
            bound: &[],
        });
        let text = markdown(&matrix, &m0, false);
        // Whoever reads the matrix learns for which system it holds.
        let system = std::env::consts::OS;
        assert!(
            text.contains(&format!(
                "Generated by `cargo xtask trace` (QA-030) on {system}."
            )),
            "{text}"
        );
        assert!(
            text.contains("R: pass (docs/evidence/QA-002/2026-12-11-2.md)"),
            "{text}"
        );
        let json = to_json(&matrix, &m0, false);
        assert_eq!(json["system"], system);
        let evidence = json["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "QA-002")
            .map(|row| row["verify"]["R"]["evidence"].clone())
            .unwrap();
        assert_eq!(evidence["path"], "docs/evidence/QA-002/2026-12-11-2.md");
        assert_eq!(evidence["number"], 2);
    }

    #[test]
    fn skipped_flaky_failed_and_missing_tests_do_not_count() {
        covers!("QA-030", "QA-038");
        let m0 = [Milestone::Stage(0)];
        let records = [record("2026-12-11", Verdict::Pass)];
        for outcome in [Outcome::Skipped, Outcome::Flaky, Outcome::Failed] {
            let found = messages(
                &m0,
                &results(&[("pkg a", outcome), ("pkg b", Outcome::Passed)]),
                &records,
            );
            assert_eq!(
                found,
                [
                    UNKNOWN.to_owned(),
                    "docs/specs/012-quality.md:1: QA-001 is due in the completed milestone M0 but \
                     lacks a passing U test (QA-030, QA-038)"
                        .to_owned(),
                    "docs/specs/012-quality.md:2: QA-002 is due in the completed milestone M0 but \
                     lacks a passing U test (QA-030, QA-038)"
                        .to_owned(),
                ],
                "{outcome:?}"
            );
        }
        let found = messages(&m0, &results(&[("pkg b", Outcome::Passed)]), &records);
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn a_record_dated_after_today_is_an_error_and_never_decides() {
        covers!("QA-038");
        // The reviewer's probe: a failing record of today, and a passing one dated 2099.
        let m0 = [Milestone::Stage(0)];
        let all_pass = results(&[
            ("pkg a", Outcome::Passed),
            ("pkg b", Outcome::Passed),
            ("pkg c", Outcome::Passed),
        ]);
        let records = [
            record("2026-12-19", Verdict::Fail),
            record("2099-01-01", Verdict::Pass),
        ];
        assert_eq!(
            messages(&m0, &all_pass, &records),
            [
                UNKNOWN.to_owned(),
                "docs/evidence/QA-002/2099-01-01.md: the record is dated 2099-01-01, after today \
                 (2026-12-19); a record cannot be written before its check, and it does not \
                 count (QA-038)"
                    .to_owned(),
                "docs/specs/012-quality.md:2: QA-002 is due in the completed milestone M0 but \
                 lacks a passing R evidence record (QA-030, QA-038)"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn every_test_in_the_report_must_carry_a_marker() {
        covers!("QA-030");
        let found = messages(
            &[],
            &results(&[
                ("pkg a", Outcome::Passed),
                ("pkg d", Outcome::Passed),
                ("pkg generated::case_1", Outcome::Passed),
                ("other::bin/x t", Outcome::Failed),
                ("other::bin/x u", Outcome::Passed),
            ]),
            &[],
        );
        assert_eq!(
            found,
            [
                UNKNOWN.to_owned(),
                "src/lib.rs:4: the test pkg d carries no covers! marker; every test names the \
                 requirements it proves (QA-030)"
                    .to_owned(),
                "pkg: the test report lists pkg generated::case_1, which is not a test function \
                 in the sources of its binary, so its markers are unknown (QA-030)"
                    .to_owned(),
                "other::bin/x: the test report lists tests of this binary, but no workspace \
                 target has its name, so they cannot be mapped to sources and their markers are \
                 unknown (QA-030)"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn reports_totals_and_writes_both_forms() {
        covers!("QA-030");
        let (catalog, _) = catalog(&[doc("docs/specs/012-quality.md", SPEC)]);
        let markers = [
            marker("pkg a", Verify::U, &["QA-001", "QA-002"]),
            marker("pkg x", Verify::E, &["QA-001"]),
        ];
        let results = results(&[("pkg a", Outcome::Passed)]);
        let matrix = build(&Input {
            catalog: &catalog,
            completed: &[],
            markers: &markers,
            results: Some(&results),
            absent: &[],
            unproven: &[],
            evidence: &[],
            today: today(),
            tests: &sources(),
            binaries: &binaries(),
            bound: &[],
        });
        let statuses: Vec<(&str, Status)> = matrix
            .rows
            .iter()
            .map(|row| (row.id.as_str(), row.status))
            .collect();
        assert_eq!(
            statuses,
            [
                ("QA-001", Status::Verified),
                ("QA-002", Status::Partial),
                ("QA-003", Status::Unverified),
                ("QA-004", Status::Withdrawn),
            ]
        );
        let totals = totals(&matrix);
        assert_eq!(totals[&Milestone::Stage(0)], [2, 1, 1, 0, 0, 0]);
        assert_eq!(totals[&Milestone::Stage(1)], [1, 0, 0, 1, 0, 0]);
        let text = markdown(&matrix, &[], true);
        assert!(
            text.contains(
                "| QA-001 | verified | U: 1/1 passing | `pkg a`<br>`pkg x` (E, not in Verify) |"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "| QA-002 | partial | U: 1/1 passing; P: no test; R: no record | `pkg a` |"
            ),
            "{text}"
        );
        let json = to_json(&matrix, &[], true);
        assert_eq!(json["requirements"][0]["status"], "verified");
        assert_eq!(
            json["requirements"][1]["verify"]["U"]["tests"][0]["outcome"],
            "passed"
        );
    }

    /// The matrix of `SPEC` with markers of kinds the Verify cells do not name, given in an order
    /// other than the one the problems take: QA-003 (UI) is named by U and E tests only, QA-001
    /// (U) by its U test and an E test, QA-002 (U, P, R) by its U test and a UI test.
    fn unlisted(markers_in_order: &[Marker]) -> Matrix {
        let (catalog, problems) = catalog(&[doc("docs/specs/012-quality.md", SPEC)]);
        assert_eq!(problems, Vec::<String>::new());
        let results = results(&[
            ("pkg a", Outcome::Passed),
            ("pkg b", Outcome::Passed),
            ("pkg c", Outcome::Passed),
            ("pkg x", Outcome::Passed),
        ]);
        build(&Input {
            catalog: &catalog,
            completed: &[],
            markers: markers_in_order,
            results: Some(&results),
            absent: &[],
            unproven: &[],
            evidence: &[],
            today: today(),
            tests: &sources(),
            binaries: &binaries(),
            bound: &[],
        })
    }

    fn unlisted_markers() -> Vec<Marker> {
        let mut c = marker("pkg c", Verify::U, &["QA-003"]);
        c.line = 30;
        let mut x = marker("pkg x", Verify::E, &["QA-003", "QA-001"]);
        x.line = 50;
        let mut b = marker("pkg b", Verify::Ui, &["QA-002"]);
        b.line = 20;
        vec![x, c, b, marker("pkg a", Verify::U, &["QA-001", "QA-002"])]
    }

    #[test]
    fn a_marker_of_a_kind_the_verify_cell_does_not_name_is_shown_and_is_a_problem() {
        covers!("QA-030");
        let matrix = unlisted(&unlisted_markers());
        let other: Vec<(&str, Vec<(Verify, &str)>)> = matrix
            .rows
            .iter()
            .map(|row| {
                (
                    row.id.as_str(),
                    row.other_kinds
                        .iter()
                        .map(|(kind, test)| (*kind, test.as_str()))
                        .collect(),
                )
            })
            .collect();
        // The U marker of `pkg a` names kinds QA-001 and QA-002 list, so it is not among them.
        assert_eq!(
            other,
            [
                ("QA-001", vec![(Verify::E, "pkg x")]),
                ("QA-002", vec![(Verify::Ui, "pkg b")]),
                ("QA-003", vec![(Verify::U, "pkg c"), (Verify::E, "pkg x")]),
                ("QA-004", vec![]),
            ]
        );
        // One line per marker, at the marker, sorted by requirement, kind and test, each saying
        // what to do.
        let fix = |kind: &str, id: &str| {
            format!(
                "if the test is not a {kind} test as docs/specs/012-quality-engineering.md \
                 defines the kinds, give the marker the kind the test has; if it is and {id} \
                 needs that proof, add {kind} to the Verify cell of {id} in \
                 docs/specs/012-quality.md; if the test does not prove {id}, remove {id} from \
                 the marker"
            )
        };
        assert_eq!(
            problems(&matrix),
            [
                format!(
                    "src/lib.rs:50: covers!(E: ...) in pkg x names QA-001, whose Verify cell \
                     lists only U, so the marker counts for nothing (QA-030); settle it: {}",
                    fix("E", "QA-001")
                ),
                format!(
                    "src/lib.rs:20: covers!(UI: ...) in pkg b names QA-002, whose Verify cell \
                     lists only U, P, R, so the marker counts for nothing (QA-030); settle it: {}",
                    fix("UI", "QA-002")
                ),
                format!(
                    "src/lib.rs:30: covers! without a kind (U) in pkg c names QA-003, whose \
                     Verify cell lists only UI, so the marker counts for nothing (QA-030); \
                     settle it: {}",
                    fix("U", "QA-003")
                ),
                format!(
                    "src/lib.rs:50: covers!(E: ...) in pkg x names QA-003, whose Verify cell \
                     lists only UI, so the marker counts for nothing (QA-030); settle it: {}",
                    fix("E", "QA-003")
                ),
            ]
        );
        // The JSON carries them beside the kinds the cell names.
        let json = to_json(&matrix, &[], true);
        assert_eq!(
            json["requirements"][2]["other_kinds"],
            serde_json::json!([
                { "kind": "U", "test": "pkg c" },
                { "kind": "E", "test": "pkg x" },
            ])
        );
        assert_eq!(
            json["requirements"][3]["other_kinds"],
            serde_json::json!([])
        );
        assert_eq!(
            json["requirements"][0]["verify"]["U"]["tests"][0]["test"],
            "pkg a"
        );
        let text = markdown(&matrix, &[], true);
        assert!(
            text.contains("| QA-003 | unverified | UI: no test | `pkg c` (U, not in Verify)<br>`pkg x` (E, not in Verify) |"),
            "{text}"
        );
    }

    #[test]
    fn a_row_named_only_by_markers_of_other_kinds_is_not_verified_even_when_due() {
        covers!("QA-030");
        let matrix = unlisted(&unlisted_markers());
        let qa_003 = matrix.rows.iter().find(|row| row.id == "QA-003").unwrap();
        // Both of its tests passed, but neither is of the kind its Verify cell names.
        assert_eq!(qa_003.status, Status::Unverified);
        assert!(
            qa_003
                .kinds
                .iter()
                .all(|(_, result)| result.tests.is_empty())
        );
        // The problems are the same whatever the milestone, and whether it is completed.
        let (catalog, _) = catalog(&[doc("docs/specs/012-quality.md", SPEC)]);
        let markers = unlisted_markers();
        let all = results(&[
            ("pkg a", Outcome::Passed),
            ("pkg b", Outcome::Passed),
            ("pkg c", Outcome::Passed),
            ("pkg x", Outcome::Passed),
        ]);
        let due = build(&Input {
            catalog: &catalog,
            completed: &[Milestone::Stage(0), Milestone::Stage(1)],
            markers: &markers,
            results: Some(&all),
            absent: &[],
            unproven: &[],
            evidence: &[],
            today: today(),
            tests: &sources(),
            binaries: &binaries(),
            bound: &[],
        });
        let unlisted_lines = |matrix: &Matrix| -> Vec<String> {
            problems(matrix)
                .into_iter()
                .filter(|line| line.contains("counts for nothing"))
                .collect()
        };
        assert_eq!(unlisted_lines(&due), problems(&matrix));
        assert!(
            problems(&due).contains(
                &"docs/specs/012-quality.md:3: QA-003 is due in the completed milestone M1 but \
                  lacks a passing UI test (QA-030, QA-038)"
                    .to_owned()
            ),
            "{:?}",
            problems(&due)
        );
    }

    #[test]
    fn the_problems_of_other_kinds_do_not_depend_on_the_order_of_the_markers() {
        covers!("QA-030");
        let markers = unlisted_markers();
        let first = problems(&unlisted(&markers));
        // Every order of the four markers gives the same lines, in the same order.
        for rotation in 1..markers.len() {
            let mut moved = markers.clone();
            moved.rotate_left(rotation);
            assert_eq!(problems(&unlisted(&moved)), first, "{rotation}");
            moved.reverse();
            assert_eq!(problems(&unlisted(&moved)), first, "{rotation}, reversed");
        }
        // And a second build of the same input writes the same JSON.
        assert_eq!(
            to_json(&unlisted(&markers), &[], true),
            to_json(&unlisted(&markers), &[], true)
        );
    }

    /// Requirements whose proof needs a report a contributor may lack: QA-001 and QA-004 need an
    /// emulator test (E), QA-002 a web test (W); QA-003 needs an E test that does not exist.
    const SLOW_SPEC: &str = "\
| QA-001 | It MUST a. | M0 | U, E |
| QA-002 | It MUST b. | M0 | W |
| QA-003 | It MUST c. | M0 | E |
| QA-004 | It MUST d. | M0 | U, E |
";

    /// The matrix of `SLOW_SPEC` with the profiles `absent` not read: `pkg a` (U) proves QA-001,
    /// `pkg c` (U) is QA-004's unit test, [`EMULATED`] the emulator test of QA-001 and QA-004, and
    /// [`IN_BROWSER`] the web test of QA-002.
    fn slow(completed: &[Milestone], results: &Results, absent: &[&str]) -> Matrix {
        slow_on(completed, results, absent, &[], &[])
    }

    /// [`slow`], with the rows of the profiles `unproven` not proven here, and the proofs of
    /// `bound` not applicable on this platform.
    fn slow_on(
        completed: &[Milestone],
        results: &Results,
        absent: &[&str],
        unproven: &[&str],
        bound: &[&PlatformBound],
    ) -> Matrix {
        let (catalog, problems) = catalog(&[doc("docs/specs/012-quality.md", SLOW_SPEC)]);
        assert_eq!(problems, Vec::<String>::new());
        let markers = [
            marker("pkg a", Verify::U, &["QA-001"]),
            marker("pkg c", Verify::U, &["QA-004"]),
            marker(EMULATED, Verify::E, &["QA-001", "QA-004"]),
            marker(IN_BROWSER, Verify::W, &["QA-002"]),
        ];
        build(&Input {
            catalog: &catalog,
            completed,
            markers: &markers,
            results: Some(results),
            absent,
            unproven,
            evidence: &[],
            today: today(),
            tests: &sources(),
            binaries: &binaries(),
            bound,
        })
    }

    fn statuses(matrix: &Matrix) -> Vec<&'static str> {
        matrix.rows.iter().map(|row| row.status.name()).collect()
    }

    fn problems(matrix: &Matrix) -> Vec<String> {
        matrix.problems.iter().map(ToString::to_string).collect()
    }

    /// An end-to-end test that only the `e2e` profile runs.
    const EMULATED: &str = "firecraft-testkit::emulators x";
    /// A web test, which only the `web` profile runs.
    const IN_BROWSER: &str = "firecraft-testkit::web b";
    const M0: [Milestone; 1] = [Milestone::Stage(0)];
    const E2E: &str = "target/nextest/e2e/junit.xml";
    const WEB: &str = "target/nextest/web/junit.xml";

    #[test]
    fn a_gap_only_an_absent_report_could_fill_is_not_judged() {
        covers!("QA-030", "QA-093");
        // The ci report was read; the e2e, web and bench reports do not exist.
        let unit = results(&[("pkg a", Outcome::Passed), ("pkg c", Outcome::Failed)]);
        let matrix = slow(&M0, &unit, &["web", "bench", "e2e"]);
        assert_eq!(
            statuses(&matrix),
            ["not judged", "not judged", "unverified", "unverified"]
        );
        assert_eq!(matrix.not_judged, ["QA-001", "QA-002"]);
        assert_eq!(matrix.absent_reports.iter().collect::<Vec<_>>(), [E2E, WEB]);
        // A kind with no test at all, and any other gap beside an absent report, still fail.
        assert_eq!(
            problems(&matrix),
            [
                "docs/specs/012-quality.md:3: QA-003 is due in the completed milestone M0 but \
                 lacks a passing E test (QA-030, QA-038)",
                "docs/specs/012-quality.md:4: QA-004 is due in the completed milestone M0 but \
                 lacks a passing U test and a passing E test (not judged: \
                 target/nextest/e2e/junit.xml absent) (QA-030, QA-038)",
            ]
        );
        assert_eq!(
            not_judged_reason(&matrix),
            "2 requirement(s) due are not judged (QA-001, QA-002): the reports that could prove \
             them are absent: target/nextest/e2e/junit.xml, target/nextest/web/junit.xml"
        );
    }

    #[test]
    fn a_requirement_that_waits_only_for_rows_not_proven_here_is_named_and_stays_unverified() {
        covers!("QA-030", "QA-093");
        // Without QA-003, whose test does not exist, and with QA-004's emulator test passed.
        let ran = |emulators: &[(&str, Outcome)]| {
            let mut all = vec![("pkg a", Outcome::Passed), ("pkg c", Outcome::Passed)];
            all.extend_from_slice(emulators);
            results(&all)
        };
        let emulators = ran(&[(EMULATED, Outcome::Passed)]);
        let web = slow_on(&M0, &emulators, &["web", "bench"], &["web"], &[]);
        assert_eq!(
            statuses(&web),
            ["verified", "unverified", "unverified", "verified"]
        );
        assert_eq!(web.not_proven_here, ["QA-002"]);
        assert!(web.not_judged.is_empty());
        // Only the requirement without any test is a problem.
        assert_eq!(problems(&web).len(), 1);
        assert!(problems(&web)[0].contains("QA-003"));
        let reason = "1 requirement(s) of completed milestones wait only for tests that this \
                      machine did not run, and stay unverified: QA-002";
        assert_eq!(
            incomplete(&web, Vec::new()),
            Some(Ran::NotProvenHere(String::from(reason)))
        );
        // The files do not let the closed milestone read as proven.
        let text = markdown(&web, &M0, true);
        assert!(
            text.contains(&format!("Not fully proven on this machine: {reason}.")),
            "{text}"
        );
        assert!(text.contains("| QA-002 | unverified | W: 1 test(s), not judged"));
        assert_eq!(totals(&web)[&Milestone::Stage(0)], [4, 2, 0, 2, 0, 0]);
        assert_eq!(to_json(&web, &M0, true)["not_proven_here"][0], "QA-002");
        // A proof already made does not make it "partial".
        let unit = ran(&[]);
        let half = slow_on(&M0, &unit, &["web", "e2e"], &["web", "e2e"], &[]);
        assert_eq!(half.not_proven_here, ["QA-001", "QA-002", "QA-004"]);
        assert_eq!(statuses(&half), ["unverified"; 4]);
        // Any other absent report is a check that did not run, and outranks it.
        let other = slow_on(&M0, &unit, &["web", "e2e"], &["web"], &[]);
        assert_eq!(other.not_proven_here, ["QA-002"]);
        assert_eq!(other.not_judged, ["QA-001", "QA-004"]);
        assert!(matches!(
            incomplete(&other, Vec::new()),
            Some(Ran::NotRun(reason)) if reason.contains("QA-001, QA-004")
        ));
        // So does a history that could not be read.
        assert_eq!(
            incomplete(&web, vec![String::from("no history")]),
            Some(Ran::NotRun(String::from("no history")))
        );
        // A row that is not proven here excuses no test that is missing from a report.
        let read = slow_on(&M0, &unit, &["bench"], &["web"], &[]);
        assert!(read.not_proven_here.is_empty());
        assert_eq!(problems(&read).len(), 4);
        // Before the milestone is completed nothing is due, and nothing is missing.
        let open = slow_on(&[], &emulators, &["web"], &["web"], &[]);
        assert_eq!(incomplete(&open, Vec::new()), None);
    }

    /// The matrix of `spec` with these markers, M0 completed.
    fn due(
        spec: &str,
        markers: &[Marker],
        results: &Results,
        absent: &[&str],
        unproven: &[&str],
    ) -> Matrix {
        let (catalog, problems) = catalog(&[doc("docs/specs/012-quality.md", spec)]);
        assert_eq!(problems, Vec::<String>::new());
        build(&Input {
            catalog: &catalog,
            completed: &M0,
            markers,
            results: Some(results),
            absent,
            unproven,
            evidence: &[],
            today: today(),
            tests: &sources(),
            binaries: &binaries(),
            bound: &[],
        })
    }

    #[test]
    fn an_absent_report_excuses_only_the_tests_of_the_binaries_it_is_of() {
        covers!("QA-030", "QA-093");
        let spec = "\
| QA-001 | It MUST a. | M0 | W |
| QA-002 | It MUST b. | M0 | E |
| QA-003 | It MUST c. | M0 | B |
| QA-004 | It MUST d. | M0 | B |
| QA-005 | It MUST e. | M0 | W |
";
        // The first three stand in binaries of the ci profile, whose report was read and does not
        // list them, whatever the kind of their marker says.
        let markers = [
            marker("pkg w", Verify::W, &["QA-001"]),
            marker("pkg::cli e", Verify::E, &["QA-002"]),
            marker("pkg::frame_time b", Verify::B, &["QA-003"]),
            marker("pkg::bench/speed b", Verify::B, &["QA-004"]),
            marker(IN_BROWSER, Verify::W, &["QA-005"]),
        ];
        let absent = ["web", "bench", "e2e", "desktop", "keychain"];
        let matrix = due(spec, &markers, &Results::new(), &absent, &["web"]);
        assert_eq!(
            statuses(&matrix),
            [
                "unverified",
                "unverified",
                "unverified",
                "not judged",
                "unverified"
            ]
        );
        assert_eq!(matrix.not_judged, ["QA-004"]);
        assert_eq!(matrix.not_proven_here, ["QA-005"]);
        let found = problems(&matrix);
        assert_eq!(found.len(), 3, "{found:?}");
        for (line, id) in found.iter().zip(["QA-001", "QA-002", "QA-003"]) {
            assert!(line.contains(id) && !line.contains("not judged"), "{line}");
        }
    }

    #[test]
    fn a_requirement_that_also_waits_for_another_report_is_not_excused() {
        covers!("QA-030", "QA-093");
        let spec = "| QA-001 | It MUST a. | M0 | E, W |\n";
        let markers = [
            marker(EMULATED, Verify::E, &["QA-001"]),
            marker(IN_BROWSER, Verify::W, &["QA-001"]),
        ];
        let with =
            |unproven: &[&str]| due(spec, &markers, &Results::new(), &["web", "e2e"], unproven);
        for unproven in [&["web"], &["e2e"]] {
            let matrix = with(unproven);
            assert_eq!(statuses(&matrix), ["not judged"], "{unproven:?}");
            assert_eq!(matrix.not_judged, ["QA-001"]);
            assert!(matrix.not_proven_here.is_empty());
        }
        assert_eq!(with(&["web", "e2e"]).not_proven_here, ["QA-001"]);
    }

    #[test]
    fn a_kind_with_a_passing_test_is_not_complete_while_another_waits_for_a_row_not_proven_here() {
        covers!("QA-030", "QA-093", "SEC-126");
        // As SEC-126: contract tests of the ci profile, and one that changes drive letters.
        let spec = "| QA-001 | It MUST a. | M0 | U, C |\n";
        let drives = "firecraft-platform-native::drives d";
        let markers = [
            marker("pkg a", Verify::U, &["QA-001"]),
            marker(IN_CI, Verify::C, &["QA-001"]),
            marker(drives, Verify::C, &["QA-001"]),
        ];
        let ran = |others: &[(&str, Outcome)]| {
            let mut all = vec![("pkg a", Outcome::Passed), (IN_CI, Outcome::Passed)];
            all.extend_from_slice(others);
            results(&all)
        };
        let plain = due(spec, &markers, &ran(&[]), &["keychain"], &["keychain"]);
        assert_eq!(statuses(&plain), ["unverified"]);
        assert_eq!(plain.not_proven_here, ["QA-001"]);
        assert_eq!(problems(&plain), Vec::<String>::new());
        assert!(matches!(
            incomplete(&plain, Vec::new()),
            Some(Ran::NotProvenHere(reason)) if reason.contains("QA-001")
        ));
        let text = markdown(&plain, &M0, true);
        assert!(
            text.contains(&format!(
                "| QA-001 | unverified | U: 1/1 passing; C: 1/2 passing, the rest waits for \
                 {KEYCHAIN} |"
            )),
            "{text}"
        );
        assert_eq!(
            to_json(&plain, &M0, true)["requirements"][0]["verify"]["C"]["waits_for"][0],
            KEYCHAIN
        );
        // Without the word of the gate, as in the command by itself, it is not judged, and what it
        // waits for is named.
        let alone = due(spec, &markers, &ran(&[]), &["keychain"], &[]);
        assert_eq!(statuses(&alone), ["not judged"]);
        assert_eq!(alone.not_judged, ["QA-001"]);
        assert_eq!(alone.absent_reports.iter().collect::<Vec<_>>(), [KEYCHAIN]);
        // Once the row ran, it is verified.
        let all = ran(&[(drives, Outcome::Passed)]);
        assert_eq!(statuses(&due(spec, &markers, &all, &[], &[])), ["verified"]);
        // Another gap is still a problem, which the waiting test does not hide.
        let failed = results(&[("pkg a", Outcome::Failed), (IN_CI, Outcome::Passed)]);
        let gap = due(spec, &markers, &failed, &["keychain"], &["keychain"]);
        assert!(gap.not_proven_here.is_empty());
        assert_eq!(problems(&gap).len(), 1);
    }

    #[test]
    fn with_every_report_present_a_missing_result_is_a_failure() {
        covers!("QA-030", "QA-093");
        let unit = results(&[("pkg a", Outcome::Passed), ("pkg c", Outcome::Passed)]);
        // Every report exists, but none lists the emulator or web tests.
        let matrix = slow(&M0, &unit, &[]);
        assert_eq!(
            statuses(&matrix),
            ["partial", "unverified", "unverified", "partial"]
        );
        assert!(matrix.not_judged.is_empty());
        assert_eq!(problems(&matrix).len(), 4);
        // A test of the kind that ran and failed is judged, even with its report absent: the
        // results it has are known.
        let failed = results(&[
            ("pkg a", Outcome::Passed),
            ("pkg c", Outcome::Passed),
            (EMULATED, Outcome::Failed),
        ]);
        let matrix = slow(&M0, &failed, &["e2e"]);
        assert_eq!(statuses(&matrix)[0], "partial");
        assert!(!matrix.not_judged.contains(&String::from("QA-001")));
        // The emulator report proves them once it is read.
        let all = results(&[
            ("pkg a", Outcome::Passed),
            ("pkg c", Outcome::Passed),
            (EMULATED, Outcome::Passed),
            (IN_BROWSER, Outcome::Passed),
        ]);
        let matrix = slow(&M0, &all, &["bench"]);
        assert_eq!(
            statuses(&matrix),
            ["verified", "verified", "unverified", "verified"]
        );
    }

    #[test]
    fn the_matrix_files_show_not_judged_as_a_status_of_its_own() {
        covers!("QA-030");
        let unit = results(&[("pkg a", Outcome::Passed), ("pkg c", Outcome::Passed)]);
        // Not due: the status still says why the row is unproven, but nothing is reported.
        let matrix = slow(&[], &unit, &["web", "bench", "e2e"]);
        assert!(matrix.not_judged.is_empty());
        assert_eq!(problems(&matrix), Vec::<String>::new());
        assert_eq!(totals(&matrix)[&Milestone::Stage(0)], [4, 0, 0, 1, 3, 0]);
        let text = markdown(&matrix, &[], true);
        assert!(
            text.contains(
                "| Milestone | Requirements | Verified | Partial | Unverified | Not judged | Not \
                 applicable |"
            ),
            "{text}"
        );
        assert!(text.contains("| M0 | 4 | 0 | 0 | 1 | 3 | 0 |"), "{text}");
        assert!(
            text.contains(
                "| QA-001 | not judged | U: 1/1 passing; E: 1 test(s), not judged (no \
                 target/nextest/e2e/junit.xml) |"
            ),
            "{text}"
        );
        let json = to_json(&matrix, &[], true);
        assert_eq!(json["requirements"][0]["status"], "not judged");
        assert_eq!(json["requirements"][0]["verify"]["E"]["not_judged"], true);
        assert_eq!(
            json["requirements"][0]["verify"]["E"]["absent_reports"][0],
            E2E
        );
        assert_eq!(json["requirements"][0]["verify"]["U"]["not_judged"], false);
    }

    /// QA-001's E proof, bound to a platform as the desktop self-test is.
    const BOUND: PlatformBound = PlatformBound {
        check: "desktop",
        profile: "desktop",
        requirement: "QA-001",
        verify: Verify::E,
        os: "linux",
        until: Milestone::Stage(11),
        reason: "no display",
    };

    #[test]
    fn a_proof_bound_to_another_platform_is_not_applicable_never_verified_and_never_failed() {
        covers!("QA-030", "QA-093");
        let unit = results(&[("pkg a", Outcome::Passed), ("pkg c", Outcome::Passed)]);
        // The e2e report was read and lists no emulator test; the desktop report is never
        // written on this platform.
        let matrix = slow_on(&M0, &unit, &["web", "bench", "desktop"], &[], &[&BOUND]);
        assert_eq!(
            statuses(&matrix),
            ["not applicable", "not judged", "unverified", "partial"]
        );
        assert_eq!(matrix.not_judged, ["QA-002"]);
        // QA-001 is not held against; QA-004's E test has no result in a report that exists, and
        // the desktop report, never written here, does not excuse it.
        assert_eq!(
            problems(&matrix),
            [
                "docs/specs/012-quality.md:3: QA-003 is due in the completed milestone M0 but \
                 lacks a passing E test (QA-030, QA-038)",
                "docs/specs/012-quality.md:4: QA-004 is due in the completed milestone M0 but \
                 lacks a passing E test (QA-030, QA-038)",
            ]
        );
        assert_eq!(totals(&matrix)[&Milestone::Stage(0)], [4, 0, 1, 1, 1, 1]);
        let text = markdown(&matrix, &M0, true);
        assert!(
            text.contains(
                "| QA-001 | not applicable | U: 1/1 passing; E: 1 test(s), not applicable on \
                 linux until M11: no display |"
            ),
            "{text}"
        );
        assert_eq!(
            to_json(&matrix, &M0, true)["requirements"][0]["verify"]["E"]["not_applicable"],
            "not applicable on linux until M11: no display"
        );
        // Any other gap still fails, and names only what can be proven here.
        let failed = results(&[("pkg a", Outcome::Failed), ("pkg c", Outcome::Passed)]);
        let matrix = slow_on(&M0, &failed, &["web", "bench", "desktop"], &[], &[&BOUND]);
        assert_eq!(statuses(&matrix)[0], "unverified");
        assert!(
            problems(&matrix).contains(
                &"docs/specs/012-quality.md:1: QA-001 is due in the completed milestone M0 but \
                  lacks a passing U test (QA-030, QA-038)"
                    .to_owned()
            ),
            "{:?}",
            problems(&matrix)
        );
        // A proof that was made anyway counts.
        let all = results(&[
            ("pkg a", Outcome::Passed),
            ("pkg c", Outcome::Passed),
            (EMULATED, Outcome::Passed),
        ]);
        let matrix = slow_on(&M0, &all, &["web", "bench", "desktop"], &[], &[&BOUND]);
        assert_eq!(statuses(&matrix)[0], "verified");
    }

    #[test]
    fn an_exemption_must_name_a_verify_code_of_its_requirement() {
        covers!("QA-030");
        let wrong = PlatformBound {
            requirement: "QA-002",
            ..BOUND
        };
        let unit = results(&[("pkg a", Outcome::Passed)]);
        let matrix = slow_on(&[], &unit, &[], &[], &[&wrong]);
        assert_eq!(
            problems(&matrix),
            [
                "xtask/src/trace.rs: PLATFORM_BOUND exempts the E proof of QA-002, which is not \
                 a Verify code of that requirement in the specifications"
            ]
        );
    }

    #[test]
    fn the_desktop_and_keychain_proofs_are_bound_to_linux_until_m11_and_nothing_else_is_bound() {
        covers!("QA-030", "QA-093");
        let [desktop, keychain] = PLATFORM_BOUND else {
            panic!("{PLATFORM_BOUND:?}");
        };
        assert_eq!(
            (
                desktop.check,
                desktop.profile,
                desktop.requirement,
                desktop.verify
            ),
            ("desktop", "desktop", "PRD-002", Verify::E)
        );
        // No keychain store exists on Linux until M11 (KC-178).
        assert_eq!(
            (
                keychain.check,
                keychain.profile,
                keychain.requirement,
                keychain.verify
            ),
            ("keychain", "keychain", "LOC-017", Verify::C)
        );
        let before: Vec<Milestone> = (0..11).map(Milestone::Stage).collect();
        assert_eq!(bound_here(PLATFORM_BOUND, "linux", &before).len(), 2);
        for os in ["windows", "macos"] {
            assert!(bound_here(PLATFORM_BOUND, os, &[]).is_empty(), "{os}");
        }
        let after: Vec<Milestone> = (0..=11).map(Milestone::Stage).collect();
        assert!(bound_here(PLATFORM_BOUND, "linux", &after).is_empty());
        for entry in PLATFORM_BOUND {
            assert!(
                entry
                    .describe()
                    .starts_with("not applicable on linux until M11: ")
            );
            assert!(PROFILES.contains(&entry.profile));
        }
    }

    #[test]
    fn a_bound_test_that_ran_is_judged_and_one_that_failed_is_a_problem() {
        covers!("QA-030", "QA-093");
        // The E test of QA-001 ran on the bound platform.
        for (outcome, word) in [(Outcome::Failed, "failed"), (Outcome::Flaky, "was flaky")] {
            let ran = results(&[
                ("pkg a", Outcome::Passed),
                ("pkg c", Outcome::Passed),
                (EMULATED, outcome),
            ]);
            let matrix = slow_on(&[], &ran, &["web", "bench", "desktop"], &[], &[&BOUND]);
            // Not exempt: the kind is judged, and the status shows that it is unproven.
            assert_eq!(statuses(&matrix)[0], "partial");
            let first = &matrix.rows[0].kinds;
            assert!(first.iter().all(|(_, kind)| kind.not_applicable.is_none()));
            assert_eq!(
                problems(&matrix),
                [format!(
                    "docs/specs/012-quality.md:1: the E test {EMULATED} of QA-001 {word} on linux, \
                     where PLATFORM_BOUND exempts that proof only while no test of it runs; a \
                     test that ran is judged as everywhere (QA-030, QA-070)"
                )]
            );
            // Due, it fails as on any platform.
            let matrix = slow_on(&M0, &ran, &["web", "bench", "desktop"], &[], &[&BOUND]);
            assert!(
                problems(&matrix).contains(
                    &"docs/specs/012-quality.md:1: QA-001 is due in the completed milestone M0 \
                      but lacks a passing E test (QA-030, QA-038)"
                        .to_owned()
                ),
                "{:?}",
                problems(&matrix)
            );
        }
        // A test listed as skipped did not run, so the proof is still not applicable.
        let skipped = results(&[
            ("pkg a", Outcome::Passed),
            ("pkg c", Outcome::Passed),
            (EMULATED, Outcome::Skipped),
        ]);
        let matrix = slow_on(&[], &skipped, &["web", "bench", "desktop"], &[], &[&BOUND]);
        assert_eq!(statuses(&matrix)[0], "not applicable");
        assert_eq!(problems(&matrix), Vec::<String>::new());
    }

    #[test]
    fn an_exemption_whose_milestone_is_completed_must_be_removed() {
        covers!("QA-030");
        let before: Vec<Milestone> = (0..11).map(Milestone::Stage).collect();
        assert!(stale_bounds(&[BOUND], &before).is_empty());
        let after: Vec<Milestone> = (0..=11).map(Milestone::Stage).collect();
        let found: Vec<String> = stale_bounds(&[BOUND], &after)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            found,
            [
                "xtask/src/trace.rs: PLATFORM_BOUND exempts the E proof of QA-001 on linux until \
                 M11, which is completed: the proof is required there now, so remove the entry"
            ]
        );
        // Whatever the platform that runs the trace.
        assert_eq!(
            stale_bounds(PLATFORM_BOUND, &after).len(),
            PLATFORM_BOUND.len()
        );
    }
    const CONTRACT_SPEC: &str = "\
| QA-001 | It MUST a. | M0 | C |
| QA-002 | It MUST b. | M0 | C |
| QA-003 | It MUST c. | M0 | C |
| QA-004 | It MUST d. | M0 | C |
| QA-005 | It MUST e. | M0 | C |
";

    /// A contract test of an ordinary binary, which the `ci` profile runs.
    const IN_CI: &str = "pkg contract";
    /// A contract test against the real keychain, which only the `keychain` profile runs.
    const KEYCHAIN_TEST: &str = "firecraft-platform-native::keychain the_item_stays";
    /// A contract test against the emulators, which only the `e2e` profile runs.
    const EMULATOR_TEST: &str = "firecraft-testkit::emulators one_request";
    /// A test of the web smoke binary, which only the `web` profile runs.
    const WEB_TEST: &str = "firecraft-testkit::web the_app_starts";
    const KEYCHAIN: &str = "target/nextest/keychain/junit.xml";

    /// The matrix of `CONTRACT_SPEC`: QA-001 has a C test in the ci profile, QA-002 one against
    /// the keychain, QA-003 one against the emulators, QA-004 one of each of the ci and keychain
    /// profiles, and QA-005 one in the web smoke binary.
    fn contract(results: &Results, absent: &[&str], bound: &[&PlatformBound]) -> Matrix {
        let (catalog, problems) = catalog(&[doc("docs/specs/012-quality.md", CONTRACT_SPEC)]);
        assert_eq!(problems, Vec::<String>::new());
        let markers = [
            marker(IN_CI, Verify::C, &["QA-001", "QA-004"]),
            marker(KEYCHAIN_TEST, Verify::C, &["QA-002", "QA-004"]),
            marker(EMULATOR_TEST, Verify::C, &["QA-003"]),
            marker(WEB_TEST, Verify::C, &["QA-005"]),
        ];
        build(&Input {
            catalog: &catalog,
            completed: &M0,
            markers: &markers,
            results: Some(results),
            absent,
            unproven: &[],
            evidence: &[],
            today: today(),
            tests: &sources(),
            binaries: &binaries(),
            bound,
        })
    }

    fn lacks(line: usize, id: &str) -> String {
        format!(
            "docs/specs/012-quality.md:{line}: {id} is due in the completed milestone M0 but \
             lacks a passing C test (QA-030, QA-038)"
        )
    }

    #[test]
    fn each_test_binary_is_read_from_the_report_of_the_profile_that_runs_it() {
        covers!("QA-030", "QA-093");
        assert_eq!(
            profile_of("firecraft-platform-native::keychain"),
            "keychain"
        );
        assert_eq!(profile_of("firecraft-testkit::emulators"), "e2e");
        assert_eq!(profile_of("firecraft-testkit::web"), "web");
        assert_eq!(profile_of("firecraft::self_test"), "desktop");
        assert_eq!(profile_of("firecraft-platform-native"), CI_PROFILE);
        assert_eq!(profile_of("firecraft-platform-native::store"), CI_PROFILE);
        // The drive-letter test changes the machine as the keychain's do, and runs in their row.
        assert_eq!(profile_of("firecraft-platform-native::drives"), "keychain");
        // Every binary the ci profile leaves out has a report of its own; only the keychain
        // row's two binaries share one.
        let mut seen = BTreeSet::new();
        for (package, binary) in CI_EXCLUDED_BINARIES {
            let profile = profile_of(&format!("{package}::{binary}"));
            assert_ne!(profile, CI_PROFILE, "{package}::{binary}");
            assert!(PROFILES.contains(&profile), "{profile}");
            assert!(
                seen.insert(profile) || (*binary == "drives" && profile == "keychain"),
                "{profile}"
            );
        }
    }

    #[test]
    fn the_markers_of_a_binary_compiled_on_one_system_count_only_there() {
        // The drive-letter test is compiled on Windows only: elsewhere its binary is empty, so
        // its markers would wait for a result that is never written.
        covers!("QA-030", "QA-093");
        let marker = |test: &str| crate::markers::Marker {
            test: test.to_owned(),
            kind: Verify::C,
            ids: vec![String::from("SEC-126")],
            path: String::from("tests/x.rs"),
            line: 1,
        };
        let scan = crate::markers::Scan {
            markers: vec![marker("pkg::store a")],
            system_markers: vec![(marker("firecraft-platform-native::drives b"), "windows")],
            ..crate::markers::Scan::default()
        };
        let tests = |os: &str| -> Vec<String> {
            markers_here(&scan, os)
                .into_iter()
                .map(|marker| marker.test)
                .collect()
        };
        assert_eq!(
            tests("windows"),
            ["pkg::store a", "firecraft-platform-native::drives b"]
        );
        assert_eq!(tests("macos"), ["pkg::store a"]);
        assert_eq!(tests("linux"), ["pkg::store a"]);
        // The one that changes the machine is left out of the ci profile, so that its every test must
        // be ignored, and is read from the keychain report. The other one runs with the rest.
        let expected = [
            ("firecraft-platform-native::drives", "keychain"),
            ("firecraft-platform-native::second_start_windows", "ci"),
        ];
        let table = SYSTEM_BINARIES.iter().map(|system| {
            assert_eq!(system.condition, format!("#[cfg({})]", system.os));
            let left_out =
                crate::trace::ci_excluded_binary_ids().contains(&system.binary.to_owned());
            assert_eq!(left_out, profile_of(system.binary) != "ci");
            (system.binary, profile_of(system.binary))
        });
        assert!(table.eq(expected));
    }

    #[test]
    fn a_ci_contract_test_missing_from_its_report_is_not_excused_by_another_absent_report() {
        covers!("QA-030", "QA-093");
        // The ci report was read and lists none of the contract tests; the keychain and e2e
        // reports are absent.
        let none = Results::new();
        let matrix = contract(&none, &["keychain", "e2e", "web", "bench", "desktop"], &[]);
        assert_eq!(
            statuses(&matrix),
            [
                "unverified",
                "not judged",
                "not judged",
                "unverified",
                "unverified"
            ]
        );
        assert_eq!(matrix.not_judged, ["QA-002", "QA-003"]);
        assert_eq!(
            matrix.absent_reports.iter().collect::<Vec<_>>(),
            [E2E, KEYCHAIN]
        );
        // QA-001's test, and QA-004's ci test beside its keychain test, are missing from a report
        // that was read: a failure, which no absent report excuses.
        let found = problems(&matrix);
        assert!(found.contains(&lacks(1, "QA-001")), "{found:?}");
        assert!(found.contains(&lacks(4, "QA-004")), "{found:?}");
        assert!(
            !found.iter().any(|line| line.contains("not judged")),
            "{found:?}"
        );
        // Nor does the absence of the ci report itself: a C test of the ci profile runs
        // everywhere, as a unit test does.
        let matrix = contract(&none, &PROFILES, &[]);
        assert_eq!(statuses(&matrix)[0], "unverified");
        assert!(problems(&matrix).contains(&lacks(1, "QA-001")));
        // Once the ci test passes, QA-001 is proven. QA-004 has a test that waits for the keychain
        // report as well, and is not until that one passed too.
        let ci = results(&[(IN_CI, Outcome::Passed)]);
        let matrix = contract(&ci, &["keychain", "e2e"], &[]);
        assert_eq!(statuses(&matrix)[0], "verified");
        assert_eq!(statuses(&matrix)[3], "not judged");
        assert_eq!(matrix.not_judged, ["QA-002", "QA-003", "QA-004"]);
        assert_eq!(matrix.rows[3].kinds[0].1.waiting, [KEYCHAIN]);
        let both = results(&[(IN_CI, Outcome::Passed), (KEYCHAIN_TEST, Outcome::Passed)]);
        assert_eq!(statuses(&contract(&both, &["e2e"], &[]))[3], "verified");
    }

    #[test]
    fn a_keychain_contract_test_is_not_judged_without_its_report_and_judged_with_it() {
        covers!("QA-030", "QA-093");
        let ci = results(&[(IN_CI, Outcome::Passed)]);
        // A contributor's machine: no keychain report.
        let matrix = contract(&ci, &["keychain", "e2e"], &[]);
        assert_eq!(statuses(&matrix)[1], "not judged");
        let row = &matrix.rows[1].kinds[0].1;
        assert_eq!(row.absent, [KEYCHAIN]);
        // The report is read, and the test is judged by it.
        let passed = results(&[(IN_CI, Outcome::Passed), (KEYCHAIN_TEST, Outcome::Passed)]);
        assert_eq!(statuses(&contract(&passed, &["e2e"], &[]))[1], "verified");
        let failed = results(&[(IN_CI, Outcome::Passed), (KEYCHAIN_TEST, Outcome::Failed)]);
        let matrix = contract(&failed, &["e2e"], &[]);
        assert_eq!(statuses(&matrix)[1], "unverified");
        assert!(problems(&matrix).contains(&lacks(2, "QA-002")));
        // A report that was read but does not list the test is a failure too.
        let matrix = contract(&ci, &["e2e"], &[]);
        assert_eq!(statuses(&matrix)[1], "unverified");
        assert!(problems(&matrix).contains(&lacks(2, "QA-002")));
    }

    #[test]
    fn a_keychain_contract_test_is_not_applicable_where_its_proof_is_bound() {
        covers!("QA-030", "QA-093");
        // As LOC-017's keychain proof is bound to Linux until M11.
        let bound = PlatformBound {
            check: "keychain",
            profile: "keychain",
            requirement: "QA-002",
            verify: Verify::C,
            ..BOUND
        };
        let ci = results(&[(IN_CI, Outcome::Passed)]);
        let matrix = contract(&ci, &["keychain", "e2e"], &[&bound]);
        assert_eq!(statuses(&matrix)[1], "not applicable");
        assert!(!matrix.not_judged.contains(&String::from("QA-002")));
        assert_eq!(statuses(&matrix)[3], "verified");
        // The report that is never written there excuses no other requirement's keychain test:
        // with QA-004's proof bound instead, QA-002's test waits for that report in vain.
        let other = PlatformBound {
            requirement: "QA-004",
            ..bound
        };
        let matrix = contract(&ci, &["keychain", "e2e"], &[&other]);
        assert_eq!(statuses(&matrix)[1], "unverified");
        assert!(!matrix.not_judged.contains(&String::from("QA-002")));
        assert!(problems(&matrix).contains(&lacks(2, "QA-002")));
        // A keychain test that ran there is judged as everywhere.
        let failed = results(&[(IN_CI, Outcome::Passed), (KEYCHAIN_TEST, Outcome::Failed)]);
        let matrix = contract(&failed, &["e2e"], &[&bound]);
        assert_eq!(statuses(&matrix)[1], "unverified");
    }

    #[test]
    fn an_emulator_contract_test_is_not_judged_where_the_emulators_did_not_run() {
        covers!("QA-030", "QA-093");
        let ci = results(&[(IN_CI, Outcome::Passed)]);
        let matrix = contract(&ci, &["keychain", "e2e"], &[]);
        assert_eq!(statuses(&matrix)[2], "not judged");
        assert_eq!(matrix.rows[2].kinds[0].1.absent, [E2E]);
        let ran = results(&[(IN_CI, Outcome::Passed), (EMULATOR_TEST, Outcome::Passed)]);
        assert_eq!(statuses(&contract(&ran, &["keychain"], &[]))[2], "verified");
        // The emulators ran, and their report does not list the test: a failure.
        let matrix = contract(&ci, &["keychain"], &[]);
        assert_eq!(statuses(&matrix)[2], "unverified");
        assert!(problems(&matrix).contains(&lacks(3, "QA-003")));
    }

    #[test]
    fn a_contract_test_that_another_profile_runs_counts_for_nothing() {
        covers!("QA-030");
        // The web smoke binary passed, but its report holds no contract tests.
        let ran = results(&[(IN_CI, Outcome::Passed), (WEB_TEST, Outcome::Passed)]);
        let matrix = contract(&ran, &["keychain", "e2e"], &[]);
        assert_eq!(statuses(&matrix)[4], "unverified");
        let found = problems(&matrix);
        assert!(found.contains(&lacks(5, "QA-005")), "{found:?}");
        assert!(
            found.contains(
                &"src/lib.rs:3: covers!(C: ...) in firecraft-testkit::web the_app_starts names \
                  QA-005, but the web profile runs the binary firecraft-testkit::web, and a C \
                  test's result comes only from the ci, e2e or keychain report, so the marker \
                  counts for nothing (QA-030); give the marker the kind of the tests that profile \
                  runs, or move the test"
                    .to_owned()
            ),
            "{found:?}"
        );
        // Without its report, it is not judged either: it is a failure.
        let matrix = contract(&results(&[(IN_CI, Outcome::Passed)]), &["web"], &[]);
        assert_eq!(statuses(&matrix)[4], "unverified");
        assert!(!matrix.not_judged.contains(&String::from("QA-005")));
    }
}
