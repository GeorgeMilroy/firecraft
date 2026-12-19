//! What the documents define: requirements, knowledge-register entries, decision records, owner
//! decisions and owner actions, read from `docs/` (spec README, "How to read a requirement").
//!
//! Every document check builds on this one reading, so that they agree on what exists.

use std::collections::BTreeMap;
use std::fmt;

use crate::markdown;

/// A document, by its path relative to the repository root with `/` separators.
#[derive(Clone, Debug)]
pub struct Doc {
    pub path: String,
    pub text: String,
}

/// A problem found in a file, reported as `path:line: message`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Problem {
    pub path: String,
    /// 0 when the problem concerns the whole file.
    pub line: usize,
    pub message: String,
}

impl Problem {
    pub fn new(path: &str, line: usize, message: impl Into<String>) -> Self {
        Self {
            path: path.to_owned(),
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "{}: {}", self.path, self.message)
        } else {
            write!(f, "{}:{}: {}", self.path, self.line, self.message)
        }
    }
}

/// When a requirement is due: a stage `M0` to `M13`, or `Later`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Milestone {
    Stage(u8),
    Later,
}

/// The last stage (spec 013).
pub const LAST_STAGE: u8 = 13;

impl Milestone {
    pub fn parse(text: &str) -> Option<Self> {
        if text == "Later" {
            return Some(Self::Later);
        }
        let number = text.strip_prefix('M')?;
        if number.is_empty()
            || !number.bytes().all(|byte| byte.is_ascii_digit())
            || (number.len() > 1 && number.starts_with('0'))
        {
            return None;
        }
        let stage: u8 = number.parse().ok()?;
        (stage <= LAST_STAGE).then_some(Self::Stage(stage))
    }
}

impl fmt::Display for Milestone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stage(stage) => write!(f, "M{stage}"),
            Self::Later => f.write_str("Later"),
        }
    }
}

/// A Verify code (spec README, "How to read a requirement").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Verify {
    U,
    P,
    C,
    Ui,
    E,
    W,
    B,
    R,
    M,
}

impl Verify {
    pub const ALL: [Self; 9] = [
        Self::U,
        Self::P,
        Self::C,
        Self::Ui,
        Self::E,
        Self::W,
        Self::B,
        Self::R,
        Self::M,
    ];

    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|verify| verify.code() == code)
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::U => "U",
            Self::P => "P",
            Self::C => "C",
            Self::Ui => "UI",
            Self::E => "E",
            Self::W => "W",
            Self::B => "B",
            Self::R => "R",
            Self::M => "M",
        }
    }

    /// Whether a test proves it, as opposed to an evidence record (QA-038).
    pub const fn is_test(self) -> bool {
        !matches!(self, Self::R | Self::M)
    }
}

impl fmt::Display for Verify {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// A row of a requirement table.
#[derive(Clone, Debug)]
pub struct Requirement {
    pub id: String,
    pub text: String,
    pub milestone: Milestone,
    pub verify: Vec<Verify>,
    pub path: String,
    pub line: usize,
    /// Marked *Withdrawn*: kept in place for its ID, no longer to be built or verified.
    pub withdrawn: bool,
}

/// What a prefix identifies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Area {
    /// Requirements, defined only in the specification with this number, such as `007`.
    Spec(String),
    /// Knowledge-register entries.
    Register,
    /// Decision records, defined by their file names.
    Decision,
    /// Owner decisions (spec README) and owner actions (spec 013).
    Owner,
}

/// Owner decisions and owner actions have no row in the prefix table of the spec README, which
/// lists the areas of requirements and research.
const OWNER_PREFIXES: [&str; 2] = ["OD", "OA"];

/// Where a non-requirement ID is defined.
#[derive(Clone, Debug)]
pub struct Defined {
    pub path: String,
    pub line: usize,
}

/// Everything the documents define.
#[derive(Debug, Default)]
pub struct Catalog {
    pub prefixes: BTreeMap<String, Area>,
    pub requirements: BTreeMap<String, Requirement>,
    /// Register entries, decision records, owner decisions and owner actions.
    pub others: BTreeMap<String, Defined>,
}

pub const SPEC_README: &str = "docs/specs/README.md";

impl Catalog {
    pub fn is_known_prefix(&self, prefix: &str) -> bool {
        self.prefixes.contains_key(prefix)
    }

    pub fn exists(&self, id: &str) -> bool {
        self.requirements.contains_key(id) || self.others.contains_key(id)
    }

    pub fn area_of(&self, id: &str) -> Option<&Area> {
        self.prefixes.get(id.split('-').next()?)
    }

    /// Reads every definition from `docs`. Problems with a definition itself (a malformed ID or
    /// row, a duplicate) are returned beside it.
    pub fn build(docs: &[Doc]) -> (Self, Vec<Problem>) {
        let mut catalog = Self::default();
        let mut problems = Vec::new();
        match docs.iter().find(|doc| doc.path == SPEC_README) {
            Some(readme) => catalog.read_prefixes(readme, &mut problems),
            None => problems.push(Problem::new(
                SPEC_README,
                0,
                "missing: the area prefixes are read from it",
            )),
        }
        for prefix in OWNER_PREFIXES {
            catalog.prefixes.insert(prefix.to_owned(), Area::Owner);
        }
        // The specifications are read first, so that when an ID is defined twice, the definition
        // reported as the first is the one in its home document, not whichever path sorts first.
        let (specifications, others): (Vec<&Doc>, Vec<&Doc>) = docs
            .iter()
            .partition(|doc| doc.path.starts_with("docs/specs/"));
        for doc in specifications.into_iter().chain(others) {
            if let Some(id) = decision_record_id(&doc.path) {
                catalog.define_other(&id, doc, 1, &mut problems);
            }
            catalog.read_definitions(doc, &mut problems);
        }
        (catalog, problems)
    }

    /// The "Area prefixes" table: `| PRD | Product | 001 |`.
    fn read_prefixes(&mut self, readme: &Doc, problems: &mut Vec<Problem>) {
        let mut in_section = false;
        for line in markdown::lines(&readme.text) {
            if line.fenced {
                continue;
            }
            if let Some(heading) = markdown::heading(line.text) {
                in_section = heading == "Area prefixes";
                continue;
            }
            if !in_section {
                continue;
            }
            let Some(cells) = markdown::table_cells(line.text) else {
                continue;
            };
            let [prefix, _, home] = cells.as_slice() else {
                continue;
            };
            if prefix == "Prefix" || markdown::is_separator(&cells) {
                continue;
            }
            let area = if home.len() == 3 && home.bytes().all(|byte| byte.is_ascii_digit()) {
                Area::Spec(home.clone())
            } else if prefix == "KC" {
                Area::Register
            } else if prefix == "ADR" {
                Area::Decision
            } else {
                problems.push(Problem::new(
                    &readme.path,
                    line.number,
                    format!("prefix {prefix}: unknown home {home:?}"),
                ));
                continue;
            };
            self.prefixes.insert(prefix.clone(), area);
        }
        if self.prefixes.is_empty() {
            problems.push(Problem::new(
                &readme.path,
                0,
                "no \"Area prefixes\" table found",
            ));
        }
    }

    fn read_definitions(&mut self, doc: &Doc, problems: &mut Vec<Problem>) {
        for line in markdown::lines(&doc.text) {
            if line.fenced {
                continue;
            }
            let Some(cells) = markdown::table_cells(line.text) else {
                continue;
            };
            let Some(first) = cells.first() else {
                continue;
            };
            let id = markdown::unemphasize(first);
            let Some(prefix) = id_prefix(id) else {
                // `| QA-010 *(dup)* | … |`: an ID with more text would be neither a definition
                // nor a citation that anything checks.
                if let Some(cited) =
                    markdown::cited_ids(id, &|prefix| self.prefixes.contains_key(prefix))
                        .first()
                        .filter(|cited| cited.start == 0)
                {
                    problems.push(Problem::new(
                        &doc.path,
                        line.number,
                        format!(
                            "the first cell starts with {} but holds more ({id:?}); a definition's \
                             first cell is the ID alone",
                            cited.id
                        ),
                    ));
                }
                continue;
            };
            let Some(area) = self.prefixes.get(prefix).cloned() else {
                continue;
            };
            if !is_well_formed(&area, id) {
                problems.push(Problem::new(
                    &doc.path,
                    line.number,
                    format!("{id} is not a well-formed ID for its prefix"),
                ));
                continue;
            }
            match area {
                Area::Spec(home) => {
                    self.define_requirement(id, &home, doc, line.number, &cells, problems);
                }
                Area::Decision => problems.push(Problem::new(
                    &doc.path,
                    line.number,
                    format!("{id}: decision records are defined by their file in docs/decisions"),
                )),
                Area::Register if doc.path != crate::kc::REGISTER => {
                    problems.push(Problem::new(
                        &doc.path,
                        line.number,
                        format!(
                            "{id}: knowledge-register entries are defined only in {}, where \
                             `cargo xtask kc` judges them",
                            crate::kc::REGISTER
                        ),
                    ));
                }
                Area::Register | Area::Owner => {
                    self.define_other(id, doc, line.number, problems);
                }
            }
        }
    }

    fn define_other(&mut self, id: &str, doc: &Doc, line: usize, problems: &mut Vec<Problem>) {
        if let Some(first) = self.others.get(id) {
            problems.push(Problem::new(
                &doc.path,
                line,
                format!(
                    "{id} is defined again; first defined at {}:{}",
                    first.path, first.line
                ),
            ));
            return;
        }
        self.others.insert(
            id.to_owned(),
            Defined {
                path: doc.path.clone(),
                line,
            },
        );
    }

    fn define_requirement(
        &mut self,
        id: &str,
        home: &str,
        doc: &Doc,
        line: usize,
        cells: &[String],
        problems: &mut Vec<Problem>,
    ) {
        let mut report = |message: String| problems.push(Problem::new(&doc.path, line, message));
        if let Some(first) = self.requirements.get(id) {
            report(format!(
                "{id} is defined again; first defined at {}:{}",
                first.path, first.line
            ));
            return;
        }
        let expected_home = format!("docs/specs/{home}-");
        if !doc.path.starts_with(&expected_home) {
            report(format!(
                "{id} belongs in specification {home}, not in this document"
            ));
        }
        let [_, text, milestone, verify] = cells else {
            report(format!(
                "{id} has {} columns; a requirement row has 4: ID, Requirement, Milestone, Verify",
                cells.len()
            ));
            return;
        };
        let withdrawn = is_withdrawn(text);
        if !withdrawn && !has_rfc2119_keyword(text) {
            report(format!(
                "{id} has no RFC 2119 keyword (MUST, MUST NOT, SHOULD, SHOULD NOT or MAY)"
            ));
        }
        let Some(milestone) = Milestone::parse(milestone) else {
            report(format!(
                "{id} has milestone {milestone:?}; expected M0 to M{LAST_STAGE} or Later"
            ));
            return;
        };
        let mut codes = Vec::new();
        for code in verify.split(',').map(str::trim) {
            match Verify::parse(code) {
                Some(code) if codes.contains(&code) => {
                    report(format!("{id} names Verify code {code} twice"));
                }
                Some(code) => codes.push(code),
                None => report(format!(
                    "{id} has Verify code {code:?}; expected U, P, C, UI, E, W, B, R or M"
                )),
            }
        }
        if codes.is_empty() {
            return;
        }
        self.requirements.insert(
            id.to_owned(),
            Requirement {
                id: id.to_owned(),
                text: text.clone(),
                milestone,
                verify: codes,
                path: doc.path.clone(),
                line,
                withdrawn,
            },
        );
    }
}

/// `ADR-0007` for `docs/decisions/0007-connection-methods.md`.
fn decision_record_id(path: &str) -> Option<String> {
    let name = path.strip_prefix("docs/decisions/")?;
    let number = name.get(..4)?;
    (number.bytes().all(|byte| byte.is_ascii_digit())
        && name.get(4..5) == Some("-")
        && name.ends_with(".md")
        && !name.contains('/'))
    .then(|| format!("ADR-{number}"))
}

/// The prefix of a cell that consists of an ID-shaped word and nothing else.
fn id_prefix(cell: &str) -> Option<&str> {
    let cited = markdown::cited_ids(cell, &|_| true);
    match cited.as_slice() {
        [only] if only.id == cell => Some(only.prefix),
        _ => None,
    }
}

/// The digits after the hyphen each kind of ID has (spec README; ADR files are numbered with
/// four digits; register entries may carry a letter for an entry split from another).
fn is_well_formed(area: &Area, id: &str) -> bool {
    let Some((_, rest)) = id.split_once('-') else {
        return false;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let suffix = rest.get(digits..).unwrap_or_default();
    match area {
        Area::Spec(_) => digits == 3 && suffix.is_empty(),
        Area::Register => {
            digits == 3
                && (suffix.is_empty()
                    || (suffix.len() == 1 && suffix.bytes().all(|b| b.is_ascii_lowercase())))
        }
        Area::Decision => digits == 4 && suffix.is_empty(),
        Area::Owner => (1..=3).contains(&digits) && !rest.starts_with('0') && suffix.is_empty(),
    }
}

/// Whether a well-formed ID of this kind could exist, for citations of unknown IDs.
pub fn is_well_formed_citation(catalog: &Catalog, id: &str) -> bool {
    catalog
        .area_of(id)
        .is_some_and(|area| is_well_formed(area, id))
}

fn is_withdrawn(text: &str) -> bool {
    let text = text.trim_start_matches(['*', '_']);
    text.starts_with("Withdrawn")
}

/// MUST, SHOULD or MAY as a word of its own, outside code spans (where it is a quotation, not
/// the requirement's own word); MUST NOT and SHOULD NOT contain the first two.
fn has_rfc2119_keyword(text: &str) -> bool {
    text.split('`')
        .step_by(2)
        .flat_map(|prose| prose.split(|c: char| !c.is_ascii_alphanumeric()))
        .any(|word| matches!(word, "MUST" | "SHOULD" | "MAY"))
}

/// Reads `docs/specs/milestones.toml`: one key, `completed`, holding an array of stage names
/// (QA-037). Only this shape is accepted, so that no other form can hide a completed stage.
pub fn parse_completed(text: &str) -> Result<Vec<Milestone>, String> {
    let mut content = String::new();
    for line in text.lines() {
        // Stage names contain no `#`, so a `#` always starts a comment.
        let code = line.split('#').next().unwrap_or_default();
        content.push_str(code);
        content.push('\n');
    }
    let content = content.trim();
    let Some(rest) = content.strip_prefix("completed") else {
        return Err(String::from(
            "expected `completed = [...]` and nothing else besides comments",
        ));
    };
    let Some(rest) = rest.trim_start().strip_prefix('=') else {
        return Err(String::from("expected `=` after `completed`"));
    };
    let Some(inner) = rest
        .trim()
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return Err(String::from(
            "`completed` must be an array and the only key in the file",
        ));
    };
    let mut completed = Vec::new();
    for item in inner.split(',').map(str::trim) {
        if item.is_empty() {
            continue;
        }
        // A basic string ("M0") or a literal string ('M0'), the two one-line forms of TOML.
        let name = ['"', '\'']
            .into_iter()
            .find_map(|quote| item.strip_prefix(quote)?.strip_suffix(quote))
            .ok_or_else(|| format!("{item}: each entry is a quoted stage name such as \"M0\""))?;
        match Milestone::parse(name) {
            Some(Milestone::Stage(stage)) if !completed.contains(&Milestone::Stage(stage)) => {
                completed.push(Milestone::Stage(stage));
            }
            Some(Milestone::Stage(_)) => return Err(format!("{name} is listed twice")),
            _ => {
                return Err(format!(
                    "{name:?} is not a stage; expected M0 to M{LAST_STAGE}"
                ));
            }
        }
    }
    // Stages are delivered in order (spec 013), so the completed ones are M0, M1, … with no gap,
    // listed in that order.
    for (expected, found) in (0_u8..).zip(&completed) {
        if *found != Milestone::Stage(expected) {
            return Err(format!(
                "`completed` lists {found} where M{expected} belongs: stages are completed in \
                 order, so the list is M0, M1, … with none missing"
            ));
        }
    }
    if inner
        .split(',')
        .rev()
        .skip(1)
        .any(|item| item.trim().is_empty())
    {
        return Err(String::from("empty entry in `completed`"));
    }
    Ok(completed)
}

#[cfg(test)]
pub mod tests {
    use super::{Catalog, Doc, Milestone, Verify, parse_completed};
    use firecraft_testkit::covers;

    pub const README: &str = "\
# Specs

### Area prefixes

| Prefix | Area | Spec |
| --- | --- | --- |
| ARC | Architecture | 002 |
| FS | Cloud Firestore | 007 |
| QA | Quality | 012 |
| KC | Knowledge-register entry | research |
| ADR | Decision record | decisions |

## Decisions taken by the project owner

| # | Decision |
| --- | --- |
| OD-4 | Hosting |
";

    pub fn doc(path: &str, text: &str) -> Doc {
        Doc {
            path: path.to_owned(),
            text: text.to_owned(),
        }
    }

    pub fn build(docs: &[Doc]) -> (Catalog, Vec<String>) {
        let mut all = vec![doc("docs/specs/README.md", README)];
        all.extend_from_slice(docs);
        let (catalog, problems) = Catalog::build(&all);
        (catalog, problems.iter().map(ToString::to_string).collect())
    }

    #[test]
    fn reads_requirements_and_other_definitions() {
        covers!("QA-036");
        let (catalog, problems) = build(&[
            doc(
                "docs/specs/007-firestore.md",
                "| ID | Requirement | Milestone | Verify |\n| --- | --- | --- | --- |\n\
                 | FS-001 | It MUST list. | M2 | U, UI |\n\
                 | **FS-002** | *Withdrawn*: merged into FS-001. | M2 | U |\n",
            ),
            doc("docs/decisions/0007-connections.md", "# ADR"),
            doc(
                "docs/research/knowledge-register.md",
                "| KC-006a | Fact | Inferred | — | |\n",
            ),
        ]);
        assert_eq!(problems, Vec::<String>::new());
        let requirement = &catalog.requirements["FS-001"];
        assert_eq!(requirement.milestone, Milestone::Stage(2));
        assert_eq!(requirement.verify, [Verify::U, Verify::Ui]);
        assert_eq!(requirement.line, 3);
        assert!(catalog.requirements["FS-002"].withdrawn);
        for id in ["ADR-0007", "KC-006a", "OD-4"] {
            assert!(catalog.exists(id), "{id}");
        }
    }

    #[test]
    fn rejects_malformed_and_duplicate_requirements() {
        covers!("QA-036");
        let (_, problems) = build(&[doc(
            "docs/specs/007-firestore.md",
            "| FS-001 | It MUST list. | M2 | U |\n\
             | FS-001 | It MUST list again. | M2 | U |\n\
             | FS-002 | It lists. | M2 | U |\n\
             | FS-003 | It MAY list. | M14 | U |\n\
             | FS-004 | It MAY list. | Later | U, X, U |\n\
             | FS-0055 | It MAY list. | M1 | U |\n\
             | FS-006 | It MAY list. | M1 |\n\
             | ARC-001 | It MUST be layered. | M0 | U |\n\
             | OD-04 | A decision |\n\
             ```\n| FS-001 | Example MUST. | M2 | U |\n```\n",
        )]);
        assert_eq!(
            problems,
            [
                "docs/specs/007-firestore.md:2: FS-001 is defined again; first defined at \
                 docs/specs/007-firestore.md:1",
                "docs/specs/007-firestore.md:3: FS-002 has no RFC 2119 keyword (MUST, MUST NOT, \
                 SHOULD, SHOULD NOT or MAY)",
                "docs/specs/007-firestore.md:4: FS-003 has milestone \"M14\"; expected M0 to M13 \
                 or Later",
                "docs/specs/007-firestore.md:5: FS-004 has Verify code \"X\"; expected U, P, C, \
                 UI, E, W, B, R or M",
                "docs/specs/007-firestore.md:5: FS-004 names Verify code U twice",
                "docs/specs/007-firestore.md:6: FS-0055 is not a well-formed ID for its prefix",
                "docs/specs/007-firestore.md:7: FS-006 has 3 columns; a requirement row has 4: \
                 ID, Requirement, Milestone, Verify",
                "docs/specs/007-firestore.md:8: ARC-001 belongs in specification 002, not in this \
                 document",
                "docs/specs/007-firestore.md:9: OD-04 is not a well-formed ID for its prefix",
            ]
        );
    }

    #[test]
    fn reads_the_completed_milestones() {
        covers!("QA-037");
        assert_eq!(parse_completed("# none yet\ncompleted = []\n"), Ok(vec![]));
        assert_eq!(
            parse_completed("completed = [\n  \"M0\", # first\n  \"M1\",\n]\n"),
            Ok(vec![Milestone::Stage(0), Milestone::Stage(1)])
        );
        for bad in [
            "",
            "completed = [\"M0\"]\nother = 1",
            "completed = [M0]",
            "completed = [\"M0\", \"M0\"]",
            "completed = [\"Later\"]",
            "completed = [\"M14\"]",
            "completed = [\"M0\",,\"M1\"]",
            "completed = \"M0\"",
            "completed = [\"M2\", \"M0\"]",
            "completed = [\"M1\"]",
            "completed = [\"M0\", \"M2\"]",
            "completed = [\"M1\", \"M0\"]",
        ] {
            assert!(parse_completed(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            parse_completed("completed = ['M0', \"M1\"]"),
            Ok(vec![Milestone::Stage(0), Milestone::Stage(1)])
        );
    }

    #[test]
    fn register_entries_are_defined_only_in_the_register() {
        covers!("QA-012", "QA-036");
        // The reviewer's probe: a KC row in another document was accepted and never judged.
        let (catalog, problems) = build(&[
            doc(
                "docs/research/README.md",
                "| KC-998 | A fact | Open | — | |\n",
            ),
            doc(
                "docs/research/knowledge-register.md",
                "| KC-001 | A fact | Verified | x · 2026-12-19 | |\n",
            ),
        ]);
        assert_eq!(
            problems,
            [
                "docs/research/README.md:1: KC-998: knowledge-register entries are defined only in \
                 docs/research/knowledge-register.md, where `cargo xtask kc` judges them"
            ]
        );
        assert!(catalog.exists("KC-001"));
        assert!(!catalog.exists("KC-998"));
    }

    #[test]
    fn a_decorated_definition_and_a_quoted_keyword_are_errors() {
        covers!("QA-036");
        let (_, problems) = build(&[
            doc(
                "docs/research/a.md",
                "| QA-010 | It MUST be here. | M0 | U |\n",
            ),
            doc(
                "docs/specs/012-quality.md",
                "| QA-010 | It MUST hold. | M0 | U |\n\
                 | QA-010 *(dup)* | It MUST dup. | M0 | U |\n\
                 | QA-011 | It `MUST` hold. | M0 | U |\n",
            ),
        ]);
        assert_eq!(
            problems,
            [
                "docs/specs/012-quality.md:2: the first cell starts with QA-010 but holds more \
                 (\"QA-010 *(dup)*\"); a definition's first cell is the ID alone",
                "docs/specs/012-quality.md:3: QA-011 has no RFC 2119 keyword (MUST, MUST NOT, \
                 SHOULD, SHOULD NOT or MAY)",
                "docs/research/a.md:1: QA-010 is defined again; first defined at \
                 docs/specs/012-quality.md:1",
            ]
        );
    }
}
