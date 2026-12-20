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
//!    integrity values (on the script's preload and in an import map, for every fetch of it),
//!    the loader, which fetches the module with its integrity value, the tab icon's link, and the
//!    content security policy, whose hosts come from the egress allow list in
//!    `crates/ports/src/egress.rs`. The
//!    page is read with a small tokenizer ([`html`]) that refuses what a browser could read
//!    differently, and its bytes, its style and the module's custom sections are held to what
//!    the build writes ([`content`]).
//! 4. The build fails if a file holds a path of this machine (SEC-089, [`crate::paths`]) or the
//!    module is beyond its hard size limit. With no path of this machine to search for, the
//!    build counts as not run, and so do the checks that need it.
//! 5. Everything is verified again from the files on disk, and the module is measured against
//!    its size budget.
//!
//! The build runs at most once per process, so that the rows of `cargo xtask ci` that need it
//! share one build.

mod content;
pub(crate) mod dist;
/// The header rules of the web archive's samples. The file belongs to the test kit, whose smoke
/// tests' server sends the same headers; it is compiled here by its path because xtask may not
/// depend on the test kit outside its tests (ARC-091).
#[path = "../../crates/testkit/src/hosting.rs"]
pub mod hosting;
#[cfg(test)]
mod hosting_tests;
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
    // SEC-089: the build fails if a file of it holds a path of this machine.
    let search = crate::paths::needles(&machine);
    crate::paths::print_notes(&search);
    let problems = crate::paths::scan_files(
        finished
            .iter()
            .map(|(name, bytes)| (format!("{DIST_DIR}/{name}"), bytes.as_slice())),
        &search,
    );
    if !problems.is_empty() {
        return Err(crate::paths::failure(&problems));
    }
    for (name, bytes) in &finished {
        println!("{DIST_DIR}/{name}: {} bytes", bytes.len());
    }
    let outcome = searched(&search);
    if outcome == Ran::Passed {
        println!("{DIST_DIR}: no path of this machine in any file");
    }
    Ok(outcome)
}

/// What the build's search for paths of this machine shows (SEC-089): with nothing to search for
/// it proves nothing, so the build counts as not run rather than as checked.
fn searched(search: &crate::paths::Search) -> Ran {
    if search.needles.is_empty() {
        Ran::NotRun(String::from(
            "the browser app was built, but not searched for paths of this machine: there is \
             nothing to search for (every path of this machine is too short, and its user and \
             host names are unknown or too common)",
        ))
    } else {
        Ran::Passed
    }
}

/// The WebAssembly module of the build: the one file named `…_bg.wasm`, which must start with the
/// module's magic number, so that no other file is measured in its place.
fn module(files: &dist::Files) -> Result<&[u8], String> {
    let modules: Vec<&Vec<u8>> = files
        .iter()
        .filter(|(name, _)| name.ends_with("_bg.wasm"))
        .map(|(_, bytes)| bytes)
        .collect();
    match modules.as_slice() {
        [module] if module.starts_with(b"\0asm") => Ok(module.as_slice()),
        [_] => Err(format!(
            "the module in {DIST_DIR} does not start with the WebAssembly magic number"
        )),
        _ => Err(format!(
            "{DIST_DIR} must hold one WebAssembly module; it holds {}",
            modules.len()
        )),
    }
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

/// What the header samples of the web archive are made from: the page's policy and the names of
/// the script, the module and the icon, which the headers name by their paths and URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub policy: String,
    pub script: String,
    pub module: String,
    pub icon: String,
}

impl Named {
    /// The names, as the header rules take them.
    pub fn files(&self) -> hosting::Files<'_> {
        hosting::Files {
            script: &self.script,
            module: &self.module,
            icon: &self.icon,
        }
    }
}

/// The one file of `files` whose name ends with `suffix`.
fn only(files: &dist::Files, suffix: &str, what: &str) -> Result<String, String> {
    let found: Vec<&String> = files.keys().filter(|name| name.ends_with(suffix)).collect();
    match found.as_slice() {
        [name] => Ok((*name).clone()),
        _ => Err(format!(
            "the web build must hold one {what}; it holds {}",
            found.len()
        )),
    }
}

/// SEC-070 to SEC-072 on the files of `files`, a copy of the build (the web archive's site), and
/// the page's policy and the names of the script and the icon, from which the header samples are
/// made.
pub fn verify_copy(files: &dist::Files) -> Result<Named, String> {
    let problems = dist::verify(files, &hosts()?);
    if !problems.is_empty() {
        return Err(format!(
            "the copy of the web build does not match its files (SEC-070, SEC-071, SEC-072):\n  {}",
            problems.join("\n  ")
        ));
    }
    module(files)?;
    Ok(Named {
        policy: dist::page_policy(files)?,
        script: only(files, ".js", "script")?,
        module: only(files, "_bg.wasm", "WebAssembly module")?,
        icon: only(files, ".png", "icon")?,
    })
}

/// The files of the finished build on disk, verified.
pub fn finished_files() -> Result<dist::Files, String> {
    let files = read(&dist_path()?)?;
    verify_copy(&files)?;
    Ok(files)
}

/// ARC-065 on the module on disk.
pub fn measure() -> Result<Ran, String> {
    let measured = measure_files(&read(&dist_path()?)?)?;
    println!("{}", size::report(&measured));
    let problems = size::problems(&measured, &size::BUDGETS);
    if problems.is_empty() {
        Ok(Ran::Passed)
    } else {
        Err(problems.join("; "))
    }
}

fn measure_files(files: &dist::Files) -> Result<size::Measured, String> {
    size::measure(module(files)?)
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

/// `cargo xtask wasm smoke [--browser <chrome|edge|firefox>] [<nextest arguments>]`: the web
/// smoke tests against the build on disk, with nextest's `web` profile (QA-053). They need a
/// WebDriver that is already installed; none is ever downloaded. Without `--browser`, the first
/// driver found is used. Every other argument goes to nextest, and so does everything after `--`.
pub fn smoke(extra: &[&str]) -> Result<Ran, String> {
    let (browser, extra) = smoke_arguments(extra)?;
    verify()?;
    let files = read(&dist_path()?)?;
    let policy = dist::page_policy(&files)?;
    if !process::cargo_subcommand_installed("nextest") {
        return Ok(Ran::NotRun(String::from(
            "cargo-nextest is not installed, and the web smoke tests run only under it (the `web` \
             profile of .config/nextest.toml)",
        )));
    }
    let found = webdriver(
        browser,
        |variable| std::env::var_os(variable),
        std::env::var_os("PATH"),
        |path| path.is_file(),
    );
    let Some((driver, path)) = found else {
        let wanted: Vec<&Driver> = DRIVERS
            .iter()
            .filter(|driver| browser.is_none_or(|name| driver.browser == name))
            .collect();
        return Ok(Ran::NotRun(format!(
            "no WebDriver: none of {} names a directory with a driver, and no {} is on PATH. \
             The web smoke tests have not run",
            wanted
                .iter()
                .map(|driver| driver.variable)
                .collect::<Vec<_>>()
                .join(", "),
            wanted
                .iter()
                .map(|driver| driver.program)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    println!("WebDriver for {}: {}", driver.browser, path.display());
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
    args.extend_from_slice(&extra);
    let status = process::cargo_command(&args)?
        .env(SMOKE_DIST_VARIABLE, dist_path()?)
        .env(SMOKE_DRIVER_VARIABLE, &path)
        .env(SMOKE_BROWSER_VARIABLE, driver.browser)
        .env(SMOKE_POLICY_VARIABLE, &policy)
        .status()
        .map_err(|error| format!("could not start the web smoke tests: {error}"))?;
    if status.success() {
        Ok(Ran::Passed)
    } else {
        Err(format!(
            "the web smoke tests failed in {} ({status})",
            driver.browser
        ))
    }
}

/// Splits the arguments of `cargo xtask wasm smoke` into the browser asked for and the arguments
/// for nextest. `--browser` is read only before a `--`; everything else is passed on as given.
fn smoke_arguments<'a>(extra: &[&'a str]) -> Result<(Option<&'static str>, Vec<&'a str>), String> {
    let mut browser = None;
    let mut rest = Vec::new();
    let mut iter = extra.iter().copied();
    while let Some(argument) = iter.next() {
        let value = if argument == "--" {
            rest.push(argument);
            rest.extend(iter.by_ref());
            break;
        } else if argument == "--browser" {
            iter.next()
                .ok_or("`--browser` needs a value: chrome, edge or firefox")?
        } else if let Some(value) = argument.strip_prefix("--browser=") {
            value
        } else {
            rest.push(argument);
            continue;
        };
        let known = DRIVERS
            .iter()
            .find(|driver| driver.browser == value)
            .ok_or_else(|| format!("unknown browser `{value}`: chrome, edge or firefox"))?;
        if browser.replace(known.browser).is_some() {
            return Err(String::from("`--browser` is given twice"));
        }
    }
    Ok((browser, rest))
}

/// The environment variables through which the smoke tests learn the build directory, the
/// driver, its browser and the page's policy (read by this program, so that the tests' server
/// does not read the page by itself), as `crates/testkit/src/web.rs` reads them.
const SMOKE_DIST_VARIABLE: &str = "FIRECRAFT_WEB_DIST";
const SMOKE_DRIVER_VARIABLE: &str = "FIRECRAFT_WEBDRIVER";
const SMOKE_BROWSER_VARIABLE: &str = "FIRECRAFT_WEB_BROWSER";
const SMOKE_POLICY_VARIABLE: &str = "FIRECRAFT_WEB_POLICY";

/// A WebDriver: the browser it drives, the variable GitHub's runner images set to its directory,
/// and its program name.
struct Driver {
    browser: &'static str,
    variable: &'static str,
    program: &'static str,
}

const DRIVERS: &[Driver] = &[
    Driver {
        browser: "chrome",
        variable: "CHROMEWEBDRIVER",
        program: "chromedriver",
    },
    Driver {
        browser: "edge",
        variable: "EDGEWEBDRIVER",
        program: "msedgedriver",
    },
    Driver {
        browser: "firefox",
        variable: "GECKOWEBDRIVER",
        program: "geckodriver",
    },
];

/// The installed WebDriver for `browser`, or without one the first found: from the variables
/// above in their order, then from `path`.
fn webdriver(
    browser: Option<&str>,
    variable: impl Fn(&str) -> Option<std::ffi::OsString>,
    path: Option<std::ffi::OsString>,
    is_file: impl Fn(&Path) -> bool,
) -> Option<(&'static Driver, PathBuf)> {
    let program = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let wanted = || {
        DRIVERS
            .iter()
            .filter(move |driver| browser.is_none_or(|name| driver.browser == name))
    };
    let from_variables = wanted().find_map(|driver| {
        let dir = PathBuf::from(variable(driver.variable)?);
        let candidate = dir.join(program(driver.program));
        is_file(&candidate).then_some((driver, candidate))
    });
    from_variables.or_else(|| {
        std::env::split_paths(&path?).find_map(|dir| {
            wanted().find_map(|driver| {
                let candidate = dir.join(program(driver.program));
                is_file(&candidate).then_some((driver, candidate))
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{
        TOOLS, dist, locked_version, measure_files, module, pinned, searched, smoke_arguments,
        webdriver,
    };
    use crate::ci::Ran;
    use crate::paths::Search;
    use firecraft_testkit::covers;
    use std::path::{Path, PathBuf};

    #[test]
    fn measures_the_module_and_no_other_file() {
        covers!("ARC-065");
        let files = dist::Files::from([
            (String::from("index.html"), vec![b'<'; 10]),
            (String::from("app-0123456789abcdef.js"), vec![b'x'; 3000]),
            (
                String::from("app-0123456789abcdef_bg.wasm"),
                b"\0asm\x01\0\0\0".to_vec(),
            ),
        ]);
        assert_eq!(module(&files).unwrap(), b"\0asm\x01\0\0\0");
        assert_eq!(measure_files(&files).unwrap().uncompressed, 8);
        let mut not_a_module = files.clone();
        not_a_module.insert(
            String::from("app-0123456789abcdef_bg.wasm"),
            b"text".to_vec(),
        );
        assert!(module(&not_a_module).is_err());
    }

    #[test]
    fn a_build_with_nothing_to_search_for_paths_of_this_machine_is_not_run() {
        covers!("SEC-089");
        let nothing = Search {
            needles: Vec::new(),
            notes: vec![String::from("the user name is unknown")],
        };
        let Ran::NotRun(reason) = searched(&nothing) else {
            panic!("a build searched for nothing passed");
        };
        assert!(reason.contains("not searched"), "{reason}");
        let something = Search {
            needles: vec![String::from("/work/firecraft")],
            notes: Vec::new(),
        };
        assert_eq!(searched(&something), Ran::Passed);
    }

    #[test]
    fn reads_the_browser_and_passes_every_other_argument_to_nextest() {
        covers!("QA-053");
        assert_eq!(smoke_arguments(&[]).unwrap(), (None, vec![]));
        assert_eq!(
            smoke_arguments(&["--browser", "firefox", "--no-capture"]).unwrap(),
            (Some("firefox"), vec!["--no-capture"])
        );
        assert_eq!(
            smoke_arguments(&["-E", "test(x)", "--browser=edge", "--", "--browser", "x"]).unwrap(),
            (Some("edge"), vec!["-E", "test(x)", "--", "--browser", "x"])
        );
        assert!(smoke_arguments(&["--browser", "safari"]).is_err());
        assert!(smoke_arguments(&["--browser"]).is_err());
        assert!(smoke_arguments(&["--browser=chrome", "--browser=edge"]).is_err());
    }

    #[test]
    fn finds_the_driver_of_the_browser_asked_for_or_the_first_installed() {
        covers!("QA-053");
        let exe = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let installed = [
            PathBuf::from("edge-dir").join(exe("msedgedriver")),
            PathBuf::from("bin").join(exe("geckodriver")),
            PathBuf::from("bin").join(exe("chromedriver")),
        ];
        let is_file = |path: &Path| installed.iter().any(|file| file == path);
        let variable = |name: &str| (name == "EDGEWEBDRIVER").then(|| "edge-dir".into());
        let path = Some(std::ffi::OsString::from("bin"));
        let found = |browser| {
            webdriver(browser, variable, path.clone(), is_file)
                .map(|(driver, path)| (driver.browser, path))
        };
        assert_eq!(found(None), Some(("edge", installed[0].clone())));
        assert_eq!(
            found(Some("firefox")),
            Some(("firefox", installed[1].clone()))
        );
        assert_eq!(
            found(Some("chrome")),
            Some(("chrome", installed[2].clone()))
        );
        assert_eq!(
            webdriver(Some("chrome"), |_| None, None, is_file).map(|(d, _)| d.browser),
            None
        );
    }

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
