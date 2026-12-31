//! Where FireCraft keeps its files on the desktop, and how its private directories and files are
//! created: the rules the log (ARC-080) and the store (LOC-005 to LOC-007) share.
//!
//! # Modes
//!
//! On Unix a directory is created with mode `0700` and a file with `0600`, given in the call that
//! creates it, so that neither exists for a moment with a wider mode (LOC-007, KC-333). One found
//! with a wider mode is narrowed, and the caller learns that it was ([`Narrowed`]), so that the
//! store can log it as LOC-007 asks. One whose mode cannot be narrowed (one the user does not own)
//! is refused. On Windows nothing is set: a directory inherits the access list of its parent, and
//! FireCraft adds no entry to it (LOC-007, OD-16).
//!
//! # Links
//!
//! A directory or file that is a symbolic link (or, on Windows, a junction or another reparse
//! point) is refused, so that a link planted there cannot send FireCraft's files elsewhere:
//!
//! - a directory is checked with `symlink_metadata` just after it was created or found;
//! - FireCraft's own folder above it ([`APP_FOLDERS`]) is checked in the same way, and before
//!   anything is created in it. The folders above that one are the user's and may be links, as
//!   where a profile was moved to another drive;
//! - a file is opened without following a link where the system allows it: on Windows with
//!   `FILE_FLAG_OPEN_REPARSE_POINT`, so that the handle is the link itself and is refused by its
//!   attributes; on Unix, where safe Rust cannot ask for `O_NOFOLLOW` without the `libc` crate,
//!   the opened file is compared, by device and inode, with what `symlink_metadata` finds at the
//!   path afterwards, and refused unless the path holds that same file and is no link. A file with
//!   a second name (a hard link) is refused on Unix as well.
//!
//! A link swapped into a *directory*'s place in the instant between its check and its use is
//! still followed. On macOS and Linux the same holds for a *file*: it is opened without
//! `O_NOFOLLOW`, and with creation allowed, so a dangling link swapped in after the first check
//! makes FireCraft create the link's target (mode `0600`) before the comparison refuses it. Both
//! need someone able to write into the user's own application data directory, who could change
//! FireCraft's files anyway.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// The operating systems whose locations spec 004 gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    /// Windows.
    Windows,
    /// macOS.
    MacOs,
    /// Linux and other Unix systems that follow the XDG base directories.
    Linux,
}

impl Os {
    /// The system this program was built for.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// The macOS bundle identifier, which names the application support folder (spec 004 section 3).
pub const BUNDLE_ID: &str = "io.github.georgemilroy.firecraft";

/// The names of the folder of FireCraft's own that holds the store's or the log's directory, on
/// Windows, macOS and Linux.
pub const APP_FOLDERS: [&str; 3] = ["FireCraft", BUNDLE_ID, "firecraft"];

/// FireCraft's own folder right above `dir`, if there is one.
fn app_folder_above(dir: &Path) -> Option<&Path> {
    dir.parent().filter(|above| {
        above
            .file_name()
            .is_some_and(|name| APP_FOLDERS.iter().any(|own| name == *own))
    })
}

/// The value of the environment variable `name`, read through `env`, when it is an absolute path.
/// A variable that is unset, empty or relative counts as unset, as the XDG specification asks.
pub(crate) fn absolute(env: &impl Fn(&str) -> Option<OsString>, name: &str) -> Option<PathBuf> {
    env(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The store directory on `os`, reading environment variables through `env` (spec 004 section
/// 3): `%LOCALAPPDATA%\FireCraft\store` on Windows, the local and not the roaming folder (LOC-006);
/// `~/Library/Application Support/<bundle id>/store` on macOS; `$XDG_DATA_HOME/firecraft/store`
/// on Linux, `~/.local/share/firecraft/store` by default.
pub fn store_directory_for(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    match os {
        Os::Windows => {
            absolute(&env, "LOCALAPPDATA").map(|base| base.join("FireCraft").join("store"))
        }
        Os::MacOs => absolute(&env, "HOME").map(|home| {
            home.join("Library")
                .join("Application Support")
                .join(BUNDLE_ID)
                .join("store")
        }),
        Os::Linux => absolute(&env, "XDG_DATA_HOME")
            .or_else(|| absolute(&env, "HOME").map(|home| home.join(".local").join("share")))
            .map(|data| data.join("firecraft").join("store")),
    }
}

/// What [`create_private_dir`] or [`open_private_file`] had to narrow, on Unix: something that
/// existed with a mode wider than the user's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Narrowed(pub bool);

/// Creates `dir` and its parents; on Unix with mode `0700`. An existing `dir` whose mode grants
/// anyone but the user anything is narrowed to `0700`, and the result says so.
///
/// # Errors
///
/// When the directory cannot be created, it or FireCraft's own folder above it is a symbolic link,
/// or its mode cannot be narrowed.
pub fn create_private_dir(dir: &Path) -> io::Result<Narrowed> {
    // Before the directory is created, which would make it where the link leads.
    app_folder_above(dir).map_or(Ok(()), refuse_link)?;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)?;
    app_folder_above(dir).map_or(Ok(()), refuse_link)?;
    refuse_link(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(dir)?.permissions().mode() & 0o077 != 0 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            return Ok(Narrowed(true));
        }
    }
    Ok(Narrowed(false))
}

/// The error of a location that is a link.
pub(crate) fn link_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "a location FireCraft writes to is a symbolic link",
    )
}

/// Refuses `path` if it is a symbolic link (or a junction on Windows).
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] for a link.
pub fn refuse_link(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if is_link(&metadata) => Err(link_error()),
        _ => Ok(()),
    }
}

/// Whether `metadata`, read without following links, is that of a link: a symbolic link, or on
/// Windows any reparse point (a junction is one; other reparse points, which `is_symlink` does not
/// report, are refused too).
pub(crate) fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

/// `FILE_ATTRIBUTE_REPARSE_POINT` of the Windows API.
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// `FILE_FLAG_OPEN_REPARSE_POINT` of the Windows API: open a link itself, not what it points to.
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

/// How [`open_private_file`] opens a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Read and write, created if absent.
    ReadWrite,
    /// Read and write, created; fails if something is already there.
    CreateNew,
}

/// Opens the file `path` for reading and writing without following a link, after the checks of
/// the module documentation; on Unix a file it creates gets mode `0600`, and an existing one with
/// a wider mode is narrowed, which the result says.
///
/// # Errors
///
/// When the file cannot be opened, is a link, has a second name (Unix), or its mode cannot be
/// narrowed.
pub fn open_private_file(path: &Path, access: Access) -> io::Result<(File, Narrowed)> {
    refuse_link(path)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    match access {
        Access::ReadWrite => {
            options.create(true).truncate(false);
        }
        Access::CreateNew => {
            options.create_new(true);
        }
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, FILE_FLAG_OPEN_REPARSE_POINT);
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    refuse_opened_link(path, &metadata)?;
    let narrowed = narrow_file(&file, &metadata)?;
    Ok((file, narrowed))
}

/// Refuses an opened file that is, or was reached through, a link (see the module
/// documentation).
fn refuse_opened_link(path: &Path, opened: &fs::Metadata) -> io::Result<()> {
    #[cfg(windows)]
    {
        // Opened with `FILE_FLAG_OPEN_REPARSE_POINT`: a link is opened as itself.
        let _ = path;
        if is_link(opened) || !opened.is_file() {
            return Err(link_error());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let found = fs::symlink_metadata(path)?;
        if is_link(&found)
            || !opened.is_file()
            || found.dev() != opened.dev()
            || found.ino() != opened.ino()
        {
            return Err(link_error());
        }
        if opened.nlink() > 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a file FireCraft writes to has another name",
            ));
        }
    }
    #[cfg(not(any(windows, unix)))]
    let _ = (path, opened);
    Ok(())
}

/// On Unix, narrows the mode of the opened `file` to `0600` if it grants anyone but the user
/// anything. Fails, and so refuses the file, for a file the user does not own.
fn narrow_file(file: &File, metadata: &fs::Metadata) -> io::Result<Narrowed> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            return Ok(Narrowed(true));
        }
    }
    #[cfg(not(unix))]
    let _ = (file, metadata);
    Ok(Narrowed(false))
}

/// Makes a rename or a creation inside `dir` durable, on Unix, by syncing the directory. Windows
/// offers no safe way to open a directory as a file; NTFS journals the change itself.
///
/// # Errors
///
/// When the directory cannot be opened or synced.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use super::{
        Access, Os, app_folder_above, create_private_dir, open_private_file, store_directory_for,
    };
    use firecraft_testkit::{TempDir, covers};

    fn env(
        pairs: &'static [(&'static str, &'static str)],
    ) -> impl Fn(&str) -> Option<OsString> + 'static {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn the_store_location_follows_spec_004() {
        covers!("LOC-005", "LOC-006");
        // Absolute paths as this system writes them: whether a path is absolute is this
        // system's rule, while the system resolved for is a value.
        let (home, data, local, roaming) = if cfg!(windows) {
            (
                r"C:\home\a",
                r"C:\data",
                r"C:\Users\a\AppData\Local",
                r"C:\Users\a\AppData\Roaming",
            )
        } else {
            ("/home/a", "/data", "/local", "/roaming")
        };
        // LOC-006: the local folder, never the roaming one, even when both are set.
        let windows = store_directory_for(Os::Windows, |name: &str| match name {
            "LOCALAPPDATA" => Some(OsString::from(local)),
            "APPDATA" => Some(OsString::from(roaming)),
            "HOME" => Some(OsString::from(home)),
            _ => None,
        });
        assert_eq!(
            windows.unwrap(),
            Path::new(local).join("FireCraft").join("store")
        );
        let only_roaming = store_directory_for(Os::Windows, |name: &str| {
            (name == "APPDATA").then(|| OsString::from(roaming))
        });
        assert_eq!(only_roaming, None);
        let mac = store_directory_for(Os::MacOs, |name: &str| {
            (name == "HOME").then(|| OsString::from(home))
        });
        assert_eq!(
            mac.unwrap(),
            Path::new(home)
                .join("Library")
                .join("Application Support")
                .join("io.github.georgemilroy.firecraft")
                .join("store")
        );
        let linux = |xdg: Option<&'static str>| {
            store_directory_for(Os::Linux, move |name: &str| match name {
                "HOME" => Some(OsString::from(home)),
                "XDG_DATA_HOME" => xdg.map(OsString::from),
                _ => None,
            })
            .unwrap()
        };
        let default = Path::new(home)
            .join(".local")
            .join("share")
            .join("firecraft")
            .join("store");
        assert_eq!(linux(None), default);
        assert_eq!(
            linux(Some(data)),
            Path::new(data).join("firecraft").join("store")
        );
        assert_eq!(linux(Some("relative")), default);
        assert_eq!(linux(Some("")), default);
        assert_eq!(store_directory_for(Os::Windows, env(&[])), None);
        assert_eq!(store_directory_for(Os::MacOs, env(&[("HOME", "")])), None);
        assert_eq!(
            store_directory_for(Os::Linux, env(&[("HOME", "relative")])),
            None
        );
    }

    /// Whether the folder that holds the store and the logs is known as FireCraft's own, on every
    /// system. On macOS the log's directory is that folder itself.
    #[test]
    fn the_folder_above_the_store_and_the_logs_is_known_as_the_apps_own() {
        covers!("LOC-005");
        let root = if cfg!(windows) { r"C:\data" } else { "/data" };
        let env = |_: &str| Some(OsString::from(root));
        for os in [Os::Windows, Os::MacOs, Os::Linux] {
            let store = store_directory_for(os, env).unwrap();
            assert_eq!(app_folder_above(&store), store.parent(), "{os:?}");
            let logs = crate::log::log_directory_for(os, env).unwrap();
            let own = app_folder_above(&logs);
            if os == Os::MacOs {
                assert_eq!(own, None);
                assert!(logs.ends_with("FireCraft"));
            } else {
                assert_eq!(own, logs.parent(), "{os:?}");
            }
        }
        assert_eq!(app_folder_above(Path::new("other/store")), None);
    }

    #[test]
    fn a_file_that_exists_is_opened_once_and_never_created_twice() {
        covers!("LOC-007");
        let temp = TempDir::new("firecraft-paths-test-create").unwrap();
        let dir = temp.path().join("a").join("b");
        assert!(!create_private_dir(&dir).unwrap().0);
        // A second creation finds it and changes nothing.
        assert!(!create_private_dir(&dir).unwrap().0);
        let path = dir.join("file");
        let (_, narrowed) = open_private_file(&path, Access::CreateNew).unwrap();
        assert!(!narrowed.0);
        let error = open_private_file(&path, Access::CreateNew).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        open_private_file(&path, Access::ReadWrite).unwrap();
    }
}
