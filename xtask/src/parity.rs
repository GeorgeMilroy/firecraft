//! `cargo xtask parity`: the parity matrix (QA-039).
//!
//! Every row of a capability table must either cite requirements that exist or need none. A row
//! needs none when its coverage is "Not applicable" (the legend: it exists only because the tool
//! is sold or runs a vendor service), or when it cites an owner decision recorded in the
//! "Decisions taken" table of the spec README. Ranges such as `FS-200 to FS-204` cover every
//! requirement defined between the two ends; a ` to ` that does not join two IDs of one prefix
//! is an error. A withdrawn requirement delivers nothing, so a row that rests only on withdrawn
//! requirements fails. No cited requirement may be at `Later`, and a row's stage may not be
//! earlier than the latest milestone among its requirements. Every table outside "Summary" and
//! "How to read a row" is a capability table and must have exactly the capability header, so
//! that no table is skipped for a header that differs. The summary tables must match the rows.
//!
//! It reports, for each stage, how many rows there are and, when `target/trace/trace.json`
//! exists, how many are verified: a row is verified when every requirement it cites is.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::catalog::{Catalog, Doc, Milestone, Problem, SPEC_README};
use crate::{markdown, repo, trace};

pub const MATRIX: &str = "docs/research/parity-matrix.md";

const HEADER: [&str; 5] = [
    "Capability",
    "Offered by",
    "Requirement",
    "Stage",
    "Coverage",
];
const COVERAGE: [&str; 4] = ["Same", "Differently", "Decision needed", "Not applicable"];

/// The section whose table explains the columns; with "Summary", the only tables that are not
/// capability tables.
const EXPLANATORY: [&str; 1] = ["How to read a row"];

/// A capability row.
#[derive(Clone, Debug)]
pub struct Row {
    /// `None` for `—`.
    pub stage: Option<Milestone>,
    pub coverage: String,
    pub requirements: BTreeSet<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub rows: Vec<Row>,
    pub problems: Vec<Problem>,
}

/// Owner decisions recorded as taken: the `OD-` rows of the "Decisions taken" table.
pub fn decisions_taken(readme: &Doc) -> BTreeSet<String> {
    let mut taken = BTreeSet::new();
    let mut in_section = false;
    for line in markdown::lines(&readme.text) {
        if line.fenced {
            continue;
        }
        if let Some(heading) = markdown::heading(line.text) {
            in_section = heading.starts_with("Decisions taken");
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(first) = markdown::table_cells(line.text)
            .as_ref()
            .and_then(|cells| cells.first())
        {
            let id = markdown::unemphasize(first);
            if id.starts_with("OD-") {
                taken.insert(id.to_owned());
            }
        }
    }
    taken
}

/// The requirement IDs a cell cites, with ranges expanded, and the other IDs it cites.
fn cited(
    cell: &str,
    catalog: &Catalog,
    path: &str,
    line: usize,
    problems: &mut Vec<Problem>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let ids = markdown::cited_ids(cell, &|prefix| catalog.is_known_prefix(prefix));
    let mut requirements = BTreeSet::new();
    let mut others = BTreeSet::new();
    // Every ` to ` must join two IDs of one prefix; anything else, such as `FS-200 to 204`,
    // would silently cover only the first.
    for (at, _) in cell.match_indices(" to ") {
        let joins = ids.iter().any(|low| {
            low.start.saturating_add(low.id.len()) == at
                && ids.iter().any(|high| {
                    high.start == at.saturating_add(" to ".len()) && high.prefix == low.prefix
                })
        });
        if !joins {
            problems.push(Problem::new(
                path,
                line,
                format!(
                    "` to ` in {cell:?} must join two IDs of one prefix, as in `FS-200 to FS-204`"
                ),
            ));
        }
    }
    for (index, id) in ids.iter().enumerate() {
        let is_requirement = matches!(catalog.area_of(id.id), Some(crate::catalog::Area::Spec(_)));
        if !is_requirement {
            others.insert(id.id.to_owned());
            continue;
        }
        if catalog.requirements.contains_key(id.id) {
            requirements.insert(id.id.to_owned());
        } else {
            problems.push(Problem::new(
                path,
                line,
                format!("cites {}, which is not a requirement", id.id),
            ));
        }
        // `A-001 to A-009`: the text between this ID and the next is exactly " to ".
        let Some(next) = index.checked_add(1).and_then(|next| ids.get(next)) else {
            continue;
        };
        let end_of_this = id.start.saturating_add(id.id.len());
        if cell.get(end_of_this..next.start) != Some(" to ") {
            continue;
        }
        if next.prefix != id.prefix {
            // Reported above.
            continue;
        }
        let (Some(low), Some(high)) = (number(id.id), number(next.id)) else {
            continue;
        };
        if low >= high {
            problems.push(Problem::new(
                path,
                line,
                format!("range {} to {} is empty or reversed", id.id, next.id),
            ));
        }
        for candidate in catalog.requirements.keys() {
            if candidate.split('-').next() == Some(id.prefix)
                && number(candidate).is_some_and(|n| low < n && n < high)
            {
                requirements.insert(candidate.clone());
            }
        }
    }
    (requirements, others)
}

fn number(id: &str) -> Option<u32> {
    id.split_once('-')?.1.parse().ok()
}

pub fn check(matrix: &Doc, readme: &Doc, catalog: &Catalog) -> Report {
    let taken = decisions_taken(readme);
    let mut report = Report::default();
    // Whether the current table is a capability table; `None` outside a table.
    let mut table: Option<bool> = None;
    let mut summary: Vec<(usize, Vec<String>)> = Vec::new();
    let mut section = String::new();
    for line in markdown::lines(&matrix.text) {
        if line.fenced {
            continue;
        }
        if let Some(heading) = markdown::heading(line.text) {
            heading.clone_into(&mut section);
            table = None;
            continue;
        }
        let Some(cells) = markdown::table_cells(line.text) else {
            table = None;
            continue;
        };
        if section == "Summary" {
            summary.push((line.number, cells));
            continue;
        }
        if EXPLANATORY.contains(&section.as_str()) {
            continue;
        }
        // Every other table is a capability table, so a header that differs, even slightly,
        // fails rather than leaving the rows below it unchecked.
        let Some(capability) = table else {
            let is_header = cells.iter().map(String::as_str).eq(HEADER);
            if !is_header {
                report.problems.push(Problem::new(
                    &matrix.path,
                    line.number,
                    format!(
                        "the table under \"{section}\" has the header {:?}; every table outside \
                         {} has the header | {} |, so its rows are not checked",
                        cells.join(" | "),
                        EXPLANATORY
                            .iter()
                            .chain(["Summary"].iter())
                            .map(|name| format!("\"{name}\""))
                            .collect::<Vec<_>>()
                            .join(" and "),
                        HEADER.join(" | ")
                    ),
                ));
            }
            table = Some(is_header);
            continue;
        };
        if !capability || markdown::is_separator(&cells) {
            continue;
        }
        if let Some(row) = check_row(
            matrix,
            catalog,
            &taken,
            line.number,
            &cells,
            &mut report.problems,
        ) {
            report.rows.push(row);
        }
    }
    check_summary(matrix, &report.rows, &summary, &mut report.problems);
    report
}

fn check_row(
    matrix: &Doc,
    catalog: &Catalog,
    taken: &BTreeSet<String>,
    line: usize,
    cells: &[String],
    problems: &mut Vec<Problem>,
) -> Option<Row> {
    let path = matrix.path.as_str();
    let [_, _, requirement_cell, stage_cell, coverage_cell] = cells else {
        problems.push(Problem::new(
            path,
            line,
            format!("the row has {} columns; expected 5", cells.len()),
        ));
        return None;
    };
    let coverage = COVERAGE
        .into_iter()
        .find(|kind| {
            coverage_cell
                .strip_prefix(kind)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
        })
        .unwrap_or_default();
    if coverage.is_empty() {
        problems.push(Problem::new(
            path,
            line,
            format!(
                "coverage must start with Same, Differently, Decision needed or Not applicable, \
                 not {:?}",
                coverage_cell.chars().take(40).collect::<String>()
            ),
        ));
    }
    let stage = if stage_cell == "—" {
        None
    } else {
        match Milestone::parse(stage_cell) {
            Some(Milestone::Stage(stage)) => Some(Milestone::Stage(stage)),
            _ => {
                problems.push(Problem::new(
                    path,
                    line,
                    format!("stage {stage_cell:?} is not M0 to M13 or —"),
                ));
                None
            }
        }
    };
    let (cited_requirements, others) = cited(requirement_cell, catalog, path, line, problems);
    // A withdrawn requirement delivers nothing, so it cannot carry a row.
    let (withdrawn, requirements): (BTreeSet<String>, BTreeSet<String>) =
        cited_requirements.into_iter().partition(|id| {
            catalog
                .requirements
                .get(id)
                .is_some_and(|requirement| requirement.withdrawn)
        });
    let recorded_decision = others.iter().find(|id| taken.contains(*id));
    if requirements.is_empty()
        && !withdrawn.is_empty()
        && recorded_decision.is_none()
        && coverage != "Not applicable"
    {
        problems.push(Problem::new(
            path,
            line,
            format!(
                "rests only on withdrawn requirements ({}), which deliver nothing (QA-039)",
                withdrawn
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    } else if requirements.is_empty() {
        if coverage != "Not applicable" && recorded_decision.is_none() {
            problems.push(Problem::new(
                path,
                line,
                "cites no requirement; a row without one must be \"Not applicable\" or cite a \
                 decision the owner has taken",
            ));
        }
    } else {
        let later: Vec<&str> = requirements
            .iter()
            .filter(|id| {
                catalog
                    .requirements
                    .get(*id)
                    .is_some_and(|r| r.milestone == Milestone::Later)
            })
            .map(String::as_str)
            .collect();
        if !later.is_empty() {
            problems.push(Problem::new(
                path,
                line,
                format!(
                    "cites requirements still at Later: {} (QA-039)",
                    later.join(", ")
                ),
            ));
        }
        let latest = requirements
            .iter()
            .filter_map(|id| catalog.requirements.get(id))
            .map(|requirement| requirement.milestone)
            .filter(|milestone| *milestone != Milestone::Later)
            .max();
        match (stage, latest) {
            (Some(stage), Some(latest)) if stage < latest => {
                let at_latest: Vec<&str> = requirements
                    .iter()
                    .filter(|id| {
                        catalog
                            .requirements
                            .get(*id)
                            .is_some_and(|r| r.milestone == latest)
                    })
                    .map(String::as_str)
                    .collect();
                problems.push(Problem::new(
                    path,
                    line,
                    format!(
                        "stage {stage} is earlier than {latest}, when {} is due",
                        at_latest.join(", ")
                    ),
                ));
            }
            // A "Not applicable" row may cite the requirement that makes it so, such as the
            // promise of no vendor server, and is complete at no stage.
            (None, _) if stage_cell == "—" && coverage != "Not applicable" => {
                problems.push(Problem::new(
                    path,
                    line,
                    "cites requirements but gives no stage",
                ));
            }
            _ => {}
        }
    }
    Some(Row {
        stage,
        coverage: coverage.to_owned(),
        requirements,
    })
}

/// The two summary tables: rows by coverage, and rows by stage.
fn check_summary(
    matrix: &Doc,
    rows: &[Row],
    summary: &[(usize, Vec<String>)],
    problems: &mut Vec<Problem>,
) {
    let mut expected: BTreeMap<String, usize> = BTreeMap::new();
    expected.insert(String::from("Capabilities listed"), rows.len());
    for row in rows {
        for key in [
            Some(row.coverage.clone()),
            row.stage.map(|stage| stage.to_string()),
        ]
        .into_iter()
        .flatten()
        {
            let count = expected.entry(key).or_insert(0);
            *count = count.saturating_add(1);
        }
    }
    let mut listed: BTreeSet<String> = BTreeSet::new();
    for (line, cells) in summary {
        let [label, value] = cells.as_slice() else {
            continue;
        };
        let Ok(value) = value.parse::<usize>() else {
            continue;
        };
        listed.insert(label.clone());
        let actual = expected.get(label).copied().unwrap_or(0);
        if actual != value {
            problems.push(Problem::new(
                &matrix.path,
                *line,
                format!("the summary gives {value} for {label}; the rows give {actual}"),
            ));
        }
    }
    for (label, count) in &expected {
        if !listed.contains(label) {
            problems.push(Problem::new(
                &matrix.path,
                0,
                format!("the summary has no line for {label} ({count} rows)"),
            ));
        }
    }
}

/// The requirements `target/trace/trace.json` shows as verified.
pub fn verified_in_trace(json: &Value) -> Option<BTreeSet<String>> {
    let requirements = json.get("requirements")?.as_array()?;
    Some(
        requirements
            .iter()
            .filter(|requirement| {
                requirement.get("status").and_then(Value::as_str) == Some("verified")
            })
            .filter_map(|requirement| requirement.get("id")?.as_str().map(str::to_owned))
            .collect(),
    )
}

/// Rows and verified rows per stage; `None` stands for rows without a stage.
pub fn per_stage(
    rows: &[Row],
    verified: Option<&BTreeSet<String>>,
) -> BTreeMap<Option<Milestone>, (usize, usize)> {
    let mut counts: BTreeMap<Option<Milestone>, (usize, usize)> = BTreeMap::new();
    for row in rows {
        let entry = counts.entry(row.stage).or_insert((0, 0));
        entry.0 = entry.0.saturating_add(1);
        let is_verified = verified.is_some_and(|verified| {
            !row.requirements.is_empty() && row.requirements.iter().all(|id| verified.contains(id))
        });
        if is_verified {
            entry.1 = entry.1.saturating_add(1);
        }
    }
    counts
}

pub fn run() -> Result<(), String> {
    let (docs, catalog) = repo::catalog()?;
    let find = |path: &str| {
        docs.iter()
            .find(|doc| doc.path == path)
            .ok_or_else(|| format!("{path} is missing"))
    };
    let report = check(find(MATRIX)?, find(SPEC_README)?, &catalog);
    let trace_path = format!("{}/trace.json", trace::OUTPUT_DIR);
    let verified = repo::read(&trace_path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|json| verified_in_trace(&json));
    let counts = per_stage(&report.rows, verified.as_ref());
    println!("parity: {:<6} {:>5} {:>9}", "Stage", "Rows", "Verified");
    for (stage, (rows, verified_rows)) in &counts {
        let stage = stage.map_or_else(|| String::from("—"), |stage| stage.to_string());
        let verified_rows = if verified.is_some() && stage != "—" {
            verified_rows.to_string()
        } else {
            String::from("-")
        };
        println!("parity: {stage:<6} {rows:>5} {verified_rows:>9}");
    }
    let total_verified: usize = counts.values().map(|(_, verified)| *verified).sum();
    println!(
        "parity: {} rows; {}",
        report.rows.len(),
        match verified {
            Some(_) => format!("{total_verified} verified, according to {trace_path}"),
            None => format!(
                "verified rows not counted: {trace_path} does not exist yet (run `cargo xtask trace`)"
            ),
        }
    );
    repo::report("parity", &report.problems)?;
    println!("parity: passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{check, per_stage, verified_in_trace};
    use crate::catalog::Milestone;
    use crate::catalog::tests::{README, build, doc};
    use firecraft_testkit::covers;
    use serde_json::json;
    use std::collections::BTreeSet;

    const SPEC: &str = "\
| FS-001 | It MUST a. | M1 | U |
| FS-002 | It MUST b. | M2 | U |
| FS-004 | It MUST c. | M2 | U |
| FS-009 | It MUST d. | M3 | U |
| FS-010 | It MAY e. | Later | U |
";

    const HEAD: &str = "\
# Parity

## Summary

| | Rows |
| --- | --- |
| Capabilities listed | 3 |
| Same | 2 |
| Not applicable | 1 |

| Stage | Rows completed in it |
| --- | --- |
| M2 | 1 |
| M3 | 1 |

## Area

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
";

    fn problems(rows: &str) -> Vec<String> {
        let (catalog, problems) = build(&[doc("docs/specs/007-firestore.md", SPEC)]);
        assert_eq!(problems, Vec::<String>::new());
        let matrix = doc("docs/research/parity-matrix.md", &format!("{HEAD}{rows}"));
        let readme = doc("docs/specs/README.md", README);
        check(&matrix, &readme, &catalog)
            .problems
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_consistent_matrix_passes_and_ranges_expand() {
        covers!("QA-039");
        let (catalog, _) = build(&[doc("docs/specs/007-firestore.md", SPEC)]);
        let matrix = doc(
            "docs/research/parity-matrix.md",
            &format!(
                "{HEAD}| Browse | A, B | FS-001 to FS-004 | M2 | Same |\n\
                 | Sort | A | FS-009, KC-001 | M3 | Same: with a condition |\n\
                 | Buy | A | FS-001 | — | Not applicable: sold |\n"
            ),
        );
        let report = check(&matrix, &doc("docs/specs/README.md", README), &catalog);
        assert_eq!(report.problems, []);
        let browse: Vec<&str> = report.rows[0]
            .requirements
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(browse, ["FS-001", "FS-002", "FS-004"]);
    }

    #[test]
    fn reports_missing_and_late_requirements() {
        covers!("QA-039");
        let found = problems(
            "| Browse | A | FS-003, FS-009 | M2 | Same |\n\
             | Later | A | FS-010 | M3 | Same |\n\
             | Nothing | A | — | — | Differently: by hand |\n",
        );
        assert_eq!(
            found,
            [
                "docs/research/parity-matrix.md:20: cites FS-003, which is not a requirement",
                "docs/research/parity-matrix.md:20: stage M2 is earlier than M3, when FS-009 is due",
                "docs/research/parity-matrix.md:21: cites requirements still at Later: FS-010 (QA-039)",
                "docs/research/parity-matrix.md:22: cites no requirement; a row without one must be \
                 \"Not applicable\" or cite a decision the owner has taken",
                "docs/research/parity-matrix.md:9: the summary gives 1 for Not applicable; the rows \
                 give 0",
                "docs/research/parity-matrix.md: the summary has no line for Differently (1 rows)",
            ]
        );
    }

    #[test]
    fn a_recorded_owner_decision_stands_in_for_requirements() {
        covers!("QA-039");
        let found = problems(
            "| Browse | A | FS-002 | M2 | Same |\n\
             | Host | A | OD-4 | — | Same |\n\
             | Sort | A | FS-009 | M3 | Same |\n",
        );
        // Only the summary disagrees: the owner-decision row counts as Same, not Not applicable.
        assert_eq!(
            found,
            [
                "docs/research/parity-matrix.md:8: the summary gives 2 for Same; the rows give 3",
                "docs/research/parity-matrix.md:9: the summary gives 1 for Not applicable; the rows \
                 give 0",
            ]
        );
    }

    #[test]
    fn a_table_with_another_header_fails_instead_of_being_skipped() {
        covers!("QA-039");
        // The reviewer's probe: the header changed to `Requirements`, rows otherwise fine.
        let found = problems(
            "| Browse | A | FS-002 | M2 | Same |\n\
             | Sort | A | FS-009 | M3 | Same |\n\n\
             ## Other\n\n\
             | Capability | Offered by | Requirements | Stage | Coverage |\n\
             | --- | --- | --- | --- | --- |\n\
             | Hidden | A | FS-003 | M2 | Same |\n\n\
             ## How to read a row\n\n| Column | Meaning |\n| --- | --- |\n",
        );
        assert_eq!(
            found,
            [
                "docs/research/parity-matrix.md:25: the table under \"Other\" has the header \
                 \"Capability | Offered by | Requirements | Stage | Coverage\"; every table \
                 outside \"How to read a row\" and \"Summary\" has the header | Capability | \
                 Offered by | Requirement | Stage | Coverage |, so its rows are not checked",
                "docs/research/parity-matrix.md:7: the summary gives 3 for Capabilities listed; \
                 the rows give 2",
                "docs/research/parity-matrix.md:9: the summary gives 1 for Not applicable; the rows \
                 give 0",
            ]
        );
    }

    #[test]
    fn a_range_must_be_complete_and_withdrawn_requirements_deliver_nothing() {
        covers!("QA-039");
        let (catalog, problems) = build(&[doc(
            "docs/specs/007-firestore.md",
            &format!("{SPEC}| FS-011 | *Withdrawn*: merged. | M2 | U |\n"),
        )]);
        assert_eq!(problems, Vec::<String>::new());
        let matrix = doc(
            "docs/research/parity-matrix.md",
            &format!(
                "{HEAD}| Probe A | X | FS-002 to 004 | M2 | Same |\n\
                 | Probe B | X | FS-009 to QA-010 | M3 | Same |\n\
                 | Gone | X | FS-011 | M2 | Same |\n"
            ),
        );
        let found: Vec<String> = check(&matrix, &doc("docs/specs/README.md", README), &catalog)
            .problems
            .iter()
            .map(ToString::to_string)
            .filter(|problem| !problem.contains("summary"))
            .collect();
        assert_eq!(
            found,
            [
                "docs/research/parity-matrix.md:20: ` to ` in \"FS-002 to 004\" must join two IDs \
                 of one prefix, as in `FS-200 to FS-204`",
                "docs/research/parity-matrix.md:21: ` to ` in \"FS-009 to QA-010\" must join two \
                 IDs of one prefix, as in `FS-200 to FS-204`",
                "docs/research/parity-matrix.md:21: cites QA-010, which is not a requirement",
                "docs/research/parity-matrix.md:22: rests only on withdrawn requirements \
                 (FS-011), which deliver nothing (QA-039)",
            ]
        );
    }

    #[test]
    fn counts_verified_rows_per_stage_from_the_trace() {
        covers!("QA-039");
        let (catalog, _) = build(&[doc("docs/specs/007-firestore.md", SPEC)]);
        let matrix = doc(
            "docs/research/parity-matrix.md",
            &format!(
                "{HEAD}| A | A | FS-001, FS-002 | M2 | Same |\n| B | A | FS-009 | M3 | Same |\n\
                 | C | A | — | — | Not applicable |\n"
            ),
        );
        let report = check(&matrix, &doc("docs/specs/README.md", README), &catalog);
        let trace = json!({ "requirements": [
            { "id": "FS-001", "status": "verified" },
            { "id": "FS-002", "status": "partial" },
            { "id": "FS-009", "status": "verified" },
        ]});
        let verified: BTreeSet<String> = verified_in_trace(&trace).unwrap();
        let counts = per_stage(&report.rows, Some(&verified));
        assert_eq!(counts[&Some(Milestone::Stage(2))], (1, 0));
        assert_eq!(counts[&Some(Milestone::Stage(3))], (1, 1));
        assert_eq!(counts[&None], (1, 0));
    }
}
