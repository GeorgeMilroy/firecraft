//! `cargo xtask cross-pr [--pulls <file>]`: the mechanical part of reading the other open pull
//! requests before merging this one (QA-021). It lists the open pull requests to `main` that
//! touch the same crates or the same files as the current branch, and the append-only registries
//! (QA-022) that more than one change appends to, naming any identifier that two of them claim.
//! It prints a report; in a workflow the report is also a public notice.
//!
//! The current branch's changes come from Git, against the merge base with `origin/main`. The
//! open pull requests come from the repository's public API, `api.github.com`, through `curl`
//! (on every runner image and on Windows 10 and later), with a generic client name and no
//! identity of whoever runs it; a token in `GH_TOKEN`, the workflow's own, raises the rate limit
//! and is passed to `curl` on its standard input, never on its command line. With `--pulls
//! <file>` they come from a file instead: the API's list of pull requests, each with a `files`
//! key holding the API's list of its files, so that the report can be made without a network.
//!
//! Outcomes:
//! - passed: the report was made, whatever it says about overlapping files (a report, not a
//!   gate: two changes may touch the same file on purpose);
//! - failed: an identifier that this branch appends to a registry is appended by another open
//!   pull request too: one of the two must take another before either merges;
//! - not run (exit code 3): the API answered with an error or its rate limit, or the merge base
//!   is missing; the reason is said, never hidden behind an empty report.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::ci::Ran;
use crate::registries::REGISTRIES;
use crate::{annotations, process};

/// The client name sent to the API: the tool, never a person or a machine.
pub const USER_AGENT: &str = "firecraft-xtask-cross-pr";
/// The API, and the version of it the answers are read in.
const API: &str = "https://api.github.com";
const API_VERSION: &str = "2022-11-28";
/// The most items one page of the API holds; a page this full may not be the last.
const PAGE: usize = 100;
/// The variable that names this pull request, so that it is not listed as another.
pub const NUMBER_VARIABLE: &str = "XTASK_PR_NUMBER";
/// The variable that holds the workflow's token, when there is one.
const TOKEN_VARIABLE: &str = "GH_TOKEN";
/// How much of an error message from the API the report repeats.
const MESSAGE_LIMIT: usize = 200;

/// One file a change touches, with the lines it adds (for the registries).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub added: Vec<String>,
}

/// An open pull request and what it changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pull {
    pub number: u64,
    pub title: String,
    pub branch: String,
    pub files: Vec<FileChange>,
    /// The API listed a full page of files, so more may exist that were not read.
    pub files_truncated: bool,
}

/// One answer of the API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    /// Header names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// `text` with only printable ASCII kept, cut to `limit` characters: a message from outside
/// reaches the log and the annotations, and must not carry a workflow command or a control
/// character into them.
fn printable(text: &str, limit: usize) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .take(limit)
        .collect::<String>()
        .replace("::", ": :")
}

/// The JSON of an answer, or why the API did not give one: the rate limit said as such, any
/// other status with the API's own message.
pub fn judge(what: &str, answer: &Answer) -> Result<Value, String> {
    let remaining = answer.header("x-ratelimit-remaining");
    let limited = matches!(answer.status, 403 | 429)
        && (remaining == Some("0")
            || answer.header("retry-after").is_some()
            || answer.body.to_ascii_lowercase().contains("rate limit"));
    if limited {
        let when = match (
            answer.header("retry-after"),
            answer.header("x-ratelimit-reset"),
        ) {
            (Some(seconds), _) => format!("retry after {} s", printable(seconds, 20)),
            (None, Some(reset)) => format!("it resets at {} (Unix time)", printable(reset, 20)),
            (None, None) => String::from("the API did not say when it resets"),
        };
        return Err(format!(
            "the GitHub API refused {what} for its rate limit (status {}, {when}); the open pull \
             requests were not read, so there is no report",
            answer.status
        ));
    }
    if !(200..300).contains(&answer.status) {
        let message = serde_json::from_str::<Value>(&answer.body)
            .ok()
            .and_then(|json| {
                json.get("message")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .map_or_else(
                || String::from("no message"),
                |message| printable(&message, MESSAGE_LIMIT),
            );
        return Err(format!(
            "the GitHub API answered {what} with status {}: {message}; the open pull requests \
             were not read, so there is no report",
            answer.status
        ));
    }
    serde_json::from_str(&answer.body).map_err(|error| {
        format!("the GitHub API's answer to {what} is not JSON ({error}); there is no report")
    })
}

/// The lines a unified diff adds, without their `+`.
pub fn added_lines(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
        .map(|line| line.get(1..).unwrap_or_default().to_owned())
        .collect()
}

/// The files of one pull request, from the API's list of its files.
fn files_of(value: &Value) -> Result<Vec<FileChange>, String> {
    let list = value
        .as_array()
        .ok_or_else(|| String::from("the list of a pull request's files is not a list"))?;
    list.iter()
        .map(|file| {
            let path = file
                .get("filename")
                .and_then(Value::as_str)
                .ok_or_else(|| String::from("a file of a pull request has no `filename`"))?;
            let added = file
                .get("patch")
                .and_then(Value::as_str)
                .map(added_lines)
                .unwrap_or_default();
            Ok(FileChange {
                path: path.to_owned(),
                added,
            })
        })
        .collect()
}

/// One pull request of the API's list, with its files.
fn pull_of(value: &Value, files: &Value) -> Result<Pull, String> {
    let number = value
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| String::from("a pull request has no `number`"))?;
    let files_list = files_of(files)?;
    Ok(Pull {
        number,
        title: printable(
            value.get("title").and_then(Value::as_str).unwrap_or(""),
            MESSAGE_LIMIT,
        ),
        branch: printable(
            value
                .get("head")
                .and_then(|head| head.get("ref"))
                .and_then(Value::as_str)
                .unwrap_or(""),
            MESSAGE_LIMIT,
        ),
        files_truncated: files_list.len() >= PAGE,
        files: files_list,
    })
}

/// The pull requests of a `--pulls` file: the API's list, each with a `files` key.
pub fn pulls_from_file(text: &str) -> Result<Vec<Pull>, String> {
    let json: Value =
        serde_json::from_str(text).map_err(|error| format!("the file is not JSON: {error}"))?;
    let list = json
        .as_array()
        .ok_or_else(|| String::from("the file does not hold a list of pull requests"))?;
    list.iter()
        .map(|pull| {
            let files = pull
                .get("files")
                .ok_or_else(|| String::from("a pull request of the file has no `files` list"))?;
            pull_of(pull, files)
        })
        .collect()
}

/// The open pull requests to `main` of `repository` (`owner/name`), read through `get`, which
/// answers a URL. Also whether the list may be longer than what was read.
pub fn fetch(
    repository: &str,
    get: &mut dyn FnMut(&str) -> Result<Answer, String>,
) -> Result<(Vec<Pull>, bool), String> {
    let url = format!("{API}/repos/{repository}/pulls?state=open&base=main&per_page={PAGE}");
    let list = judge("the list of open pull requests", &get(&url)?)?;
    let list = list
        .as_array()
        .ok_or_else(|| String::from("the list of open pull requests is not a list"))?;
    let mut pulls = Vec::new();
    for pull in list {
        let number = pull
            .get("number")
            .and_then(Value::as_u64)
            .ok_or_else(|| String::from("a pull request has no `number`"))?;
        let url = format!("{API}/repos/{repository}/pulls/{number}/files?per_page={PAGE}");
        let files = judge(&format!("the files of #{number}"), &get(&url)?)?;
        pulls.push(pull_of(pull, &files)?);
    }
    Ok((pulls, list.len() >= PAGE))
}

/// The crate or app a path belongs to (`crates/ui`, `apps/firecraft`, `xtask`, `fuzz`), or
/// `None` for a file at the root or elsewhere.
pub fn crate_of(path: &str) -> Option<String> {
    let mut parts = path.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(top @ ("crates" | "apps")), Some(name), Some(_)) => Some(format!("{top}/{name}")),
        (Some(top @ ("xtask" | "fuzz")), Some(_), _) => Some(top.to_owned()),
        _ => None,
    }
}

/// The identifiers a change appends to the registry `path`: added lines that are not blank and
/// not comments.
fn appended(files: &[FileChange], path: &str) -> Vec<String> {
    files
        .iter()
        .filter(|file| file.path == path)
        .flat_map(|file| file.added.iter())
        .map(|line| line.trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// What the report found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The report, line by line.
    pub lines: Vec<String>,
    /// Identifiers this branch appends that another open pull request appends too.
    pub collisions: Vec<String>,
}

/// The report for the current branch's `own` changes against the open `pulls`, leaving out the
/// pull request numbered `this` and any whose branch is `branch` (this branch, seen from the API).
/// `more` says that the API's list was a full page, so that it may not be complete.
pub fn report(
    own: &[FileChange],
    this: Option<u64>,
    branch: Option<&str>,
    pulls: &[Pull],
    more: bool,
) -> Report {
    let others: Vec<&Pull> = pulls
        .iter()
        .filter(|pull| Some(pull.number) != this)
        .filter(|pull| branch.is_none_or(|branch| pull.branch != branch))
        .collect();
    let own_files: BTreeSet<&str> = own.iter().map(|file| file.path.as_str()).collect();
    let own_crates: BTreeSet<String> = own_files.iter().filter_map(|p| crate_of(p)).collect();
    let mut report = Report::default();
    report.lines.push(format!(
        "{} other open pull request(s) to main; this branch changes {} file(s) in {} crate(s)",
        others.len(),
        own_files.len(),
        own_crates.len()
    ));
    if more {
        report.lines.push(format!(
            "the API listed a full page of {PAGE} open pull requests; any beyond it were not read"
        ));
    }
    let mut overlapping = 0_usize;
    for pull in &others {
        let files: BTreeSet<&str> = pull.files.iter().map(|file| file.path.as_str()).collect();
        let crates: BTreeSet<String> = files.iter().filter_map(|p| crate_of(p)).collect();
        let same_files: Vec<&str> = own_files.intersection(&files).copied().collect();
        let same_crates: Vec<&str> = own_crates
            .intersection(&crates)
            .map(String::as_str)
            .collect();
        if same_files.is_empty() && same_crates.is_empty() {
            continue;
        }
        overlapping = overlapping.saturating_add(1);
        let mut line = format!("#{} \"{}\" ({})", pull.number, pull.title, pull.branch);
        if !same_crates.is_empty() {
            line.push_str(&format!("; the same crates: {}", same_crates.join(", ")));
        }
        if !same_files.is_empty() {
            line.push_str(&format!("; the same files: {}", same_files.join(", ")));
        }
        if pull.files_truncated {
            line.push_str(&format!(
                "; only its first {PAGE} files were read, so it may touch more"
            ));
        }
        report.lines.push(line);
    }
    if others.is_empty() {
        report.lines.push(String::from(
            "no other open pull request: nothing to compare",
        ));
    } else if overlapping == 0 {
        report.lines.push(String::from(
            "no other open pull request touches the same crates or files",
        ));
    }
    for (registry, _) in REGISTRIES {
        let mut appenders: Vec<(String, Vec<String>)> = Vec::new();
        let mine = appended(own, registry);
        if !mine.is_empty() {
            appenders.push((String::from("this branch"), mine));
        }
        for pull in &others {
            let theirs = appended(&pull.files, registry);
            if !theirs.is_empty() {
                appenders.push((format!("#{}", pull.number), theirs));
            }
        }
        if appenders.len() < 2 {
            continue;
        }
        let who: Vec<String> = appenders
            .iter()
            .map(|(who, ids)| format!("{who} ({})", ids.join(", ")))
            .collect();
        report.lines.push(format!(
            "{registry} is appended to by {}: whichever merges second appends after the first \
             (QA-022)",
            who.join(", ")
        ));
        let mut claimed: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (who, ids) in &appenders {
            for id in ids {
                claimed.entry(id.as_str()).or_default().push(who.as_str());
            }
        }
        for (id, claimants) in claimed {
            if claimants.len() < 2 {
                continue;
            }
            let line = format!(
                "{registry}: the identifier `{id}` is claimed by {}",
                claimants.join(" and ")
            );
            if claimants.contains(&"this branch") {
                report.collisions.push(line.clone());
            }
            report.lines.push(line);
        }
    }
    report
}

/// The outcome of a report: a collision of this branch fails, anything else passes.
pub fn outcome(report: &Report) -> Result<Ran, String> {
    if report.collisions.is_empty() {
        Ok(Ran::Passed)
    } else {
        Err(format!(
            "an identifier this branch appends to a registry is claimed by another open pull \
             request too (QA-022): {}",
            report.collisions.join("; ")
        ))
    }
}

/// An answer as `curl --include` writes it: header blocks (the last one counts; an interim `1xx`
/// block comes before it), a blank line, the body.
pub fn parse_response(raw: &str) -> Result<Answer, String> {
    let mut rest = raw;
    loop {
        let (head, body) = rest
            .split_once("\r\n\r\n")
            .or_else(|| rest.split_once("\n\n"))
            .unwrap_or((rest, ""));
        let mut lines = head.lines();
        let status_line = lines.next().unwrap_or_default();
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .ok_or_else(|| {
                format!(
                    "curl wrote no HTTP status line (`{}`)",
                    printable(status_line, 80)
                )
            })?;
        if (100..200).contains(&status) {
            rest = body;
            continue;
        }
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
            .collect();
        return Ok(Answer {
            status,
            headers,
            body: body.to_owned(),
        });
    }
}

/// Whether `token` holds only the characters a GitHub token has, so that it cannot change the
/// `curl` configuration it is written into.
fn token_is_plain(token: &str) -> bool {
    !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

/// One GET of the API through `curl`. The token, if any, goes to `curl` on its standard input as
/// a configuration line, so that no process listing shows it.
fn curl_get(url: &str, token: Option<&str>) -> Result<Answer, String> {
    let mut child = Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--include",
            "--proto",
            "=https",
            "--tlsv1.2",
            "--max-time",
            "30",
            "--user-agent",
            USER_AGENT,
            "--header",
            "Accept: application/vnd.github+json",
            "--header",
            &format!("X-GitHub-Api-Version: {API_VERSION}"),
            "--config",
            "-",
            url,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("curl could not be started ({error}); there is no report"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let config = token
            .map(|token| format!("header = \"Authorization: Bearer {token}\"\n"))
            .unwrap_or_default();
        stdin
            .write_all(config.as_bytes())
            .map_err(|error| format!("curl did not take its configuration: {error}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("curl did not finish: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "curl could not reach the GitHub API ({}: {}); the open pull requests were not read, \
             so there is no report",
            output.status,
            printable(
                String::from_utf8_lossy(&output.stderr).trim(),
                MESSAGE_LIMIT
            )
        ));
    }
    parse_response(&String::from_utf8_lossy(&output.stdout))
}

/// `owner/name` of the repository: `GITHUB_REPOSITORY` in a workflow, else the `origin` remote
/// when it is on github.com.
fn repository() -> Result<String, String> {
    let named = std::env::var("GITHUB_REPOSITORY")
        .ok()
        .filter(|v| !v.is_empty());
    let name = match named {
        Some(name) => name,
        None => {
            let url = process::git(&["remote", "get-url", "origin"])?;
            repository_of_remote(url.trim()).ok_or_else(|| {
                String::from("the remote `origin` is not a repository on github.com")
            })?
        }
    };
    let plain = name.split('/').count() == 2
        && name.split('/').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        });
    if plain {
        Ok(name)
    } else {
        Err(String::from("the repository's name is not `owner/name`"))
    }
}

/// `owner/name` of a github.com remote URL, HTTPS or SSH.
pub fn repository_of_remote(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git@github.com:"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    (rest.split('/').count() == 2).then(|| rest.to_owned())
}

/// The current branch's changes against the merge base with `origin/main`.
fn own_changes() -> Result<Vec<FileChange>, String> {
    let base = process::merge_base()?;
    let range = format!("{base}..HEAD");
    let names = process::git(&["diff", "--name-only", "--no-renames", &range])?;
    let mut files: Vec<FileChange> = names
        .lines()
        .filter(|line| !line.is_empty())
        .map(|path| FileChange {
            path: path.to_owned(),
            added: Vec::new(),
        })
        .collect();
    for file in &mut files {
        if REGISTRIES
            .iter()
            .any(|(registry, _)| *registry == file.path)
        {
            let diff = process::git(&[
                "diff",
                "--unified=0",
                "--no-color",
                &range,
                "--",
                &file.path,
            ])?;
            file.added = added_lines(&diff);
        }
    }
    Ok(files)
}

/// `cargo xtask cross-pr [--pulls <file>]`.
pub fn run(args: &[&str]) -> Result<Ran, String> {
    let from_file = match args {
        [] => None,
        ["--pulls", file] => Some(*file),
        _ => return Err(String::from("usage: cargo xtask cross-pr [--pulls <file>]")),
    };
    let own = match own_changes() {
        Ok(own) => own,
        Err(reason) => {
            return Ok(Ran::NotRun(format!(
                "the current branch's changes cannot be read: {reason}"
            )));
        }
    };
    let (pulls, more) = match from_file {
        Some(file) => {
            let text = std::fs::read_to_string(file)
                .map_err(|error| format!("cannot read {file}: {error}"))?;
            (pulls_from_file(&text)?, false)
        }
        None => {
            let repository = repository()?;
            let token = std::env::var(TOKEN_VARIABLE).ok().filter(|t| !t.is_empty());
            if token.as_deref().is_some_and(|token| !token_is_plain(token)) {
                return Err(format!(
                    "{TOKEN_VARIABLE} holds characters no GitHub token has; it is not used"
                ));
            }
            let mut get = |url: &str| curl_get(url, token.as_deref());
            match fetch(&repository, &mut get) {
                Ok(fetched) => fetched,
                Err(reason) => return Ok(Ran::NotRun(reason)),
            }
        }
    };
    let this = std::env::var(NUMBER_VARIABLE)
        .ok()
        .and_then(|number| number.trim().parse().ok());
    let branch = process::git(&["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .map(|branch| branch.trim().to_owned())
        .filter(|branch| branch != "HEAD");
    let report = report(&own, this, branch.as_deref(), &pulls, more);
    let text = report.lines.join("\n");
    println!("{text}");
    annotations::defer_notice("cross-pr: the other open pull requests", &text);
    outcome(&report)
}

#[cfg(test)]
mod tests {
    use super::{
        Answer, FileChange, Pull, USER_AGENT, added_lines, crate_of, fetch, judge, outcome,
        parse_response, pulls_from_file, report, repository_of_remote, token_is_plain,
    };
    use crate::ci::Ran;
    use firecraft_testkit::covers;

    fn change(path: &str, added: &[&str]) -> FileChange {
        FileChange {
            path: path.to_owned(),
            added: added.iter().map(|line| (*line).to_owned()).collect(),
        }
    }

    fn pull(number: u64, files: Vec<FileChange>) -> Pull {
        Pull {
            number,
            title: format!("feat: change {number}"),
            branch: format!("branch-{number}"),
            files,
            files_truncated: false,
        }
    }

    fn ok(body: &str) -> Answer {
        Answer {
            status: 200,
            headers: vec![(String::from("x-ratelimit-remaining"), String::from("55"))],
            body: body.to_owned(),
        }
    }

    #[test]
    fn with_no_other_open_pull_request_the_report_says_so_and_passes() {
        covers!("QA-021");
        let own = [change("crates/ui/src/app.rs", &[])];
        let made = report(&own, None, None, &[], false);
        assert_eq!(
            made.lines,
            [
                "0 other open pull request(s) to main; this branch changes 1 file(s) in 1 crate(s)",
                "no other open pull request: nothing to compare",
            ]
        );
        assert_eq!(outcome(&made), Ok(Ran::Passed));
        // This pull request itself, by number or by branch, is not another.
        let me = pull(7, vec![change("crates/ui/src/app.rs", &[])]);
        let by_number = report(&own, Some(7), None, std::slice::from_ref(&me), false);
        assert!(
            by_number
                .lines
                .iter()
                .any(|line| line.contains("nothing to compare"))
        );
        let by_branch = report(&own, None, Some("branch-7"), &[me], false);
        assert!(
            by_branch
                .lines
                .iter()
                .any(|line| line.contains("nothing to compare"))
        );
    }

    #[test]
    fn a_pull_request_that_touches_the_same_file_or_crate_is_listed() {
        covers!("QA-021");
        let own = [
            change("crates/ui/src/app.rs", &[]),
            change("xtask/src/main.rs", &[]),
            change("README.md", &[]),
        ];
        let pulls = [
            pull(12, vec![change("crates/ui/src/app.rs", &[])]),
            pull(13, vec![change("crates/ui/src/other.rs", &[])]),
            pull(14, vec![change("crates/engine/src/lib.rs", &[])]),
            pull(15, vec![change("README.md", &[])]),
        ];
        let made = report(&own, None, None, &pulls, true);
        assert_eq!(
            made.lines,
            [
                "4 other open pull request(s) to main; this branch changes 3 file(s) in 2 crate(s)",
                "the API listed a full page of 100 open pull requests; any beyond it were not read",
                "#12 \"feat: change 12\" (branch-12); the same crates: crates/ui; the same files: \
                 crates/ui/src/app.rs",
                "#13 \"feat: change 13\" (branch-13); the same crates: crates/ui",
                "#15 \"feat: change 15\" (branch-15); the same files: README.md",
            ]
        );
        assert_eq!(
            outcome(&made),
            Ok(Ran::Passed),
            "an overlap is reported, not failed"
        );
        let unrelated = report(&own, None, None, &pulls[2..3], false);
        assert_eq!(
            unrelated.lines.last().map(String::as_str),
            Some("no other open pull request touches the same crates or files")
        );
        assert_eq!(
            crate_of("apps/firecraft/src/main.rs").as_deref(),
            Some("apps/firecraft")
        );
        assert_eq!(crate_of("xtask/Cargo.toml").as_deref(), Some("xtask"));
        assert_eq!(crate_of("crates/ui"), None);
        assert_eq!(crate_of("Cargo.lock"), None);
    }

    #[test]
    fn two_changes_that_append_to_a_registry_are_reported_and_a_shared_identifier_fails() {
        covers!("QA-021", "QA-022");
        let registry = "registries/commands.txt";
        let own = [change(registry, &["projects.list", "# a comment", ""])];
        let pulls = [
            pull(21, vec![change(registry, &["connections.add"])]),
            pull(22, vec![change(registry, &["projects.list"])]),
        ];
        let made = report(&own, None, None, &pulls, false);
        assert!(made.lines.contains(&format!(
            "{registry} is appended to by this branch (projects.list), #21 (connections.add), \
             #22 (projects.list): whichever merges second appends after the first (QA-022)"
        )));
        assert_eq!(
            made.collisions,
            [format!(
                "{registry}: the identifier `projects.list` is claimed by this branch and #22"
            )]
        );
        let failed = outcome(&made).unwrap_err();
        assert!(failed.contains("`projects.list`"), "{failed}");
        // Two other pull requests that claim the same identifier are reported; this branch,
        // which claims nothing, does not fail for them.
        let others = [
            pull(31, vec![change(registry, &["auth.sign_in"])]),
            pull(32, vec![change(registry, &["auth.sign_in"])]),
        ];
        let theirs = report(&[change("README.md", &[])], None, None, &others, false);
        assert!(
            theirs
                .lines
                .iter()
                .any(|line| line.contains("claimed by #31 and #32"))
        );
        assert_eq!(outcome(&theirs), Ok(Ran::Passed));
        // Appends to different registries do not meet.
        let apart = report(
            &own,
            None,
            None,
            &[pull(
                41,
                vec![change("registries/store-schemas.txt", &["vault/v1"])],
            )],
            false,
        );
        assert!(
            !apart
                .lines
                .iter()
                .any(|line| line.contains("appended to by"))
        );
    }

    #[test]
    fn an_error_or_the_rate_limit_of_the_api_is_said_and_never_reported_as_empty() {
        covers!("QA-021");
        let limited = Answer {
            status: 403,
            headers: vec![
                (String::from("x-ratelimit-remaining"), String::from("0")),
                (
                    String::from("x-ratelimit-reset"),
                    String::from("1767225600"),
                ),
            ],
            body: String::from("{\"message\":\"API rate limit exceeded for 192.0.2.1.\"}"),
        };
        let mut calls = 0_usize;
        let mut get = |_: &str| {
            calls = calls.saturating_add(1);
            Ok(limited.clone())
        };
        let refused = fetch("demo-owner/demo-repo", &mut get).unwrap_err();
        assert!(refused.contains("rate limit"), "{refused}");
        assert!(refused.contains("1767225600"), "{refused}");
        assert!(refused.contains("no report"), "{refused}");
        assert_eq!(calls, 1);
        let secondary = Answer {
            status: 429,
            headers: vec![(String::from("retry-after"), String::from("60"))],
            body: String::new(),
        };
        let refused = judge("the list", &secondary).unwrap_err();
        assert!(refused.contains("rate limit") && refused.contains("retry after 60 s"));
        // Any other error is said with the API's own message, made printable.
        let failed = Answer {
            status: 502,
            headers: Vec::new(),
            body: String::from("{\"message\":\"Server Error\\n::error::x\"}"),
        };
        let refused = judge("the list", &failed).unwrap_err();
        assert!(
            refused.contains("status 502: Server Error?: :error: :x"),
            "{refused}"
        );
        let not_found = Answer {
            status: 404,
            headers: Vec::new(),
            body: String::from("not json"),
        };
        assert!(
            judge("x", &not_found)
                .unwrap_err()
                .contains("status 404: no message")
        );
        assert!(judge("x", &ok("<html>")).unwrap_err().contains("not JSON"));
        // A failure on the second request (the files of a pull request) is said too.
        let mut answers = vec![
            ok("[{\"number\":5,\"title\":\"t\",\"head\":{\"ref\":\"b\"}}]"),
            failed,
        ]
        .into_iter();
        let mut get = |_: &str| answers.next().ok_or_else(|| String::from("no more"));
        let refused = fetch("demo-owner/demo-repo", &mut get).unwrap_err();
        assert!(refused.contains("the files of #5"), "{refused}");
    }

    #[test]
    fn the_api_is_read_page_by_pull_request_with_its_files() {
        covers!("QA-021");
        let mut asked = Vec::new();
        let mut get = |url: &str| {
            asked.push(url.to_owned());
            Ok(if url.contains("/files") {
                ok(
                    r#"[{"filename":"registries/commands.txt","patch":"@@ -1,0 +2 @@\n+a.b"},
                       {"filename":"logo.png"}]"#,
                )
            } else {
                ok(r#"[{"number":9,"title":"feat: x","head":{"ref":"feature/x"}}]"#)
            })
        };
        let (pulls, more) = fetch("demo-owner/demo-repo", &mut get).unwrap();
        assert!(!more);
        assert_eq!(
            pulls,
            [Pull {
                number: 9,
                title: String::from("feat: x"),
                branch: String::from("feature/x"),
                files: vec![
                    change("registries/commands.txt", &["a.b"]),
                    change("logo.png", &[]),
                ],
                files_truncated: false,
            }]
        );
        assert_eq!(
            asked,
            [
                "https://api.github.com/repos/demo-owner/demo-repo/pulls?state=open&base=main&per_page=100",
                "https://api.github.com/repos/demo-owner/demo-repo/pulls/9/files?per_page=100",
            ]
        );
        // The file form: the same list, each pull request with its files.
        let from_file = pulls_from_file(
            r#"[{"number":9,"title":"feat: x","head":{"ref":"feature/x"},
                 "files":[{"filename":"registries/commands.txt","patch":"+a.b"},{"filename":"logo.png"}]}]"#,
        )
        .unwrap();
        assert_eq!(from_file, pulls);
        assert!(
            pulls_from_file("[{\"number\":1}]")
                .unwrap_err()
                .contains("`files`")
        );
        assert!(pulls_from_file("{}").is_err());
    }

    #[test]
    fn what_curl_writes_is_read_and_the_client_names_no_one() {
        covers!("QA-021");
        let answer = parse_response(
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/2 403 \r\nX-RateLimit-Remaining: 0\r\nContent-Type: \
             application/json\r\n\r\n{\"message\":\"API rate limit exceeded\"}",
        )
        .unwrap();
        assert_eq!(answer.status, 403);
        assert_eq!(
            answer.headers.first(),
            Some(&(String::from("x-ratelimit-remaining"), String::from("0")))
        );
        assert_eq!(answer.body, "{\"message\":\"API rate limit exceeded\"}");
        assert!(parse_response("").is_err());
        assert_eq!(
            added_lines("--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n a\n+b\n-c\n"),
            ["b"]
        );
        assert_eq!(USER_AGENT, "firecraft-xtask-cross-pr");
        assert!(token_is_plain("ghs_abc123-._"));
        for refused in ["", "a\"b", "a\nheader = x", "a b"] {
            assert!(!token_is_plain(refused), "{refused:?}");
        }
        for (url, expected) in [
            (
                "https://github.com/demo-owner/demo-repo.git",
                Some("demo-owner/demo-repo"),
            ),
            (
                "git@github.com:demo-owner/demo-repo.git",
                Some("demo-owner/demo-repo"),
            ),
            (
                "https://github.com/demo-owner/demo-repo/",
                Some("demo-owner/demo-repo"),
            ),
            ("https://example.com/demo-owner/demo-repo.git", None),
        ] {
            assert_eq!(repository_of_remote(url).as_deref(), expected, "{url}");
        }
    }
}
