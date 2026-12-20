//! `cargo xtask package <what>`: the release artifacts of REL-010, built and checked in Rust so
//! that each step of the `package` workflow is one command that also runs on a developer's
//! machine.
//!
//! | Command | Writes to `target/package/out/` |
//! | --- | --- |
//! | `package licenses` | `FireCraft-<version>-third-party-licenses.txt` ([`third_party`]) |
//! | `package windows` | `FireCraft-<version>-windows-x64.zip` and `…-windows-x64-setup.exe` ([`windows`]) |
//! | `package macos` | `FireCraft-<version>-macos-universal.dmg` ([`macos`]) |
//! | `package web` | `FireCraft-<version>-web.zip` ([`web`]) |
//! | `package sums` | `SHA256SUMS` over every other file there ([`sums`]) |
//!
//! `package digests <web|windows|macos>` records the SHA-256 of what one job of `package.yml`
//! uploads as that job's output, and `package verify digests` compares the files a release run
//! downloaded with those outputs ([`digests`]).
//!
//! `package verify <portable|installer|dmg|web|sums|paths>` checks what was written: it unpacks or
//! installs each artifact, runs the app's self-test and the CLI from it, and searches every file
//! for a path of the build machine (SEC-089). `package verify mac-app` starts the app from the
//! disk image and drives its window, menu bar and shortcuts as a Mac user would ([`mac_app`],
//! UX-007). `licenses` comes first: every other artifact
//! carries the bundle, with `LICENSE-MIT`, `LICENSE-APACHE` and `NOTICE`.
//!
//! The desktop apps are built for release exactly as the `build paths` row of `cargo xtask ci`
//! builds them (the release profile, `--locked`, the build paths remapped and, for Windows, the C
//! runtime linked in, by [`crate::paths::desktop_rustflags`]), for an explicit target, both apps
//! in one build, so that the features they are compiled with are the ones `cargo xtask licenses`
//! resolves.
//!
//! Every failure names the step, the command and the last lines of its output, with the paths of
//! this machine replaced by placeholders, because in a workflow that message becomes the public
//! annotation through which a failure on a runner is diagnosed (see `main.rs`).

pub mod digests;
mod mac_app;
mod macos;
mod notes;
mod sums;
mod third_party;
mod web;
mod windows;
pub(crate) mod zip;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::ci::Ran;
use crate::{paths, process, repo};

pub use notes::run as release_notes;

/// The product name, as files and the bundle show it (PRD-040).
pub const PRODUCT: &str = "FireCraft";
/// The application identifier (PRD-040).
pub const APP_ID: &str = "io.github.georgemilroy.firecraft";
/// The desktop app and the CLI, the packages and their binaries.
pub const DESKTOP_APP: &str = "firecraft";
pub const CLI_APP: &str = "firecraft-cli";

/// Where the artifacts are written, and where they are staged.
pub const OUT_DIR: &str = "target/package/out";
const WORK_DIR: &str = "target/package/work";

/// The name of the license bundle inside every artifact.
pub const BUNDLE_FILE: &str = "THIRD-PARTY-LICENSES.txt";
/// FireCraft's own license files, at the repository root and in every artifact.
pub const OWN_FILES: &[&str] = &["LICENSE-MIT", "LICENSE-APACHE", "NOTICE"];
/// The checksum file.
pub const SUMS_FILE: &str = "SHA256SUMS";

/// How many lines of a failed command's output a failure repeats.
const TAIL_LINES: usize = 25;

/// The artifact names of one version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Names {
    pub version: String,
}

impl Names {
    pub fn setup(&self) -> String {
        format!("{PRODUCT}-{}-windows-x64-setup.exe", self.version)
    }
    pub fn portable(&self) -> String {
        format!("{PRODUCT}-{}-windows-x64.zip", self.version)
    }
    /// The folder at the root of the portable archive.
    pub fn portable_root(&self) -> String {
        format!("{PRODUCT}-{}-windows-x64", self.version)
    }
    pub fn dmg(&self) -> String {
        format!("{PRODUCT}-{}-macos-universal.dmg", self.version)
    }
    pub fn web(&self) -> String {
        format!("{PRODUCT}-{}-web.zip", self.version)
    }
    /// The folder at the root of the web archive.
    pub fn web_root(&self) -> String {
        format!("{PRODUCT}-{}-web", self.version)
    }
    pub fn licenses(&self) -> String {
        format!("{PRODUCT}-{}-third-party-licenses.txt", self.version)
    }
}

/// The workspace version, which every app carries (`version.workspace = true`).
pub fn version() -> Result<String, String> {
    let output =
        process::cargo_output(&["metadata", "--format-version", "1", "--no-deps", "--locked"])?;
    let json: Value = serde_json::from_slice(&output)
        .map_err(|error| format!("cannot parse the output of `cargo metadata`: {error}"))?;
    version_of(&json, DESKTOP_APP)
}

fn version_of(json: &Value, package: &str) -> Result<String, String> {
    let version = json
        .get("packages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|entry| entry.get("name").and_then(Value::as_str) == Some(package))
        .and_then(|entry| entry.get("version").and_then(Value::as_str))
        .ok_or_else(|| format!("`cargo metadata` lists no version of {package}"))?;
    let plain = version.split('.').count() == 3
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    if plain {
        Ok(version.to_owned())
    } else {
        Err(format!(
            "the workspace version {version} is not of the form X.Y.Z (REL-001)"
        ))
    }
}

fn names() -> Result<Names, String> {
    Ok(Names {
        version: version()?,
    })
}

/// `cargo xtask package …`.
pub fn run(args: &[&str]) -> Result<Ran, String> {
    match args {
        ["licenses"] => third_party::run(&names()?).map(|()| Ran::Passed),
        ["windows"] => windows::package(&names()?).map(|()| Ran::Passed),
        ["macos"] => macos::package(&names()?).map(|()| Ran::Passed),
        ["web", rest @ ..] => web::package(&names()?, rest).map(|()| Ran::Passed),
        ["sums"] => sums::write().map(|()| Ran::Passed),
        ["digests", job] => digests::record(&names()?, job).map(|()| Ran::Passed),
        ["verify", "portable"] => windows::verify_portable(&names()?),
        ["verify", "installer"] => windows::verify_installer(&names()?),
        ["verify", "dmg"] => macos::verify(&names()?),
        ["verify", "mac-app", rest @ ..] => mac_app::verify(&names()?, rest).map(|()| Ran::Passed),
        ["verify", "web"] => web::verify(&names()?),
        ["verify", "sums"] => sums::verify().map(|()| Ran::Passed),
        ["verify", "digests"] => digests::verify(&names()?).map(|()| Ran::Passed),
        ["verify", "paths"] => verify_paths(),
        _ => Err(String::from(
            "usage: cargo xtask package <licenses|windows|macos|web [--origin <https://host>]|sums|digests \
             <web|windows|macos>> or cargo xtask package verify \
             <portable|installer|dmg|mac-app [--on-this-machine]|web|digests|sums|paths>",
        )),
    }
}

/// The output directory, created.
pub fn out_dir() -> Result<PathBuf, String> {
    let dir = repo::path(OUT_DIR)?;
    std::fs::create_dir_all(&dir).map_err(|error| format!("cannot create {OUT_DIR}: {error}"))?;
    Ok(dir)
}

/// An empty staging directory `target/package/work/<name>`.
pub fn fresh_work_dir(name: &str) -> Result<PathBuf, String> {
    let dir = repo::path(&format!("{WORK_DIR}/{name}"))?;
    if dir.exists() {
        std::fs::remove_dir_all(&dir)
            .map_err(|error| format!("cannot empty {WORK_DIR}/{name}: {error}"))?;
    }
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("cannot create {WORK_DIR}/{name}: {error}"))?;
    Ok(dir)
}

/// The files every artifact carries besides the apps: FireCraft's licenses and `NOTICE`, and the
/// license bundle of what the artifact contains (`scope`), by the names they have inside it.
pub fn notice_files(
    names: &Names,
    scope: third_party::Scope,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    for own in OWN_FILES {
        let bytes = std::fs::read(repo::path(own)?)
            .map_err(|error| format!("cannot read {own}: {error}"))?;
        files.insert((*own).to_owned(), bytes);
    }
    let bundle = third_party::bundle(names, scope)
        .map_err(|error| format!("the license bundle: {error}"))?;
    files.insert(BUNDLE_FILE.to_owned(), bundle.into_bytes());
    Ok(files)
}

/// Builds the desktop app and the CLI for release for `target`, as the `build paths` row does,
/// with `env` added, and returns the directory of the binaries.
pub fn build_desktop(
    target: &str,
    env: &[(&str, &OsStr)],
) -> Result<BTreeMap<&'static str, PathBuf>, String> {
    let machine = paths::Machine::here()?;
    let flags = paths::desktop_rustflags(&machine, Some(target));
    let mut all_env: Vec<(&str, &OsStr)> = vec![("CARGO_ENCODED_RUSTFLAGS", OsStr::new(&flags))];
    all_env.extend_from_slice(env);
    println!("Building {DESKTOP_APP} and {CLI_APP} for release for {target}, build paths remapped");
    // Cargo's messages name each program it built, so no path under `target` is guessed. Its
    // diagnostics pass through inside a region where no line is read as a workflow command.
    let messages = {
        let _commands_off = process::CommandsOff::start();
        process::cargo_output_with_env(
            &[
                "build",
                "--release",
                "--locked",
                "--target",
                target,
                "--package",
                DESKTOP_APP,
                "--package",
                CLI_APP,
                "--message-format=json-render-diagnostics",
            ],
            &all_env,
        )
    }
    .map_err(|error| format!("build for {target}: {error}"))?;
    let messages = String::from_utf8_lossy(&messages);
    let mut programs = BTreeMap::new();
    for program in [DESKTOP_APP, CLI_APP] {
        let path = crate::e2e::executable_of(&messages, program)
            .map_err(|error| format!("build for {target}: {error}"))?;
        programs.insert(program, path);
    }
    Ok(programs)
}

/// Reads a file, with an error that names it as `shown`.
pub fn read(path: &Path, shown: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("cannot read {shown}: {error}"))
}

/// Writes a file, with an error that names it as `shown`.
pub fn write(path: &Path, bytes: &[u8], shown: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create the folder of {shown}: {error}"))?;
    }
    std::fs::write(path, bytes).map_err(|error| format!("cannot write {shown}: {error}"))
}

/// Replaces the paths of this machine in `text` with placeholders, so that a failure's message,
/// which becomes a public annotation, does not show them. A path is found as the build-path
/// search reads a file ([`paths::spans`]): in any case of its letters, with any separator, escaped
/// or percent-encoded, with or without its drive (`/d/…` of Git Bash), and with 8.3 short names
/// for its long components.
pub fn redact(text: &str, machine: &[(String, &str)]) -> String {
    let mut found: Vec<(std::ops::Range<usize>, &str)> = Vec::new();
    for (path, placeholder) in machine {
        if path.chars().count() < 4 {
            continue;
        }
        let Some(pattern) = paths::Pattern::of(path) else {
            continue;
        };
        found.extend(
            paths::spans(text, &pattern)
                .into_iter()
                .map(|span| (span, *placeholder)),
        );
    }
    // The longest first, so that a path inside another is replaced as part of it.
    found.sort_by_key(|(span, _)| (std::cmp::Reverse(span.len()), span.start));
    let mut chosen: Vec<(std::ops::Range<usize>, &str)> = Vec::new();
    for (span, placeholder) in found {
        let overlaps = chosen
            .iter()
            .any(|(other, _)| span.start < other.end && other.start < span.end);
        if !overlaps {
            chosen.push((span, placeholder));
        }
    }
    chosen.sort_by_key(|(span, _)| span.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0_usize;
    for (span, placeholder) in chosen {
        out.push_str(text.get(at..span.start).unwrap_or_default());
        out.push_str(placeholder);
        at = span.end;
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}

/// The paths of this machine and their placeholders, for [`redact`].
pub fn machine_paths() -> Vec<(String, &'static str)> {
    let mut found: Vec<(String, &'static str)> = Vec::new();
    let mut add = |path: Option<PathBuf>, placeholder: &'static str| {
        if let Some(path) = path.filter(|path| !path.as_os_str().is_empty()) {
            found.push((path.display().to_string(), placeholder));
        }
    };
    add(process::workspace_root().ok(), "<workspace>");
    add(
        std::env::var_os("RUNNER_TEMP").map(PathBuf::from),
        "<runner-temp>",
    );
    add(Some(std::env::temp_dir()), "<temp>");
    add(
        std::env::var_os("CARGO_HOME").map(PathBuf::from),
        "<cargo-home>",
    );
    add(std::env::home_dir(), "<home>");
    found
}

/// The last `count` non-empty lines of `text`.
pub fn tail(text: &str, count: usize) -> Vec<&str> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .collect();
    let skip = lines.len().saturating_sub(count);
    lines.into_iter().skip(skip).collect()
}

/// What a finished tool wrote.
#[derive(Debug)]
pub struct Output {
    pub stdout: String,
}

/// A command for [`run_tool`], with how it is shown.
pub struct Tool<'a> {
    /// The packaging step, as a failure names it.
    pub step: &'a str,
    pub command: Command,
}

impl<'a> Tool<'a> {
    pub fn new(step: &'a str, program: impl AsRef<OsStr>) -> Self {
        let mut command = Command::new(program);
        process::remove_variables(&mut command);
        command.stdin(Stdio::null());
        Self { step, command }
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.command.arg(arg);
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.command.args(args);
        self
    }

    pub fn current_dir(mut self, dir: &Path) -> Self {
        self.command.current_dir(dir);
        self
    }

    /// Runs the tool, shows what it printed, and fails unless it exits successfully. The failure
    /// names the step, the command and the last lines of its output, with this machine's paths
    /// replaced.
    pub fn run(self) -> Result<Output, String> {
        let Self { step, mut command } = self;
        let shown = render_command(&command);
        let machine = machine_paths();
        println!("{step}: {}", redact(&shown, &machine));
        let output = command.output().map_err(|error| {
            redact(
                &format!("{step}: could not start `{shown}`: {error}"),
                &machine,
            )
        })?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        {
            // What the tool printed is shown inside a region where no line is read as a workflow
            // command; the failure below is returned, and printed as an annotation, after it.
            let _commands_off = process::CommandsOff::start();
            for text in [&stdout, &stderr] {
                if !text.is_empty() {
                    println!("{}", text.trim_end());
                }
            }
        }
        if output.status.success() {
            return Ok(Output { stdout });
        }
        Err(redact(
            &failure(step, &shown, &output.status.to_string(), &stdout, &stderr),
            &machine,
        ))
    }
}

/// The message of a failed tool: the step, the command, its status, then the last lines of its
/// error output and of its standard output.
pub fn failure(step: &str, command: &str, status: &str, stdout: &str, stderr: &str) -> String {
    let mut message = format!("{step}: `{command}` failed ({status})");
    for (name, text) in [("error output", stderr), ("output", stdout)] {
        let lines = tail(text, TAIL_LINES);
        if lines.is_empty() {
            continue;
        }
        message.push_str(&format!("\nlast lines of its {name}:"));
        for line in lines {
            message.push_str("\n  ");
            message.push_str(line);
        }
    }
    message
}

/// A command as it would be typed, for messages.
fn render_command(command: &Command) -> String {
    let mut parts = vec![command.get_program().to_string_lossy().into_owned()];
    for arg in command.get_args() {
        let arg = arg.to_string_lossy();
        if arg.contains(' ') || arg.is_empty() {
            parts.push(format!("\"{arg}\""));
        } else {
            parts.push(arg.into_owned());
        }
    }
    parts.join(" ")
}

/// Searches `files` (a name and the bytes) for a path of this machine (SEC-089).
pub fn scan_for_paths<'a>(
    files: impl IntoIterator<Item = (String, &'a [u8])>,
) -> Result<bool, String> {
    let machine = paths::Machine::here()?;
    let search = paths::needles(&machine);
    paths::print_notes(&search);
    if search.needles.is_empty() {
        return Ok(false);
    }
    let mut found = Vec::new();
    for (name, bytes) in files {
        for (form, count) in paths::scan(bytes, &search) {
            // The form found is shown here, in the log; the error, which a workflow turns into
            // a public annotation, names only the file.
            println!("build-path search: {name} contains {form} ({count} times)");
            found.push(format!(
                "{name} contains a path of this machine ({count} times)"
            ));
        }
    }
    if found.is_empty() {
        Ok(true)
    } else {
        Err(redact(&paths::failure(&found), &machine_paths()))
    }
}

/// The outcome of a verification whose other checks have passed, given whether
/// [`scan_for_paths`] had anything to search for. With nothing to search for, the absence of a
/// path of this machine was not shown, so the verification has not run (SEC-089): the reason
/// names the artifact and what did pass, and the line `passed`, which claims no such path, is
/// printed only when the search ran.
pub fn path_search_outcome(searched: bool, artifact: &str, passed: &str) -> Ran {
    if searched {
        println!("{passed}");
        Ran::Passed
    } else {
        Ran::NotRun(format!(
            "{artifact}: the other checks passed, but there is no path of this machine to search \
             for"
        ))
    }
}

/// `package verify paths`: every file in the output directory, and every entry of every zip
/// archive there, holds no path of this machine (SEC-089). The disk image's contents are
/// searched by `package verify dmg`, which mounts it; the installer's by `package verify
/// installer`, which installs it.
fn verify_paths() -> Result<Ran, String> {
    let dir = repo::path(OUT_DIR)?;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, path) in artifacts(&dir)? {
        let bytes = read(&path, &name)?;
        if name.ends_with(".zip") {
            for (entry, contents) in
                zip::read(&bytes).map_err(|error| format!("{name}: {error}"))?
            {
                files.push((format!("{name}: {entry}"), contents));
            }
        }
        files.push((name, bytes));
    }
    if files.is_empty() {
        return Err(format!("{OUT_DIR} holds no artifact"));
    }
    let searched = scan_for_paths(
        files
            .iter()
            .map(|(name, bytes)| (name.clone(), bytes.as_slice())),
    )?;
    if !searched {
        return Ok(Ran::NotRun(String::from(
            "there is no path of this machine to search for",
        )));
    }
    println!(
        "{} files and archive entries in {OUT_DIR}: no path of this machine",
        files.len()
    );
    Ok(Ran::Passed)
}

/// The files of the output directory, by name, sorted. It must be flat.
pub fn artifacts(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("cannot read {OUT_DIR} ({error}); package something first"))?;
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {OUT_DIR}: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().is_file() {
            return Err(format!("{OUT_DIR}/{name} is not a file"));
        }
        found.push((name, entry.path()));
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{Names, failure, path_search_outcome, redact, tail, version_of};
    use crate::ci::Ran;
    use firecraft_testkit::covers;
    use serde_json::json;

    #[test]
    fn a_verification_with_nothing_to_search_for_has_not_run() {
        covers!("SEC-089");
        assert_eq!(
            path_search_outcome(true, "a.zip", "a.zip: fine"),
            Ran::Passed
        );
        assert_eq!(
            path_search_outcome(false, "a.zip", "a.zip: fine"),
            Ran::NotRun(String::from(
                "a.zip: the other checks passed, but there is no path of this machine to search \
                 for"
            ))
        );
    }

    #[test]
    fn names_every_artifact_by_the_version() {
        covers!("REL-010");
        let names = Names {
            version: String::from("0.0.1"),
        };
        assert_eq!(names.setup(), "FireCraft-0.0.1-windows-x64-setup.exe");
        assert_eq!(names.portable(), "FireCraft-0.0.1-windows-x64.zip");
        assert_eq!(names.dmg(), "FireCraft-0.0.1-macos-universal.dmg");
        assert_eq!(names.web(), "FireCraft-0.0.1-web.zip");
        assert_eq!(names.licenses(), "FireCraft-0.0.1-third-party-licenses.txt");
    }

    #[test]
    fn the_version_comes_from_the_desktop_app_and_must_be_plain() {
        covers!("REL-010");
        let metadata = |version: &str| {
            json!({ "packages": [
                { "name": "xtask", "version": "9.9.9" },
                { "name": "firecraft", "version": version },
            ] })
        };
        assert_eq!(
            version_of(&metadata("0.0.1"), "firecraft").unwrap(),
            "0.0.1"
        );
        for bad in ["0.0.1-beta", "1.2", "1..2", "a.b.c"] {
            assert!(version_of(&metadata(bad), "firecraft").is_err(), "{bad}");
        }
        assert!(version_of(&json!({}), "firecraft").is_err());
    }

    #[test]
    fn a_failure_names_the_step_the_command_and_its_last_lines_without_machine_paths() {
        covers!("REL-010", "SEC-089");
        let stderr: String = (1..=40).map(|n| format!("line {n}\n")).collect();
        let message = failure(
            "installer",
            r"D:\work\firecraft\ISCC.exe /Qp setup.iss",
            "exit code: 2",
            "",
            &stderr,
        );
        let machine = [(String::from(r"D:\work\firecraft"), "<workspace>")];
        let message = redact(&message, &machine);
        assert!(
            message.starts_with(
                "installer: `<workspace>\\ISCC.exe /Qp setup.iss` failed (exit code: 2)"
            ),
            "{message}"
        );
        assert!(message.contains("last lines of its error output:\n  line 16\n"));
        assert!(message.ends_with("  line 40"));
        assert!(!message.contains("line 15\n"));
        assert!(!message.contains("its output:"));
        // Every form a path is written in.
        assert_eq!(
            redact(
                "a D:/work/firecraft/x and D:\\\\work\\\\firecraft",
                &machine
            ),
            "a <workspace>/x and <workspace>"
        );
        // Whatever the case of its letters, as the build-path scan reports a path in lower case.
        assert_eq!(
            redact("d:\\work\\FIRECRAFT\\src and d:/Work/firecraft", &machine),
            "<workspace>\\src and <workspace>"
        );
        assert_eq!(tail("a\n\nb\n  \nc\n", 2), ["b", "c"]);
    }

    #[test]
    fn a_path_is_redacted_in_every_form_the_build_path_search_finds() {
        covers!("SEC-089");
        let machine = [
            (String::from(r"D:\a\firecraft\firecraft"), "<workspace>"),
            (String::from(r"C:\Users\Builder"), "<home>"),
        ];
        for (text, redacted) in [
            // Git Bash and MSYS, and WSL.
            ("/d/a/firecraft/firecraft/x", "<workspace>/x"),
            ("at /mnt/d/a/firecraft/firecraft/x", "at <workspace>/x"),
            // 8.3 short names.
            (r"D:\A\FIRECR~1\FIRECR~1\x", r"<workspace>\x"),
            (r"D:\a\firecr~2\firecraft\x", r"<workspace>\x"),
            // Percent-encoded, once and twice over.
            ("D%3A%5Ca%5Cfirecraft%5Cfirecraft%5Cx", "<workspace>%5Cx"),
            (
                "file:///D:%255Ca%255Cfirecraft%255Cfirecraft",
                "file:///<workspace>",
            ),
            (r"\\?\D:\a\firecraft\firecraft\x", r"\\?\<workspace>\x"),
            (
                r"C:\Users\Builder\.cargo and c:\USERS\builder",
                "<home>\\.cargo and <home>",
            ),
            // Another folder whose name only starts with the workspace's is not the path, and a
            // word in front of a path is no drive.
            (
                r"D:\a\firecraft\firecraft2\x",
                r"D:\a\firecraft\firecraft2\x",
            ),
            ("docs/a/firecraft/firecraft", "docs<workspace>"),
        ] {
            assert_eq!(redact(text, &machine), redacted, "{text}");
        }
        // The workspace's parent folder is no path of the machine that the search looks for.
        assert_eq!(
            redact("D%3A%5Ca%5Cfirecraft", &machine),
            "D%3A%5Ca%5Cfirecraft"
        );
        // Text around a path, also outside ASCII, is kept.
        assert_eq!(
            redact("é D:/a/firecraft/firecraft é", &machine),
            "é <workspace> é"
        );
    }
}
