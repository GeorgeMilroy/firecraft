//! Failure annotations for GitHub Actions.
//!
//! The log of a job can be read only by someone signed in with rights on the repository, but the
//! annotations of a run are public and are shown at the top of the run's page. So when
//! `cargo xtask ci` runs in a workflow it repeats what failed as error annotations: each failed
//! check with its reason and the diagnostic lines its tool printed, and each failed test with the
//! message of its failure. Outside a workflow nothing here prints anything.
//!
//! An annotation is written as a workflow command on standard output. Its text is escaped, so
//! that a line of tool or test output cannot end the command early and start one of its own.

use std::collections::VecDeque;

use crate::{junit, repo, trace};

/// GitHub shows at most ten error annotations for one step; further ones are dropped silently.
const LIMIT: usize = 10;

/// The characters of one annotation's text. An annotation points at the failure; the log holds
/// the rest.
const TEXT_LIMIT: usize = 3000;

/// How many annotations the report of one command, or one notice, may take. What the check of
/// the Mac window observes is longer than one annotation holds, and a job's log cannot be read
/// without signing in.
const PARTS: usize = 4;

/// How many diagnostic lines of one command are kept from its start and from its end. A compiler
/// reports the cause first; a test runner reports its failures last.
const KEPT_EACH_END: usize = 25;

/// Whether this process runs in a GitHub Actions workflow.
pub fn in_a_workflow() -> bool {
    std::env::var_os("GITHUB_ACTIONS").is_some_and(|value| value == "true")
}

/// `text` without terminal color and cursor sequences (`ESC [ … letter`), which the tools still
/// write in a workflow because the workflow asks for colored logs.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.next() != Some('[') {
            continue;
        }
        // Parameter and intermediate bytes, then one final byte from `@` to `~`.
        for next in chars.by_ref() {
            if ('@'..='~').contains(&next) {
                break;
            }
        }
    }
    out
}

/// Whether a line of a tool's output is worth repeating as the reason for a failure: a compiler
/// or tool error, the place it points to, a panic, a failed test, or a damaged coverage profile.
pub fn is_diagnostic(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("error")
        || line.starts_with("--> ")
        || line.starts_with("FAIL ")
        || line.starts_with("SIGNAL ")
        || line.starts_with("TIMEOUT ")
        || line.contains("panicked at")
        || line.contains("FAILED")
        || damaged_profile(line).is_some()
}

/// The path and the reason in a line of `llvm-profdata merge` that names a profile it could not
/// read (`warning: <path>.profraw: <reason>`). Its error after those lines names none.
pub fn damaged_profile(line: &str) -> Option<&str> {
    line.trim()
        .strip_prefix("warning: ")
        .filter(|rest| rest.contains(".profraw: "))
}

/// `text` with nothing in it that a workflow would read as a command. Why a command did not pass
/// can quote what another program, a test or a downloaded file wrote, and is printed where commands
/// are read again. Line ends stay, but for a carriage return alone; a line that is a command is
/// shown behind a bar.
pub fn inert(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\\r");
    let lines = text.split('\n').map(|line| {
        // The older form of a command counts anywhere in a line.
        let line = line.replace("##[", "# #[");
        if line.trim_start().starts_with("::") {
            format!("| {line}")
        } else {
            line
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// How the line ends that says how many kept lines were left out.
pub const LEFT_OUT: &str = "more diagnostic line(s) …";

/// How many lines after a panic line are kept with it: they hold the assertion and its values.
const AFTER_A_PANIC: usize = 6;

/// How many register lines of one command are kept.
const RECORDS_KEPT: usize = 20;

/// Whether a line of a tool's output reports what a system answered for an entry of the
/// knowledge register: it begins with the entry's ID, `KC-` and a digit, as the keychain contract
/// tests print them.
pub fn is_record(line: &str) -> bool {
    line.trim_start()
        .strip_prefix("KC-")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// The diagnostic lines of one command's output: the first and the last few, in order; and the
/// first register lines ([`is_record`]).
#[derive(Debug, Default)]
pub struct Kept {
    first: Vec<String>,
    last: VecDeque<String>,
    dropped: usize,
    /// Lines still to keep because they follow a panic line.
    following: usize,
    records: Vec<String>,
}

impl Kept {
    /// Looks at one line of output and keeps it if it is a diagnostic.
    pub fn offer(&mut self, line: &str) {
        let line = strip_ansi(line);
        if is_record(&line) && self.records.len() < RECORDS_KEPT {
            self.records.push(line.trim().to_owned());
        }
        if line.contains("panicked at") {
            self.following = AFTER_A_PANIC;
        } else if self.following > 0 && !line.trim().is_empty() {
            self.following = self.following.saturating_sub(1);
        } else if !is_diagnostic(&line) {
            self.following = 0;
            return;
        }
        let line = line.trim_end().to_owned();
        if self.first.len() < KEPT_EACH_END {
            self.first.push(line);
            return;
        }
        if self.last.len() >= KEPT_EACH_END {
            self.last.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.last.push_back(line);
    }

    /// The register lines kept, in order.
    pub fn records(&self) -> Vec<String> {
        self.records.clone()
    }

    /// The kept lines, with a line that says how many were left out between the two ends
    /// ([`LEFT_OUT`]).
    pub fn lines(&self) -> Vec<String> {
        let mut lines = self.first.clone();
        if self.dropped > 0 {
            lines.push(format!("… {} {LEFT_OUT}", self.dropped));
        }
        lines.extend(self.last.iter().cloned());
        lines
    }
}

/// Escapes the text of a workflow command: a line break would end the command.
fn escape_text(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// Escapes a property of a workflow command, where `:` and `,` also have a meaning.
fn escape_property(text: &str) -> String {
    escape_text(text).replace(':', "%3A").replace(',', "%2C")
}

/// One error annotation as a workflow command.
fn command(title: &str, text: &str) -> String {
    let mut cut: String = text.chars().take(TEXT_LIMIT).collect();
    if text.chars().count() > TEXT_LIMIT {
        cut.push_str("\n… (cut; the job log has the rest)");
    }
    format!(
        "::error title={}::{}",
        escape_property(title),
        escape_text(&cut)
    )
}

/// `text` in at most [`PARTS`] pieces of whole lines, each within [`TEXT_LIMIT`] where its
/// lines allow. The last piece takes what is left, and a line longer than the limit stays whole:
/// [`command`] cuts either.
fn parts(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut length = 0_usize;
    for line in text.split_inclusive('\n') {
        let line_length = line.chars().count();
        if !current.is_empty()
            && length.saturating_add(line_length) > TEXT_LIMIT.saturating_add(1)
            && parts.len().saturating_add(1) < PARTS
        {
            parts.push(std::mem::take(&mut current));
            length = 0;
        }
        current.push_str(line);
        length = length.saturating_add(line_length);
    }
    parts.push(current);
    parts
        .into_iter()
        .map(|part| part.trim_end_matches(['\r', '\n']).to_owned())
        .collect()
}

/// `title` with each piece of `text` ([`parts`]): the first under the title itself, the others
/// marked as its continuation.
fn titled_parts(title: &str, text: &str) -> Vec<(String, String)> {
    let parts = parts(text);
    let total = parts.len();
    parts
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            let title = if index == 0 {
                title.to_owned()
            } else {
                format!("{title} (part {} of {total})", index.saturating_add(1))
            };
            (title, part)
        })
        .collect()
}

/// One notice annotation as a workflow command: a record that a passing command makes public,
/// cut and escaped as an error's is.
pub fn notice_command(title: &str, text: &str) -> String {
    command(title, text).replacen("::error ", "::notice ", 1)
}

/// The notices a command asked for while it ran, printed by `main` once the region in which no
/// workflow command is read has closed.
static NOTICES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Asks for a notice annotation with `title` and `text` when this command ends. Outside a
/// workflow nothing is kept: the command prints what it observed itself.
pub fn defer_notice(title: &str, text: &str) {
    if in_a_workflow()
        && let Ok(mut notices) = NOTICES.lock()
    {
        for (title, part) in titled_parts(title, text) {
            notices.push(notice_command(&title, &part));
        }
    }
}

/// The notices asked for so far, as workflow commands, removed from the queue.
pub fn take_notices() -> Vec<String> {
    NOTICES
        .lock()
        .map(|mut notices| std::mem::take(&mut *notices))
        .unwrap_or_default()
}

/// The annotations for a run of `cargo xtask ci`: one for each failed check, then one for each
/// failed test, at most [`LIMIT`] in all. When there are more, the last one names what the
/// others would have shown.
pub fn build(failed_checks: &[(String, String)], failed_tests: &[(String, String)]) -> Vec<String> {
    let checks = failed_checks
        .iter()
        .map(|(name, reason)| (format!("cargo xtask ci: {name} failed"), reason.clone()));
    limited(checks.chain(tests(failed_tests)).collect())
}

/// The annotations for any other command of `cargo xtask` that did not pass: the command with
/// what it reported, in up to [`PARTS`] annotations when it is long, then each failed test,
/// within the same limit. `outcome` is `failed` or `did not run`.
pub fn for_command(
    command_line: &str,
    outcome: &str,
    report: &str,
    failed_tests: &[(String, String)],
) -> Vec<String> {
    let report = titled_parts(&format!("cargo xtask {command_line} {outcome}"), report);
    limited(report.into_iter().chain(tests(failed_tests)).collect())
}

/// One error annotation for each entry (a title and its text), within the same limit: for a
/// command that reports several failures of its own, such as the canary's probes.
pub fn errors(entries: Vec<(String, String)>) -> Vec<String> {
    limited(entries)
}

fn tests(failed: &[(String, String)]) -> impl Iterator<Item = (String, String)> + '_ {
    failed
        .iter()
        .map(|(name, message)| (format!("test failed: {name}"), message.clone()))
}

/// One annotation for each entry (a title and its text), at most [`LIMIT`] in all.
fn limited(entries: Vec<(String, String)>) -> Vec<String> {
    if entries.len() <= LIMIT {
        return entries
            .iter()
            .map(|(title, text)| command(title, text))
            .collect();
    }
    let shown = LIMIT.saturating_sub(1);
    let mut commands: Vec<String> = entries
        .iter()
        .take(shown)
        .map(|(title, text)| command(title, text))
        .collect();
    let rest: Vec<&str> = entries
        .iter()
        .skip(shown)
        .map(|(title, _)| title.as_str())
        .collect();
    commands.push(command(
        &format!("{} more failure(s)", rest.len()),
        &rest.join("\n"),
    ));
    commands
}

/// The failed tests of every report this run wrote, with the message of each failure: the
/// ordinary tests, the emulator tests, the web smoke tests and the desktop self-test each write
/// one (`trace::PROFILES`). A report that is absent or cannot be read adds none: this is a
/// pointer for people, and the checks themselves decide whether the run passes.
pub fn failed_tests() -> Vec<(String, String)> {
    failed_tests_in(&|path| {
        let exists = repo::path(path).is_ok_and(|absolute| absolute.exists());
        if exists { repo::read(path).ok() } else { None }
    })
}

/// [`failed_tests`] with the reports read by `read`, which gives a report's text by its path.
fn failed_tests_in(read: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    trace::PROFILES
        .iter()
        .filter_map(|profile| read(&trace::junit_path(profile)))
        .flat_map(|xml| junit::failures(&xml))
        .collect()
}
