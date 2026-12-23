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
//!    results would never reach the trace matrix. The gate runs in two jobs. The first runs
//!    exactly [`GATE_COMMAND`], alone and with no `if:`, so that nothing discards its exit status
//!    or skips it, on a matrix that is exactly the jobs of `parts::JOBS`, each given its own
//!    parts; those jobs together run every row of `cargo xtask ci` once on every system
//!    (`parts::coverage`). It uploads, in a later step with `if: always()`, the record of its
//!    parts and every report they can write, with no `!` exclusion in the list, under a name of
//!    its own. The second runs exactly [`TRACE_COMMAND`] in the same way, once for each system,
//!    needs the first and has `if: always()`, so that a job of the first that left nothing fails
//!    it; before that it downloads what the first uploaded, and after it uploads the matrix
//!    (QA-030).
//! 10. A composite action downloads only from the places [`DOWNLOADS`] gives it, over HTTPS even
//!     after a redirect, at the versions the table expects, with every recorded hash a SHA-256
//!     that is compared before the file is used; a version that the Rust code also names agrees
//!     with it ([`VERSION_PINS`]); `sudo` runs only the commands of [`SUDO_COMMANDS`]; a line that
//!     reads as starting cargo or cargo-nextest is one of [`ACTION_CARGO_LINES`] (SEC-081, QA-094,
//!     QA-030). That last rule reads words, so a test run spelled otherwise (`ca\rgo`, a variable,
//!     a script file) passes it: what holds an action's scripts is rule 13.
//! 11. No nextest profile retries a test (QA-070), and the `ci` profile leaves out exactly the
//!     test binaries of [`trace::CI_EXCLUDED_BINARIES`], whose every test the trace requires to be
//!     `#[ignore]`d, so that the two lists cannot drift apart (QA-030).
//! 12. The release artifacts are built only by `package.yml`, which only `workflow_call` starts,
//!     and only the callers of [`PACKAGE_CALLERS`] call it, each with its fixed `upload` value:
//!     `main.yml` builds and checks them and keeps them a day (SEC-084), `release.yml` keeps
//!     them a week. In `package.yml`, `upload` is a required boolean, no upload has an `if:`, each
//!     keeps its files a week for a release and a day for the dry run ([`PACKAGE_RETENTION`]),
//!     whose artifacts only the job of `main.yml` that rehearses the release's digest checks
//!     reads, every upload takes files from `target/package/out/` only, and every job that
//!     uploads first scans what it uploads for paths of the build machine (SEC-089). Each job of [`PACKAGE_JOBS`]
//!     runs every verify step listed for it, none with an `if:`, before its one upload, which
//!     uses the job's own artifact name; the step right before the upload records the SHA-256 of
//!     each file uploaded as the job's output (`cargo xtask package digests <job>`), and the
//!     workflow passes those outputs on. In `release.yml`, an artifact is downloaded by its exact
//!     name ([`RELEASE_DOWNLOADS`]; no `pattern`, no `merge-multiple`), a job that downloads the
//!     packaging artifacts downloads all three and compares them, in the first script after the
//!     downloads ([`RELEASE_DIGEST_CHECKS`]), with the packaging jobs' outputs; `release.yml`
//!     uploads only under [`RELEASE_UPLOADS`] and never with `overwrite`; a job that holds
//!     `contents: write` checks nothing out, runs no local action, starts no cargo and runs `gh`
//!     only on the lines of [`CONTENTS_WRITE_GH_LINES`]; nothing publishes the draft
//!     (`--draft=false`, `gh release edit`); `gh release create` runs only in the `release`
//!     environment and creates a draft of a tag that exists (SEC-084, REL-010, REL-041). The
//!     verify steps stay in the job that built the artifact, on purpose: code that runs while an
//!     artifact is built is the code that is shipped, so no later step of any job could catch a
//!     build that is not honest, and the verify steps are functional checks of the artifact, not
//!     a defence against its own build. What must hold is that no job other than the one that
//!     built an artifact can change it, which the job's outputs give.
//! 13. Every file holds exactly what the tables list today, and nothing else: the top-level keys
//!     ([`TOP_KEYS`], [`ACTION_KEYS`]); every job and its keys ([`JOBS`]: no `container`,
//!     `services`, `defaults` or `continue-on-error`, and `if` or `needs` only where listed); the
//!     steps of every job and action, by name and in the order they run ([`STEP_ORDER`]), so
//!     that no check can be moved before what it checks or after what it guards; the
//!     keys of a step ([`STEP_KEYS`]: no `working-directory`, and `timeout-minutes` only where
//!     [`STEP_EXTRA_KEYS`] lists it); every `if:` with its place
//!     ([`CONDITIONS`]: `if: always()` on the required-checks job, on the jobs of `checks.yml`
//!     that wait for the gate's and on the uploads of the gate's reports, and the listed step
//!     conditions); every action each file uses and the inputs it is given ([`USES`]); the
//!     environment variables each file sets ([`ENV`]); the exact matrices of `checks.yml`
//!     (`parts::JOBS` and [`CHECKS_MATRIX`], nothing beside them); every script outside `checks.yml`, the
//!     composite actions' included, by its text or its SHA-256 ([`SCRIPTS`]; `cargo xtask
//!     workflows --print-digests` prints the table as the files have it), every one of them
//!     present and run by `bash`; and the keys of `.config/nextest.toml` ([`NEXTEST_TOP_KEYS`],
//!     [`NEXTEST_PROFILE_KEYS`]: no `scripts`, `experimental`, `store` or `overrides`)
//!     (QA-094, SEC-083). The values too, not only the keys: the commit of each action
//!     ([`ACTION_PINS`]); every input of every `uses:` ([`WITH`]) and every environment variable
//!     ([`ENV_VALUES`]), by job and step; each job's image, time limit, `needs`, environment (the
//!     plain name only), permissions and outputs ([`JOB_VALUES`]); the `id` of each step that has
//!     one ([`STEP_IDS`]); each workflow's `concurrency` ([`CONCURRENCY`]); the `types` and
//!     schedules of the triggers ([`TRIGGER_VALUES`]); and the inputs each workflow and action
//!     declares ([`INPUTS`]). What no table holds is text shown to people only (the names of
//!     workflows and jobs, and descriptions); a test changes every other value of every file in
//!     turn, and moves every step to every other place of its job, and requires a finding for
//!     each.
//!
//! The files are read with [`crate::yaml`], which refuses anchors, aliases, merge keys, tags,
//! duplicate keys and multi-document files, so that what is checked is what runs.
//!
//! What these rules are for: they catch a weakening made by mistake, and they make every change
//! of a script, a condition, an action or a job visible in review, because it must change a table
//! here in the same commit. They are no defence against a deliberate change: a pull request runs
//! its own copy of these files and of this check (KC-214), so a pull request that changes both
//! passes its own check. The control for a deliberate change is the owner's review of these files
//! and of this one, which CODEOWNERS requires (SEC-101, QA-094).
//!
//! What the files cannot show is out of reach here: the repository settings (branch protection,
//! tag rules, and the `release` environment, which the release workflow reads when it runs),
//! what a step does when it runs (a script pinned here still runs whatever the
//! repository's code makes of it), and how GitHub treats `needs` on a skipped job.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use crate::yaml::{self, Node, Style, Value, printable};
use crate::{ci, parts, process, trace};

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
    // The cross-PR report reads the open pull requests and their files (QA-021).
    Grant {
        file: "pr.yml",
        job: "cross-pr",
        scope: "pull-requests",
        level: "read",
    },
    // The report of how long the checks took reads the run's own list of jobs (QA-092).
    Grant {
        file: "main.yml",
        job: "durations",
        scope: "actions",
        level: "read",
    },
    // The tag verification reads the protection rules of the `release` environment (REL-041).
    Grant {
        file: "release.yml",
        job: "verify-tag",
        scope: "actions",
        level: "read",
    },
    // Creating the draft release and uploading its files (REL-010), after the owner's approval.
    // The job runs no code of the repository: it downloads the artifacts and runs `gh`, which
    // rule 12 holds it to.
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
            // The digests of what each job uploads (rule 12).
            keys: &["inputs", "outputs"],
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
            "https://github.com/rust-fuzz/cargo-fuzz/releases/download/",
            "https://github.com/taiki-e/cargo-llvm-cov/releases/download/",
        ],
        // Trunk, wasm-bindgen and Binaryen also equal the versions in
        // apps/firecraft-web/Trunk.toml, which `cargo xtask wasm` checks on the installed tools.
        // Inno Setup also equals the version packaging/windows/firecraft.iss accepts.
        versions: &[
            "0.9.154", "0.22.3", "0.22.2", "0.2.130", "6.7.1", "0.13.2", "0.9.4",
        ],
        pinned: &[
            "/releases/download/cargo-nextest-0.9.154/cargo-nextest-0.9.154-",
            "/releases/download/0.22.3/cargo-deny-0.22.3-",
            "/releases/download/v0.22.2/trunk-",
            "/releases/download/0.2.130/wasm-bindgen-0.2.130-",
            "/releases/download/version_131/binaryen-version_131-",
            "/releases/download/is-6_7_1/innosetup-6.7.1.exe",
            "/releases/download/0.13.2/cargo-fuzz-0.13.2-",
            "/releases/download/v0.9.4/cargo-llvm-cov-",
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

/// The gate: the step of `checks.yml` that runs a job's part of the required checks, exactly as
/// written there. [`PARTS_VARIABLE`] holds the parts of the job's entry in the matrix; a value
/// that names no part is an error of the command.
pub const GATE_COMMAND: &str = r#"cargo xtask ci --strict --part "$XTASK_PARTS""#;

/// The end of the gate: the step that requires every check of one system and builds the trace.
pub const TRACE_COMMAND: &str = r#"cargo xtask ci --strict --part trace --of "$XTASK_IMAGE""#;

/// The variable each of the two commands reads, and the one value it may have.
const PARTS_VARIABLE: (&str, &str) = ("XTASK_PARTS", "${{ matrix.parts }}");
const IMAGE_VARIABLE: (&str, &str) = ("XTASK_IMAGE", "${{ matrix.os }}");

/// Every script a `run:` step of `checks.yml` may have, each exactly as written, line for line
/// (leading and trailing spaces of a line aside). Anything else is refused, whatever it runs, so
/// that a test can only run inside `cargo xtask`, which writes the reports the trace reads; a new
/// or changed command is a reviewed change to this list (QA-030, QA-093).
pub const CHECKS_SCRIPTS: &[&str] = &[
    "rustup toolchain install\nrustc --version\ncargo --version",
    "rustup toolchain install",
    GATE_COMMAND,
    TRACE_COMMAND,
    "cargo xtask wasm",
    // On the image's virtual display: headless Firefox on Linux offers no WebGL (KC-230).
    "xvfb-run -a cargo xtask wasm smoke --browser firefox",
    // Safari on macOS, which has a display and no headless mode; xtask runs it one test at a time.
    "cargo xtask wasm smoke --browser safari",
];

/// Every environment variable `checks.yml` may set, at any level. A variable can change what a
/// command of [`CHECKS_SCRIPTS`] runs (`CARGO_ALIAS_XTASK`, `RUSTC_WRAPPER`, `CARGO_TARGET_DIR`
/// and many more), so a new one is a reviewed change to this list.
pub const CHECKS_ENV: &[&str] = &[
    "CARGO_TERM_COLOR",
    "CARGO_INCREMENTAL",
    "RUST_BACKTRACE",
    "XTASK_SECRETS_SINCE",
    // The parts a job of the gate runs, and the system whose reports the trace judges.
    PARTS_VARIABLE.0,
    IMAGE_VARIABLE.0,
    // Line tables only in the test and debug builds of the checks, to shorten its builds on Windows
    // (QA-092); the release builds keep their own profile.
    "CARGO_PROFILE_DEV_DEBUG",
    "CARGO_PROFILE_TEST_DEBUG",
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
    (
        ".github/actions/install-tools/action.yml",
        "fuzz) cargo fuzz --version ;;",
    ),
    (
        ".github/actions/install-tools/action.yml",
        "llvm-cov) cargo llvm-cov --version ;;",
    ),
];

// Rule 13: what the files are, exactly. Each table lists what is there today; anything else is
// refused until the table changes in the same commit.

/// The keys a workflow may have at the top level. No workflow-wide `env` or `defaults`.
pub const TOP_KEYS: &[&str] = &["name", "on", "permissions", "concurrency", "jobs"];

/// The keys an action file may have at the top level.
pub const ACTION_KEYS: &[&str] = &["name", "description", "inputs", "runs"];

/// Every job of every workflow, with the keys it may have: (file, job, keys). No `container`,
/// `services`, `defaults` or `continue-on-error` anywhere; `if` and `needs` only where listed.
pub const JOBS: &[(&str, &str, &[&str])] = &[
    ("pr.yml", "checks", &["name", "permissions", "uses"]),
    ("pr.yml", "codeql", STEP_JOB),
    ("pr.yml", "title", STEP_JOB),
    ("pr.yml", "cross-pr", STEP_JOB),
    (
        "pr.yml",
        "required",
        &[
            "name",
            "if",
            "needs",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "steps",
        ],
    ),
    ("main.yml", "checks", CALL_JOB),
    ("main.yml", "codeql", STEP_JOB),
    ("main.yml", "package", CALL_JOB),
    ("main.yml", "coverage", WEB_JOB),
    (
        "main.yml",
        "durations",
        &[
            "name",
            "needs",
            "if",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "steps",
        ],
    ),
    (
        "main.yml",
        "digests",
        &[
            "name",
            "needs",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "steps",
        ],
    ),
    (
        "nightly.yml",
        "advisories",
        &[
            "name",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "env",
            "steps",
        ],
    ),
    (
        "nightly.yml",
        "fuzz",
        &[
            "name",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "env",
            "steps",
        ],
    ),
    (
        "nightly.yml",
        "canary",
        &[
            "name",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "env",
            "steps",
        ],
    ),
    (
        "checks.yml",
        "ci",
        &[
            "name",
            "strategy",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "env",
            "steps",
        ],
    ),
    (
        "checks.yml",
        "trace",
        &[
            "name",
            "needs",
            "if",
            "strategy",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "env",
            "steps",
        ],
    ),
    ("checks.yml", "web", WEB_JOB),
    (
        "checks.yml",
        "web-safari",
        &[
            "name",
            "needs",
            "if",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "env",
            "steps",
        ],
    ),
    ("package.yml", "web", PACKAGE_JOB),
    ("package.yml", "windows", PACKAGE_JOB),
    ("package.yml", "macos", PACKAGE_JOB),
    (
        "release.yml",
        "verify-tag",
        &[
            "name",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "outputs",
            "env",
            "steps",
        ],
    ),
    (
        "release.yml",
        "checks",
        &["name", "needs", "permissions", "uses", "with"],
    ),
    (
        "release.yml",
        "package",
        &["name", "needs", "permissions", "uses", "with"],
    ),
    (
        "release.yml",
        "attest",
        &[
            "name",
            "needs",
            "runs-on",
            "timeout-minutes",
            "permissions",
            "env",
            "steps",
        ],
    ),
    (
        "release.yml",
        "publish",
        &[
            "name",
            "needs",
            "runs-on",
            "timeout-minutes",
            "environment",
            "permissions",
            "env",
            "steps",
        ],
    ),
];

/// A job that runs steps, with nothing else.
const STEP_JOB: &[&str] = &["name", "runs-on", "timeout-minutes", "permissions", "steps"];
/// A job of `checks.yml` that runs the web smoke tests in one more browser.
const WEB_JOB: &[&str] = &[
    "name",
    "runs-on",
    "timeout-minutes",
    "permissions",
    "env",
    "steps",
];
/// A job that calls a reusable workflow with inputs.
const CALL_JOB: &[&str] = &["name", "permissions", "uses", "with"];
/// A job of `package.yml`.
const PACKAGE_JOB: &[&str] = &[
    "name",
    "runs-on",
    "timeout-minutes",
    "permissions",
    "outputs",
    "env",
    "steps",
];

/// The keys a step may have. No `working-directory`, `continue-on-error` or `timeout-minutes`,
/// except where [`STEP_EXTRA_KEYS`] lists one.
pub const STEP_KEYS: &[&str] = &["name", "id", "if", "uses", "with", "shell", "env", "run"];

/// A key beyond [`STEP_KEYS`] that one step may have, with its value: (file, job, step, key,
/// value).
pub const STEP_EXTRA_KEYS: &[(&str, &str, &str, &str, &str)] = &[
    // The app is driven through System Events, which can wait on a dialog; a time limit of its
    // own ends that step, and so fails the job, well before the job's.
    (
        "package.yml",
        "macos",
        "Drive the app's window, menu bar and shortcuts from the disk image",
        "timeout-minutes",
        "10",
    ),
];

/// The steps of every job that runs steps, and of every composite action, by name and in the
/// order they run: (file, job, names), the job empty in an action. A step that checks guards
/// only what runs after it: moved before the step that writes what it checks, or after the step
/// that uses what it checked, it still passes and guards nothing, such as the web job's search
/// for paths of the runner before the archive it must search is written, or the second reading
/// of the tag after the draft release is created. So another order, a step added, removed or
/// renamed, is refused until this table changes in the same commit (QA-094, SEC-083).
pub const STEP_ORDER: &[(&str, &str, &[&str])] = &[
    // checks.yml.
    (
        "checks.yml",
        "ci",
        &[
            "Check out with full history",
            TOOLCHAIN,
            "Install cargo-nextest, cargo-deny and the web build's tools",
            "Install the pinned Firebase CLI, emulator JARs and Java 21",
            "Run this job's part of the required checks",
            GATE_UPLOAD,
        ],
    ),
    (
        "checks.yml",
        "trace",
        &[
            "Check out with full history",
            TOOLCHAIN,
            "Download what the jobs of this system uploaded",
            "Require every check and build the trace",
            "Upload the trace matrix",
        ],
    ),
    (
        "checks.yml",
        "web",
        &[
            "Check out",
            TOOLCHAIN,
            "Install cargo-nextest and the web build's tools",
            "Build and check the browser app",
            "Run the web smoke tests in Firefox",
            "Upload the web smoke test report",
        ],
    ),
    (
        "checks.yml",
        "web-safari",
        &[
            "Check out",
            TOOLCHAIN,
            "Install cargo-nextest and the web build's tools",
            "Build and check the browser app",
            "Run the web smoke tests in Safari",
            "Upload the web smoke test report",
        ],
    ),
    // pr.yml.
    ("pr.yml", "codeql", CODEQL_STEPS),
    (
        "pr.yml",
        "title",
        &["Check out", TOOLCHAIN, "Check the title"],
    ),
    (
        "pr.yml",
        "cross-pr",
        &[
            "Check out with full history",
            TOOLCHAIN,
            "Report the open pull requests that touch the same crates, files or registries",
        ],
    ),
    ("pr.yml", "required", &["Fail unless every job passed"]),
    // main.yml.
    ("main.yml", "codeql", CODEQL_STEPS),
    (
        "main.yml",
        "digests",
        &[
            "Check out",
            TOOLCHAIN,
            "Download the web artifacts",
            "Download the Windows artifacts",
            "Download the macOS artifacts",
            "Check the artifacts against the digests of the jobs that built them",
            "Write SHA256SUMS",
            "Write the release notes a release made now would carry",
            "Download the web artifacts for the plain comparison",
            "Download the Windows artifacts for the plain comparison",
            "Download the macOS artifacts for the plain comparison",
            "Put SHA256SUMS beside them",
            "Check every file against the digests of the packaging jobs and SHA256SUMS",
        ],
    ),
    (
        "main.yml",
        "durations",
        &[
            "Check out",
            TOOLCHAIN,
            "Read the jobs of this run",
            "Report the duration of each job against the target",
        ],
    ),
    (
        "main.yml",
        "coverage",
        &[
            "Check out",
            "Install the toolchain named in rust-toolchain.toml, with llvm-tools",
            "Install cargo-nextest and cargo-llvm-cov",
            "Measure coverage and report it against the floors and the baseline",
        ],
    ),
    // nightly.yml.
    (
        "nightly.yml",
        "advisories",
        &[
            "Refuse any branch but main",
            "Check out",
            TOOLCHAIN,
            "Install cargo-deny",
            "cargo deny check advisories",
        ],
    ),
    (
        "nightly.yml",
        "fuzz",
        &[
            "Refuse any branch but main",
            "Check out",
            "Install the nightly toolchain pinned for fuzzing",
            "Install cargo-fuzz and cargo-deny",
            "Fetch the fuzz crate's dependencies as its lock file pins them",
            "Check the fuzz crate's dependencies against deny.toml",
            "Build every fuzz target",
            "Run every fuzz target for 60 seconds",
            "Upload the reproducers",
        ],
    ),
    (
        "nightly.yml",
        "canary",
        &[
            "Refuse any branch but main",
            "Check out",
            TOOLCHAIN,
            "Send the cross-origin preflights and judge the answers",
        ],
    ),
    // package.yml: every check after what it checks, and before the digests and the upload.
    (
        "package.yml",
        "web",
        &[
            "Check out",
            TOOLCHAIN,
            "Install the web build's tools",
            "Fetch the sources of every package, for every target",
            "Write the third-party license bundle",
            "Build and check the browser app",
            "Write the web archive",
            "Check the web archive",
            PATHS_SCAN,
            DIGESTS_STEP,
            "Upload the artifacts",
        ],
    ),
    (
        "package.yml",
        "windows",
        &[
            "Check out",
            TOOLCHAIN,
            "Install the pinned Inno Setup compiler",
            "Build the portable archive and the installer",
            "Unpack the portable archive and run it",
            "Install, run and uninstall",
            PATHS_SCAN,
            DIGESTS_STEP,
            "Upload the artifacts",
        ],
    ),
    (
        "package.yml",
        "macos",
        &[
            "Check out",
            "Install the toolchain named in rust-toolchain.toml, with both macOS targets",
            "Build the universal app and its disk image",
            "Mount the disk image and run the app from it",
            "Drive the app's window, menu bar and shortcuts from the disk image",
            PATHS_SCAN,
            DIGESTS_STEP,
            "Upload the artifacts",
        ],
    ),
    // release.yml: the tag is read again before anything of `publish` runs.
    (
        "release.yml",
        "verify-tag",
        &[
            "Check that the release environment requires approval and admits only version tags",
            "Check out the tagged commit with full history",
            TOOLCHAIN,
            "Check that the tag is a signed, annotated version tag on main",
        ],
    ),
    (
        "release.yml",
        "attest",
        &[
            "Check out the tagged commit",
            TOOLCHAIN,
            "Download the web artifacts",
            "Download the Windows artifacts",
            "Download the macOS artifacts",
            "Check the artifacts against the digests of the jobs that built them",
            "Write SHA256SUMS",
            "Check SHA256SUMS",
            "Search the artifacts for paths of this attest runner",
            "Write the release notes",
            "Upload SHA256SUMS",
            "Upload the release notes",
        ],
    ),
    (
        "release.yml",
        "publish",
        &[
            "Check that the tag still points at the verified commit",
            "Download the web artifacts",
            "Download the Windows artifacts",
            "Download the macOS artifacts",
            "Download SHA256SUMS",
            "Download the release notes",
            "Check every file against the digests of the packaging jobs and SHA256SUMS",
            "Create the draft release",
        ],
    ),
    // The composite actions.
    (
        ".github/actions/install-tools/action.yml",
        "",
        &[
            "Download, verify and install",
            "Show the installed versions",
        ],
    ),
    (
        ".github/actions/install-emulators/action.yml",
        "",
        &[
            "Download, verify and install",
            "Install Rosetta 2 for the x86-64 CLI",
            "Show what is installed",
        ],
    ),
];

/// The step that installs the toolchain of `rust-toolchain.toml`, by its name.
const TOOLCHAIN: &str = "Install the toolchain named in rust-toolchain.toml";
/// The upload of a job of the gate.
const GATE_UPLOAD: &str =
    "Upload the record of the part, its test reports and any image that differed";
/// The steps of a CodeQL job.
const CODEQL_STEPS: &[&str] = &["Check out", "Initialize CodeQL", "Analyze"];
/// The search of a packaging job's artifacts for paths of the runner (SEC-089).
const PATHS_SCAN: &str = "Search the artifacts for paths of this runner";
/// The step of a packaging job that records the digests of what it uploads.
const DIGESTS_STEP: &str = "Record the SHA-256 of each artifact as an output of this job";

/// Where a condition of [`CONDITIONS`] stands.
pub enum Condition {
    /// On the job itself.
    Job,
    /// On the job's `actions/upload-artifact` steps.
    Upload,
    /// On the step of that name.
    Step(&'static str),
}

/// Every `if:` the files may have, each for a reason: (file, job, place, condition), the job empty
/// in an action. Written as here, or inside `${{ }}`. Nothing else is conditional: a condition can
/// skip a check, or let a step run where it must not.
pub const CONDITIONS: &[(&str, &str, Condition, &str)] = &[
    // The reports of the gate matter most when a check failed (QA-030).
    ("checks.yml", "ci", Condition::Upload, "always()"),
    // A job of the gate that failed, was cancelled or got no machine must fail the trace, not
    // leave it skipped (QA-030); the matrix matters most when a check failed.
    ("checks.yml", "trace", Condition::Job, "always()"),
    ("checks.yml", "trace", Condition::Upload, "always()"),
    ("checks.yml", "web", Condition::Upload, "always()"),
    // It waits for the gate's jobs on macOS to free their runners, not for their result.
    ("checks.yml", "web-safari", Condition::Job, "always()"),
    ("checks.yml", "web-safari", Condition::Upload, "always()"),
    // A skipped required check would count as passed (QA-090).
    ("pr.yml", "required", Condition::Job, "always()"),
    // A failed check's duration counts too (QA-092).
    ("main.yml", "durations", Condition::Job, "always()"),
    // A merge-queue run has no pull request title.
    (
        "pr.yml",
        "title",
        Condition::Step("Check the title"),
        "github.event_name == 'pull_request'",
    ),
    // A merge-queue run has no pull request to leave out of the list.
    (
        "pr.yml",
        "cross-pr",
        Condition::Step(
            "Report the open pull requests that touch the same crates, files or registries",
        ),
        "github.event_name == 'pull_request'",
    ),
    (
        "nightly.yml",
        "advisories",
        Condition::Step("Refuse any branch but main"),
        "github.ref != 'refs/heads/main'",
    ),
    (
        "nightly.yml",
        "fuzz",
        Condition::Step("Refuse any branch but main"),
        "github.ref != 'refs/heads/main'",
    ),
    // The reproducers of a crash or a hang (QA-045); a run that passed has none.
    ("nightly.yml", "fuzz", Condition::Upload, "failure()"),
    (
        "nightly.yml",
        "canary",
        Condition::Step("Refuse any branch but main"),
        "github.ref != 'refs/heads/main'",
    ),
    // The x86-64 Firebase CLI needs Rosetta 2 on Apple silicon only.
    (
        ".github/actions/install-emulators/action.yml",
        "",
        Condition::Step("Install Rosetta 2 for the x86-64 CLI"),
        "runner.os == 'macOS' && runner.arch == 'ARM64'",
    ),
];

/// The actions each file may use, without their pinned reference, and the inputs each may be
/// given there: (file, action, inputs). Rule 1 requires the pin.
pub const USES: &[(&str, &str, &[&str])] = &[
    ("checks.yml", "actions/checkout", CHECKOUT_INPUTS),
    ("checks.yml", "actions/upload-artifact", UPLOAD_INPUTS),
    // Of this run only (no `run-id`, `repository` or `github-token`), each artifact in a folder
    // of its own name (no `merge-multiple`), which `parts::judge` holds to the jobs' names.
    (
        "checks.yml",
        "actions/download-artifact",
        &["pattern", "path"],
    ),
    ("checks.yml", "./.github/actions/install-tools", &["tools"]),
    ("checks.yml", "./.github/actions/install-emulators", &[]),
    ("pr.yml", "./.github/workflows/checks.yml", &[]),
    ("pr.yml", "actions/checkout", CHECKOUT_INPUTS),
    ("pr.yml", "github/codeql-action/init", CODEQL_INPUTS),
    ("pr.yml", "github/codeql-action/analyze", &["category"]),
    (
        "main.yml",
        "./.github/workflows/checks.yml",
        &["secrets-since"],
    ),
    ("main.yml", "actions/checkout", CHECKOUT_INPUTS),
    ("main.yml", "github/codeql-action/init", CODEQL_INPUTS),
    ("main.yml", "github/codeql-action/analyze", &["category"]),
    (
        "main.yml",
        "./.github/workflows/package.yml",
        &["ref", "upload"],
    ),
    // The rehearsal of the release's digest checks downloads as the release does.
    ("main.yml", "actions/download-artifact", &["name", "path"]),
    // The coverage job installs cargo-nextest and cargo-llvm-cov.
    ("main.yml", "./.github/actions/install-tools", &["tools"]),
    ("nightly.yml", "actions/checkout", CHECKOUT_INPUTS),
    ("nightly.yml", "./.github/actions/install-tools", &["tools"]),
    ("nightly.yml", "actions/upload-artifact", UPLOAD_INPUTS),
    ("package.yml", "actions/checkout", CHECKOUT_INPUTS),
    ("package.yml", "./.github/actions/install-tools", &["tools"]),
    ("package.yml", "actions/upload-artifact", UPLOAD_INPUTS),
    ("release.yml", "actions/checkout", CHECKOUT_INPUTS),
    ("release.yml", "./.github/workflows/checks.yml", &["ref"]),
    (
        "release.yml",
        "./.github/workflows/package.yml",
        &["ref", "upload"],
    ),
    // By exact name and into a path: no `pattern`, no `merge-multiple`.
    (
        "release.yml",
        "actions/download-artifact",
        &["name", "path"],
    ),
    ("release.yml", "actions/upload-artifact", UPLOAD_INPUTS),
];

const CHECKOUT_INPUTS: &[&str] = &["ref", "fetch-depth", "persist-credentials"];
/// No `overwrite`: it deletes an artifact of the same name, whichever job uploaded it.
const UPLOAD_INPUTS: &[&str] = &["name", "path", "if-no-files-found", "retention-days"];
const CODEQL_INPUTS: &[&str] = &["languages", "build-mode"];

/// The environment variables each file may set, at any level; `checks.yml` has [`CHECKS_ENV`].
pub const ENV: &[(&str, &[&str])] = &[
    (
        "pr.yml",
        &[
            "XTASK_PR_TITLE",
            "CHECKS",
            "CODEQL",
            "TITLE",
            "CROSS_PR",
            "GH_TOKEN",
            "XTASK_PR_NUMBER",
        ],
    ),
    (
        "main.yml",
        &[
            "CARGO_TERM_COLOR",
            "CARGO_INCREMENTAL",
            "PACKAGE_WEB_SHA256",
            "PACKAGE_WINDOWS_SHA256",
            "PACKAGE_MACOS_SHA256",
            "GH_TOKEN",
        ],
    ),
    (
        "nightly.yml",
        &["CARGO_TERM_COLOR", "FUZZ_TOOLCHAIN", "CARGO_NET_OFFLINE"],
    ),
    ("package.yml", &["CARGO_TERM_COLOR", "CARGO_INCREMENTAL"]),
    (
        "release.yml",
        &[
            "TAG",
            "COMMIT",
            "GH_TOKEN",
            "PACKAGE_WEB_SHA256",
            "PACKAGE_WINDOWS_SHA256",
            "PACKAGE_MACOS_SHA256",
        ],
    ),
    (".github/actions/install-tools/action.yml", &["TOOLS"]),
    (".github/actions/install-emulators/action.yml", &[]),
];

// Rule 13, values: the tables above pin which keys there are; these pin what each one holds. A
// name alone says little: `ref: main` instead of the verified commit, or `TAG: v1.0.0` instead of
// the pushed tag, keeps every key and every script as it is and still releases something other
// than what the signed tag names. A new job adds its rows to JOBS, JOB_VALUES, WITH and
// ENV_VALUES (and to STEP_ORDER, CONDITIONS, STEP_IDS and SCRIPTS where it has such keys).

/// The one commit each remote action is used at, wherever a file uses it: (action, as [`USES`]
/// names it, commit). Rule 1 requires some full commit hash; this requires the one chosen, since
/// a commit of any fork of the action's repository can be named under the original's name, and
/// another commit of the action is other code. Dependabot's updates change this table too.
pub const ACTION_PINS: &[(&str, &str)] = &[
    (
        "actions/checkout",
        "3d3c42e5aac5ba805825da76410c181273ba90b1",
    ),
    (
        "actions/upload-artifact",
        "cf430e030ddbb5b0abf93d22962f4752f3646cd9",
    ),
    (
        "actions/download-artifact",
        "9000827ccba6bdab643e8b6fd33ac0654aef8333",
    ),
    (
        "github/codeql-action/init",
        "536ab0cf61cdc964bbc218ac93b5274e7c297b2c",
    ),
    (
        "github/codeql-action/analyze",
        "536ab0cf61cdc964bbc218ac93b5274e7c297b2c",
    ),
];

/// The exact entries of one `with:` or `env:` mapping.
pub struct Values {
    /// The file as the other tables name it.
    pub file: &'static str,
    /// The job; empty in an action.
    pub job: &'static str,
    /// The step's name; empty for the job itself (its `with:` when it calls a workflow, or its
    /// `env:`).
    pub step: &'static str,
    /// (key, value), the value as YAML reads it (a block keeps its last line break).
    pub values: &'static [(&'static str, &'static str)],
}

/// The token is not kept in the checkout (rule 7), and nothing else is asked of it.
const NO_CREDENTIALS: &[(&str, &str)] = &[("persist-credentials", "false")];
/// The commit a workflow called by another builds or checks out.
const CALLED_REF: (&str, &str) = ("ref", "${{ inputs.ref }}");
/// The verified commit of the release.
const VERIFIED_COMMIT: &str = "${{ needs.verify-tag.outputs.commit }}";
/// The digests of the packaging jobs, as the caller of `package.yml` gets them.
const PACKAGE_DIGESTS: &[(&str, &str)] = &[
    (
        "PACKAGE_WEB_SHA256",
        "${{ needs.package.outputs.web-sha256 }}",
    ),
    (
        "PACKAGE_WINDOWS_SHA256",
        "${{ needs.package.outputs.windows-sha256 }}",
    ),
    (
        "PACKAGE_MACOS_SHA256",
        "${{ needs.package.outputs.macos-sha256 }}",
    ),
];
const CODEQL_INIT: &[(&str, &str)] = &[("languages", "rust"), ("build-mode", "none")];
const CODEQL_ANALYZE: &[(&str, &str)] = &[("category", "/language:rust")];
/// How long `package.yml` keeps what it uploads: a week for a release, a day (the least GitHub
/// keeps an artifact) for the dry run, whose artifacts only the rehearsal job of main.yml reads.
pub const PACKAGE_RETENTION: &str = "${{ inputs.upload && 7 || 1 }}";
const BUILD_ENV: &[(&str, &str)] = &[("CARGO_TERM_COLOR", "always"), ("CARGO_INCREMENTAL", "0")];
const TEST_ENV: &[(&str, &str)] = &[
    ("CARGO_TERM_COLOR", "always"),
    ("CARGO_INCREMENTAL", "0"),
    ("RUST_BACKTRACE", "1"),
];
/// The jobs of `checks.yml` that build tests outside the gate, with its line tables only.
const WEB_ENV: &[(&str, &str)] = &[
    ("CARGO_TERM_COLOR", "always"),
    ("CARGO_INCREMENTAL", "0"),
    ("RUST_BACKTRACE", "1"),
    ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
    ("CARGO_PROFILE_TEST_DEBUG", "line-tables-only"),
];
const GH_TOKEN: &[(&str, &str)] = &[("GH_TOKEN", "${{ github.token }}")];
const TOOLS_ENV: &[(&str, &str)] = &[("TOOLS", "${{ inputs.tools }}")];
/// Cargo never reaches the network: what it builds is what the lock file fetched.
const OFFLINE: &[(&str, &str)] = &[("CARGO_NET_OFFLINE", "true")];

/// The upload of one packaging job.
const fn package_upload(
    job: &'static str,
    values: &'static [(&'static str, &'static str)],
) -> Values {
    Values {
        file: "package.yml",
        job,
        step: "Upload the artifacts",
        values,
    }
}

/// One download of the release's artifacts.
const fn download(
    file: &'static str,
    job: &'static str,
    step: &'static str,
    values: &'static [(&'static str, &'static str)],
) -> Values {
    Values {
        file,
        job,
        step,
        values,
    }
}

/// The inputs of every `uses:`, exactly, by the job and step that give them; a `uses:` with no
/// row takes no input. An input decides which commit is checked out or built, which files are
/// uploaded or downloaded, and how long they are kept: `ref: main` on a call of `release.yml`
/// would release another commit than the signed tag's, with every check green.
pub const WITH: &[Values] = &[
    // checks.yml.
    Values {
        file: "checks.yml",
        job: "ci",
        step: "Check out with full history",
        values: &[
            CALLED_REF,
            ("fetch-depth", "0"),
            ("persist-credentials", "false"),
        ],
    },
    Values {
        file: "checks.yml",
        job: "ci",
        step: "Install cargo-nextest, cargo-deny and the web build's tools",
        values: &[("tools", "nextest deny trunk wasm-bindgen wasm-opt")],
    },
    Values {
        file: "checks.yml",
        job: "ci",
        step: GATE_UPLOAD,
        values: &[
            ("name", "ci-report-${{ matrix.os }}-${{ matrix.parts }}"),
            (
                "path",
                "target/ci/part.json\n\
                 target/nextest/ci/junit.xml\ntarget/nextest/e2e/junit.xml\n\
                 target/nextest/web/junit.xml\ntarget/nextest/desktop/junit.xml\n\
                 target/nextest/keychain/junit.xml\n\
                 crates/ui/tests/snapshots/**/*.new.png\ncrates/ui/tests/snapshots/**/*.diff.png\n\
                 crates/gui/tests/snapshots/**/*.new.png\ncrates/gui/tests/snapshots/**/*.diff.png\n",
            ),
            ("if-no-files-found", "warn"),
            ("retention-days", "30"),
        ],
    },
    Values {
        file: "checks.yml",
        job: "trace",
        step: "Check out with full history",
        values: &[
            CALLED_REF,
            ("fetch-depth", "0"),
            ("persist-credentials", "false"),
        ],
    },
    Values {
        file: "checks.yml",
        job: "trace",
        step: "Download what the jobs of this system uploaded",
        values: &[
            ("pattern", "ci-report-${{ matrix.os }}-*"),
            ("path", parts::DOWNLOADS),
        ],
    },
    Values {
        file: "checks.yml",
        job: "trace",
        step: "Upload the trace matrix",
        values: &[
            ("name", "trace-${{ matrix.os }}"),
            ("path", "target/trace/"),
            ("if-no-files-found", "warn"),
            ("retention-days", "30"),
        ],
    },
    Values {
        file: "checks.yml",
        job: "web",
        step: "Check out",
        values: &[CALLED_REF, ("persist-credentials", "false")],
    },
    Values {
        file: "checks.yml",
        job: "web",
        step: "Install cargo-nextest and the web build's tools",
        values: &[("tools", "nextest trunk wasm-bindgen wasm-opt")],
    },
    Values {
        file: "checks.yml",
        job: "web",
        step: "Upload the web smoke test report",
        values: &[
            ("name", "web-report-firefox"),
            ("path", "target/nextest/web/junit.xml"),
            ("if-no-files-found", "warn"),
            ("retention-days", "30"),
        ],
    },
    Values {
        file: "checks.yml",
        job: "web-safari",
        step: "Check out",
        values: &[CALLED_REF, ("persist-credentials", "false")],
    },
    Values {
        file: "checks.yml",
        job: "web-safari",
        step: "Install cargo-nextest and the web build's tools",
        values: &[("tools", "nextest trunk wasm-bindgen wasm-opt")],
    },
    Values {
        file: "checks.yml",
        job: "web-safari",
        step: "Upload the web smoke test report",
        values: &[
            ("name", "web-report-safari"),
            ("path", "target/nextest/web/junit.xml"),
            ("if-no-files-found", "warn"),
            ("retention-days", "30"),
        ],
    },
    // pr.yml.
    Values {
        file: "pr.yml",
        job: "codeql",
        step: "Check out",
        values: NO_CREDENTIALS,
    },
    Values {
        file: "pr.yml",
        job: "codeql",
        step: "Initialize CodeQL",
        values: CODEQL_INIT,
    },
    Values {
        file: "pr.yml",
        job: "codeql",
        step: "Analyze",
        values: CODEQL_ANALYZE,
    },
    Values {
        file: "pr.yml",
        job: "title",
        step: "Check out",
        values: NO_CREDENTIALS,
    },
    Values {
        file: "pr.yml",
        job: "cross-pr",
        step: "Check out with full history",
        values: &[("fetch-depth", "0"), ("persist-credentials", "false")],
    },
    // main.yml.
    Values {
        file: "main.yml",
        job: "coverage",
        step: "Check out",
        values: NO_CREDENTIALS,
    },
    Values {
        file: "main.yml",
        job: "durations",
        step: "Check out",
        values: NO_CREDENTIALS,
    },
    Values {
        file: "main.yml",
        job: "coverage",
        step: "Install cargo-nextest and cargo-llvm-cov",
        values: &[("tools", "nextest llvm-cov")],
    },
    Values {
        file: "main.yml",
        job: "checks",
        step: "",
        values: &[("secrets-since", "${{ github.event.before }}")],
    },
    Values {
        file: "main.yml",
        job: "codeql",
        step: "Check out",
        values: NO_CREDENTIALS,
    },
    Values {
        file: "main.yml",
        job: "codeql",
        step: "Initialize CodeQL",
        values: CODEQL_INIT,
    },
    Values {
        file: "main.yml",
        job: "codeql",
        step: "Analyze",
        values: CODEQL_ANALYZE,
    },
    Values {
        file: "main.yml",
        job: "package",
        step: "",
        values: &[("ref", "${{ github.sha }}"), ("upload", "false")],
    },
    Values {
        file: "main.yml",
        job: "digests",
        step: "Check out",
        values: &[
            ("ref", "${{ github.sha }}"),
            ("persist-credentials", "false"),
        ],
    },
    download(
        "main.yml",
        "digests",
        "Download the web artifacts",
        &[("name", "package-web"), ("path", "target/package/out")],
    ),
    download(
        "main.yml",
        "digests",
        "Download the Windows artifacts",
        &[("name", "package-windows"), ("path", "target/package/out")],
    ),
    download(
        "main.yml",
        "digests",
        "Download the macOS artifacts",
        &[("name", "package-macos"), ("path", "target/package/out")],
    ),
    download(
        "main.yml",
        "digests",
        "Download the web artifacts for the plain comparison",
        &[("name", "package-web"), ("path", "release")],
    ),
    download(
        "main.yml",
        "digests",
        "Download the Windows artifacts for the plain comparison",
        &[("name", "package-windows"), ("path", "release")],
    ),
    download(
        "main.yml",
        "digests",
        "Download the macOS artifacts for the plain comparison",
        &[("name", "package-macos"), ("path", "release")],
    ),
    // nightly.yml.
    Values {
        file: "nightly.yml",
        job: "advisories",
        step: "Check out",
        values: NO_CREDENTIALS,
    },
    Values {
        file: "nightly.yml",
        job: "advisories",
        step: "Install cargo-deny",
        values: &[("tools", "deny")],
    },
    Values {
        file: "nightly.yml",
        job: "fuzz",
        step: "Check out",
        values: NO_CREDENTIALS,
    },
    Values {
        file: "nightly.yml",
        job: "fuzz",
        step: "Install cargo-fuzz and cargo-deny",
        values: &[("tools", "fuzz deny")],
    },
    Values {
        file: "nightly.yml",
        job: "canary",
        step: "Check out",
        values: NO_CREDENTIALS,
    },
    Values {
        file: "nightly.yml",
        job: "fuzz",
        step: "Upload the reproducers",
        values: &[
            ("name", "fuzz-reproducers"),
            ("path", "fuzz/artifacts/"),
            ("if-no-files-found", "ignore"),
            ("retention-days", "7"),
        ],
    },
    // package.yml.
    Values {
        file: "package.yml",
        job: "web",
        step: "Check out",
        values: &[CALLED_REF, ("persist-credentials", "false")],
    },
    Values {
        file: "package.yml",
        job: "web",
        step: "Install the web build's tools",
        values: &[("tools", "trunk wasm-bindgen wasm-opt")],
    },
    package_upload(
        "web",
        &[
            ("name", "package-web"),
            ("path", "target/package/out/FireCraft-*"),
            ("if-no-files-found", "error"),
            ("retention-days", PACKAGE_RETENTION),
        ],
    ),
    Values {
        file: "package.yml",
        job: "windows",
        step: "Check out",
        values: &[CALLED_REF, ("persist-credentials", "false")],
    },
    Values {
        file: "package.yml",
        job: "windows",
        step: "Install the pinned Inno Setup compiler",
        values: &[("tools", "inno-setup")],
    },
    package_upload(
        "windows",
        &[
            ("name", "package-windows"),
            ("path", "target/package/out/FireCraft-*"),
            ("if-no-files-found", "error"),
            ("retention-days", PACKAGE_RETENTION),
        ],
    ),
    Values {
        file: "package.yml",
        job: "macos",
        step: "Check out",
        values: &[CALLED_REF, ("persist-credentials", "false")],
    },
    package_upload(
        "macos",
        &[
            ("name", "package-macos"),
            ("path", "target/package/out/FireCraft-*"),
            ("if-no-files-found", "error"),
            ("retention-days", PACKAGE_RETENTION),
        ],
    ),
    // release.yml.
    Values {
        file: "release.yml",
        job: "verify-tag",
        step: "Check out the tagged commit with full history",
        values: &[("fetch-depth", "0"), ("persist-credentials", "false")],
    },
    Values {
        file: "release.yml",
        job: "checks",
        step: "",
        values: &[("ref", VERIFIED_COMMIT)],
    },
    Values {
        file: "release.yml",
        job: "package",
        step: "",
        values: &[("ref", VERIFIED_COMMIT), ("upload", "true")],
    },
    Values {
        file: "release.yml",
        job: "attest",
        step: "Check out the tagged commit",
        values: &[("ref", VERIFIED_COMMIT), ("persist-credentials", "false")],
    },
    download(
        "release.yml",
        "attest",
        "Download the web artifacts",
        &[("name", "package-web"), ("path", "target/package/out")],
    ),
    download(
        "release.yml",
        "attest",
        "Download the Windows artifacts",
        &[("name", "package-windows"), ("path", "target/package/out")],
    ),
    download(
        "release.yml",
        "attest",
        "Download the macOS artifacts",
        &[("name", "package-macos"), ("path", "target/package/out")],
    ),
    Values {
        file: "release.yml",
        job: "attest",
        step: "Upload SHA256SUMS",
        values: &[
            ("name", "checksums"),
            ("path", "target/package/out/SHA256SUMS"),
            ("if-no-files-found", "error"),
            ("retention-days", "7"),
        ],
    },
    Values {
        file: "release.yml",
        job: "attest",
        step: "Upload the release notes",
        values: &[
            ("name", "release-notes"),
            ("path", "target/package/notes/release-notes.md"),
            ("if-no-files-found", "error"),
            ("retention-days", "7"),
        ],
    },
    download(
        "release.yml",
        "publish",
        "Download the web artifacts",
        &[("name", "package-web"), ("path", "release")],
    ),
    download(
        "release.yml",
        "publish",
        "Download the Windows artifacts",
        &[("name", "package-windows"), ("path", "release")],
    ),
    download(
        "release.yml",
        "publish",
        "Download the macOS artifacts",
        &[("name", "package-macos"), ("path", "release")],
    ),
    download(
        "release.yml",
        "publish",
        "Download SHA256SUMS",
        &[("name", "checksums"), ("path", "release")],
    ),
    download(
        "release.yml",
        "publish",
        "Download the release notes",
        &[("name", "release-notes"), ("path", "notes")],
    ),
];

/// The value of every environment variable, exactly, by the job and step that set it (the step
/// empty for the job's own `env:`). [`ENV`] and [`CHECKS_ENV`] say which variables may be set;
/// this says to what: `TAG: v1.0.0` or `COMMIT: ${{ github.sha }}` would let a release check
/// and publish another tag or commit than the one verified.
pub const ENV_VALUES: &[Values] = &[
    // checks.yml.
    Values {
        file: "checks.yml",
        job: "ci",
        step: "",
        values: &[
            ("CARGO_TERM_COLOR", "always"),
            ("CARGO_INCREMENTAL", "0"),
            ("RUST_BACKTRACE", "1"),
            ("XTASK_SECRETS_SINCE", "${{ inputs.secrets-since }}"),
            ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
            ("CARGO_PROFILE_TEST_DEBUG", "line-tables-only"),
        ],
    },
    Values {
        file: "checks.yml",
        job: "ci",
        step: "Run this job's part of the required checks",
        values: &[PARTS_VARIABLE],
    },
    Values {
        file: "checks.yml",
        job: "trace",
        step: "",
        values: TEST_ENV,
    },
    Values {
        file: "checks.yml",
        job: "trace",
        step: "Require every check and build the trace",
        values: &[IMAGE_VARIABLE],
    },
    Values {
        file: "checks.yml",
        job: "web",
        step: "",
        values: WEB_ENV,
    },
    Values {
        file: "checks.yml",
        job: "web",
        step: "Run the web smoke tests in Firefox",
        values: &[("FIRECRAFT_WEB_HEADED", "1")],
    },
    Values {
        file: "checks.yml",
        job: "web-safari",
        step: "",
        values: WEB_ENV,
    },
    // pr.yml.
    Values {
        file: "pr.yml",
        job: "title",
        step: "Check the title",
        values: &[("XTASK_PR_TITLE", "${{ github.event.pull_request.title }}")],
    },
    Values {
        file: "pr.yml",
        job: "required",
        step: "Fail unless every job passed",
        values: &[
            ("CHECKS", "${{ needs.checks.result }}"),
            ("CODEQL", "${{ needs.codeql.result }}"),
            ("TITLE", "${{ needs.title.result }}"),
            ("CROSS_PR", "${{ needs.cross-pr.result }}"),
        ],
    },
    Values {
        file: "pr.yml",
        job: "cross-pr",
        step: "Report the open pull requests that touch the same crates, files or registries",
        values: &[
            ("GH_TOKEN", "${{ github.token }}"),
            ("XTASK_PR_NUMBER", "${{ github.event.pull_request.number }}"),
        ],
    },
    // main.yml.
    Values {
        file: "main.yml",
        job: "coverage",
        step: "",
        values: BUILD_ENV,
    },
    Values {
        file: "main.yml",
        job: "digests",
        step: "Check the artifacts against the digests of the jobs that built them",
        values: PACKAGE_DIGESTS,
    },
    Values {
        file: "main.yml",
        job: "digests",
        step: "Check every file against the digests of the packaging jobs and SHA256SUMS",
        values: PACKAGE_DIGESTS,
    },
    Values {
        file: "main.yml",
        job: "durations",
        step: "Read the jobs of this run",
        values: GH_TOKEN,
    },
    // nightly.yml.
    Values {
        file: "nightly.yml",
        job: "advisories",
        step: "",
        values: &[("CARGO_TERM_COLOR", "always")],
    },
    // FUZZ_TOOLCHAIN is the pinned nightly, `nightly-YYYY-MM-DD`; it changes here and in the
    // workflow together.
    Values {
        file: "nightly.yml",
        job: "fuzz",
        step: "",
        values: &[
            ("CARGO_TERM_COLOR", "always"),
            ("FUZZ_TOOLCHAIN", "nightly-2026-12-15"),
        ],
    },
    Values {
        file: "nightly.yml",
        job: "fuzz",
        step: "Build every fuzz target",
        values: OFFLINE,
    },
    Values {
        file: "nightly.yml",
        job: "fuzz",
        step: "Run every fuzz target for 60 seconds",
        values: OFFLINE,
    },
    Values {
        file: "nightly.yml",
        job: "canary",
        step: "",
        values: &[("CARGO_TERM_COLOR", "always")],
    },
    // package.yml.
    Values {
        file: "package.yml",
        job: "web",
        step: "",
        values: BUILD_ENV,
    },
    Values {
        file: "package.yml",
        job: "windows",
        step: "",
        values: BUILD_ENV,
    },
    Values {
        file: "package.yml",
        job: "macos",
        step: "",
        values: BUILD_ENV,
    },
    // release.yml.
    Values {
        file: "release.yml",
        job: "verify-tag",
        step: "",
        values: &[("TAG", "${{ github.ref_name }}")],
    },
    Values {
        file: "release.yml",
        job: "verify-tag",
        step: "Check that the release environment requires approval and admits only version tags",
        values: GH_TOKEN,
    },
    Values {
        file: "release.yml",
        job: "verify-tag",
        step: "Check that the tag is a signed, annotated version tag on main",
        values: GH_TOKEN,
    },
    Values {
        file: "release.yml",
        job: "attest",
        step: "",
        values: &[("TAG", "${{ needs.verify-tag.outputs.tag }}")],
    },
    Values {
        file: "release.yml",
        job: "attest",
        step: "Check the artifacts against the digests of the jobs that built them",
        values: PACKAGE_DIGESTS,
    },
    Values {
        file: "release.yml",
        job: "publish",
        step: "",
        values: &[
            ("TAG", "${{ needs.verify-tag.outputs.tag }}"),
            ("COMMIT", VERIFIED_COMMIT),
        ],
    },
    Values {
        file: "release.yml",
        job: "publish",
        step: "Check every file against the digests of the packaging jobs and SHA256SUMS",
        values: PACKAGE_DIGESTS,
    },
    Values {
        file: "release.yml",
        job: "publish",
        step: "Create the draft release",
        values: GH_TOKEN,
    },
    // The composite actions.
    Values {
        file: ".github/actions/install-tools/action.yml",
        job: "",
        step: "Download, verify and install",
        values: TOOLS_ENV,
    },
    Values {
        file: ".github/actions/install-tools/action.yml",
        job: "",
        step: "Show the installed versions",
        values: TOOLS_ENV,
    },
];

/// What a job is beyond its steps, exactly.
pub struct JobValues {
    pub file: &'static str,
    pub job: &'static str,
    /// The image; empty for a job that calls a workflow.
    pub runs_on: &'static str,
    /// Empty for a job that calls a workflow.
    pub timeout_minutes: &'static str,
    pub needs: &'static [&'static str],
    /// The environment, written as the plain name; empty for none.
    pub environment: &'static str,
    pub permissions: &'static [(&'static str, &'static str)],
    pub outputs: &'static [(&'static str, &'static str)],
}

const READ: &[(&str, &str)] = &[("contents", "read")];
const CODEQL_PERMISSIONS: &[(&str, &str)] = &[("contents", "read"), ("security-events", "write")];
const DIGESTS_OUTPUT: &[(&str, &str)] = &[("sha256", "${{ steps.digests.outputs.sha256 }}")];

/// A job that runs steps on `runs_on` for at most `timeout_minutes`, with `contents: read` and
/// nothing else.
const fn step_job(
    file: &'static str,
    job: &'static str,
    runs_on: &'static str,
    timeout_minutes: &'static str,
) -> JobValues {
    JobValues {
        file,
        job,
        runs_on,
        timeout_minutes,
        needs: &[],
        environment: "",
        permissions: READ,
        outputs: &[],
    }
}

/// Every job's image, time limit, the jobs it waits for, its environment, its permissions and
/// its outputs, exactly. The image decides which system a check or a build runs on; the time
/// limit how long a hung step holds a runner; `needs` what a job waits for and whose outputs it
/// reads; the environment whose approval a job waits for, which only the plain name `release`
/// names unmistakably; the outputs what later jobs read as the verified commit or the digests.
pub const JOB_VALUES: &[JobValues] = &[
    // pr.yml.
    step_job("pr.yml", "checks", "", ""),
    JobValues {
        permissions: CODEQL_PERMISSIONS,
        ..step_job("pr.yml", "codeql", "ubuntu-24.04", "30")
    },
    step_job("pr.yml", "title", "ubuntu-24.04", "10"),
    JobValues {
        permissions: &[("contents", "read"), ("pull-requests", "read")],
        ..step_job("pr.yml", "cross-pr", "ubuntu-24.04", "15")
    },
    JobValues {
        needs: &["checks", "codeql", "title", "cross-pr"],
        permissions: &[],
        ..step_job("pr.yml", "required", "ubuntu-24.04", "5")
    },
    // main.yml.
    step_job("main.yml", "checks", "", ""),
    JobValues {
        permissions: CODEQL_PERMISSIONS,
        ..step_job("main.yml", "codeql", "ubuntu-24.04", "30")
    },
    step_job("main.yml", "package", "", ""),
    step_job("main.yml", "coverage", "ubuntu-24.04", "60"),
    JobValues {
        needs: &["package"],
        ..step_job("main.yml", "digests", "ubuntu-24.04", "15")
    },
    JobValues {
        needs: &["checks", "codeql"],
        permissions: &[("contents", "read"), ("actions", "read")],
        ..step_job("main.yml", "durations", "ubuntu-24.04", "15")
    },
    // nightly.yml.
    step_job("nightly.yml", "advisories", "ubuntu-24.04", "15"),
    step_job("nightly.yml", "fuzz", "ubuntu-24.04", "45"),
    step_job("nightly.yml", "canary", "ubuntu-24.04", "15"),
    // checks.yml.
    step_job("checks.yml", "ci", "${{ matrix.os }}", "75"),
    JobValues {
        needs: &["ci"],
        ..step_job("checks.yml", "trace", "ubuntu-24.04", "15")
    },
    step_job("checks.yml", "web", "ubuntu-24.04", "45"),
    JobValues {
        needs: &["ci"],
        ..step_job("checks.yml", "web-safari", "macos-15", "45")
    },
    // package.yml.
    JobValues {
        outputs: DIGESTS_OUTPUT,
        ..step_job("package.yml", "web", "ubuntu-24.04", "45")
    },
    JobValues {
        outputs: DIGESTS_OUTPUT,
        ..step_job("package.yml", "windows", "windows-2025", "60")
    },
    JobValues {
        outputs: DIGESTS_OUTPUT,
        ..step_job("package.yml", "macos", "macos-15", "75")
    },
    // release.yml.
    JobValues {
        permissions: &[("contents", "read"), ("actions", "read")],
        outputs: &[
            ("commit", "${{ steps.tag.outputs.commit }}"),
            ("tag", "${{ steps.tag.outputs.tag }}"),
        ],
        ..step_job("release.yml", "verify-tag", "ubuntu-24.04", "10")
    },
    JobValues {
        needs: &["verify-tag"],
        ..step_job("release.yml", "checks", "", "")
    },
    JobValues {
        needs: &["verify-tag", "checks"],
        ..step_job("release.yml", "package", "", "")
    },
    JobValues {
        needs: &["verify-tag", "package"],
        ..step_job("release.yml", "attest", "ubuntu-24.04", "15")
    },
    JobValues {
        needs: &["verify-tag", "checks", "package", "attest"],
        environment: "release",
        permissions: &[("contents", "write")],
        ..step_job("release.yml", "publish", "ubuntu-24.04", "15")
    },
];

/// The `id` of every step that has one: (file, job, step, id). Another job or step reads its
/// outputs by that id, so another id leaves them empty: the verified commit, the tag, or the
/// digests a release is compared with.
pub const STEP_IDS: &[(&str, &str, &str, &str)] = &[
    (
        "release.yml",
        "verify-tag",
        "Check that the tag is a signed, annotated version tag on main",
        "tag",
    ),
    (
        "package.yml",
        "web",
        "Record the SHA-256 of each artifact as an output of this job",
        "digests",
    ),
    (
        "package.yml",
        "windows",
        "Record the SHA-256 of each artifact as an output of this job",
        "digests",
    ),
    (
        "package.yml",
        "macos",
        "Record the SHA-256 of each artifact as an output of this job",
        "digests",
    ),
];

/// The `concurrency` of each workflow that has one, exactly: (file, group, cancel-in-progress).
/// A group shared with other runs, or one that cancels, can stop a release or a required check
/// half way through.
pub const CONCURRENCY: &[(&str, &str, &str)] = &[
    (
        "pr.yml",
        "pr-${{ github.event.pull_request.number || github.ref }}",
        "${{ github.event_name == 'pull_request' }}",
    ),
    ("release.yml", "release-${{ github.ref_name }}", "false"),
];

/// The settings of a trigger beyond its filters ([`TRIGGERS`]), exactly: (file, event, setting,
/// values); `cron` stands for the `cron:` entries of `schedule`. Without `synchronize` a push to
/// a pull request would not be checked; another schedule would audit less often.
pub const TRIGGER_VALUES: &[(&str, &str, &str, &[&str])] = &[
    (
        "pr.yml",
        "pull_request",
        "types",
        &["opened", "synchronize", "reopened", "edited"],
    ),
    ("pr.yml", "merge_group", "types", &["checks_requested"]),
    ("nightly.yml", "schedule", "cron", &["17 3 * * *"]),
];

/// One input a workflow (`on.workflow_call.inputs`, `on.workflow_dispatch.inputs`) or an action
/// (`inputs`) declares.
pub struct Input {
    pub file: &'static str,
    pub name: &'static str,
    /// The `type`; empty in an action, which has none.
    pub kind: &'static str,
    pub required: &'static str,
    /// The `default`, if any.
    pub default: Option<&'static str>,
}

/// Every input, exactly, besides its description. A default decides what a caller that passes
/// nothing gets: `default: main` for the `ref` of checks.yml would check `main` instead of the
/// pull request.
pub const INPUTS: &[Input] = &[
    Input {
        file: "checks.yml",
        name: "ref",
        kind: "string",
        required: "false",
        default: Some(""),
    },
    Input {
        file: "checks.yml",
        name: "secrets-since",
        kind: "string",
        required: "false",
        default: Some(""),
    },
    Input {
        file: "package.yml",
        name: "ref",
        kind: "string",
        required: "true",
        default: None,
    },
    Input {
        file: "package.yml",
        name: "upload",
        kind: "boolean",
        required: "true",
        default: None,
    },
    Input {
        file: ".github/actions/install-tools/action.yml",
        name: "tools",
        kind: "",
        required: "true",
        default: None,
    },
];

/// The places whose values no table pins, each a path of keys with `*` for any one key and
/// `[*]` for a list item: text shown to people, which runs nothing and is read by nothing. The
/// name of a workflow or a job, and the description of a workflow's or an action's input or
/// output. A job's name is also what a required check is called, but the one required check,
/// `Required checks`, is held by rule 9. A step's name is not among them: [`STEP_ORDER`] holds
/// the steps by their names, so that renaming one is refused as moving one is.
/// `every_value_of_the_real_files_is_held_by_a_table` changes every other value of every file in
/// turn and requires the rules to refuse it.
#[cfg(test)]
pub const DISPLAY_TEXT: &[&str] = &[
    "name",
    "description",
    "jobs.*.name",
    "inputs.*.description",
    "on.workflow_call.inputs.*.description",
    "on.workflow_call.outputs.*.description",
];

/// Whether `place` (as [`render_place`] writes it) is one of [`DISPLAY_TEXT`].
#[cfg(test)]
pub fn is_display_text(place: &str) -> bool {
    DISPLAY_TEXT.iter().any(|pattern| {
        let mut wanted = pattern.split('.');
        let mut given = place.split('.');
        loop {
            match (wanted.next(), given.next()) {
                (None, None) => return true,
                (Some(want), Some(have)) if want == have || want == "*" => {}
                _ => return false,
            }
        }
    })
}

/// The systems of the gate in `checks.yml`, exactly (QA-091): the matrix of the job `trace`, and
/// the images on which the jobs of `parts::JOBS` run every check.
pub const CHECKS_MATRIX: &[&str] = &["windows-2025", "macos-15", "ubuntu-24.04"];

/// The jobs of `package.yml` and the verify steps each runs, with no `if:`, before it records its
/// digests and uploads (SEC-084, SEC-089).
pub const PACKAGE_JOBS: &[(&str, &[&str])] = &[
    (
        "web",
        &[
            "cargo xtask package verify web",
            "cargo xtask package verify paths",
        ],
    ),
    (
        "windows",
        &[
            "cargo xtask package verify portable",
            "cargo xtask package verify installer",
            "cargo xtask package verify paths",
        ],
    ),
    (
        "macos",
        &[
            "cargo xtask package verify dmg",
            "cargo xtask package verify mac-app",
            "cargo xtask package verify paths",
        ],
    ),
];

/// The artifacts `release.yml` may download, each by its exact name.
pub const RELEASE_DOWNLOADS: &[&str] = &[
    "package-web",
    "package-windows",
    "package-macos",
    "checksums",
    "release-notes",
];

/// The artifacts `release.yml` itself may upload.
pub const RELEASE_UPLOADS: &[&str] = &["checksums", "release-notes"];

/// The step of each job of `release.yml` that downloads the packaging artifacts which compares
/// them with the packaging jobs' digests: the first script after the downloads.
pub const RELEASE_DIGEST_CHECKS: &[(&str, &str)] = &[
    (
        "attest",
        "Check the artifacts against the digests of the jobs that built them",
    ),
    (
        "publish",
        "Check every file against the digests of the packaging jobs and SHA256SUMS",
    ),
];

/// The only lines on which a job of `release.yml` that holds `contents: write` may run `gh`, as
/// written once trimmed: whether a release of the tag exists, and the draft's creation.
pub const CONTENTS_WRITE_GH_LINES: &[&str] = &[
    r#"existing="$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases" --jq '.[].tag_name')""#,
    r#"gh release create "$TAG" --repo "$GITHUB_REPOSITORY" --draft --verify-tag \"#,
];

/// The top-level keys of `.config/nextest.toml`: no `scripts`, `experimental` or `store`.
pub const NEXTEST_TOP_KEYS: &[&str] = &["profile"];

/// What a nextest profile may set. No `scripts`, no `overrides`.
pub const NEXTEST_PROFILE_KEYS: &[&str] = &[
    "fail-fast",
    "retries",
    "slow-timeout",
    "default-filter",
    "test-threads",
    "junit",
];

/// How a script is pinned.
pub enum Pin {
    /// Its text, line for line (spaces at the end of a line and empty lines at the end aside).
    Text(&'static str),
    /// The SHA-256 of that text, for a script longer than [`exact::TEXT_LINES`] lines.
    Sha256(&'static str),
}

/// A script of a step, pinned.
pub struct Script {
    /// The file as the other tables name it.
    pub file: &'static str,
    /// The job; empty in an action.
    pub job: &'static str,
    /// The step's name.
    pub step: &'static str,
    pub pin: Pin,
}

/// Every script outside `checks.yml` (whose scripts are [`CHECKS_SCRIPTS`]), exactly. Changing a
/// script changes this table in the same commit, so that the change is seen in review; `cargo
/// xtask workflows --print-digests` prints the table as the files have it.
pub const SCRIPTS: &[Script] = &[
    Script {
        file: "nightly.yml",
        job: "advisories",
        step: "Refuse any branch but main",
        pin: Pin::Text(
            r#"echo "::error::The nightly checks audit main; start them on main."
exit 1"#,
        ),
    },
    Script {
        file: "nightly.yml",
        job: "advisories",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(
            r"rustup toolchain install
cargo --version",
        ),
    },
    Script {
        file: "nightly.yml",
        job: "advisories",
        step: "cargo deny check advisories",
        pin: Pin::Text(r"cargo deny --locked check advisories"),
    },
    Script {
        file: "nightly.yml",
        job: "fuzz",
        step: "Refuse any branch but main",
        pin: Pin::Text(
            r#"echo "::error::The nightly checks audit main; start them on main."
exit 1"#,
        ),
    },
    Script {
        file: "nightly.yml",
        job: "fuzz",
        step: "Install the nightly toolchain pinned for fuzzing",
        pin: Pin::Text(
            r#"case "$FUZZ_TOOLCHAIN" in
  nightly-[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]) ;;
  *)
    echo "::error title=fuzz toolchain not pinned::FUZZ_TOOLCHAIN in nightly.yml is $FUZZ_TOOLCHAIN, not a nightly toolchain by date (nightly-YYYY-MM-DD); record the date first."
    exit 1 ;;
esac
rustup toolchain install
rustup toolchain install "$FUZZ_TOOLCHAIN" --profile minimal
cargo "+$FUZZ_TOOLCHAIN" --version"#,
        ),
    },
    Script {
        file: "nightly.yml",
        job: "fuzz",
        step: "Fetch the fuzz crate's dependencies as its lock file pins them",
        pin: Pin::Text(
            r#"if [ ! -f fuzz/Cargo.lock ]; then
  echo "::error title=fuzz lock file missing::fuzz/Cargo.lock is not committed; the first build writes it, and it is committed before any nightly run."
  exit 1
fi
cargo "+$FUZZ_TOOLCHAIN" fetch --locked --manifest-path fuzz/Cargo.toml"#,
        ),
    },
    Script {
        file: "nightly.yml",
        job: "fuzz",
        step: "Check the fuzz crate's dependencies against deny.toml",
        pin: Pin::Text(
            r#"cargo "+$FUZZ_TOOLCHAIN" deny --manifest-path fuzz/Cargo.toml --locked --config deny.toml check advisories bans licenses sources"#,
        ),
    },
    Script {
        file: "nightly.yml",
        job: "fuzz",
        step: "Build every fuzz target",
        pin: Pin::Text(
            r#"cargo "+$FUZZ_TOOLCHAIN" fuzz build --fuzz-dir fuzz
git diff --exit-code -- fuzz/Cargo.lock"#,
        ),
    },
    Script {
        file: "nightly.yml",
        job: "fuzz",
        step: "Run every fuzz target for 60 seconds",
        pin: Pin::Sha256("8b9b320767cafee49ef315ebc2ddffd756bdb71edc05b434333f3bd62e4c4092"),
    },
    Script {
        file: "nightly.yml",
        job: "canary",
        step: "Refuse any branch but main",
        pin: Pin::Text(
            r#"echo "::error::The nightly checks audit main; start them on main."
exit 1"#,
        ),
    },
    Script {
        file: "nightly.yml",
        job: "canary",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(
            r"rustup toolchain install
cargo --version",
        ),
    },
    Script {
        file: "nightly.yml",
        job: "canary",
        step: "Send the cross-origin preflights and judge the answers",
        pin: Pin::Text(r"cargo xtask canary"),
    },
    Script {
        file: "package.yml",
        job: "web",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(r"rustup toolchain install"),
    },
    Script {
        file: "package.yml",
        job: "web",
        step: "Fetch the sources of every package, for every target",
        pin: Pin::Text(r"cargo fetch --locked"),
    },
    Script {
        file: "package.yml",
        job: "web",
        step: "Write the third-party license bundle",
        pin: Pin::Text(r"cargo xtask package licenses"),
    },
    Script {
        file: "package.yml",
        job: "web",
        step: "Build and check the browser app",
        pin: Pin::Text(r"cargo xtask wasm"),
    },
    Script {
        file: "package.yml",
        job: "web",
        step: "Write the web archive",
        pin: Pin::Text(r"cargo xtask package web"),
    },
    Script {
        file: "package.yml",
        job: "web",
        step: "Check the web archive",
        pin: Pin::Text(r"cargo xtask package verify web"),
    },
    Script {
        file: "package.yml",
        job: "web",
        step: "Search the artifacts for paths of this runner",
        pin: Pin::Text(r"cargo xtask package verify paths"),
    },
    Script {
        file: "package.yml",
        job: "web",
        step: "Record the SHA-256 of each artifact as an output of this job",
        pin: Pin::Text(r"cargo xtask package digests web"),
    },
    Script {
        file: "package.yml",
        job: "windows",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(r"rustup toolchain install"),
    },
    Script {
        file: "package.yml",
        job: "windows",
        step: "Build the portable archive and the installer",
        pin: Pin::Text(r"cargo xtask package windows"),
    },
    Script {
        file: "package.yml",
        job: "windows",
        step: "Unpack the portable archive and run it",
        pin: Pin::Text(r"cargo xtask package verify portable"),
    },
    Script {
        file: "package.yml",
        job: "windows",
        step: "Install, run and uninstall",
        pin: Pin::Text(r"cargo xtask package verify installer"),
    },
    Script {
        file: "package.yml",
        job: "windows",
        step: "Search the artifacts for paths of this runner",
        pin: Pin::Text(r"cargo xtask package verify paths"),
    },
    Script {
        file: "package.yml",
        job: "windows",
        step: "Record the SHA-256 of each artifact as an output of this job",
        pin: Pin::Text(r"cargo xtask package digests windows"),
    },
    Script {
        file: "package.yml",
        job: "macos",
        step: "Install the toolchain named in rust-toolchain.toml, with both macOS targets",
        pin: Pin::Text(
            r"rustup toolchain install
rustup target add x86_64-apple-darwin aarch64-apple-darwin",
        ),
    },
    Script {
        file: "package.yml",
        job: "macos",
        step: "Build the universal app and its disk image",
        pin: Pin::Text(r"cargo xtask package macos"),
    },
    Script {
        file: "package.yml",
        job: "macos",
        step: "Mount the disk image and run the app from it",
        pin: Pin::Text(r"cargo xtask package verify dmg"),
    },
    Script {
        file: "package.yml",
        job: "macos",
        step: "Drive the app's window, menu bar and shortcuts from the disk image",
        pin: Pin::Text(r"cargo xtask package verify mac-app"),
    },
    Script {
        file: "package.yml",
        job: "macos",
        step: "Search the artifacts for paths of this runner",
        pin: Pin::Text(r"cargo xtask package verify paths"),
    },
    Script {
        file: "package.yml",
        job: "macos",
        step: "Record the SHA-256 of each artifact as an output of this job",
        pin: Pin::Text(r"cargo xtask package digests macos"),
    },
    Script {
        file: "pr.yml",
        job: "title",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(r"rustup toolchain install"),
    },
    Script {
        file: "pr.yml",
        job: "title",
        step: "Check the title",
        pin: Pin::Text(r"cargo xtask title"),
    },
    Script {
        file: "pr.yml",
        job: "cross-pr",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(r"rustup toolchain install"),
    },
    Script {
        file: "pr.yml",
        job: "cross-pr",
        step: "Report the open pull requests that touch the same crates, files or registries",
        pin: Pin::Text(r"cargo xtask cross-pr"),
    },
    Script {
        file: "pr.yml",
        job: "required",
        step: "Fail unless every job passed",
        pin: Pin::Text(
            r#"set -euo pipefail
echo "checks: '$CHECKS'  codeql: '$CODEQL'  title: '$TITLE'  cross-pr: '$CROSS_PR'"
for result in "$CHECKS" "$CODEQL" "$TITLE" "$CROSS_PR"; do
  if [ "$result" != success ]; then
    echo "::error::A required job did not succeed."
    exit 1
  fi
done"#,
        ),
    },
    Script {
        file: "release.yml",
        job: "verify-tag",
        step: "Check that the release environment requires approval and admits only version tags",
        pin: Pin::Sha256("51aa82668d5517e6325be4e27f76c9913e097529765b95c163c6a9ac771ff1c1"),
    },
    Script {
        file: "release.yml",
        job: "verify-tag",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(r"rustup toolchain install"),
    },
    Script {
        file: "release.yml",
        job: "verify-tag",
        step: "Check that the tag is a signed, annotated version tag on main",
        pin: Pin::Sha256("8d100d05535ba507a9100fa69d2ff6e1eab541dc8ea7d2b5bce1f3e0c7ec17d8"),
    },
    Script {
        file: "release.yml",
        job: "attest",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(r"rustup toolchain install"),
    },
    Script {
        file: "release.yml",
        job: "attest",
        step: "Check the artifacts against the digests of the jobs that built them",
        pin: Pin::Text(r"cargo xtask package verify digests"),
    },
    Script {
        file: "release.yml",
        job: "attest",
        step: "Write SHA256SUMS",
        pin: Pin::Text(r"cargo xtask package sums"),
    },
    Script {
        file: "release.yml",
        job: "attest",
        step: "Check SHA256SUMS",
        pin: Pin::Text(r"cargo xtask package verify sums"),
    },
    Script {
        file: "release.yml",
        job: "attest",
        step: "Search the artifacts for paths of this attest runner",
        pin: Pin::Text(r"cargo xtask package verify paths"),
    },
    Script {
        file: "release.yml",
        job: "attest",
        step: "Write the release notes",
        pin: Pin::Text(
            r#"set -euo pipefail
mkdir -p target/package/notes
cargo xtask release-notes "$TAG" > target/package/notes/release-notes.md"#,
        ),
    },
    Script {
        file: "release.yml",
        job: "publish",
        step: "Check that the tag still points at the verified commit",
        pin: Pin::Text(
            r#"set -euo pipefail
now="$(git ls-remote "$GITHUB_SERVER_URL/$GITHUB_REPOSITORY" "refs/tags/$TAG^{}" | cut -f1)"
if [ "$now" != "$COMMIT" ]; then
  echo "::error::$TAG no longer points at the commit that was verified."
  exit 1
fi"#,
        ),
    },
    Script {
        file: "release.yml",
        job: "publish",
        step: "Check every file against the digests of the packaging jobs and SHA256SUMS",
        pin: Pin::Sha256(PUBLISH_DIGEST_CHECK),
    },
    Script {
        file: "release.yml",
        job: "publish",
        step: "Create the draft release",
        pin: Pin::Sha256("35923cd1dcfb8f7b3abdb0ed7e712337957fe10673e37e824f56c07ed17c6d99"),
    },
    // The duration of the checks (QA-092).
    Script {
        file: "main.yml",
        job: "durations",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(r"rustup toolchain install"),
    },
    Script {
        file: "main.yml",
        job: "durations",
        step: "Read the jobs of this run",
        pin: Pin::Text(
            r#"set -euo pipefail
mkdir -p target/durations
gh api --paginate "repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/attempts/$GITHUB_RUN_ATTEMPT/jobs?per_page=100" > target/durations/jobs.json"#,
        ),
    },
    Script {
        file: "main.yml",
        job: "durations",
        step: "Report the duration of each job against the target",
        pin: Pin::Text(
            r#"cargo xtask durations target/durations/jobs.json checks "codeql (rust)""#,
        ),
    },
    // The coverage of QA-069.
    Script {
        file: "main.yml",
        job: "coverage",
        step: "Install the toolchain named in rust-toolchain.toml, with llvm-tools",
        pin: Pin::Text("rustup toolchain install\nrustup component add llvm-tools"),
    },
    Script {
        file: "main.yml",
        job: "coverage",
        step: "Measure coverage and report it against the floors and the baseline",
        pin: Pin::Text(r"cargo xtask coverage"),
    },
    // The rehearsal, on every commit of main, of the release's digest checks: the scripts of the
    // job `attest`, and the script of the job `publish` under the same digest.
    Script {
        file: "main.yml",
        job: "digests",
        step: "Install the toolchain named in rust-toolchain.toml",
        pin: Pin::Text(r"rustup toolchain install"),
    },
    Script {
        file: "main.yml",
        job: "digests",
        step: "Check the artifacts against the digests of the jobs that built them",
        pin: Pin::Text(r"cargo xtask package verify digests"),
    },
    Script {
        file: "main.yml",
        job: "digests",
        step: "Write SHA256SUMS",
        pin: Pin::Text(r"cargo xtask package sums"),
    },
    // The release notes, as `attest` writes them, from what a release made now would publish
    // (REL-013).
    Script {
        file: "main.yml",
        job: "digests",
        step: "Write the release notes a release made now would carry",
        pin: Pin::Text(
            r#"set -euo pipefail
mkdir -p target/package/notes
cargo xtask release-notes rehearsal > target/package/notes/release-notes.md"#,
        ),
    },
    Script {
        file: "main.yml",
        job: "digests",
        step: "Put SHA256SUMS beside them",
        pin: Pin::Text(r"cp target/package/out/SHA256SUMS release/SHA256SUMS"),
    },
    Script {
        file: "main.yml",
        job: "digests",
        step: "Check every file against the digests of the packaging jobs and SHA256SUMS",
        pin: Pin::Sha256(PUBLISH_DIGEST_CHECK),
    },
    Script {
        file: ".github/actions/install-emulators/action.yml",
        job: "",
        step: "Download, verify and install",
        pin: Pin::Sha256("53e11cf7457cddb86317ef5065bebcd5dc0d44e009aa4c4004d637aa5613abe0"),
    },
    Script {
        file: ".github/actions/install-emulators/action.yml",
        job: "",
        step: "Install Rosetta 2 for the x86-64 CLI",
        pin: Pin::Text(
            r#"set -Eeuo pipefail
# Names the command that failed where the run's annotations show it: the log itself
# can be read only by someone signed in.
trap 'echo "::error title=install-emulators failed::line $LINENO: $BASH_COMMAND (exit $?)"' ERR
if ! arch -x86_64 /usr/bin/true 2> /dev/null; then
  sudo softwareupdate --install-rosetta --agree-to-license
fi"#,
        ),
    },
    Script {
        file: ".github/actions/install-emulators/action.yml",
        job: "",
        step: "Show what is installed",
        pin: Pin::Text(
            r#"set -Eeuo pipefail
# Names the command that failed where the run's annotations show it: the log itself
# can be read only by someone signed in.
trap 'echo "::error title=install-emulators failed::line $LINENO: $BASH_COMMAND (exit $?)"' ERR
echo "Firebase CLI: $FIRECRAFT_FIREBASE_CLI"
echo "Emulator JARs: $FIREBASE_EMULATORS_PATH"
java -version"#,
        ),
    },
    Script {
        file: ".github/actions/install-tools/action.yml",
        job: "",
        step: "Download, verify and install",
        pin: Pin::Sha256("5a7fdd1cb0d279b2e41a7746a17926ddef2edd10813b6f70a4fa5703e024e1e6"),
    },
    Script {
        file: ".github/actions/install-tools/action.yml",
        job: "",
        step: "Show the installed versions",
        pin: Pin::Sha256("fdaba0f7cf2ab4d8955cc92db9dcf10fadfa2cfcda42aab97fe1c002032eb356"),
    },
];

/// The SHA-256 of the plain comparison of the job `publish` of release.yml, which the job
/// `digests` of main.yml runs too: one digest for both, so that what is rehearsed on every commit
/// is, byte for byte, what a release runs.
pub const PUBLISH_DIGEST_CHECK: &str =
    "4506492d018b94dba42151fd5dd66e68d56367d978953420345ae206cbae9230";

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
        findings.extend(exact::check_workflow(name, &text));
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
        findings.extend(exact::check_action(display, &text));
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
    findings.extend(exact::check_nextest(NEXTEST_CONFIG, &text));
    read = read.saturating_add(1);
    for script in SCRIPTS {
        let read_it =
            names.iter().any(|name| name == script.file) || texts.contains_key(script.file);
        if !read_it {
            findings.push(finding(
                script.file,
                1,
                "QA-094",
                "this file is missing; SCRIPTS in xtask/src/workflows.rs pins a script of it",
            ));
        }
    }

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

/// `cargo xtask workflows --print-digests`: the entries of [`SCRIPTS`] as the files have them
/// now, to paste into this file when a script has changed on purpose.
pub fn print_digests() -> Result<(), String> {
    let root = process::workspace_root()?;
    let mut files: Vec<(String, String)> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let entries = std::fs::read_dir(root.join(WORKFLOWS_DIR))
        .map_err(|error| format!("cannot read {WORKFLOWS_DIR}: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {WORKFLOWS_DIR}: {error}"))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    for name in names {
        let display = format!("{WORKFLOWS_DIR}/{name}");
        files.push((name.clone(), read_text(&root.join(&display), &display)?));
    }
    let mut actions = Vec::new();
    collect_actions(&root.join(ACTIONS_DIR), ACTIONS_DIR, &mut actions)?;
    actions.sort();
    for (path, display) in actions {
        let text = read_text(&path, &display)?;
        files.push((display, text));
    }
    print!("{}", exact::render_table(&files));
    Ok(())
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
            let mut labels: Vec<(&str, usize)> = Vec::new();
            match matrix.and_then(|matrix| matrix.get("os")) {
                Some(os) if os.is_sequence() => {
                    for item in os.items() {
                        labels.push((item.text().unwrap_or_default(), item.line));
                    }
                }
                Some(os) => context.add(os.line, "QA-091", "`matrix.os` must be a list of images"),
                None => {}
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
            if labels.is_empty() {
                context.add(
                    runs_on.line,
                    "QA-091",
                    "`runs-on: ${{ matrix.os }}` needs `strategy.matrix.os`, or an `os` in the \
                     entries of `strategy.matrix.include`",
                );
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
            check_gate(context, root, jobs_line);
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
            check_fuzzing(context, root, jobs_line);
            if !jobs(root)
                .iter()
                .any(|(_, job)| runs_command(job, "cargo xtask canary"))
            {
                context.add(
                    jobs_line,
                    "QA-053",
                    "no job runs `cargo xtask canary`, the cross-origin canary",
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

/// QA-045 in `nightly.yml`: a job runs the fuzz targets (`cargo … fuzz run`) and the same job
/// uploads what libFuzzer writes for a crash or a hang, `fuzz/artifacts/`.
fn check_fuzzing(context: &mut Context<'_>, root: &Node, jobs_line: usize) {
    let fuzzes = |job: &Node| {
        steps(job).iter().any(|step| {
            step.get("run").and_then(Node::text).is_some_and(|script| {
                script.lines().any(|line| {
                    // A run may be tested by `if`, so that a failure is reported before the
                    // next target runs.
                    let words: Vec<&str> = line
                        .split_whitespace()
                        .skip_while(|word| matches!(*word, "if" | "!"))
                        .collect();
                    words.first() == Some(&"cargo")
                        && words
                            .windows(2)
                            .any(|pair| pair == ["fuzz", "run"].as_slice())
                })
            })
        })
    };
    let Some((_, job)) = jobs(root).iter().find(|(_, job)| fuzzes(job)) else {
        context.add(
            jobs_line,
            "QA-045",
            "no job runs the fuzz targets (`cargo fuzz run`)",
        );
        return;
    };
    let uploads = steps(job).iter().any(|step| {
        step.get("uses")
            .and_then(Node::text)
            .is_some_and(|uses| uses.starts_with("actions/upload-artifact@"))
            && step
                .get("with")
                .and_then(|with| with.get("path"))
                .and_then(Node::text)
                .is_some_and(|path| path.trim() == "fuzz/artifacts/")
    });
    if !uploads {
        context.add(
            jobs_line,
            "QA-045",
            "the job that runs the fuzz targets does not upload `fuzz/artifacts/`, where the \
             reproducer of a crash or a hang is written",
        );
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
             that every caller says whether the artifacts are kept for a release",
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
            let retention = step
                .get("with")
                .and_then(|with| with.get("retention-days"))
                .and_then(Node::text);
            if step.get("if").is_some() || retention != Some(PACKAGE_RETENTION) {
                context.add(
                    step.line,
                    "SEC-084",
                    format!(
                        "an upload in `package.yml` has no `if:` and exactly `retention-days: \
                         {PACKAGE_RETENTION}`, so that a dry run keeps its artifacts for one day, \
                         for the rehearsal of the release's digest checks, and only a release for \
                         a week"
                    ),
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

/// The entries of a job's matrix that name an image and parts, in order: (image, parts).
pub fn matrix_jobs(job: &Node) -> Vec<(&str, &str)> {
    job.get("strategy")
        .and_then(|strategy| strategy.get("matrix"))
        .and_then(|matrix| matrix.get("include"))
        .map(Node::items)
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| {
            Some((
                entry.get("os").and_then(Node::text)?,
                entry.get("parts").and_then(Node::text)?,
            ))
        })
        .collect()
}

/// Why the matrix of the job that runs [`GATE_COMMAND`] does not run every check of `cargo xtask
/// ci` exactly once on every system: an entry whose parts `--part` would refuse, or what
/// [`parts::coverage`] finds.
pub fn matrix_problems(job: &Node) -> Vec<String> {
    let rows = ci::rows();
    let mut problems = Vec::new();
    let mut run = Vec::new();
    for (image, names) in matrix_jobs(job) {
        match parts::parse(names, &rows) {
            Ok(parts) => run.push((image, parts)),
            Err(error) => problems.push(format!("{image}: {}", printable(&error))),
        }
    }
    problems.extend(parts::coverage(&run, &rows, CHECKS_MATRIX));
    problems
}

/// QA-030, QA-091 and QA-093, in `checks.yml`: a job runs the parts of `cargo xtask ci` on a
/// matrix that is the whole of it, and another, which waits for it and runs whatever became of
/// it, requires every check of each system and builds the trace.
fn check_gate(context: &mut Context<'_>, root: &Node, jobs_line: usize) {
    let find = |command: &str| {
        jobs(root)
            .iter()
            .find(|(_, job)| runs_command(job, command))
    };
    let gate = find(GATE_COMMAND);
    if let Some((_, job)) = gate {
        if let Some(key) = job.key("if") {
            context.add(
                key.line,
                "QA-093",
                format!("the job that runs `{GATE_COMMAND}` has an `if:` that could skip it"),
            );
        }
        let uploads: Vec<String> = std::iter::once(parts::RECORD.to_owned())
            .chain(
                trace::GATE_PROFILES
                    .iter()
                    .map(|profile| trace::junit_path(profile)),
            )
            .collect();
        check_reports(context, job, GATE_COMMAND, PARTS_VARIABLE, &uploads);
        for problem in matrix_problems(job) {
            context.add(
                job.line,
                "QA-091",
                format!("the job that runs `{GATE_COMMAND}`: {problem}"),
            );
        }
    } else {
        context.add(
            jobs_line,
            "QA-093",
            format!(
                "no job runs `{GATE_COMMAND}`, the same checks a contributor runs locally, as the \
                 whole script of a step"
            ),
        );
    }
    let Some((_, job)) = find(TRACE_COMMAND) else {
        context.add(
            jobs_line,
            "QA-030",
            format!(
                "no job runs `{TRACE_COMMAND}`, which requires every check of every part and \
                 builds the trace, as the whole script of a step"
            ),
        );
        return;
    };
    let needs = job
        .get("needs")
        .and_then(Node::scalar_list)
        .unwrap_or_default();
    if gate.is_some_and(|(id, _)| !needs.contains(&id.text.as_str())) {
        context.add(
            job.line,
            "QA-030",
            format!(
                "the job that runs `{TRACE_COMMAND}` does not need the job whose reports it reads"
            ),
        );
    }
    if !is_always(job) {
        context.add(
            job.line,
            "QA-030",
            format!(
                "the job that runs `{TRACE_COMMAND}` must run with `if: always()`: when a job it \
                 needs is cancelled or gets no machine, it must fail, not be skipped"
            ),
        );
    }
    let images = job
        .get("strategy")
        .and_then(|strategy| strategy.get("matrix"))
        .and_then(|matrix| matrix.get("os"))
        .and_then(Node::scalar_list)
        .unwrap_or_default();
    for image in CHECKS_MATRIX {
        if !images.contains(image) {
            context.add(
                job.line,
                "QA-091",
                format!("the job that runs `{TRACE_COMMAND}` does not judge {image}"),
            );
        }
    }
    let command = command_step(job, TRACE_COMMAND).map(|(at, _)| at);
    let download = steps(job).iter().position(|step| {
        step.get("uses")
            .and_then(Node::text)
            .is_some_and(|uses| uses.starts_with("actions/download-artifact@"))
    });
    if download.is_none() || download > command {
        context.add(
            job.line,
            "QA-030",
            format!("nothing is downloaded before `{TRACE_COMMAND}` reads the reports of the jobs"),
        );
    }
    check_reports(
        context,
        job,
        TRACE_COMMAND,
        IMAGE_VARIABLE,
        &[format!("{}/", trace::OUTPUT_DIR)],
    );
}

/// Whether the condition of a job or step is `always()`.
fn is_always(node: &Node) -> bool {
    matches!(
        node.get("if").and_then(Node::text),
        Some("always()" | "${{ always() }}")
    )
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

/// QA-030, in `checks.yml`: the job `gate` runs `command` in a step that nothing can skip, with
/// the matrix's value in the variable the command reads, and uploads `uploads`, what the command
/// writes, in a later step, even after a failure.
fn check_reports(
    context: &mut Context<'_>,
    gate: &Node,
    command: &str,
    (variable, value): (&str, &str),
    uploads: &[String],
) {
    let gate_step = command_step(gate, command);
    if let Some(key) = gate_step.and_then(|(_, step)| step.key("if")) {
        context.add(
            key.line,
            "QA-093",
            format!("the step that runs `{command}` has an `if:` that could skip it"),
        );
    }
    let given = gate_step
        .and_then(|(_, step)| step.get("env"))
        .and_then(|env| env.get(variable))
        .and_then(Node::text);
    if given != Some(value) {
        context.add(
            gate_step.map_or(gate.line, |(_, step)| step.line),
            "QA-093",
            format!(
                "the step that runs `{command}` must set `{variable}` to its matrix entry's \
                 value, and to nothing else"
            ),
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
            format!(
                "the job that runs `{command}` uploads no report: add an \
                 `actions/upload-artifact` step after it with everything it writes"
            ),
        );
        return;
    };
    if gate_step.is_some_and(|(gate_at, _)| upload_at < gate_at) {
        context.add(
            upload.line,
            "QA-030",
            format!(
                "the reports are uploaded before `{command}` runs, so the upload holds none of \
                 this run's reports: move the upload after it"
            ),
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
    for path in uploads {
        if !listed.contains(path.as_str()) {
            context.add(
                gate.line,
                "QA-030",
                format!("the job that runs `{command}` does not upload {path}, which it writes"),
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
    if !is_always(upload) {
        context.add(
            gate.line,
            "QA-030",
            format!(
                "the reports of `{command}` must be uploaded with `if: always()`: they matter \
                 most when a check failed"
            ),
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
    if !is_always(job) {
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
    // The `coverage` profile measures the same tests (QA-069), so where it exists it has the
    // same filter; `cargo xtask coverage` has a test that it exists.
    let expected = trace::ci_default_filter();
    for name in [trace::CI_PROFILE, crate::coverage::PROFILE] {
        let profile = profiles.get(name);
        if profile.is_none() && name != trace::CI_PROFILE {
            continue;
        }
        let filter = profile
            .and_then(|profile| profile.get("default-filter"))
            .and_then(toml::Value::as_str);
        if filter != Some(expected.as_str()) {
            findings.push(Finding {
                file: display.to_owned(),
                line: header_line(text, name),
                requirement: "QA-030",
                message: format!(
                    "the `{name}` profile must have `default-filter = \"{expected}\"`, built \
                     from CI_EXCLUDED_BINARIES in xtask/src/trace.rs, whose tests the trace \
                     requires to be ignored; change both together"
                ),
            });
        }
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

mod exact;

#[cfg(test)]
mod tests;
