//! The browser app's release build and its checks: `cargo xtask wasm` and the `wasm size` and
//! `web hashes` rows of `cargo xtask ci` (ARC-065, SEC-070 to SEC-072).
//!
//! The build, step by step:
//!
//! 1. The tools are checked: Trunk, `wasm-bindgen` and `wasm-opt` at the versions pinned in
//!    `apps/firecraft-web/Trunk.toml`, and `wasm-bindgen` at the version of the `wasm-bindgen`
//!    crate in `Cargo.lock`, which its output must match. A missing tool means the check did not
//!    run; a wrong version fails.
//! 2. Trunk builds in release mode, offline and locked, so that it neither downloads a tool nor
//!    changes the lock file (KC-203), with the build paths remapped (SEC-089, KC-204).
//! 3. The output is finished from its final bytes (see [`dist`]): file names, references,
//!    integrity values and the content security policy, whose hosts come from the egress allow
//!    list in `crates/ports/src/egress.rs`.
//! 4. Everything is verified again from the files on disk, and the module is measured against
//!    its size budget.
//!
//! The build runs at most once per process, so that the rows of `cargo xtask ci` that need it
//! share one build.

mod dist;
mod html;
mod policy;
mod size;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use crate::ci::Ran;
use crate::{process, repo};

/// The browser app's directory, where Trunk runs.
const APP_DIR: &str = "apps/firecraft-web";
/// Where Trunk writes the build, and where it is finished.
pub const DIST_DIR: &str = "apps/firecraft-web/dist";
/// The pinned versions of the tools.
const TRUNK_CONFIG: &str = "apps/firecraft-web/Trunk.toml";
/// Trunk's lock file in the build directory, which it leaves behind and which is not served.
const TRUNK_LOCK: &str = ".trunk-lock";

/// A tool of the build, and the version `Trunk.toml` pins for it.
struct Tool {
    program: &'static str,
    /// The key in `Trunk.toml`, under `[tools]` unless it is `trunk-version`.
    key: &'static str,
    /// Whether the first line of `<program> --version` shows this version.
    shows: fn(&str, &str) -> bool,
}

const TOOLS: &[Tool] = &[
    Tool {
        program: "trunk",
        key: "trunk-version",
        shows: |line, version| line == format!("trunk {version}"),
    },
    Tool {
        program: "wasm-bindgen",
        key: "wasm_bindgen",
        shows: |line, version| line == format!("wasm-bindgen {version}"),
    },
    Tool {
        // `wasm-opt version 131 (version_131)`.
        program: "wasm-opt",
        key: "wasm_opt",
        shows: |line, version| line.ends_with(&format!("({version})")),
    },
];

/// The version `Trunk.toml` pins for `tool`.
fn pinned(config: &toml::Table, tool: &Tool) -> Result<String, String> {
    let value = if tool.key == "trunk-version" {
        config.get(tool.key)
    } else {
        config
            .get("tools")
            .and_then(toml::Value::as_table)
            .and_then(|tools| tools.get(tool.key))
    };
    value
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{TRUNK_CONFIG} pins no version for {}", tool.program))
}

/// The version of a crate in `Cargo.lock`.
fn locked_version(lock: &str, name: &str) -> Result<String, String> {
    let lock: toml::Table =
        toml::from_str(lock).map_err(|error| format!("Cargo.lock does not parse: {error}"))?;
    let versions: Vec<&str> = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|package| package.get("name").and_then(toml::Value::as_str) == Some(name))
        .filter_map(|package| package.get("version").and_then(toml::Value::as_str))
        .collect();
    match versions.as_slice() {
        [version] => Ok((*version).to_owned()),
        _ => Err(format!(
            "Cargo.lock must hold one version of {name}; it holds {versions:?}"
        )),
    }
}

/// Checks the tools. `Ok(Some(reason))` when one is missing, an error when one has another
/// version than the one pinned.
fn check_tools() -> Result<Option<String>, String> {
    let config: toml::Table = toml::from_str(&repo::read(TRUNK_CONFIG)?)
        .map_err(|error| format!("{TRUNK_CONFIG} does not parse: {error}"))?;
    let bindgen = locked_version(&repo::read("Cargo.lock")?, "wasm-bindgen")?;
    let mut missing = Vec::new();
    for tool in TOOLS {
        let version = pinned(&config, tool)?;
        if tool.key == "wasm_bindgen" && version != bindgen {
            return Err(format!(
                "{TRUNK_CONFIG} pins wasm-bindgen {version}, but Cargo.lock has the crate at \
                 {bindgen}; the two must be equal"
            ));
        }
        let output = Command::new(tool.program)
            .arg("--version")
            .stdin(Stdio::null())
            .output();
        let Ok(output) = output else {
            missing.push(format!("{} {version}", tool.program));
            continue;
        };
        let shown = String::from_utf8_lossy(&output.stdout);
        let line = shown.lines().next().unwrap_or("").trim();
        if !output.status.success() || !(tool.shows)(line, &version) {
            return Err(format!(
                "{} on PATH shows `{line}`, but {TRUNK_CONFIG} pins {version}",
                tool.program
            ));
        }
        println!("{line}");
    }
    if missing.is_empty() {
        Ok(None)
    } else {
        Ok(Some(format!(
            "not installed: {}. Install them as .github/actions/install-tools does, at these \
             versions, and put them on PATH",
            missing.join(", ")
        )))
    }
}

/// The egress allow list, read from its source.
fn hosts() -> Result<policy::Hosts, String> {
    policy::hosts(&repo::read(policy::EGRESS_SOURCE)?)
}

fn dist_path() -> Result<PathBuf, String> {
    repo::path(DIST_DIR)
}

/// The files of the build directory. It must be flat.
fn read(dir: &Path) -> Result<dist::Files, String> {
    let entries = std::fs::read_dir(dir).map_err(|error| {
        format!("cannot read {DIST_DIR} ({error}); build it first with `cargo xtask wasm`")
    })?;
    let mut files = dist::Files::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {DIST_DIR}: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().is_file() {
            return Err(format!(
                "{DIST_DIR}/{name} is not a file; the build directory must be flat"
            ));
        }
        let bytes = std::fs::read(entry.path())
            .map_err(|error| format!("cannot read {DIST_DIR}/{name}: {error}"))?;
        files.insert(name, bytes);
    }
    Ok(files)
}

/// Replaces the files of `old` in `dir` with those of `new`.
fn write(dir: &Path, old: &dist::Files, new: &dist::Files) -> Result<(), String> {
    for name in old.keys().filter(|name| !new.contains_key(*name)) {
        std::fs::remove_file(dir.join(name))
            .map_err(|error| format!("cannot remove {DIST_DIR}/{name}: {error}"))?;
    }
    for (name, bytes) in new {
        std::fs::write(dir.join(name), bytes)
            .map_err(|error| format!("cannot write {DIST_DIR}/{name}: {error}"))?;
    }
    Ok(())
}

/// The paths of the finished build's files, for the build-path search.
pub fn files_on_disk() -> Result<Vec<PathBuf>, String> {
    let dir = dist_path()?;
    Ok(read(&dir)?.keys().map(|name| dir.join(name)).collect())
}

/// Builds and finishes the browser app, once per process.
pub fn build() -> Result<Ran, String> {
    static BUILT: OnceLock<Result<Option<String>, String>> = OnceLock::new();
    let outcome = BUILT.get_or_init(|| {
        build_once().map(|ran| match ran {
            Ran::Passed => None,
            Ran::NotRun(reason) => Some(reason),
        })
    });
    match outcome {
        Ok(None) => Ok(Ran::Passed),
        Ok(Some(reason)) => Ok(Ran::NotRun(reason.clone())),
        Err(message) => Err(message.clone()),
    }
}

fn build_once() -> Result<Ran, String> {
    if let Some(reason) = check_tools()? {
        return Ok(Ran::NotRun(reason));
    }
    let hosts = hosts()?;
    let machine = crate::paths::Machine::here()?;
    println!("Building the browser app with Trunk: release, offline, locked, build paths remapped");
    let status = Command::new("trunk")
        .args(["build", "--release"])
        .current_dir(repo::path(APP_DIR)?)
        .env("CARGO_ENCODED_RUSTFLAGS", crate::paths::rustflags(&machine))
        .stdin(Stdio::null())
        .status()
        .map_err(|error| format!("could not start trunk: {error}"))?;
    if !status.success() {
        return Err(format!("`trunk build --release` failed ({status})"));
    }
    let dir = dist_path()?;
    let lock = dir.join(TRUNK_LOCK);
    if lock.exists() {
        std::fs::remove_file(&lock)
            .map_err(|error| format!("cannot remove {DIST_DIR}/{TRUNK_LOCK}: {error}"))?;
    }
    let output = read(&dir)?;
    let finished = dist::finish(&output, &hosts)?;
    write(&dir, &output, &finished)?;
    // ARC-065: the build itself fails beyond the hard limit; the budgets are the `wasm size` row.
    let module = module(&finished)?;
    if let Some(problem) = size::over_limit(module.len()) {
        return Err(problem);
    }
    for (name, bytes) in &finished {
        println!("{DIST_DIR}/{name}: {} bytes", bytes.len());
    }
    Ok(Ran::Passed)
}

fn module(files: &dist::Files) -> Result<&[u8], String> {
    files
        .iter()
        .find(|(name, _)| name.ends_with(".wasm"))
        .map(|(_, bytes)| bytes.as_slice())
        .ok_or_else(|| format!("{DIST_DIR} holds no WebAssembly module"))
}

/// SEC-070 to SEC-072 on the files on disk: the `web hashes` row and `cargo xtask wasm verify`.
pub fn verify() -> Result<Ran, String> {
    let files = read(&dist_path()?)?;
    let problems = dist::verify(&files, &hosts()?);
    if problems.is_empty() {
        println!(
            "{DIST_DIR}: file names, integrity values and the content security policy match the \
             files"
        );
        Ok(Ran::Passed)
    } else {
        Err(format!(
            "the web build does not match its files (SEC-070, SEC-071, SEC-072):\n  {}",
            problems.join("\n  ")
        ))
    }
}

/// ARC-065 on the module on disk.
pub fn measure() -> Result<Ran, String> {
    let files = read(&dist_path()?)?;
    let module = module(&files)?;
    let measured = size::measure(module)?;
    println!("{}", size::report(&measured));
    let problems = size::problems(&measured, &size::BUDGETS);
    if problems.is_empty() {
        Ok(Ran::Passed)
    } else {
        Err(problems.join("; "))
    }
}

/// Builds once, then runs `check` on the files; reports "not run" when the build could not run.
fn after_build(check: fn() -> Result<Ran, String>) -> Result<Ran, String> {
    match build()? {
        Ran::Passed => check(),
        not_run @ Ran::NotRun(_) => Ok(not_run),
    }
}

/// The `wasm size` row of `cargo xtask ci`.
pub fn size_row() -> Result<Ran, String> {
    after_build(measure)
}

/// The `web hashes` row of `cargo xtask ci`.
pub fn hashes_row() -> Result<Ran, String> {
    after_build(verify)
}

/// `cargo xtask wasm`: the lint for the target, then the build and its checks.
pub fn run_all() -> Result<Ran, String> {
    crate::wasm::run()?;
    match build()? {
        Ran::Passed => {}
        not_run @ Ran::NotRun(_) => return Ok(not_run),
    }
    verify()?;
    measure()
}

/// `cargo xtask wasm smoke`: the web smoke tests against the build on disk, with nextest's `web`
/// profile (QA-053). They need a WebDriver that is already installed; none is ever downloaded.
pub fn smoke(extra: &[&str]) -> Result<Ran, String> {
    verify()?;
    if !process::cargo_subcommand_installed("nextest") {
        return Ok(Ran::NotRun(String::from(
            "cargo-nextest is not installed, and the web smoke tests run only under it (the `web` \
             profile of .config/nextest.toml)",
        )));
    }
    let Some(driver) = webdriver() else {
        return Ok(Ran::NotRun(format!(
            "no WebDriver: none of {} names a directory with a driver, and no {} is on PATH. \
             The web smoke tests have not run",
            DRIVER_VARIABLES
                .iter()
                .map(|(variable, _)| *variable)
                .collect::<Vec<_>>()
                .join(", "),
            DRIVER_VARIABLES
                .iter()
                .map(|(_, program)| *program)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    println!("WebDriver: {}", driver.display());
    let mut args = vec![
        "nextest",
        "run",
        "--locked",
        "--package",
        "firecraft-testkit",
        "--features",
        "web",
        "--profile",
        "web",
        "--run-ignored",
        "only",
    ];
    args.extend_from_slice(extra);
    let status = process::cargo_command(&args)?
        .env(SMOKE_DIST_VARIABLE, dist_path()?)
        .env(SMOKE_DRIVER_VARIABLE, &driver)
        .status()
        .map_err(|error| format!("could not start the web smoke tests: {error}"))?;
    if status.success() {
        Ok(Ran::Passed)
    } else {
        Err(format!("the web smoke tests failed ({status})"))
    }
}

/// The environment variables through which the smoke tests learn the build directory and the
/// driver, as `crates/testkit/src/web` reads them.
const SMOKE_DIST_VARIABLE: &str = "FIRECRAFT_WEB_DIST";
const SMOKE_DRIVER_VARIABLE: &str = "FIRECRAFT_WEBDRIVER";

/// Where a WebDriver may already be installed: the variables GitHub's runner images set to the
/// directory of each driver, and the driver's program name.
const DRIVER_VARIABLES: &[(&str, &str)] = &[
    ("CHROMEWEBDRIVER", "chromedriver"),
    ("EDGEWEBDRIVER", "msedgedriver"),
    ("GECKOWEBDRIVER", "geckodriver"),
];

/// The first installed WebDriver: from the variables above, then from PATH.
fn webdriver() -> Option<PathBuf> {
    let program = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let from_variables = DRIVER_VARIABLES.iter().find_map(|(variable, name)| {
        let dir = PathBuf::from(std::env::var_os(variable)?);
        let path = dir.join(program(name));
        path.is_file().then_some(path)
    });
    from_variables.or_else(|| {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).find_map(|dir| {
            DRIVER_VARIABLES.iter().find_map(|(_, name)| {
                let candidate = dir.join(program(name));
                candidate.is_file().then_some(candidate)
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{TOOLS, locked_version, pinned};
    use firecraft_testkit::covers;

    #[test]
    fn reads_the_pinned_tool_versions_and_the_locked_bindings_version() {
        covers!("SEC-081");
        let config: toml::Table = toml::from_str(
            "trunk-version = \"0.22.2\"\n[tools]\nwasm_bindgen = \"0.2.130\"\n\
             wasm_opt = \"version_131\"\n",
        )
        .unwrap();
        let versions: Vec<String> = TOOLS
            .iter()
            .map(|tool| pinned(&config, tool).unwrap())
            .collect();
        assert_eq!(versions, ["0.22.2", "0.2.130", "version_131"]);
        let shown = [
            "trunk 0.22.2",
            "wasm-bindgen 0.2.130",
            "wasm-opt version 131 (version_131)",
        ];
        for ((tool, version), line) in TOOLS.iter().zip(&versions).zip(shown) {
            assert!((tool.shows)(line, version), "{line}");
            assert!(!(tool.shows)(line, "0.0.1"), "{line}");
        }
        let lock = "version = 4\n[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.130\"\n\
                    [[package]]\nname = \"wasm-bindgen-shared\"\nversion = \"0.2.130\"\n";
        assert_eq!(locked_version(lock, "wasm-bindgen").unwrap(), "0.2.130");
        assert!(locked_version(lock, "trunk").is_err());
    }
}
