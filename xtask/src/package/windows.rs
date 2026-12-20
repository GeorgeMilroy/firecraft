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
use super::{CLI_APP, DESKTOP_APP, Names, OUT_DIR, Tool};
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
fn programs() -> [String; 2] {
    [format!("{DESKTOP_APP}.exe"), format!("{CLI_APP}.exe")]
}

/// The files of the portable archive and of the installation, by name.
fn contents(binaries: &BTreeMap<&'static str, PathBuf>, names: &Names) -> Result<Entries, String> {
    let mut files = Entries::new();
    for (package, program) in [DESKTOP_APP, CLI_APP].into_iter().zip(programs()) {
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

/// `package windows`.
pub fn package(names: &Names) -> Result<(), String> {
    only_on_windows("`cargo xtask package windows`")?;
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
    Tool::new(&self_test, dir.join(format!("{DESKTOP_APP}.exe")))
        .arg("--self-test")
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
pub fn verify_portable(names: &Names) -> Result<(), String> {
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
    super::scan_for_paths(
        entries
            .iter()
            .map(|(name, bytes)| (format!("{}: {name}", names.portable()), bytes.as_slice())),
    )?;
    let dir = super::fresh_work_dir("portable-test")?;
    zip::unpack(&entries, &dir)?;
    run_apps("verify portable", &dir.join(names.portable_root()), names)?;
    println!(
        "{}: the expected files, no path of this machine; the self-test passed from it",
        names.portable()
    );
    Ok(())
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

/// `package verify installer`: installs silently into a folder of the work directory, checks the
/// installed files, the Start menu entry and the uninstall entry, runs the self-test and the CLI
/// from the installation, uninstalls silently and checks that nothing is left.
pub fn verify_installer(names: &Names) -> Result<(), String> {
    only_on_windows("`cargo xtask package verify installer`")?;
    let setup = repo::path(OUT_DIR)?.join(names.setup());
    let setup_bytes = super::read(&setup, &names.setup())?;
    super::scan_for_paths([(names.setup(), setup_bytes.as_slice())])?;
    let work = super::fresh_work_dir("installer-test")?;
    let dir = work.join(super::PRODUCT);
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
    let mut problems = compare("the installation", &expected(names)?, &installed, &|name| {
        name.starts_with("unins000.")
    });
    if !installed.contains_key("unins000.exe") {
        problems.push(String::from("the installation has no uninstaller"));
    }
    let entry = start_menu_entry();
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
    // The uninstaller's data files (`unins000.dat`, `unins000.msg`) are written when the app is
    // installed, on the user's machine, and record the folder it was installed into: they are
    // no build artifact, and here that folder is inside the workspace. The uninstaller program
    // itself comes out of the setup and is searched like every other installed file.
    super::scan_for_paths(
        installed
            .iter()
            .filter(|(name, _)| !name.starts_with("unins000.") || name.as_str() == "unins000.exe")
            .map(|(name, bytes)| (format!("installed {name}"), bytes.as_slice())),
    )?;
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
    println!(
        "{}: installed and uninstalled silently for the current user; the self-test passed from \
         the installation, and nothing was left",
        names.setup()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ICON, SCRIPT, compare, define, files_under};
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

    /// What the installer must do, read from its script: per user without administrator rights
    /// (REL-012), the identifier as `AppId`, a Start menu entry, an optional desktop shortcut,
    /// every file of the artifact, and only the pinned compiler.
    #[test]
    fn the_installer_script_installs_per_user_under_the_application_identifier() {
        covers!("REL-010");
        let script = crate::repo::read(SCRIPT).unwrap();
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
