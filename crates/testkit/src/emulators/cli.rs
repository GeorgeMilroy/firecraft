//! Finding the Firebase CLI and checking it against the pinned version.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::HarnessError;

/// The Firebase CLI version the harness requires: the one place it is stated (QA-050). The CLI
/// fixes the versions of the emulators too, because it carries the version, URL and checksum of
/// each emulator JAR in its own package (`lib/emulator/downloadableEmulatorInfo.json`), so this
/// pin fixes the whole suite.
///
/// To change it: install the new version locally, run the end-to-end tests, and update
/// `.github/actions/install-emulators/action.yml` (version, URLs and SHA-256 of the standalone
/// binaries and of the emulator JARs) in the same pull request. The action reads this constant and
/// refuses to run when its own version differs.
pub const FIREBASE_CLI_VERSION: &str = "15.26.0";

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

    use super::{FIREBASE_CLI_VERSION, check_version, locate};
    use crate::emulators::HarnessError;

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
