//! The manual release checklist (REL-042, QA-038), checked as part of `cargo xtask specs`.
//!
//! `docs/release-checklist.md` names the last milestone it covers on a line that begins with
//! `**Milestone:**`, and holds one entry for each requirement due by then whose Verify cell names
//! `M` (a manual check from a written script). An entry is a level-three heading that begins
//! with the requirement's ID, or several IDs separated by `, `, followed by ` · ` and a title:
//!
//! ```text
//! ### REL-012 · An update keeps the store and the keychain item
//!
//! **Systems:** Windows and macOS.
//! …steps…
//! **Record:** …
//! ```
//!
//! The check fails when a due `M` requirement has no entry, when an entry names an ID that is not
//! a requirement, is withdrawn or whose Verify cell does not name `M`, when two entries name the
//! same requirement, and when an entry says nowhere on which systems it is done or what to
//! record. Other headings (checks that are not a requirement's, such as an owner action) are left
//! alone. The checklist is required wherever the specifications define REL-042.
//!
//! It lives in `specs` because that check already reads every requirement with its milestone and
//! Verify cell, and runs wherever the documents are checked; a command of its own would read the
//! same catalog again and need a place of its own in every workflow.

use std::collections::BTreeMap;

use crate::catalog::{self, Catalog, Doc, Milestone, Problem, Verify};
use crate::markdown;

/// The checklist's path.
pub const PATH: &str = "docs/release-checklist.md";

/// The requirement that asks for the checklist.
const REQUIRED_BY: &str = "REL-042";

/// What begins the line that names the last milestone covered.
const MILESTONE: &str = "**Milestone:**";

/// What begins the lines every entry must hold.
const SYSTEMS: &str = "**Systems:**";
const RECORD: &str = "**Record:**";

/// Between the IDs of an entry and its title.
const TITLE_SEPARATOR: &str = " · ";

/// One entry: the line of its heading, the IDs it names, and whether its section says on which
/// systems it is done and what to record.
struct Entry {
    line: usize,
    ids: Vec<String>,
    systems: bool,
    record: bool,
}

/// The IDs a heading names, when it is an entry's: the words before ` · `, separated by `, `, of
/// which the first is a well-formed ID.
fn heading_ids(catalog: &Catalog, heading: &str) -> Option<Vec<String>> {
    let head = heading
        .split_once(TITLE_SEPARATOR)
        .map_or(heading, |(head, _)| head)
        .trim();
    let ids: Vec<String> = head.split(", ").map(str::to_owned).collect();
    let first = ids.first()?;
    catalog::is_well_formed_citation(catalog, first).then_some(ids)
}

/// The problems of the checklist, given every document under `docs/`.
pub fn check(catalog: &Catalog, docs: &[Doc]) -> Vec<Problem> {
    let required = catalog
        .requirements
        .get(REQUIRED_BY)
        .is_some_and(|requirement| !requirement.withdrawn);
    let Some(doc) = docs.iter().find(|doc| doc.path == PATH) else {
        return if required {
            vec![Problem::new(
                PATH,
                1,
                format!(
                    "the manual release checklist is missing; {REQUIRED_BY} requires it, with an \
                     entry for every due requirement verified by manual script (M)"
                ),
            )]
        } else {
            Vec::new()
        };
    };
    let mut problems = Vec::new();
    let lines = markdown::lines(&doc.text);
    let mut covered: Option<(usize, Milestone)> = None;
    let mut entries: Vec<Entry> = Vec::new();
    // The entry whose section the next lines belong to, if any.
    let mut open: Option<Entry> = None;
    for line in lines.iter().filter(|line| !line.fenced) {
        let text = line.text.trim_end();
        if let Some(rest) = text.strip_prefix(MILESTONE) {
            let word = rest.split_whitespace().next().unwrap_or_default();
            match Milestone::parse(word.trim_end_matches(['.', ','])) {
                Some(milestone) if covered.is_none() => covered = Some((line.number, milestone)),
                Some(_) => problems.push(Problem::new(
                    PATH,
                    line.number,
                    format!("a second `{MILESTONE}` line; the checklist names one milestone"),
                )),
                None => problems.push(Problem::new(
                    PATH,
                    line.number,
                    format!("`{MILESTONE}` must be followed by a milestone such as M1"),
                )),
            }
        }
        if text.starts_with('#') {
            let level = text.chars().take_while(|c| *c == '#').count();
            if level <= 3 {
                entries.extend(open.take());
            }
            if level == 3
                && let Some(ids) = heading_ids(catalog, text.trim_start_matches('#').trim())
            {
                open = Some(Entry {
                    line: line.number,
                    ids,
                    systems: false,
                    record: false,
                });
            }
            continue;
        }
        if let Some(entry) = open.as_mut() {
            let start = text.trim_start();
            entry.systems |= start.starts_with(SYSTEMS);
            entry.record |= start.starts_with(RECORD);
        }
    }
    entries.extend(open.take());

    let Some((milestone_line, milestone)) = covered else {
        problems.push(Problem::new(
            PATH,
            1,
            format!("no `{MILESTONE}` line names the last milestone the checklist covers"),
        ));
        return problems;
    };
    let mut named: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &entries {
        if !entry.systems || !entry.record {
            problems.push(Problem::new(
                PATH,
                entry.line,
                format!(
                    "this entry must say on which systems it is done (a line beginning \
                     `{SYSTEMS}`) and what to record (a line beginning `{RECORD}`)"
                ),
            ));
        }
        for id in &entry.ids {
            let Some(requirement) = catalog.requirements.get(id) else {
                problems.push(Problem::new(
                    PATH,
                    entry.line,
                    format!(
                        "the entry names {id}, which is not a requirement of the specifications; \
                         a check that is not a requirement's goes under a heading that does not \
                         begin with an ID"
                    ),
                ));
                continue;
            };
            if requirement.withdrawn {
                problems.push(Problem::new(
                    PATH,
                    entry.line,
                    format!("the entry names {id}, which is withdrawn"),
                ));
            } else if !requirement.verify.contains(&Verify::M) {
                problems.push(Problem::new(
                    PATH,
                    entry.line,
                    format!(
                        "the entry names {id}, whose Verify cell ({}:{}) does not name M",
                        requirement.path, requirement.line
                    ),
                ));
            }
            if let Some(first) = named.insert(id.as_str(), entry.line) {
                problems.push(Problem::new(
                    PATH,
                    entry.line,
                    format!("{id} has an entry already, at line {first}"),
                ));
            }
        }
    }
    for requirement in catalog.requirements.values() {
        let due = !requirement.withdrawn
            && requirement.verify.contains(&Verify::M)
            && requirement.milestone <= milestone;
        if due && !named.contains_key(requirement.id.as_str()) {
            problems.push(Problem::new(
                PATH,
                milestone_line,
                format!(
                    "{} ({}:{}) is due by {} and verified by manual script (M), but has no \
                     entry here",
                    requirement.id, requirement.path, requirement.line, requirement.milestone
                ),
            ));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::check;
    use crate::catalog::tests::doc;
    use crate::catalog::{Catalog, Doc};
    use firecraft_testkit::covers;

    const README: &str = "# Specs\n\n### Area prefixes\n\n\
        | Prefix | Area | Spec |\n| --- | --- | --- |\n\
        | REL | Delivery | 013 |\n\
        | KC | Knowledge-register entry | research |\n";

    const SPEC: &str = "# 013 · Delivery\n\n\
        | ID | Requirement | Milestone | Verify |\n| --- | --- | --- | --- |\n\
        | REL-011 | It MUST run from the archive. | M1 | U, M |\n\
        | REL-012 | It MUST keep the store. | M1 | M |\n\
        | REL-042 | The checklist MUST exist. | M1 | R |\n\
        | REL-054 | It MUST be an MSI. | M13 | M |\n\
        | REL-013 | Withdrawn: no longer needed. | M1 | M |\n";

    const ENTRY: &str = "**Systems:** Windows.\n\n1. Do it.\n\n**Record:** what happened.\n";

    fn checklist(body: &str) -> Doc {
        doc(
            "docs/release-checklist.md",
            &format!("# Release checklist\n\n**Milestone:** M1.\n\n{body}"),
        )
    }

    fn problems(checklist: Option<Doc>) -> Vec<String> {
        let mut docs = vec![
            doc("docs/specs/README.md", README),
            doc("docs/specs/013-delivery.md", SPEC),
        ];
        docs.extend(checklist);
        let (catalog, built) = Catalog::build(&docs);
        assert_eq!(built, Vec::new(), "the fixture's specifications are sound");
        check(&catalog, &docs)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn every_due_manual_requirement_has_an_entry_and_every_entry_names_one() {
        covers!("QA-036", "REL-042");
        // Both due M rows, each in an entry; a check that is not a requirement's, under a
        // heading without an ID; the M13 row is not due yet and may be left out.
        let complete = checklist(&format!(
            "## Entries\n\n### REL-011 · Portable\n\n{ENTRY}\n### REL-012 · Update\n\n{ENTRY}\n\
             ## Other checks\n\n### A real sign-in (OA-16)\n\nNo systems line needed.\n"
        ));
        assert_eq!(problems(Some(complete)), Vec::<String>::new());
        // Two IDs in one entry are as good as two entries.
        let joined = checklist(&format!("### REL-011, REL-012 · Both\n\n{ENTRY}"));
        assert_eq!(problems(Some(joined)), Vec::<String>::new());
    }

    #[test]
    fn a_missing_entry_an_entry_for_another_row_or_a_bare_entry_fails() {
        covers!("QA-036", "REL-042");
        // A due M row without an entry.
        let found = problems(Some(checklist(&format!(
            "### REL-011 · Portable\n\n{ENTRY}"
        ))));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0]
                .starts_with("docs/release-checklist.md:3: REL-012 (docs/specs/013-delivery.md:")
                && found[0].ends_with(
                    "is due by M1 and verified by manual script (M), but has no entry here"
                ),
            "{found:?}"
        );
        let both = format!("### REL-011 · Portable\n\n{ENTRY}\n### REL-012 · Update\n\n{ENTRY}\n");
        // An entry for a row without M, a withdrawn row, a row that does not exist, a register
        // entry, and a row named twice.
        for (extra, expected) in [
            (
                "### REL-042 · The checklist",
                "names REL-042, whose Verify cell",
            ),
            ("### REL-013 · Old", "names REL-013, which is withdrawn"),
            (
                "### REL-099 · Nothing",
                "names REL-099, which is not a requirement",
            ),
            (
                "### KC-184 · A console link",
                "names KC-184, which is not a requirement",
            ),
            (
                "### REL-012 · Again",
                "REL-012 has an entry already, at line",
            ),
        ] {
            let found = problems(Some(checklist(&format!("{both}\n{extra}\n\n{ENTRY}"))));
            assert!(
                found.iter().any(|problem| problem.contains(expected)),
                "{extra}: {found:?}"
            );
        }
        // An entry that says neither the systems nor what to record.
        let bare = checklist(
            "### REL-011 · Portable\n\n1. Do it.\n\n### REL-012 · Update\n\n**Systems:** macOS.\n",
        );
        let found = problems(Some(bare));
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found
                .iter()
                .all(|problem| problem.contains("must say on which systems"))
        );
        // A `**Systems:**` line inside a code block does not count.
        let fenced = checklist(&format!(
            "### REL-011 · Portable\n\n```text\n**Systems:** x\n**Record:** y\n```\n\n\
             ### REL-012 · Update\n\n{ENTRY}"
        ));
        assert_eq!(problems(Some(fenced)).len(), 1);
    }

    #[test]
    fn the_checklist_names_its_milestone_and_exists_where_rel_042_does() {
        covers!("QA-036", "REL-042");
        let found = problems(None);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("the manual release checklist is missing"));
        let unnamed = doc(
            "docs/release-checklist.md",
            &format!("# Release checklist\n\n### REL-011 · Portable\n\n{ENTRY}"),
        );
        let found = problems(Some(unnamed));
        assert!(
            found.iter().any(|p| p.contains("no `**Milestone:**` line")),
            "{found:?}"
        );
        let wrong = doc(
            "docs/release-checklist.md",
            "# Release checklist\n\n**Milestone:** soon\n",
        );
        let found = problems(Some(wrong));
        assert!(
            found.iter().any(|p| p.contains("followed by a milestone")),
            "{found:?}"
        );
        // Covering M0 only, the M1 rows are not due.
        let early = doc(
            "docs/release-checklist.md",
            "# Release checklist\n\n**Milestone:** M0.\n",
        );
        assert_eq!(problems(Some(early)), Vec::<String>::new());
    }
}
