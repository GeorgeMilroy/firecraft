//! A directory of a test's own.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// How many names are tried before giving up.
const ATTEMPTS: u32 = 16;

/// A new, empty directory under the system's temporary directory, removed with everything in it
/// when dropped.
///
/// The directory is created, never adopted: its name holds the process, the time and a counter,
/// and a name that already exists is skipped. A directory or a link that someone else put there
/// is therefore never used and never emptied.
#[derive(Debug)]
pub struct TempDir(PathBuf);

impl TempDir {
    /// Creates the directory. `prefix` starts its name and says which test it belongs to.
    ///
    /// # Errors
    ///
    /// When no directory could be created under the system's temporary directory.
    pub fn new(prefix: &str) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir();
        let mut last = io::Error::other("no name was tried");
        for _ in 0..ATTEMPTS {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.subsec_nanos());
            let name = format!(
                "{prefix}-{}-{nanos}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            match create(&base, &name) {
                Ok(path) => return Ok(Self(path)),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// Where the directory is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Creates `base/name`, and fails when something is already there.
fn create(base: &Path, name: &str) -> io::Result<PathBuf> {
    let path = base.join(name);
    // Not `create_dir_all`, which succeeds on a directory that exists.
    std::fs::create_dir(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::{TempDir, create};
    use crate::covers;

    #[test]
    fn each_directory_is_new_empty_and_removed_when_dropped() {
        covers!("QA-055");
        let first = TempDir::new("firecraft-testkit-temp").unwrap();
        let second = TempDir::new("firecraft-testkit-temp").unwrap();
        assert_ne!(first.path(), second.path());
        assert_eq!(std::fs::read_dir(first.path()).unwrap().count(), 0);
        std::fs::write(first.path().join("file"), b"x").unwrap();
        let path = first.path().to_path_buf();
        drop(first);
        assert!(!path.exists());
        assert!(second.path().is_dir());
    }

    #[test]
    fn a_name_that_exists_is_never_adopted_or_emptied() {
        covers!("QA-055");
        let outer = TempDir::new("firecraft-testkit-temp").unwrap();
        let taken = create(outer.path(), "taken").unwrap();
        std::fs::write(taken.join("theirs"), b"kept").unwrap();
        let error = create(outer.path(), "taken").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(taken.join("theirs")).unwrap(), b"kept");
    }
}
