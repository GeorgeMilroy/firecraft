//! Review records, and the commits they cover (QA-030, QA-101, ADR-0016).
//!
//! While FireCraft has one maintainer, changes are pushed directly to `main` and the review of a
//! change is recorded in the repository. A record is `docs/reviews/<YYYY-MM-DD>.md`, or for a
//! further review of the same day `docs/reviews/<YYYY-MM-DD>-<n>.md` with `n` from 2, in the form
//! that `docs/reviews/README.md` gives:
//!
//! ```markdown
//! # Review · 2026-12-22
//!
//! - **Commits:** `<full hash>`, `<full hash>..<full hash>`
//! - **Method:** what was read and run
//! - **Result:** pass with findings
//! - **By:** who carried it out
//!
//! ## Findings
//! ## Changes in flight
//! ## Security checklist
//! ```
//!
//! The fields are read as those of an evidence record are (see `evidence.rs`), and a record is
//! never changed once committed, which the same comparison with the history checks. Each of the
//! three sections holds text.
//!
//! [`check`] refuses a completed stage while a commit made before the stage was completed is
//! covered by no record. A commit is covered when a record whose result is not `fail` names it,
//! alone or in a range, which is read as git reads it: without its first commit. Two kinds of
//! commit are treated apart, because no record could ever name them in time:
//!
//! - A commit that does nothing but add review records needs none. Otherwise the record of the
//!   last review would itself need a review, without end.
//! - The commit that completes a stage in `docs/specs/milestones.toml` belongs to the next stage.
//!
//! Every commit up to the last completed stage is judged each time, not only those since the
//! stage before it, so that a stage cannot come to rest on a record that was removed later.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::catalog::{Milestone, Problem, parse_completed};
use crate::date::Date;
use crate::evidence::{self, Checked, Folder};
use crate::process;
use crate::repo::MILESTONES;

const DIR: &str = "docs/reviews/";
const README: &str = "docs/reviews/README.md";
const FIELDS: [&str; 4] = ["Commits", "Method", "Result", "By"];
const SECTIONS: [&str; 3] = ["Findings", "Changes in flight", "Security checklist"];

/// The review records, as `evidence::check_history` compares them with the history.
const FOLDER: Folder = Folder {
    dir: DIR,
    record: "a review record",
    again: "review",
    rule: "ADR-0016",
    is_record: |path| day_and_number(path).is_some(),
};

/// The date and the number within the day of the record at `path`, if it is a record's path.
fn day_and_number(path: &str) -> Option<(&str, u32)> {
    evidence::day_and_number(path.strip_prefix(DIR)?.strip_suffix(".md")?)
}

/// What a record names in its field Commits.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Span {
    One(String),
    /// The commits git means by `from..to`: those reachable from `to` and not from `from`.
    Range {
        from: String,
        to: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    path: String,
    date: Date,
    commits: Vec<Span>,
    /// Whether its result lets it cover the commits it names.
    passes: bool,
}

/// The full hash `text` is, if it is one: 40 lowercase hexadecimal digits. A shortened hash can
/// come to mean two commits, so it is not accepted.
fn full_hash(text: &str) -> Option<String> {
    (text.len() == 40
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
    .then(|| text.to_owned())
}

/// Reads the field Commits: code spans separated by commas, white space or both, each a full
/// hash or two joined by `..`.
fn parse_commits(field: &str) -> Result<Vec<Span>, String> {
    let mut spans = Vec::new();
    for (index, part) in field.split('`').enumerate() {
        if index % 2 == 0 {
            if part.chars().any(|c| c != ',' && !c.is_whitespace()) {
                return Err(format!(
                    "the field Commits holds only hashes in code spans, separated by commas; \
                     move {:?} to another field",
                    part.trim()
                ));
            }
            continue;
        }
        let span = match part.split_once("..") {
            None => full_hash(part).map(Span::One),
            Some((from, to)) => full_hash(from)
                .zip(full_hash(to))
                .map(|(from, to)| Span::Range { from, to }),
        };
        spans.push(span.ok_or_else(|| {
            format!("`{part}` is neither a full commit hash nor two joined by `..`")
        })?);
    }
    if spans.is_empty() {
        return Err(String::from("the field Commits names no commit"));
    }
    Ok(spans)
}

/// Reads one record.
fn parse(path: &str, text: &str) -> Result<Record, Problem> {
    let fail = |line: usize, message: String| Problem::new(path, line, message);
    let (day, number) = day_and_number(path)
        .ok_or_else(|| fail(0, String::from("not at docs/reviews/<YYYY-MM-DD>.md")))?;
    let date = Date::parse(day)
        .ok_or_else(|| fail(0, format!("{day} is not a date in YYYY-MM-DD form")))?;
    let lines: Vec<(usize, &str)> = text
        .lines()
        .enumerate()
        .map(|(index, line)| (index.saturating_add(1), line))
        .collect();
    let heading = evidence::heading("Review", day, number);
    if lines.first().map(|(_, line)| *line) != Some(heading.as_str()) {
        return Err(fail(1, format!("the first line must be `{heading}`")));
    }
    let mut rest = lines.get(1..).unwrap_or_default().iter();
    let values = evidence::read_fields(path, &mut rest, &FIELDS)?;
    let [commits, _, result, _] = values.as_slice() else {
        return Err(fail(0, String::from("incomplete record")));
    };
    let commits = parse_commits(commits).map_err(|message| fail(0, message))?;
    let verdict = result
        .lines()
        .next()
        .and_then(evidence::verdict)
        .ok_or_else(|| fail(0, String::from("no result")))?;

    // The sections, each with whether it holds any text.
    let mut sections: BTreeMap<&str, bool> = BTreeMap::new();
    let mut current = None;
    for (number, line) in rest {
        if let Some(title) = line.strip_prefix("## ") {
            let title = title.trim();
            if sections.insert(title, false).is_some() {
                return Err(fail(*number, format!("a second section `## {title}`")));
            }
            current = Some(title);
        } else if let Some(filled) = current.and_then(|title| sections.get_mut(title)) {
            *filled |= !line.trim().is_empty();
        }
    }
    for title in SECTIONS {
        match sections.get(title) {
            Some(true) => {}
            Some(false) => {
                return Err(fail(
                    0,
                    format!(
                        "the section `## {title}` is empty; say that there is nothing, and why"
                    ),
                ));
            }
            None => return Err(fail(0, format!("the section `## {title}` is missing"))),
        }
    }
    Ok(Record {
        path: path.to_owned(),
        date,
        commits,
        passes: verdict.passes(),
    })
}

/// Reads the records among `files`. A record dated after `today` is a problem and left out.
fn read_records(
    files: &[String],
    read: &dyn Fn(&str) -> Result<String, String>,
    today: Date,
) -> Result<(Vec<Record>, Vec<Problem>), String> {
    let mut records = Vec::new();
    let mut problems = Vec::new();
    for path in files {
        if !path.starts_with(DIR) || path == README {
            continue;
        }
        let Some((day, number)) = day_and_number(path) else {
            problems.push(Problem::new(
                path,
                0,
                "not a review record: records are at docs/reviews/<YYYY-MM-DD>.md, or \
                 <YYYY-MM-DD>-<n>.md for a further review of the day, and nothing else belongs in \
                 docs/reviews/ besides its README (ADR-0016)",
            ));
            continue;
        };
        if number > 1 {
            let earlier = match number.saturating_sub(1) {
                1 => format!("{DIR}{day}.md"),
                before => format!("{DIR}{day}-{before}.md"),
            };
            if !files.contains(&earlier) {
                problems.push(Problem::new(
                    path,
                    0,
                    format!(
                        "review {number} of {day} needs the one before it, {earlier}, which is \
                         not there (ADR-0016)"
                    ),
                ));
            }
        }
        match parse(path, &read(path)?) {
            Ok(record) if record.date > today => problems.push(Problem::new(
                path,
                0,
                format!(
                    "the record is dated {}, after today ({today}); it covers nothing (ADR-0016)",
                    record.date
                ),
            )),
            Ok(record) => records.push(record),
            Err(problem) => problems.push(problem),
        }
    }
    Ok((records, problems))
}

/// The commits that do nothing but add review records, read from `git log` with
/// `--format=commit %H --name-status` and each merge against its first parent.
fn record_only_commits(log: &str) -> BTreeSet<String> {
    let mut only = BTreeSet::new();
    let mut commit = "";
    let mut other = false;
    for line in log.lines() {
        if let Some(hash) = line.strip_prefix("commit ") {
            commit = hash.trim();
            other = false;
        } else if let Some((status, path)) = line.split_once('\t') {
            // One change of another kind is enough, wherever it stands in the commit's list.
            other |= status != "A" || !(FOLDER.is_record)(path);
            if other {
                only.remove(commit);
            } else {
                only.insert(commit.to_owned());
            }
        }
    }
    only
}

fn hashes(output: &str) -> BTreeSet<String> {
    output.split_whitespace().map(String::from).collect()
}

/// The commits that must be covered for the stages `completed` to be completed: every commit up
/// to the one that completed the last of them, without that one; or every commit, when the
/// working tree completes a stage that HEAD does not.
fn commits_to_cover(
    dir: &Path,
    all: &BTreeSet<String>,
    completed: &[Milestone],
) -> Result<BTreeSet<String>, String> {
    if completed.is_empty() {
        return Ok(BTreeSet::new());
    }
    // The commits of `main` that changed the file, newest first. In each, the stages the file
    // names; a file that is not there or cannot be read names none.
    let changes = process::git_in(
        dir,
        &[
            "log",
            "--first-parent",
            "--format=%H",
            "HEAD",
            "--",
            MILESTONES,
        ],
    )?;
    let mut closing = None;
    for commit in changes.lines().map(str::trim) {
        let shown = process::git_capture_in(dir, &["show", &format!("{commit}:{MILESTONES}")])?;
        let stages = shown
            .success
            .then(|| parse_completed(&shown.stdout).ok())
            .flatten()
            .unwrap_or_default();
        if !completed.iter().all(|stage| stages.contains(stage)) {
            break;
        }
        closing = Some(commit);
    }
    let Some(closing) = closing else {
        return Ok(all.clone());
    };
    let mut reachable = hashes(&process::git_in(dir, &["rev-list", closing])?);
    reachable.remove(closing);
    Ok(reachable)
}

/// The commits of `all` that `records` cover, and the problems of the hashes they name.
fn covered(
    dir: &Path,
    all: &BTreeSet<String>,
    records: &[Record],
) -> Result<(BTreeSet<String>, Vec<Problem>), String> {
    let mut covered = BTreeSet::new();
    let mut problems = Vec::new();
    for record in records {
        for span in &record.commits {
            let (ends, named) = match span {
                Span::One(commit) => (vec![commit], BTreeSet::from([commit.clone()])),
                Span::Range { from, to } => (vec![from, to], BTreeSet::new()),
            };
            let unknown: Vec<&String> =
                ends.into_iter().filter(|end| !all.contains(*end)).collect();
            if !unknown.is_empty() {
                problems.extend(unknown.into_iter().map(|commit| {
                    Problem::new(
                        &record.path,
                        0,
                        format!("{commit} is no commit of this history (ADR-0016)"),
                    )
                }));
                continue;
            }
            let named = match span {
                Span::One(_) => named,
                Span::Range { from, to } => {
                    let range = format!("{from}..{to}");
                    let named = hashes(&process::git_in(dir, &["rev-list", &range])?);
                    if named.is_empty() {
                        problems.push(Problem::new(
                            &record.path,
                            0,
                            format!("the range {range} holds no commit (ADR-0016)"),
                        ));
                    }
                    named
                }
            };
            if record.passes {
                covered.extend(named);
            }
        }
    }
    Ok((covered, problems))
}

/// How many commits a problem names before it only counts them.
const NAMED: usize = 20;

/// The problem of the commits in `missing`, given oldest first; none when there are none.
fn uncovered(missing: &[&str], completed: &[Milestone]) -> Option<Problem> {
    if missing.is_empty() {
        return None;
    }
    let stages: Vec<String> = completed.iter().map(ToString::to_string).collect();
    let mut names: Vec<String> = missing
        .iter()
        .take(NAMED)
        .map(|commit| evidence::short(commit).to_owned())
        .collect();
    let more = missing.len().saturating_sub(names.len());
    if more > 0 {
        names.push(format!("and {more} more"));
    }
    Some(Problem::new(
        MILESTONES,
        0,
        format!(
            "{} cannot be completed: {} commit(s) made before that are covered by no review \
             record in {DIR} whose result passes: {} (QA-030, QA-101, ADR-0016)",
            stages.join(", "),
            missing.len(),
            names.join(", ")
        ),
    ))
}

/// Checks the review records among `files` in the repository at `dir`, and that they cover every
/// commit the stages in `completed` need. Without the whole history nothing is checked.
pub fn check(
    dir: &Path,
    files: &[String],
    read: &dyn Fn(&str) -> Result<String, String>,
    completed: &[Milestone],
    today: Date,
) -> Result<Checked, String> {
    if let Some(reason) = evidence::history_missing(dir)? {
        return Ok(Checked::NotRun(reason));
    }
    let (records, mut problems) = read_records(files, read, today)?;
    if let Checked::Ran {
        problems: changed, ..
    } = evidence::check_history(&FOLDER, dir, files)?
    {
        problems.extend(changed);
    }
    // Oldest first, as the problems name them.
    let log = process::git_in(
        dir,
        &[
            "-c",
            "core.quotePath=false",
            "log",
            "--reverse",
            "--topo-order",
            "--no-renames",
            "--name-status",
            "--diff-merges=first-parent",
            "--format=commit %H",
            "HEAD",
        ],
    )?;
    let ordered: Vec<&str> = log
        .lines()
        .filter_map(|line| line.strip_prefix("commit "))
        .collect();
    let all: BTreeSet<String> = ordered.iter().map(|commit| (*commit).to_owned()).collect();
    let (covered, unknown) = covered(dir, &all, &records)?;
    problems.extend(unknown);
    let exempt = record_only_commits(&log);
    let open: Vec<&str> = ordered
        .into_iter()
        .filter(|commit| !covered.contains(*commit) && !exempt.contains(*commit))
        .collect();
    println!(
        "trace: {} review records; {} of {} commits are covered by none{}",
        records.len(),
        open.len(),
        all.len(),
        if completed.is_empty() {
            ", which no completed stage needs yet"
        } else {
            ""
        }
    );
    let needed = commits_to_cover(dir, &all, completed)?;
    let missing: Vec<&str> = open
        .into_iter()
        .filter(|commit| needed.contains(*commit))
        .collect();
    problems.extend(uncovered(&missing, completed));
    Ok(Checked::Ran {
        records: records.len(),
        problems,
    })
}

#[cfg(test)]
mod tests {
    use super::{NAMED, Span, check, parse, parse_commits, record_only_commits, uncovered};
    use crate::catalog::Milestone;
    use crate::date::Date;
    use crate::evidence::{self, Checked};
    use crate::repo::MILESTONES;
    use crate::scratch_repository::Repository;
    use firecraft_testkit::covers;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const PATH: &str = "docs/reviews/2026-12-22.md";
    const M0: &[Milestone] = &[Milestone::Stage(0)];

    fn today() -> Date {
        Date::parse("2026-12-22").unwrap()
    }

    fn record(heading: &str, commits: &str, result: &str) -> String {
        format!(
            "{heading}\n\n- **Commits:** {commits}\n- **Method:** read the change\n\
             - **Result:** {result}\n- **By:** a reviewer\n\n## Findings\n\nNone.\n\n\
             ## Changes in flight\n\nNone.\n\n## Security checklist\n\nNo line applies.\n"
        )
    }

    fn good() -> String {
        record(
            "# Review · 2026-12-22",
            &format!("`{A}`, `{A}..{B}`"),
            "pass",
        )
    }

    #[test]
    fn a_record_names_whole_hashes_and_ranges() {
        covers!("QA-030");
        let read = parse(PATH, &good()).unwrap();
        assert!(read.passes);
        assert_eq!(
            read.commits,
            [
                Span::One(A.to_owned()),
                Span::Range {
                    from: A.to_owned(),
                    to: B.to_owned()
                }
            ]
        );
        // The list may go on over further lines, which the reader joins by line ends.
        assert_eq!(parse_commits(&format!("`{A}`,\n`{B}`")).unwrap().len(), 2);
        for (field, expected) in [
            (String::from("`aaaaaaa`"), "neither a full commit hash"),
            (
                format!("`{}`", A.to_uppercase()),
                "neither a full commit hash",
            ),
            (format!("`{A}..`"), "neither a full commit hash"),
            (format!("`{A}...{B}`"), "neither a full commit hash"),
            (String::from("`--all`"), "neither a full commit hash"),
            (format!("`{A}` and what follows"), "holds only hashes"),
            (A.to_owned(), "holds only hashes"),
            (String::from(","), "names no commit"),
        ] {
            let error = parse_commits(&field).unwrap_err();
            assert!(error.contains(expected), "{field}: {error}");
        }
    }

    #[test]
    fn a_record_that_does_not_follow_the_form_is_refused() {
        covers!("QA-030");
        let second = "docs/reviews/2026-12-22-2.md";
        assert!(parse(second, &good().replace("12-22\n", "12-22 · 2\n")).is_ok());
        for (path, text, expected) in [
            (second, good(), ":1: the first line must be"),
            (
                PATH,
                good().replace("- **By:** a reviewer\n", ""),
                "expected `- **By:** …`",
            ),
            (
                PATH,
                good().replace("** pass", "** looks fine"),
                "the result must start with",
            ),
            (
                PATH,
                good().replace("## Findings\n\nNone.\n\n", ""),
                "the section `## Findings` is missing",
            ),
            (
                PATH,
                good().replace("No line applies.\n", ""),
                "the section `## Security checklist` is empty",
            ),
            (
                PATH,
                good() + "\n## Findings\n\nMore.\n",
                "a second section `## Findings`",
            ),
            (
                "docs/reviews/2026-02-30.md",
                good(),
                "2026-02-30 is not a date",
            ),
        ] {
            let problem = parse(path, &text).unwrap_err().to_string();
            assert!(problem.contains(expected), "{problem}");
        }
    }

    #[test]
    fn only_a_commit_that_adds_nothing_but_records_needs_no_review() {
        covers!("QA-030");
        let log = "commit 1\n\nA\tdocs/reviews/2026-12-22.md\nA\tdocs/reviews/2026-12-22-2.md\n\
                   commit 2\n\nA\tdocs/reviews/2026-12-23.md\nM\tsrc/lib.rs\n\
                   commit 3\n\nA\tsrc/lib.rs\nA\tdocs/reviews/2026-12-24.md\n\
                   commit 4\n\nM\tdocs/reviews/2026-12-22.md\n\
                   commit 5\n\nA\tdocs/reviews/README.md\n\
                   commit 6\n";
        assert_eq!(
            record_only_commits(log).into_iter().collect::<Vec<_>>(),
            ["1"]
        );
    }

    #[test]
    fn many_uncovered_commits_are_counted_and_the_first_are_named() {
        covers!("QA-030");
        assert_eq!(uncovered(&[], M0), None);
        let message = uncovered(&[A, B], M0).unwrap().to_string();
        assert!(
            message.starts_with(
                "docs/specs/milestones.toml: M0 cannot be completed: 2 commit(s) made before \
                 that are covered by no review record in docs/reviews/ whose result passes: \
                 aaaaaaaaaa, bbbbbbbbbb ("
            ),
            "{message}"
        );
        let many = vec![A; NAMED + 3];
        let message = uncovered(&many, M0).unwrap().message;
        assert!(message.contains("23 commit(s)"), "{message}");
        assert!(message.contains(", and 3 more ("), "{message}");
    }

    /// The problems of the review check, as text.
    fn problems(repository: &Repository, completed: &[Milestone]) -> Vec<String> {
        let read = |path: &str| {
            std::fs::read_to_string(repository.path().join(path)).map_err(|error| error.to_string())
        };
        match check(
            repository.path(),
            &repository.files(),
            &read,
            completed,
            today(),
        )
        .unwrap()
        {
            Checked::Ran { problems, .. } => problems.iter().map(ToString::to_string).collect(),
            Checked::NotRun(reason) => panic!("not run: {reason}"),
        }
    }

    fn add_record(repository: &Repository, name: &str, commits: &str, result: &str) {
        let (day, number) = evidence::day_and_number(name).unwrap();
        let heading = evidence::heading("Review", day, number);
        repository.write(
            &format!("docs/reviews/{name}.md"),
            &record(&heading, commits, result),
        );
    }

    #[test]
    fn a_stage_is_completed_only_when_every_commit_before_it_is_covered() {
        covers!("QA-030");
        let repository = Repository::new("reviews");
        repository.write(MILESTONES, "completed = []\n");
        let first = repository.commit("first");
        repository.write("a.txt", "a");
        let second = repository.commit("second");
        repository.write("b.txt", "b");
        let third = repository.commit("third");
        // While no stage is completed, an uncovered commit is no problem.
        assert_eq!(problems(&repository, &[]), Vec::<String>::new());

        // The stage is completed in the working tree: all three commits are missing.
        repository.write(MILESTONES, "completed = [\"M0\"]\n");
        let found = problems(&repository, M0);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("3 commit(s)"), "{found:?}");

        // A range leaves out its first commit, and a review that failed covers nothing.
        add_record(
            &repository,
            "2026-12-21",
            &format!("`{first}..{third}`"),
            "pass with findings",
        );
        add_record(
            &repository,
            "2026-12-21-2",
            &format!("`{first}`"),
            "fail: finding 1 is open",
        );
        let found = problems(&repository, M0);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains(&format!(
                "1 commit(s) made before that are covered by no review record in docs/reviews/ \
                 whose result passes: {} (",
                evidence::short(&first)
            )),
            "{found:?}"
        );

        // The records are committed with nothing else, which needs no review of its own.
        add_record(&repository, "2026-12-22", &format!("`{first}`"), "pass");
        repository.write(MILESTONES, "completed = []\n");
        repository.commit("records");
        repository.write(MILESTONES, "completed = [\"M0\"]\n");
        assert_eq!(problems(&repository, M0), Vec::<String>::new());

        // Committed, the completion and what follows it belong to the next stage.
        let closing = repository.commit("complete M0");
        repository.write("c.txt", "c");
        let later = repository.commit("later");
        assert_eq!(problems(&repository, M0), Vec::<String>::new());
        repository.write(MILESTONES, "completed = [\"M0\", \"M1\"]\n");
        let both = [Milestone::Stage(0), Milestone::Stage(1)];
        let found = problems(&repository, &both);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains(&format!(
                "2 commit(s) made before that are covered by no review record in docs/reviews/ \
                 whose result passes: {}, {} (",
                evidence::short(&closing),
                evidence::short(&later)
            )),
            "{found:?}"
        );

        // A record that is changed or removed once committed is a problem of its own.
        repository.write(MILESTONES, "completed = [\"M0\"]\n");
        add_record(&repository, "2026-12-22", &format!("`{second}`"), "pass");
        let found = problems(&repository, M0);
        assert!(
            found[0].starts_with(
                "docs/reviews/2026-12-22.md: a review record was changed after it was committed"
            ),
            "{found:?}"
        );
        assert!(found[1].contains("M0 cannot be completed"), "{found:?}");
    }

    #[test]
    fn a_record_must_name_commits_of_the_history_and_stand_in_its_place() {
        covers!("QA-030");
        let repository = Repository::new("review-names");
        let first = repository.commit("first");
        let second = repository.commit("second");
        add_record(&repository, "2026-12-20", &format!("`{A}`"), "pass");
        add_record(
            &repository,
            "2026-12-21",
            &format!("`{second}..{first}`"),
            "pass",
        );
        add_record(&repository, "2026-12-21-3", &format!("`{first}`"), "pass");
        add_record(&repository, "2026-12-23", &format!("`{first}`"), "pass");
        repository.write("docs/reviews/notes.txt", "a note");
        repository.write("docs/reviews/README.md", "The form.\n");
        let found = problems(&repository, &[]);
        for expected in [
            format!("docs/reviews/2026-12-20.md: {A} is no commit of this history"),
            format!("docs/reviews/2026-12-21.md: the range {second}..{first} holds no commit"),
            String::from(
                "docs/reviews/2026-12-21-3.md: review 3 of 2026-12-21 needs the one before",
            ),
            String::from("docs/reviews/2026-12-23.md: the record is dated 2026-12-23, after today"),
            String::from("docs/reviews/notes.txt: not a review record"),
        ] {
            assert!(
                found.iter().any(|problem| problem.starts_with(&expected)),
                "{expected} in {found:?}"
            );
        }
        assert_eq!(found.len(), 5, "{found:?}");
    }

    #[test]
    fn the_review_check_does_not_run_without_the_whole_history() {
        covers!("QA-030");
        let repository = Repository::new("review-shallow");
        repository.commit("first");
        repository.commit("second");
        let clone = repository.shallow_clone();
        let checked = check(clone.path(), &[], &|_| Ok(String::new()), M0, today()).unwrap();
        assert!(
            matches!(&checked, Checked::NotRun(reason) if reason.contains("the clone is shallow")),
            "{checked:?}"
        );
    }
}
