//! The desktop [`KvStore`]: one `redb` database file in the store directory (ADR-0006).
//!
//! # Files
//!
//! The store directory (spec 004 section 3, [`crate::store_directory`]) holds:
//!
//! - [`STORE_FILE`], the database, with one `redb` table per [`Table`] of the port; the store
//!   crate keeps every record in the one table `records`, whose byte order of keys is the order
//!   LOC-063 relies on (`redb` compares `&[u8]` keys as byte strings);
//! - [`BACKUP_DIR`], the copy kept before a migration (LOC-022), which holds a database file of
//!   the same name; while it is being written it is called [`BACKUP_PARTIAL`], and it becomes
//!   [`BACKUP_DIR`] by one rename once complete, so a copy cut short by a crash is never taken
//!   for a whole one;
//! - [`crate::instance::LOCK_FILE`], the file of the instance lock;
//! - [`crate::second_start::LOCK_FILE`] and, while a second start of the app asks for its window,
//!   [`crate::second_start::ASK_FILE`]. Like the lock file they hold nothing.
//!
//! Directories and files are created private and never through a link: see [`crate::paths`].
//!
//! # Off the interface thread
//!
//! A `redb` transaction is blocking file I/O, and a commit waits for `fsync`. The adapter
//! therefore owns the database on a thread of its own, as the log writer does, and every method
//! hands that thread a job and returns a future that completes when the job has run. The thread
//! needs no runtime, so the adapter serves the app, the CLI and tests alike; and since it runs one
//! job at a time, batches are applied in the order they were handed over and never overlap. The
//! HTTP adapter's way, a task of the `tokio` runtime, would need a runtime in every caller and
//! `spawn_blocking` for each call.
//!
//! # Batches
//!
//! A [`WriteBatch`] is one `redb` write transaction. Its precondition is read inside that
//! transaction and compared on exact bytes; when it does not hold, the transaction is aborted and
//! nothing is committed (ARC-024). Every write transaction sets `redb`'s durability `Immediate`
//! itself, rather than relying on it being the default: a commit is persistent when it returns
//! (KC-334), and a later version of `redb` with another default cannot change that unnoticed. Two-phase commit is turned on as well: values come,
//! encrypted, from data that others can influence, and `redb`'s documentation advises it for
//! workloads that write input from others, at the cost of a second `fsync` per commit.
//!
//! A commit that fails may still have reached the disk (KC-334): [`COMMIT_FAILED`] says that
//! the batch is in an unknown state, and the caller reads the store again before relying on it.
//!
//! # A damaged file
//!
//! The database is opened with `redb`'s integrity check, which verifies the checksum of every
//! page and falls back to the last commit that passes, so a file cut short or damaged opens with
//! the last committed state or is refused with [`STORE_DAMAGED`]. Where `redb` would still panic
//! on a damaged file (its debug builds assert on states that no file it wrote can reach), the
//! panic stays on the adapter's thread: the job fails with [`ENGINE_FAILED`], and so does every
//! later one, until the store is opened again.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fs;
use std::io;
use std::ops::Bound;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use firecraft_model::{Category, Error, ErrorCode, Level, Record, StaticText, error_code, text};
use firecraft_ports::kv::precondition_failed;
use firecraft_ports::{
    BoxFuture, KeyRange, KvEntry, KvStore, Logger, Precondition, Table, WriteBatch, WriteOp,
};
use redb::backends::FileBackend;
use redb::{
    Builder, CommitError, Database, DatabaseError, Durability, ReadableDatabase, ReadableTable,
    StorageError, TableDefinition, TableError, TableHandle, TransactionError, WriteTransaction,
};

use crate::paths::{self, Access, Narrowed};
use crate::reply::reply;

/// The database file in the store directory, and in the copy of [`BACKUP_DIR`].
pub const STORE_FILE: &str = "firecraft.redb";

/// The directory, inside the store directory, of the copy kept before a migration (LOC-022).
pub const BACKUP_DIR: &str = "premigration";

/// What [`BACKUP_DIR`] is called while it is being written or removed.
pub const BACKUP_PARTIAL: &str = "premigration.partial";

/// The most memory `redb` may use to cache pages. Its default, 1 GiB, is far beyond what the
/// store needs; the cache is filled on demand, so this is a ceiling, not an allocation.
pub const CACHE_BYTES: usize = 64 * 1024 * 1024;

/// The durability of every write transaction: a commit is persistent when it returns (LOC-030,
/// KC-334). It is set on each transaction rather than left to `redb`'s default, so that a
/// version of `redb` with another default cannot weaken it.
pub(crate) const WRITE_DURABILITY: Durability = Durability::Immediate;

/// How many bytes of keys and values the copy of [`KvStore::make_backup`] writes per
/// transaction, so that a large store is copied in bounded memory. The copy is complete only once
/// renamed, so splitting it costs no atomicity.
pub const COPY_CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// Another FireCraft process has the store open (ARC-045, LOC-031): the interface says that the
/// app is running and holds the store.
pub const STORE_IN_USE: ErrorCode = error_code!("store.in_use");
/// A directory or file where the store keeps its data is a symbolic link, a junction or a second
/// name of another file, and is refused rather than followed.
pub const STORE_LOCATION_LINK: ErrorCode = error_code!("store.location_is_link");
/// The store directory or one of its files grants others access and could not be narrowed: it
/// belongs to another user (LOC-007).
pub const STORE_NOT_PRIVATE: ErrorCode = error_code!("store.not_private");
/// The operating system refused access to the store directory or a file in it.
pub const STORE_ACCESS_DENIED: ErrorCode = error_code!("store.access_denied");
/// The database file is not one `redb` wrote, or no committed state of it passes the checksums.
/// Nothing is changed.
pub const STORE_DAMAGED: ErrorCode = error_code!("store.damaged");
/// The database file was written by an older `redb` file format that this build cannot read.
pub const STORE_FORMAT_UNSUPPORTED: ErrorCode = error_code!("store.format_unsupported");
/// The disk is full, or the user's quota is used up.
pub const STORE_DISK_FULL: ErrorCode = error_code!("store.disk_full");
/// Reading or writing the store failed for another reason the system gave.
pub const STORE_IO_FAILED: ErrorCode = error_code!("store.io_failed");
/// A value is larger than the 3 GiB `redb` accepts.
pub const STORE_VALUE_TOO_LARGE: ErrorCode = error_code!("store.value_too_large");
/// A commit failed. Its changes may still have reached the disk (KC-334), so the batch is in an
/// unknown state: the caller reads the store again before relying on it.
pub const COMMIT_FAILED: ErrorCode = error_code!("store.commit_failed");
/// The adapter's thread stopped, or the database engine failed in a way it does not report as
/// an error; the store must be opened again.
pub const ENGINE_FAILED: ErrorCode = error_code!("store.engine_failed");

fn error(category: Category, code: ErrorCode) -> Error {
    Error::new(category, code)
}

/// The error of an I/O failure, by its kind. No message or path of the system is kept (SEC-040).
fn io_error(error: &io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
            self::error(Category::Quota, STORE_DISK_FULL)
        }
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            self::error(Category::Permission, STORE_ACCESS_DENIED)
        }
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => {
            self::error(Category::Internal, STORE_DAMAGED)
        }
        _ => self::error(Category::Internal, STORE_IO_FAILED),
    }
}

/// The error of preparing a directory or file of the store (see [`crate::paths`]): a link, a
/// mode that could not be narrowed, or another I/O failure.
pub(crate) fn location_error(error: &io::Error) -> Error {
    match error.kind() {
        // Only the refusals of [`crate::paths`]: the system uses this kind for errors of its own.
        io::ErrorKind::InvalidInput if error.raw_os_error().is_none() => {
            self::error(Category::InvalidInput, STORE_LOCATION_LINK)
        }
        // `set_permissions` on a file of another user.
        io::ErrorKind::PermissionDenied if cfg!(unix) => {
            self::error(Category::Permission, STORE_NOT_PRIVATE)
        }
        _ => io_error(error),
    }
}

fn storage_error(error: StorageError) -> Error {
    match error {
        StorageError::Corrupted(_) => self::error(Category::Internal, STORE_DAMAGED),
        StorageError::ValueTooLarge(_) => {
            self::error(Category::InvalidInput, STORE_VALUE_TOO_LARGE)
        }
        StorageError::Io(io) => io_error(&io),
        StorageError::PreviousIo => self::error(Category::Internal, STORE_IO_FAILED),
        _ => self::error(Category::Internal, ENGINE_FAILED),
    }
}

fn database_error(error: DatabaseError) -> Error {
    match error {
        DatabaseError::DatabaseAlreadyOpen | DatabaseError::LockProtocolMismatch => {
            self::error(Category::Conflict, STORE_IN_USE)
        }
        DatabaseError::UpgradeRequired(_) => {
            self::error(Category::Unsupported, STORE_FORMAT_UNSUPPORTED)
        }
        DatabaseError::RepairAborted => self::error(Category::Internal, STORE_DAMAGED),
        DatabaseError::Storage(storage) => storage_error(storage),
        _ => self::error(Category::Internal, ENGINE_FAILED),
    }
}

fn transaction_error(error: TransactionError) -> Error {
    match error {
        TransactionError::Storage(storage) => storage_error(storage),
        _ => self::error(Category::Internal, ENGINE_FAILED),
    }
}

fn table_error(error: TableError) -> Error {
    match error {
        TableError::Storage(storage) => storage_error(storage),
        _ => self::error(Category::Internal, ENGINE_FAILED),
    }
}

/// A commit of a batch that failed: the batch may or may not be on disk (KC-334). The cause is
/// kept as a fact, so that the interface can say that the disk is full.
fn commit_error(error: CommitError) -> Error {
    let cause = match error {
        CommitError::Storage(storage) => storage_error(storage),
        _ => self::error(Category::Internal, ENGINE_FAILED),
    };
    self::error(Category::Internal, COMMIT_FAILED).with_fact(text!("cause"), cause_text(&cause))
}

/// The short name of an error of this module, for a fact.
fn cause_text(error: &Error) -> StaticText {
    let code = error.code();
    if code == STORE_DISK_FULL {
        text!("disk_full")
    } else if code == STORE_DAMAGED {
        text!("damaged")
    } else if code == STORE_ACCESS_DENIED {
        text!("access_denied")
    } else if code == STORE_IO_FAILED {
        text!("io_failed")
    } else {
        text!("other")
    }
}

fn engine_failed() -> Error {
    error(Category::Internal, ENGINE_FAILED)
}

/// The `redb` table of a port's [`Table`].
const fn definition(table: Table) -> TableDefinition<'static, &'static [u8], &'static [u8]> {
    TableDefinition::new(table.name())
}

/// How every database of the adapter is opened: the integrity check on every open, not only
/// after a crash, so that a damaged file is refused rather than trusted; and a bounded cache.
fn builder() -> Builder {
    let mut builder = Builder::new();
    builder.set_cache_size(CACHE_BYTES);
    builder.set_check_integrity_on_open(true);
    builder
}

/// Opens the database in `file`, creating it in an empty file.
fn open_database(file: fs::File) -> Result<Database, Error> {
    builder()
        .create_with_backend(FileBackend::new(file))
        .map_err(database_error)
}

/// Begins a write transaction with the commit settings of the module documentation.
fn begin_write(db: &Database) -> Result<WriteTransaction, Error> {
    let mut txn = db.begin_write().map_err(transaction_error)?;
    // Only a persistent savepoint, which the store never makes, or a database that several
    // processes write, which the instance lock rules out, could refuse it.
    txn.set_durability(WRITE_DURABILITY)
        .map_err(|_| self::error(Category::Internal, ENGINE_FAILED))?;
    txn.set_two_phase_commit(true);
    Ok(txn)
}

/// Logs, as LOC-007 asks, that the mode of a store directory or file was narrowed.
pub(crate) fn log_narrowed(logger: &Logger, narrowed: Narrowed, what: StaticText) {
    if narrowed.0 {
        logger.log(
            Record::new(
                Level::Warn,
                text!("store location was readable by others and is now private"),
            )
            .with_fact(text!("what"), what),
        );
    }
}

/// Creates the store directory `dir`, private, as LOC-006 and LOC-007 say, and logs a mode it had
/// to narrow.
pub(crate) fn prepare_directory(dir: &Path, logger: &Logger) -> Result<(), Error> {
    let narrowed = paths::create_private_dir(dir).map_err(|error| location_error(&error))?;
    log_narrowed(logger, narrowed, text!("directory"));
    Ok(())
}

/// Whether the range holds no key at all, by its bounds alone. `redb`, like the standard
/// library's ordered map, is not asked for a range that ends before it starts.
fn is_empty_range(range: &KeyRange) -> bool {
    let (start, start_open) = match &range.start {
        Bound::Included(start) => (start, false),
        Bound::Excluded(start) => (start, true),
        Bound::Unbounded => return false,
    };
    let (end, end_open) = match &range.end {
        Bound::Included(end) => (end, false),
        Bound::Excluded(end) => (end, true),
        Bound::Unbounded => return false,
    };
    start > end || (start == end && (start_open || end_open))
}

/// What the adapter's thread owns.
struct Worker {
    /// The open database; `None` once it is destroyed.
    db: Option<Database>,
    dir: PathBuf,
    /// Where a mode narrowed on the copy is logged (LOC-007).
    logger: Logger,
    /// In unit tests, how many more bytes the copy of `make_backup` may write before it fails as
    /// a full disk would.
    #[cfg(test)]
    copy_budget: Option<usize>,
}

impl Worker {
    fn open(dir: &Path, logger: &Logger) -> Result<Self, Error> {
        prepare_directory(dir, logger)?;
        let (file, narrowed) = paths::open_private_file(&dir.join(STORE_FILE), Access::ReadWrite)
            .map_err(|error| location_error(&error))?;
        log_narrowed(logger, narrowed, text!("file"));
        Ok(Self {
            db: Some(open_database(file)?),
            dir: dir.to_path_buf(),
            logger: logger.clone(),
            #[cfg(test)]
            copy_budget: None,
        })
    }

    /// The open database.
    fn db(&self) -> Result<&Database, Error> {
        self.db.as_ref().ok_or_else(engine_failed)
    }

    /// Closes the database and deletes its file, then the copy (SEC-092). Both are tried; the
    /// first failure is returned.
    fn destroy(&mut self) -> Result<(), Error> {
        // Dropped, the database closes its file, which can then be deleted on every system.
        drop(self.db.take());
        let file = match fs::remove_file(self.dir.join(STORE_FILE)) {
            Ok(()) => paths::sync_dir(&self.dir).map_err(|error| io_error(&error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error(&error)),
        };
        let copy = self.remove_backup(None);
        file.and(copy)
    }

    fn get(&self, table: Table, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let txn = self.db()?.begin_read().map_err(transaction_error)?;
        let table = match txn.open_table(definition(table)) {
            Ok(table) => table,
            Err(TableError::TableDoesNotExist(_)) => return Ok(None),
            Err(error) => return Err(table_error(error)),
        };
        let found = table.get(key).map_err(storage_error)?;
        Ok(found.map(|value| value.value().to_vec()))
    }

    fn scan(&self, table: Table, range: &KeyRange, limit: usize) -> Result<Vec<KvEntry>, Error> {
        if limit == 0 || is_empty_range(range) {
            return Ok(Vec::new());
        }
        let txn = self.db()?.begin_read().map_err(transaction_error)?;
        let table = match txn.open_table(definition(table)) {
            Ok(table) => table,
            Err(TableError::TableDoesNotExist(_)) => return Ok(Vec::new()),
            Err(error) => return Err(table_error(error)),
        };
        let bounds = (
            range.start.as_ref().map(Vec::as_slice),
            range.end.as_ref().map(Vec::as_slice),
        );
        let mut entries = Vec::new();
        for item in table.range(bounds).map_err(storage_error)?.take(limit) {
            let (key, value) = item.map_err(storage_error)?;
            entries.push((key.value().to_vec(), value.value().to_vec()));
        }
        Ok(entries)
    }

    fn write(&self, batch: &WriteBatch) -> Result<(), Error> {
        if batch.is_empty() && batch.precondition().is_none() {
            return Ok(());
        }
        let txn = begin_write(self.db()?)?;
        match apply(&txn, batch) {
            Ok(()) => txn.commit().map_err(commit_error),
            Err(error) => {
                // Aborting only discards what this transaction wrote; whether that succeeds,
                // nothing of the batch is committed.
                let _ = txn.abort();
                Err(error)
            }
        }
    }

    /// Whether the copy exists. This is where the adapter first meets an existing copy, whether
    /// it is then kept, replaced or removed: its directory and file are made private as the
    /// store's own are, and a mode narrowed is logged (LOC-007); one that cannot be narrowed is
    /// refused.
    fn backup_exists(&self) -> Result<bool, Error> {
        match fs::symlink_metadata(self.dir.join(BACKUP_DIR)) {
            Ok(metadata) if paths::is_link(&metadata) => Err(location_error(&paths::link_error())),
            Ok(metadata) if metadata.is_dir() => {
                self.make_copy_private()?;
                Ok(true)
            }
            // Something other than a directory where the copy belongs is not a copy, and it is
            // not removed either: it is not FireCraft's.
            Ok(_) => Err(error(Category::Internal, STORE_DAMAGED)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(io_error(&error)),
        }
    }

    /// The size of the copy's files, for **Settings → Data** (LOC-073): `None` without a copy.
    fn backup_size(&self) -> Result<Option<u64>, Error> {
        if !self.backup_exists()? {
            return Ok(None);
        }
        let mut total = 0_u64;
        for entry in fs::read_dir(self.dir.join(BACKUP_DIR)).map_err(|error| io_error(&error))? {
            // The entry's own metadata: a link is not followed out of the copy.
            let metadata = entry
                .and_then(|entry| entry.metadata())
                .map_err(|error| io_error(&error))?;
            if metadata.is_file() {
                total = total.saturating_add(metadata.len());
            }
        }
        Ok(Some(total))
    }

    /// Narrows the copy's directory and, when it is there, its file, as the store's own are
    /// (LOC-007). A file that is missing is not created: a copy without one is not FireCraft's
    /// whole copy, and is left for the store to judge.
    fn make_copy_private(&self) -> Result<(), Error> {
        let copy = self.dir.join(BACKUP_DIR);
        let narrowed = paths::create_private_dir(&copy).map_err(|error| location_error(&error))?;
        log_narrowed(&self.logger, narrowed, text!("copy directory"));
        let file = copy.join(STORE_FILE);
        match fs::symlink_metadata(&file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(io_error(&error)),
            Ok(_) => {}
        }
        let (_, narrowed) = paths::open_private_file(&file, Access::ReadWrite)
            .map_err(|error| location_error(&error))?;
        log_narrowed(&self.logger, narrowed, text!("copy file"));
        Ok(())
    }

    /// Fails with the error of a precondition that does not hold, unless `require` holds now.
    /// The adapter's thread runs one job at a time and the instance lock keeps every other
    /// process out (ARC-045), so nothing changes the store between this check and the work of
    /// the same job.
    fn check(&self, require: Option<&Precondition>) -> Result<(), Error> {
        match require {
            Some(precondition)
                if self.get(precondition.table, &precondition.key)? != precondition.expected =>
            {
                Err(precondition_failed())
            }
            _ => Ok(()),
        }
    }

    fn make_backup(&mut self, require: Option<&Precondition>) -> Result<(), Error> {
        self.check(require)?;
        if self.backup_exists()? {
            return Ok(());
        }
        let partial = self.dir.join(BACKUP_PARTIAL);
        remove_partial(&partial)?;
        if let Err(error) = self.write_copy(&partial) {
            // Nothing of a copy that could not be finished is kept: the next attempt starts
            // again, and no partial copy is ever taken for a whole one.
            let _ = remove_partial(&partial);
            return Err(error);
        }
        fs::rename(&partial, self.dir.join(BACKUP_DIR)).map_err(|error| io_error(&error))?;
        paths::sync_dir(&self.dir).map_err(|error| io_error(&error))
    }

    fn write_copy(&mut self, partial: &Path) -> Result<(), Error> {
        paths::create_private_dir(partial).map_err(|error| location_error(&error))?;
        let (file, _) = paths::open_private_file(&partial.join(STORE_FILE), Access::CreateNew)
            .map_err(|error| location_error(&error))?;
        let target = open_database(file)?;
        self.copy_into(&target)?;
        target.close().map_err(database_error)?;
        paths::sync_dir(partial).map_err(|error| io_error(&error))
    }

    /// Copies every table, from one read transaction so that the copy is one committed state,
    /// in transactions of at most [`COPY_CHUNK_BYTES`].
    fn copy_into(&mut self, target: &Database) -> Result<(), Error> {
        let read = self.db()?.begin_read().map_err(transaction_error)?;
        let names: Vec<String> = read
            .list_tables()
            .map_err(storage_error)?
            .map(|handle| handle.name().to_owned())
            .collect();
        for name in names {
            let definition = TableDefinition::<&[u8], &[u8]>::new(&name);
            let source = read.open_table(definition).map_err(table_error)?;
            let mut entries = source.range(..).map_err(storage_error)?;
            loop {
                let txn = begin_write(target)?;
                let mut finished = true;
                {
                    let mut table = txn.open_table(definition).map_err(table_error)?;
                    let mut written: usize = 0;
                    for item in entries.by_ref() {
                        let (key, value) = item.map_err(storage_error)?;
                        let size = key.value().len().saturating_add(value.value().len());
                        self.spend(size)?;
                        table
                            .insert(key.value(), value.value())
                            .map_err(storage_error)?;
                        written = written.saturating_add(size);
                        if written >= COPY_CHUNK_BYTES {
                            finished = false;
                            break;
                        }
                    }
                }
                txn.commit().map_err(|error| match error {
                    CommitError::Storage(storage) => storage_error(storage),
                    _ => engine_failed(),
                })?;
                if finished {
                    break;
                }
            }
        }
        Ok(())
    }

    /// In unit tests, fails as a full disk would once the budget is spent.
    #[cfg(test)]
    fn spend(&mut self, size: usize) -> Result<(), Error> {
        match self.copy_budget {
            Some(left) if left < size => {
                Err(io_error(&io::Error::from(io::ErrorKind::StorageFull)))
            }
            Some(left) => {
                self.copy_budget = Some(left.saturating_sub(size));
                Ok(())
            }
            None => Ok(()),
        }
    }

    #[cfg(not(test))]
    #[expect(
        clippy::unused_self,
        clippy::unnecessary_wraps,
        reason = "the unit tests' version fails as a full disk would"
    )]
    const fn spend(&mut self, _size: usize) -> Result<(), Error> {
        Ok(())
    }

    fn remove_backup(&self, require: Option<&Precondition>) -> Result<(), Error> {
        self.check(require)?;
        if !self.backup_exists()? {
            return Ok(());
        }
        let partial = self.dir.join(BACKUP_PARTIAL);
        remove_partial(&partial)?;
        // Renamed first, so that a removal cut short leaves no half-deleted copy under the name
        // that `has_backup` trusts.
        fs::rename(self.dir.join(BACKUP_DIR), &partial).map_err(|error| io_error(&error))?;
        paths::sync_dir(&self.dir).map_err(|error| io_error(&error))?;
        remove_partial(&partial)
    }
}

/// Applies `batch` inside `txn`: its precondition first, compared on exact bytes, then its
/// changes in order.
fn apply(txn: &WriteTransaction, batch: &WriteBatch) -> Result<(), Error> {
    let mut tables = Tables::new();
    if let Some(precondition) = batch.precondition() {
        let found = open_in(&mut tables, txn, precondition.table)?
            .get(precondition.key.as_slice())
            .map_err(storage_error)?
            .map(|value| value.value().to_vec());
        if found != precondition.expected {
            return Err(precondition_failed());
        }
    }
    for op in batch.ops() {
        match op {
            WriteOp::Put { table, key, value } => {
                open_in(&mut tables, txn, *table)?
                    .insert(key.as_slice(), value.as_slice())
                    .map_err(storage_error)?;
            }
            WriteOp::Delete { table, key } => {
                open_in(&mut tables, txn, *table)?
                    .remove(key.as_slice())
                    .map_err(storage_error)?;
            }
        }
    }
    Ok(())
}

/// The tables a write transaction has opened, by name: `redb` opens a table once per
/// transaction.
type Tables<'txn> = BTreeMap<&'static str, redb::Table<'txn, &'static [u8], &'static [u8]>>;

/// `table`, opened in `txn` the first time it is asked for.
fn open_in<'t, 'txn>(
    tables: &'t mut Tables<'txn>,
    txn: &'txn WriteTransaction,
    table: Table,
) -> Result<&'t mut redb::Table<'txn, &'static [u8], &'static [u8]>, Error> {
    Ok(match tables.entry(table.name()) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => {
            entry.insert(txn.open_table(definition(table)).map_err(table_error)?)
        }
    })
}

/// Removes the directory `partial` and everything in it, if it exists. A link there is refused,
/// not followed.
fn remove_partial(partial: &Path) -> Result<(), Error> {
    match fs::symlink_metadata(partial) {
        Ok(metadata) if paths::is_link(&metadata) => Err(location_error(&paths::link_error())),
        Ok(metadata) if metadata.is_dir() => {
            fs::remove_dir_all(partial).map_err(|error| io_error(&error))
        }
        Ok(_) => fs::remove_file(partial).map_err(|error| io_error(&error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(&error)),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A job for the adapter's thread: `None` once the engine has failed.
type Job = Box<dyn FnOnce(Option<&mut Worker>) + Send>;

/// Runs jobs until every sender is gone. A job that panics is caught here: it and every later
/// job fail with [`ENGINE_FAILED`] (see the module documentation).
fn serve(mut worker: Worker, jobs: &Receiver<Job>) {
    let mut failed = false;
    while let Ok(job) = jobs.recv() {
        if failed {
            job(None);
            continue;
        }
        if catch_unwind(AssertUnwindSafe(|| job(Some(&mut worker)))).is_err() {
            failed = true;
        }
    }
}

/// The desktop [`KvStore`] on `redb` (see the module documentation).
pub struct RedbStore {
    jobs: Mutex<Option<Sender<Job>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for RedbStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedbStore").finish_non_exhaustive()
    }
}

impl RedbStore {
    /// Opens the store in `dir`, creating the directory and the database file if needed, on a
    /// thread of its own; the future completes once the file is open and checked. A mode that
    /// had to be narrowed is logged through `logger` (LOC-007).
    ///
    /// The caller holds the instance lock ([`crate::FileInstanceLock`]) first; `redb` also locks
    /// the file, so a second process that opens it anyway fails with [`STORE_IN_USE`].
    ///
    /// # Errors
    ///
    /// [`STORE_IN_USE`], [`STORE_LOCATION_LINK`], [`STORE_NOT_PRIVATE`], [`STORE_ACCESS_DENIED`],
    /// [`STORE_DAMAGED`], [`STORE_FORMAT_UNSUPPORTED`], [`STORE_DISK_FULL`] or
    /// [`STORE_IO_FAILED`]; [`ENGINE_FAILED`] when the thread cannot be started.
    pub fn open(dir: PathBuf, logger: Logger) -> BoxFuture<'static, Result<Self, Error>> {
        let (sender, receiver) = mpsc::channel::<Job>();
        let (answer, opened) = reply::<()>(engine_failed);
        let spawned = thread::Builder::new()
            .name(String::from("firecraft-store"))
            .spawn(move || {
                let worker = catch_unwind(AssertUnwindSafe(|| Worker::open(&dir, &logger)));
                match worker {
                    Ok(Ok(worker)) => {
                        answer.send(Ok(()));
                        serve(worker, &receiver);
                    }
                    Ok(Err(error)) => answer.send(Err(error)),
                    // Dropped unanswered, the answer reports ENGINE_FAILED.
                    Err(_) => drop(answer),
                }
            });
        Box::pin(async move {
            let thread = spawned.map_err(|_| engine_failed())?;
            match opened.await {
                Ok(()) => Ok(Self {
                    jobs: Mutex::new(Some(sender)),
                    thread: Mutex::new(Some(thread)),
                }),
                Err(error) => {
                    drop(sender);
                    // The thread has answered and is returning; nothing is left to wait for.
                    let _ = thread.join();
                    Err(error)
                }
            }
        })
    }

    /// Hands `work` to the adapter's thread.
    fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Worker) -> Result<T, Error> + Send + 'static,
    ) -> BoxFuture<'_, Result<T, Error>> {
        let (answer, reply) = reply::<T>(engine_failed);
        let job: Job = Box::new(move |worker| match worker {
            Some(worker) => answer.send(work(worker)),
            None => answer.send(Err(engine_failed())),
        });
        let sent = lock(&self.jobs)
            .as_ref()
            .is_some_and(|jobs| jobs.send(job).is_ok());
        if sent {
            Box::pin(reply)
        } else {
            // The job was dropped unsent, and its answer with it.
            Box::pin(async { Err(engine_failed()) })
        }
    }

    /// Closes the database and stops the adapter's thread, after the jobs already handed over.
    /// Dropping the store does the same. Afterwards every call fails with [`ENGINE_FAILED`].
    pub fn close(&self) {
        drop(lock(&self.jobs).take());
        if let Some(thread) = lock(&self.thread).take() {
            // A thread that panicked outside a job has nothing left to close.
            let _ = thread.join();
        }
    }

    /// Makes the copy of `make_backup` fail, as a full disk would, after `bytes` bytes.
    #[cfg(test)]
    fn fail_copy_after(&self, bytes: usize) -> BoxFuture<'_, Result<(), Error>> {
        self.call(move |worker| {
            worker.copy_budget = Some(bytes);
            Ok(())
        })
    }
}

impl Drop for RedbStore {
    fn drop(&mut self) {
        self.close();
    }
}

impl KvStore for RedbStore {
    fn get(&self, table: Table, key: &[u8]) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let key = key.to_vec();
        self.call(move |worker| worker.get(table, &key))
    }

    fn scan(
        &self,
        table: Table,
        range: KeyRange,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<KvEntry>, Error>> {
        self.call(move |worker| worker.scan(table, &range, limit))
    }

    fn write(&self, batch: WriteBatch) -> BoxFuture<'_, Result<(), Error>> {
        self.call(move |worker| worker.write(&batch))
    }

    fn make_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        self.call(move |worker| worker.make_backup(require.as_ref()))
    }

    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>> {
        self.call(|worker| worker.backup_exists())
    }

    fn remove_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        self.call(move |worker| worker.remove_backup(require.as_ref()))
    }

    fn backup_size(&self) -> BoxFuture<'_, Result<Option<u64>, Error>> {
        self.call(|worker| worker.backup_size())
    }

    fn destroy(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.call(Worker::destroy)
    }
}

#[cfg(test)]
mod tests;
