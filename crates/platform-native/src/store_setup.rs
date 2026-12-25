//! Where the desktop app and the CLI keep the store, and which keychain holds its device key.
//!
//! A release build keeps the store in the folder of spec 004, section 3 ([`store_directory`])
//! and the device key in the system keychain ([`SystemKeychain`]); it reads no variable that
//! could point it elsewhere.
//!
//! A build with the test-only `testkit` feature (ARC-091) keeps neither there, so that no test
//! touches this machine's keychain or the user's data folder (LOC-017): the store lives in the
//! folder that the variable [`TEST_DATA_VARIABLE`] names, and the device key in a file inside
//! that folder ([`FileKeychain`]). Without the variable such a build has no store at all; it
//! never falls back to the user's folder or the system keychain. The log goes into that folder
//! too when it is named ([`log_directory`](crate::log_directory)). `cargo xtask layers` proves
//! that no release build has the feature, as it does for the test routing of QA-057.
//!
//! [`store_directory`]: crate::store_directory

use std::path::PathBuf;
use std::sync::Arc;

use firecraft_model::Error;
use firecraft_ports::{BoxFuture, KeyProtector, Logger, Random};

use crate::vault::DesktopKeyProtector;
use crate::{FileInstanceLock, RedbStore};

/// The variable that names the data folder of a test build. Only a build with the `testkit`
/// feature reads it.
#[cfg(feature = "testkit")]
pub const TEST_DATA_VARIABLE: &str = "FIRECRAFT_TEST_DATA_DIR";

/// The data folder that a test build is given through `env`: none without [`TEST_DATA_VARIABLE`],
/// or with a relative path.
#[cfg(feature = "testkit")]
pub(crate) fn test_folder(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    env(TEST_DATA_VARIABLE)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The name of the file that holds the device key in a test build's data folder.
#[cfg(feature = "testkit")]
pub const TEST_KEY_FILE: &str = "device-key";

/// Where the store is kept and which keychain holds its key, for this build.
#[derive(Clone, Debug)]
pub struct StoreSetup {
    directory: Result<PathBuf, Error>,
    keychain: Keeper,
}

#[derive(Clone, Debug)]
enum Keeper {
    /// The system keychain, under the app's service: never in a test build.
    #[cfg(not(feature = "testkit"))]
    System,
    /// A file inside the test's data folder.
    #[cfg(feature = "testkit")]
    File(PathBuf),
    /// None: a test build given no data folder.
    #[cfg(feature = "testkit")]
    Missing,
}

/// The code of a test build started without [`TEST_DATA_VARIABLE`], or with a relative path.
#[cfg(feature = "testkit")]
pub const NO_TEST_FOLDER: firecraft_model::ErrorCode =
    firecraft_model::error_code!("store.no_test_folder");

impl StoreSetup {
    /// The setup of this build, from the environment of this process.
    #[must_use]
    pub fn for_this_build() -> Self {
        Self::from_environment(|name| std::env::var_os(name))
    }

    /// The setup of this build, from the environment `env` gives. A release build reads no
    /// variable but those that locate the user's folders.
    #[must_use]
    pub fn from_environment(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Self {
        #[cfg(feature = "testkit")]
        {
            match test_folder(env) {
                Some(folder) => Self {
                    directory: Ok(folder.join("store")),
                    keychain: Keeper::File(folder.join(TEST_KEY_FILE)),
                },
                None => Self {
                    directory: Err(Error::new(
                        firecraft_model::Category::Unsupported,
                        NO_TEST_FOLDER,
                    )),
                    keychain: Keeper::Missing,
                },
            }
        }
        #[cfg(not(feature = "testkit"))]
        {
            let directory = crate::store_directory_for(crate::paths::Os::current(), env)
                .ok_or_else(|| {
                    Error::new(
                        firecraft_model::Category::Unsupported,
                        firecraft_model::error_code!("store.no_location"),
                    )
                });
            Self {
                directory,
                keychain: Keeper::System,
            }
        }
    }

    /// The store's folder, which nothing has created yet.
    ///
    /// # Errors
    ///
    /// `store.no_location` when the environment does not say where the user's folders are; in a
    /// test build, `store.no_test_folder` without the test's folder.
    pub fn directory(&self) -> Result<PathBuf, Error> {
        self.directory.clone()
    }

    /// The instance lock of the store's folder (ARC-045). Making it creates nothing.
    ///
    /// # Errors
    ///
    /// As [`StoreSetup::directory`].
    pub fn instance_lock(&self, logger: Logger) -> Result<FileInstanceLock, Error> {
        self.directory()
            .map(|directory| FileInstanceLock::new(directory, logger))
    }

    /// Opens the store's key-value store in its folder, creating the folder if need be.
    pub fn open_kv(&self, logger: Logger) -> BoxFuture<'static, Result<RedbStore, Error>> {
        match self.directory() {
            Ok(directory) => RedbStore::open(directory, logger),
            Err(error) => Box::pin(async move { Err(error) }),
        }
    }

    /// Whether the device key is kept by the system keychain.
    #[must_use]
    pub const fn uses_system_keychain(&self) -> bool {
        #[cfg(not(feature = "testkit"))]
        {
            matches!(self.keychain, Keeper::System)
        }
        // A test build cannot name the system keychain at all.
        #[cfg(feature = "testkit")]
        {
            false
        }
    }

    /// The key protector over this build's keychain. Making it reads nothing.
    ///
    /// # Errors
    ///
    /// When the system keychain cannot be opened; in a test build without the test's folder,
    /// `store.no_test_folder`.
    pub fn key_protector(&self, random: Arc<dyn Random>) -> Result<Arc<dyn KeyProtector>, Error> {
        match &self.keychain {
            #[cfg(not(feature = "testkit"))]
            Keeper::System => DesktopKeyProtector::system(random)
                .map(|protector| Arc::new(protector) as Arc<dyn KeyProtector>),
            #[cfg(feature = "testkit")]
            Keeper::File(path) => Ok(Arc::new(DesktopKeyProtector::new(
                FileKeychain::new(path.clone()),
                random,
            ))),
            #[cfg(feature = "testkit")]
            Keeper::Missing => Err(Error::new(
                firecraft_model::Category::Unsupported,
                NO_TEST_FOLDER,
            )),
        }
    }
}

/// A [`Keychain`](crate::vault::Keychain) that keeps the device key in a file: test-only code,
/// so that a test build's processes share one key without the system keychain (LOC-017). It
/// protects nothing and exists only with the `testkit` feature.
#[cfg(feature = "testkit")]
#[derive(Clone, Debug)]
pub struct FileKeychain {
    path: PathBuf,
}

#[cfg(feature = "testkit")]
impl FileKeychain {
    /// The key kept in the file at `path`.
    #[must_use]
    pub const fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

#[cfg(feature = "testkit")]
impl crate::vault::Keychain for FileKeychain {
    fn turn(&self) -> &std::sync::Mutex<()> {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        &TURN
    }

    fn read(&self) -> Result<zeroize::Zeroizing<Vec<u8>>, crate::vault::Fault> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(zeroize::Zeroizing::new(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(crate::vault::Fault::Absent)
            }
            Err(_) => Err(failed()),
        }
    }

    fn write(&self, secret: &[u8]) -> Result<(), crate::vault::Fault> {
        std::fs::write(&self.path, secret).map_err(|_| failed())
    }

    fn delete(&self) -> Result<(), crate::vault::Fault> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(crate::vault::Fault::Absent)
            }
            Err(_) => Err(failed()),
        }
    }
}

#[cfg(feature = "testkit")]
const fn failed() -> crate::vault::Fault {
    crate::vault::Fault::Unavailable(firecraft_ports::KeyUnavailable::Failed)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use firecraft_testkit::covers;

    use super::StoreSetup;

    /// A release build reads no test variable: whatever it says, the store is in the user's
    /// folder and the key in the system keychain. Compiled only without the `testkit` feature,
    /// as a release build is.
    #[cfg(not(feature = "testkit"))]
    #[test]
    fn a_build_without_the_test_feature_ignores_the_test_folder() {
        covers!("LOC-017");
        let env = |name: &str| match name {
            "FIRECRAFT_TEST_DATA_DIR" => Some(OsString::from("/elsewhere")),
            "LOCALAPPDATA" => Some(OsString::from(r"C:\Users\someone\AppData\Local")),
            "HOME" => Some(OsString::from("/home/someone")),
            _ => None,
        };
        let setup = StoreSetup::from_environment(env);
        assert!(setup.uses_system_keychain());
        let expected =
            crate::store_directory_for(crate::paths::Os::current(), env).expect("a folder");
        assert_eq!(setup.directory().unwrap(), expected);
        assert!(!setup.directory().unwrap().starts_with("/elsewhere"));
    }

    /// A test build keeps the store and the key in the test's folder, and without that folder
    /// has no store: it never falls back to the user's folder or the system keychain.
    #[cfg(feature = "testkit")]
    #[test]
    fn a_test_build_keeps_everything_in_the_test_folder_or_nowhere() {
        covers!("LOC-017");
        let folder = firecraft_testkit::TempDir::new("store-setup").unwrap();
        let path = folder.path().to_path_buf();
        let env = |name: &str| {
            (name == super::TEST_DATA_VARIABLE).then(|| OsString::from(path.as_os_str()))
        };
        let setup = StoreSetup::from_environment(env);
        assert!(!setup.uses_system_keychain());
        assert_eq!(setup.directory().unwrap(), path.join("store"));

        let random: std::sync::Arc<dyn firecraft_ports::Random> =
            std::sync::Arc::new(crate::OsRandom);
        for missing in [
            StoreSetup::from_environment(|_| None),
            StoreSetup::from_environment(|name| {
                (name == super::TEST_DATA_VARIABLE).then(|| OsString::from("relative"))
            }),
        ] {
            assert!(!missing.uses_system_keychain());
            assert_eq!(
                missing.directory().unwrap_err().code(),
                super::NO_TEST_FOLDER
            );
            assert_eq!(
                missing
                    .key_protector(random.clone())
                    .err()
                    .map(|error| error.code()),
                Some(super::NO_TEST_FOLDER)
            );
        }
    }

    /// The file keychain reads what it wrote, reports a missing file as absent, and deletes it.
    #[cfg(feature = "testkit")]
    #[test]
    fn the_file_keychain_keeps_the_key_in_its_file() {
        covers!("LOC-017");
        use crate::vault::{Fault, Keychain};
        let folder = firecraft_testkit::TempDir::new("file-keychain").unwrap();
        let keychain = super::FileKeychain::new(folder.path().join(super::TEST_KEY_FILE));
        assert!(matches!(keychain.read(), Err(Fault::Absent)));
        keychain.write(&[7; 32]).unwrap();
        assert_eq!(keychain.read().unwrap().as_slice(), &[7; 32]);
        keychain.delete().unwrap();
        assert!(matches!(keychain.read(), Err(Fault::Absent)));
        assert!(matches!(keychain.delete(), Err(Fault::Absent)));
    }
}
