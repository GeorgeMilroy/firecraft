//! `cargo xtask kc`: the knowledge register (QA-012).
//!
//! Reports every entry that is Inferred or Open, or whose last check is older than 180 days, with
//! the requirements that cite it. Fails when an entry carries a status other than the five the
//! register defines, when a row is malformed, or when a requirement due in a completed milestone
//! (QA-037) cites an entry that is not Verified or Observed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::catalog::{Catalog, Doc, Milestone, Problem};
use crate::date::Date;
use crate::{markdown, repo};

pub const REGISTER: &str = "docs/research/knowledge-register.md";

/// Entries checked longer ago than this are due for another check (register rules).
pub const MAX_AGE_DAYS: i64 = 180;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Verified,
    Observed,
    Inferred,
    Open,
    Contradicted,
}

impl Status {
    const ALL: [Self; 5] = [
        Self::Verified,
        Self::Observed,
        Self::Inferred,
        Self::Open,
        Self::Contradicted,
    ];

    /// Reads a status cell. `Contradicted → corrected` is the register's way of saying that the
    /// entry was corrected in place, as its rules require, and counts as Contradicted.
    pub fn parse(cell: &str) -> Option<Self> {
        let cell = markdown::unemphasize(cell);
        let cell = cell
            .strip_suffix("→ corrected")
            .filter(|rest| rest.trim_end() == "Contradicted")
            .map_or(cell, str::trim_end);
        Self::ALL.into_iter().find(|status| status.name() == cell)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Verified => "Verified",
            Self::Observed => "Observed",
            Self::Inferred => "Inferred",
            Self::Open => "Open",
            Self::Contradicted => "Contradicted",
        }
    }

    /// Whether code may rely on it (QA-010).
    pub const fn is_settled(self) -> bool {
        matches!(self, Self::Verified | Self::Observed)
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub line: usize,
    pub status: Status,
    /// When it was last checked; `None` when the register shows `—`.
    pub checked: Option<Date>,
}

/// A requirement that cites an entry.
#[derive(Clone, Debug)]
pub struct Citation {
    pub requirement: String,
    pub milestone: Milestone,
    pub due: bool,
}

#[derive(Debug, Default)]
pub struct Report {
    pub entries: Vec<Entry>,
    pub citations: BTreeMap<String, Vec<Citation>>,
    pub problems: Vec<Problem>,
}

impl Report {
    pub fn cited_by(&self, id: &str) -> &[Citation] {
        self.citations.get(id).map_or(&[], Vec::as_slice)
    }

    pub fn is_stale(entry: &Entry, today: Date) -> bool {
        entry
            .checked
            .is_some_and(|checked| checked.days_until(today) > MAX_AGE_DAYS)
    }
}

/// Reads the register rows: `| ID | Fact | Status | Source · checked | Guards / notes |`.
pub fn read_entries(register: &Doc, problems: &mut Vec<Problem>) -> Vec<Entry> {
    let mut entries = Vec::new();
    for line in markdown::lines(&register.text) {
        if line.fenced {
            continue;
        }
        let Some(cells) = markdown::table_cells(line.text) else {
            continue;
        };
        let Some(id) = cells.first().map(|cell| markdown::unemphasize(cell)) else {
            continue;
        };
        if !id.starts_with("KC-") {
            continue;
        }
        let mut report =
            |message: String| problems.push(Problem::new(&register.path, line.number, message));
        let [_, _, status, source, _] = cells.as_slice() else {
            report(format!(
                "{id} has {} columns; a register row has 5: ID, Fact, Status, Source · checked, \
                 Guards / notes",
                cells.len()
            ));
            continue;
        };
        let Some(parsed) = Status::parse(status) else {
            report(format!(
                "{id} has status {status:?}; the register defines only Verified, Observed, \
                 Inferred, Open and Contradicted"
            ));
            continue;
        };
        let checked = match checked_date(source) {
            Ok(checked) => checked,
            Err(message) => {
                report(format!("{id}: {message}"));
                continue;
            }
        };
        if checked.is_none() && matches!(parsed, Status::Verified | Status::Observed) {
            report(format!(
                "{id} is {parsed} but gives no date checked after `·`"
            ));
        }
        entries.push(Entry {
            id: id.to_owned(),
            line: line.number,
            status: parsed,
            checked,
        });
    }
    entries
}

/// The date after the `·` of the source column, or `None` for `—`.
fn checked_date(source: &str) -> Result<Option<Date>, String> {
    if source.trim() == "—" {
        return Ok(None);
    }
    let Some((_, after)) = source.split_once('·') else {
        return Err(format!(
            "source {source:?} gives no date checked: expected `source · YYYY-MM-DD`, or `—`"
        ));
    };
    let after = after.trim_start();
    after
        .get(..10)
        .and_then(Date::parse)
        .map(Some)
        .ok_or_else(|| format!("the date checked in {source:?} is not a date in YYYY-MM-DD form"))
}

/// The number of a register ID, without its letter: 114 for `KC-114a`.
fn entry_number(id: &str) -> Option<u32> {
    let digits: String = id
        .strip_prefix("KC-")?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The register entries a requirement's text cites, once each and in order. A range such as
/// `KC-114 to KC-117` cites every entry from the first to the last, letters included.
fn cited_entries(text: &str, entries: &[Entry]) -> BTreeSet<String> {
    let found = markdown::cited_ids(text, &|prefix| prefix == "KC");
    let mut cited: BTreeSet<String> = found.iter().map(|cited| cited.id.to_owned()).collect();
    for pair in found.windows(2) {
        let [low, high] = pair else {
            continue;
        };
        let between = text.get(low.start.saturating_add(low.id.len())..high.start);
        if between != Some(" to ") {
            continue;
        }
        if let (Some(from), Some(to)) = (entry_number(low.id), entry_number(high.id)) {
            cited.extend(
                entries
                    .iter()
                    .filter(|entry| entry_number(&entry.id).is_some_and(|n| from <= n && n <= to))
                    .map(|entry| entry.id.clone()),
            );
        }
    }
    cited
}

pub fn check(register: &Doc, catalog: &Catalog, completed: &[Milestone]) -> Report {
    let mut report = Report::default();
    report.entries = read_entries(register, &mut report.problems);
    let known: BTreeSet<&str> = report
        .entries
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    let mut missing = Vec::new();
    for requirement in catalog.requirements.values() {
        let due = completed.contains(&requirement.milestone) && !requirement.withdrawn;
        let cited = cited_entries(&requirement.text, &report.entries);
        for id in cited {
            if !known.contains(id.as_str()) {
                missing.push(Problem::new(
                    &requirement.path,
                    requirement.line,
                    format!(
                        "{} cites {id}, which has no entry in {REGISTER} (QA-010, QA-012)",
                        requirement.id
                    ),
                ));
            }
            report.citations.entry(id).or_default().push(Citation {
                requirement: requirement.id.clone(),
                milestone: requirement.milestone,
                due,
            });
        }
    }
    let mut problems = Vec::new();
    for entry in &report.entries {
        if entry.status.is_settled() {
            continue;
        }
        for citation in report.cited_by(&entry.id) {
            if citation.due {
                problems.push(Problem::new(
                    &register.path,
                    entry.line,
                    format!(
                        "{} is {}, but {} is due in the completed milestone {} and cites it \
                         (QA-012, QA-013)",
                        entry.id, entry.status, citation.requirement, citation.milestone
                    ),
                ));
            }
        }
    }
    report.problems.extend(problems);
    report.problems.extend(missing);
    report
}

fn describe(citations: &[Citation]) -> String {
    if citations.is_empty() {
        return String::from("cited by no requirement");
    }
    let list: Vec<String> = citations
        .iter()
        .map(|citation| format!("{} ({})", citation.requirement, citation.milestone))
        .collect();
    format!("cited by {}", list.join(", "))
}

pub fn run(today: Date) -> Result<(), String> {
    let (docs, catalog) = repo::catalog()?;
    let register = docs
        .iter()
        .find(|doc| doc.path == REGISTER)
        .ok_or_else(|| format!("{REGISTER} is missing"))?;
    let completed = repo::completed()?;
    let report = check(register, &catalog, &completed);

    let mut counts: BTreeMap<Status, usize> = BTreeMap::new();
    for entry in &report.entries {
        let count = counts.entry(entry.status).or_insert(0);
        *count = count.saturating_add(1);
    }
    let unsettled: Vec<&Entry> = report
        .entries
        .iter()
        .filter(|entry| matches!(entry.status, Status::Inferred | Status::Open))
        .collect();
    let stale: Vec<&Entry> = report
        .entries
        .iter()
        .filter(|entry| Report::is_stale(entry, today))
        .collect();
    println!("kc: Inferred or Open entries, to settle before the requirements citing them:");
    for entry in &unsettled {
        println!(
            "  {} {}: {}",
            entry.id,
            entry.status,
            describe(report.cited_by(&entry.id))
        );
    }
    println!("kc: entries last checked more than {MAX_AGE_DAYS} days before {today}:");
    if stale.is_empty() {
        println!("  none");
    }
    for entry in &stale {
        let checked = entry
            .checked
            .map(|date| date.to_string())
            .unwrap_or_default();
        println!(
            "  {} {} (checked {checked}): {}",
            entry.id,
            entry.status,
            describe(report.cited_by(&entry.id))
        );
    }
    let summary: Vec<String> = counts
        .iter()
        .map(|(status, count)| format!("{count} {status}"))
        .collect();
    println!(
        "kc: {} entries ({}); {} to settle, {} older than {MAX_AGE_DAYS} days; completed \
         milestones: {}",
        report.entries.len(),
        summary.join(", "),
        unsettled.len(),
        stale.len(),
        if completed.is_empty() {
            String::from("none")
        } else {
            completed
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    repo::report("kc", &report.problems)?;
    println!("kc: passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Report, Status, check};
    use crate::catalog::Milestone;
    use crate::catalog::tests::{build, doc};
    use crate::date::Date;
    use firecraft_testkit::covers;

    const REGISTER: &str = "\
| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-001 | A | Verified | GID `/x` · 2026-12-19 | |
| KC-002 | B | Inferred | — | |
| KC-003 | C | Open | Experiment · 2026-01-02; and more | |
| KC-004 | D | Contradicted → corrected | FB · 2026-12-19 | |
| KC-005 | E | Observed | Experiment · 2026-06-21 | |
";

    fn spec(milestone: &str) -> String {
        format!(
            "| FS-001 | It MUST page (KC-001, KC-002). | {milestone} | U |\n\
             | FS-002 | It MUST sort (KC-003). | M5 | U |\n"
        )
    }

    fn run(register: &str, milestone: &str, completed: &[Milestone]) -> Report {
        let register = doc("docs/research/knowledge-register.md", register);
        let (catalog, problems) = build(&[
            doc("docs/specs/007-firestore.md", &spec(milestone)),
            register.clone(),
        ]);
        assert_eq!(problems, Vec::<String>::new());
        check(&register, &catalog, completed)
    }

    fn messages(report: &Report) -> Vec<String> {
        report.problems.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn reads_statuses_dates_and_citations() {
        covers!("QA-012");
        let report = run(REGISTER, "M2", &[]);
        assert_eq!(messages(&report), Vec::<String>::new());
        let statuses: Vec<Status> = report.entries.iter().map(|entry| entry.status).collect();
        assert_eq!(
            statuses,
            [
                Status::Verified,
                Status::Inferred,
                Status::Open,
                Status::Contradicted,
                Status::Observed
            ]
        );
        let cited: Vec<&str> = report
            .cited_by("KC-002")
            .iter()
            .map(|citation| citation.requirement.as_str())
            .collect();
        assert_eq!(cited, ["FS-001"]);
        let today = Date::parse("2026-12-19").unwrap();
        let stale: Vec<&str> = report
            .entries
            .iter()
            .filter(|entry| Report::is_stale(entry, today))
            .map(|entry| entry.id.as_str())
            .collect();
        // KC-005 is exactly 181 days old; KC-002 has never been checked and is reported as
        // Inferred instead.
        assert_eq!(stale, ["KC-003", "KC-005"]);
    }

    #[test]
    fn rejects_an_unknown_status_and_malformed_rows() {
        covers!("QA-012");
        let register = format!(
            "{REGISTER}| KC-006 | F | Maybe | — | |\n| KC-007 | G | Verified | — | |\n\
             | KC-008 | H | Verified | GID · 19 Dec 2026 | |\n| KC-009 | I | Open |\n"
        );
        let report = run(&register, "M2", &[]);
        assert_eq!(
            messages(&report),
            [
                "docs/research/knowledge-register.md:8: KC-006 has status \"Maybe\"; the register \
                 defines only Verified, Observed, Inferred, Open and Contradicted",
                "docs/research/knowledge-register.md:9: KC-007 is Verified but gives no date \
                 checked after `·`",
                "docs/research/knowledge-register.md:10: KC-008: the date checked in \"GID · 19 \
                 Dec 2026\" is not a date in YYYY-MM-DD form",
                "docs/research/knowledge-register.md:11: KC-009 has 3 columns; a register row has \
                 5: ID, Fact, Status, Source · checked, Guards / notes",
            ]
        );
    }

    #[test]
    fn a_cited_entry_must_exist_and_citations_are_listed_once() {
        covers!("QA-012", "QA-010");
        let register = doc("docs/research/knowledge-register.md", REGISTER);
        let (catalog, problems) = build(&[
            doc(
                "docs/specs/007-firestore.md",
                "| FS-001 | It MUST page (KC-001, KC-003, KC-001). | M2 | U |\n\
                 | FS-002 | It MUST rely on KC-998. | M0 | U |\n\
                 | FS-003 | It MUST sort (KC-002 to KC-004). | M3 | U |\n",
            ),
            register.clone(),
        ]);
        // The catalog does not know KC-998 either; `cargo xtask specs` reports that citation.
        assert_eq!(problems, Vec::<String>::new());
        let report = check(&register, &catalog, &[]);
        assert_eq!(
            messages(&report),
            [
                "docs/specs/007-firestore.md:2: FS-002 cites KC-998, which has no entry in \
                 docs/research/knowledge-register.md (QA-010, QA-012)"
            ]
        );
        let cited = |id: &str| -> Vec<String> {
            report
                .cited_by(id)
                .iter()
                .map(|citation| citation.requirement.clone())
                .collect()
        };
        assert_eq!(cited("KC-001"), ["FS-001"]);
        assert_eq!(cited("KC-003"), ["FS-001", "FS-003"]);
        assert_eq!(cited("KC-002"), ["FS-003"]);
        assert_eq!(cited("KC-004"), ["FS-003"]);
        assert_eq!(cited("KC-005"), Vec::<String>::new());
    }

    #[test]
    fn fails_when_a_due_requirement_cites_an_unsettled_entry() {
        covers!("QA-012", "QA-037");
        assert_eq!(
            messages(&run(REGISTER, "M2", &[Milestone::Stage(0)])),
            Vec::<String>::new()
        );
        let report = run(REGISTER, "M2", &[Milestone::Stage(0), Milestone::Stage(2)]);
        assert_eq!(
            messages(&report),
            [
                "docs/research/knowledge-register.md:4: KC-002 is Inferred, but FS-001 is due in the \
              completed milestone M2 and cites it (QA-012, QA-013)"
            ]
        );
    }
}
