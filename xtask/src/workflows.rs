//! `cargo xtask workflows`: what the workflow files can show about SEC-083, checked on every
//! file under `.github/workflows/`, every `action.yml` under `.github/actions/` and
//! `.config/nextest.toml`.
//!
//! The rules, with the tables below as their only source:
//!
//! 1. Every `uses:` names a local path (`./…`) or `owner/repository[/path]@<40 hex>` with an owner
//!    on [`ALLOWED_OWNERS`]. A Docker image is refused (SEC-083).
//! 2. Every workflow has top-level `permissions: {}`, every job states `permissions`, and a job
//!    gets nothing beyond `contents: read` unless [`GRANTS`] lists it (SEC-083).
//! 3. Each workflow has exactly the triggers [`TRIGGERS`] gives it; `pull_request_target` and
//!    `workflow_run` are refused everywhere (SEC-083, QA-094).
//! 4. No `${{ … }}` in a `run:` script; text that whoever triggered the run chose (the event, the
//!    head branch, the inputs of a manual run) is refused everywhere else unless
//!    [`EXPRESSION_EXCEPTIONS`] names the exact expression and place (SEC-083).
//! 5. `secrets` is referenced nowhere unless [`SECRET_GRANTS`] names the job and the environment
//!    (SEC-083).
//! 6. No cache: `actions/cache` is refused, and so is the `cache` input of any action (SEC-083).
//! 7. Every `actions/checkout` sets `persist-credentials: false` (SEC-083).
//! 8. Every job that runs steps has `timeout-minutes` and runs on a pinned image of
//!    [`RUNNER_IMAGES`]; `continue-on-error` is refused (QA-070, QA-091).
//! 9. The workflows contain what the requirements ask for (QA-090, QA-091, QA-093, SEC-080,
//!    SEC-088, REL-041). In `checks.yml`, every `run:` script is, line for line, one of
//!    [`CHECKS_SCRIPTS`] and runs in `bash`, with no `working-directory` or `defaults` that could
//!    move it, and every environment variable the file sets is one of [`CHECKS_ENV`]: an allow
//!    list, so that no spelling of a test command can run tests outside `cargo xtask`, where their
//!    results would never reach the trace matrix. The gate step's script is exactly
//!    `cargo xtask ci --strict`, alone and with no `if:`, so that nothing discards its exit status
//!    or skips it; the same job uploads, in a later step with `if: always()`, every report the
//!    gate writes and the matrix, with no `!` exclusion in the list (QA-030).
//! 10. A composite action downloads only from the places [`DOWNLOADS`] gives it, over HTTPS even
//!     after a redirect, at the versions the table expects, with every recorded hash a SHA-256
//!     that is compared before the file is used; a version that the Rust code also names agrees
//!     with it ([`VERSION_PINS`]); `sudo` runs only the commands of [`SUDO_COMMANDS`]; a line that
//!     starts cargo or cargo-nextest is one of [`ACTION_CARGO_LINES`], so that no action runs
//!     tests outside `cargo xtask` either (SEC-081, QA-094, QA-030).
//! 11. No nextest profile retries a test (QA-070), and the `ci` profile leaves out exactly the
//!     test binaries of [`trace::CI_EXCLUDED_BINARIES`], whose every test the trace requires to be
//!     `#[ignore]`d, so that the two lists cannot drift apart (QA-030).
//! 12. The release artifacts are built only by `package.yml`, which only `workflow_call` starts,
//!     and only the callers of [`PACKAGE_CALLERS`] call it, each with its fixed `upload` value:
//!     `main.yml` builds and checks them without keeping them (SEC-084), `release.yml` keeps
//!     them. In `package.yml`, `upload` is a required boolean, every upload is conditional on it
//!     and takes files from `target/package/out/` only, and every job that uploads first scans
//!     what it uploads for paths of the build machine (SEC-089). In `release.yml`, `gh release
//!     create` runs only in the `release` environment and creates a draft of a tag that exists
//!     (REL-010, REL-041).
//!
//! The files are read with [`crate::yaml`], which refuses anchors, aliases, merge keys, tags,
//! duplicate keys and multi-document files, so that what is checked is what runs.
//!
//! What the files cannot show is out of reach here: the repository settings (branch protection,
//! tag rules, the `release` environment and its reviewers), and what a pull request's own copy of
//! these files and of this check says (KC-214). A pull request that changes either is read by a
//! reviewer before its green result is trusted (QA-094).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use crate::yaml::{self, Node, Style, Value, printable};
use crate::{process, trace};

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

/// The owners whose actions a workflow may use: GitHub's own. Anyone else's action is code from
/// a party the project has not chosen to trust, pinned or not.
pub const ALLOWED_OWNERS: &[&str] = &["actions", "github"];

/// The runner images a job may run on. Pinned labels rather than `-latest`, so that a new image
/// is a reviewed change; hosted images only, because a self-hosted runner keeps state between
/// runs.
pub const RUNNER_IMAGES: &[&str] = &["windows-2025", "macos-15", "ubuntu-24.04"];

/// A permission beyond `contents: read` that one job of one workflow may have.
pub struct Grant {
    pub file: &'static str,
    pub job: &'static str,
    pub scope: &'static str,
    pub level: &'static str,
}

/// Every permission beyond `contents: read` (and `none`) that a job may have. Any other is
/// refused, so that a new grant is a reviewed change to this table.
pub const GRANTS: &[Grant] = &[
    // CodeQL uploads its results to code scanning (SEC-088).
    Grant {
        file: "pr.yml",
        job: "codeql",
        scope: "security-events",
        level: "write",
    },
    Grant {
        file: "main.yml",
        job: "codeql",
        scope: "security-events",
        level: "write",
    },
    // The tag verification reads the protection rules of the `release` environment (REL-041).
    Grant {
        file: "release.yml",
        job: "verify-tag",
        scope: "actions",
        level: "read",
    },
    // Creating the draft release and uploading its files (REL-010), after the owner's approval.
    // The job runs no code of the repository: it downloads the artifacts and runs `gh`.
    Grant {
        file: "release.yml",
        job: "publish",
        scope: "contents",
        level: "write",
    },
];

/// One trigger a workflow may have, and the filters it must have.
pub struct Trigger {
    pub event: &'static str,
    /// The exact branch filter, when the trigger must have one.
    pub branches: Option<&'static [&'static str]>,
    /// The exact tag filter, when the trigger must have one.
    pub tags: Option<&'static [&'static str]>,
    /// Other settings the trigger may carry. Path filters are never on the list: a required
    /// check that a path filter skips reports nothing.
    pub keys: &'static [&'static str],
}

/// Every workflow file, and exactly the triggers it has. A file missing here fails, so that a new
/// workflow is a reviewed change to this table (QA-094).
pub const TRIGGERS: &[(&str, &[Trigger])] = &[
    (
        "pr.yml",
        &[
            Trigger {
                event: "pull_request",
                branches: Some(&["main"]),
                tags: None,
                keys: &["types"],
            },
            Trigger {
                event: "merge_group",
                branches: None,
                tags: None,
                keys: &["types"],
            },
        ],
    ),
    (
        "main.yml",
        &[Trigger {
            event: "push",
            branches: Some(&["main"]),
            tags: None,
            keys: &[],
        }],
    ),
    (
        "nightly.yml",
        &[
            Trigger {
                event: "schedule",
                branches: None,
                tags: None,
                keys: &[],
            },
            Trigger {
                event: "workflow_dispatch",
                branches: None,
                tags: None,
                keys: &["inputs"],
            },
        ],
    ),
    (
        "release.yml",
        &[Trigger {
            event: "push",
            branches: None,
            tags: Some(&["v*.*.*"]),
            keys: &[],
        }],
    ),
    (
        "checks.yml",
        &[Trigger {
            event: "workflow_call",
            branches: None,
            tags: None,
            keys: &["inputs", "outputs"],
        }],
    ),
    (
        "package.yml",
        &[Trigger {
            event: "workflow_call",
            branches: None,
            tags: None,
            keys: &["inputs"],
        }],
    ),
];

/// Triggers that run with the base repository's token and secrets on behalf of someone else's
/// code, refused in every workflow.
const REFUSED_TRIGGERS: &[&str] = &["pull_request_target", "workflow_run"];

/// Expressions that read text an outsider chose, each allowed at one place only: (file, place,
/// expression). A place is the path of keys from the top of the file, with `[*]` for a sequence
/// item, such as `jobs.title.steps[*].env.XTASK_PR_TITLE`. The value may reach a script only
/// through `env:`, never written into it.
pub const EXPRESSION_EXCEPTIONS: &[(&str, &str, &str)] = &[
    // The pull request title check (QA-102): `cargo xtask title` reads the title from the
    // environment and never prints its control characters.
    (
        "pr.yml",
        "jobs.title.steps[*].env.XTASK_PR_TITLE",
        "github.event.pull_request.title",
    ),
];

/// The parts of the event that an outsider cannot choose, allowed anywhere.
const SAFE_EVENT_FIELDS: &[&str] = &["github.event.before", "github.event.pull_request.number"];

/// Jobs that may read a secret: (file, job, environment). The job must name that environment, so
/// that the secret lives in a protected environment and never at repository level (SEC-083).
/// Empty: no job uses a secret yet.
pub const SECRET_GRANTS: &[(&str, &str, &str)] = &[];

/// What one composite action may download, and at which versions.
pub struct Downloads {
    /// The action file, from the repository root.
    pub action: &'static str,
    /// Every URL in the action starts with one of these.
    pub prefixes: &'static [&'static str],
    /// The version numbers (`X.Y.Z`) the action may contain; each must appear. A version
    /// changes here and in the action together, so that the change is made in two reviewed
    /// places (QA-094).
    pub versions: &'static [&'static str],
    /// Text that must appear as written, tying each version to what it is the version of.
    pub pinned: &'static [&'static str],
}

/// Every composite action that downloads, with what it may download. An action that downloads
/// and is missing here fails (SEC-081).
pub const DOWNLOADS: &[Downloads] = &[
    Downloads {
        action: ".github/actions/install-tools/action.yml",
        prefixes: &[
            "https://github.com/nextest-rs/nextest/releases/download/",
            "https://github.com/EmbarkStudios/cargo-deny/releases/download/",
            "https://github.com/trunk-rs/trunk/releases/download/",
            "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/",
            "https://github.com/WebAssembly/binaryen/releases/download/",
            "https://github.com/jrsoftware/issrc/releases/download/",
        ],
        // Trunk, wasm-bindgen and Binaryen also equal the versions in
        // apps/firecraft-web/Trunk.toml, which `cargo xtask wasm` checks on the installed tools.
        // Inno Setup also equals the version packaging/windows/firecraft.iss accepts.
        versions: &["0.9.154", "0.22.3", "0.22.2", "0.2.130", "6.7.1"],
        pinned: &[
            "/releases/download/cargo-nextest-0.9.154/cargo-nextest-0.9.154-",
            "/releases/download/0.22.3/cargo-deny-0.22.3-",
            "/releases/download/v0.22.2/trunk-",
            "/releases/download/0.2.130/wasm-bindgen-0.2.130-",
            "/releases/download/version_131/binaryen-version_131-",
            "/releases/download/is-6_7_1/innosetup-6.7.1.exe",
        ],
    },
    Downloads {
        action: ".github/actions/install-emulators/action.yml",
        prefixes: &[
            // The standalone Firebase CLI binaries of a firebase-tools release.
            "https://github.com/firebase/firebase-tools/releases/download/",
            // The emulator JARs, from where the pinned CLI itself would fetch them.
            "https://storage.googleapis.com/firebase-preview-drop/emulator",
        ],
        versions: &["15.26.0", "1.22.0", "4.11.2", "1.1.3"],
        pinned: &[
            "version=15.26.0",
            "cloud-firestore-emulator-v1.22.0.jar",
            "firebase-database-emulator-v4.11.2.jar",
            "cloud-storage-rules-runtime-v1.1.3.jar",
        ],
    },
];

/// A version written in an action that must equal a constant in the Rust sources, so that the
/// code and the pipeline use the same tool.
pub struct VersionPin {
    pub action: &'static str,
    /// The shell variable the action assigns the version to (`name=X.Y.Z`).
    pub variable: &'static str,
    pub source: &'static str,
    /// The constant, written as `pub const NAME: &str = "X.Y.Z";`.
    pub constant: &'static str,
}

pub const VERSION_PINS: &[VersionPin] = &[VersionPin {
    action: ".github/actions/install-emulators/action.yml",
    variable: "version",
    source: "crates/testkit/src/emulators/cli.rs",
    constant: "FIREBASE_CLI_VERSION",
}];

/// The only commands that may run with `sudo`, each in one file, as written on its line.
pub const SUDO_COMMANDS: &[(&str, &str)] = &[
    // The macOS Firebase CLI is built for x86-64; Apple silicon runners need Rosetta 2 for it.
    (
        ".github/actions/install-emulators/action.yml",
        "sudo softwareupdate --install-rosetta --agree-to-license",
    ),
];

/// The gate: the step of `checks.yml` that runs every required check, exactly as written there.
pub const GATE_COMMAND: &str = "cargo xtask ci --strict";

/// Every script a `run:` step of `checks.yml` may have, each exactly as written, line for line
/// (leading and trailing spaces of a line aside). Anything else is refused, whatever it runs, so
/// that a test can only run inside `cargo xtask`, which writes the reports the trace reads; a new
/// or changed command is a reviewed change to this list (QA-030, QA-093).
pub const CHECKS_SCRIPTS: &[&str] = &[
    "rustup toolchain install\nrustc --version\ncargo --version",
    "rustup toolchain install",
    GATE_COMMAND,
    "cargo xtask wasm",
    // On the image's virtual display: headless Firefox on Linux offers no WebGL (KC-230).
    "xvfb-run -a cargo xtask wasm smoke --browser firefox",
];

/// Every environment variable `checks.yml` may set, at any level. A variable can change what a
/// command of [`CHECKS_SCRIPTS`] runs (`CARGO_ALIAS_XTASK`, `RUSTC_WRAPPER`, `CARGO_TARGET_DIR`
/// and many more), so a new one is a reviewed change to this list.
pub const CHECKS_ENV: &[&str] = &[
    "CARGO_TERM_COLOR",
    "CARGO_INCREMENTAL",
    "RUST_BACKTRACE",
    "XTASK_SECRETS_SINCE",
    // Read by the web smoke tests: start the browser with a window, on a display.
    "FIRECRAFT_WEB_HEADED",
];

/// The only lines of a composite action's scripts that may start cargo or cargo-nextest:
/// (action, line, as written once trimmed). The actions install tools and may show their
/// versions; anything more, such as a test run, belongs in `cargo xtask` (QA-030).
pub const ACTION_CARGO_LINES: &[(&str, &str)] = &[
    (
        ".github/actions/install-tools/action.yml",
        "nextest) cargo nextest --version ;;",
    ),
    (
        ".github/actions/install-tools/action.yml",
        "deny) cargo deny --version ;;",
    ),
];

/// The shared checks workflow, as the others call it.
const CHECKS_WORKFLOW: &str = "./.github/workflows/checks.yml";
/// The packaging workflow, as the others call it (rule 12).
const PACKAGE_WORKFLOW: &str = "./.github/workflows/package.yml";
/// The only workflows that call [`PACKAGE_WORKFLOW`], each once, with the value of its `upload`
/// input: `main.yml` packages every commit of `main` as a dry run whose artifacts are thrown away
/// (SEC-084), and `release.yml` keeps them for the release (REL-010).
pub const PACKAGE_CALLERS: &[(&str, &str)] = &[("main.yml", "false"), ("release.yml", "true")];
/// Where `package.yml` may upload from: the output directory of `cargo xtask package`.
const PACKAGE_OUTPUT: &str = "target/package/out/";
/// The jobs of `release.yml` that a job in the `release` environment must wait for (REL-041):
/// the tag verification, the checks, and the artifacts with their checksums.
const RELEASE_GATES: &[&str] = &["verify-tag", "checks", "package", "attest"];

const WORKFLOWS_DIR: &str = ".github/workflows";
const ACTIONS_DIR: &str = ".github/actions";
const NEXTEST_CONFIG: &str = ".config/nextest.toml";

pub fn run() -> Result<(), String> {
    let root = process::workspace_root()?;
    let mut findings = Vec::new();
    let mut read = 0_usize;

    let mut names: Vec<String> = Vec::new();
    let entries = std::fs::read_dir(root.join(WORKFLOWS_DIR))
        .map_err(|error| format!("cannot read {WORKFLOWS_DIR}: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {WORKFLOWS_DIR}: {error}"))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    for name in &names {
        let display = format!("{WORKFLOWS_DIR}/{name}");
        let path = root.join(WORKFLOWS_DIR).join(name);
        if !path.is_file() || !(name.ends_with(".yml") || name.ends_with(".yaml")) {
            findings.push(finding(
                &display,
                1,
                "QA-094",
                "only workflow files (`.yml`) belong here; this one is not read as a workflow",
            ));
            continue;
        }
        let text = read_text(&path, &display)?;
        findings.extend(check_workflow(name, &text));
        read = read.saturating_add(1);
    }
    for (name, _) in TRIGGERS {
        if !names.iter().any(|present| present == name) {
            findings.push(finding(
                &format!("{WORKFLOWS_DIR}/{name}"),
                1,
                "QA-090",
                "this workflow is missing; the TRIGGERS table in xtask/src/workflows.rs expects it",
            ));
        }
    }

    let mut actions = Vec::new();
    collect_actions(&root.join(ACTIONS_DIR), ACTIONS_DIR, &mut actions)?;
    actions.sort();
    let mut texts: BTreeMap<&str, String> = BTreeMap::new();
    for (path, display) in &actions {
        let text = read_text(path, display)?;
        findings.extend(check_action(display, &text));
        texts.insert(display, text);
        read = read.saturating_add(1);
    }
    for downloads in DOWNLOADS {
        if !texts.contains_key(downloads.action) {
            findings.push(finding(
                downloads.action,
                1,
                "SEC-081",
                "this action is missing; the DOWNLOADS table in xtask/src/workflows.rs expects it",
            ));
        }
    }
    for pin in VERSION_PINS {
        let Some(action) = texts.get(pin.action) else {
            continue;
        };
        let source = read_text(&root.join(pin.source), pin.source)?;
        findings.extend(check_version_pin(pin, action, &source));
    }

    let nextest = root.join(NEXTEST_CONFIG);
    let text = read_text(&nextest, NEXTEST_CONFIG)?;
    findings.extend(check_nextest(NEXTEST_CONFIG, &text));
    read = read.saturating_add(1);

    if findings.is_empty() {
        println!("workflows: {read} files follow SEC-083, QA-070 and the workflow tables");
        Ok(())
    } else {
        for found in &findings {
            eprintln!("workflows: {found}");
        }
        Err(format!(
            "{} problem(s) in the workflow files; see the rules in xtask/src/workflows.rs",
            findings.len()
        ))
    }
}

fn read_text(path: &Path, display: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| format!("cannot read {display}: {error}"))
}

/// Every `action.yml` (or `action.yaml`) under `dir`, with its path from the repository root.
fn collect_actions(
    dir: &Path,
    display: &str,
    out: &mut Vec<(std::path::PathBuf, String)>,
) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|error| format!("cannot read {display}: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {display}: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let shown = format!("{display}/{name}");
        if path.is_dir() {
            collect_actions(&path, &shown, out)?;
        } else if name == "action.yml" || name == "action.yaml" {
            out.push((path, shown));
        }
    }
    Ok(())
}

fn finding(file: &str, line: usize, requirement: &'static str, message: &str) -> Finding {
    Finding {
        file: file.to_owned(),
        line,
        requirement,
        message: message.to_owned(),
    }
}

/// What a check of one file collects.
struct Context<'a> {
    /// The file name, as the tables name it (`pr.yml`, or an action's path).
    name: &'a str,
    /// The path shown in findings.
    display: String,
    /// Whether the workflow can be started by hand, so that its inputs are an outsider's text.
    dispatch: bool,
    /// The environment of each job that names one.
    environments: BTreeMap<String, String>,
    findings: Vec<Finding>,
}

impl Context<'_> {
    fn add(&mut self, line: usize, requirement: &'static str, message: impl Into<String>) {
        self.findings.push(Finding {
            file: self.display.clone(),
            line,
            requirement,
            message: message.into(),
        });
    }
}

/// Checks one workflow file. `name` is its file name under `.github/workflows/`.
pub fn check_workflow(name: &str, text: &str) -> Vec<Finding> {
    let mut context = Context {
        name,
        display: format!("{WORKFLOWS_DIR}/{name}"),
        dispatch: false,
        environments: BTreeMap::new(),
        findings: Vec::new(),
    };
    let root = match yaml::parse(text) {
        Ok(root) => root,
        Err(error) => {
            context.add(error.line, "SEC-083", error.message);
            return context.findings;
        }
    };
    if !root.is_mapping() {
        context.add(
            root.line,
            "SEC-083",
            "a workflow is a mapping at the top level",
        );
        return context.findings;
    }
    check_triggers(&mut context, &root);
    match root.get("permissions") {
        Some(permissions) if permissions.is_mapping() && permissions.entries().is_empty() => {}
        Some(permissions) => context.add(
            permissions.line,
            "SEC-083",
            "the top-level permissions must be `{}`, so that every job states its own",
        ),
        None => context.add(
            1,
            "SEC-083",
            "the workflow has no top-level `permissions: {}`, so jobs that state none would get \
             the repository's default token permissions",
        ),
    }
    let jobs = root.get("jobs");
    match jobs {
        Some(jobs) if jobs.is_mapping() && !jobs.entries().is_empty() => {
            for (id, job) in jobs.entries() {
                if let Some(environment) = job.get("environment").and_then(environment_name) {
                    context
                        .environments
                        .insert(id.text.clone(), environment.to_owned());
                }
            }
            for (id, job) in jobs.entries() {
                check_job(&mut context, &id.text, id.line, job);
            }
        }
        _ => context.add(1, "SEC-083", "the workflow has no jobs"),
    }
    walk(&mut context, &root, &mut Vec::new());
    check_contents(&mut context, &root);
    context.findings
}

/// Checks one composite action file. `display` is its path from the repository root.
pub fn check_action(display: &str, text: &str) -> Vec<Finding> {
    let mut context = Context {
        name: display,
        display: display.to_owned(),
        dispatch: false,
        environments: BTreeMap::new(),
        findings: Vec::new(),
    };
    let root = match yaml::parse(text) {
        Ok(root) => root,
        Err(error) => {
            context.add(error.line, "SEC-083", error.message);
            return context.findings;
        }
    };
    let runs = root.get("runs");
    let using = runs.and_then(|runs| runs.get("using"));
    if using.and_then(Node::text) != Some("composite") {
        context.add(
            using.or(runs).map_or(1, |node| node.line),
            "SEC-083",
            "only composite actions are accepted: a Docker or JavaScript action runs code that \
             this check cannot read",
        );
    }
    let steps = runs.and_then(|runs| runs.get("steps"));
    let mut scripts: Vec<&Node> = Vec::new();
    for step in steps.map(Node::items).unwrap_or_default() {
        check_step(&mut context, step);
        if let Some(script) = step.get("run") {
            scripts.push(script);
        }
    }
    walk(&mut context, &root, &mut Vec::new());
    check_downloads(&mut context, &scripts);
    check_action_cargo(&mut context, &scripts);
    context.findings
}

/// The name of a job's environment, written as a name or as `{ name: … }`.
fn environment_name(node: &Node) -> Option<&str> {
    node.text()
        .or_else(|| node.get("name").and_then(Node::text))
}

// Rule 3: triggers.

fn check_triggers(context: &mut Context<'_>, root: &Node) {
    let Some(on) = root.get("on") else {
        context.add(1, "SEC-083", "the workflow has no `on:` triggers");
        return;
    };
    let events: Vec<(&str, usize, Option<&Node>)> = match &on.value {
        Value::Scalar(text, _) => vec![(text.as_str(), on.line, None)],
        Value::Sequence(items) => items
            .iter()
            .map(|item| (item.text().unwrap_or_default(), item.line, None))
            .collect(),
        Value::Mapping(entries) => entries
            .iter()
            .map(|(key, value)| (key.text.as_str(), key.line, Some(value)))
            .collect(),
    };
    context.dispatch = events
        .iter()
        .any(|(event, _, _)| *event == "workflow_dispatch");
    let table = TRIGGERS
        .iter()
        .find(|(file, _)| *file == context.name)
        .map(|(_, triggers)| *triggers);
    for (event, line, config) in &events {
        if REFUSED_TRIGGERS.contains(event) {
            context.add(
                *line,
                "SEC-083",
                format!(
                    "the trigger `{event}` is refused: it runs with this repository's token and \
                     secrets on behalf of code or events that someone else controls"
                ),
            );
            continue;
        }
        let Some(table) = table else { continue };
        let Some(rule) = table.iter().find(|rule| rule.event == *event) else {
            context.add(
                *line,
                "QA-094",
                format!(
                    "the trigger `{}` is not one that the TRIGGERS table in \
                     xtask/src/workflows.rs gives this workflow",
                    printable(event)
                ),
            );
            continue;
        };
        check_trigger_config(context, rule, *line, *config);
    }
    let Some(table) = table else {
        context.add(
            1,
            "QA-094",
            "this workflow is not in the TRIGGERS table in xtask/src/workflows.rs; a new workflow \
             is added there, with its triggers, in a reviewed change",
        );
        return;
    };
    for rule in table {
        if !events.iter().any(|(event, _, _)| *event == rule.event) {
            context.add(
                on.line,
                "QA-090",
                format!(
                    "the trigger `{}` that the TRIGGERS table gives this workflow is missing",
                    rule.event
                ),
            );
        }
    }
}

fn check_trigger_config(
    context: &mut Context<'_>,
    rule: &Trigger,
    line: usize,
    config: Option<&Node>,
) {
    let event = rule.event;
    let config = config.filter(|config| !config.is_null());
    if event == "schedule" {
        let well_formed = config.is_some_and(|config| {
            config.is_sequence()
                && config.items().iter().all(|item| {
                    item.entries().len() == 1 && item.get("cron").and_then(Node::text).is_some()
                })
        });
        if !well_formed {
            context.add(
                line,
                "QA-090",
                "`schedule` must be a list of `cron:` entries",
            );
        }
        return;
    }
    let entries = match config {
        None => &[][..],
        Some(config) if config.is_mapping() => config.entries(),
        Some(config) => {
            context.add(
                config.line,
                "QA-094",
                format!("the settings of `{event}` must be a mapping"),
            );
            return;
        }
    };
    for (key, value) in entries {
        let expected = match key.text.as_str() {
            "branches" => rule.branches,
            "tags" => rule.tags,
            other if rule.keys.contains(&other) => continue,
            _ => None,
        };
        let Some(expected) = expected else {
            context.add(
                key.line,
                "QA-094",
                format!(
                    "`{event}` may not have `{}` here (see the TRIGGERS table in \
                     xtask/src/workflows.rs)",
                    printable(&key.text)
                ),
            );
            continue;
        };
        if value.scalar_list().as_deref() != Some(expected) {
            context.add(
                value.line,
                "QA-094",
                format!(
                    "`{event}` must have exactly `{}: [{}]`",
                    key.text,
                    expected.join(", ")
                ),
            );
        }
    }
    for (filter, expected) in [("branches", rule.branches), ("tags", rule.tags)] {
        if let Some(expected) = expected
            && !entries.iter().any(|(key, _)| key.text == filter)
        {
            context.add(
                line,
                "QA-094",
                format!(
                    "`{event}` must have exactly `{filter}: [{}]`",
                    expected.join(", ")
                ),
            );
        }
    }
}

// Rules 2 and 8: jobs.

fn check_job(context: &mut Context<'_>, id: &str, line: usize, job: &Node) {
    if !job.is_mapping() {
        context.add(line, "SEC-083", "a job is a mapping");
        return;
    }
    match job.get("permissions") {
        Some(permissions) => check_permissions(context, id, permissions),
        None => context.add(
            line,
            "SEC-083",
            format!("the job `{id}` does not state its `permissions`"),
        ),
    }
    if let Some(key) = job.key("continue-on-error") {
        context.add(
            key.line,
            "QA-070",
            "`continue-on-error` is refused: a failure must fail the run",
        );
    }
    if let Some(uses) = job.get("uses") {
        check_uses(context, uses);
    }
    let Some(steps) = job.get("steps") else {
        return;
    };
    if !steps.is_sequence() {
        context.add(steps.line, "SEC-083", "`steps` is a list");
    }
    match job.get("timeout-minutes") {
        Some(timeout)
            if timeout
                .plain()
                .and_then(|text| text.parse::<u32>().ok())
                .is_some_and(|minutes| minutes > 0) => {}
        Some(timeout) => context.add(
            timeout.line,
            "QA-070",
            "`timeout-minutes` must be a positive whole number",
        ),
        None => context.add(
            line,
            "QA-070",
            format!("the job `{id}` has no `timeout-minutes`, so a hung step runs for six hours"),
        ),
    }
    check_runs_on(context, id, line, job);
    for step in steps.items() {
        check_step(context, step);
    }
}

fn check_permissions(context: &mut Context<'_>, job: &str, permissions: &Node) {
    if !permissions.is_mapping() {
        let shown = permissions.text().map(printable).unwrap_or_default();
        context.add(
            permissions.line,
            "SEC-083",
            format!(
                "the permissions of `{job}` must be a mapping of scopes; `{shown}` is refused \
                 (`write-all` and `read-all` grant far more than any job needs)"
            ),
        );
        return;
    }
    for (scope, level) in permissions.entries() {
        let level_text = level.text().unwrap_or_default();
        if !matches!(level_text, "read" | "write" | "none") {
            context.add(
                level.line,
                "SEC-083",
                format!(
                    "`{}` must be `read`, `write` or `none`",
                    printable(&scope.text)
                ),
            );
            continue;
        }
        let granted = level_text == "none"
            || (scope.text == "contents" && level_text == "read")
            || GRANTS.iter().any(|grant| {
                grant.file == context.name
                    && grant.job == job
                    && grant.scope == scope.text
                    && grant.level == level_text
            });
        if !granted {
            context.add(
                scope.line,
                "SEC-083",
                format!(
                    "`{}: {level_text}` is not granted to the job `{job}`: only `contents: read` \
                     is, unless the GRANTS table in xtask/src/workflows.rs lists it",
                    printable(&scope.text)
                ),
            );
        }
    }
}

fn check_runs_on(context: &mut Context<'_>, id: &str, line: usize, job: &Node) {
    let Some(runs_on) = job.get("runs-on") else {
        context.add(
            line,
            "QA-091",
            format!("the job `{id}` runs steps but has no `runs-on`"),
        );
        return;
    };
    match runs_on.text() {
        Some(label) if RUNNER_IMAGES.contains(&label) => {}
        Some("${{ matrix.os }}") => {
            let matrix = job
                .get("strategy")
                .and_then(|strategy| strategy.get("matrix"));
            let Some(os) = matrix.and_then(|matrix| matrix.get("os")) else {
                context.add(
                    runs_on.line,
                    "QA-091",
                    "`runs-on: ${{ matrix.os }}` needs `strategy.matrix.os`",
                );
                return;
            };
            let mut labels: Vec<(&str, usize)> = Vec::new();
            if os.is_sequence() {
                for item in os.items() {
                    labels.push((item.text().unwrap_or_default(), item.line));
                }
            } else {
                context.add(os.line, "QA-091", "`matrix.os` must be a list of images");
            }
            for item in matrix
                .and_then(|matrix| matrix.get("include"))
                .map(Node::items)
                .unwrap_or_default()
            {
                if let Some(os) = item.get("os") {
                    labels.push((os.text().unwrap_or_default(), os.line));
                }
            }
            for (label, line) in labels {
                if !RUNNER_IMAGES.contains(&label) {
                    context.add(
                        line,
                        "QA-091",
                        format!(
                            "`{}` is not a pinned image on RUNNER_IMAGES in \
                             xtask/src/workflows.rs",
                            printable(label)
                        ),
                    );
                }
            }
        }
        Some(label) => context.add(
            runs_on.line,
            "QA-091",
            format!(
                "`runs-on: {}` is not a pinned image on RUNNER_IMAGES in xtask/src/workflows.rs \
                 (no `-latest` label, no self-hosted runner)",
                printable(label)
            ),
        ),
        None => context.add(
            runs_on.line,
            "QA-091",
            "`runs-on` must be one image label, not a list or a group",
        ),
    }
}

// Rules 1, 4, 6 and 7: steps.

fn check_step(context: &mut Context<'_>, step: &Node) {
    if !step.is_mapping() {
        context.add(step.line, "SEC-083", "a step is a mapping");
        return;
    }
    if let Some(key) = step.key("continue-on-error") {
        context.add(
            key.line,
            "QA-070",
            "`continue-on-error` is refused: a failure must fail the run",
        );
    }
    if let Some(script) = step.get("run") {
        match script.text() {
            Some(text) => {
                if let Some(at) = text.find("${{") {
                    context.add(
                        content_line(script, text, at),
                        "SEC-083",
                        "an expression `${{ … }}` in a `run:` script is refused: it is pasted into \
                         the script before the shell reads it; pass the value through `env:`",
                    );
                }
                check_sudo(context, script, text);
            }
            None => context.add(script.line, "SEC-083", "`run` must be a script (text)"),
        }
    }
    let Some(uses) = step.get("uses") else {
        return;
    };
    let Some(action) = check_uses(context, uses) else {
        return;
    };
    if action.repository == "actions/cache" {
        context.add(
            uses.line,
            "SEC-083",
            "`actions/cache` is refused: a cache saved by one run is trusted by every later run \
             that restores it",
        );
    }
    let with = step.get("with");
    if let Some(cache) = with.and_then(|with| with.get("cache"))
        && !matches!(cache.text(), Some("false" | ""))
    {
        context.add(
            cache.line,
            "SEC-083",
            "the `cache` input of an action is refused, for the same reason as `actions/cache`",
        );
    }
    if action.repository == "actions/checkout" && action.path.is_empty() {
        let persist = with.and_then(|with| with.get("persist-credentials"));
        if persist.and_then(Node::plain) != Some("false") {
            context.add(
                persist.map_or(uses.line, |node| node.line),
                "SEC-083",
                "`actions/checkout` must set `persist-credentials: false`, so that the token is \
                 not left in the checkout for later steps to read",
            );
        }
    }
}

/// The line of byte `at` of a scalar's text.
fn content_line(node: &Node, text: &str, at: usize) -> usize {
    let before = text.get(..at).unwrap_or_default();
    let breaks = before.matches('\n').count();
    // A block scalar's content starts on the line after its indicator.
    let first = match node.value {
        Value::Scalar(_, Style::Literal | Style::Folded) => node.line.saturating_add(1),
        _ => node.line,
    };
    first.saturating_add(breaks)
}

/// A remote action, as `uses:` names it.
struct Action<'a> {
    /// `owner/repository`.
    repository: String,
    /// The path inside the repository, empty for its root.
    path: &'a str,
}

/// Rule 1. Returns the remote action that `uses:` names, if it names a well-formed one.
fn check_uses<'a>(context: &mut Context<'_>, uses: &'a Node) -> Option<Action<'a>> {
    let Some(text) = uses.text() else {
        context.add(uses.line, "SEC-083", "`uses` must be text");
        return None;
    };
    if text.starts_with("docker://") {
        context.add(
            uses.line,
            "SEC-083",
            "a Docker image is refused: it is not pinned by a commit and its contents cannot be \
             reviewed here",
        );
        return None;
    }
    if let Some(local) = text.strip_prefix("./") {
        if local.split('/').any(|part| part == "..") || text.contains("${{") {
            context.add(
                uses.line,
                "SEC-083",
                "a local action must be a plain path inside the repository",
            );
        }
        return None;
    }
    let refused = |context: &mut Context<'_>, why: &str| {
        context.add(
            uses.line,
            "SEC-083",
            format!("`uses: {}` is refused: {why}", printable(text)),
        );
    };
    let Some((target, reference)) = text.split_once('@') else {
        refused(
            context,
            "it is not pinned by a commit hash (`owner/repository@<hash>`)",
        );
        return None;
    };
    let mut parts = target.splitn(3, '/');
    let owner = parts.next().unwrap_or_default();
    let repository = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    if owner.is_empty() || repository.is_empty() {
        refused(context, "it does not name `owner/repository`");
        return None;
    }
    if !ALLOWED_OWNERS.contains(&owner) {
        refused(
            context,
            &format!(
                "the owner is not on ALLOWED_OWNERS ({}) in xtask/src/workflows.rs",
                ALLOWED_OWNERS.join(", ")
            ),
        );
        return None;
    }
    let is_hash = reference.len() == 40
        && reference
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if !is_hash {
        refused(
            context,
            "it must be pinned by a full commit hash, exactly 40 lower-case hexadecimal \
             characters; a tag, a branch or a short hash can be moved",
        );
        return None;
    }
    Some(Action {
        repository: format!("{owner}/{repository}"),
        path,
    })
}

// Rules 4 and 5: expressions and secrets, everywhere in the file.

/// Visits every node. `place` is the path of keys from the top, with `[*]` for a sequence item.
fn walk(context: &mut Context<'_>, node: &Node, place: &mut Vec<String>) {
    match &node.value {
        Value::Mapping(entries) => {
            let in_step = place.last().is_some_and(|last| last == "[*]")
                && place
                    .len()
                    .checked_sub(2)
                    .and_then(|at| place.get(at))
                    .is_some_and(|parent| parent == "steps");
            for (key, value) in entries {
                if key.text == "secrets" {
                    check_secret(context, place, key.line, "the key `secrets`");
                }
                // A step's script is refused whole if it holds any expression (check_step).
                if in_step && key.text == "run" {
                    continue;
                }
                place.push(key.text.clone());
                if key.text == "if"
                    && let Some(text) = value.text()
                    && !text.contains("${{")
                {
                    // `if:` is an expression even without `${{ }}`.
                    check_expression(context, place, value.line, text);
                } else {
                    walk(context, value, place);
                }
                place.pop();
            }
        }
        Value::Sequence(items) => {
            place.push(String::from("[*]"));
            for item in items {
                walk(context, item, place);
            }
            place.pop();
        }
        Value::Scalar(text, _) => {
            for (at, expression) in expressions(text) {
                check_expression(context, place, content_line(node, text, at), expression);
            }
        }
    }
}

/// The place as the exception table writes it.
fn render_place(place: &[String]) -> String {
    place.join(".").replace(".[*]", "[*]")
}

/// The job a place is in, if any.
fn job_of(place: &[String]) -> Option<&str> {
    match place {
        [jobs, job, ..] if jobs == "jobs" => Some(job),
        _ => None,
    }
}

fn check_secret(context: &mut Context<'_>, place: &[String], line: usize, what: &str) {
    let allowed = job_of(place).is_some_and(|job| {
        context.environments.get(job).is_some_and(|environment| {
            SECRET_GRANTS
                .iter()
                .any(|(file, granted_job, granted_environment)| {
                    *file == context.name
                        && *granted_job == job
                        && granted_environment == environment
                })
        })
    });
    if !allowed {
        context.add(
            line,
            "SEC-083",
            format!(
                "{what} is refused: no job may use a secret until SECRET_GRANTS in \
                 xtask/src/workflows.rs names the job and the protected environment that holds it"
            ),
        );
    }
}

fn check_expression(context: &mut Context<'_>, place: &[String], line: usize, expression: &str) {
    for path in context_paths(expression) {
        let text = path.text();
        if path.segments.first().is_some_and(|root| root == "secrets") {
            check_secret(context, place, line, &format!("`{text}`"));
            continue;
        }
        let Some(reason) = untrusted(&path, context.dispatch) else {
            continue;
        };
        let rendered = render_place(place);
        let excepted = EXPRESSION_EXCEPTIONS.iter().any(|(file, at, expression)| {
            *file == context.name && *at == rendered && *expression == text && !path.dynamic
        });
        if !excepted {
            context.add(
                line,
                "SEC-083",
                format!(
                    "`{}` at `{}` is refused: {reason}; list the exact expression and place in \
                     EXPRESSION_EXCEPTIONS in xtask/src/workflows.rs if it is needed",
                    printable(&text),
                    printable(&rendered)
                ),
            );
        }
    }
}

/// Why a context path reads text that an outsider chose, if it does.
fn untrusted(path: &ContextPath, dispatch: bool) -> Option<&'static str> {
    let mut segments = path.segments.iter().map(String::as_str);
    match (segments.next(), segments.next()) {
        (Some("github"), None) => Some(
            "the whole `github` context includes the event, which whoever triggered the run wrote",
        ),
        (Some("github"), Some("event" | "*")) => {
            if !path.dynamic && SAFE_EVENT_FIELDS.contains(&path.text().as_str()) {
                None
            } else {
                Some("the event carries text that whoever triggered the run wrote")
            }
        }
        (Some("github"), Some("head_ref")) => {
            Some("the head branch name is chosen by whoever opened the pull request")
        }
        (Some("inputs"), _) if dispatch => {
            Some("the inputs of `workflow_dispatch` are typed by whoever starts the run")
        }
        _ => None,
    }
}

/// The `${{ … }}` expressions of a text, with the byte offset of each, and their contents.
pub fn expressions(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut offset = 0_usize;
    while let Some(rest) = text.get(offset..) {
        let Some(found) = rest.find("${{") else {
            break;
        };
        let start = offset.saturating_add(found);
        let body_start = start.saturating_add(3);
        let body = text.get(body_start..).unwrap_or_default();
        // The end is the first `}}` outside a quoted string.
        let mut quoted = false;
        let mut end = None;
        let mut previous_brace = false;
        for (at, character) in body.char_indices() {
            match character {
                '\'' => {
                    quoted = !quoted;
                    previous_brace = false;
                }
                '}' if !quoted => {
                    if previous_brace {
                        end = Some(at.saturating_sub(1));
                        break;
                    }
                    previous_brace = true;
                }
                _ => previous_brace = false,
            }
        }
        match end {
            Some(end) => {
                out.push((start, body.get(..end).unwrap_or_default()));
                offset = body_start.saturating_add(end).saturating_add(2);
            }
            None => {
                // An unterminated expression is read to the end, so that nothing hides after it.
                out.push((start, body));
                break;
            }
        }
    }
    out
}

/// A property path in an expression, such as `github.event.pull_request.title`, lower-cased
/// because contexts are case-insensitive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextPath {
    pub segments: Vec<String>,
    /// Some part is indexed by a computed value (`github[format(…)]`), so its name is unknown.
    pub dynamic: bool,
}

impl ContextPath {
    pub fn text(&self) -> String {
        self.segments.join(".")
    }
}

/// Every context path in an expression. Function names and the contents of string literals are
/// not paths; `a['b']` is read as `a.b`.
pub fn context_paths(expression: &str) -> Vec<ContextPath> {
    let chars: Vec<char> = expression.chars().collect();
    let at = |index: usize| chars.get(index).copied();
    let mut out = Vec::new();
    let mut index = 0_usize;
    while let Some(character) = at(index) {
        if character == '\'' {
            index = skip_string(&chars, index).1;
            continue;
        }
        let starts_name = character.is_ascii_alphabetic() || character == '_';
        let after_dot = index
            .checked_sub(1)
            .and_then(at)
            .is_some_and(|previous| previous == '.' || previous.is_ascii_alphanumeric());
        if !starts_name || after_dot {
            index = index.saturating_add(1);
            continue;
        }
        let (name, next) = read_name(&chars, index);
        index = next;
        let mut lookahead = index;
        while at(lookahead).is_some_and(char::is_whitespace) {
            lookahead = lookahead.saturating_add(1);
        }
        if at(lookahead) == Some('(') {
            // A function call, such as `always()` or `format(…)`.
            continue;
        }
        let mut path = ContextPath {
            segments: vec![name],
            dynamic: false,
        };
        loop {
            match at(index) {
                Some('.') => {
                    index = index.saturating_add(1);
                    if at(index) == Some('*') {
                        path.segments.push(String::from("*"));
                        index = index.saturating_add(1);
                        continue;
                    }
                    let (name, next) = read_name(&chars, index);
                    if name.is_empty() {
                        break;
                    }
                    path.segments.push(name);
                    index = next;
                }
                Some('[') => {
                    let mut inner = index.saturating_add(1);
                    while at(inner).is_some_and(char::is_whitespace) {
                        inner = inner.saturating_add(1);
                    }
                    let literal = if at(inner) == Some('\'') {
                        let (value, after) = skip_string(&chars, inner);
                        Some((value, after))
                    } else if at(inner) == Some('*') {
                        Some((String::from("*"), inner.saturating_add(1)))
                    } else {
                        None
                    };
                    let closed = literal.and_then(|(value, mut after)| {
                        while at(after).is_some_and(char::is_whitespace) {
                            after = after.saturating_add(1);
                        }
                        (at(after) == Some(']')).then(|| (value, after.saturating_add(1)))
                    });
                    match closed {
                        Some((value, after)) => {
                            path.segments.push(value.to_lowercase());
                            index = after;
                        }
                        None => {
                            // A computed index: the name it reads is unknown. What is inside the
                            // brackets is scanned as an expression of its own.
                            path.dynamic = true;
                            index = index.saturating_add(1);
                            break;
                        }
                    }
                }
                _ => break,
            }
        }
        out.push(path);
    }
    out
}

/// A name in an expression: letters, digits, `_` and `-`, lower-cased.
fn read_name(chars: &[char], start: usize) -> (String, usize) {
    let mut index = start;
    let mut name = String::new();
    while let Some(&character) = chars.get(index) {
        if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
            name.push(character.to_ascii_lowercase());
            index = index.saturating_add(1);
        } else {
            break;
        }
    }
    (name, index)
}

/// A single-quoted string starting at `start`: its value, and the index after it.
fn skip_string(chars: &[char], start: usize) -> (String, usize) {
    let mut index = start.saturating_add(1);
    let mut value = String::new();
    while let Some(&character) = chars.get(index) {
        index = index.saturating_add(1);
        if character == '\'' {
            if chars.get(index) == Some(&'\'') {
                value.push('\'');
                index = index.saturating_add(1);
            } else {
                break;
            }
        } else {
            value.push(character);
        }
    }
    (value, index)
}

// Rule 9: what the requirements ask the workflows to contain.

pub fn jobs(root: &Node) -> &[(yaml::Key, Node)] {
    root.get("jobs").map(Node::entries).unwrap_or_default()
}

fn steps(job: &Node) -> &[Node] {
    job.get("steps").map(Node::items).unwrap_or_default()
}

/// Whether a job has a step whose whole script is `command`: one line, with nothing before or
/// after it, so that nothing in the script (`|| true`, `; exit 0`, a later line) can discard the
/// command's exit status.
pub fn runs_command(job: &Node, command: &str) -> bool {
    command_step(job, command).is_some()
}

/// The first step of a job whose whole script is `command` (see [`runs_command`]), with its
/// position among the job's steps.
fn command_step<'a>(job: &'a Node, command: &str) -> Option<(usize, &'a Node)> {
    steps(job).iter().enumerate().find(|(_, step)| {
        step.get("run")
            .and_then(Node::text)
            .is_some_and(|script| script.trim() == command)
    })
}

/// Whether a script is, line for line, `allowed`. Spaces at either end of a line do not count;
/// everything else does, blank lines included.
fn script_is(script: &str, allowed: &str) -> bool {
    let script = script.strip_suffix('\n').unwrap_or(script);
    script
        .lines()
        .map(str::trim)
        .eq(allowed.lines().map(str::trim))
}

/// Whether a job has a step that uses the action `prefix` (`owner/repository[/path]@`).
pub fn uses_action<'a>(job: &'a Node, prefix: &str) -> Option<&'a Node> {
    steps(job).iter().find(|step| {
        step.get("uses")
            .and_then(Node::text)
            .is_some_and(|uses| uses.starts_with(prefix))
    })
}

fn check_contents(context: &mut Context<'_>, root: &Node) {
    let jobs_line = root.key("jobs").map_or(1, |key| key.line);
    check_package_calls(context, root, jobs_line);
    match context.name {
        "checks.yml" => {
            check_checks_scripts(context, root);
            let job = jobs(root)
                .iter()
                .find(|(_, job)| runs_command(job, GATE_COMMAND));
            let Some((_, job)) = job else {
                context.add(
                    jobs_line,
                    "QA-093",
                    "no job runs `cargo xtask ci --strict`, the same checks a contributor runs \
                     locally, as the whole script of a step",
                );
                return;
            };
            check_reports(context, job);
            let images: Vec<&str> = job
                .get("strategy")
                .and_then(|strategy| strategy.get("matrix"))
                .and_then(|matrix| matrix.get("os"))
                .and_then(Node::scalar_list)
                .or_else(|| job.get("runs-on").and_then(Node::scalar_list))
                .unwrap_or_default();
            for (prefix, platform) in [
                ("windows-", "Windows"),
                ("macos-", "macOS"),
                ("ubuntu-", "Linux"),
            ] {
                if !images.iter().any(|image| image.starts_with(prefix)) {
                    context.add(
                        job.line,
                        "QA-091",
                        format!(
                            "the job that runs `cargo xtask ci --strict` does not run on {platform}"
                        ),
                    );
                }
            }
        }
        "pr.yml" | "main.yml" => {
            if !jobs(root)
                .iter()
                .any(|(_, job)| job.get("uses").and_then(Node::text) == Some(CHECKS_WORKFLOW))
            {
                context.add(
                    jobs_line,
                    "QA-093",
                    format!("no job calls the shared checks, `{CHECKS_WORKFLOW}`"),
                );
            }
            let codeql = jobs(root).iter().any(|(_, job)| {
                let rust = uses_action(job, "github/codeql-action/init@").is_some_and(|init| {
                    init.get("with")
                        .and_then(|with| with.get("languages"))
                        .and_then(Node::text)
                        .is_some_and(|languages| {
                            languages
                                .split(|c: char| c == ',' || c.is_whitespace())
                                .any(|language| language == "rust")
                        })
                });
                rust && uses_action(job, "github/codeql-action/analyze@").is_some()
            });
            if !codeql {
                context.add(
                    jobs_line,
                    "SEC-088",
                    "no job runs CodeQL for Rust (`github/codeql-action/init` with `languages: \
                     rust`, then `analyze`)",
                );
            }
            if context.name == "pr.yml" {
                check_required_job(context, root, jobs_line);
            }
        }
        "nightly.yml" => {
            if !jobs(root)
                .iter()
                .any(|(_, job)| runs_command(job, "cargo deny --locked check advisories"))
            {
                context.add(
                    jobs_line,
                    "SEC-080",
                    "no job runs `cargo deny --locked check advisories`",
                );
            }
        }
        "release.yml" => {
            check_release_gate(context, root, jobs_line);
            check_release_creation(context, root);
        }
        "package.yml" => check_package(context, root, jobs_line),
        _ => {}
    }
}

/// Rule 12: who calls `package.yml`, and with which `upload`.
fn check_package_calls(context: &mut Context<'_>, root: &Node, jobs_line: usize) {
    let expected = PACKAGE_CALLERS
        .iter()
        .find(|(file, _)| *file == context.name)
        .map(|(_, upload)| *upload);
    let calls: Vec<&(yaml::Key, Node)> = jobs(root)
        .iter()
        .filter(|(_, job)| job.get("uses").and_then(Node::text) == Some(PACKAGE_WORKFLOW))
        .collect();
    let Some(expected) = expected else {
        for (id, _) in calls {
            context.add(
                id.line,
                "SEC-084",
                format!(
                    "the job `{}` calls `{PACKAGE_WORKFLOW}`, which only the workflows on \
                     PACKAGE_CALLERS in xtask/src/workflows.rs may call",
                    printable(&id.text)
                ),
            );
        }
        return;
    };
    let [(id, job)] = calls.as_slice() else {
        context.add(
            jobs_line,
            "SEC-084",
            format!(
                "exactly one job must call `{PACKAGE_WORKFLOW}` (with `upload: {expected}`), so \
                 that what is released is packaged and checked the same way on every commit"
            ),
        );
        return;
    };
    let upload = job
        .get("with")
        .and_then(|with| with.get("upload"))
        .and_then(Node::plain);
    if upload != Some(expected) {
        context.add(
            id.line,
            "SEC-084",
            format!(
                "the job `{}` must call `{PACKAGE_WORKFLOW}` with `upload: {expected}`",
                printable(&id.text)
            ),
        );
    }
}

/// Rule 12, in `package.yml`: `upload` is a required boolean that every upload depends on, the
/// uploads take the packaging output only, and every job that uploads scans it for build paths
/// first.
fn check_package(context: &mut Context<'_>, root: &Node, jobs_line: usize) {
    let input = root
        .get("on")
        .and_then(|on| on.get("workflow_call"))
        .and_then(|call| call.get("inputs"))
        .and_then(|inputs| inputs.get("upload"));
    let boolean = input
        .and_then(|input| input.get("type"))
        .and_then(Node::plain)
        == Some("boolean");
    let required = input
        .and_then(|input| input.get("required"))
        .and_then(Node::plain)
        == Some("true");
    if !boolean || !required || input.is_some_and(|input| input.get("default").is_some()) {
        context.add(
            input.map_or(1, |input| input.line),
            "SEC-084",
            "the input `upload` must be `type: boolean` and `required: true`, with no default, so \
             that every caller says whether the artifacts are kept",
        );
    }
    let mut uploads = 0_usize;
    for (id, job) in jobs(root) {
        let job_uploads: Vec<&Node> = steps(job)
            .iter()
            .filter(|step| {
                step.get("uses")
                    .and_then(Node::text)
                    .is_some_and(|uses| uses.starts_with("actions/upload-artifact@"))
            })
            .collect();
        if job_uploads.is_empty() {
            continue;
        }
        uploads = uploads.saturating_add(job_uploads.len());
        if !runs_command(job, "cargo xtask package verify paths") {
            context.add(
                id.line,
                "SEC-089",
                format!(
                    "the job `{}` uploads artifacts without running `cargo xtask package verify \
                     paths` on them",
                    printable(&id.text)
                ),
            );
        }
        for step in job_uploads {
            let condition = step.get("if").and_then(Node::text);
            if !matches!(condition, Some("inputs.upload" | "${{ inputs.upload }}")) {
                context.add(
                    step.line,
                    "SEC-084",
                    "an upload in `package.yml` must have exactly `if: inputs.upload`, so that a \
                     dry run keeps nothing",
                );
            }
            let paths = step
                .get("with")
                .and_then(|with| with.get("path"))
                .and_then(Node::text)
                .unwrap_or_default();
            let mut listed = paths.lines().map(str::trim).filter(|line| !line.is_empty());
            let mut any = false;
            let outside = listed.any(|path| {
                any = true;
                !path.starts_with(PACKAGE_OUTPUT) || path.contains("..") || path.starts_with('!')
            });
            if outside || !any {
                context.add(
                    step.line,
                    "SEC-084",
                    format!(
                        "an upload in `package.yml` takes files from `{PACKAGE_OUTPUT}` only, \
                         where `cargo xtask package` writes what it has checked"
                    ),
                );
            }
        }
    }
    if uploads == 0 {
        context.add(
            jobs_line,
            "REL-010",
            "no job of `package.yml` uploads the artifacts it builds",
        );
    }
}

/// Rule 12, in `release.yml`: the release is created as a draft of the verified tag, in the
/// `release` environment only.
fn check_release_creation(context: &mut Context<'_>, root: &Node) {
    let mut created = false;
    for (id, job) in jobs(root) {
        for step in steps(job) {
            let Some(script) = step.get("run").and_then(Node::text) else {
                continue;
            };
            let Some(at) = script.find("gh release create") else {
                continue;
            };
            created = true;
            let line = step
                .get("run")
                .map_or(step.line, |node| content_line(node, script, at));
            let in_release =
                context.environments.get(&id.text).map(String::as_str) == Some("release");
            if !in_release {
                context.add(
                    line,
                    "REL-041",
                    format!(
                        "the job `{}` creates a release outside the `release` environment, so \
                         without the owner's approval",
                        printable(&id.text)
                    ),
                );
            }
            // The command, with its continuation lines joined.
            let command: String = script
                .get(at..)
                .unwrap_or_default()
                .split_inclusive('\n')
                .scan(true, |going, line| {
                    let take = *going;
                    *going = line.trim_end().ends_with('\\');
                    take.then_some(line)
                })
                .collect();
            for flag in ["--draft", "--verify-tag"] {
                if !command.split_whitespace().any(|word| word == flag) {
                    context.add(
                        line,
                        "REL-010",
                        format!(
                            "`gh release create` must pass `{flag}`: the release is a draft the \
                             owner publishes, of a tag that already exists"
                        ),
                    );
                }
            }
        }
    }
    if !created {
        context.add(
            1,
            "REL-010",
            "no job of `release.yml` creates the draft release (`gh release create`)",
        );
    }
}

/// What a job must upload so that a failure can be judged after the run: every test report of
/// `cargo xtask ci` and the trace matrix.
fn required_uploads() -> Vec<String> {
    trace::GATE_PROFILES
        .iter()
        .map(|profile| trace::junit_path(profile))
        .chain(std::iter::once(format!("{}/", trace::OUTPUT_DIR)))
        .collect()
}

/// QA-030 and QA-093, in `checks.yml`: every script is one of [`CHECKS_SCRIPTS`], run by `bash`
/// where it is, and every environment variable is one of [`CHECKS_ENV`]. Tests can then run only
/// inside `cargo xtask`, which writes the reports the trace reads, however a test command might be
/// spelled (`cargo  test`, `cargo +stable test`, `X=1 cargo test`, `bash -c '…'`, a script file,
/// `cargo xtask e2e`).
fn check_checks_scripts(context: &mut Context<'_>, root: &Node) {
    for (scope, at) in [("the workflow", root)]
        .into_iter()
        .chain(jobs(root).iter().map(|(_, job)| ("a job", job)))
    {
        if let Some(key) = at.key("defaults") {
            context.add(
                key.line,
                "QA-030",
                format!(
                    "`defaults` is refused for {scope} in checks.yml: a default shell or \
                     working directory changes what every script of CHECKS_SCRIPTS runs"
                ),
            );
        }
        check_checks_env(context, at);
    }
    for (_, job) in jobs(root) {
        for step in steps(job) {
            check_checks_env(context, step);
            let Some(script) = step.get("run") else {
                continue;
            };
            let Some(text) = script.text() else {
                // Rule 4 already reports a script that is not text.
                continue;
            };
            if !CHECKS_SCRIPTS
                .iter()
                .any(|allowed| script_is(text, allowed))
            {
                context.add(
                    script.line,
                    "QA-030",
                    "this script is not one of CHECKS_SCRIPTS in xtask/src/workflows.rs: every \
                     script of checks.yml is one of them, line for line, so that tests run only \
                     inside `cargo xtask`, whose reports the trace matrix reads",
                );
            }
            if step.get("shell").and_then(Node::plain) != Some("bash") {
                context.add(
                    step.get("shell").map_or(script.line, |shell| shell.line),
                    "QA-030",
                    "every script of checks.yml states `shell: bash`, the shell CHECKS_SCRIPTS \
                     are written for",
                );
            }
            if let Some(key) = step.key("working-directory") {
                context.add(
                    key.line,
                    "QA-030",
                    "`working-directory` is refused in checks.yml: from another directory a \
                     script of CHECKS_SCRIPTS could run another `cargo xtask`",
                );
            }
        }
    }
}

/// The `env:` of a workflow, job or step of `checks.yml` sets only variables of [`CHECKS_ENV`].
fn check_checks_env(context: &mut Context<'_>, at: &Node) {
    let Some(env) = at.get("env") else {
        return;
    };
    if !env.is_mapping() {
        context.add(
            env.line,
            "QA-030",
            "`env` in checks.yml must be a mapping of the variables of CHECKS_ENV",
        );
        return;
    }
    for (name, _) in env.entries() {
        if !CHECKS_ENV.contains(&name.text.as_str()) {
            context.add(
                name.line,
                "QA-030",
                format!(
                    "the variable `{}` is not one of CHECKS_ENV in xtask/src/workflows.rs: a \
                     variable can change what the scripts of checks.yml run",
                    printable(&name.text)
                ),
            );
        }
    }
}

/// QA-030, in `checks.yml`: the job of `cargo xtask ci --strict` (`gate`) runs it in a step that
/// nothing can skip, and uploads every report it writes and the trace matrix in a later step,
/// even after a failure.
fn check_reports(context: &mut Context<'_>, gate: &Node) {
    if let Some(key) = gate.key("if") {
        context.add(
            key.line,
            "QA-093",
            "the job that runs `cargo xtask ci --strict` has an `if:` that could skip it",
        );
    }
    let gate_step = command_step(gate, GATE_COMMAND);
    if let Some(key) = gate_step.and_then(|(_, step)| step.key("if")) {
        context.add(
            key.line,
            "QA-093",
            "the step that runs `cargo xtask ci --strict` has an `if:` that could skip it",
        );
    }
    let upload = steps(gate).iter().enumerate().find(|(_, step)| {
        step.get("uses")
            .and_then(Node::text)
            .is_some_and(|uses| uses.starts_with("actions/upload-artifact@"))
    });
    let Some((upload_at, upload)) = upload else {
        context.add(
            gate.line,
            "QA-030",
            "the job that runs `cargo xtask ci --strict` uploads no report: add an \
             `actions/upload-artifact` step after it with every report it writes",
        );
        return;
    };
    if gate_step.is_some_and(|(gate_at, _)| upload_at < gate_at) {
        context.add(
            upload.line,
            "QA-030",
            "the reports are uploaded before `cargo xtask ci --strict` runs, so the upload holds \
             none of this run's reports: move the upload after it",
        );
    }
    let listed = upload
        .get("with")
        .and_then(|with| with.get("path"))
        .and_then(Node::text)
        .unwrap_or_default();
    let listed: BTreeSet<&str> = listed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    for path in required_uploads() {
        if !listed.contains(path.as_str()) {
            context.add(
                gate.line,
                "QA-030",
                format!(
                    "the job that runs `cargo xtask ci --strict` does not upload {path}, which it \
                     writes"
                ),
            );
        }
    }
    if listed.iter().any(|path| path.starts_with('!')) {
        context.add(
            upload.line,
            "QA-030",
            "the upload of the reports has a `!` exclusion, which could take out a report the \
             gate wrote: list the files to upload only",
        );
    }
    let always = upload
        .get("if")
        .and_then(Node::text)
        .is_some_and(|condition| matches!(condition, "always()" | "${{ always() }}"));
    if !always {
        context.add(
            gate.line,
            "QA-030",
            "the reports of `cargo xtask ci --strict` must be uploaded with `if: always()`: they \
             matter most when a check failed",
        );
    }
}

/// QA-090: the one job that branch protection requires.
fn check_required_job(context: &mut Context<'_>, root: &Node, jobs_line: usize) {
    let all = jobs(root);
    let found: Vec<&(yaml::Key, Node)> = all
        .iter()
        .filter(|(_, job)| job.get("name").and_then(Node::text) == Some("Required checks"))
        .collect();
    let [(id, job)] = found.as_slice() else {
        context.add(
            jobs_line,
            "QA-090",
            "exactly one job must be named `Required checks`: branch protection requires it",
        );
        return;
    };
    let needs: BTreeSet<&str> = job
        .get("needs")
        .and_then(Node::scalar_list)
        .unwrap_or_default()
        .into_iter()
        .collect();
    for (other, _) in all {
        if other.text != id.text && !needs.contains(other.text.as_str()) {
            context.add(
                id.line,
                "QA-090",
                format!(
                    "`Required checks` does not need the job `{}`, so a failure there would not \
                     block merging",
                    printable(&other.text)
                ),
            );
        }
    }
    if !matches!(
        job.get("if").and_then(Node::text),
        Some("always()" | "${{ always() }}")
    ) {
        context.add(
            id.line,
            "QA-090",
            "`Required checks` must run with `if: always()`: when a job it needs fails, a skipped \
             required check would count as passed",
        );
    }
    let mut read = BTreeSet::new();
    collect_paths(job, &mut read);
    for needed in &needs {
        let path = format!("needs.{}.result", needed.to_lowercase());
        if !read.contains(&path) {
            context.add(
                id.line,
                "QA-090",
                format!(
                    "`Required checks` does not read `{}` by name",
                    printable(&path)
                ),
            );
        }
    }
}

/// Every context path in the expressions under a node.
fn collect_paths(node: &Node, out: &mut BTreeSet<String>) {
    match &node.value {
        Value::Scalar(text, _) => {
            for (_, expression) in expressions(text) {
                out.extend(context_paths(expression).iter().map(ContextPath::text));
            }
        }
        Value::Sequence(items) => items.iter().for_each(|item| collect_paths(item, out)),
        Value::Mapping(entries) => entries
            .iter()
            .for_each(|(_, value)| collect_paths(value, out)),
    }
}

/// REL-041: the job that publishes waits in the `release` environment, after the tag verification
/// and the checks.
fn check_release_gate(context: &mut Context<'_>, root: &Node, jobs_line: usize) {
    let all = jobs(root);
    for gate in RELEASE_GATES {
        if !all.iter().any(|(id, _)| id.text == *gate) {
            context.add(
                jobs_line,
                "REL-041",
                format!("the release workflow has no job `{gate}`"),
            );
        }
    }
    let gated: Vec<&(yaml::Key, Node)> = all
        .iter()
        .filter(|(_, job)| job.get("environment").and_then(environment_name) == Some("release"))
        .collect();
    if gated.is_empty() {
        context.add(
            jobs_line,
            "REL-041",
            "no job runs in the `release` environment, whose approval publishing waits for",
        );
    }
    for (id, job) in gated {
        let needs = job
            .get("needs")
            .and_then(Node::scalar_list)
            .unwrap_or_default();
        for gate in RELEASE_GATES {
            if !needs.contains(gate) {
                context.add(
                    id.line,
                    "REL-041",
                    format!(
                        "the job `{}` in the `release` environment does not need `{gate}`",
                        printable(&id.text)
                    ),
                );
            }
        }
    }
}

// Rule 10: downloads, versions and `sudo` in composite actions.

/// `sudo` runs only a command that SUDO_COMMANDS lists for this file, exactly as written.
fn check_sudo(context: &mut Context<'_>, script: &Node, text: &str) {
    let mut offset = 0_usize;
    for line in text.split_inclusive('\n') {
        let number = content_line(script, text, offset);
        offset = offset.saturating_add(line.len());
        let command = line.trim();
        if !command.split_whitespace().any(|word| word == "sudo") {
            continue;
        }
        let listed = SUDO_COMMANDS
            .iter()
            .any(|(file, allowed)| *file == context.display && *allowed == command);
        if !listed {
            context.add(
                number,
                "SEC-083",
                "`sudo` is refused here: only a command that SUDO_COMMANDS in \
                 xtask/src/workflows.rs lists for this file, exactly as written, may run as root",
            );
        }
    }
}

/// The programs whose start in an action's script must be listed in [`ACTION_CARGO_LINES`]:
/// cargo, which can run tests in many spellings, and nextest's own program.
const CARGO_PROGRAMS: &[&str] = &["cargo", "cargo-nextest"];

/// Whether a line of shell starts one of [`CARGO_PROGRAMS`] somewhere: a word, split at spaces
/// and shell punctuation and stripped of quotes, whose last path component is one of them, with
/// or without `.exe`. A comment line starts nothing.
fn starts_cargo(line: &str) -> bool {
    let line = line.trim();
    if line.starts_with('#') {
        return false;
    }
    line.split(|c: char| {
        c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '`' | '<' | '>')
    })
    .map(|word| word.replace(['"', '\''], ""))
    .any(|word| {
        let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
        let name = name.strip_suffix(".exe").unwrap_or(name);
        CARGO_PROGRAMS.contains(&name)
    })
}

/// Rule 10: an action's script starts cargo or cargo-nextest only on a line that
/// [`ACTION_CARGO_LINES`] lists for it, exactly as written. A composite action installs tools; a
/// test it ran would never reach the trace matrix (QA-030).
fn check_action_cargo(context: &mut Context<'_>, scripts: &[&Node]) {
    for (number, line) in script_lines(scripts) {
        if !starts_cargo(line) {
            continue;
        }
        let listed = ACTION_CARGO_LINES
            .iter()
            .any(|(file, allowed)| *file == context.display && *allowed == line.trim());
        if !listed {
            context.add(
                number,
                "QA-030",
                "a composite action starts cargo here: only a line that ACTION_CARGO_LINES in \
                 xtask/src/workflows.rs lists for this file, exactly as written, may; tests run \
                 inside `cargo xtask`",
            );
        }
    }
}

/// The lines of the scripts, with their line numbers in the file.
fn script_lines<'a>(scripts: &[&'a Node]) -> Vec<(usize, &'a str)> {
    let mut out = Vec::new();
    for script in scripts {
        let Some(text) = script.text() else { continue };
        let mut offset = 0_usize;
        for line in text.split_inclusive('\n') {
            out.push((
                content_line(script, text, offset),
                line.trim_end_matches(['\n', '\r']),
            ));
            offset = offset.saturating_add(line.len());
        }
    }
    out
}

fn check_downloads(context: &mut Context<'_>, scripts: &[&Node]) {
    let lines = script_lines(scripts);
    let first_line = scripts.first().map_or(1, |script| script.line);
    let table = DOWNLOADS
        .iter()
        .find(|downloads| downloads.action == context.display);

    // The commands, with continuation lines joined.
    let mut commands: Vec<(usize, String)> = Vec::new();
    let mut current = String::new();
    let mut start = 0_usize;
    for (number, line) in &lines {
        if current.is_empty() {
            start = *number;
        }
        match line.strip_suffix('\\') {
            Some(head) => {
                current.push_str(head);
                current.push(' ');
            }
            None => {
                current.push_str(line);
                commands.push((start, std::mem::take(&mut current)));
            }
        }
    }
    if !current.is_empty() {
        commands.push((start, current));
    }

    let mut downloads = false;
    for (number, command) in &commands {
        downloads |= check_download_command(context, *number, command);
    }
    let mut urls = 0_usize;
    for (number, line) in &lines {
        for url in find_urls(line) {
            urls = urls.saturating_add(1);
            check_url(context, *number, &url, table);
        }
        for hash in hashes(line) {
            let valid = hash.len() == 64
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
            if !valid {
                context.add(
                    *number,
                    "SEC-081",
                    "a recorded hash must be a SHA-256: 64 lower-case hexadecimal characters",
                );
            }
        }
    }
    if !downloads && urls == 0 {
        return;
    }
    let Some(table) = table else {
        context.add(
            first_line,
            "SEC-081",
            "this action downloads, but the DOWNLOADS table in xtask/src/workflows.rs does not \
             list what it may download",
        );
        return;
    };
    check_hash_order(context, &lines, first_line);
    let all: String = lines
        .iter()
        .map(|(_, line)| *line)
        .collect::<Vec<_>>()
        .join("\n");
    for (number, line) in &lines {
        for version in versions(line) {
            if !table.versions.contains(&version) {
                context.add(
                    *number,
                    "QA-094",
                    format!(
                        "the version {version} is not one that DOWNLOADS in xtask/src/workflows.rs \
                         expects for this action; a version changes in both places together"
                    ),
                );
            }
        }
    }
    for expected in table.versions.iter().chain(table.pinned) {
        if !all.contains(expected) {
            context.add(
                first_line,
                "QA-094",
                format!(
                    "DOWNLOADS in xtask/src/workflows.rs expects `{expected}` in this action, \
                     and it is not there"
                ),
            );
        }
    }
}

/// The hash of a download is computed after it and compared before the file is used (moved,
/// unpacked or made executable).
fn check_hash_order(context: &mut Context<'_>, lines: &[(usize, &str)], first_line: usize) {
    let position = |predicate: &dyn Fn(&str) -> bool, after: usize| {
        lines
            .iter()
            .enumerate()
            .skip(after)
            .find(|(_, (_, line))| predicate(line.trim_start()))
            .map(|(index, _)| index)
    };
    let is_command = |line: &str, name: &str| line.split_whitespace().any(|word| word == name);
    let Some(download) = position(&|line| is_command(line, "curl"), 0) else {
        return;
    };
    let hashed = position(
        &|line| line.contains("sha256sum ") || line.contains("shasum -a 256 "),
        download,
    );
    let compared = hashed.and_then(|hashed| position(&|line| line.contains("!="), hashed));
    let Some(compared) = compared else {
        context.add(
            lines
                .get(download)
                .map_or(first_line, |(number, _)| *number),
            "SEC-081",
            "the download is not followed by a SHA-256 of the file compared with the recorded \
             hash",
        );
        return;
    };
    let uses = |line: &str| {
        ["tar", "mv", "chmod", "unzip", "install", "cp"]
            .iter()
            .any(|name| is_command(line, name))
            && !line.starts_with('#')
    };
    if let Some(early) = lines
        .iter()
        .take(compared)
        .skip(download)
        .find(|(_, line)| uses(line.trim_start()))
    {
        context.add(
            early.0,
            "SEC-081",
            "a downloaded file is used before its SHA-256 is compared with the recorded hash",
        );
    }
}

/// The URLs on a line: `http://` or `https://` up to a space or a quote.
fn find_urls(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find("http") {
        let candidate = rest.get(at..).unwrap_or_default();
        let lower = candidate.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            let url: String = candidate
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | ';' | '`' | ')'))
                .collect();
            rest = candidate.get(url.len()..).unwrap_or_default();
            out.push(url);
        } else {
            rest = candidate.get(4..).unwrap_or_default();
        }
    }
    out
}

/// What looks like a recorded hash on a line: a value assigned to a name that ends in `sha` or
/// `sha256`, and any run of 32 or more hexadecimal characters.
fn hashes(line: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for word in line.split(|c: char| c.is_whitespace() || matches!(c, ';' | '"' | '\'')) {
        if let Some((name, value)) = word.split_once('=') {
            let name = name.to_ascii_lowercase();
            if name.ends_with("sha") || name.ends_with("sha256") {
                out.push(value);
                continue;
            }
        }
        for token in word.split(|c: char| !c.is_ascii_alphanumeric()) {
            if token.len() >= 32 && token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                out.push(token);
            }
        }
    }
    out
}

/// The version numbers (`X.Y.Z`, digits only) on a line.
fn versions(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for token in line.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let token = token.trim_matches('.');
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() == 3 && parts.iter().all(|part| !part.is_empty()) {
            out.push(token);
        }
    }
    out
}

fn check_url(context: &mut Context<'_>, line: usize, url: &str, table: Option<&Downloads>) {
    if !url.starts_with("https://") {
        context.add(line, "SEC-081", "a download over plain HTTP is refused");
        return;
    }
    let allowed = table
        .is_some_and(|table| table.prefixes.iter().any(|prefix| url.starts_with(prefix)))
        && !url.contains("/../")
        && !url.contains('@');
    if !allowed {
        context.add(
            line,
            "SEC-081",
            format!(
                "`{}` is not a place that DOWNLOADS in xtask/src/workflows.rs lets this action \
                 download from",
                printable(url)
            ),
        );
    }
}

/// A `curl` must refuse plain HTTP, also after a redirect; `wget` is refused. Returns whether the
/// command downloads.
fn check_download_command(context: &mut Context<'_>, line: usize, command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    if words.contains(&"wget") {
        context.add(
            line,
            "SEC-081",
            "`wget` is refused: use `curl` with `--proto '=https' --proto-redir '=https'`",
        );
        return true;
    }
    if !words.contains(&"curl") {
        return false;
    }
    let https_only = |flag: &str| {
        words
            .windows(2)
            .any(|pair| matches!(pair, [name, value] if *name == flag && https_value(value)))
            || words.iter().any(|word| {
                word.strip_prefix(flag)
                    .and_then(|rest| rest.strip_prefix('='))
                    .is_some_and(https_value)
            })
    };
    if !https_only("--proto") || !https_only("--proto-redir") {
        context.add(
            line,
            "SEC-081",
            "`curl` must pass `--proto '=https' --proto-redir '=https'`, so that neither the \
             request nor a redirect can fall back to plain HTTP",
        );
    }
    true
}

fn https_value(value: &str) -> bool {
    matches!(value, "'=https'" | "\"=https\"" | "=https")
}

/// The version an action assigns to `pin.variable` equals the constant `pin.constant` in
/// `pin.source`.
pub fn check_version_pin(pin: &VersionPin, action: &str, source: &str) -> Vec<Finding> {
    let prefix = format!("pub const {}: &str = \"", pin.constant);
    let constant = source.lines().find_map(|line| {
        line.trim()
            .strip_prefix(&prefix)
            .and_then(|rest| rest.split_once('"'))
            .map(|(value, _)| value)
    });
    let assignment = format!("{}=", pin.variable);
    let assigned: Vec<(usize, &str)> = action
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            line.trim()
                .strip_prefix(&assignment)
                .map(|value| (index.saturating_add(1), value.trim()))
        })
        .collect();
    let mut findings = Vec::new();
    let Some(constant) = constant else {
        findings.push(finding(
            pin.source,
            1,
            "QA-094",
            &format!(
                "no `pub const {}: &str = \"…\";` here, which {} must agree with",
                pin.constant, pin.action
            ),
        ));
        return findings;
    };
    if assigned.is_empty() {
        findings.push(finding(
            pin.action,
            1,
            "QA-094",
            &format!(
                "no `{assignment}…` here, which must equal {} in {}",
                pin.constant, pin.source
            ),
        ));
    }
    for (line, value) in assigned {
        if value != constant {
            findings.push(finding(
                pin.action,
                line,
                "QA-094",
                &format!(
                    "`{}{}` differs from {} = \"{}\" in {}; they change together",
                    assignment,
                    printable(value),
                    pin.constant,
                    printable(constant),
                    pin.source
                ),
            ));
        }
    }
    findings
}

// Rule 11: nextest never retries.

pub fn check_nextest(display: &str, text: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut add = |line: usize, message: String| {
        findings.push(Finding {
            file: display.to_owned(),
            line,
            requirement: "QA-070",
            message,
        });
    };
    let table: toml::Table = match text.parse() {
        Ok(table) => table,
        Err(error) => {
            add(1, format!("not valid TOML: {error}"));
            return findings;
        }
    };
    let Some(profiles) = table.get("profile").and_then(toml::Value::as_table) else {
        add(
            1,
            String::from("no `[profile.…]` table: the profiles must be stated"),
        );
        return findings;
    };
    for (name, profile) in profiles {
        let header = header_line(text, name);
        match profile.get("retries") {
            Some(toml::Value::Integer(0)) => {}
            Some(_) => add(
                retries_line(text, header),
                format!(
                    "the profile `{}` retries tests; a test that passes only on a retry is a \
                     defect to quarantine, not a pass (`retries = 0`)",
                    printable(name)
                ),
            ),
            None => add(
                header,
                format!(
                    "the profile `{}` does not state `retries = 0`",
                    printable(name)
                ),
            ),
        }
        let overrides = profile
            .get("overrides")
            .and_then(toml::Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for item in overrides {
            if item
                .get("retries")
                .is_some_and(|retries| retries.as_integer() != Some(0))
            {
                add(
                    retries_line(text, header),
                    format!(
                        "an override of the profile `{}` retries tests (`retries` must be 0)",
                        printable(name)
                    ),
                );
            }
        }
    }
    // The binaries the `ci` profile leaves out are the ones whose every test the trace requires
    // to be ignored (`trace::CI_EXCLUDED_BINARIES`); another filter would let a test that is not
    // ignored go unrun by every row, or run a whole binary of ignored tests by name.
    let expected = trace::ci_default_filter();
    let filter = profiles
        .get(trace::CI_PROFILE)
        .and_then(|profile| profile.get("default-filter"))
        .and_then(toml::Value::as_str);
    if filter != Some(expected.as_str()) {
        findings.push(Finding {
            file: display.to_owned(),
            line: header_line(text, trace::CI_PROFILE),
            requirement: "QA-030",
            message: format!(
                "the `{}` profile must have `default-filter = \"{expected}\"`, built from \
                 CI_EXCLUDED_BINARIES in xtask/src/trace.rs, whose tests the trace requires to be \
                 ignored; change both together",
                trace::CI_PROFILE
            ),
        });
    }
    findings
}

/// The line of the `[profile.<name>]` header, or 1.
fn header_line(text: &str, name: &str) -> usize {
    let header = format!("[profile.{name}]");
    text.lines()
        .position(|line| line.trim() == header)
        .map_or(1, |index| index.saturating_add(1))
}

/// The first line from `from` on that sets `retries`, or `from`.
fn retries_line(text: &str, from: usize) -> usize {
    text.lines()
        .enumerate()
        .skip(from.saturating_sub(1))
        .find(|(_, line)| line.trim_start().starts_with("retries"))
        .map_or(from, |(index, _)| index.saturating_add(1))
}

#[cfg(test)]
mod tests;
