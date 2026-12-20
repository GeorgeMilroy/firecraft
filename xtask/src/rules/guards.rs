//! QA-011: every Observed entry of the knowledge register is guarded, by a test or by a
//! recheck.
//!
//! An Observed fact was seen in an experiment and is stated in no documentation, so it may change
//! without notice. The "Guards / notes" column of each Observed entry must therefore say one of:
//!
//! - ``test: `<binary> <test path>` ``: a test that fails if the fact changes, named as
//!   `cargo xtask trace` and the test reports name it, such as
//!   `` `firecraft-ports egress::tests::wildcards_match_real_subdomains_only` ``. The name is
//!   matched against every test function the trace finds in the workspace's sources (all targets
//!   of `cargo metadata`, ignored tests included), so that a renamed or deleted test is caught
//!   before any test runs. Whether the test passes is the trace's business, not this rule's.
//! - `recheck: M<n>`: no test can observe the fact, so it is checked again at the start of
//!   milestone `n`, the first one that depends on it. That milestone may not come after the
//!   milestone of any requirement that cites the entry. Once `M<n>` is listed as completed in
//!   `docs/specs/milestones.toml`, the entry's `checked` date may not be older than the start of
//!   `M<n>`.
//!
//! The milestone file records which milestones are completed, not when they started. The start
//! of `M<n>` is therefore taken from the Git history: the date of the first commit whose
//! `milestones.toml` lists `M<n-1>` as completed, since stages are delivered in order (spec 013);
//! `M0` starts with the repository's first commit. A completed milestone whose start the history
//! cannot show (a shallow clone) is reported rather than assumed.
//!
//! Notes beside the guard are kept; the rule only looks for the two forms.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use super::{Finding, finding};
use crate::catalog::{Catalog, Doc, Milestone, parse_completed};
use crate::date::Date;
use crate::kc::{self, Status};
use crate::markers::{self, Target};
use crate::{markdown, process, repo};

const ID: &str = "QA-011";

/// A guard as the notes column writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Guard {
    /// `test: \`<binary> <path>\``.
    Test(String),
    /// `recheck: M<n>`.
    Recheck(Milestone),
}

/// The start of `word` in `text` where it begins a word.
fn word_starts<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(word).filter_map(move |(at, _)| {
        let before = text.get(..at)?.chars().next_back();
        (!before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then_some(at)
    })
}

/// The guards in a notes cell, or the reason one is malformed.
pub fn guards(notes: &str) -> Result<Vec<Guard>, String> {
    let mut found = Vec::new();
    for at in word_starts(notes, "test:") {
        let rest = notes
            .get(at.saturating_add("test:".len())..)
            .unwrap_or_default();
        let name = rest
            .trim_start()
            .strip_prefix('`')
            .and_then(|quoted| quoted.split_once('`'))
            .map(|(name, _)| name.trim());
        match name {
            Some(name) if !name.is_empty() => found.push(Guard::Test(name.to_owned())),
            _ => {
                return Err(String::from(
                    "`test:` must be followed by the test's name in backticks, as the trace \
                     names it: test: `<binary> <module path>::<test>`",
                ));
            }
        }
    }
    for at in word_starts(notes, "recheck:") {
        let rest = notes
            .get(at.saturating_add("recheck:".len())..)
            .unwrap_or_default()
            .trim_start();
        let token: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        match Milestone::parse(&token) {
            Some(milestone @ Milestone::Stage(_)) => found.push(Guard::Recheck(milestone)),
            _ => {
                return Err(format!(
                    "`recheck:` must name a milestone M0 to M13, not {:?}",
                    token
                ));
            }
        }
    }
    Ok(found)
}

/// What the rule needs besides the register.
pub struct Inputs<'a> {
    pub register: &'a Doc,
    pub catalog: &'a Catalog,
    pub completed: &'a [Milestone],
    /// When each completed milestone started, where the history shows it.
    pub starts: &'a BTreeMap<Milestone, Date>,
    /// Every test the trace knows, as `<binary> <path>`.
    pub tests: &'a BTreeSet<String>,
}

/// The notes cell of the register row on `line`.
fn notes_cell(register: &Doc, line: usize) -> Option<String> {
    let text = register.text.lines().nth(line.checked_sub(1)?)?;
    markdown::table_cells(text)?.into_iter().nth(4)
}

pub fn check(inputs: &Inputs<'_>) -> Vec<Finding> {
    let register = inputs.register;
    let report = kc::check(register, inputs.catalog, inputs.completed);
    let mut out = Vec::new();
    for entry in report
        .entries
        .iter()
        .filter(|entry| entry.status == Status::Observed)
    {
        let mut add = |message: String| {
            out.push(finding(&register.path, entry.line, ID, message));
        };
        let notes = notes_cell(register, entry.line).unwrap_or_default();
        let found = match guards(&notes) {
            Ok(found) => found,
            Err(message) => {
                add(format!("{}: {message}", entry.id));
                continue;
            }
        };
        let citing = report
            .cited_by(&entry.id)
            .iter()
            .filter(|citation| matches!(citation.milestone, Milestone::Stage(_)))
            .min_by_key(|citation| citation.milestone);
        if found.is_empty() {
            let hint = citing.map_or_else(String::new, |citation| {
                format!(
                    "; {} cites it and is due in {}",
                    citation.requirement, citation.milestone
                )
            });
            add(format!(
                "{} is Observed but its notes name no guard: write test: `<binary> <test path>` \
                 for a test that fails if the fact changes, or recheck: M<n> for the first \
                 milestone that depends on it{hint}",
                entry.id
            ));
            continue;
        }
        for guard in found {
            match guard {
                Guard::Test(name) => {
                    if !inputs.tests.contains(&name) {
                        add(format!(
                            "{}: the guard test `{name}` does not exist; name it as the trace \
                             does, `<binary> <module path>::<test>`",
                            entry.id
                        ));
                    }
                }
                Guard::Recheck(milestone) => {
                    if let Some(citation) = citing
                        && citation.milestone < milestone
                    {
                        add(format!(
                            "{}: recheck: {milestone} comes after {}, which cites it and is due \
                             in {}; recheck it by the first milestone that depends on it",
                            entry.id, citation.requirement, citation.milestone
                        ));
                    }
                    if !inputs.completed.contains(&milestone) {
                        continue;
                    }
                    match (inputs.starts.get(&milestone), entry.checked) {
                        (None, _) => add(format!(
                            "{}: {milestone} is completed, but the Git history does not show \
                             when it started, so the recheck cannot be confirmed (fetch the \
                             full history)",
                            entry.id
                        )),
                        (Some(start), Some(checked)) if checked < *start => add(format!(
                            "{}: checked {checked}, before {milestone} started on {start}; \
                             {milestone} is completed, so the entry was due to be checked again \
                             at its start",
                            entry.id
                        )),
                        _ => {}
                    }
                }
            }
        }
    }
    out
}

/// When each completed milestone started, from the history of the milestone file: `M0` with the
/// first commit, `M<n>` with the first commit that lists `M<n-1>` as completed. `log` is
/// `(date, completed milestones)` for each commit that changed the file, oldest first.
pub fn starts(
    first_commit: Date,
    log: &[(Date, Vec<Milestone>)],
    completed: &[Milestone],
) -> BTreeMap<Milestone, Date> {
    let mut starts = BTreeMap::new();
    for milestone in completed {
        let Milestone::Stage(stage) = *milestone else {
            continue;
        };
        let start = match stage.checked_sub(1) {
            None => Some(first_commit),
            Some(previous) => log
                .iter()
                .find(|(_, listed)| listed.contains(&Milestone::Stage(previous)))
                .map(|(date, _)| *date),
        };
        if let Some(start) = start {
            starts.insert(*milestone, start);
        }
    }
    starts
}

/// The start dates of the completed milestones, read from Git. Only called when a milestone is
/// completed, so that a clone without history works until then.
fn read_starts(completed: &[Milestone]) -> Result<BTreeMap<Milestone, Date>, String> {
    let date = |text: &str| Date::parse(text.trim());
    let roots = process::git(&["log", "--max-parents=0", "--format=%cs"])?;
    let Some(first) = roots.lines().filter_map(date).min() else {
        return Ok(BTreeMap::new());
    };
    let commits = process::git(&[
        "log",
        "--reverse",
        "--format=%H %cs",
        "--",
        repo::MILESTONES,
    ])?;
    let mut log = Vec::new();
    for line in commits.lines() {
        let Some((hash, day)) = line.split_once(' ') else {
            continue;
        };
        let Some(day) = date(day) else {
            continue;
        };
        let text = process::git(&["show", &format!("{hash}:{}", repo::MILESTONES)])?;
        log.push((day, parse_completed(&text).unwrap_or_default()));
    }
    Ok(starts(first, &log, completed))
}

/// Every test function of the workspace, as the trace names it.
fn workspace_tests() -> Result<BTreeSet<String>, String> {
    let output =
        process::cargo_output(&["metadata", "--format-version", "1", "--no-deps", "--locked"])?;
    let json: Value = serde_json::from_slice(&output)
        .map_err(|error| format!("cannot parse the output of `cargo metadata`: {error}"))?;
    let mut targets = Vec::new();
    for package in json
        .get("packages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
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
            let kind = target
                .get("kind")
                .and_then(Value::as_array)
                .and_then(|kinds| kinds.first())
                .and_then(Value::as_str);
            // The same binary IDs as nextest and `cargo xtask trace` use.
            let binary = match kind {
                Some("bin") => format!("{name}::bin/{target_name}"),
                Some("test") => format!("{name}::{target_name}"),
                Some("bench") => format!("{name}::bench/{target_name}"),
                Some("example") => format!("{name}::example/{target_name}"),
                Some("custom-build") | None => continue,
                Some(_) => name.to_owned(),
            };
            if let Some(root) = target.get("src_path").and_then(Value::as_str) {
                targets.push(Target {
                    binary,
                    root: root.into(),
                });
            }
        }
    }
    let scan = markers::scan(
        &targets,
        crate::trace::SYSTEM_BINARIES,
        &|path: &Path| std::fs::read_to_string(path).ok(),
        &|path: &Path| path.to_string_lossy().into_owned(),
    );
    Ok(scan.tests.into_keys().collect())
}

pub fn run() -> Result<Vec<Finding>, String> {
    let (_, catalog) = repo::catalog()?;
    let register = Doc {
        path: kc::REGISTER.to_owned(),
        text: repo::read(kc::REGISTER)?,
    };
    let completed = repo::completed()?;
    let starts = if completed.is_empty() {
        BTreeMap::new()
    } else {
        read_starts(&completed)?
    };
    let tests = workspace_tests()?;
    Ok(check(&Inputs {
        register: &register,
        catalog: &catalog,
        completed: &completed,
        starts: &starts,
        tests: &tests,
    }))
}

#[cfg(test)]
mod tests {
    use super::{Guard, Inputs, check, guards, run, starts};
    use crate::catalog::Milestone;
    use crate::catalog::tests::{build, doc};
    use crate::date::Date;
    use firecraft_testkit::covers;
    use std::collections::{BTreeMap, BTreeSet};

    const PATH: &str = "docs/research/knowledge-register.md";

    fn register(notes: &str) -> String {
        format!(
            "| ID | Fact | Status | Source · checked | Guards / notes |\n\
             | --- | --- | --- | --- | --- |\n\
             | KC-001 | A | Verified | GID · 2026-12-19 | |\n\
             | KC-002 | B | Observed | Experiment · 2026-12-19 | {notes} |\n"
        )
    }

    const SPEC: &str = "| FS-001 | It MUST page (KC-002). | M2 | U |\n";

    fn date(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    fn run_with(
        notes: &str,
        completed: &[Milestone],
        starts: &BTreeMap<Milestone, Date>,
    ) -> Vec<String> {
        let register = doc(PATH, &register(notes));
        let (catalog, problems) =
            build(&[doc("docs/specs/007-firestore.md", SPEC), register.clone()]);
        assert_eq!(problems, Vec::<String>::new());
        let tests = BTreeSet::from([String::from("firecraft-ports egress::tests::a_test")]);
        check(&Inputs {
            register: &register,
            catalog: &catalog,
            completed,
            starts,
            tests: &tests,
        })
        .iter()
        .map(ToString::to_string)
        .collect()
    }

    /// KC-001 is Verified with empty notes throughout: only Observed entries need a guard.
    fn passes(notes: &str) {
        assert_eq!(
            run_with(notes, &[], &BTreeMap::new()),
            Vec::<String>::new(),
            "{notes}"
        );
    }

    #[test]
    fn guards_are_read_from_the_notes() {
        covers!("QA-011");
        assert_eq!(
            guards("Undocumented. test: `pkg mod::tests::name`; and more"),
            Ok(vec![Guard::Test(String::from("pkg mod::tests::name"))])
        );
        assert_eq!(
            guards("recheck: M1. Settle before M2"),
            Ok(vec![Guard::Recheck(Milestone::Stage(1))])
        );
        assert_eq!(guards("Nothing here; retest: M1"), Ok(vec![]));
        assert!(guards("test: pkg name").is_err());
        assert!(guards("recheck: Later").is_err());
        assert!(guards("recheck: soon").is_err());
    }

    #[test]
    fn an_observed_entry_names_an_existing_test_or_a_recheck() {
        covers!("QA-011");
        passes("Notes first. test: `firecraft-ports egress::tests::a_test`");
        passes("recheck: M1");
        passes("recheck: M2");
        assert_eq!(
            run_with("Undocumented; a canary watches it", &[], &BTreeMap::new()),
            [
                "docs/research/knowledge-register.md:4: KC-002 is Observed but its notes name no \
                 guard: write test: `<binary> <test path>` for a test that fails if the fact \
                 changes, or recheck: M<n> for the first milestone that depends on it; FS-001 \
                 cites it and is due in M2 [QA-011]"
            ]
        );
        assert_eq!(
            run_with(
                "test: `firecraft-ports egress::tests::gone`",
                &[],
                &BTreeMap::new()
            ),
            [
                "docs/research/knowledge-register.md:4: KC-002: the guard test \
                 `firecraft-ports egress::tests::gone` does not exist; name it as the trace does, \
                 `<binary> <module path>::<test>` [QA-011]"
            ]
        );
    }

    #[test]
    fn a_recheck_is_due_by_the_first_citing_milestone() {
        covers!("QA-011");
        assert_eq!(
            run_with("recheck: M3", &[], &BTreeMap::new()),
            [
                "docs/research/knowledge-register.md:4: KC-002: recheck: M3 comes after FS-001, \
                 which cites it and is due in M2; recheck it by the first milestone that depends \
                 on it [QA-011]"
            ]
        );
    }

    #[test]
    fn a_completed_milestone_needs_a_check_since_its_start() {
        covers!("QA-011", "QA-037");
        let completed = [Milestone::Stage(0), Milestone::Stage(1)];
        let mut started = BTreeMap::new();
        started.insert(Milestone::Stage(0), date("2026-12-01"));
        started.insert(Milestone::Stage(1), date("2026-12-19"));
        assert_eq!(
            run_with("recheck: M1", &completed, &started),
            Vec::<String>::new()
        );
        started.insert(Milestone::Stage(1), date("2026-12-20"));
        assert_eq!(
            run_with("recheck: M1", &completed, &started),
            [
                "docs/research/knowledge-register.md:4: KC-002: checked 2026-12-19, before M1 \
                 started on 2026-12-20; M1 is completed, so the entry was due to be checked again \
                 at its start [QA-011]"
            ]
        );
        // Not completed yet: nothing to confirm.
        assert_eq!(
            run_with("recheck: M2", &completed, &started),
            Vec::<String>::new()
        );
        started.remove(&Milestone::Stage(1));
        let found = run_with("recheck: M1", &completed, &started);
        assert_eq!(found.len(), 1);
        assert!(
            found[0].contains("does not show when it started"),
            "{found:?}"
        );
    }

    #[test]
    fn milestone_starts_come_from_the_history_of_the_milestone_file() {
        covers!("QA-011", "QA-037");
        let log = vec![
            (date("2026-12-19"), vec![]),
            (date("2027-02-01"), vec![Milestone::Stage(0)]),
            (date("2027-02-03"), vec![Milestone::Stage(0)]),
            (
                date("2027-05-01"),
                vec![Milestone::Stage(0), Milestone::Stage(1)],
            ),
        ];
        let completed = [
            Milestone::Stage(0),
            Milestone::Stage(1),
            Milestone::Stage(2),
        ];
        let found = starts(date("2026-12-18"), &log, &completed);
        assert_eq!(
            found,
            BTreeMap::from([
                (Milestone::Stage(0), date("2026-12-18")),
                (Milestone::Stage(1), date("2027-02-01")),
                (Milestone::Stage(2), date("2027-05-01")),
            ])
        );
        let found = starts(date("2026-12-18"), &log[..1], &completed);
        assert_eq!(found.len(), 1, "only M0's start is known: {found:?}");
    }

    #[test]
    fn every_observed_register_entry_is_guarded() {
        covers!("QA-011");
        let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(found, Vec::<String>::new());
    }
}
