//! Evidence records for requirements verified by review (R) or manual script (M) (QA-038).
//!
//! A record is `docs/evidence/<requirement ID>/<YYYY-MM-DD>.md` in the form that
//! `docs/evidence/README.md` gives, read strictly so that a record cannot be ambiguous:
//!
//! ```markdown
//! # FS-042 · 2026-12-19
//!
//! - **Examined:** commit 1a2b3c4
//! - **Method:** what was done, in enough detail to repeat it
//! - **Result:** pass
//! - **By:** who carried it out
//! ```
//!
//! The heading repeats the ID and date of the path. The four fields follow it in this order,
//! each on one line and none empty; further notes may follow them. The result starts with
//! `pass`, `pass with findings` or `fail`, and may continue after a separator, such as
//! `pass with findings: #12, #13`.

use std::fmt;

use crate::catalog::Problem;
use crate::date::Date;

pub const DIR: &str = "docs/evidence/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    PassWithFindings,
    Fail,
}

impl Verdict {
    pub const fn passes(self) -> bool {
        matches!(self, Self::Pass | Self::PassWithFindings)
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Pass => "pass",
            Self::PassWithFindings => "pass with findings",
            Self::Fail => "fail",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub requirement: String,
    pub date: Date,
    pub path: String,
    pub examined: String,
    pub by: String,
    pub verdict: Verdict,
}

const FIELDS: [&str; 4] = ["Examined", "Method", "Result", "By"];

/// The requirement ID and date a path names, if it is a record's path at all. Other files in
/// `docs/evidence/`, such as its README, are not records.
pub fn record_path(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix(DIR)?;
    let (id, file) = rest.split_once('/')?;
    let date = file.strip_suffix(".md")?;
    (!file.contains('/')).then_some((id, date))
}

/// The directory's own README, the one file in it that is not a record.
pub const README: &str = "docs/evidence/README.md";

/// Problems for the files under `docs/evidence/` that are not at a record's path, such as a
/// record in a subdirectory or with another extension: they would otherwise be ignored without a
/// word, and the requirement they were meant for would look unchecked.
pub fn misplaced(paths: &[String]) -> Vec<Problem> {
    paths
        .iter()
        .filter(|path| path.starts_with(DIR) && path.as_str() != README)
        .filter(|path| record_path(path).is_none())
        .map(|path| {
            Problem::new(
                path,
                0,
                "not an evidence record: records are at docs/evidence/<ID>/<YYYY-MM-DD>.md, and \
                 nothing else belongs in docs/evidence/ besides its README (QA-038)",
            )
        })
        .collect()
}

/// Reads one record. `is_requirement` says whether an ID names a requirement.
pub fn parse(
    path: &str,
    text: &str,
    is_requirement: &dyn Fn(&str) -> bool,
) -> Result<Record, Problem> {
    let fail = |line: usize, message: String| Problem::new(path, line, message);
    let (id, date_text) = record_path(path)
        .ok_or_else(|| fail(0, String::from("not at docs/evidence/<ID>/<YYYY-MM-DD>.md")))?;
    let date = Date::parse(date_text)
        .ok_or_else(|| fail(0, format!("{date_text} is not a date in YYYY-MM-DD form")))?;
    if !is_requirement(id) {
        return Err(fail(0, format!("{id} is not a requirement")));
    }
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(index, line)| (index.saturating_add(1), line));
    let heading = format!("# {id} · {date_text}");
    match lines.next() {
        Some((_, line)) if line == heading => {}
        _ => return Err(fail(1, format!("the first line must be `{heading}`"))),
    }
    let mut values: Vec<String> = Vec::new();
    for field in FIELDS {
        let (number, line) = lines
            .by_ref()
            .find(|(_, line)| !line.trim().is_empty())
            .ok_or_else(|| fail(0, format!("the field {field} is missing")))?;
        let prefix = format!("- **{field}:** ");
        let value = line
            .strip_prefix(prefix.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                fail(
                    number,
                    format!("expected `{prefix}…` with a value; the fields are Examined, Method, Result and By, in that order"),
                )
            })?;
        values.push(value.to_owned());
        if field == "Result" && verdict(value).is_none() {
            return Err(fail(
                number,
                String::from("the result must start with `pass`, `pass with findings` or `fail`"),
            ));
        }
    }
    let [examined, _, result, by] = values.as_slice() else {
        return Err(fail(0, String::from("incomplete record")));
    };
    Ok(Record {
        requirement: id.to_owned(),
        date,
        path: path.to_owned(),
        examined: examined.clone(),
        by: by.clone(),
        verdict: verdict(result).ok_or_else(|| fail(0, String::from("no result")))?,
    })
}

fn verdict(value: &str) -> Option<Verdict> {
    let ends_word = |rest: &str| !rest.starts_with(|c: char| c.is_alphanumeric());
    if let Some(rest) = value.strip_prefix("pass with findings") {
        return ends_word(rest).then_some(Verdict::PassWithFindings);
    }
    if let Some(rest) = value.strip_prefix("pass") {
        return ends_word(rest).then_some(Verdict::Pass);
    }
    let rest = value.strip_prefix("fail")?;
    ends_word(rest).then_some(Verdict::Fail)
}

#[cfg(test)]
mod tests {
    use super::{Verdict, parse, record_path};
    use firecraft_testkit::covers;

    const GOOD: &str = "# QA-040 · 2026-12-19\n\n- **Examined:** commit 1a2b3c4\n\
                        - **Method:** read the template\n- **Result:** pass with findings: #12\n\
                        - **By:** a reviewer\n\nNotes may follow.\n";

    fn requirement(id: &str) -> bool {
        id == "QA-040"
    }

    #[test]
    fn reads_a_well_formed_record() {
        covers!("QA-038");
        let record = parse("docs/evidence/QA-040/2026-12-19.md", GOOD, &requirement).unwrap();
        assert_eq!(record.verdict, Verdict::PassWithFindings);
        assert!(record.verdict.passes());
        assert_eq!(record.examined, "commit 1a2b3c4");
        assert_eq!(record.by, "a reviewer");
        assert_eq!(record_path("docs/evidence/README.md"), None);
    }

    #[test]
    fn rejects_records_that_do_not_follow_the_form() {
        covers!("QA-038");
        let path = "docs/evidence/QA-040/2026-12-19.md";
        let cases = [
            (
                path,
                GOOD.replace("# QA-040", "# QA-041"),
                ":1: the first line must be",
            ),
            (
                path,
                GOOD.replace("pass with findings: #12", "passed"),
                ":5: the result must start",
            ),
            (
                path,
                GOOD.replace("- **By:** a reviewer\n", ""),
                ":7: expected `- **By:** …`",
            ),
            (
                path,
                GOOD.replace("commit 1a2b3c4", ""),
                ":3: expected `- **Examined:** …`",
            ),
            (
                path,
                GOOD.replace("- **Method:** read the template\n", ""),
                ":4: expected `- **Method:** …`",
            ),
            (
                "docs/evidence/QA-040/2026-02-30.md",
                GOOD.to_owned(),
                ": 2026-02-30 is not a date",
            ),
            (
                "docs/evidence/QA-999/2026-12-19.md",
                GOOD.to_owned(),
                ": QA-999 is not a requirement",
            ),
        ];
        for (path, text, expected) in cases {
            let problem = parse(path, &text, &requirement).unwrap_err().to_string();
            assert!(
                problem.contains(expected),
                "{problem:?} should contain {expected:?}"
            );
        }
        let misplaced: Vec<String> = super::misplaced(
            &[
                "docs/evidence/README.md",
                "docs/evidence/ARC-013/2026-12-19.md",
                "docs/evidence/ARC-013/old/2026-12-19.md",
                "docs/evidence/ARC-013/2026-12-19.txt",
                "docs/evidence/notes.md",
                "docs/other.md",
            ]
            .map(String::from),
        )
        .iter()
        .map(|problem| problem.path.clone())
        .collect();
        assert_eq!(
            misplaced,
            [
                "docs/evidence/ARC-013/old/2026-12-19.md",
                "docs/evidence/ARC-013/2026-12-19.txt",
                "docs/evidence/notes.md",
            ]
        );
        let fail = GOOD.replace("pass with findings: #12", "fail (see #3)");
        assert_eq!(
            parse(path, &fail, &requirement).unwrap().verdict,
            Verdict::Fail
        );
    }
}
