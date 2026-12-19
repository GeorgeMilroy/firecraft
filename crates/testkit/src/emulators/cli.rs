//! Finding the Firebase CLI and checking it against the pinned version.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::HarnessError;

/// The Firebase CLI version the harness requires: the one place it is stated (QA-050). The CLI
/// fixes the versions of the emulators too, because it carries the version, URL and checksum of
/// each emulator JAR in its own package (`lib/emulator/downloadableEmulatorInfo.json`), so this
/// pin fixes the whole suite.
///
/// To change it: install the new version locally, update [`EMULATOR_FILES`] from the new CLI's
/// list, run the end-to-end tests, and update `.github/actions/install-emulators/action.yml`
/// (version, URLs and SHA-256 of the standalone binaries and of the emulator JARs) in the same
/// pull request. The action reads this constant and the file names below, and refuses to run when
/// its own differ.
pub const FIREBASE_CLI_VERSION: &str = "15.26.0";

/// One emulator file that the pinned CLI runs, as its `lib/emulator/downloadableEmulatorInfo.json`
/// lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmulatorFile {
    /// The emulator, by the CLI's name for it (`firebase setup:emulators:<name>`).
    pub emulator: &'static str,
    /// Its version.
    pub version: &'static str,
    /// The file's name in the emulator cache (`downloadPathRelativeToCacheDir`).
    pub file: &'static str,
    /// Its size in bytes (`expectedSize`).
    pub size: u64,
}

/// The emulator files the suite needs, taken from the list inside Firebase CLI
/// [`FIREBASE_CLI_VERSION`]. The CLI starts an emulator from its cache when the file exists there
/// and downloads it otherwise, so the harness checks these before it starts the CLI, and never
/// lets the CLI download (SEC-081). The Authentication and logging emulators run inside the CLI
/// and need no file.
pub const EMULATOR_FILES: [EmulatorFile; 3] = [
    EmulatorFile {
        emulator: "firestore",
        version: "1.22.0",
        file: "cloud-firestore-emulator-v1.22.0.jar",
        size: 136_707_194,
    },
    EmulatorFile {
        emulator: "database",
        version: "4.11.2",
        file: "firebase-database-emulator-v4.11.2.jar",
        size: 34_495_935,
    },
    EmulatorFile {
        emulator: "storage",
        version: "1.1.3",
        file: "cloud-storage-rules-runtime-v1.1.3.jar",
        size: 52_892_936,
    },
];

/// Checks that every file of [`EMULATOR_FILES`] is in `cache` with its expected size.
///
/// # Errors
///
/// [`HarnessError::EmulatorsMissing`], which says how to install them.
pub fn check_emulator_files(cache: &Path) -> Result<(), HarnessError> {
    let missing: Vec<String> = EMULATOR_FILES
        .iter()
        .filter(|file| {
            std::fs::metadata(cache.join(file.file))
                .map(|metadata| !metadata.is_file() || metadata.len() != file.size)
                .unwrap_or(true)
        })
        .map(|file| format!("{} ({} bytes)", file.file, file.size))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(HarnessError::EmulatorsMissing {
            cache: cache.to_path_buf(),
            missing,
        })
    }
}

/// How to get the emulator files, for the error message.
pub(super) fn emulators_hint() -> String {
    let names: Vec<&str> = EMULATOR_FILES.iter().map(|file| file.emulator).collect();
    format!(
        "The harness never lets the CLI download them. Install them once with the pinned CLI: \
         `firebase setup:emulators:<name>` for each of {}, which places them in \
         ~/.cache/firebase/emulators; or download the files that \
         .github/actions/install-emulators names, check their SHA-256 there, and name their \
         directory in FIREBASE_EMULATORS_PATH.",
        names.join(", ")
    )
}

/// The environment variable that names the Firebase CLI executable. When it is unset or empty
/// the harness looks for `firebase` on `PATH`.
pub const CLI_ENV: &str = "FIRECRAFT_FIREBASE_CLI";

/// The file names the CLI can have in a `PATH` directory. On Windows the npm package installs a
/// `firebase.cmd` shim; the standalone binary is an `.exe`.
const fn candidate_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["firebase.cmd", "firebase.exe", "firebase.bat"]
    } else {
        &["firebase"]
    }
}

/// How to get the pinned version, for the error messages.
pub(super) fn install_hint() -> String {
    format!(
        "Install Firebase CLI {FIREBASE_CLI_VERSION} with `npm install --global \
         firebase-tools@{FIREBASE_CLI_VERSION}`, or download the standalone binary of release \
         v{FIREBASE_CLI_VERSION} from \
         https://github.com/firebase/firebase-tools/releases/tag/v{FIREBASE_CLI_VERSION} and \
         name it in the environment variable {CLI_ENV}. The emulators also need Java 21 or later \
         on PATH."
    )
}

/// Finds the CLI: the file named by `named` (the value of [`CLI_ENV`]) when it is set and not
/// empty, otherwise the first candidate name found in the directories of `path` (the value of
/// `PATH`).
///
/// # Errors
///
/// [`HarnessError::CliMissing`] when the named file does not exist or no candidate is on `PATH`.
pub fn locate(named: Option<&OsStr>, path: Option<&OsStr>) -> Result<PathBuf, HarnessError> {
    if let Some(named) = named.filter(|value| !value.is_empty()) {
        let file = PathBuf::from(named);
        return if file.is_file() {
            Ok(file)
        } else {
            Err(HarnessError::CliMissing {
                looked_in: format!("{CLI_ENV}={}", file.display()),
            })
        };
    }
    let dirs: Vec<PathBuf> = path
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .collect();
    for dir in &dirs {
        for name in candidate_names() {
            let file = dir.join(name);
            if file.is_file() {
                return Ok(file);
            }
        }
    }
    Err(HarnessError::CliMissing {
        looked_in: format!(
            "{CLI_ENV} (not set) and the {} directories of PATH",
            dirs.len()
        ),
    })
}

/// [`locate`] with the values of this process's environment.
///
/// # Errors
///
/// As [`locate`].
pub fn locate_from_env() -> Result<PathBuf, HarnessError> {
    let named: Option<OsString> = std::env::var_os(CLI_ENV);
    let path: Option<OsString> = std::env::var_os("PATH");
    locate(named.as_deref(), path.as_deref())
}

/// Checks the output of `firebase --version` against `required`. The CLI prints the bare version
/// on a line of its own; other lines (warnings) are ignored.
///
/// # Errors
///
/// [`HarnessError::CliVersion`] when no line of `output` is exactly `required`.
pub fn check_version(cli: &Path, output: &str, required: &str) -> Result<(), HarnessError> {
    if output.lines().any(|line| line.trim() == required) {
        return Ok(());
    }
    let found = output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && line.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .unwrap_or("no version in its output")
        .to_owned();
    Err(HarnessError::CliVersion {
        cli: cli.to_path_buf(),
        found,
        required: required.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::{
        EMULATOR_FILES, FIREBASE_CLI_VERSION, check_emulator_files, check_version, locate,
    };
    use crate::emulators::HarnessError;

    #[test]
    fn missing_or_truncated_emulator_files_are_an_error_that_says_how_to_install_them() {
        crate::covers!("QA-050");
        let dir = std::env::temp_dir().join(format!(
            "firecraft-emulator-files-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // One file present but truncated, the others absent.
        std::fs::write(dir.join(EMULATOR_FILES[0].file), b"short").unwrap();
        let error = check_emulator_files(&dir).unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();
        let message = error.to_string();
        for file in EMULATOR_FILES {
            assert!(message.contains(file.file), "{message}");
        }
        assert!(message.contains("setup:emulators"), "{message}");
        assert!(message.contains("FIREBASE_EMULATORS_PATH"), "{message}");
    }

    #[test]
    fn a_missing_cli_is_an_error_that_says_how_to_install_it() {
        crate::covers!("QA-050");
        let empty = std::env::temp_dir().join("firecraft-no-such-directory");
        let path = std::env::join_paths([&empty]).unwrap();
        let error = locate(None, Some(&path)).unwrap_err();
        assert!(matches!(error, HarnessError::CliMissing { .. }), "{error}");
        let message = error.to_string();
        assert!(message.contains("Firebase CLI was not found"), "{message}");
        assert!(
            message.contains(&format!("firebase-tools@{FIREBASE_CLI_VERSION}")),
            "{message}"
        );

        let named = OsString::from(empty.join("firebase.exe"));
        let error = locate(Some(&named), Some(&path)).unwrap_err();
        assert!(
            error.to_string().contains("FIRECRAFT_FIREBASE_CLI="),
            "{error}"
        );
    }

    #[test]
    fn an_empty_variable_falls_back_to_path() {
        crate::covers!("QA-050");
        let empty = std::env::temp_dir().join("firecraft-no-such-directory");
        let path = std::env::join_paths([&empty]).unwrap();
        let error = locate(Some(&OsString::new()), Some(&path)).unwrap_err();
        assert!(error.to_string().contains("(not set)"), "{error}");
    }

    #[test]
    fn only_the_pinned_version_is_accepted() {
        crate::covers!("QA-050");
        let cli = std::path::Path::new("firebase");
        check_version(cli, "15.26.0\n", "15.26.0").unwrap();
        check_version(cli, "warning: something\n15.26.0\r\n", "15.26.0").unwrap();
        let error = check_version(cli, "15.25.1\n", "15.26.0").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("15.25.1"), "{message}");
        assert!(message.contains("requires 15.26.0"), "{message}");
        assert!(message.contains("firebase-tools@"), "{message}");
        let error = check_version(cli, "", "15.26.0").unwrap_err();
        assert!(error.to_string().contains("no version"), "{error}");
        // A version that merely contains the pin is not the pin.
        check_version(cli, "15.26.01\n", "15.26.0").unwrap_err();
    }
}
