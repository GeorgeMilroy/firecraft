//! `cargo xtask trace`: the matrix from requirement to tests to result (QA-030, QA-037, QA-038).
//!
//! - The `covers!` markers come from the workspace's Rust sources (see `markers.rs`); each is
//!   attributed to its test by full name. A marker outside a test, or naming a requirement that
//!   does not exist, is an error.
//! - Test results come from the JUnit report of nextest's `ci` profile,
//!   `target/nextest/ci/junit.xml`. `cargo xtask trace` reads the report the last run left;
//!   `cargo xtask trace --run` runs the tests first. `cargo xtask ci` runs the tests once and
//!   then reads their report. A test that was skipped, or that is missing from the report, does
//!   not count.
//! - Requirements verified by review (R) or manual script (M) take the newest evidence record in
//!   `docs/evidence/<ID>/` (see `evidence.rs`).
//!
//! The matrix is written to `target/trace/trace.md` and `target/trace/trace.json`. The check
//! fails when a requirement due in a completed milestone (`docs/specs/milestones.toml`) lacks a
//! passing test of each kind its Verify column names, or a passing evidence record; and when a
//! marker or an evidence record is malformed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::catalog::{Catalog, Milestone, Problem, Verify};
use crate::evidence::{self, Record};
use crate::junit::{self, Outcome, Results};
use crate::markers::{self, Marker, Target};
use crate::{process, repo};

pub const OUTPUT_DIR: &str = "target/trace";
pub const JUNIT: &str = "target/nextest/ci/junit.xml";

/// What is known about one Verify code of one requirement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KindResult {
    /// Tests naming the requirement with this kind, with their outcome; `None` when the report
    /// does not list them.
    pub tests: Vec<(String, Option<Outcome>)>,
    /// The newest evidence record, for R and M.
    pub evidence: Option<Record>,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Every Verify code is satisfied.
    Verified,
    /// Some are.
    Partial,
    /// None is.
    Unverified,
    /// Withdrawn; nothing to verify.
    Withdrawn,
}

impl Status {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Partial => "partial",
            Self::Unverified => "unverified",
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
}

/// Inputs of the matrix, all as values.
pub struct Input<'a> {
    pub catalog: &'a Catalog,
    pub completed: &'a [Milestone],
    pub markers: &'a [Marker],
    /// `None` when there is no report.
    pub results: Option<&'a Results>,
    pub evidence: &'a [Record],
}

pub fn build(input: &Input<'_>) -> Matrix {
    let mut matrix = Matrix {
        markers: input.markers.len(),
        ..Matrix::default()
    };
    let mut tests_by_requirement: BTreeMap<&str, BTreeMap<Verify, BTreeSet<&str>>> =
        BTreeMap::new();
    let mut tests: BTreeSet<&str> = BTreeSet::new();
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
            tests_by_requirement
                .entry(id)
                .or_default()
                .entry(marker.kind)
                .or_default()
                .insert(&marker.test);
        }
    }
    matrix.tests = tests.len();
    let mut newest: BTreeMap<&str, &Record> = BTreeMap::new();
    for record in input.evidence {
        let entry = newest.entry(&record.requirement).or_insert(record);
        if record.date > entry.date {
            *entry = record;
        }
    }
    for requirement in input.catalog.requirements.values() {
        let found = tests_by_requirement.get(requirement.id.as_str());
        let kinds: Vec<(Verify, KindResult)> = requirement
            .verify
            .iter()
            .map(|verify| {
                let tests = found
                    .and_then(|kinds| kinds.get(verify))
                    .map(|tests| {
                        tests
                            .iter()
                            .map(|test| {
                                let outcome = input
                                    .results
                                    .and_then(|results| results.get(*test).copied());
                                ((*test).to_owned(), outcome)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let evidence = (!verify.is_test())
                    .then(|| {
                        newest
                            .get(requirement.id.as_str())
                            .map(|record| (*record).clone())
                    })
                    .flatten();
                (*verify, KindResult { tests, evidence })
            })
            .collect();
        let other_kinds = found
            .into_iter()
            .flatten()
            .filter(|(kind, _)| !requirement.verify.contains(kind))
            .flat_map(|(kind, tests)| tests.iter().map(|test| (*kind, (*test).to_owned())))
            .collect();
        let satisfied = kinds
            .iter()
            .filter(|(verify, result)| result.satisfied(*verify))
            .count();
        let status = if requirement.withdrawn {
            Status::Withdrawn
        } else if satisfied == kinds.len() {
            Status::Verified
        } else if satisfied > 0 {
            Status::Partial
        } else {
            Status::Unverified
        };
        let due = !requirement.withdrawn && input.completed.contains(&requirement.milestone);
        if due && status != Status::Verified {
            let missing: Vec<String> = kinds
                .iter()
                .filter(|(verify, result)| !result.satisfied(*verify))
                .map(|(verify, _)| {
                    if verify.is_test() {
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
    matrix
}

/// Totals per milestone: requirements, verified, partial, unverified.
pub fn totals(matrix: &Matrix) -> BTreeMap<Milestone, [usize; 4]> {
    let mut totals: BTreeMap<Milestone, [usize; 4]> = BTreeMap::new();
    for row in &matrix.rows {
        if row.status == Status::Withdrawn {
            continue;
        }
        let counts = totals.entry(row.milestone).or_insert([0; 4]);
        let slot = match row.status {
            Status::Verified => 1,
            Status::Partial => 2,
            _ => 3,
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
            Some(record) => format!("{verify}: {} ({})", record.verdict, record.date),
            None => format!("{verify}: no record"),
        };
    }
    if result.tests.is_empty() {
        return format!("{verify}: no test");
    }
    if !have_results {
        return format!("{verify}: {} test(s), no results", result.tests.len());
    }
    format!(
        "{verify}: {}/{} passing",
        result.passing(),
        result.tests.len()
    )
}

pub fn markdown(matrix: &Matrix, completed: &[Milestone], have_results: bool) -> String {
    let mut out = String::from("# Trace matrix\n\nGenerated by `cargo xtask trace` (QA-030).\n");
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
    if !have_results {
        let _ = writeln!(
            out,
            "\nNo test report was read: test results are not included."
        );
    }
    out.push_str("\n| Milestone | Requirements | Verified | Partial | Unverified |\n| --- | --- | --- | --- | --- |\n");
    for (milestone, [all, verified, partial, unverified]) in totals(matrix) {
        let _ = writeln!(
            out,
            "| {milestone} | {all} | {verified} | {partial} | {unverified} |"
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
                            "examined": record.examined,
                            "by": record.by,
                            "result": record.verdict.to_string(),
                        })
                    });
                    (
                        verify.code().to_owned(),
                        json!({
                            "satisfied": result.satisfied(*verify),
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
            })
        })
        .collect();
    json!({
        "completed": completed.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "test_results": have_results,
        "markers": matrix.markers,
        "tests": matrix.tests,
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

fn evidence_records(catalog: &Catalog) -> Result<(Vec<Record>, Vec<Problem>), String> {
    let mut records = Vec::new();
    let mut problems = Vec::new();
    for path in repo::files()? {
        if !path.starts_with(evidence::DIR) || evidence::record_path(&path).is_none() {
            continue;
        }
        let text = repo::read(&path)?;
        match evidence::parse(&path, &text, &|id| catalog.requirements.contains_key(id)) {
            Ok(record) => records.push(record),
            Err(problem) => problems.push(problem),
        }
    }
    Ok((records, problems))
}

pub fn run(run_tests: bool) -> Result<(), String> {
    if run_tests {
        run_nextest()?;
    }
    let results = match repo::read(JUNIT) {
        Ok(xml) => Some(junit::parse(&xml).map_err(|error| format!("{JUNIT}: {error}"))?),
        Err(_) => None,
    };
    report(results.as_ref())
}

/// Runs the tests with the `ci` profile, which writes the JUnit report. An old report is removed
/// first, so that a run that fails to write one cannot leave stale results behind.
pub fn run_nextest() -> Result<(), String> {
    let junit = repo::path(JUNIT)?;
    if junit.exists() {
        std::fs::remove_file(&junit).map_err(|error| format!("cannot remove {JUNIT}: {error}"))?;
    }
    process::cargo(&[
        "nextest",
        "run",
        "--workspace",
        "--all-features",
        "--locked",
        "--profile",
        "ci",
    ])
}

/// Builds and writes the matrix from the report given, and prints the summary.
pub fn report(results: Option<&Results>) -> Result<(), String> {
    let (_, catalog) = repo::catalog()?;
    let completed = repo::completed()?;
    let scan = markers::scan(
        &targets()?,
        &|path| std::fs::read_to_string(path).ok(),
        &|path| repo::relative(path).unwrap_or_else(|| path.to_string_lossy().into_owned()),
    );
    let (evidence, mut problems) = evidence_records(&catalog)?;
    problems.extend(scan.problems);
    let matrix = build(&Input {
        catalog: &catalog,
        completed: &completed,
        markers: &scan.markers,
        results,
        evidence: &evidence,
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
            Some(results) => format!("{} tests in {JUNIT}", results.len()),
            None => format!("none ({JUNIT} does not exist; run `cargo xtask trace --run`)"),
        }
    );
    println!(
        "trace: {:<9} {:>12} {:>9} {:>8} {:>11}",
        "Milestone", "Requirements", "Verified", "Partial", "Unverified"
    );
    for (milestone, [all, verified, partial, unverified]) in totals(&matrix) {
        let due = if completed.contains(&milestone) {
            " due"
        } else {
            ""
        };
        println!(
            "trace: {:<9} {all:>12} {verified:>9} {partial:>8} {unverified:>11}",
            format!("{milestone}{due}")
        );
    }
    println!("trace: wrote {OUTPUT_DIR}/trace.md and {OUTPUT_DIR}/trace.json");
    repo::report("trace", &problems)?;
    println!(
        "trace: passed ({})",
        if completed.is_empty() {
            String::from("no milestone is completed, so no requirement is due yet")
        } else {
            String::from("every requirement due is verified")
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Input, Status, build, markdown, to_json, totals};
    use crate::catalog::tests::{build as catalog, doc};
    use crate::catalog::{Milestone, Verify};
    use crate::date::Date;
    use crate::evidence::{Record, Verdict};
    use crate::junit::{Outcome, Results};
    use crate::markers::Marker;
    use firecraft_testkit::covers;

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
        Record {
            requirement: String::from("QA-002"),
            date: Date::parse(date).unwrap(),
            path: format!("docs/evidence/QA-002/{date}.md"),
            examined: String::from("abc"),
            by: String::from("someone"),
            verdict,
        }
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
            evidence,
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
            evidence: &[],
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
        assert_eq!(totals[&Milestone::Stage(0)], [2, 1, 1, 0]);
        assert_eq!(totals[&Milestone::Stage(1)], [1, 0, 0, 1]);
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
}
