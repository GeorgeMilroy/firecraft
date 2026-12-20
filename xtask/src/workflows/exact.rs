//! Rule 13 of `cargo xtask workflows`: the files hold exactly what the tables of
//! [`super`] list, and nothing else. These files are small and change rarely, so they are held to
//! allow-lists of what is there today rather than to lists of what is refused: a new job, key,
//! action, condition, variable or script, or a changed one, fails until the table changes in the
//! same commit, where the owner's review sees it.
//!
//! The rules 1 to 12 of [`super::check_workflow`] and [`super::check_action`] say what any
//! workflow or action must and must not do; this rule says what these ones are.

use std::collections::BTreeMap;

use sha2::{Digest as _, Sha256};

use super::{
    ACTION_KEYS, CHECKS_MATRIX, CONDITIONS, CONTENTS_WRITE_GH_LINES, Condition, ENV, Finding, JOBS,
    NEXTEST_PROFILE_KEYS, NEXTEST_TOP_KEYS, PACKAGE_JOBS, Pin, RELEASE_DIGEST_CHECKS,
    RELEASE_DOWNLOADS, RELEASE_UPLOADS, SCRIPTS, STEP_EXTRA_KEYS, STEP_KEYS, TOP_KEYS, USES,
    WORKFLOWS_DIR, jobs, starts_cargo, steps,
};
use crate::package::digests::{self, Job};
use crate::yaml::{self, Node, printable};

/// The findings of one file.
struct Exact<'a> {
    /// The file as the tables name it: `release.yml`, or an action's path.
    name: &'a str,
    display: String,
    findings: Vec<Finding>,
}

impl Exact<'_> {
    fn add(&mut self, line: usize, requirement: &'static str, message: impl Into<String>) {
        self.findings.push(Finding {
            file: self.display.clone(),
            line,
            requirement,
            message: message.into(),
        });
    }
}

/// A script as it is compared and hashed: each line without the spaces at its end, without the
/// empty lines at its end, joined by `\n`.
pub fn normalize(script: &str) -> String {
    let mut lines: Vec<&str> = script.lines().map(str::trim_end).collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// The SHA-256 of a script, normalized, in lower-case hex.
pub fn digest(script: &str) -> String {
    Sha256::digest(normalize(script).as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether `script` is what `pin` holds.
fn matches(pin: &Pin, script: &str) -> bool {
    match pin {
        Pin::Text(text) => normalize(script) == normalize(text),
        Pin::Sha256(hash) => digest(script) == *hash,
    }
}

/// The name of a step, or the empty text.
fn step_name(step: &Node) -> &str {
    step.get("name").and_then(Node::text).unwrap_or_default()
}

/// The action a `uses:` names, without its reference: `actions/checkout`, or a local path.
fn action_of(uses: &str) -> &str {
    uses.split_once('@').map_or(uses, |(action, _)| action)
}

/// Whether a step uses `action` (without its reference).
fn uses(step: &Node, action: &str) -> bool {
    step.get("uses")
        .and_then(Node::text)
        .is_some_and(|text| action_of(text) == action)
}

/// Checks a workflow file against the tables. `name` is its file name.
pub fn check_workflow(name: &str, text: &str) -> Vec<Finding> {
    let mut exact = Exact {
        name,
        display: format!("{WORKFLOWS_DIR}/{name}"),
        findings: Vec::new(),
    };
    // A file that does not parse is reported by rules 1 to 12.
    let Ok(root) = yaml::parse(text) else {
        return exact.findings;
    };
    for (key, _) in root.entries() {
        if !TOP_KEYS.contains(&key.text.as_str()) {
            exact.add(
                key.line,
                "SEC-083",
                format!(
                    "the top-level key `{}` is not on TOP_KEYS in xtask/src/workflows.rs (a \
                     workflow-wide `env` or `defaults` changes what every script runs)",
                    printable(&key.text)
                ),
            );
        }
    }
    check_env(&mut exact, &root);
    let mut seen: Vec<(String, String)> = Vec::new();
    for (id, job) in jobs(&root) {
        check_job(&mut exact, &id.text, id.line, job, &mut seen);
    }
    check_pins_present(&mut exact, &seen);
    match name {
        "checks.yml" => check_matrix(&mut exact, &root),
        "package.yml" => check_package(&mut exact, &root),
        "release.yml" => check_release(&mut exact, &root),
        _ => {}
    }
    exact.findings
}

/// Checks a composite action against the tables. `display` is its path from the repository root.
pub fn check_action(display: &str, text: &str) -> Vec<Finding> {
    let mut exact = Exact {
        name: display,
        display: display.to_owned(),
        findings: Vec::new(),
    };
    let Ok(root) = yaml::parse(text) else {
        return exact.findings;
    };
    for (key, value) in root.entries() {
        if !ACTION_KEYS.contains(&key.text.as_str()) {
            exact.add(
                key.line,
                "SEC-083",
                format!(
                    "the key `{}` is not on ACTION_KEYS in xtask/src/workflows.rs",
                    printable(&key.text)
                ),
            );
        }
        if key.text == "runs" {
            for (inner, _) in value.entries() {
                if !matches!(inner.text.as_str(), "using" | "steps") {
                    exact.add(
                        inner.line,
                        "SEC-083",
                        format!(
                            "`runs.{}` is refused: a composite action has `using` and `steps` \
                             only",
                            printable(&inner.text)
                        ),
                    );
                }
            }
        }
    }
    let mut seen: Vec<(String, String)> = Vec::new();
    let steps = root
        .get("runs")
        .and_then(|runs| runs.get("steps"))
        .map(Node::items)
        .unwrap_or_default();
    for step in steps {
        check_step(&mut exact, "", step, &mut seen);
    }
    check_pins_present(&mut exact, &seen);
    exact.findings
}

/// The keys of a job, its condition, its `uses:` and its steps.
fn check_job(
    exact: &mut Exact<'_>,
    id: &str,
    line: usize,
    job: &Node,
    seen: &mut Vec<(String, String)>,
) {
    let Some((_, _, keys)) = JOBS
        .iter()
        .find(|(file, job_id, _)| *file == exact.name && *job_id == id)
    else {
        exact.add(
            line,
            "QA-094",
            format!(
                "the job `{}` is not on JOBS in xtask/src/workflows.rs; a new job is added there, \
                 with its keys, in a reviewed change",
                printable(id)
            ),
        );
        return;
    };
    for (key, _) in job.entries() {
        if keys.contains(&key.text.as_str()) {
            continue;
        }
        let why = match key.text.as_str() {
            "if" => " (a condition can skip the job, and a job that needs it is skipped too)",
            "needs" => " (a job it needs can skip it)",
            "container" | "services" => {
                " (an image that is not pinned by a commit runs the job's steps or beside them)"
            }
            "continue-on-error" => " (a failure must fail the run)",
            "defaults" | "env" => " (it changes what the job's scripts run)",
            _ => "",
        };
        exact.add(
            key.line,
            "QA-094",
            format!(
                "the job `{}` may not have `{}`: JOBS in xtask/src/workflows.rs lists its keys{why}",
                printable(id),
                printable(&key.text)
            ),
        );
    }
    if let Some(condition) = job.get("if") {
        check_condition(exact, id, None, condition);
    }
    if let Some(uses) = job.get("uses") {
        check_uses(exact, uses, job.get("with"));
    }
    check_env(exact, job);
    for step in steps(job) {
        check_step(exact, id, step, seen);
    }
}

/// The keys, condition, action, variables and script of a step.
fn check_step(exact: &mut Exact<'_>, job: &str, step: &Node, seen: &mut Vec<(String, String)>) {
    let name = step_name(step);
    for (key, _) in step.entries() {
        let extra = STEP_EXTRA_KEYS
            .iter()
            .any(|(file, at_job, at_step, allowed)| {
                *file == exact.name && *at_job == job && *at_step == name && *allowed == key.text
            });
        if !extra && !STEP_KEYS.contains(&key.text.as_str()) {
            exact.add(
                key.line,
                "QA-094",
                format!(
                    "a step may not have `{}`: STEP_KEYS in xtask/src/workflows.rs lists what a \
                     step may have",
                    printable(&key.text)
                ),
            );
        }
    }
    if let Some(condition) = step.get("if") {
        check_condition(exact, job, Some(step), condition);
    }
    if let Some(uses) = step.get("uses") {
        check_uses(exact, uses, step.get("with"));
    }
    check_env(exact, step);
    let Some(script) = step.get("run") else {
        return;
    };
    if step.get("shell").and_then(Node::plain) != Some("bash") {
        exact.add(
            script.line,
            "QA-094",
            "every script states `shell: bash`, the shell its pinned text is written for",
        );
    }
    // The scripts of checks.yml are held, line for line, to CHECKS_SCRIPTS (rule 9).
    if exact.name == "checks.yml" {
        return;
    }
    let Some(text) = script.text() else {
        return;
    };
    let name = step_name(step);
    if seen
        .iter()
        .any(|(seen_job, seen_step)| seen_job == job && seen_step == name)
    {
        exact.add(
            step.line,
            "QA-094",
            format!(
                "two scripts of the job `{}` are named `{}`; each script is pinned by its job and \
                 its step's name",
                printable(job),
                printable(name)
            ),
        );
    }
    seen.push((job.to_owned(), name.to_owned()));
    let pinned = SCRIPTS
        .iter()
        .find(|entry| entry.file == exact.name && entry.job == job && entry.step == name);
    match pinned {
        None => exact.add(
            script.line,
            "QA-094",
            format!(
                "the script of the step `{}` is not on SCRIPTS in xtask/src/workflows.rs: every \
                 script is pinned there by its text or its SHA-256 (`cargo xtask workflows \
                 --print-digests` prints the table)",
                printable(name)
            ),
        ),
        Some(entry) if !matches(&entry.pin, text) => exact.add(
            script.line,
            "QA-094",
            format!(
                "the script of the step `{}` is not the one SCRIPTS in xtask/src/workflows.rs pins \
                 (its SHA-256 is now {}): a changed script changes that table in the same commit, \
                 so that the change is seen in review",
                printable(name),
                digest(text)
            ),
        ),
        Some(_) => {}
    }
}

/// Every script SCRIPTS pins for this file is there.
fn check_pins_present(exact: &mut Exact<'_>, seen: &[(String, String)]) {
    let file = exact.name;
    for entry in SCRIPTS.iter().filter(|entry| entry.file == file) {
        let present = seen
            .iter()
            .any(|(job, step)| job == entry.job && step == entry.step);
        if !present {
            exact.add(
                1,
                "QA-094",
                format!(
                    "the step `{}`{} that SCRIPTS in xtask/src/workflows.rs pins is missing",
                    entry.step,
                    if entry.job.is_empty() {
                        String::new()
                    } else {
                        format!(" of the job `{}`", entry.job)
                    }
                ),
            );
        }
    }
}

/// An `if:` is one of CONDITIONS, at its place.
fn check_condition(exact: &mut Exact<'_>, job: &str, step: Option<&Node>, condition: &Node) {
    let text = condition.text().unwrap_or_default();
    let allowed = CONDITIONS.iter().any(|(file, at_job, place, allowed)| {
        let here = match (place, step) {
            (Condition::Job, None) => true,
            (Condition::Upload, Some(step)) => uses(step, "actions/upload-artifact"),
            (Condition::Step(name), Some(step)) => step_name(step) == *name,
            _ => false,
        };
        *file == exact.name
            && *at_job == job
            && here
            && (*allowed == text || format!("${{{{ {allowed} }}}}") == text)
    });
    if !allowed {
        exact.add(
            condition.line,
            "QA-094",
            format!(
                "the condition `if: {}` is not on CONDITIONS in xtask/src/workflows.rs: a \
                 condition can skip a check or let a step run where it must not, so each one \
                 that exists for a reason is listed with its place",
                printable(text)
            ),
        );
    }
}

/// A `uses:` names an action of USES for this file, with only the inputs listed for it.
fn check_uses(exact: &mut Exact<'_>, uses: &Node, with: Option<&Node>) {
    let text = uses.text().unwrap_or_default();
    let action = action_of(text);
    let Some((_, _, inputs)) = USES
        .iter()
        .find(|(file, allowed, _)| *file == exact.name && *allowed == action)
    else {
        exact.add(
            uses.line,
            "SEC-083",
            format!(
                "`uses: {}` is not on USES in xtask/src/workflows.rs for this file: an action \
                 runs code that no script list here can see",
                printable(text)
            ),
        );
        return;
    };
    for (key, _) in with.map(Node::entries).unwrap_or_default() {
        if inputs.contains(&key.text.as_str()) {
            continue;
        }
        let why = match key.text.as_str() {
            "overwrite" => " (it deletes an artifact of the same name, whichever job uploaded it)",
            "pattern" | "merge-multiple" => {
                " (an artifact is downloaded by its exact name, which says which job built it)"
            }
            _ => "",
        };
        exact.add(
            key.line,
            "SEC-084",
            format!(
                "`{}` may not be given to `{}` here: USES in xtask/src/workflows.rs lists its \
                 inputs{why}",
                printable(&key.text),
                printable(action)
            ),
        );
    }
}

/// The variables of an `env:` are on ENV for this file. `checks.yml` has CHECKS_ENV (rule 9).
fn check_env(exact: &mut Exact<'_>, at: &Node) {
    if exact.name == "checks.yml" {
        return;
    }
    let Some(env) = at.get("env") else {
        return;
    };
    let allowed = ENV
        .iter()
        .find(|(file, _)| *file == exact.name)
        .map(|(_, names)| *names)
        .unwrap_or_default();
    for (name, _) in env.entries() {
        if !allowed.contains(&name.text.as_str()) {
            exact.add(
                name.line,
                "SEC-083",
                format!(
                    "the variable `{}` is not on ENV in xtask/src/workflows.rs for this file: a \
                     variable can change what a script runs (`CARGO_ALIAS_XTASK`, \
                     `RUSTC_WRAPPER` and many more)",
                    printable(&name.text)
                ),
            );
        }
    }
}

/// `checks.yml`: the matrix of the gate is exactly the three images, with nothing that adds or
/// takes away a combination.
fn check_matrix(exact: &mut Exact<'_>, root: &Node) {
    for (id, job) in jobs(root) {
        let Some(strategy) = job.get("strategy") else {
            continue;
        };
        let fail_fast = strategy.get("fail-fast").and_then(Node::plain);
        let matrix = strategy.get("matrix");
        let os = matrix
            .and_then(|matrix| matrix.get("os"))
            .and_then(Node::scalar_list);
        let only_os = matrix.is_some_and(|matrix| matrix.entries().len() == 1);
        if strategy.entries().len() != 2
            || fail_fast != Some("false")
            || !only_os
            || os.as_deref() != Some(CHECKS_MATRIX)
        {
            exact.add(
                strategy.line,
                "QA-091",
                format!(
                    "the strategy of `{}` must be exactly `fail-fast: false` and `matrix: {{ os: \
                     [{}] }}`: an `exclude`, `include` or other key could drop a system, which \
                     would then report nothing",
                    printable(&id.text),
                    CHECKS_MATRIX.join(", ")
                ),
            );
        }
    }
}

/// The `with:` value of a step, as text.
fn with_text<'a>(step: &'a Node, key: &str) -> Option<&'a str> {
    step.get("with")
        .and_then(|with| with.get(key))
        .and_then(Node::text)
}

/// The position of the first step of `job` whose script is `command`.
fn position_of<'a>(job: &'a Node, command: &str) -> Option<(usize, &'a Node)> {
    steps(job).iter().enumerate().find(|(_, step)| {
        step.get("run")
            .and_then(Node::text)
            .is_some_and(|script| normalize(script) == command)
    })
}

/// `package.yml` (rule 12): each job runs every verify step of PACKAGE_JOBS, none conditional,
/// then records its digests in the step right before its one upload, under its own artifact
/// name, and passes them on as outputs of the job and of the workflow.
fn check_package(exact: &mut Exact<'_>, root: &Node) {
    let workflow_outputs = root
        .get("on")
        .and_then(|on| on.get("workflow_call"))
        .and_then(|call| call.get("outputs"));
    let mut expected_outputs: BTreeMap<String, String> = BTreeMap::new();
    for (id, verify) in PACKAGE_JOBS {
        let Some(job_kind) = Job::from_id(id) else {
            exact.add(
                1,
                "SEC-084",
                format!("PACKAGE_JOBS names no packaging job `{id}`"),
            );
            continue;
        };
        expected_outputs.insert(
            format!("{id}-sha256"),
            format!("${{{{ jobs.{id}.outputs.{} }}}}", digests::OUTPUT),
        );
        let Some((key, job)) = jobs(root).iter().find(|(key, _)| key.text == *id) else {
            exact.add(1, "SEC-084", format!("the packaging job `{id}` is missing"));
            continue;
        };
        let uploads: Vec<(usize, &Node)> = steps(job)
            .iter()
            .enumerate()
            .filter(|(_, step)| uses(step, "actions/upload-artifact"))
            .collect();
        let [(upload_at, upload)] = uploads.as_slice() else {
            exact.add(
                key.line,
                "SEC-084",
                format!("the job `{id}` must have exactly one upload"),
            );
            continue;
        };
        let artifact = job_kind.artifact();
        if with_text(upload, "name") != Some(artifact.as_str()) {
            exact.add(
                upload.line,
                "SEC-084",
                format!(
                    "the job `{id}` uploads under the name `{artifact}` only: the release \
                     downloads each artifact by the name of the job that built it"
                ),
            );
        }
        for command in *verify {
            match position_of(job, command) {
                None => exact.add(
                    key.line,
                    "SEC-084",
                    format!("the job `{id}` does not run `{command}` before it uploads"),
                ),
                Some((at, step)) => {
                    if let Some(condition) = step.key("if") {
                        exact.add(
                            condition.line,
                            "SEC-084",
                            format!("`{command}` may not have an `if:`, which could skip it"),
                        );
                    }
                    if at > *upload_at {
                        exact.add(
                            step.line,
                            "SEC-084",
                            format!("`{command}` runs after the upload, which it must precede"),
                        );
                    }
                }
            }
        }
        let record = format!("cargo xtask package digests {id}");
        let recorded = upload_at
            .checked_sub(1)
            .and_then(|before| steps(job).get(before))
            .filter(|step| {
                step.get("run")
                    .and_then(Node::text)
                    .is_some_and(|script| normalize(script) == record)
                    && step.get("id").and_then(Node::text) == Some("digests")
                    && step.get("if").is_none()
            });
        if recorded.is_none() {
            exact.add(
                upload.line,
                "SEC-084",
                format!(
                    "the step right before the upload must be `{record}` with `id: digests` and \
                     no `if:`, so that what is uploaded is what the job's outputs record"
                ),
            );
        }
        let output = job.get("outputs");
        let expected = format!("${{{{ steps.digests.outputs.{} }}}}", digests::OUTPUT);
        let exact_outputs = output.is_some_and(|output| {
            output.entries().len() == 1
                && output.get(digests::OUTPUT).and_then(Node::text) == Some(expected.as_str())
        });
        if !exact_outputs {
            exact.add(
                output.map_or(key.line, |output| output.line),
                "SEC-084",
                format!(
                    "the job `{id}` must have exactly the output `{}: {expected}`",
                    digests::OUTPUT
                ),
            );
        }
    }
    let given: BTreeMap<String, String> = workflow_outputs
        .map(Node::entries)
        .unwrap_or_default()
        .iter()
        .map(|(key, value)| {
            (
                key.text.clone(),
                value
                    .get("value")
                    .and_then(Node::text)
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect();
    if given != expected_outputs {
        exact.add(
            workflow_outputs.map_or(1, |outputs| outputs.line),
            "SEC-084",
            format!(
                "`on.workflow_call.outputs` must be exactly {}",
                expected_outputs
                    .iter()
                    .map(|(name, value)| format!("`{name}: {value}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
}

/// `release.yml` (rule 12): downloads by exact name, each checked against the digests of the
/// packaging jobs before it is used; uploads under their own names; a job that can write runs no
/// checkout, no cargo and only the listed `gh` lines; nothing publishes the draft.
fn check_release(exact: &mut Exact<'_>, root: &Node) {
    let package_artifacts: Vec<String> = Job::ALL.into_iter().map(Job::artifact).collect();
    for (id, job) in jobs(root) {
        let all = steps(job);
        let mut last_package_download = None;
        let mut downloaded: Vec<String> = Vec::new();
        for (at, step) in all.iter().enumerate() {
            if uses(step, "actions/download-artifact") {
                let name = with_text(step, "name").unwrap_or_default();
                if !RELEASE_DOWNLOADS.contains(&name) {
                    exact.add(
                        step.line,
                        "SEC-084",
                        format!(
                            "a download in release.yml names one artifact of RELEASE_DOWNLOADS \
                             exactly; `{}` is not one",
                            printable(name)
                        ),
                    );
                }
                if package_artifacts.iter().any(|artifact| artifact == name) {
                    last_package_download = Some(at);
                    downloaded.push(name.to_owned());
                }
            }
            if uses(step, "actions/upload-artifact") {
                let name = with_text(step, "name").unwrap_or_default();
                if !RELEASE_UPLOADS.contains(&name) {
                    exact.add(
                        step.line,
                        "SEC-084",
                        format!(
                            "an upload in release.yml uses a name of RELEASE_UPLOADS; `{}` is \
                             not one (`package-*` is the packaging jobs' own)",
                            printable(name)
                        ),
                    );
                }
            }
        }
        if let Some(last) = last_package_download {
            check_release_digests(exact, &id.text, id.line, job, last, &downloaded);
        }
        let writes = job
            .get("permissions")
            .and_then(|permissions| permissions.get("contents"))
            .and_then(Node::text)
            == Some("write");
        if writes {
            check_writer(exact, &id.text, job);
        }
        for step in all {
            let Some(script) = step.get("run").and_then(Node::text) else {
                continue;
            };
            for line in script.lines() {
                let squeezed: String = line
                    .to_ascii_lowercase()
                    .chars()
                    .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\''))
                    .collect();
                if squeezed.contains("draft=false")
                    || squeezed.contains("draft:false")
                    || squeezed.contains("releaseedit")
                {
                    exact.add(
                        step.line,
                        "REL-010",
                        "nothing in release.yml may publish the draft (`--draft=false`, `gh \
                         release edit`, `draft: false`): the owner publishes it by hand",
                    );
                }
            }
        }
    }
}

/// A job of release.yml that downloads the packaging artifacts downloads all of them and checks
/// them against the packaging jobs' digests in the first script after the last download.
fn check_release_digests(
    exact: &mut Exact<'_>,
    id: &str,
    line: usize,
    job: &Node,
    last: usize,
    downloaded: &[String],
) {
    for job_kind in Job::ALL {
        if !downloaded.contains(&job_kind.artifact()) {
            exact.add(
                line,
                "SEC-084",
                format!(
                    "the job `{}` downloads packaging artifacts but not `{}`",
                    printable(id),
                    job_kind.artifact()
                ),
            );
        }
    }
    let Some((_, step_name_expected)) = RELEASE_DIGEST_CHECKS
        .iter()
        .find(|(job_id, _)| *job_id == id)
    else {
        exact.add(
            line,
            "SEC-084",
            format!(
                "the job `{}` downloads packaging artifacts but RELEASE_DIGEST_CHECKS in \
                 xtask/src/workflows.rs names no step of it that checks them against the digests \
                 of the packaging jobs",
                printable(id)
            ),
        );
        return;
    };
    let check = steps(job)
        .iter()
        .enumerate()
        .skip(last.saturating_add(1))
        .find(|(_, step)| step.get("run").is_some());
    let Some((_, check)) = check.filter(|(_, step)| step_name(step) == *step_name_expected) else {
        exact.add(
            line,
            "SEC-084",
            format!(
                "in the job `{}`, the first script after the downloads must be `{}`, which \
                 compares every file with the digests the packaging jobs recorded",
                printable(id),
                step_name_expected
            ),
        );
        return;
    };
    if let Some(condition) = check.key("if") {
        exact.add(
            condition.line,
            "SEC-084",
            "the check against the packaging jobs' digests may not have an `if:`",
        );
    }
    for job_kind in Job::ALL {
        let expected = format!(
            "${{{{ needs.package.outputs.{}-{} }}}}",
            job_kind.id(),
            digests::OUTPUT
        );
        let given = check
            .get("env")
            .and_then(|env| env.get(&job_kind.variable()))
            .and_then(Node::text);
        if given != Some(expected.as_str()) {
            exact.add(
                check.line,
                "SEC-084",
                format!(
                    "the check against the packaging jobs' digests must set `{}: {expected}`",
                    job_kind.variable()
                ),
            );
        }
    }
    let needs = job
        .get("needs")
        .and_then(Node::scalar_list)
        .unwrap_or_default();
    if !needs.contains(&"package") {
        exact.add(
            line,
            "SEC-084",
            format!(
                "the job `{}` must need `package`, whose outputs hold the digests",
                printable(id)
            ),
        );
    }
}

/// A job of release.yml that can write to the repository runs no code of it: no checkout, no
/// local action, no cargo, and `gh` only on the lines of CONTENTS_WRITE_GH_LINES.
fn check_writer(exact: &mut Exact<'_>, id: &str, job: &Node) {
    for step in steps(job) {
        if let Some(uses) = step.get("uses").and_then(Node::text)
            && (action_of(uses) == "actions/checkout" || uses.starts_with("./"))
        {
            exact.add(
                step.line,
                "REL-041",
                format!(
                    "the job `{}` holds `contents: write` and may not check out the repository or \
                     run a local action: it runs no code of the repository",
                    printable(id)
                ),
            );
        }
        let Some(script) = step.get("run").and_then(Node::text) else {
            continue;
        };
        for line in script.lines() {
            if starts_cargo(line) {
                exact.add(
                    step.line,
                    "REL-041",
                    format!(
                        "the job `{}` holds `contents: write` and may not start cargo: it runs no \
                         code of the repository",
                        printable(id)
                    ),
                );
            }
            if starts_program(line, "gh") && !CONTENTS_WRITE_GH_LINES.contains(&line.trim()) {
                exact.add(
                    step.line,
                    "REL-041",
                    format!(
                        "the job `{}` holds `contents: write`; `gh` runs there only on the lines \
                         of CONTENTS_WRITE_GH_LINES in xtask/src/workflows.rs, and `{}` is not one",
                        printable(id),
                        printable(line.trim())
                    ),
                );
            }
        }
    }
}

/// Whether a line of shell names `program` as a word, as [`starts_cargo`] reads words.
fn starts_program(line: &str, program: &str) -> bool {
    let line = line.trim();
    if line.starts_with('#') {
        return false;
    }
    line.split(|c: char| {
        c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '`' | '<' | '>' | '$')
    })
    .map(|word| word.replace(['"', '\'', '\\'], ""))
    .any(|word| {
        let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
        name.strip_suffix(".exe").unwrap_or(name) == program
    })
}

/// `.config/nextest.toml` has only the keys used today: no setup scripts, no experimental
/// features, no other store for the reports, and no profile setting beyond NEXTEST_PROFILE_KEYS.
pub fn check_nextest(display: &str, text: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let Ok(table) = text.parse::<toml::Table>() else {
        // Rule 11 reports a file that does not parse.
        return findings;
    };
    let mut add = |message: String| {
        findings.push(Finding {
            file: display.to_owned(),
            line: 1,
            requirement: "QA-070",
            message,
        });
    };
    for (key, value) in &table {
        if !NEXTEST_TOP_KEYS.contains(&key.as_str()) {
            let why = match key.as_str() {
                "scripts" => " (a setup script runs before the tests, outside their reports)",
                "experimental" => " (an experimental feature, such as setup scripts)",
                "store" => " (the reports would be written where the trace does not read them)",
                _ => "",
            };
            add(format!(
                "`{}` is not on NEXTEST_TOP_KEYS in xtask/src/workflows.rs{why}",
                printable(key)
            ));
            continue;
        }
        let Some(profiles) = value.as_table() else {
            continue;
        };
        for (profile, settings) in profiles {
            let Some(settings) = settings.as_table() else {
                continue;
            };
            for (setting, inner) in settings {
                if !NEXTEST_PROFILE_KEYS.contains(&setting.as_str()) {
                    add(format!(
                        "the profile `{}` may not set `{}`: NEXTEST_PROFILE_KEYS in \
                         xtask/src/workflows.rs lists what a profile may set (a profile's \
                         `scripts` run setup scripts before its tests)",
                        printable(profile),
                        printable(setting)
                    ));
                }
                if setting == "junit"
                    && inner
                        .as_table()
                        .is_some_and(|junit| junit.keys().any(|key| key != "path"))
                {
                    add(format!(
                        "the `junit` table of the profile `{}` may set `path` only",
                        printable(profile)
                    ));
                }
            }
        }
    }
    findings
}

/// The table of [`SCRIPTS`] as the files have them now, one entry per script, to paste into
/// xtask/src/workflows.rs: a script of at most [`TEXT_LINES`] lines by its text, a longer one by
/// its SHA-256. `files` are (name as the tables name it, text).
pub fn render_table(files: &[(String, String)]) -> String {
    let mut out = String::new();
    for (name, text) in files {
        let Ok(root) = yaml::parse(text) else {
            continue;
        };
        let mut found: Vec<(String, &Node)> = Vec::new();
        if name.ends_with("action.yml") || name.ends_with("action.yaml") {
            for step in root
                .get("runs")
                .and_then(|runs| runs.get("steps"))
                .map(Node::items)
                .unwrap_or_default()
            {
                found.push((String::new(), step));
            }
        } else if name != "checks.yml" {
            for (id, job) in jobs(&root) {
                for step in steps(job) {
                    found.push((id.text.clone(), step));
                }
            }
        }
        for (job, step) in found {
            let Some(script) = step.get("run").and_then(Node::text) else {
                continue;
            };
            let normalized = normalize(script);
            let pin = if normalized.lines().count() <= TEXT_LINES {
                format!("Pin::Text({})", raw_literal(&normalized))
            } else {
                format!("Pin::Sha256(\"{}\")", digest(script))
            };
            out.push_str(&format!(
                "    Script {{\n        file: {:?},\n        job: {:?},\n        step: {:?},\n        \
                 pin: {pin},\n    }},\n",
                name,
                job,
                step_name(step)
            ));
        }
    }
    out
}

/// The longest script pinned by its text; a longer one is pinned by its SHA-256.
pub const TEXT_LINES: usize = 12;

/// `text` as a raw string literal, with as many `#` as it needs.
fn raw_literal(text: &str) -> String {
    let mut hashes = String::new();
    while text.contains(&format!("\"{hashes}")) {
        hashes.push('#');
    }
    format!("r{hashes}\"{text}\"{hashes}")
}
