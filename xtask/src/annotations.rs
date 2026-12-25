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

#[cfg(test)]
mod tests {
    use super::{
        Kept, build, command, failed_tests_in, for_command, inert, is_diagnostic, is_record,
        notice_command, strip_ansi,
    };
    use firecraft_testkit::covers;

    #[test]
    fn why_a_command_did_not_pass_holds_no_workflow_command() {
        covers!("QA-093");
        let shown = inert(
            "error: setup failed\nlast lines of the log:\r\n  ::error::q\n::stop-commands::x\n\
             a\r::notice::r\nb ##[error]s\nC:\\work: it's `std::fs`",
        );
        assert_eq!(
            shown,
            "error: setup failed\nlast lines of the log:\n|   ::error::q\n| ::stop-commands::x\n\
             a\\r::notice::r\nb # #[error]s\nC:\\work: it's `std::fs`"
        );
    }

    #[test]
    fn color_sequences_are_removed_before_a_line_is_judged() {
        covers!("QA-093");
        assert_eq!(
            strip_ansi("\u{1b}[1m\u{1b}[31merror\u{1b}[0m: no"),
            "error: no"
        );
        assert_eq!(strip_ansi("plain"), "plain");
        // A sequence cut off at the end of the line takes nothing after it.
        assert_eq!(strip_ansi("a\u{1b}[3"), "a");
        assert_eq!(strip_ansi("a\u{1b}"), "a");
    }

    #[test]
    fn errors_places_panics_and_failed_tests_are_diagnostics() {
        covers!("QA-093");
        for line in [
            "error[E0425]: cannot find value `x` in this scope",
            "error: could not compile `firecraft-ui`",
            "  --> crates/ui/src/lib.rs:10:5",
            "        FAIL [   0.412s] firecraft-ui::gallery the_gallery_matches",
            "thread 'main' panicked at crates/ui/tests/gallery.rs:88:9:",
            "tests: FAILED: `cargo nextest run` failed (exit code: 100)",
        ] {
            assert!(is_diagnostic(line), "{line}");
        }
        for line in [
            "   Compiling firecraft-ui v0.0.1",
            "        PASS [   0.012s] firecraft-model error::tests::accepts_well_formed_codes",
            "",
        ] {
            assert!(!is_diagnostic(line), "{line}");
        }
    }

    #[test]
    fn the_first_and_the_last_diagnostics_are_kept_and_the_gap_is_counted() {
        covers!("QA-093");
        let mut kept = Kept::default();
        kept.offer("   Compiling something");
        for number in 0..60 {
            kept.offer(&format!("\u{1b}[31merror\u{1b}[0m: number {number}"));
        }
        let lines = kept.lines();
        assert_eq!(lines.len(), 51);
        assert_eq!(lines.first().map(String::as_str), Some("error: number 0"));
        assert_eq!(lines.get(24).map(String::as_str), Some("error: number 24"));
        assert_eq!(
            lines.get(25).map(String::as_str),
            Some("… 10 more diagnostic line(s) …")
        );
        assert_eq!(lines.get(26).map(String::as_str), Some("error: number 35"));
        assert_eq!(lines.last().map(String::as_str), Some("error: number 59"));
    }

    #[test]
    fn register_lines_are_kept_apart_from_the_diagnostics() {
        // The keychain row makes the register lines public (LOC-017); the diagnostics are not
        // changed by them.
        covers!("QA-093", "LOC-017");
        assert!(is_record("KC-358 (windows): read back in 3 ms"));
        assert!(!is_record("cleanup: KC-358"));
        assert!(!is_record("KC-x"));
        let mut kept = Kept::default();
        kept.offer("\u{1b}[32mKC-358 (macos): read back in 9 ms\u{1b}[0m\n");
        kept.offer("ordinary output\n");
        kept.offer("error: something\n");
        assert_eq!(kept.records(), ["KC-358 (macos): read back in 9 ms"]);
        assert_eq!(kept.lines(), ["error: something"]);
        for n in 0..30 {
            kept.offer(&format!("KC-1 {n}"));
        }
        assert_eq!(kept.records().len(), 20);
    }

    #[test]
    fn the_lines_after_a_panic_are_kept_with_it_up_to_the_next_blank_line() {
        covers!("QA-093");
        let mut kept = Kept::default();
        for line in [
            "running 1 test",
            "thread 'main' panicked at crates/ui/tests/gallery.rs:88:9:",
            "assertion `left == right` failed: 3 pixels differ",
            "  left: 2",
            " right: 3",
            "",
            "note: run with `RUST_BACKTRACE=1`",
        ] {
            kept.offer(line);
        }
        assert_eq!(
            kept.lines(),
            [
                "thread 'main' panicked at crates/ui/tests/gallery.rs:88:9:",
                "assertion `left == right` failed: 3 pixels differ",
                "  left: 2",
                " right: 3",
            ]
        );
    }

    #[test]
    fn output_cannot_end_an_annotation_and_start_a_command_of_its_own() {
        covers!("QA-093", "SEC-083");
        let line = command(
            "test failed: a, b: c",
            "first\r\n::set-env name=X::1\n100% done",
        );
        assert_eq!(line.lines().count(), 1);
        assert_eq!(
            line,
            "::error title=test failed%3A a%2C b%3A c::first%0D%0A::set-env name=X::1%0A100%25 done"
        );
    }

    #[test]
    fn a_notice_is_escaped_and_cut_as_an_error_is() {
        covers!("QA-093", "UX-007");
        let line = notice_command(
            "verify mac-app: what a Mac user sees",
            "menu bar: Apple, FireCraft\n::error::x\n100%",
        );
        assert_eq!(
            line,
            "::notice title=verify mac-app%3A what a Mac user sees::menu bar: Apple, \
             FireCraft%0A::error::x%0A100%25"
        );
        assert_eq!(line.lines().count(), 1);
        let long = notice_command("t", &"a".repeat(5000));
        assert!(long.starts_with("::notice title=t::"));
        assert!(long.ends_with("%0A… (cut; the job log has the rest)"));
        // Outside a workflow nothing is queued.
        if !super::in_a_workflow() {
            super::defer_notice("t", "x");
            assert!(super::take_notices().is_empty());
        }
    }

    #[test]
    fn a_long_report_takes_up_to_four_annotations_of_whole_lines() {
        covers!("QA-093");
        // 100 lines of 99 characters and a line break: 10,000 characters.
        let line = format!("{}\n", "x".repeat(99));
        let report = line.repeat(100);
        let commands = super::for_command("package verify mac-app", "failed", &report, &[]);
        assert_eq!(commands.len(), 4);
        assert!(
            commands[0].starts_with("::error title=cargo xtask package verify mac-app failed::")
        );
        assert!(commands[1].starts_with(
            "::error title=cargo xtask package verify mac-app failed (part 2 of 4)::"
        ));
        // No line is split, none is lost, and no part is cut.
        let mut lines = 0_usize;
        for command in &commands {
            let text = command
                .split_once("::")
                .unwrap()
                .1
                .split_once("::")
                .unwrap()
                .1;
            assert!(!text.contains("cut; the job log"), "{text}");
            for line in text.split("%0A") {
                assert_eq!(line, "x".repeat(99));
                lines = lines.saturating_add(1);
            }
            assert!(text.split("%0A").count() <= 30);
        }
        assert_eq!(lines, 100);
        // A report that is longer still loses its end, with the note.
        let commands = super::for_command("x", "failed", &line.repeat(200), &[]);
        assert_eq!(commands.len(), 4);
        assert!(commands[3].ends_with("%0A… (cut; the job log has the rest)"));
        assert!(!commands[2].contains("cut; the job log"));
        // A short report is one annotation, as before, and so is one long line.
        assert_eq!(super::for_command("x", "failed", "a\nb\n", &[]).len(), 1);
        assert_eq!(super::titled_parts("t", &"a".repeat(9000)).len(), 1);
        assert_eq!(
            super::titled_parts("t", ""),
            [(String::from("t"), String::new())]
        );
    }

    #[test]
    fn long_text_is_cut_with_a_note() {
        covers!("QA-093");
        let line = command("t", &"é".repeat(5000));
        assert!(line.ends_with("%0A… (cut; the job log has the rest)"));
        assert!(line.chars().count() < 3100);
    }

    #[test]
    fn a_command_other_than_ci_names_itself_then_its_failed_tests() {
        covers!("QA-093");
        let failed = vec![(
            String::from("firecraft-testkit::web the_app_starts_in_the_browser"),
            String::from("no start mark after 60 s"),
        )];
        let commands = for_command(
            "wasm smoke",
            "failed",
            "the web smoke tests failed (exit status: 100)",
            &failed,
        );
        assert_eq!(
            commands,
            [
                "::error title=cargo xtask wasm smoke failed::the web smoke tests failed (exit \
                 status: 100)",
                "::error title=test failed%3A firecraft-testkit%3A%3Aweb \
                 the_app_starts_in_the_browser::no start mark after 60 s",
            ]
        );
        let not_run = for_command("wasm smoke", "did not run", "no WebDriver", &[]);
        assert_eq!(
            not_run,
            ["::error title=cargo xtask wasm smoke did not run::no WebDriver"]
        );
    }

    #[test]
    fn at_most_ten_annotations_and_the_last_names_the_rest() {
        covers!("QA-093");
        let checks = vec![(String::from("tests (QA-060)"), String::from("failed"))];
        let few: Vec<(String, String)> = (0..3)
            .map(|n| (format!("bin t{n}"), String::from("boom")))
            .collect();
        let commands = build(&checks, &few);
        assert_eq!(commands.len(), 4);
        assert!(commands.first().is_some_and(|c| {
            c.starts_with("::error title=cargo xtask ci%3A tests (QA-060) failed::")
        }));

        let many: Vec<(String, String)> = (0..30)
            .map(|n| (format!("bin t{n}"), String::from("boom")))
            .collect();
        let commands = build(&checks, &many);
        assert_eq!(commands.len(), 10);
        let last = commands.last().cloned().unwrap_or_default();
        assert!(
            last.starts_with("::error title=22 more failure(s)::"),
            "{last}"
        );
        assert!(last.contains("test failed: bin t8%0A"), "{last}");
        assert!(last.ends_with("test failed: bin t29"), "{last}");
    }

    #[test]
    fn the_failed_tests_of_the_web_smoke_and_desktop_reports_are_annotated_too() {
        covers!("QA-093");
        let failing = |binary: &str, test: &str, message: &str| {
            format!(
                r#"<testsuites><testsuite name="{binary}"><testcase name="{test}" classname="{binary}"><failure message="{message}">{message}</failure></testcase></testsuite></testsuites>"#
            )
        };
        let reports = [
            (
                "target/nextest/web/junit.xml",
                failing(
                    "firecraft-testkit::web",
                    "the_app_starts_in_the_browser",
                    "no start mark",
                ),
            ),
            (
                "target/nextest/desktop/junit.xml",
                failing(
                    "firecraft::self_test",
                    "the_desktop_app_starts",
                    "the marker was not read back",
                ),
            ),
        ];
        let failed = failed_tests_in(&|path| {
            reports
                .iter()
                .find(|(at, _)| *at == path)
                .map(|(_, xml)| xml.clone())
        });
        let names: Vec<&str> = failed.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "firecraft-testkit::web the_app_starts_in_the_browser",
                "firecraft::self_test the_desktop_app_starts",
            ]
        );
        assert!(
            failed
                .iter()
                .any(|(_, message)| message.contains("the marker was not read back")),
            "{failed:?}"
        );
        let commands = build(
            &[(String::from("desktop (PRD-002)"), String::from("failed"))],
            &failed,
        );
        assert_eq!(commands.len(), 3);
        assert!(
            commands[2].starts_with(
                "::error title=test failed%3A firecraft%3A%3Aself_test the_desktop_app_starts::"
            ),
            "{commands:?}"
        );
    }
}
