//! `cargo xtask specs`: the documents under `docs/` are consistent (QA-036).
//!
//! - Requirement IDs are unique, well formed and defined in the specification of their prefix.
//! - Every requirement row has a milestone, at least one valid Verify code and an RFC 2119
//!   keyword (a withdrawn requirement keeps its row without a keyword).
//! - Every cited requirement, register entry (`KC-`), decision record (`ADR-`), owner decision
//!   (`OD-`) and owner action (`OA-`) exists.
//! - The manual release checklist has an entry for every due requirement verified by manual
//!   script, and names no other requirement ([`checklist`], REL-042).
//! - Every relative link of every Markdown file in the repository, not only under `docs/`,
//!   resolves to a file, and every `#anchor` to a heading. Inline links, links with a title and
//!   reference-style links (`[text][label]` with `[label]: target`) are read; a reference whose
//!   label has no definition is an error, and so is a code fence that is never closed, which
//!   would hide the rest of the file. Links written as HTML (`<a href>`) are not checked.
//!
//! Citations are checked everywhere under `docs/`, code blocks included, because an example
//! that cites an ID should cite a real one. Definitions are read under `docs/`, outside code
//! blocks only.

use std::collections::{BTreeMap, BTreeSet};

use crate::catalog::{self, Catalog, Doc, Problem};
use crate::{checklist, markdown, repo};

/// What the check reads: every Markdown file in the repository by path, and the path of every
/// file and directory, so that links can be resolved.
pub struct Input {
    pub markdown: BTreeMap<String, String>,
    pub paths: BTreeSet<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub documents: usize,
    pub requirements: usize,
    pub other_definitions: usize,
    pub citations: usize,
    pub links: usize,
    /// Markdown files whose links were checked: every one in the repository.
    pub linked_files: usize,
    pub problems: Vec<Problem>,
}

pub const DOCS_DIR: &str = "docs/";

pub fn run() -> Result<(), String> {
    let input = repo::load_markdown()?;
    let report = check(&input);
    for problem in &report.problems {
        eprintln!("specs: {problem}");
    }
    println!(
        "specs: {} documents, {} requirements, {} other definitions, {} citations; {} links in \
         {} Markdown files (links written as HTML are not checked)",
        report.documents,
        report.requirements,
        report.other_definitions,
        report.citations,
        report.links,
        report.linked_files
    );
    if report.problems.is_empty() {
        println!("specs: passed");
        Ok(())
    } else {
        Err(format!(
            "{} problem(s) in the documents",
            report.problems.len()
        ))
    }
}

/// The documents under `docs/`, in path order.
pub fn docs(input: &Input) -> Vec<Doc> {
    input
        .markdown
        .iter()
        .filter(|(path, _)| path.starts_with(DOCS_DIR))
        .map(|(path, text)| Doc {
            path: path.clone(),
            text: text.clone(),
        })
        .collect()
}

pub fn check(input: &Input) -> Report {
    let docs = docs(input);
    let (catalog, mut problems) = Catalog::build(&docs);
    // REL-042: every due requirement verified by manual script has its entry in the checklist.
    problems.extend(checklist::check(&catalog, &docs));
    let mut report = Report {
        documents: docs.len(),
        requirements: catalog.requirements.len(),
        other_definitions: catalog.others.len(),
        ..Report::default()
    };
    for doc in &docs {
        for line in markdown::lines(&doc.text) {
            for cited in markdown::cited_ids(line.text, &|prefix| catalog.is_known_prefix(prefix)) {
                report.citations = report.citations.saturating_add(1);
                if !catalog.exists(cited.id) {
                    problems.push(Problem::new(
                        &doc.path,
                        line.number,
                        unknown_id_message(&catalog, cited.id),
                    ));
                }
            }
        }
    }
    // Links are checked in every Markdown file of the repository, the README and the
    // contribution guide included: a reader follows them from there into the documents.
    let mut anchors: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (path, text) in &input.markdown {
        report.linked_files = report.linked_files.saturating_add(1);
        if let Some(line) = markdown::unclosed_fence(text) {
            problems.push(Problem::new(
                path,
                line,
                "this code fence is never closed, so the rest of the file would be read as code \
                 and its links not checked",
            ));
        }
        let lines = markdown::lines(text);
        for (number, why) in markdown::rows_outside_a_table(&lines) {
            problems.push(Problem::new(path, number, not_a_table_message(why)));
        }
        let mut labels: BTreeSet<String> = BTreeSet::new();
        for line in lines.iter().filter(|line| !line.fenced) {
            let mut targets = markdown::link_targets(line.text);
            if let Some((label, target)) = markdown::reference_definition(line.text) {
                labels.insert(label);
                targets.push(target);
            }
            for target in targets {
                report.links = report.links.saturating_add(1);
                if let Some(message) = check_link(input, &mut anchors, path, target) {
                    problems.push(Problem::new(path, line.number, message));
                }
            }
        }
        for line in lines.iter().filter(|line| !line.fenced) {
            for label in markdown::reference_uses(line.text) {
                if !labels.contains(&label) {
                    problems.push(Problem::new(
                        path,
                        line.number,
                        format!("the reference link [{label}] has no definition in this file"),
                    ));
                }
            }
        }
    }
    problems.sort();
    problems.dedup();
    report.problems = problems;
    report
}

/// What a run of table rows that is not the table it is written as looks like on GitHub.
fn not_a_table_message(why: markdown::NotATable) -> String {
    match why {
        markdown::NotATable::NoHeader => String::from(
            "this line is written as a table row, but no table starts here: a table needs a \
             header row with a separator line under it, and ends only at a blank line or another \
             kind of block. So this row is cut off from its table and shown as text, or, if a \
             line of text stands right above it after the rows of a table, that line and this \
             row are shown as rows of that table",
        ),
        markdown::NotATable::Mismatched { header, separator } => format!(
            "this table's separator line has another number of cells ({separator}) than its \
             header row ({header}), so there is no table, and its rows are shown as text"
        ),
    }
}

fn unknown_id_message(catalog: &Catalog, id: &str) -> String {
    if catalog::is_well_formed_citation(catalog, id) {
        format!("cites {id}, which is not defined")
    } else {
        format!("cites {id}, which is not a well-formed ID")
    }
}

/// Why a link does not resolve, if it does not.
fn check_link<'a>(
    input: &'a Input,
    anchors: &mut BTreeMap<&'a str, BTreeSet<String>>,
    from: &str,
    target: &str,
) -> Option<String> {
    if is_external(target) {
        return None;
    }
    let (path_part, anchor) = match target.split_once('#') {
        Some((path, anchor)) => (path, Some(anchor)),
        None => (target, None),
    };
    let resolved = if path_part.is_empty() {
        from.to_owned()
    } else {
        let Some(decoded) = percent_decode(path_part) else {
            return Some(format!("link {target}: malformed percent-encoding"));
        };
        match resolve(from, &decoded) {
            Some(path) => path,
            None => return Some(format!("link {target} leaves the repository")),
        }
    };
    if !input.paths.contains(&resolved) {
        return Some(format!("link {target}: {resolved} does not exist"));
    }
    let anchor = anchor?;
    let (key, text) = input.markdown.get_key_value(&resolved)?;
    let known = anchors
        .entry(key.as_str())
        .or_insert_with(|| markdown::anchors(text));
    if known.contains(anchor) {
        None
    } else {
        Some(format!(
            "link {target}: no heading in {resolved} has the anchor #{anchor}"
        ))
    }
}

fn is_external(target: &str) -> bool {
    let Some((scheme, _)) = target.split_once(':') else {
        return false;
    };
    !scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The repository path a relative link from `from` names, with `.` and `..` resolved. A link
/// starting with `/` is relative to the repository root, as GitHub reads it.
pub fn resolve(from: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        let mut parts: Vec<&str> = from.split('/').collect();
        parts.pop();
        parts
    };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut iter = text.bytes();
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let high = char::from(iter.next()?).to_digit(16)?;
            let low = char::from(iter.next()?).to_digit(16)?;
            bytes.push(u8::try_from(high.checked_mul(16)?.checked_add(low)?).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::{Input, check, resolve};
    use crate::catalog::tests::README;
    use firecraft_testkit::covers;
    use std::collections::{BTreeMap, BTreeSet};

    pub fn input(files: &[(&str, &str)]) -> Input {
        let mut markdown = BTreeMap::new();
        let mut paths = BTreeSet::new();
        markdown.insert("docs/specs/README.md".to_owned(), README.to_owned());
        paths.insert("docs/specs/README.md".to_owned());
        for (path, text) in files {
            if path.ends_with(".md") {
                markdown.insert((*path).to_owned(), (*text).to_owned());
            }
            paths.insert((*path).to_owned());
            let mut parent = *path;
            while let Some((dir, _)) = parent.rsplit_once('/') {
                paths.insert(dir.to_owned());
                parent = dir;
            }
        }
        Input { markdown, paths }
    }

    fn problems(files: &[(&str, &str)]) -> Vec<String> {
        check(&input(files))
            .problems
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    const SPEC: &str = "# 007 · Cloud Firestore\n\n## 2. Browsing\n\n\
                        | ID | Requirement | Milestone | Verify |\n| --- | --- | --- | --- |\n\
                        | FS-001 | It MUST list (KC-001, ADR-0001, OD-4). | M2 | U |\n";

    #[test]
    fn a_consistent_set_passes() {
        covers!("QA-036");
        let report = check(&input(&[
            ("docs/specs/007-firestore.md", SPEC),
            (
                "docs/research/knowledge-register.md",
                "| ID | Fact | Status | Source |\n| --- | --- | --- | --- |\n\
                 | KC-001 | A fact | Verified | x |\n",
            ),
            (
                "docs/decisions/0001-egui.md",
                "# ADR-0001\n\nSee [browsing](../specs/007-firestore.md#2-browsing), \
                 [the index](../specs/README.md), [this](#adr-0001), [web](https://example.org/x) \
                 and [the source](../../src/lib.rs).\n",
            ),
            ("src/lib.rs", ""),
        ]));
        assert_eq!(report.problems, []);
        assert_eq!(report.requirements, 1);
        assert_eq!(report.links, 5);
    }

    #[test]
    fn reports_a_row_that_stands_outside_its_table() {
        covers!("QA-036");
        let found: Vec<String> = problems(&[(
            "docs/research/notes.md",
            "| A | B |\n| --- | --- |\n| 1 | 2 |\nA note between the rows.\n| 3 | 4 |\n",
        )]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("docs/research/notes.md:5: "),
            "{found:?}"
        );
        // On GitHub the note right after a row is a row itself, and so is the row after it: the
        // message says so, as well as what a row cut off by a blank line becomes.
        assert!(
            found[0].contains("that line and this row are shown as rows of that table"),
            "{found:?}"
        );
        assert!(found[0].contains("shown as text"), "{found:?}");
        // A separator with fewer cells than the header makes no table.
        let found = problems(&[("docs/research/notes.md", "| A | B |\n| --- |\n| 1 | 2 |\n")]);
        assert_eq!(
            found,
            [
                "docs/research/notes.md:1: this table's separator line has another number of cells \
                 (1) than its header row (2), so there is no table, and its rows are shown as text"
            ]
        );
    }

    #[test]
    fn reports_unknown_citations_with_their_location() {
        covers!("QA-036");
        let found = problems(&[
            ("docs/specs/007-firestore.md", SPEC),
            (
                "docs/research/notes.md",
                "Relies on KC-999 and FS-002.\n\n```text\nOD-99 ADR-12\n```\n",
            ),
        ]);
        assert_eq!(
            found,
            [
                "docs/research/notes.md:1: cites FS-002, which is not defined",
                "docs/research/notes.md:1: cites KC-999, which is not defined",
                "docs/research/notes.md:4: cites ADR-12, which is not a well-formed ID",
                "docs/research/notes.md:4: cites OD-99, which is not defined",
                "docs/specs/007-firestore.md:7: cites ADR-0001, which is not defined",
                "docs/specs/007-firestore.md:7: cites KC-001, which is not defined",
            ]
        );
    }

    #[test]
    fn reports_broken_links_and_anchors() {
        covers!("QA-036");
        let spec = SPEC.replace(" (KC-001, ADR-0001, OD-4)", "");
        let found = problems(&[
            ("docs/specs/007-firestore.md", spec.as_str()),
            (
                "docs/a.md",
                "[x](specs/missing.md) [y](specs/007-firestore.md#3-editing) [z](#nowhere)\n\
                 [up](../../outside.md) [ok](specs/007-firestore.md#2-browsing)\n",
            ),
        ]);
        assert_eq!(
            found,
            [
                "docs/a.md:1: link #nowhere: no heading in docs/a.md has the anchor #nowhere",
                "docs/a.md:1: link specs/007-firestore.md#3-editing: no heading in \
                 docs/specs/007-firestore.md has the anchor #3-editing",
                "docs/a.md:1: link specs/missing.md: docs/specs/missing.md does not exist",
                "docs/a.md:2: link ../../outside.md leaves the repository",
            ]
        );
    }

    #[test]
    fn checks_links_in_every_markdown_file_and_in_every_form() {
        covers!("QA-036");
        // The reviewer's probes: links from the root README, a reference link, a titled link,
        // and a broken link after a fence that is never closed.
        let spec = SPEC.replace(" (KC-001, ADR-0001, OD-4)", "");
        let found = problems(&[
            ("docs/specs/007-firestore.md", spec.as_str()),
            (
                "README.md",
                "[x](docs/nope.md) [y](docs/specs/README.md#no-such-anchor) \
                 [ok](docs/specs/007-firestore.md \"Firestore\")\n",
            ),
            (
                "docs/a.md",
                "[ref][r1] and [ok][] and [t](missing.md \"title\") and [u][nowhere]\n\n\
                 [r1]: ../nope-ref.md\n[OK]: specs/README.md\n[^1]: a footnote\n\n\
                 ```text\n[z](missing2.md)\n",
            ),
        ]);
        assert_eq!(
            found,
            [
                "README.md:1: link docs/nope.md: docs/nope.md does not exist",
                "README.md:1: link docs/specs/README.md#no-such-anchor: no heading in \
                 docs/specs/README.md has the anchor #no-such-anchor",
                "docs/a.md:1: link missing.md: docs/missing.md does not exist",
                "docs/a.md:1: the reference link [nowhere] has no definition in this file",
                "docs/a.md:3: link ../nope-ref.md: nope-ref.md does not exist",
                "docs/a.md:7: this code fence is never closed, so the rest of the file would be \
                 read as code and its links not checked",
            ]
        );
    }

    #[test]
    fn resolves_relative_paths() {
        covers!("QA-036");
        assert_eq!(
            resolve("docs/specs/a.md", "../research/b.md").as_deref(),
            Some("docs/research/b.md")
        );
        assert_eq!(
            resolve("docs/a.md", "./b c.md").as_deref(),
            Some("docs/b c.md")
        );
        assert_eq!(
            resolve("docs/a.md", "/SECURITY.md").as_deref(),
            Some("SECURITY.md")
        );
        assert_eq!(resolve("a.md", "../b.md"), None);
    }
}
