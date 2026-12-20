//! The desktop [`InstanceLock`] (ARC-045, LOC-031): an exclusive lock of the operating system on
//! the file [`LOCK_FILE`] in the store directory.
//!
//! The lock belongs to the open file, not to anything written into it: the system releases it
//! when the guard closes the file and when the process ends, however it ends, a crash included.
//! A marker file would outlive a crash and lock the user out. The standard library's
//! `File::try_lock` takes it: `flock` on Linux and macOS, `LockFileEx` on Windows, in both cases
//! held per open file, so a second attempt from the same process fails as one from another
//! process does.
//!
//! The file holds nothing and is never removed: removing it while another process waits to
//! open it would let two processes lock two different files of the same name.

use std::fs::{File, TryLockError};
use std::path::PathBuf;

use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_ports::{BoxFuture, InstanceGuard, InstanceLock, Logger};

use crate::kv::{location_error, log_narrowed, prepare_directory};
use crate::paths::{self, Access};

/// The lock file in the store directory.
pub const LOCK_FILE: &str = "firecraft.lock";

/// The code of [`held_elsewhere`].
pub const HELD_ELSEWHERE: ErrorCode = error_code!("store.held_by_another_instance");

/// The error an instance that did not get the lock reports (ARC-045): another FireCraft process,
/// the app or a CLI command, holds the store. The interface says so and that the other instance
/// must be closed first; the port itself answers `None`.
#[must_use]
pub const fn held_elsewhere() -> Error {
    Error::new(Category::Conflict, HELD_ELSEWHERE)
}

/// The lock on the store directory `dir`.
#[derive(Debug)]
pub struct FileInstanceLock {
    dir: PathBuf,
    logger: Logger,
}

impl FileInstanceLock {
    /// The lock of the store in `dir`. Nothing is created until [`InstanceLock::try_acquire`];
    /// then the directory and the lock file are created as the store creates its own, and a mode
    /// narrowed on either is logged through `logger` (LOC-007).
    #[must_use]
    pub const fn new(dir: PathBuf, logger: Logger) -> Self {
        Self { dir, logger }
    }

    fn acquire(&self) -> Result<Option<Box<dyn InstanceGuard>>, Error> {
        prepare_directory(&self.dir, &self.logger)?;
        let (file, narrowed) =
            paths::open_private_file(&self.dir.join(LOCK_FILE), Access::ReadWrite)
                .map_err(|error| location_error(&error))?;
        log_narrowed(&self.logger, narrowed, text!("lock file"));
        match file.try_lock() {
            Ok(()) => Ok(Some(Box::new(FileGuard(file)))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(location_error(&error)),
        }
    }
}

impl InstanceLock for FileInstanceLock {
    /// Takes the lock without waiting: creating a directory, opening a small file and asking
    /// for a lock that is refused at once when held are not work worth a thread.
    fn try_acquire(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        let result = self.acquire();
        Box::pin(async move { result })
    }
}

/// Holds the open, locked file; dropping it closes the file, which releases the lock.
#[derive(Debug)]
struct FileGuard(#[expect(dead_code, reason = "held for its lock, released on drop")] File);

impl InstanceGuard for FileGuard {}
