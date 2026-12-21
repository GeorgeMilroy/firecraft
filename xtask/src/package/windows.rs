//! The Windows x64 artifacts (REL-010): a portable zip archive and an Inno Setup installer, both
//! unsigned, both holding the desktop app, the CLI and the notices.
//!
//! The installer is compiled from `packaging/windows/firecraft.iss` by the Inno Setup compiler
//! `ISCC.exe`, which `FIRECRAFT_ISCC` names or `PATH` holds; the script itself refuses any
//! compiler but the pinned version (`.github/actions/install-tools` installs it, checked against
//! its SHA-256). The installer installs per user without administrator rights
//! (`PrivilegesRequired=lowest`), into `%LOCALAPPDATA%\Programs\FireCraft` by default, with a
//! Start menu entry, an optional desktop shortcut and an uninstaller, under the application
//! identifier as `AppId`, so that a later version updates the same installation.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::third_party::Scope;
use super::zip::{self, Entries};
use super::{CLI_APP, DESKTOP_APP, Names, OUT_DIR, PROGRAMS, Tool};
use crate::ci::Ran;
use crate::repo;

/// The target of the Windows artifacts.
pub const TARGET: &str = "x86_64-pc-windows-msvc";
/// The installer script.
pub const SCRIPT: &str = "packaging/windows/firecraft.iss";
/// The icon of the installer and of its entry in the list of installed apps.
pub const ICON: &str = "apps/firecraft/assets/icon/firecraft.ico";
/// The environment variable that names the Inno Setup compiler.
const ISCC_VARIABLE: &str = "FIRECRAFT_ISCC";
/// The uninstall entry Inno Setup writes for the `AppId`, under the current user.
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\io.github.georgemilroy.firecraft_is1";
/// How long the uninstaller may take to remove everything: it hands over to a copy of itself in
/// the temporary folder, which may still run when the first process has ended.
const UNINSTALL_WAIT: Duration = Duration::from_secs(120);

/// The programs of the artifacts.
fn programs() -> Vec<String> {
    PROGRAMS
        .iter()
        .map(|program| format!("{program}.exe"))
        .collect()
}

/// The files of the portable archive and of the installation, by name.
fn contents(binaries: &BTreeMap<&'static str, PathBuf>, names: &Names) -> Result<Entries, String> {
    let mut files = Entries::new();
    for (package, program) in PROGRAMS.iter().zip(programs()) {
        let path = binaries
            .get(package)
            .ok_or_else(|| format!("the build reported no program {program}"))?;
        let bytes = super::read(path, &program)?;
        files.insert(program, bytes);
    }
    files.extend(super::notice_files(names, Scope::Windows)?);
    Ok(files)
}

fn only_on_windows(what: &str) -> Result<(), String> {
    if cfg!(windows) {
        Ok(())
    } else {
        Err(format!("{what} runs on Windows only"))
    }
}

/// Why the installer script would make Setup ask for administrator rights, or `None` when it
/// installs without them (REL-012, KC-239): `[Setup]` must set `PrivilegesRequired=lowest`, the
/// last value counting as Inno Setup takes the last, and nothing may let the user or the command
/// line choose the administrative mode instead (`PrivilegesRequiredOverridesAllowed`). A script
/// that sets no `PrivilegesRequired` is refused too: Inno Setup's default asks for elevation.
/// Section and key names are compared without regard to case, as Inno Setup reads them.
pub fn privilege_problem(script: &str) -> Option<String> {
    let mut in_setup = false;
    let mut level: Option<String> = None;
    for line in script.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            in_setup = name.trim().eq_ignore_ascii_case("setup");
            continue;
        }
        if !in_setup {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.eq_ignore_ascii_case("PrivilegesRequiredOverridesAllowed") {
            return Some(format!(
                "{SCRIPT} sets `{line}`, which lets the administrative install mode be chosen \
                 (REL-012)"
            ));
        }
        if key.eq_ignore_ascii_case("PrivilegesRequired") {
            level = Some(value.trim().to_ascii_lowercase());
        }
    }
    match level.as_deref() {
        Some("lowest") => None,
        Some(other) => Some(format!(
            "{SCRIPT} sets `PrivilegesRequired={other}`, so Setup would ask for administrator \
             rights; it must be `lowest` (REL-012, KC-239)"
        )),
        None => Some(format!(
            "{SCRIPT} sets no `PrivilegesRequired` in [Setup], and Inno Setup's default asks for \
             administrator rights; it must be `lowest` (REL-012, KC-239)"
        )),
    }
}

/// `package windows`.
pub fn package(names: &Names) -> Result<(), String> {
    only_on_windows("`cargo xtask package windows`")?;
    // Refused before anything is built: an installer that asks for elevation is never written.
    if let Some(problem) = privilege_problem(&repo::read(SCRIPT)?) {
        return Err(format!("installer: {problem}"));
    }
    let binaries = super::build_desktop(TARGET, &[])?;
    let files = contents(&binaries, names)?;

    let root = names.portable_root();
    let entries: Entries = files
        .iter()
        .map(|(name, bytes)| (format!("{root}/{name}"), bytes.clone()))
        .collect();
    let archive = zip::write(&entries)?;
    let out = super::out_dir()?;
    super::write(&out.join(names.portable()), &archive, &names.portable())?;
    println!("wrote {OUT_DIR}/{}", names.portable());

    let stage = super::fresh_work_dir("windows-installer")?;
    for (name, bytes) in &files {
        super::write(&stage.join(name), bytes, name)?;
    }
    let iscc = compiler()?;
    let script = repo::path(SCRIPT)?;
    let setup_name = names.setup();
    let base = setup_name.strip_suffix(".exe").unwrap_or(&setup_name);
    Tool::new("installer: compile", &iscc)
        .arg("/Qp")
        .arg(define("AppVersion", &names.version))
        .arg(define("SourceDir", &stage.display().to_string()))
        .arg(define("OutputDir", &out.display().to_string()))
        .arg(define("OutputBaseFilename", base))
        .arg(define("IconFile", &repo::path(ICON)?.display().to_string()))
        .arg(&script)
        .run()?;
    let setup = out.join(&setup_name);
    if !setup.is_file() {
        return Err(format!(
            "installer: the compiler succeeded but {OUT_DIR}/{setup_name} is missing"
        ));
    }
    println!("wrote {OUT_DIR}/{setup_name}");
    Ok(())
}

/// A `/D` definition of the Inno Setup preprocessor.
fn define(name: &str, value: &str) -> String {
    format!("/D{name}={value}")
}

/// The Inno Setup compiler: `FIRECRAFT_ISCC`, or `ISCC.exe` on `PATH`.
fn compiler() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os(ISCC_VARIABLE) {
        return Ok(PathBuf::from(path));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join("ISCC.exe"))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            format!(
                "installer: the Inno Setup compiler ISCC.exe is not on PATH and {ISCC_VARIABLE} \
                 is not set; install the version that .github/actions/install-tools pins"
            )
        })
}

/// Runs the app's self-test and the CLI's `--version` from `dir`, as the step `step`.
fn run_apps(step: &str, dir: &Path, names: &Names) -> Result<(), String> {
    let self_test = format!("{step}: self-test");
    super::self_test(&self_test, dir.join(format!("{DESKTOP_APP}.exe")))
        .current_dir(dir)
        .run()?;
    let version = format!("{step}: CLI version");
    let output = Tool::new(&version, dir.join(format!("{CLI_APP}.exe")))
        .arg("--version")
        .current_dir(dir)
        .run()?;
    let expected = format!("{CLI_APP} {}", names.version);
    if output.stdout.lines().next().map(str::trim) != Some(expected.as_str()) {
        return Err(format!(
            "{version}: `{CLI_APP} --version` does not start with `{expected}`"
        ));
    }
    Ok(())
}

/// Fails unless each program in `files` imports only DLLs that every supported Windows has, so
/// that it starts on a PC without the Visual C++ Redistributable (REL-011).
fn check_imports(step: &str, artifact: &str, files: &Entries) -> Result<(), String> {
    for program in programs() {
        let bytes = files
            .get(&program)
            .ok_or_else(|| format!("{step}: {artifact} lacks {program}"))?;
        crate::pe::check_program(&format!("{artifact}: {program}"), bytes)
            .map_err(|error| format!("{step}: {error}"))?;
    }
    Ok(())
}

/// The files of `dir` and below, by their path from it, with `/`. Anything that is neither a
/// file nor a folder (a link) is an error, unless `skip` says to pass over it; `skip` sees each
/// entry before it is read, by its path and type.
pub fn files_under(
    dir: &Path,
    skip: &dyn Fn(&str, &std::fs::FileType) -> bool,
) -> Result<Entries, String> {
    let mut found = Entries::new();
    let mut pending = vec![(dir.to_path_buf(), String::new())];
    while let Some((path, prefix)) = pending.pop() {
        let entries =
            std::fs::read_dir(&path).map_err(|error| format!("cannot read {prefix}: {error}"))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("cannot read {prefix}: {error}"))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let shown = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let file_type = entry
                .file_type()
                .map_err(|error| format!("cannot read {shown}: {error}"))?;
            if skip(&shown, &file_type) {
                continue;
            }
            if file_type.is_dir() {
                pending.push((entry.path(), shown));
            } else if file_type.is_file() {
                let bytes = super::read(&entry.path(), &shown)?;
                found.insert(shown, bytes);
            } else {
                return Err(format!("{shown} is neither a file nor a folder"));
            }
        }
    }
    Ok(found)
}

/// What is wrong with an installed or unpacked copy, `found`, against the files `expected`:
/// each expected file must be there with its bytes; `allowed_extra` names files that may also be
/// there (the uninstaller).
pub fn compare(
    what: &str,
    expected: &Entries,
    found: &Entries,
    allowed_extra: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, bytes) in expected {
        match found.get(name) {
            None => problems.push(format!("{what} lacks {name}")),
            Some(actual) if actual != bytes => problems.push(format!("{what} has another {name}")),
            Some(_) => {}
        }
    }
    for name in found.keys() {
        if !expected.contains_key(name) && !allowed_extra(name) {
            problems.push(format!("{what} has {name}, which does not belong there"));
        }
    }
    problems
}

/// The files that an artifact must contain: the programs as built, and the notices.
/// The build is asked again, which rebuilds nothing that is up to date, so that the programs are
/// found where cargo says they are.
fn expected(names: &Names) -> Result<Entries, String> {
    let binaries = super::build_desktop(TARGET, &[])?;
    contents(&binaries, names)
}

/// `package verify portable`.
pub fn verify_portable(names: &Names) -> Result<Ran, String> {
    only_on_windows("`cargo xtask package verify portable`")?;
    let path = repo::path(OUT_DIR)?.join(names.portable());
    let entries = zip::read(&super::read(&path, &names.portable())?)
        .map_err(|error| format!("verify portable: {error}"))?;
    let root = format!("{}/", names.portable_root());
    let mut inside = Entries::new();
    for (name, bytes) in &entries {
        let inner = name
            .strip_prefix(&root)
            .ok_or_else(|| format!("verify portable: {name} is outside the folder {root}"))?;
        inside.insert(inner.to_owned(), bytes.clone());
    }
    let problems = compare("the portable archive", &expected(names)?, &inside, &|_| {
        false
    });
    if !problems.is_empty() {
        return Err(format!("verify portable: {}", problems.join("; ")));
    }
    check_imports("verify portable", &names.portable(), &inside)?;
    let searched = super::scan_for_paths(
        entries
            .iter()
            .map(|(name, bytes)| (format!("{}: {name}", names.portable()), bytes.as_slice())),
    )?;
    let dir = super::fresh_work_dir("portable-test")?;
    zip::unpack(&entries, &dir)?;
    run_apps("verify portable", &dir.join(names.portable_root()), names)?;
    Ok(super::path_search_outcome(
        searched,
        &names.portable(),
        &format!(
            "{}: the expected files, no path of this machine; from it {}",
            names.portable(),
            super::self_test_scope()
        ),
    ))
}

/// The Start menu entry the installer makes for the current user.
fn start_menu_entry() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|appdata| {
        PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join(format!("{}.lnk", super::PRODUCT))
    })
}

/// Whether the uninstall entry exists, by `reg query`.
fn uninstall_entry_exists() -> Result<bool, String> {
    let status = std::process::Command::new("reg")
        .args(["query", UNINSTALL_KEY])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|error| format!("could not start `reg query`: {error}"))?;
    Ok(status.success())
}

/// The last lines of an Inno Setup log, for a failure's message.
fn log_tail(log: &Path) -> String {
    std::fs::read(log).map_or_else(
        |_| String::from("(no log was written)"),
        |bytes| {
            let text = String::from_utf8_lossy(&bytes);
            super::tail(&text, 15).join("\n  ")
        },
    )
}

/// The uninstaller and its data files in an installation, which Inno Setup adds at install time:
/// extras the comparison with the build allows.
fn is_uninstaller(name: &str) -> bool {
    name.starts_with("unins000.")
}

/// The uninstaller's data files, which Inno Setup writes at install time on the user's machine and
/// which record the installation folder: every `unins000.*` but the uninstaller program, which
/// comes from the setup.
fn written_at_install(name: &str) -> bool {
    name.starts_with("unins000.") && name != "unins000.exe"
}

/// Why the installer test must not run on this machine, if it must not. It installs under the
/// real `AppId`, so with FireCraft already installed for this user it would register that
/// installation anew in its own folder and then uninstall it, with the Start menu entry they
/// share. So it runs only where neither the uninstall entry nor the Start menu entry exists, and
/// whatever it then finds to clean up is its own.
fn refusal(uninstall_entry: bool, start_menu_entry: bool) -> Result<(), String> {
    let mut found = Vec::new();
    if uninstall_entry {
        found.push(format!("the uninstall entry {UNINSTALL_KEY}"));
    }
    if start_menu_entry {
        found.push(format!("the Start menu entry {}.lnk", super::PRODUCT));
    }
    if found.is_empty() {
        return Ok(());
    }
    Err(format!(
        "verify installer: {} exists, so {} is installed for this user (or an earlier test was \
         stopped before it cleaned up). The test installs under the same application identifier \
         and would take over and then remove that installation, so it does not run; uninstall {} \
         first, or run the test where it is not installed",
        found.join(" and "),
        super::PRODUCT,
        super::PRODUCT
    ))
}

/// What is left of the test installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Left {
    uninstaller: bool,
    uninstall_entry: bool,
    start_menu_entry: bool,
    folder: bool,
}

/// A step of the cleanup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    RunUninstaller,
    DeleteUninstallEntry,
    RemoveStartMenuEntry,
    RemoveFolder,
}

/// The steps that clean up what is `left`: the uninstaller first, while it is there and has not
/// run; after it, whatever it did not remove.
fn cleanup_steps(left: Left, uninstaller_ran: bool) -> Vec<Step> {
    if left.uninstaller && !uninstaller_ran {
        return vec![Step::RunUninstaller];
    }
    [
        (left.uninstall_entry, Step::DeleteUninstallEntry),
        (left.start_menu_entry, Step::RemoveStartMenuEntry),
        (left.folder, Step::RemoveFolder),
    ]
    .into_iter()
    .filter_map(|(is_left, step)| is_left.then_some(step))
    .collect()
}

/// The test installation, which is removed when this is dropped, on every way out of
/// [`verify_installer`]: an error, a panic or success, when there is nothing left. It is made
/// only after [`refusal`] found no installation of the user's, so that everything it removes is
/// the test's own.
struct TestInstallation {
    folder: PathBuf,
    start_menu_entry: Option<PathBuf>,
}

impl TestInstallation {
    fn left(&self) -> Left {
        Left {
            uninstaller: self.folder.join("unins000.exe").is_file(),
            // When `reg` cannot tell, the entry is taken to be there, and `reg delete` of an
            // entry that is not there does no harm.
            uninstall_entry: uninstall_entry_exists().unwrap_or(true),
            start_menu_entry: self.start_menu_entry.as_deref().is_some_and(Path::exists),
            folder: self.folder.exists(),
        }
    }

    /// Waits until the uninstaller, which hands over to a copy of itself, has removed what it
    /// removes, or [`UNINSTALL_WAIT`] has passed.
    fn wait_for_uninstaller(&self) {
        let started = Instant::now();
        while started.elapsed() < UNINSTALL_WAIT {
            let left = self.left();
            if !left.folder && !left.uninstall_entry && !left.start_menu_entry {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    fn perform(&self, step: Step) -> std::io::Result<()> {
        match step {
            Step::RunUninstaller => {
                std::process::Command::new(self.folder.join("unins000.exe"))
                    .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
                    .stdin(std::process::Stdio::null())
                    .status()?;
                self.wait_for_uninstaller();
                Ok(())
            }
            Step::DeleteUninstallEntry => std::process::Command::new("reg")
                .args(["delete", UNINSTALL_KEY, "/f"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|_| ()),
            Step::RemoveStartMenuEntry => self
                .start_menu_entry
                .as_deref()
                .map_or(Ok(()), std::fs::remove_file),
            Step::RemoveFolder => std::fs::remove_dir_all(&self.folder),
        }
    }

    /// Uninstalls what is installed, then removes what the uninstaller left; each step is tried
    /// once, and what is still there is reported.
    fn clean_up(&self) {
        let mut uninstaller_ran = false;
        let mut steps = cleanup_steps(self.left(), uninstaller_ran);
        if steps.is_empty() {
            return;
        }
        if steps == [Step::RunUninstaller] {
            if let Err(error) = self.perform(Step::RunUninstaller) {
                println!("verify installer: cleaning up, the uninstaller failed: {error}");
            }
            uninstaller_ran = true;
            steps = cleanup_steps(self.left(), uninstaller_ran);
        }
        for step in steps {
            if let Err(error) = self.perform(step) {
                println!("verify installer: cleaning up, {step:?} failed: {error}");
            }
        }
        let left = self.left();
        if cleanup_steps(left, uninstaller_ran).is_empty() {
            println!("verify installer: the test installation was removed");
        } else {
            println!("verify installer: after cleaning up, this is left: {left:?}");
        }
    }
}

impl Drop for TestInstallation {
    fn drop(&mut self) {
        self.clean_up();
    }
}

/// `package verify installer`: installs silently into a folder of the work directory, checks the
/// installed files, the Start menu entry and the uninstall entry, runs the self-test and the CLI
/// from the installation, uninstalls silently and checks that nothing is left. It refuses to run
/// where FireCraft is installed for the user ([`refusal`]), and removes its installation on every
/// way out ([`TestInstallation`]).
pub fn verify_installer(names: &Names) -> Result<Ran, String> {
    only_on_windows("`cargo xtask package verify installer`")?;
    let entry = start_menu_entry();
    refusal(
        uninstall_entry_exists()?,
        entry.as_deref().is_some_and(Path::exists),
    )?;
    let setup = repo::path(OUT_DIR)?.join(names.setup());
    let setup_bytes = super::read(&setup, &names.setup())?;
    let setup_searched = super::scan_for_paths([(names.setup(), setup_bytes.as_slice())])?;
    let work = super::fresh_work_dir("installer-test")?;
    let dir = work.join(super::PRODUCT);
    let _installation = TestInstallation {
        folder: dir.clone(),
        start_menu_entry: entry.clone(),
    };
    let install_log = work.join("install.log");
    let mut dir_arg = OsString::from("/DIR=");
    dir_arg.push(dir.as_os_str());
    let mut log_arg = OsString::from("/LOG=");
    log_arg.push(install_log.as_os_str());
    let install = Tool::new("verify installer: install", &setup)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
        .arg(&dir_arg)
        .arg(&log_arg)
        .run();
    if let Err(error) = install {
        return Err(format!(
            "{error}\nlast lines of the setup log:\n  {}",
            super::redact(&log_tail(&install_log), &super::machine_paths())
        ));
    }

    let installed = files_under(&dir, &|_, _| false)?;
    let mut problems = compare(
        "the installation",
        &expected(names)?,
        &installed,
        &is_uninstaller,
    );
    if !installed.contains_key("unins000.exe") {
        problems.push(String::from("the installation has no uninstaller"));
    }
    if !entry.as_deref().is_some_and(Path::is_file) {
        problems.push(String::from(
            "the Start menu entry FireCraft.lnk is missing",
        ));
    }
    if !uninstall_entry_exists()? {
        problems.push(format!("the uninstall entry {UNINSTALL_KEY} is missing"));
    }
    if !problems.is_empty() {
        return Err(format!("verify installer: {}", problems.join("; ")));
    }
    // The uninstaller's data files (`unins000.dat`, `unins000.msg`) are left out: Inno Setup
    // writes them at install time, on the user's machine, and its log records the installation
    // folder there, which here lies in the workspace. They are no build artifact. The uninstaller
    // program itself comes from the setup and is searched, as is every file that was built.
    let installation_searched = super::scan_for_paths(
        installed
            .iter()
            .filter(|(name, _)| !written_at_install(name))
            .map(|(name, bytes)| (format!("installed {name}"), bytes.as_slice())),
    )?;
    check_imports("verify installer", "the installation", &installed)?;
    run_apps("verify installer", &dir, names)?;

    let uninstall_log = work.join("uninstall.log");
    let mut log_arg = OsString::from("/LOG=");
    log_arg.push(uninstall_log.as_os_str());
    let uninstall = Tool::new("verify installer: uninstall", dir.join("unins000.exe"))
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .arg(&log_arg)
        .run();
    if let Err(error) = uninstall {
        return Err(format!(
            "{error}\nlast lines of the uninstall log:\n  {}",
            super::redact(&log_tail(&uninstall_log), &super::machine_paths())
        ));
    }
    let started = Instant::now();
    loop {
        let mut left = Vec::new();
        if dir.exists() {
            left.push(String::from("the installation folder"));
        }
        if entry.as_deref().is_some_and(Path::exists) {
            left.push(String::from("the Start menu entry"));
        }
        if uninstall_entry_exists()? {
            left.push(String::from("the uninstall entry"));
        }
        if left.is_empty() {
            break;
        }
        if started.elapsed() > UNINSTALL_WAIT {
            return Err(format!(
                "verify installer: {} seconds after the silent uninstall, these are left: {}\n\
                 last lines of the uninstall log:\n  {}",
                UNINSTALL_WAIT.as_secs(),
                left.join(", "),
                super::redact(&log_tail(&uninstall_log), &super::machine_paths())
            ));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(super::path_search_outcome(
        setup_searched && installation_searched,
        &names.setup(),
        &format!(
            "{}: no path of this machine in it or in what it installed; installed and \
             uninstalled silently for the current user; from the installation {}, and \
             nothing was left",
            names.setup(),
            super::self_test_scope()
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        ICON, Left, SCRIPT, Step, cleanup_steps, compare, define, files_under, is_uninstaller,
        privilege_problem, refusal, written_at_install,
    };
    use crate::package::zip::Entries;
    use firecraft_testkit::covers;

    fn files(names: &[&str]) -> Entries {
        names
            .iter()
            .map(|name| ((*name).to_owned(), name.as_bytes().to_vec()))
            .collect()
    }

    #[test]
    fn an_installation_is_compared_with_what_was_built() {
        covers!("REL-010");
        let expected = files(&["firecraft.exe", "NOTICE"]);
        let uninstaller = |name: &str| name.starts_with("unins000.");
        assert!(
            compare(
                "x",
                &expected,
                &files(&["firecraft.exe", "NOTICE", "unins000.exe", "unins000.dat"]),
                &uninstaller
            )
            .is_empty()
        );
        let mut changed = files(&["firecraft.exe", "NOTICE", "stray.dll"]);
        changed.insert(String::from("NOTICE"), b"other".to_vec());
        assert_eq!(
            compare("x", &expected, &changed, &uninstaller),
            [
                "x has another NOTICE",
                "x has stray.dll, which does not belong there"
            ]
        );
        assert_eq!(
            compare("x", &expected, &files(&["NOTICE"]), &uninstaller),
            ["x lacks firecraft.exe"]
        );
    }

    /// The preprocessor directives the script may use: none that includes or defines anything.
    const DIRECTIVES: &[&str] = &["#if", "#ifndef", "#error", "#endif"];

    /// The keys of `[Setup]` the script may set, each once: Inno Setup takes the last value of a
    /// key, so a second `PrivilegesRequired` would override the first.
    const SETUP_KEYS: &[&str] = &[
        "AppId",
        "AppName",
        "AppVersion",
        "AppVerName",
        "AppPublisher",
        "AppPublisherURL",
        "AppSupportURL",
        "AppUpdatesURL",
        "AppCopyright",
        "VersionInfoVersion",
        "VersionInfoProductName",
        "VersionInfoProductVersion",
        "VersionInfoDescription",
        "PrivilegesRequired",
        "DefaultDirName",
        "DisableProgramGroupPage",
        "DisableWelcomePage",
        "ArchitecturesAllowed",
        "ArchitecturesInstallIn64BitMode",
        "MinVersion",
        "SourceDir",
        "OutputDir",
        "OutputBaseFilename",
        "SetupIconFile",
        "UninstallDisplayIcon",
        "UninstallDisplayName",
        "Compression",
        "SolidCompression",
        "WizardStyle",
        "CloseApplications",
        "RestartApplications",
    ];

    /// The entries of every other section the script may have, exactly: no `[Code]`, no
    /// `[Registry]`, `[UninstallRun]` or other section, and no entry that runs or installs more.
    const ENTRIES: &[(&str, &[&str])] = &[
        (
            "Languages",
            &[r#"Name: "english"; MessagesFile: "compiler:Default.isl""#],
        ),
        (
            "Tasks",
            &[
                r#"Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked"#,
            ],
        ),
        (
            "Files",
            &[
                r#"Source: "firecraft.exe"; DestDir: "{app}"; Flags: ignoreversion"#,
                r#"Source: "firecraft-cli.exe"; DestDir: "{app}"; Flags: ignoreversion"#,
                r#"Source: "LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion"#,
                r#"Source: "LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion"#,
                r#"Source: "NOTICE"; DestDir: "{app}"; Flags: ignoreversion"#,
                r#"Source: "THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion"#,
            ],
        ),
        (
            "Icons",
            &[
                r#"Name: "{autoprograms}\FireCraft"; Filename: "{app}\firecraft.exe""#,
                r#"Name: "{autodesktop}\FireCraft"; Filename: "{app}\firecraft.exe"; Tasks: desktopicon"#,
            ],
        ),
        (
            "Run",
            &[
                r#"Filename: "{app}\firecraft.exe"; Description: "{cm:LaunchProgram,FireCraft}"; Flags: nowait postinstall skipifsilent"#,
            ],
        ),
    ];

    /// What in `script` is outside the lists above: a preprocessor directive, a section, a key
    /// of `[Setup]` (or one set twice) or an entry. Inno Setup reads section and key names
    /// without regard to case, and so are they compared here.
    fn script_problems(script: &str) -> Vec<String> {
        let mut problems = Vec::new();
        let mut section: Option<String> = None;
        let mut seen_sections: Vec<String> = Vec::new();
        let mut seen_keys: Vec<String> = Vec::new();
        for line in script.lines().map(str::trim) {
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if line.starts_with('#') {
                let word = line.split_whitespace().next().unwrap_or_default();
                if !DIRECTIVES.contains(&word.to_ascii_lowercase().as_str()) {
                    problems.push(format!("the directive `{line}`"));
                }
                continue;
            }
            if let Some(name) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                let name = name.trim().to_ascii_lowercase();
                let known = name == "setup"
                    || ENTRIES
                        .iter()
                        .any(|(known, _)| known.eq_ignore_ascii_case(&name));
                if !known {
                    problems.push(format!("the section [{name}]"));
                } else if seen_sections.contains(&name) {
                    problems.push(format!("a second section [{name}]"));
                }
                seen_sections.push(name.clone());
                section = Some(name);
                continue;
            }
            match section.as_deref() {
                None => problems.push(format!("`{line}` outside a section")),
                Some("setup") => {
                    let key = line
                        .split_once('=')
                        .map(|(key, _)| key.trim().to_ascii_lowercase())
                        .unwrap_or_default();
                    if !SETUP_KEYS
                        .iter()
                        .any(|known| known.eq_ignore_ascii_case(&key))
                    {
                        problems.push(format!("the [Setup] line `{line}`"));
                    } else if seen_keys.contains(&key) {
                        problems.push(format!("a second `{key}` in [Setup]"));
                    }
                    seen_keys.push(key);
                }
                Some(name) => {
                    let allowed = ENTRIES
                        .iter()
                        .find(|(known, _)| known.eq_ignore_ascii_case(name))
                        .map(|(_, entries)| *entries)
                        .unwrap_or_default();
                    if !allowed.contains(&line) {
                        problems.push(format!("the [{name}] entry `{line}`"));
                    }
                }
            }
        }
        problems
    }

    /// What the installer must do, read from its script: per user without administrator rights
    /// (REL-012), the identifier as `AppId`, a Start menu entry, an optional desktop shortcut,
    /// every file of the artifact, and only the pinned compiler; and nothing more: no section,
    /// directive or entry outside the lists above, so that no code, registry entry or program
    /// run is added without this test being changed with it.
    #[test]
    fn the_installer_script_installs_per_user_under_the_application_identifier() {
        covers!("REL-010");
        let script = crate::repo::read(SCRIPT).unwrap();
        let problems = script_problems(&script);
        assert!(problems.is_empty(), "{SCRIPT} has {problems:?}");
        for line in [
            "AppId=io.github.georgemilroy.firecraft",
            "PrivilegesRequired=lowest",
            "DefaultDirName={autopf}\\FireCraft",
            "AppVersion={#AppVersion}",
            "SetupIconFile={#IconFile}",
            "OutputBaseFilename={#OutputBaseFilename}",
            "ArchitecturesAllowed=x64compatible",
            "Name: \"{autoprograms}\\FireCraft\"; Filename: \"{app}\\firecraft.exe\"",
            "#if Ver < EncodeVer(6, 7, 1, 0) || Ver >= EncodeVer(6, 7, 2, 0)",
        ] {
            assert!(
                script.lines().any(|candidate| candidate.trim() == line),
                "{SCRIPT} lacks the line `{line}`"
            );
        }
        assert!(script.contains("Tasks: desktopicon"));
        assert!(script.contains("Flags: unchecked"));
        for file in [
            "firecraft.exe",
            "firecraft-cli.exe",
            "LICENSE-MIT",
            "LICENSE-APACHE",
            "NOTICE",
            "THIRD-PARTY-LICENSES.txt",
        ] {
            assert!(
                script.contains(&format!("Source: \"{file}\"; DestDir: \"{{app}}\"")),
                "{SCRIPT} does not install {file}"
            );
        }
        assert!(!script.contains("PrivilegesRequiredOverridesAllowed"));
        assert!(crate::repo::path(ICON).unwrap().is_file());
        assert_eq!(define("AppVersion", "0.0.1"), "/DAppVersion=0.0.1");
    }

    /// REL-012: the installer of the repository installs without administrator rights, and any
    /// script that would ask for them is refused, whatever the case of its names, wherever the
    /// last value stands, and when the setting is missing (Inno Setup's default elevates).
    #[test]
    fn the_installer_never_asks_for_administrator_rights() {
        covers!("REL-012");
        let script = crate::repo::read(SCRIPT).unwrap();
        assert_eq!(privilege_problem(&script), None);
        let lowest = "[Setup]\nAppName=x\nPrivilegesRequired=lowest\n[Files]\n";
        assert_eq!(privilege_problem(lowest), None);
        assert_eq!(
            privilege_problem("[setup]\n  privilegesrequired = Lowest\n"),
            None
        );
        for (script, expected) in [
            ("[Setup]\nPrivilegesRequired=admin\n", "=admin`"),
            ("[Setup]\nPrivilegesRequired=poweruser\n", "=poweruser`"),
            (
                "[Setup]\nPrivilegesRequired=lowest\nprivilegesrequired = admin\n",
                "=admin`",
            ),
            ("[Setup]\nAppName=x\n", "sets no `PrivilegesRequired`"),
            (
                "[Files]\nPrivilegesRequired=lowest\n",
                "sets no `PrivilegesRequired`",
            ),
            (
                "[Setup]\nPrivilegesRequired=lowest\nPrivilegesRequiredOverridesAllowed=dialog\n",
                "administrative install mode",
            ),
        ] {
            let problem = privilege_problem(script).unwrap_or_default();
            assert!(problem.contains(expected), "{script:?}: {problem:?}");
            assert!(problem.contains("REL-012"), "{problem}");
        }
        // A comment or a preprocessor line never counts as the setting.
        assert!(
            privilege_problem("[Setup]\n; PrivilegesRequired=lowest\n#if 0\n#endif\n").is_some()
        );
        // The value of another section never counts as the setting.
        assert!(
            privilege_problem(
                "[Setup]\nPrivilegesRequired=admin\n[Code]\nPrivilegesRequired=lowest\n"
            )
            .is_some()
        );
    }

    #[test]
    fn a_section_directive_or_entry_added_to_the_installer_script_is_refused() {
        covers!("REL-010");
        let script = crate::repo::read(SCRIPT).unwrap();
        let in_section =
            |section: &str, line: &str| script.replacen(section, &format!("{section}\n{line}"), 1);
        for (mutated, expected) in [
            (
                format!("{script}\n[Code]\nprocedure X; begin end;\n"),
                "[code]",
            ),
            (format!("{script}\n[code]\n"), "[code]"),
            (
                in_section("[Setup]", "PrivilegesRequired=admin"),
                "second `privilegesrequired`",
            ),
            (
                format!("{script}\n[Setup]\nprivilegesrequired = admin\n"),
                "second `privilegesrequired`",
            ),
            (
                in_section("[Setup]", "PrivilegesRequiredOverridesAllowed=dialog"),
                "[Setup] line",
            ),
            (
                in_section("[Run]", r#"Filename: "cmd.exe"; Parameters: "/c x""#),
                "[run] entry",
            ),
            (
                format!("{script}\n[UninstallRun]\nFilename: \"x.exe\"\n"),
                "[uninstallrun]",
            ),
            (format!("{script}\n[Registry]\n"), "[registry]"),
            (format!("#include \"other.iss\"\n{script}"), "directive"),
            (format!("#define AppId \"x\"\n{script}"), "directive"),
            (format!("Stray=1\n{script}"), "outside a section"),
        ] {
            let problems = script_problems(&mutated);
            assert!(
                problems.iter().any(|problem| problem.contains(expected)),
                "{expected}: {problems:?}"
            );
        }
    }

    #[test]
    fn the_installer_test_refuses_to_run_over_an_installation_of_the_user() {
        covers!("REL-010");
        assert!(refusal(false, false).is_ok());
        for (key, entry) in [(true, false), (false, true), (true, true)] {
            let message = refusal(key, entry).unwrap_err();
            assert!(message.contains("does not run"), "{message}");
            assert!(message.contains("uninstall FireCraft first"), "{message}");
            assert_eq!(message.contains("_is1"), key, "{message}");
            assert_eq!(message.contains("FireCraft.lnk"), entry, "{message}");
        }
    }

    #[test]
    fn the_test_installation_is_cleaned_up_whatever_is_left() {
        covers!("REL-010");
        let nothing = Left {
            uninstaller: false,
            uninstall_entry: false,
            start_menu_entry: false,
            folder: false,
        };
        assert!(cleanup_steps(nothing, false).is_empty());
        let installed = Left {
            uninstaller: true,
            uninstall_entry: true,
            start_menu_entry: true,
            folder: true,
        };
        // The uninstaller first, while it is there.
        assert_eq!(cleanup_steps(installed, false), [Step::RunUninstaller]);
        // What it left, it removes after it; also when it did not run.
        assert_eq!(
            cleanup_steps(installed, true),
            [
                Step::DeleteUninstallEntry,
                Step::RemoveStartMenuEntry,
                Step::RemoveFolder
            ]
        );
        let partly = Left {
            uninstall_entry: true,
            folder: true,
            ..nothing
        };
        assert_eq!(
            cleanup_steps(partly, false),
            [Step::DeleteUninstallEntry, Step::RemoveFolder]
        );
        assert_eq!(
            cleanup_steps(
                Left {
                    start_menu_entry: true,
                    ..nothing
                },
                true
            ),
            [Step::RemoveStartMenuEntry]
        );
        assert!(written_at_install("unins000.dat"));
        assert!(written_at_install("unins000.msg"));
        assert!(!written_at_install("unins000.exe"));
        assert!(!written_at_install("firecraft.exe"));
        assert!(is_uninstaller("unins000.dat"));
        assert!(is_uninstaller("unins000.exe"));
        assert!(!is_uninstaller("firecraft.exe"));
    }

    #[test]
    fn a_folder_is_read_whole_and_only_what_the_caller_names_is_passed_over() {
        covers!("REL-010");
        let dir = firecraft_testkit::TempDir::new("files-under").unwrap();
        std::fs::create_dir_all(dir.path().join("a").join("b")).unwrap();
        std::fs::create_dir_all(dir.path().join(".meta")).unwrap();
        std::fs::write(dir.path().join("top.txt"), b"1").unwrap();
        std::fs::write(dir.path().join("a").join("b").join("deep.txt"), b"2").unwrap();
        std::fs::write(dir.path().join(".meta").join("x"), b"3").unwrap();
        let all = files_under(dir.path(), &|_, _| false).unwrap();
        assert_eq!(
            all.keys().map(String::as_str).collect::<Vec<_>>(),
            [".meta/x", "a/b/deep.txt", "top.txt"]
        );
        let some = files_under(dir.path(), &|name, kind| name == ".meta" && kind.is_dir()).unwrap();
        assert_eq!(
            some.keys().map(String::as_str).collect::<Vec<_>>(),
            ["a/b/deep.txt", "top.txt"]
        );
        assert_eq!(some.get("top.txt").map(Vec::as_slice), Some(&b"1"[..]));
    }
}
