//! `cargo xtask package <what>`: the release artifacts of REL-010, built and checked in Rust so
//! that each step of packaging is one command that runs on any machine of its system. No workflow
//! runs them today, and no release is made until the owner has decided how releases are built
//! (ADR-0020, SEC-084).
//!
//! | Command | Writes to `target/package/out/` |
//! | --- | --- |
//! | `package licenses` | `FireCraft-<version>-third-party-licenses.txt` ([`third_party`]) |
//! | `package windows` | `FireCraft-<version>-windows-x64.zip` and `…-windows-x64-setup.exe` ([`windows`]) |
//! | `package macos` | `FireCraft-<version>-macos-universal.dmg` ([`macos`]) |
//! | `package web` | `FireCraft-<version>-web.zip` ([`web`]) |
//! | `package sums` | `SHA256SUMS` over every other file there ([`sums`]) |
//!
//! `package hosting --origin <https://host> [--archive <file>]` writes the files of a deployment of
//! the web app for that origin into `target/package/work/hosting/` ([`hosting`]): the site, its
//! `firebase.json` and `canonical-origin.txt`. It is not an artifact and deploys nothing.
//!
//! `package digests <web|windows|macos>` records the SHA-256 of what one packaging job uploads as
//! that job's output, and `package verify digests` compares the files a release run downloaded with
//! those outputs ([`digests`]). There is no such job today; the commands are kept for the way of
//! building releases that is still to be decided.
//!
//! `package verify <portable|installer|dmg|web|sums|paths>` checks what was written: it unpacks or
//! installs each artifact, runs the app's self-test and the CLI from it, and searches every file
//! for a path of the build machine (SEC-089). `package verify mac-app` starts the app from the
//! disk image and drives its window, menu bar and shortcuts as a Mac user would ([`mac_app`],
//! UX-007). `licenses` comes first: every other artifact
//! carries the bundle, with `LICENSE-MIT`, `LICENSE-APACHE` and `NOTICE`.
//!
//! The desktop apps are built for release exactly as the `build paths` row of `cargo xtask ci`
//! builds them, through [`crate::paths::build_programs`] (the release profile, `--locked`, the
//! build paths remapped and trimmed from C code and, for Windows, the C runtime linked in), for an
//! explicit target, both apps
//! in one build, so that the features they are compiled with are the ones `cargo xtask licenses`
//! resolves.
//!
//! Every failure names the step, the command and the last lines of its output, with the paths of
//! this machine replaced by placeholders, so that the message can be shown to others.

pub mod digests;
mod hosting;
mod mac_app;
mod macho;
mod macos;
mod notes;
mod sums;
pub mod third_party;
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
/// Every program a release ships, in every desktop artifact: the packages, whose binaries have
/// the same names. The `build paths` row searches each of them (SEC-089), and each is built by
/// [`paths::build_programs`].
pub const PROGRAMS: &[&str] = &[DESKTOP_APP, CLI_APP];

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
        ["hosting", rest @ ..] => hosting::run(&names()?, rest).map(|()| Ran::Passed),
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
            "usage: cargo xtask package <licenses|windows|macos|web [--origin <https://host>]|\
             hosting --origin <https://host> [--archive <file>]|sums|digests \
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

/// Builds the desktop app and the CLI for release for `target`, as the `build paths` row does
/// ([`paths::build_programs`]), with `env` added, and returns the binaries by package.
pub fn build_desktop(
    target: &str,
    env: &[(&str, &OsStr)],
) -> Result<BTreeMap<&'static str, PathBuf>, String> {
    paths::build_programs(Some(target), env)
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

    pub fn env(mut self, name: &str, value: &str) -> Self {
        self.command.env(name, value);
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
        for text in [&stdout, &stderr] {
            if !text.is_empty() {
                println!("{}", text.trim_end());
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

/// The variable through which the packaged app's self-test is asked to check the store and the
/// keychain too (QA-054; `apps/firecraft/src/system_check.rs`), and its one value that asks.
pub const SELF_TEST_SYSTEM: (&str, &str) = ("FIRECRAFT_SELF_TEST_SYSTEM", "store-and-keychain");

/// Whether this is a runner of GitHub Actions: a machine made for one job, whose keychain and
/// windows are nobody's. There is none today (ADR-0020), so what asks for one does not happen by
/// itself anywhere; it is kept because it is what keeps those checks off a developer's machine.
pub fn on_a_runner() -> bool {
    std::env::var_os("GITHUB_ACTIONS").is_some_and(|value| value == "true")
}

/// The variable to give the self-test of an artifact: [`SELF_TEST_SYSTEM`] on a runner of
/// continuous integration, nothing elsewhere. The store check writes in the temporary folder and
/// the keychain check writes, reads and deletes an item of its own, but the keychain is still the
/// machine's, and a developer's machine holds the user's own item of an installed FireCraft
/// beside it; so, as with `cargo xtask keychain`, only a fresh runner is asked.
pub const fn self_test_variables(on_a_runner: bool) -> Option<(&'static str, &'static str)> {
    if on_a_runner {
        Some(SELF_TEST_SYSTEM)
    } else {
        None
    }
}

/// The verdict of a self-test that read a frame of the app back from the graphics adapter, which
/// PRD-002 and QA-054 ask for (`apps/firecraft/src/self_test.rs`).
const READ_BACK: &str = "app_frame_read_back";

/// Runs the app's self-test from `program` in `dir`, as the step `step`: the renderer, the test
/// kit's absence and a loopback request everywhere, and on a runner the store and the keychain
/// as well. The exit code alone is not enough: the app's log has to say that a frame was read back.
pub fn self_test(step: &str, program: impl AsRef<OsStr>, dir: &Path) -> Result<(), String> {
    let on_a_runner = on_a_runner();
    let scratch = fresh_work_dir("self-test-log")?;
    let mut tool = Tool::new(step, program).arg("--self-test").current_dir(dir);
    if let Some((name, value)) = self_test_variables(on_a_runner) {
        tool = tool.env(name, value);
    }
    // The app logs below the folder that these variables name (LOC-005). On a Mac the keychain of
    // the user's login is found through HOME too, so a runner, where it is asked for, keeps its own.
    let own_home = (cfg!(target_os = "macos") && on_a_runner)
        .then(std::env::home_dir)
        .flatten();
    if own_home.is_none() {
        tool.command
            .env("LOCALAPPDATA", &scratch)
            .env("HOME", &scratch)
            .env("XDG_STATE_HOME", &scratch);
    }
    let base = own_home.as_deref().unwrap_or(&scratch);
    let log = if cfg!(target_os = "macos") {
        base.join("Library").join("Logs").join("FireCraft")
    } else {
        base.join("FireCraft").join("logs")
    }
    .join("firecraft.log");
    let before = std::fs::read(&log).unwrap_or_default();
    tool.run()?;
    let after = std::fs::read(&log)
        .map_err(|error| format!("{step}: the app's log cannot be read: {error}"))?;
    check_read_back(step, &before, &after)
}

/// Fails unless what the app added to its log, which held `before` and holds `after`, ends with
/// the verdict that a frame was read back. A log that does not go on from `before` was begun anew.
fn check_read_back(step: &str, before: &[u8], after: &[u8]) -> Result<(), String> {
    let added = String::from_utf8_lossy(after.strip_prefix(before).unwrap_or(after));
    let verdict = added
        .lines()
        .rev()
        .find(|line| line.contains(" self-test finished "));
    match verdict {
        Some(line) if line.trim_end().ends_with(&format!(" result={READ_BACK}")) => Ok(()),
        Some(line) => Err(format!(
            "{step}: the self-test read no frame of the app back (PRD-002, QA-054): `{}`",
            line.trim_end()
        )),
        None => Err(format!(
            "{step}: the app logged no verdict of its self-test"
        )),
    }
}

/// What the self-test of an artifact checked, for the report of a verify step.
pub fn self_test_scope() -> &'static str {
    if on_a_runner() {
        "the self-test passed (a frame of the app read back from the renderer, no test kit, a \
         loopback request, a store in a temporary folder and a keychain round trip on the self-test's own item)"
    } else {
        "the self-test passed (a frame of the app read back from the renderer, no test kit, a \
         loopback request; the store and the keychain are checked only on a runner)"
    }
}

/// The lines `firecraft-cli --version` prints from a release build: the program with its
/// version, the commit, the build date and the platform.
pub const CLI_VERSION_LINES: usize = 4;

/// Fails unless `stdout`, what a packaged CLI printed for `--version`, starts with the program's
/// name and `version` and holds no more than its [`CLI_VERSION_LINES`] lines. A build with the
/// test kit's routing compiled in prints one more line to say so, and such a build is never
/// packaged (ARC-091). The lines are counted, so the check does not depend on the language the
/// CLI answered in.
pub fn check_cli_version(step: &str, stdout: &str, version: &str) -> Result<(), String> {
    let expected = format!("{CLI_APP} {version}");
    let mut lines = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    if lines.next() != Some(expected.as_str()) {
        return Err(format!(
            "{step}: `{CLI_APP} --version` does not start with `{expected}`"
        ));
    }
    if let Some(extra) = lines.nth(CLI_VERSION_LINES - 1) {
        return Err(format!(
            "{step}: `{CLI_APP} --version` prints more than its {CLI_VERSION_LINES} lines, as a \
             build with test routing compiled in does (ARC-091): `{extra}`"
        ));
    }
    Ok(())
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
            // The form found is shown here, on this machine's terminal; the error, which may
            // be shown to others, names only the file.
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
    use super::{
        Names, READ_BACK, SELF_TEST_SYSTEM, check_cli_version, check_read_back, failure,
        path_search_outcome, redact, self_test_variables, tail, version_of,
    };
    use crate::ci::Ran;
    use firecraft_testkit::covers;
    use serde_json::json;

    /// ARC-091: a packaged CLI whose `--version` holds a fifth line, which a build with test
    /// routing compiled in prints, is refused, in whatever language that line is; the four lines
    /// of a release build pass, and so does a first line that is alone.
    #[test]
    fn a_cli_that_reports_test_routing_is_not_packaged() {
        covers!("ARC-091");
        let release = "firecraft-cli 1.2.3\nCommit: abc\nBuilt: 2026-12-21\nPlatform: desktop\n";
        assert_eq!(check_cli_version("verify", release, "1.2.3"), Ok(()));
        assert_eq!(
            check_cli_version("verify", "firecraft-cli 1.2.3\r\n", "1.2.3"),
            Ok(())
        );
        for extra in [
            "Test routing: compiled in (not a release build)",
            "Testrouting: ja",
        ] {
            let error =
                check_cli_version("verify", &format!("{release}{extra}\n"), "1.2.3").unwrap_err();
            assert!(error.starts_with("verify: "), "{error}");
            assert!(error.contains("ARC-091"), "{error}");
            assert!(error.contains(extra), "{error}");
        }
        // A blank line is not a line of the answer.
        assert_eq!(
            check_cli_version("verify", &format!("{release}\n\n"), "1.2.3"),
            Ok(())
        );
        let other = check_cli_version("verify", release, "1.2.4").unwrap_err();
        assert!(
            other.contains("does not start with `firecraft-cli 1.2.4`"),
            "{other}"
        );
    }

    /// PRD-002, QA-054: an artifact whose self-test looked at no frame is not verified, whatever
    /// its exit code, and an earlier run's verdict does not stand in for this one's.
    #[test]
    fn an_artifact_is_verified_only_by_a_frame_that_was_read_back() {
        covers!("PRD-002", "QA-054");
        let line = |result: &str| {
            format!("2026-12-23T10:00:00Z INFO self-test finished frames=6 result={result}\n")
        };
        let read_back = line(READ_BACK);
        let check = |before: &str, after: &str| {
            check_read_back("verify", before.as_bytes(), after.as_bytes())
        };
        assert_eq!(check("", &read_back), Ok(()));
        assert_eq!(check("", &format!("{read_back}INFO closed\r\n")), Ok(()));
        let error = check("", &line("app_frame_drawn")).unwrap_err();
        assert!(error.starts_with("verify: "), "{error}");
        assert!(error.contains("result=app_frame_drawn"), "{error}");
        // Only what this run added counts, unless the log was begun anew.
        for added in ["", "INFO started\n"] {
            let error = check(&read_back, &format!("{read_back}{added}")).unwrap_err();
            assert!(error.contains("no verdict"), "{error}");
        }
        assert!(
            check(
                &read_back,
                &format!("{read_back}{}", line("app_frame_drawn"))
            )
            .is_err()
        );
        assert_eq!(check("an older log\n", &read_back), Ok(()));
        // The word is the app's own, and its only one with the exit code of a pass.
        let app = crate::repo::read("apps/firecraft/src/self_test.rs").unwrap();
        assert!(app.contains(&format!("Self::Passed => text!(\"{READ_BACK}\")")));
        assert!(app.contains("Self::Passed => 0,"));
    }

    /// QA-054: the self-test of an artifact checks the store and the keychain only on a runner
    /// of continuous integration; on a developer's machine the variable is never given, so the
    /// app never touches that machine's keychain. The name and value are the app's own.
    #[test]
    fn the_store_and_keychain_checks_are_asked_for_on_a_runner_only() {
        covers!("QA-054");
        assert_eq!(self_test_variables(false), None);
        assert_eq!(self_test_variables(true), Some(SELF_TEST_SYSTEM));
        let app = crate::repo::read("apps/firecraft/src/system_check.rs").unwrap();
        assert!(app.contains(&format!(
            "pub const ASK: &str = \"{}\";",
            SELF_TEST_SYSTEM.0
        )));
        assert!(app.contains(&format!(
            "pub const ASKED: &str = \"{}\";",
            SELF_TEST_SYSTEM.1
        )));
    }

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
