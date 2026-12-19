//! Finding the Firebase CLI and checking it against the pinned version.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::HarnessError;

/// The Firebase CLI version the harness requires: the one place it is stated (QA-050). The CLI
/// fixes the versions of the emulators too, because it carries the version, URL and checksum of
/// each emulator JAR in its own package (`lib/emulator/downloadableEmulatorInfo.json`), so this
/// pin fixes the whole suite.
///
/// To change it: install the new version locally, update [`EMULATOR_FILES`] from the new CLI's
/// list, run the end-to-end tests, and update `.github/actions/install-emulators/action.yml`
/// (version, URLs and SHA-256 of the standalone binaries and of the emulator JARs) in the same
/// pull request. The action reads this constant and the file names and SHA-256 below, and refuses
/// to run when its own differ.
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
    /// Its SHA-256, in lower-case hexadecimal (`expectedChecksumSHA256`).
    pub sha256: &'static str,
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
        sha256: "9b6498b7f62714d67f48f59b3818883cd682dbcd46b9f59511de81c97bb5166c",
    },
    EmulatorFile {
        emulator: "database",
        version: "4.11.2",
        file: "firebase-database-emulator-v4.11.2.jar",
        size: 34_495_935,
        sha256: "b70d99344caf17c98b6f910fa8f6edf32a7c016cb1035e8915f70d38901eb97f",
    },
    EmulatorFile {
        emulator: "storage",
        version: "1.1.3",
        file: "cloud-storage-rules-runtime-v1.1.3.jar",
        size: 52_892_936,
        sha256: "0cd52db6f6271d62078f805220706377c849220b73bd68aa27078d977df9c900",
    },
];

/// Checks that every file of [`EMULATOR_FILES`] is in `cache` with its expected size and
/// SHA-256. The pinned CLI checks only that a file exists, and a file of the right size with the
/// wrong bytes (a damaged copy) would make the Java emulators fail with an unclear message, so
/// the harness hashes each file, once per test process.
///
/// # Errors
///
/// [`HarnessError::EmulatorsMissing`], which says how to install them.
pub fn check_emulator_files(cache: &Path) -> Result<(), HarnessError> {
    check_files(cache, &EMULATOR_FILES)
}

/// The files whose SHA-256 this process has already confirmed, with the checksum each had: hashing
/// the three files takes about a second, and every suite of a test process uses the same cache.
static CONFIRMED: Mutex<Vec<(PathBuf, &'static str)>> = Mutex::new(Vec::new());

/// [`check_emulator_files`] for any list of files.
pub(super) fn check_files(cache: &Path, files: &[EmulatorFile]) -> Result<(), HarnessError> {
    let missing: Vec<String> = files
        .iter()
        .filter(|file| !is_intact(&cache.join(file.file), file))
        .map(|file| {
            format!(
                "{} ({} bytes, SHA-256 {})",
                file.file, file.size, file.sha256
            )
        })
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

/// Whether `path` is a file with the size and SHA-256 of `file`.
fn is_intact(path: &Path, file: &EmulatorFile) -> bool {
    let right_size = std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() == file.size);
    if !right_size {
        return false;
    }
    let confirmed = |list: &Vec<(PathBuf, &'static str)>| {
        list.iter()
            .any(|(known, sha256)| known == path && *sha256 == file.sha256)
    };
    // A poisoned lock only means another test panicked while holding it; the list stays valid.
    if confirmed(
        &CONFIRMED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    ) {
        return true;
    }
    if sha256_of(path).is_none_or(|digest| digest != file.sha256) {
        return false;
    }
    CONFIRMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((path.to_path_buf(), file.sha256));
    true
}

/// The SHA-256 of the file at `path`, in lower-case hexadecimal, or `None` when it cannot be read.
pub(super) fn sha256_of(path: &Path) -> Option<String> {
    use sha2::Digest as _;
    let mut context = sha2::Sha256::new();
    let mut file = File::open(path).ok()?;
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        context.update(buffer.get(..read)?);
    }
    Some(
        context
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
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
        EMULATOR_FILES, EmulatorFile, FIREBASE_CLI_VERSION, check_emulator_files, check_files,
        check_version, locate, sha256_of,
    };
    use crate::emulators::HarnessError;

    /// The SHA-256 of `abc` (FIPS 180-2, appendix B.1) and of nothing.
    const SHA256_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const SHA256_EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "firecraft-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_hash_is_sha_256() {
        crate::covers!("QA-050");
        let dir = scratch("sha256");
        std::fs::write(dir.join("abc"), b"abc").unwrap();
        std::fs::write(dir.join("empty"), b"").unwrap();
        let abc = sha256_of(&dir.join("abc"));
        let empty = sha256_of(&dir.join("empty"));
        let absent = sha256_of(&dir.join("absent"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(abc.as_deref(), Some(SHA256_ABC));
        assert_eq!(empty.as_deref(), Some(SHA256_EMPTY));
        assert_eq!(absent, None);
        for file in EMULATOR_FILES {
            assert!(
                file.sha256.len() == 64
                    && file
                        .sha256
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
                "{file:?}"
            );
        }
    }

    #[test]
    fn a_file_of_the_right_size_with_the_wrong_bytes_is_refused() {
        crate::covers!("QA-050");
        let dir = scratch("emulator-bytes");
        std::fs::write(dir.join("good.jar"), b"abc").unwrap();
        std::fs::write(dir.join("damaged.jar"), b"abd").unwrap();
        let file = |name: &'static str| EmulatorFile {
            emulator: "stand-in",
            version: "1",
            file: name,
            size: 3,
            sha256: SHA256_ABC,
        };
        let good = check_files(&dir, &[file("good.jar")]);
        // Twice: the second check answers from what the first confirmed.
        let again = check_files(&dir, &[file("good.jar")]);
        let damaged = check_files(&dir, &[file("good.jar"), file("damaged.jar")]);
        std::fs::remove_dir_all(&dir).unwrap();
        good.unwrap();
        again.unwrap();
        let message = damaged.unwrap_err().to_string();
        assert!(message.contains("damaged.jar"), "{message}");
        assert!(message.contains(SHA256_ABC), "{message}");
        assert!(!message.contains("good.jar"), "{message}");
    }

    #[test]
    fn missing_or_truncated_emulator_files_are_an_error_that_says_how_to_install_them() {
        crate::covers!("QA-050");
        let dir = scratch("emulator-files");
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
