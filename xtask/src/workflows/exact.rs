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
    ACTION_KEYS, ACTION_PINS, CHECKS_MATRIX, CONCURRENCY, CONDITIONS, CONTENTS_WRITE_GH_LINES,
    Condition, ENV, ENV_VALUES, Finding, INPUTS, JOB_VALUES, JOBS, NEXTEST_PROFILE_KEYS,
    NEXTEST_TOP_KEYS, PACKAGE_JOBS, Pin, RELEASE_DIGEST_CHECKS, RELEASE_DOWNLOADS, RELEASE_UPLOADS,
    SCRIPTS, STEP_EXTRA_KEYS, STEP_IDS, STEP_KEYS, STEP_ORDER, TOP_KEYS, TRIGGER_VALUES, USES,
    Values, WITH, WORKFLOWS_DIR, jobs, starts_cargo, steps,
};
use crate::package::digests::{self, Job};
use crate::parts;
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
    for (id, job) in jobs(&root) {
        let given = job.get("steps").map(|_| steps(job));
        check_step_order(&mut exact, &id.text, id.line, given);
    }
    let file = exact.name;
    for (_, job, _) in STEP_ORDER.iter().filter(|(at, _, _)| *at == file) {
        if !jobs(&root).iter().any(|(id, _)| id.text == *job) {
            exact.add(
                1,
                "QA-094",
                format!(
                    "STEP_ORDER in xtask/src/workflows.rs gives the steps of the job `{job}`, \
                     which this file does not have"
                ),
            );
        }
    }
    let places = Places::of_workflow(&root);
    places.check(&mut exact);
    check_job_values(&mut exact, &root);
    check_concurrency(&mut exact, &root);
    check_trigger_values(&mut exact, &root);
    let on = root.get("on");
    let declared: Vec<&Node> = ["workflow_call", "workflow_dispatch"]
        .iter()
        .filter_map(|event| on.and_then(|on| on.get(event)))
        .filter_map(|event| event.get("inputs"))
        .collect();
    check_inputs(&mut exact, &declared);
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
    check_step_order(&mut exact, "", 1, Some(steps));
    let mut places = Places::default();
    for step in steps {
        places.add_step("", step);
    }
    places.check(&mut exact);
    let declared: Vec<&Node> = root.get("inputs").into_iter().collect();
    check_inputs(&mut exact, &declared);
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
            .find(|(file, at_job, at_step, allowed, _)| {
                *file == exact.name && *at_job == job && *at_step == name && *allowed == key.text
            });
        if let Some((_, _, _, _, value)) = extra
            && step.get(&key.text).and_then(Node::text) != Some(*value)
        {
            exact.add(
                key.line,
                "QA-094",
                format!(
                    "`{}` of this step must be `{value}`, as STEP_EXTRA_KEYS in \
                     xtask/src/workflows.rs gives it: a step's own limit is what ends a step that \
                     waits on a dialog before the job's",
                    printable(&key.text)
                ),
            );
        }
        if extra.is_none() && !STEP_KEYS.contains(&key.text.as_str()) {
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

/// The steps of a job (`job` empty in an action) are, by name and in order, those STEP_ORDER
/// gives it: `None` for a job without steps, which has no row there. A check guards only the
/// steps after it, so its place is held as its text is.
fn check_step_order(exact: &mut Exact<'_>, job: &str, line: usize, given: Option<&[Node]>) {
    let file = exact.name;
    let wanted: Option<&[&str]> = STEP_ORDER
        .iter()
        .find(|(at, at_job, _)| *at == file && *at_job == job)
        .map(|(_, _, names)| *names);
    let names: Option<Vec<&str>> = given.map(|steps| steps.iter().map(step_name).collect());
    if names.as_deref() == wanted {
        return;
    }
    let whose = if job.is_empty() {
        String::from("this action")
    } else {
        format!("the job `{}`", printable(job))
    };
    let list = |names: &[&str]| {
        names
            .iter()
            .map(|name| format!("`{}`", printable(name)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let Some(wanted) = wanted else {
        exact.add(
            line,
            "QA-094",
            format!(
                "the steps of {whose} are not on STEP_ORDER in xtask/src/workflows.rs, which \
                 gives the steps of every job and action in the order they run"
            ),
        );
        return;
    };
    let (Some(names), Some(given)) = (names, given) else {
        exact.add(
            line,
            "QA-094",
            format!(
                "{whose} has no steps, but STEP_ORDER in xtask/src/workflows.rs gives it {}",
                list(wanted)
            ),
        );
        return;
    };
    // The first place where the file and the table part, for the line and the message.
    let at = names
        .iter()
        .zip(wanted)
        .position(|(name, want)| name != want)
        .unwrap_or_else(|| names.len().min(wanted.len()));
    let here = given.get(at).map_or(line, |step| step.line);
    let found = names.get(at).map_or_else(
        || String::from("nothing"),
        |name| format!("`{}`", printable(name)),
    );
    let expected = wanted.get(at).map_or_else(
        || String::from("nothing"),
        |name| format!("`{}`", printable(name)),
    );
    exact.add(
        here,
        "QA-094",
        format!(
            "step {} of {whose} is {found} where STEP_ORDER in xtask/src/workflows.rs gives \
             {expected}; the steps run in this order: {}. A step that checks guards only the \
             steps after it, so a check moved before what it checks, or after what it guards, \
             passes and guards nothing",
            at.saturating_add(1),
            list(wanted)
        ),
    );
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
    if !action.starts_with("./") {
        let pinned = ACTION_PINS
            .iter()
            .find(|(pinned, _)| *pinned == action)
            .map(|(_, commit)| *commit);
        let reference = text.split_once('@').map(|(_, reference)| reference);
        if pinned.is_none() || reference != pinned {
            exact.add(
                uses.line,
                "SEC-083",
                format!(
                    "`uses: {}` is not at the commit ACTION_PINS in xtask/src/workflows.rs gives \
                     `{}`{}: another commit, of the action or of any fork of it, is other code",
                    printable(text),
                    printable(action),
                    pinned
                        .map(|commit| format!(" ({commit})"))
                        .unwrap_or_default()
                ),
            );
        }
    }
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

/// `checks.yml`: the matrix of the job `ci` is exactly the jobs of `parts::JOBS`, in order, and
/// that of any other job exactly the three images, with nothing that adds or takes away a
/// combination.
fn check_matrix(exact: &mut Exact<'_>, root: &Node) {
    for (id, job) in jobs(root) {
        let Some(strategy) = job.get("strategy") else {
            continue;
        };
        let fail_fast = strategy.get("fail-fast").and_then(Node::plain);
        let matrix = strategy.get("matrix");
        let alone = strategy.entries().len() == 2
            && fail_fast == Some("false")
            && matrix.is_some_and(|matrix| matrix.entries().len() == 1);
        let (held, wanted) = if id.text == "ci" {
            let given: Vec<Vec<(String, String)>> = matrix
                .and_then(|matrix| matrix.get("include"))
                .map(Node::items)
                .unwrap_or_default()
                .iter()
                .map(|entry| pairs(Some(entry)))
                .collect();
            let planned: Vec<Vec<(String, String)>> = parts::JOBS
                .iter()
                .map(|job| {
                    vec![
                        (String::from("os"), job.image.to_owned()),
                        (String::from("parts"), parts::label(job.parts)),
                    ]
                })
                .collect();
            let wanted: Vec<String> = parts::JOBS
                .iter()
                .map(|job| format!("{} {}", job.image, parts::label(job.parts)))
                .collect();
            (
                given == planned,
                format!(
                    "include: [{}] }}` (`os` and `parts` of each job of JOBS in \
                     xtask/src/parts.rs, in that order)",
                    wanted.join(", ")
                ),
            )
        } else {
            let os = matrix
                .and_then(|matrix| matrix.get("os"))
                .and_then(Node::scalar_list);
            (
                os.as_deref() == Some(CHECKS_MATRIX),
                format!("os: [{}] }}`", CHECKS_MATRIX.join(", ")),
            )
        };
        if !alone || !held {
            exact.add(
                strategy.line,
                "QA-091",
                format!(
                    "the strategy of `{}` must be exactly `fail-fast: false` and `matrix: {{ \
                     {wanted}: any other entry or key could drop a check or a system, which would \
                     then report nothing",
                    printable(&id.text)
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

/// One place a table of values speaks of: the job and step (either empty, as [`Values`] writes
/// them), the line, and the mapping there, if any.
struct Place<'a> {
    job: String,
    step: String,
    line: usize,
    node: Option<&'a Node>,
}

/// Where a file gives inputs (`with:`), sets variables (`env:`) and names steps (`id:`).
#[derive(Default)]
struct Places<'a> {
    with: Vec<Place<'a>>,
    env: Vec<Place<'a>>,
    ids: Vec<Place<'a>>,
}

impl<'a> Places<'a> {
    fn of_workflow(root: &'a Node) -> Self {
        let mut places = Self::default();
        for (id, job) in jobs(root) {
            if let Some(uses) = job.get("uses") {
                places.with.push(Place {
                    job: id.text.clone(),
                    step: String::new(),
                    line: uses.line,
                    node: job.get("with"),
                });
            } else if let Some(with) = job.get("with") {
                places.with.push(Place {
                    job: id.text.clone(),
                    step: String::new(),
                    line: with.line,
                    node: Some(with),
                });
            }
            if let Some(env) = job.get("env") {
                places.env.push(Place {
                    job: id.text.clone(),
                    step: String::new(),
                    line: env.line,
                    node: Some(env),
                });
            }
            for step in steps(job) {
                places.add_step(&id.text, step);
            }
        }
        places
    }

    fn add_step(&mut self, job: &str, step: &'a Node) {
        let place = |node: Option<&'a Node>| Place {
            job: job.to_owned(),
            step: step_name(step).to_owned(),
            line: step.line,
            node,
        };
        if step.get("uses").is_some() || step.get("with").is_some() {
            self.with.push(place(step.get("with")));
        }
        if let Some(env) = step.get("env") {
            self.env.push(place(Some(env)));
        }
        if let Some(id) = step.get("id") {
            self.ids.push(place(Some(id)));
        }
    }

    fn check(&self, exact: &mut Exact<'_>) {
        check_values(
            exact,
            &self.with,
            WITH,
            "WITH",
            "an input decides which commit is checked out or built, which files are uploaded or \
             downloaded, and how long they are kept",
        );
        check_values(
            exact,
            &self.env,
            ENV_VALUES,
            "ENV_VALUES",
            "a variable's value is what the scripts read, such as the tag a release is made for \
             or the commit it must point at",
        );
        check_ids(exact, &self.ids);
    }
}

/// How a place is named in a message.
fn place_name(job: &str, step: &str) -> String {
    match (job.is_empty(), step.is_empty()) {
        (_, true) => format!("the job `{}`", printable(job)),
        (true, false) => format!("the step `{}`", printable(step)),
        (false, false) => format!(
            "the step `{}` of the job `{}`",
            printable(step),
            printable(job)
        ),
    }
}

/// Every place of `places` holds exactly the entries its row of `table` gives (none without a
/// row), and every row of this file is a place of it.
fn check_values(
    exact: &mut Exact<'_>,
    places: &[Place<'_>],
    table: &[Values],
    table_name: &str,
    why: &str,
) {
    let rows: Vec<&Values> = table.iter().filter(|row| row.file == exact.name).collect();
    let mut used = vec![false; rows.len()];
    for (at, place) in places.iter().enumerate() {
        let here = place_name(&place.job, &place.step);
        let twice = places
            .get(..at)
            .unwrap_or_default()
            .iter()
            .any(|other| other.job == place.job && other.step == place.step);
        if twice {
            exact.add(
                place.line,
                "QA-094",
                format!(
                    "{here} is named twice; {table_name} in xtask/src/workflows.rs gives values by \
                     the job and the step's name, so each must be one place"
                ),
            );
            continue;
        }
        let row = rows
            .iter()
            .position(|row| row.job == place.job && row.step == place.step);
        if let Some(row) = row
            && let Some(flag) = used.get_mut(row)
        {
            *flag = true;
        }
        let expected: &[(&str, &str)] = row
            .and_then(|row| rows.get(row))
            .map_or(&[], |row| row.values);
        if let Some(node) = place.node
            && !node.is_mapping()
            && !node.is_null()
        {
            exact.add(
                node.line,
                "SEC-083",
                format!("the `with:` or `env:` of {here} must be a mapping"),
            );
            continue;
        }
        let given = place.node.map(Node::entries).unwrap_or_default();
        for (key, value) in given {
            let wanted = expected
                .iter()
                .find(|(name, _)| *name == key.text)
                .map(|(_, wanted)| *wanted);
            let shown = value.text().map_or_else(
                || String::from("a list or mapping"),
                |text| format!("`{}`", printable(text)),
            );
            match wanted {
                None => exact.add(
                    key.line,
                    "SEC-083",
                    format!(
                        "`{}` ({shown}) at {here} is not on {table_name} in \
                         xtask/src/workflows.rs: {why}",
                        printable(&key.text)
                    ),
                ),
                Some(wanted) if value.text() != Some(wanted) => exact.add(
                    value.line,
                    "SEC-083",
                    format!(
                        "`{}` at {here} is {shown}, but {table_name} in xtask/src/workflows.rs \
                         gives `{}`: {why}",
                        printable(&key.text),
                        printable(wanted)
                    ),
                ),
                Some(_) => {}
            }
        }
        for (name, wanted) in expected {
            if !given.iter().any(|(key, _)| key.text == *name) {
                exact.add(
                    place.line,
                    "SEC-083",
                    format!(
                        "`{name}: {}` that {table_name} in xtask/src/workflows.rs gives {here} is \
                         missing: {why}",
                        printable(wanted)
                    ),
                );
            }
        }
    }
    for (row, used) in rows.iter().zip(used) {
        if !used {
            exact.add(
                1,
                "QA-094",
                format!(
                    "{table_name} in xtask/src/workflows.rs gives values to {}, which this file \
                     does not have (a renamed step changes the table too)",
                    place_name(row.job, row.step)
                ),
            );
        }
    }
}

/// Every step `id` is the one STEP_IDS gives its step, and every id there is present.
fn check_ids(exact: &mut Exact<'_>, ids: &[Place<'_>]) {
    let rows: Vec<&(&str, &str, &str, &str)> = STEP_IDS
        .iter()
        .filter(|(file, _, _, _)| *file == exact.name)
        .collect();
    for place in ids {
        let given = place.node.and_then(Node::text).unwrap_or_default();
        let listed = rows
            .iter()
            .any(|(_, job, step, id)| *job == place.job && *step == place.step && *id == given);
        if !listed {
            exact.add(
                place.line,
                "QA-094",
                format!(
                    "`id: {}` of {} is not on STEP_IDS in xtask/src/workflows.rs: other jobs and \
                     steps read a step's outputs by its id, such as the verified commit or the \
                     digests",
                    printable(given),
                    place_name(&place.job, &place.step)
                ),
            );
        }
    }
    for (_, job, step, id) in rows {
        let present = ids.iter().any(|place| {
            place.job == *job && place.step == *step && place.node.and_then(Node::text) == Some(*id)
        });
        if !present {
            exact.add(
                1,
                "QA-094",
                format!(
                    "{} has no `id: {id}`, which STEP_IDS in xtask/src/workflows.rs gives it and \
                     whose outputs are read by that id",
                    place_name(job, step)
                ),
            );
        }
    }
}

/// The entries of a mapping as (key, text), a value that is not text shown as empty.
fn pairs(node: Option<&Node>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = node
        .map(Node::entries)
        .unwrap_or_default()
        .iter()
        .map(|(key, value)| (key.text.clone(), value.text().unwrap_or("\u{0}").to_owned()))
        .collect();
    out.sort();
    out
}

/// Every job's image, time limit, `needs`, environment, permissions and outputs are those of its
/// row of JOB_VALUES.
fn check_job_values(exact: &mut Exact<'_>, root: &Node) {
    for (id, job) in jobs(root) {
        let Some(row) = JOB_VALUES
            .iter()
            .find(|row| row.file == exact.name && row.job == id.text)
        else {
            exact.add(
                id.line,
                "QA-094",
                format!(
                    "the job `{}` is not on JOB_VALUES in xtask/src/workflows.rs, which gives \
                     each job's image, time limit, needs, environment, permissions and outputs",
                    printable(&id.text)
                ),
            );
            continue;
        };
        let mut wrong = |what: &str, wanted: String, why: &str| {
            exact.add(
                id.line,
                "QA-094",
                format!(
                    "the job `{}` must have {what} {wanted}, as JOB_VALUES in \
                     xtask/src/workflows.rs gives it: {why}",
                    printable(&id.text)
                ),
            );
        };
        let scalar = |key: &str| job.get(key).map(|node| node.text().unwrap_or("\u{0}"));
        let optional = |value: &'static str| (!value.is_empty()).then_some(value);
        if scalar("runs-on") != optional(row.runs_on) {
            wrong(
                "`runs-on:`",
                format!("`{}`", row.runs_on),
                "the image is the system a check or a build runs on",
            );
        }
        if scalar("timeout-minutes") != optional(row.timeout_minutes) {
            wrong(
                "`timeout-minutes:`",
                format!("`{}`", row.timeout_minutes),
                "the limit decides how long a hung step holds the run",
            );
        }
        let mut needs: Vec<&str> = job
            .get("needs")
            .map(|needs| needs.scalar_list().unwrap_or_else(|| vec!["\u{0}"]))
            .unwrap_or_default();
        needs.sort_unstable();
        let mut wanted_needs = row.needs.to_vec();
        wanted_needs.sort_unstable();
        if needs != wanted_needs {
            wrong(
                "`needs:`",
                format!("[{}]", row.needs.join(", ")),
                "a job waits for what it needs and reads only their outputs",
            );
        }
        let environment = job.get("environment");
        let plain = environment.and_then(Node::plain);
        if environment.is_some() != !row.environment.is_empty()
            || (environment.is_some() && plain != Some(row.environment))
        {
            wrong(
                "the environment",
                if row.environment.is_empty() {
                    String::from("none")
                } else {
                    format!("written as the plain name `{}`", row.environment)
                },
                "the environment's approval is what publishing waits for, and its plain name \
                 is the one form whose meaning does not depend on other settings",
            );
        }
        let wanted_permissions: Vec<(String, String)> = {
            let mut list: Vec<(String, String)> = row
                .permissions
                .iter()
                .map(|(scope, level)| ((*scope).to_owned(), (*level).to_owned()))
                .collect();
            list.sort();
            list
        };
        if pairs(job.get("permissions")) != wanted_permissions {
            wrong(
                "the permissions",
                format!(
                    "{{{}}}",
                    row.permissions
                        .iter()
                        .map(|(scope, level)| format!("{scope}: {level}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "a job holds the token's rights it states",
            );
        }
        let wanted_outputs: Vec<(String, String)> = {
            let mut list: Vec<(String, String)> = row
                .outputs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect();
            list.sort();
            list
        };
        if pairs(job.get("outputs")) != wanted_outputs {
            wrong(
                "the outputs",
                format!(
                    "{{{}}}",
                    row.outputs
                        .iter()
                        .map(|(name, value)| format!("{name}: {value}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "later jobs read them as the verified commit, the tag or the digests",
            );
        }
    }
    let file = exact.name;
    for row in JOB_VALUES.iter().filter(|row| row.file == file) {
        if !jobs(root).iter().any(|(id, _)| id.text == row.job) {
            exact.add(
                1,
                "QA-094",
                format!(
                    "JOB_VALUES in xtask/src/workflows.rs gives values to the job `{}`, which this \
                     file does not have",
                    row.job
                ),
            );
        }
    }
}

/// The workflow's `concurrency` is exactly its row of CONCURRENCY, or absent without one.
fn check_concurrency(exact: &mut Exact<'_>, root: &Node) {
    let row = CONCURRENCY.iter().find(|(file, _, _)| *file == exact.name);
    let given = root.get("concurrency");
    let wanted = row.map(|(_, group, cancel)| {
        let mut list = vec![
            (String::from("cancel-in-progress"), (*cancel).to_owned()),
            (String::from("group"), (*group).to_owned()),
        ];
        list.sort();
        list
    });
    let matches = match (given, &wanted) {
        (None, None) => true,
        (Some(given), Some(wanted)) => given.is_mapping() && pairs(Some(given)) == *wanted,
        _ => false,
    };
    if !matches {
        exact.add(
            given.map_or(1, |node| node.line),
            "QA-094",
            format!(
                "the `concurrency` of this workflow must be {}, as CONCURRENCY in \
                 xtask/src/workflows.rs gives it: a group shared with other runs, or one that \
                 cancels, can stop a release or a required check half way through",
                row.map_or_else(
                    || String::from("absent"),
                    |(_, group, cancel)| format!(
                        "`group: {group}` and `cancel-in-progress: {cancel}`"
                    )
                )
            ),
        );
    }
}

/// The `types` of each trigger and the `cron` entries of `schedule` are those of TRIGGER_VALUES.
fn check_trigger_values(exact: &mut Exact<'_>, root: &Node) {
    let on = root.get("on");
    for (event, config) in on.map(Node::entries).unwrap_or_default() {
        let given: Option<Vec<&str>> = if event.text == "schedule" {
            Some(
                config
                    .items()
                    .iter()
                    .map(|item| item.get("cron").and_then(Node::text).unwrap_or("\u{0}"))
                    .collect(),
            )
        } else {
            config
                .get("types")
                .map(|types| types.scalar_list().unwrap_or_else(|| vec!["\u{0}"]))
        };
        let setting = if event.text == "schedule" {
            "cron"
        } else {
            "types"
        };
        let wanted = TRIGGER_VALUES
            .iter()
            .find(|(file, at, key, _)| *file == exact.name && *at == event.text && *key == setting)
            .map(|(_, _, _, values)| values.to_vec());
        if given != wanted {
            exact.add(
                event.line,
                "QA-094",
                format!(
                    "the `{setting}` of `{}` must be {}, as TRIGGER_VALUES in \
                     xtask/src/workflows.rs gives it: they decide which events run the checks, \
                     and how often",
                    printable(&event.text),
                    wanted.map_or_else(
                        || String::from("absent"),
                        |values| format!("[{}]", values.join(", "))
                    )
                ),
            );
        }
    }
}

/// Every input declared is one of INPUTS for this file, with exactly its type, `required` and
/// default, and every input there is declared.
fn check_inputs(exact: &mut Exact<'_>, declared: &[&Node]) {
    let rows: Vec<&super::Input> = INPUTS.iter().filter(|row| row.file == exact.name).collect();
    let mut seen: Vec<String> = Vec::new();
    for inputs in declared {
        for (name, input) in inputs.entries() {
            seen.push(name.text.clone());
            let Some(row) = rows.iter().find(|row| row.name == name.text) else {
                exact.add(
                    name.line,
                    "QA-094",
                    format!(
                        "the input `{}` is not on INPUTS in xtask/src/workflows.rs: an input is \
                         a value a caller sets, and its default what one that sets nothing gets",
                        printable(&name.text)
                    ),
                );
                continue;
            };
            let text = |key: &str| input.get(key).map(|node| node.text().unwrap_or("\u{0}"));
            let keys_known = input.entries().iter().all(|(key, _)| {
                matches!(
                    key.text.as_str(),
                    "description" | "type" | "required" | "default"
                )
            });
            let kind = (!row.kind.is_empty()).then_some(row.kind);
            if !keys_known
                || text("type") != kind
                || text("required") != Some(row.required)
                || text("default") != row.default
            {
                exact.add(
                    name.line,
                    "QA-094",
                    format!(
                        "the input `{}` must have exactly{} `required: {}` and {}, besides its \
                         description, as INPUTS in xtask/src/workflows.rs gives it: a default \
                         decides what a caller that passes nothing gets, such as the commit \
                         that is checked out",
                        row.name,
                        kind.map(|kind| format!(" `type: {kind}`,"))
                            .unwrap_or_default(),
                        row.required,
                        row.default.map_or_else(
                            || String::from("no default"),
                            |default| format!("`default: \"{default}\"`")
                        )
                    ),
                );
            }
        }
    }
    for row in rows {
        if !seen.iter().any(|name| name == row.name) {
            exact.add(
                1,
                "QA-094",
                format!(
                    "the input `{}` that INPUTS in xtask/src/workflows.rs gives this file is \
                     missing",
                    row.name
                ),
            );
        }
    }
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
