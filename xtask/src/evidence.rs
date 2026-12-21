//! Evidence records for requirements verified by review (R) or manual script (M) (QA-038).
//!
//! A record is `docs/evidence/<requirement ID>/<YYYY-MM-DD>.md`, or for a further check of the
//! same day `docs/evidence/<requirement ID>/<YYYY-MM-DD>-<n>.md` with `n` from 2, in the form
//! that `docs/evidence/README.md` gives, read strictly so that a record cannot be ambiguous:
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
//! The heading repeats the ID and date of the path, and the number of a further record of the
//! day (`# FS-042 · 2026-12-19 · 2`). The four fields follow it in this order, each starting at
//! the start of a line with its label and none empty, with nothing between them but blank lines
//! and indented lines that continue the field before (a list inside the list item, such as the
//! steps of a method). Further notes may follow them. A `|` in a field stands inside a code span.
//! The result is judged from the first line of its field: it starts with `pass`,
//! `pass with findings` or `fail`, and may continue after a separator, such as
//! `pass with findings: #12, #13`.
//!
//! A record is never changed once committed (QA-038): [`check_history`] compares each record
//! with the content the commit that added its path gave it, through git.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use crate::catalog::Problem;
use crate::date::Date;
use crate::process;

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
    /// 1 for the first record of its day, `n` for the one at `<date>-<n>.md`.
    pub number: u32,
    pub path: String,
    pub examined: String,
    /// The method, with the lines that continue it joined by line ends.
    pub method: String,
    pub by: String,
    pub verdict: Verdict,
}

impl Record {
    /// Where the record stands among those of its requirement: the later date, and within a
    /// day the higher number, is the newer record.
    pub const fn order(&self) -> (Date, u32) {
        (self.date, self.number)
    }
}

const FIELDS: [&str; 4] = ["Examined", "Method", "Result", "By"];

/// The requirement ID and the file's name without `.md` (the date, and `-<n>` for a further
/// record of the day) a path names, if it is a record's path at all. Other files in
/// `docs/evidence/`, such as its README, are not records.
pub fn record_path(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix(DIR)?;
    let (id, file) = rest.split_once('/')?;
    let date = file.strip_suffix(".md")?;
    (!file.contains('/')).then_some((id, date))
}

/// The date and the number within the day that a record's file name (without `.md`) gives:
/// `2026-12-21` is the first record of the day, `2026-12-21-2` the second. The number starts at 2
/// and has no leading zero, so that each record has exactly one name. Whether the date is a real
/// one is for [`Date::parse`].
pub fn day_and_number(name: &str) -> Option<(&str, u32)> {
    let date = name.get(..10)?;
    let rest = name.get(10..)?;
    if rest.is_empty() {
        return Some((date, 1));
    }
    let digits = rest.strip_prefix('-')?;
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: u32 = digits.parse().ok()?;
    (number >= 2).then_some((date, number))
}

/// The path of the record `number` of `date` for `id`.
pub fn path_of(id: &str, date: &str, number: u32) -> String {
    if number <= 1 {
        format!("{DIR}{id}/{date}.md")
    } else {
        format!("{DIR}{id}/{date}-{number}.md")
    }
}

/// The first line a record at that place must have.
pub fn heading(id: &str, date: &str, number: u32) -> String {
    if number <= 1 {
        format!("# {id} · {date}")
    } else {
        format!("# {id} · {date} · {number}")
    }
}

/// Whether a path has a record's form: under an ID, named by a date with an optional number.
fn has_record_form(path: &str) -> bool {
    record_path(path).is_some_and(|(_, name)| day_and_number(name).is_some())
}

/// Problems for the further records of a day whose record before it is not there (`-2` without
/// the plain file, `-3` without `-2`): the numbers count the checks of the day, so a gap means a
/// record is missing or was misnamed.
pub fn missing_earlier(paths: &[String]) -> Vec<Problem> {
    let present: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    for path in paths {
        let Some((id, name)) = record_path(path) else {
            continue;
        };
        let Some((date, number)) = day_and_number(name) else {
            continue;
        };
        if number < 2 {
            continue;
        }
        let earlier = path_of(id, date, number.saturating_sub(1));
        if !present.contains(earlier.as_str()) {
            problems.push(Problem::new(
                path,
                0,
                format!(
                    "record {number} of {date} for {id} needs the one before it, {earlier}, \
                     which is not there; the records of a day are numbered from the plain \
                     <date>.md without a gap (QA-038)"
                ),
            ));
        }
    }
    problems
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
                "not an evidence record: records are at docs/evidence/<ID>/<YYYY-MM-DD>.md, or \
                 <YYYY-MM-DD>-<n>.md for a further record of the day, and nothing else belongs \
                 in docs/evidence/ besides its README (QA-038)",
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
    let (id, name) = record_path(path)
        .ok_or_else(|| fail(0, String::from("not at docs/evidence/<ID>/<YYYY-MM-DD>.md")))?;
    let (date_text, number) = day_and_number(name).ok_or_else(|| {
        fail(
            0,
            format!(
                "{name} is neither a date in YYYY-MM-DD form nor YYYY-MM-DD-<n> with n from 2 \
                 and no leading zero"
            ),
        )
    })?;
    let date = Date::parse(date_text)
        .ok_or_else(|| fail(0, format!("{date_text} is not a date in YYYY-MM-DD form")))?;
    if !is_requirement(id) {
        return Err(fail(0, format!("{id} is not a requirement")));
    }
    let lines: Vec<(usize, &str)> = text
        .lines()
        .enumerate()
        .map(|(index, line)| (index.saturating_add(1), line))
        .collect();
    let heading = heading(id, date_text, number);
    match lines.first() {
        Some((_, line)) if *line == heading => {}
        _ => return Err(fail(1, format!("the first line must be `{heading}`"))),
    }
    let mut rest = lines.get(1..).unwrap_or_default().iter().peekable();
    let mut values: Vec<String> = Vec::new();
    for field in FIELDS {
        // Blank lines, and the indented lines that continue the field before, come first.
        let (number, line) = loop {
            let &(number, line) = rest
                .next()
                .ok_or_else(|| fail(0, format!("the field {field} is missing")))?;
            if line.trim().is_empty() {
                continue;
            }
            if !is_continuation(line) {
                break (number, line);
            }
            let previous = values.last_mut().ok_or_else(|| {
                fail(
                    number,
                    String::from(
                        "an indented line before the first field; the record starts with \
                         `- **Examined:** …` at the start of its line",
                    ),
                )
            })?;
            continue_field(previous, line).map_err(|message| fail(number, message))?;
        };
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
        bare_pipe(value).map_err(|message| fail(number, message))?;
        // The result is judged from the first line of its field alone.
        if field == "Result" && verdict(value).is_none() {
            return Err(fail(
                number,
                String::from("the result must start with `pass`, `pass with findings` or `fail`"),
            ));
        }
        values.push(value.to_owned());
    }
    // The last field may continue too; blank lines end it only when no indented line follows,
    // and whatever comes next is a note.
    loop {
        let mut ahead = rest.clone();
        let next = ahead.find(|(_, line)| !line.trim().is_empty());
        match (next, values.last_mut()) {
            (Some(&(number, line)), Some(by)) if is_continuation(line) => {
                continue_field(by, line).map_err(|message| fail(number, message))?;
                rest = ahead;
            }
            _ => break,
        }
    }
    let [examined, method, result, by] = values.as_slice() else {
        return Err(fail(0, String::from("incomplete record")));
    };
    Ok(Record {
        requirement: id.to_owned(),
        date,
        number,
        path: path.to_owned(),
        examined: examined.clone(),
        method: method.clone(),
        by: by.clone(),
        verdict: result
            .lines()
            .next()
            .and_then(verdict)
            .ok_or_else(|| fail(0, String::from("no result")))?,
    })
}

/// Whether a line continues the field before it: indented, as a list inside a Markdown list item
/// is, such as the numbered steps of a method.
fn is_continuation(line: &str) -> bool {
    line.starts_with([' ', '\t'])
}

/// Adds a continuation line to a field's value, held to the same rules as the field's first line.
fn continue_field(value: &mut String, line: &str) -> Result<(), String> {
    bare_pipe(line)?;
    value.push('\n');
    value.push_str(line.trim());
    Ok(())
}

/// A field's text keeps `|` inside code spans, so that it can be quoted in a Markdown table
/// without splitting a cell there.
fn bare_pipe(text: &str) -> Result<(), String> {
    let outside = text
        .split('`')
        .enumerate()
        .any(|(index, segment)| index % 2 == 0 && segment.contains('|'));
    if outside {
        Err(String::from(
            "a `|` outside a code span; write it inside backticks",
        ))
    } else {
        Ok(())
    }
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

/// What the history says about one record's path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    /// The commit that first added the path, and the blob it added.
    pub added: String,
    pub added_blob: String,
    /// The last commit that changed the path's content, or removed it.
    pub last_changed: String,
    /// The blob the path has after `last_changed`; empty when that commit removed it.
    pub last_blob: String,
}

/// The arguments of `git log` whose output [`parse_log`] reads: every commit reachable from
/// HEAD that touched the folder, oldest first and parents before children, with the raw form of
/// its changes and full blob ids. A merge is read against its first parent, so that a change
/// made while resolving it is seen too. Renames are read as a removal and an addition, which is
/// what they are to a record.
const LOG_ARGS: &[&str] = &[
    "-c",
    "core.quotePath=false",
    "log",
    "--reverse",
    "--topo-order",
    "--full-history",
    "--no-renames",
    "--raw",
    "--no-abbrev",
    "--diff-merges=first-parent",
    "--format=commit %H",
    "HEAD",
    "--",
    DIR,
];

/// Reads the output of `git log` with [`LOG_ARGS`] into the history of each path of a record's
/// form. Other paths, such as the folder's README, are not records and are left out.
pub fn parse_log(log: &str) -> BTreeMap<String, History> {
    let mut paths: BTreeMap<String, History> = BTreeMap::new();
    let mut commit = "";
    for line in log.lines() {
        if let Some(hash) = line.strip_prefix("commit ") {
            commit = hash.trim();
            continue;
        }
        // `:<old mode> <new mode> <old blob> <new blob> <status>\t<path>`
        let Some((fields, path)) = line
            .strip_prefix(':')
            .and_then(|rest| rest.split_once('\t'))
        else {
            continue;
        };
        if !has_record_form(path) {
            continue;
        }
        let fields: Vec<&str> = fields.split(' ').collect();
        let (Some(blob), Some(status)) = (fields.get(3), fields.get(4)) else {
            continue;
        };
        let blob = if status.starts_with('D') { "" } else { blob };
        match paths.get_mut(path) {
            None if status.starts_with('A') => {
                paths.insert(
                    path.to_owned(),
                    History {
                        added: commit.to_owned(),
                        added_blob: blob.to_owned(),
                        last_changed: commit.to_owned(),
                        last_blob: blob.to_owned(),
                    },
                );
            }
            // A change to a path whose addition the history does not show cannot be judged
            // against it; a shallow clone, the one way to get there, does not run the check.
            None => {}
            Some(history) => {
                // A merge that brings in a change already read leaves the content as it was.
                if history.last_blob != blob {
                    commit.clone_into(&mut history.last_changed);
                    blob.clone_into(&mut history.last_blob);
                }
            }
        }
    }
    paths
}

/// A commit id as the problems show it.
fn short(commit: &str) -> &str {
    commit.get(..10).unwrap_or(commit)
}

/// Problems for the records whose content is not the content the commit that added them gave
/// them, and for those that were added and are no longer there. `present` holds the blob id of
/// each record in the working tree; a record that no commit added is new and is not judged.
pub fn judge(
    history: &BTreeMap<String, History>,
    present: &BTreeMap<String, String>,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (path, history) in history {
        let added = short(&history.added);
        let last = short(&history.last_changed);
        match present.get(path) {
            Some(blob) if *blob == history.added_blob => {}
            Some(_) => {
                // The commits name who changed it; a change not committed yet has no commit.
                let when = if history.last_blob == history.added_blob {
                    String::from("the change is not committed")
                } else {
                    format!("last changed in {last}")
                };
                problems.push(Problem::new(
                    path,
                    0,
                    format!(
                        "an evidence record was changed after it was committed: its content is \
                         not the content {added} added ({when}); a record is never edited, so \
                         put back its bytes (`git show {added}:{path}`) and file the new check \
                         as a record of its own, <date>-<n>.md for a further one of the same \
                         day (QA-038)"
                    ),
                ));
            }
            None => {
                let when = if history.last_blob.is_empty() {
                    format!("{last} removed it")
                } else {
                    String::from("the removal is not committed")
                };
                problems.push(Problem::new(
                    path,
                    0,
                    format!(
                        "an evidence record was removed: {added} added it and {when}; a record \
                         is never removed, so restore it (`git show {added}:{path}`) (QA-038)"
                    ),
                ));
            }
        }
    }
    problems
}

/// The outcome of [`check_history`].
#[derive(Debug, PartialEq, Eq)]
pub enum Checked {
    /// The records checked, and the problems found.
    Ran {
        records: usize,
        problems: Vec<Problem>,
    },
    /// The history cannot be read here, for the reason given; nothing was checked.
    NotRun(String),
}

/// Compares the records among `files` (the repository's files, tracked or new, with `/`) in
/// the repository at `dir` with the commits that added them (QA-038). Two kinds of git call:
/// one `git log` for the whole folder, and `git hash-object` for the records present, which
/// gives each file's blob id after the repository's line-ending settings, so that a checkout
/// with CR LF line ends still matches the blob that was committed.
pub fn check_history(dir: &Path, files: &[String]) -> Result<Checked, String> {
    let shallow = match process::git_capture_in(dir, &["rev-parse", "--is-shallow-repository"]) {
        Ok(captured) => captured,
        Err(error) => return Ok(Checked::NotRun(format!("git cannot be started ({error})"))),
    };
    if !shallow.success {
        return Ok(Checked::NotRun(format!(
            "this is not a Git repository ({})",
            shallow.stderr
        )));
    }
    if shallow.stdout.trim() == "true" {
        return Ok(Checked::NotRun(String::from(
            "the clone is shallow, so the commits that added the evidence records may be missing",
        )));
    }
    let head = process::git_capture_in(dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
    let history = if head.success {
        parse_log(&process::git_in(dir, LOG_ARGS)?)
    } else {
        // No commit yet: every record is new.
        BTreeMap::new()
    };
    let records: Vec<&str> = files
        .iter()
        .map(String::as_str)
        .filter(|path| has_record_form(path))
        .collect();
    let mut present = BTreeMap::new();
    // In groups, so that the command line stays short on every system however many records
    // there are.
    for group in records.chunks(200) {
        let mut args = vec!["hash-object", "--"];
        args.extend_from_slice(group);
        let output = process::git_in(dir, &args)?;
        let blobs: Vec<&str> = output.lines().map(str::trim).collect();
        if blobs.len() != group.len() {
            return Err(format!(
                "`git hash-object` gave {} blob ids for {} files",
                blobs.len(),
                group.len()
            ));
        }
        for (path, blob) in group.iter().zip(blobs) {
            present.insert((*path).to_owned(), blob.to_owned());
        }
    }
    Ok(Checked::Ran {
        records: records.len(),
        problems: judge(&history, &present),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        Checked, History, Verdict, check_history, day_and_number, heading, judge, missing_earlier,
        parse, parse_log, path_of, record_path,
    };
    use crate::process;
    use firecraft_testkit::covers;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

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

    #[test]
    fn a_field_may_continue_on_indented_lines() {
        covers!("QA-038");
        let path = "docs/evidence/QA-040/2026-12-19.md";
        let steps = "- **Method:** review, in three steps.\n  1. Read the diff.\n  2. Ran \
                     the test `a | b`.\n\n  The files are as committed.\n";
        let text = GOOD.replace("- **Method:** read the template\n", steps);
        let record = parse(path, &text, &requirement).unwrap();
        assert_eq!(
            record.method,
            "review, in three steps.\n1. Read the diff.\n2. Ran the test `a | b`.\nThe files \
             are as committed."
        );
        assert_eq!(record.verdict, Verdict::PassWithFindings);
        // The last field continues too, and a note after a blank line is not part of it.
        let by = GOOD.replace("a reviewer\n", "a reviewer\n  and a second one\n");
        let record = parse(path, &by, &requirement).unwrap();
        assert_eq!(record.by, "a reviewer\nand a second one");

        let cases = [
            (
                GOOD.replace("\n\n- **Examined:**", "\n  an aside\n- **Examined:**"),
                ":2: an indented line before the first field",
            ),
            (
                text.replace("  2. Ran", "2. Ran"),
                ":6: expected `- **Result:** …`",
            ),
            (
                text.replace("`a | b`", "a | b"),
                ":6: a `|` outside a code span",
            ),
            (
                GOOD.replace("commit 1a2b3c4", "commit 1a2b3c4 | 5d6e7f8"),
                ":3: a `|` outside a code span",
            ),
            (
                GOOD.replace(
                    "- **Result:** pass with findings: #12\n",
                    "- **Result:** see below\n  pass\n",
                ),
                ":5: the result must start",
            ),
        ];
        for (text, expected) in cases {
            let problem = parse(path, &text, &requirement).unwrap_err().to_string();
            assert!(
                problem.contains(expected),
                "{problem:?} should contain {expected:?}"
            );
        }
    }

    #[test]
    fn a_further_record_of_a_day_has_a_number_in_its_path_and_heading() {
        covers!("QA-038");
        assert_eq!(day_and_number("2026-12-19"), Some(("2026-12-19", 1)));
        assert_eq!(day_and_number("2026-12-19-2"), Some(("2026-12-19", 2)));
        assert_eq!(day_and_number("2026-12-19-12"), Some(("2026-12-19", 12)));
        // One name per record: no -1, no -0, no leading zero, nothing else after the date.
        for name in [
            "2026-12-19-1",
            "2026-12-19-0",
            "2026-12-19-02",
            "2026-12-19-",
            "2026-12-19-2a",
            "2026-12-19_2",
            "2026-12-19b",
            "2026-12",
        ] {
            assert_eq!(day_and_number(name), None, "{name}");
        }
        let second = GOOD.replace("# QA-040 · 2026-12-19", "# QA-040 · 2026-12-19 · 2");
        let path = "docs/evidence/QA-040/2026-12-19-2.md";
        let record = parse(path, &second, &requirement).unwrap();
        assert_eq!((record.number, record.path.as_str()), (2, path));
        assert_eq!(
            parse("docs/evidence/QA-040/2026-12-19.md", GOOD, &requirement)
                .unwrap()
                .number,
            1
        );
        // The heading must agree with the path, number included.
        for (path, text) in [
            (path, GOOD.to_owned()),
            ("docs/evidence/QA-040/2026-12-19-3.md", second.clone()),
            ("docs/evidence/QA-040/2026-12-19.md", second),
        ] {
            let problem = parse(path, &text, &requirement).unwrap_err().to_string();
            assert!(
                problem.contains(":1: the first line must be"),
                "{path}: {problem}"
            );
        }
        let problem = parse("docs/evidence/QA-040/2026-12-19-02.md", GOOD, &requirement)
            .unwrap_err()
            .to_string();
        assert!(problem.contains("2026-12-19-02 is neither"), "{problem}");
        assert_eq!(
            path_of("QA-040", "2026-12-19", 3),
            "docs/evidence/QA-040/2026-12-19-3.md"
        );
        assert_eq!(heading("QA-040", "2026-12-19", 1), "# QA-040 · 2026-12-19");
    }

    #[test]
    fn a_further_record_needs_the_one_before_it() {
        covers!("QA-038");
        let paths = [
            "docs/evidence/QA-040/2026-12-19.md",
            "docs/evidence/QA-040/2026-12-19-2.md",
            "docs/evidence/QA-040/2026-12-19-4.md",
            "docs/evidence/QA-041/2026-12-20-2.md",
            "docs/evidence/QA-041/2026-12-21.md",
            "docs/evidence/README.md",
        ]
        .map(String::from);
        let found: Vec<String> = missing_earlier(&paths)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            found,
            [
                "docs/evidence/QA-040/2026-12-19-4.md: record 4 of 2026-12-19 for QA-040 needs \
                 the one before it, docs/evidence/QA-040/2026-12-19-3.md, which is not there; \
                 the records of a day are numbered from the plain <date>.md without a gap \
                 (QA-038)",
                "docs/evidence/QA-041/2026-12-20-2.md: record 2 of 2026-12-20 for QA-041 needs \
                 the one before it, docs/evidence/QA-041/2026-12-20.md, which is not there; the \
                 records of a day are numbered from the plain <date>.md without a gap (QA-038)",
            ]
        );
    }

    const ADD: &str =
        "commit 1111111111aaaa\n\n:000000 100644 0000 b1 A\tdocs/evidence/QA-040/2026-12-19.md\n";

    fn log(lines: &[&str]) -> String {
        lines.join("\n")
    }

    #[test]
    fn the_history_gives_the_adding_commit_and_the_last_change_of_each_record() {
        covers!("QA-038");
        let text = log(&[
            "commit 1111111111aaaa",
            "",
            ":000000 100644 0000 b1 A\tdocs/evidence/QA-040/2026-12-19.md",
            ":000000 100644 0000 r1 A\tdocs/evidence/README.md",
            ":000000 100644 0000 x1 A\tdocs/evidence/QA-040/notes.md",
            "commit 2222222222bbbb",
            ":100644 100644 b1 b2 M\tdocs/evidence/QA-040/2026-12-19.md",
            ":000000 100644 0000 c1 A\tdocs/evidence/QA-040/2026-12-19-2.md",
            "commit 3333333333cccc",
            // A merge that brings in the content already read changes nothing.
            ":100644 100644 b1 b2 M\tdocs/evidence/QA-040/2026-12-19.md",
            ":100644 000000 c1 0000 D\tdocs/evidence/QA-040/2026-12-19-2.md",
        ]);
        let history = parse_log(&text);
        assert_eq!(
            history.keys().collect::<Vec<_>>(),
            [
                "docs/evidence/QA-040/2026-12-19-2.md",
                "docs/evidence/QA-040/2026-12-19.md"
            ]
        );
        assert_eq!(
            history["docs/evidence/QA-040/2026-12-19.md"],
            History {
                added: String::from("1111111111aaaa"),
                added_blob: String::from("b1"),
                last_changed: String::from("2222222222bbbb"),
                last_blob: String::from("b2"),
            }
        );
        assert_eq!(
            history["docs/evidence/QA-040/2026-12-19-2.md"],
            History {
                added: String::from("2222222222bbbb"),
                added_blob: String::from("c1"),
                last_changed: String::from("3333333333cccc"),
                last_blob: String::new(),
            }
        );
        assert_eq!(parse_log(ADD).len(), 1);
    }

    #[test]
    fn a_record_must_keep_the_content_its_adding_commit_gave_it() {
        covers!("QA-038");
        let path = "docs/evidence/QA-040/2026-12-19.md";
        let history = parse_log(&log(&[
            ADD,
            "commit 2222222222bbbb",
            ":100644 100644 b1 b2 M\tdocs/evidence/QA-040/2026-12-19.md",
        ]));
        let present = |blob: Option<&str>| -> Vec<String> {
            let present: BTreeMap<String, String> = blob
                .map(|blob| (path.to_owned(), blob.to_owned()))
                .into_iter()
                .chain([(
                    String::from("docs/evidence/QA-040/2026-12-20.md"),
                    String::from("new"),
                )])
                .collect();
            judge(&history, &present)
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        // Back to the bytes it was added with: nothing to say, whatever came between. A record
        // no commit added is new.
        assert_eq!(present(Some("b1")), Vec::<String>::new());
        let changed = present(Some("b2"));
        assert_eq!(changed.len(), 1);
        assert!(
            changed[0].starts_with(
                "docs/evidence/QA-040/2026-12-19.md: an evidence record was changed after it \
                 was committed: its content is not the content 1111111111 added (last changed \
                 in 2222222222)"
            ),
            "{changed:?}"
        );
        let removed = present(None);
        assert_eq!(removed.len(), 1);
        assert!(
            removed[0].starts_with(
                "docs/evidence/QA-040/2026-12-19.md: an evidence record was removed: 1111111111 \
                 added it and the removal is not committed;"
            ),
            "{removed:?}"
        );
        // The same, when the history itself holds the change or the removal.
        let only_added = parse_log(ADD);
        let changed = judge(
            &only_added,
            &BTreeMap::from([(path.to_owned(), String::from("b9"))]),
        );
        assert!(
            changed[0]
                .message
                .contains("1111111111 added (the change is not committed)"),
            "{changed:?}"
        );
        let removed_in_a_commit = parse_log(&log(&[
            ADD,
            "commit 2222222222bbbb",
            ":100644 000000 b1 0000 D\tdocs/evidence/QA-040/2026-12-19.md",
        ]));
        let removed = judge(&removed_in_a_commit, &BTreeMap::new());
        assert!(
            removed[0]
                .message
                .contains("1111111111 added it and 2222222222 removed it;"),
            "{removed:?}"
        );
    }

    /// A Git repository of its own under the system's temporary directory, removed when dropped.
    struct Repository(PathBuf);

    impl Repository {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("xtask-evidence-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let repository = Self(dir);
            repository.git(&["init", "--quiet", "--initial-branch=main"]);
            repository
        }

        /// Runs git with an identity and settings of its own, whatever the user's configuration.
        fn git(&self, args: &[&str]) -> String {
            let mut all = vec![
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=.no-hooks",
            ];
            all.extend_from_slice(args);
            process::git_in(&self.0, &all).unwrap()
        }

        fn write(&self, path: &str, text: &str) {
            let file = self.0.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }

        fn commit(&self, message: &str) {
            self.git(&["add", "--all"]);
            self.git(&["commit", "--quiet", "--allow-empty", "-m", message]);
        }

        /// The files of the working tree, as the trace lists them.
        fn files(&self) -> Vec<String> {
            let listed = self.git(&[
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ]);
            listed
                .split('\0')
                .filter(|name| !name.is_empty() && self.0.join(name).is_file())
                .map(String::from)
                .collect()
        }

        fn check(&self) -> Checked {
            check_history(&self.0, &self.files()).unwrap()
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const FIRST: &str = "docs/evidence/QA-040/2026-12-19.md";
    const SECOND: &str = "docs/evidence/QA-040/2026-12-19-2.md";

    /// The paths of the problems, or "not run".
    fn outcome(checked: Checked) -> Result<Vec<String>, String> {
        match checked {
            Checked::Ran { problems, .. } => {
                Ok(problems.into_iter().map(|problem| problem.path).collect())
            }
            Checked::NotRun(reason) => Err(reason),
        }
    }

    #[test]
    fn the_history_check_reads_a_real_repository() {
        covers!("QA-038");
        let repository = Repository::new("history");
        // Line ends are LF in the repository and CR LF in this checkout, as on Windows: the
        // comparison is of blobs, so that cannot matter.
        repository.write(".gitattributes", "*.md text eol=crlf\n");
        repository.write("docs/evidence/README.md", "The folder.\n");
        repository.write(FIRST, GOOD);
        repository.commit("add a record");
        repository.write(FIRST, &GOOD.replace('\n', "\r\n"));
        // A record added and untouched passes; so does one that is new and not committed.
        repository.write(SECOND, &GOOD.replace("2026-12-19", "2026-12-19 · 2"));
        assert_eq!(
            repository.check(),
            Checked::Ran {
                records: 2,
                problems: Vec::new()
            }
        );
        // The README is not a record and may change.
        repository.write("docs/evidence/README.md", "The folder, described.\n");
        repository.commit("describe the folder");
        // A record changed in a later commit is a problem, named with both commits.
        repository.write(FIRST, &GOOD.replace("pass with findings", "pass"));
        repository.commit("change the record");
        let added = repository.git(&["rev-list", "--max-parents=0", "HEAD"]);
        let changed = repository.git(&["rev-parse", "HEAD"]);
        let Checked::Ran { problems, .. } = repository.check() else {
            panic!("the check did not run");
        };
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].path, FIRST);
        assert!(
            problems[0].message.contains(&format!(
                "the content {} added (last changed in {})",
                super::short(added.trim()),
                super::short(changed.trim())
            )),
            "{problems:?}"
        );
        // Put back to its first bytes, it passes again.
        repository.write(FIRST, GOOD);
        repository.commit("put the record back");
        assert_eq!(outcome(repository.check()), Ok(Vec::new()));
        // A record removed, committed or not, is a problem.
        std::fs::remove_file(repository.0.join(FIRST)).unwrap();
        assert_eq!(outcome(repository.check()), Ok(vec![FIRST.to_owned()]));
        repository.commit("remove the record");
        assert_eq!(outcome(repository.check()), Ok(vec![FIRST.to_owned()]));
    }

    #[test]
    fn the_history_check_does_not_run_without_the_whole_history() {
        covers!("QA-038");
        let repository = Repository::new("full");
        repository.write(FIRST, GOOD);
        repository.commit("add a record");
        repository.write(FIRST, &GOOD.replace("pass with findings", "pass"));
        repository.commit("change the record");
        let clone = Repository(
            repository
                .0
                .with_file_name(format!("xtask-evidence-shallow-{}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&clone.0);
        let source = format!("file://{}", repository.0.display()).replace('\\', "/");
        repository.git(&[
            "clone",
            "--quiet",
            "--depth=1",
            &source,
            &clone.0.to_string_lossy(),
        ]);
        let reason = outcome(clone.check()).unwrap_err();
        assert!(reason.contains("the clone is shallow"), "{reason}");
        // Outside any repository it does not run either.
        let outside =
            std::env::temp_dir().join(format!("xtask-evidence-outside-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        let checked = check_history(&outside, &[FIRST.to_owned()]).unwrap();
        let _ = std::fs::remove_dir_all(&outside);
        let reason = outcome(checked).unwrap_err();
        assert!(reason.contains("not a Git repository"), "{reason}");
    }
}
