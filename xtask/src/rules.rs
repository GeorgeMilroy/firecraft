//! `cargo xtask rules`: the requirements that are rules about the repository itself, which no
//! other check covers.
//!
//! | Module | Requirement | What it checks |
//! | --- | --- | --- |
//! | [`toolchain`] | ARC-003 | the pinned toolchain, `rust-version`, and what every crate inherits |
//! | [`dependencies`] | ARC-005, ARC-001 | where every dependency comes from, the policy in `deny.toml`, and the `Renderer:` fact above every external dependency |
//! | [`telemetry`] | PRD-005 | the telemetry crates `deny.toml` bans, and the egress allow list |
//! | [`guards`] | QA-011 | that every Observed register entry names its test or its recheck |
//! | [`gate`] | QA-042 | what `cargo xtask ci` runs before every push, with a fresh advisory database |
//! | [`test_runner`] | QA-070, QA-030 | the nextest configuration: no retry, the filters of the ordinary tests, no setup script |
//! | [`test_data`] | QA-071 | real e-mail addresses, project IDs and API keys in tracked files |
//! | [`derive_review`] | ARC-081 | the versions of the derive macros and of the `wasm_bindgen` attribute macro, and the serde and schemars attribute keys, whose generated code was reviewed (SEC-082); no `#[wasm_bindgen]` item in the product, and of the macros of `gpui-macros` only the reviewed ones |
//! | [`log_text`] | ARC-081, CON-135 | `Literal` and serde's traits implemented by hand where log text forbids it, and `Kept` outside the store's keeping module, auth's test support and the test kit |
//! | [`property_config`] | QA-074 | property tests configured by the test kit alone, no failure files |
//! | [`callers`] | ARC-039 | `Caller::Interface` named only by the interface, the apps' wiring and tests |
//! | [`cli_output`] | ARC-035 | what the CLI writes to standard error: only what the functions listed for it make of a value of their own types |
//! | [`web_storage`] | LOC-008 | no `localStorage`, `sessionStorage`, `document.cookie` or `eframe` persistence in the web build |
//! | [`web_keys`] | SEC-003 | `generateKey` and `importKey` of the web adapters and the web app called for keys that script cannot read |
//!
//! Each rule is a pure function over file contents, tested with fixtures, and has one test that
//! runs it on the repository: that test is the proof `cargo xtask trace` reads. `cargo xtask ci`
//! runs all of them in its `rules` row. Every problem is printed as `path:line: message [ID]`.

mod callers;
mod cli_output;
mod dependencies;
mod derive_review;
mod gate;
mod guards;
mod log_text;
mod property_config;
mod telemetry;
mod test_data;
mod test_runner;
pub mod toolchain;
mod web_keys;
mod web_storage;

use std::fmt;

use crate::repo;

/// A broken rule, with the file and line to fix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub requirement: &'static str,
    pub message: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: {} [{}]",
            self.file, self.line, self.message, self.requirement
        )
    }
}

/// Text from a file, made safe to print on a terminal: control characters are shown escaped.
pub fn printable(text: &str) -> String {
    text.chars().flat_map(char::escape_debug).collect()
}

/// A finding at `path:line` for `requirement`.
fn finding(
    path: &str,
    line: usize,
    requirement: &'static str,
    message: impl Into<String>,
) -> Finding {
    Finding {
        file: path.to_owned(),
        line,
        requirement,
        message: message.into(),
    }
}

/// The number, from 1, of the first line of `text` that contains `needle` outside a `#` comment,
/// or 1 when none does. The TOML files are read with the `toml` crate, which does not give lines;
/// this points the reader at the right place in the common case, and at the top of the file
/// otherwise.
fn line_of(text: &str, needle: &str) -> usize {
    text.lines()
        .position(|line| {
            line.split('#')
                .next()
                .is_some_and(|code| code.contains(needle))
        })
        .map_or(1, |index| index.saturating_add(1))
}

/// The line of the TOML key `key` written at the start of a line (`key =`, `key.sub =`, or
/// quoted), or [`line_of`] when there is none.
fn key_line(text: &str, key: &str) -> usize {
    let quoted = format!("\"{key}\"");
    text.lines()
        .position(|line| {
            let line = line.trim_start();
            [key, quoted.as_str()].into_iter().any(|form| {
                line.strip_prefix(form)
                    .is_some_and(|rest| rest.trim_start().starts_with(['=', '.']))
            })
        })
        .map_or_else(|| line_of(text, key), |index| index.saturating_add(1))
}

pub const ROOT_MANIFEST: &str = "Cargo.toml";

/// A manifest of the workspace, by its repository path.
#[derive(Clone, Debug)]
pub struct Manifest {
    /// `crates/model/Cargo.toml`, or `Cargo.toml` for the root.
    pub path: String,
    pub text: String,
}

impl Manifest {
    /// The directory the manifest is in, as repository path components: none for the root.
    fn dir(&self) -> Vec<&str> {
        let mut parts: Vec<&str> = self.path.split('/').collect();
        parts.pop();
        parts
    }
}

/// The members listed in `[workspace] members` of the root manifest. A glob is refused rather
/// than expanded, so that what is checked is exactly what the list names.
fn member_dirs(root: &str) -> Result<Vec<String>, String> {
    let table: toml::Table = root
        .parse()
        .map_err(|error| format!("{ROOT_MANIFEST} is not valid TOML: {error}"))?;
    let members = table
        .get("workspace")
        .and_then(|workspace| workspace.get("members"))
        .and_then(toml::Value::as_array)
        .ok_or_else(|| format!("{ROOT_MANIFEST} has no `[workspace] members` list"))?;
    members
        .iter()
        .map(|member| match member.as_str() {
            Some(dir) if !dir.contains(['*', '?', '[']) => Ok(dir.trim_end_matches('/').to_owned()),
            _ => Err(format!(
                "{ROOT_MANIFEST}: the member {member:?} is not a plain path; the rules read each \
                 member's manifest by the path the list gives"
            )),
        })
        .collect()
}

/// The root manifest and the manifest of every workspace member, read from the repository.
fn manifests() -> Result<(Manifest, Vec<Manifest>), String> {
    let root = Manifest {
        path: ROOT_MANIFEST.to_owned(),
        text: repo::read(ROOT_MANIFEST)?,
    };
    let mut members = Vec::new();
    for dir in member_dirs(&root.text)? {
        let path = format!("{dir}/Cargo.toml");
        let text = repo::read(&path)?;
        members.push(Manifest { path, text });
    }
    Ok((root, members))
}

/// Runs every rule on the repository and prints what it finds.
pub fn run() -> Result<(), String> {
    let mut findings = Vec::new();
    findings.extend(toolchain::run()?);
    findings.extend(dependencies::run()?);
    findings.extend(dependencies::run_renderer_facts()?);
    findings.extend(telemetry::run()?);
    findings.extend(guards::run()?);
    findings.extend(gate::run()?);
    findings.extend(test_data::run()?);
    findings.extend(test_runner::run()?);
    findings.extend(log_text::run()?);
    findings.extend(cli_output::run()?);
    findings.extend(derive_review::run()?);
    findings.extend(property_config::run()?);
    findings.extend(callers::run()?);
    findings.extend(web_storage::run()?);
    findings.extend(web_keys::run()?);
    if findings.is_empty() {
        println!(
            "rules: the repository follows ARC-001, ARC-003, ARC-005, ARC-035, ARC-039, ARC-081, \
             CON-135, LOC-008, PRD-005, QA-011, QA-030, QA-042, QA-070, QA-071, QA-074 and SEC-003"
        );
        return Ok(());
    }
    for found in &findings {
        eprintln!("{found}");
    }
    Err(format!(
        "rules: {} problem(s); see the rules in xtask/src/rules.rs",
        findings.len()
    ))
}

/// The `failure files` row of `cargo xtask ci`: the QA-074 check for proptest failure files
/// alone, which the row runs after the tests, so that a failure file a test wrote during the same
/// run is reported by it.
pub fn run_failure_files() -> Result<(), String> {
    let findings = property_config::run_failure_files()?;
    if findings.is_empty() {
        println!("failure files: the tests left no proptest failure file (QA-074)");
        return Ok(());
    }
    for found in &findings {
        eprintln!("{found}");
    }
    Err(format!(
        "failure files: {} proptest failure file(s) in the working tree",
        findings.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::line_of;
    use firecraft_testkit::covers;

    #[test]
    fn a_line_is_found_outside_comments_only() {
        covers!("ARC-003", "ARC-005");
        let text = "# channel = \"x\"\n[toolchain]\nchannel = \"1.100.1\"\n";
        assert_eq!(line_of(text, "channel"), 3);
        assert_eq!(line_of(text, "missing"), 1);
    }
}
