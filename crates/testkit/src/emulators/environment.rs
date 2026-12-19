//! The environment the CLI runs in: built from nothing, so that no variable of the person or the
//! machine running the tests reaches it unless it is named here.
//!
//! A denylist cannot work: the CLI and the libraries it bundles read tokens (`GITHUB_TOKEN`,
//! `CLOUDSDK_AUTH_ACCESS_TOKEN`), proxies (`HTTPS_PROXY`, which also breaks the CLI's own upload of
//! the rules to the emulators), endpoint overrides (`FIREBASE_*_URL`, `__FIREBASE_DEFAULTS__`),
//! code to load (`NODE_OPTIONS`), trust anchors (`NODE_EXTRA_CA_CERTS`), and credential files
//! found through `HOME` or `APPDATA`, and new ones appear with each release. So the environment
//! is cleared, and then only the variables below are set.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::HarnessError;
use super::config::Dirs;

/// The variables passed on from the caller's environment, when set: what a shell, Node and Java
/// need to start and find each other. Nothing here names a credential, a proxy or a host.
pub const INHERITED: &[&str] = if cfg!(windows) {
    &[
        // Where `node`, `java` and `cmd.exe` are found.
        "PATH",
        // Windows itself: Java and Node fail without `SystemRoot`; `cmd.exe` uses `ComSpec` and
        // `PATHEXT` to run the npm shim.
        "SystemRoot",
        "windir",
        "SystemDrive",
        "ComSpec",
        "PATHEXT",
        // Not read by CLI 15.26.0, which runs `java` from `PATH`; passed so that a Java tool
        // that looks for it finds the same Java as `PATH`.
        "JAVA_HOME",
    ]
} else {
    &["PATH", "JAVA_HOME"]
};

/// Where the emulator files are: the caller's `FIREBASE_EMULATORS_PATH` when it is set and not
/// empty, otherwise the CLI's default under the caller's real home directory
/// (`<home>/.cache/firebase/emulators`, firebase-tools `lib/emulator/downloadableEmulators.js`),
/// resolved before the home directory is redirected for the CLI.
///
/// # Errors
///
/// When neither the variable nor a home directory is set.
pub fn emulators_path(
    inherited: &dyn Fn(&str) -> Option<OsString>,
) -> Result<PathBuf, HarnessError> {
    if let Some(path) = inherited("FIREBASE_EMULATORS_PATH").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    // Node's `os.homedir()`: `USERPROFILE` on Windows, `HOME` elsewhere.
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    inherited(home)
        .filter(|value| !value.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".cache")
                .join("firebase")
                .join("emulators")
        })
        .ok_or_else(|| {
            HarnessError::Setup(format!(
                "neither FIREBASE_EMULATORS_PATH nor {home} is set, so the emulator files cannot \
                 be found"
            ))
        })
}

/// The variables the harness sets itself, to the suite's own directories or to fixed values.
///
/// `JAVA_TOOL_OPTIONS` sets `user.home` for every Java process the CLI starts, because Java does
/// not take it from `HOME` or `USERPROFILE` but from the operating system's record of the user,
/// so the emulators would otherwise look for stored credentials (such as
/// `~/.config/gcloud/application_default_credentials.json`) in the real home directory. Each JVM
/// then prints one `Picked up JAVA_TOOL_OPTIONS` line on standard error, which the CLI logs (for
/// the Storage rules runtime as a warning) and which does not stop any emulator.
pub fn assigned<'a>(dirs: &'a Dirs, emulators: &'a Path) -> [(&'static str, &'a OsStr); 12] {
    [
        ("HOME", dirs.home.as_os_str()),
        ("USERPROFILE", dirs.home.as_os_str()),
        ("APPDATA", dirs.appdata.as_os_str()),
        ("LOCALAPPDATA", dirs.local_appdata.as_os_str()),
        ("XDG_CONFIG_HOME", dirs.config.as_os_str()),
        ("XDG_CACHE_HOME", dirs.cache.as_os_str()),
        ("TMPDIR", dirs.tmp.as_os_str()),
        ("TEMP", dirs.tmp.as_os_str()),
        ("TMP", dirs.tmp.as_os_str()),
        ("JAVA_TOOL_OPTIONS", dirs.java_options.as_os_str()),
        ("FIREBASE_EMULATORS_PATH", emulators.as_os_str()),
        // The update check would ask the npm registry for the latest version.
        ("NO_UPDATE_NOTIFIER", OsStr::new("1")),
    ]
}

/// Replaces the whole environment of `command` (also what the caller set on it) with the
/// variables of [`INHERITED`], read through `inherited`, and those of [`assigned`]. Every other
/// variable is absent from the CLI's environment.
pub fn apply(
    command: &mut Command,
    dirs: &Dirs,
    emulators: &Path,
    inherited: &dyn Fn(&str) -> Option<OsString>,
) {
    command.env_clear();
    for name in INHERITED {
        if let Some(value) = inherited(name) {
            command.env(name, value);
        }
    }
    for (name, value) in assigned(dirs, emulators) {
        command.env(name, value);
    }
}

/// The caller's environment, as [`apply`] reads it.
pub fn from_process(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;

    use super::{INHERITED, apply, assigned, emulators_path, from_process};
    use crate::emulators::config::{Dirs, project_id};

    /// Variables that must never reach the CLI.
    const HOSTILE: &[&str] = &[
        "GITHUB_TOKEN",
        "GH_TOKEN",
        "ACTIONS_RUNTIME_TOKEN",
        "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
        "FIREBASE_TOKEN",
        "FIREBASE_API_URL",
        "FIREBASE_REALTIME_URL",
        "__FIREBASE_DEFAULTS__",
        "GOOGLE_APPLICATION_CREDENTIALS",
        "GOOGLE_CLOUD_QUOTA_PROJECT",
        "GOOGLE_CLOUD_PROJECT",
        "CLOUDSDK_AUTH_ACCESS_TOKEN",
        "CLOUDSDK_CONFIG",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "NO_PROXY",
        "NODE_OPTIONS",
        "NODE_EXTRA_CA_CERTS",
        "_JAVA_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "FIRESTORE_EMULATOR_BINARY_PATH",
        "DEBUG",
    ];

    /// A stand-in for the CLI that prints its environment.
    fn env_dump() -> Command {
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd.exe");
            command.args(["/d", "/c", "set"]);
            command
        } else {
            Command::new("env")
        };
        command.stdin(Stdio::null()).stderr(Stdio::null());
        command
    }

    /// The variables of `set` or `env` output, by name, upper-cased on Windows where names are
    /// not case-sensitive.
    fn parse(text: &str) -> BTreeMap<String, String> {
        text.lines()
            .filter_map(|line| line.split_once('='))
            .filter(|(name, _)| !name.is_empty())
            .map(|(name, value)| {
                let name = if cfg!(windows) {
                    name.to_ascii_uppercase()
                } else {
                    name.to_owned()
                };
                (name, value.to_owned())
            })
            .collect()
    }

    #[test]
    fn the_cli_gets_only_the_allowed_variables_and_no_hostile_one() {
        crate::covers!("QA-050");
        let dirs = Dirs::create(&std::env::temp_dir(), &project_id()).unwrap();
        // Every variable the harness asks the caller's environment for is recorded, and hostile
        // names get a canary value, as if the caller's environment held them.
        let asked = Mutex::new(Vec::new());
        let inherited = |name: &str| -> Option<OsString> {
            asked.lock().unwrap().push(name.to_owned());
            if HOSTILE.contains(&name) {
                Some(OsString::from("canary"))
            } else {
                from_process(name)
            }
        };
        let emulators = PathBuf::from("emulator-files");
        let mut command = env_dump();
        // Hostile values on the command itself, as a careless caller might set them.
        for name in HOSTILE.iter().chain(&["JAVA_TOOL_OPTIONS"]) {
            command.env(name, "canary");
        }
        apply(&mut command, &dirs, &emulators, &inherited);
        let output = command.output().unwrap();
        std::fs::remove_dir_all(&dirs.root).unwrap();
        assert!(output.status.success(), "{output:?}");
        let seen = parse(&String::from_utf8_lossy(&output.stdout));

        let allowed: Vec<String> = INHERITED
            .iter()
            .copied()
            .chain(assigned(&dirs, &emulators).map(|(name, _)| name))
            .map(|name| {
                if cfg!(windows) {
                    name.to_ascii_uppercase()
                } else {
                    name.to_owned()
                }
            })
            .collect();
        // `cmd.exe` and `env` add nothing of their own, except the few variables Windows
        // computes for every process and `cmd.exe` shows: the current directory per drive
        // (`=C:`, filtered out above by the empty name) and `PROMPT`.
        let extra: Vec<&String> = seen
            .keys()
            .filter(|name| !allowed.contains(name) && name.as_str() != "PROMPT")
            .collect();
        assert!(extra.is_empty(), "unexpected variables: {extra:?}");
        assert!(
            !seen.values().any(|value| value.contains("canary")),
            "a canary reached the CLI: {seen:?}"
        );
        assert_eq!(
            seen.get("FIREBASE_EMULATORS_PATH").map(String::as_str),
            Some("emulator-files")
        );
        let home = dirs.home.to_string_lossy().into_owned();
        for name in ["HOME", "USERPROFILE"] {
            assert_eq!(seen.get(name), Some(&home), "{name}");
        }
        // The caller's own `JAVA_TOOL_OPTIONS` (a canary above) is replaced by the harness's.
        assert_eq!(
            seen.get("JAVA_TOOL_OPTIONS"),
            Some(&format!("-Duser.home=\"{home}\""))
        );
        // Only allowed names were read from the caller's environment.
        let asked = asked.into_inner().unwrap();
        assert!(
            asked.iter().all(|name| INHERITED.contains(&name.as_str())),
            "{asked:?}"
        );
    }

    #[test]
    fn the_emulator_files_are_found_from_the_callers_variable_or_real_home() {
        crate::covers!("QA-050");
        let set = |name: &str| match name {
            "FIREBASE_EMULATORS_PATH" => Some(OsString::from("/files")),
            _ => Some(OsString::from("/home/someone")),
        };
        assert_eq!(emulators_path(&set).unwrap(), PathBuf::from("/files"));
        let unset = |name: &str| match name {
            "FIREBASE_EMULATORS_PATH" => Some(OsString::new()),
            _ => Some(OsString::from("/home/someone")),
        };
        assert_eq!(
            emulators_path(&unset).unwrap(),
            PathBuf::from("/home/someone")
                .join(".cache")
                .join("firebase")
                .join("emulators")
        );
        let nothing = |_: &str| None;
        assert!(emulators_path(&nothing).is_err());
    }
}
