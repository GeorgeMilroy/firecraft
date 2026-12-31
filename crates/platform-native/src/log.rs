//! The desktop log (ARC-080): size-capped rotating files in the log location of LOC-005, written
//! on a thread of their own so that logging never waits for the disk.
//!
//! The newest entries are in `firecraft.log`; when it would grow past the size limit it becomes
//! `firecraft.1.log`, the previous `firecraft.1.log` becomes `firecraft.2.log`, and so on, and the
//! oldest file is deleted. With the defaults (5 files of 2 MiB) the log takes 10 MiB, and never
//! more than 12 MiB (see below).
//!
//! # Rotation that never loses older files
//!
//! A rotation renames first and deletes last. It looks for the first missing generation; if every
//! one is present, it moves the oldest aside to `firecraft.old.log`, which opens a gap there. It
//! then shifts the files below the gap one generation up, newest last, and deletes
//! `firecraft.old.log` only once every rename has succeeded. A rename that fails (on Windows,
//! when another program holds a file open without sharing deletion, as a viewer or a scanner
//! may) stops the rotation where it is: every generation is still on disk, at worst with a gap,
//! and entries keep being appended to the current file, beyond the size limit. The next attempt
//! comes after [`ROTATION_RETRY_LINES`] more lines, never on every write, and fills the gap
//! without deleting anything.
//!
//! The current file may grow so only up to twice the size limit. Past that, while rotation still
//! fails, entries are dropped and counted rather than written; the first line written after a
//! rotation succeeds again says how many were dropped. So however long a file is held open, the
//! log takes at most one size limit more than its files would: 12 MiB with the defaults (a
//! single entry longer than the limit apart, which is written alone in its file).
//!
//! # Permissions and links
//!
//! On Unix the directory gets mode `0700` and the current file `0600`, so other users of the
//! machine cannot read the log: when they are created, and also when they already exist with a
//! wider mode (left by an older build, say), which is narrowed when the log is opened. A
//! directory or file whose mode cannot be narrowed (one the user does not own) is refused. On
//! Windows both inherit the access list of the user's local application data directory, and
//! FireCraft adds no entry to it. Whether that list admits only the user, the system and
//! administrators is not settled (KC-346), and an administrator can widen it; the log holds no
//! secret and no remote data by construction (SEC-040).
//!
//! A log directory or current file that is a symbolic link (or, on Windows, a junction) is
//! refused, so that a link planted there cannot send the log into another file, and so is a link
//! at FireCraft's own folder above the directory ([`crate::paths`]). The check comes
//! just before the directory or file is opened; a link created in the instant between the check
//! and the open is still followed. That race needs someone able to write into the user's own
//! log directory, who could change the log anyway. The folders are checked when the log is opened;
//! a link put in their place after that is followed.
//!
//! A current file with more than one name (a hard link to another file) is refused too, on Unix,
//! where the link count is read from the opened file before anything is written to it. Safe Rust
//! cannot read the link count on Windows (`MetadataExt::number_of_links` is not stable), so there
//! a hard link planted as `firecraft.log` is followed: someone able to create one in the user's
//! own `%LOCALAPPDATA%` can already change the user's files.
//!
//! A current file whose last line is incomplete, as a crash or a full disk can leave it, is
//! continued on a new line: the next entry starts with a line break of its own, so that every
//! entry stays one whole line, and that line break counts towards the size limit. The last byte
//! is read through a second handle, opened for reading only after the checks above. When it
//! cannot be read, as in a file the user may append to but not read, the next entry starts with
//! a line break all the same: at worst that leaves a blank line, where taking the line as ended
//! could glue the entry to an incomplete one. Such a file is still appended to. Once this process
//! has ended a line in the file, it knows the file ends with a line break as long as the file
//! keeps the size that line left it at, so reopening the file (after each failed rotation, say)
//! adds no further blank line.
//!
//! [`RotatingFileSink::write`] hands the entry to the writer thread through a bounded queue and
//! returns at once. When the queue is full, or the disk refuses a write, entries are dropped and
//! counted: a log that cannot be written must never stop or slow the app.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use firecraft_model::{Category, Error, Level, Record, error_code, text};
use firecraft_ports::{BoxFuture, LogEntry, LogSink};

use crate::reply::{Answer, reply};

/// How many files are kept and how large each may grow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RotationPolicy {
    /// The size at which the current file is rotated, in bytes. A single line longer than this is
    /// still written, alone in its file.
    pub max_file_bytes: u64,
    /// How many files are kept, the current one included. At least one is always kept.
    pub max_files: usize,
}

impl Default for RotationPolicy {
    /// 5 files of 2 MiB (ARC-080).
    fn default() -> Self {
        Self {
            // 2 MiB.
            max_file_bytes: 2_097_152,
            max_files: 5,
        }
    }
}

/// The name of the current file.
pub const CURRENT_FILE: &str = "firecraft.log";

/// Where the oldest generation waits during a rotation until it can be deleted.
pub const DOOMED_FILE: &str = "firecraft.old.log";

/// After a rotation fails, how many more lines are appended to the current file before the next
/// attempt. Counting lines rather than time keeps the writer free of a clock, and with lines of
/// about 100 bytes lets the file outgrow its limit by a few kilobytes per attempt.
pub const ROTATION_RETRY_LINES: u64 = 128;

/// The name of the file that holds the `generation`-th older part of the log: 0 is the current
/// file, 1 the one before it, and so on.
#[must_use]
pub fn file_name(generation: usize) -> String {
    if generation == 0 {
        String::from(CURRENT_FILE)
    } else {
        format!("firecraft.{generation}.log")
    }
}

/// The rotating files themselves, written synchronously. [`RotatingFileSink`] runs one of these
/// on its writer thread; it is public so that tests can drive it with chosen sizes.
#[derive(Debug)]
pub struct RotatingFiles {
    dir: PathBuf,
    policy: RotationPolicy,
    current: Option<File>,
    current_size: u64,
    /// Lines to write before a rotation is tried again after one failed; 0 when it may be.
    retry_in: u64,
    /// Lines dropped since the current file reached twice the size limit, to be reported once
    /// a rotation succeeds.
    held_back: u64,
    /// The current file ends in an incomplete line (a write cut short by a crash or a full
    /// disk), so the next line starts with a line break of its own.
    unterminated: bool,
    /// The size of the current file just after this process last appended a whole line to it.
    /// While the file still has that size, its last byte is that line's break, whether or not
    /// it can be read back: a reopen after a failed rotation then adds no blank line.
    ended_at: Option<u64>,
    /// Reads whether the file at a path ends with a line break: [`last_byte_is_line_break`],
    /// or in tests a stand-in that fails as a file the user cannot read does.
    read_last: fn(&Path) -> io::Result<bool>,
}

impl RotatingFiles {
    /// Creates `dir` if needed and opens the current file there for appending.
    ///
    /// # Errors
    ///
    /// When the directory cannot be created or made private, the file cannot be opened or made
    /// private, either is a symbolic link, or the file has another name (see the module
    /// documentation).
    pub fn open(dir: &Path, policy: RotationPolicy) -> io::Result<Self> {
        Self::open_reading_with(dir, policy, last_byte_is_line_break)
    }

    /// [`Self::open`], reading whether the current file ends with a line break through
    /// `read_last`.
    pub(crate) fn open_reading_with(
        dir: &Path,
        policy: RotationPolicy,
        read_last: fn(&Path) -> io::Result<bool>,
    ) -> io::Result<Self> {
        create_private_dir(dir)?;
        let mut files = Self {
            dir: dir.to_path_buf(),
            policy,
            current: None,
            current_size: 0,
            retry_in: 0,
            held_back: 0,
            unterminated: false,
            ended_at: None,
            read_last,
        };
        files.reopen()?;
        Ok(files)
    }

    fn reopen(&mut self) -> io::Result<()> {
        let file = open_current(&self.dir, false)?;
        self.current_size = file.metadata()?.len();
        // A file whose last byte cannot be read back, as one the user may append to but not
        // read, gets a line break before the next entry: a blank line is harmless, while an
        // entry glued to an incomplete line breaks every reader of the log. The log stays open.
        // A file that still ends where this process last ended a line needs no reading: it is
        // reopened after every failed rotation, and must not gain a blank line each time.
        self.unterminated = self.current_size > 0
            && self.ended_at != Some(self.current_size)
            && !(self.read_last)(&self.dir.join(CURRENT_FILE)).unwrap_or(false);
        self.current = Some(file);
        Ok(())
    }

    /// Appends `line` and a line break, rotating first if the current file would pass the size
    /// limit. A note of lines dropped earlier has no time of its own here; [`Self::write_entry`]
    /// stamps it with the entry's.
    ///
    /// # Errors
    ///
    /// When rotating or writing fails, or when the line is dropped because the current file has
    /// reached twice the size limit and cannot rotate (see the module documentation). The next
    /// call tries again from a freshly opened file.
    pub fn write_line(&mut self, line: &str) -> io::Result<()> {
        self.write_with_note(line, |count| format!("WARN {DROPPED_NOTE} count={count}"))
    }

    /// Appends `entry` as one line, as [`Self::write_line`] does; a note of lines dropped earlier
    /// is an entry of its own, at the same time.
    ///
    /// # Errors
    ///
    /// As for [`Self::write_line`].
    pub fn write_entry(&mut self, entry: &LogEntry) -> io::Result<()> {
        self.write_with_note(&entry.to_string(), |count| {
            LogEntry {
                time: entry.time,
                record: Record::new(
                    Level::Warn,
                    text!("log lines dropped while the log could not rotate"),
                )
                .with_fact(text!("count"), count),
            }
            .to_string()
        })
    }

    /// Removes every file of the log, the current one included, for the erasure of SEC-092: the
    /// files of every generation and one moved aside for deletion. Every file is tried; the
    /// first failure is returned. The next line starts a new current file.
    ///
    /// # Errors
    ///
    /// When a file cannot be removed.
    pub fn erase(&mut self) -> io::Result<()> {
        self.current = None;
        let mut names: Vec<String> = (0..self.policy.max_files.max(1)).map(file_name).collect();
        names.push(String::from(DOOMED_FILE));
        let mut failed = None;
        for name in names {
            if let Err(error) = remove_if_present(&self.dir.join(name)) {
                failed.get_or_insert(error);
            }
        }
        self.current_size = 0;
        self.retry_in = 0;
        self.held_back = 0;
        self.unterminated = false;
        self.ended_at = None;
        failed.map_or(Ok(()), Err)
    }

    /// How many lines are waiting to be reported as dropped.
    #[must_use]
    pub const fn held_back(&self) -> u64 {
        self.held_back
    }

    fn write_with_note(&mut self, line: &str, note: impl FnOnce(u64) -> String) -> io::Result<()> {
        // What the line adds to the current file: its own length, and the line break that ends an
        // incomplete last line before it.
        let length = |files: &Self| line_length(line).saturating_add(u64::from(files.unterminated));
        let mut rotated = false;
        if self.current_size > 0
            && self.current_size.saturating_add(length(self)) > self.policy.max_file_bytes
        {
            if self.retry_in == 0 {
                // A rotation that fails loses nothing; the line goes to the current file.
                match self.rotate() {
                    Ok(()) => rotated = true,
                    Err(_) => self.retry_in = ROTATION_RETRY_LINES,
                }
            } else {
                self.retry_in = self.retry_in.saturating_sub(1);
            }
        }
        if self.current.is_none() {
            self.reopen()?;
        }
        // Rotation is failing: the current file may outgrow its limit, but only so far.
        let cap = self.policy.max_file_bytes.saturating_mul(2);
        if !rotated && self.current_size > 0 && self.current_size.saturating_add(length(self)) > cap
        {
            self.held_back = self.held_back.saturating_add(1);
            return Err(io::Error::other(
                "the log file is full and cannot rotate; the line is dropped",
            ));
        }
        if rotated && self.held_back > 0 {
            let note = note(self.held_back);
            self.append(&note)?;
            self.held_back = 0;
        }
        self.append(line)
    }

    fn append(&mut self, line: &str) -> io::Result<()> {
        let Some(file) = self.current.as_mut() else {
            return Err(io::Error::other("the log file is not open"));
        };
        let mut bytes = Vec::with_capacity(line.len().saturating_add(2));
        if self.unterminated {
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        if let Err(error) = file.write_all(&bytes) {
            // Start from a fresh handle next time; the size on disk is read again then.
            self.current = None;
            return Err(error);
        }
        self.current_size = self
            .current_size
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        self.unterminated = false;
        self.ended_at = Some(self.current_size);
        Ok(())
    }

    /// Shifts the files one generation older and starts an empty current file, as the module
    /// documentation describes. Whatever happens, the current file is open again afterwards
    /// when it can be, so writing goes on.
    fn rotate(&mut self) -> io::Result<()> {
        self.current = None;
        let shifted = if self.policy.max_files <= 1 {
            self.start_over()
        } else {
            self.shift()
        };
        let reopened = self.reopen();
        shifted.and(reopened)
    }

    /// With one file only, the current file is the oldest: it is emptied, once it is known not
    /// to be another file's second name.
    fn start_over(&self) -> io::Result<()> {
        open_current(&self.dir, true)?.set_len(0)
    }

    fn shift(&self) -> io::Result<()> {
        let path = |generation: usize| self.dir.join(file_name(generation));
        let oldest = self.policy.max_files.saturating_sub(1);
        let gap = match (1..=oldest).find(|generation| !exists(&path(*generation))) {
            Some(gap) => gap,
            None => {
                fs::rename(path(oldest), self.dir.join(DOOMED_FILE))?;
                oldest
            }
        };
        for generation in (0..gap).rev() {
            fs::rename(path(generation), path(generation.saturating_add(1)))?;
        }
        remove_if_present(&self.dir.join(DOOMED_FILE))
    }
}

/// Whether the last byte of the file at `path` is a line break, read through a handle of its own,
/// opened for reading only. It is opened after [`open_current`] has checked the path; were the
/// file swapped for a link in between, all that is learned is whether a line break goes first,
/// and nothing is written through this handle.
fn last_byte_is_line_break(path: &Path) -> io::Result<bool> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0_u8; 1];
    file.read_exact(&mut last)?;
    Ok(u8::from_ne_bytes(last) == b'\n')
}

/// Whether something, a link included, is at `path`.
fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// A line's size in the file, its line break included.
fn line_length(line: &str) -> u64 {
    u64::try_from(line.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1)
}

/// The message of the line that reports dropped lines.
const DROPPED_NOTE: &str = "log lines dropped while the log could not rotate";

/// Opens the current file of `dir`, for appending or (`truncating`) for writing from the start,
/// creating it if needed, after the checks of the module documentation: not a symbolic link,
/// not a second name of another file (Unix), and on Unix readable by the user only.
fn open_current(dir: &Path, truncating: bool) -> io::Result<File> {
    let path = dir.join(CURRENT_FILE);
    refuse_link(&path)?;
    let mut options = OpenOptions::new();
    // Write access only: a file the user may append to but not read is still a log. Whether it
    // ends in an incomplete line is read through a handle of its own.
    options.create(true);
    if truncating {
        // Emptied by the caller with `set_len`, only after the checks below.
        options.write(true);
    } else {
        options.append(true);
    }
    private_file(&mut options);
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    refuse_hard_link(&metadata)?;
    make_private(&file, &metadata, 0o600)?;
    Ok(file)
}

/// Refuses `path` if it is a symbolic link (or a junction on Windows).
fn refuse_link(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a log location is a symbolic link",
        )),
        _ => Ok(()),
    }
}

/// On Unix, refuses a file with more than one name, read from the opened file itself so that
/// nothing can be swapped in between. Windows: see the module documentation.
fn refuse_hard_link(metadata: &fs::Metadata) -> io::Result<()> {
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(metadata) > 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the log file has another name",
        ));
    }
    #[cfg(not(unix))]
    let _ = metadata;
    Ok(())
}

/// On Unix, narrows the mode of the opened `file` to `mode` if it grants anyone but the user
/// anything. Fails, and so refuses the file, for a file the user does not own.
fn make_private(file: &File, metadata: &fs::Metadata, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
    }
    #[cfg(not(unix))]
    let _ = (file, metadata, mode);
    Ok(())
}

/// Creates `dir` and its parents; on Unix with mode `0700`, and narrows an existing `dir` to
/// `0700` if it grants anyone but the user anything. The store creates its directory the same way.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    crate::paths::create_private_dir(dir).map(|_| ())
}

/// On Unix, a file the options create gets mode `0600`.
fn private_file(options: &mut OpenOptions) {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    #[cfg(not(unix))]
    let _ = options;
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// What the writer thread is handed: an entry, or the erasure of every file with the answer to
/// send once it is done.
enum Message {
    Entry(LogEntry),
    Erase(Answer<()>),
}

impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Entry(entry) => f.debug_tuple("Entry").field(entry).finish(),
            Self::Erase(_) => f.write_str("Erase"),
        }
    }
}

/// The log's files could not all be removed.
pub const LOG_NOT_ERASED: firecraft_model::ErrorCode = error_code!("log.not_erased");

fn not_erased() -> Error {
    Error::new(Category::Internal, LOG_NOT_ERASED)
}

/// The desktop [`LogSink`]: hands entries to a writer thread that appends them to
/// [`RotatingFiles`].
#[derive(Debug)]
pub struct RotatingFileSink {
    sender: Mutex<Option<SyncSender<Message>>>,
    writer: Mutex<Option<JoinHandle<()>>>,
    dropped: Arc<AtomicU64>,
}

impl RotatingFileSink {
    /// How many entries may wait for the writer thread before new ones are dropped.
    pub const QUEUE_CAPACITY: usize = 4_096;

    /// Opens the log in `dir` and starts the writer thread.
    ///
    /// # Errors
    ///
    /// `Internal` with code `log.open_failed` when the directory or the file cannot be opened,
    /// and `log.thread_failed` when the thread cannot be started. The caller then logs to a
    /// [`firecraft_ports::RingBufferSink`] instead.
    pub fn open(dir: &Path, policy: RotationPolicy) -> Result<Self, Error> {
        let files = RotatingFiles::open(dir, policy)
            .map_err(|_| Error::new(Category::Internal, error_code!("log.open_failed")))?;
        let (sender, receiver) = mpsc::sync_channel(Self::QUEUE_CAPACITY);
        let dropped = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&dropped);
        let writer = thread::Builder::new()
            .name(String::from("firecraft-log"))
            .spawn(move || write_until_closed(files, &receiver, &counter))
            .map_err(|_| Error::new(Category::Internal, error_code!("log.thread_failed")))?;
        Ok(Self {
            sender: Mutex::new(Some(sender)),
            writer: Mutex::new(Some(writer)),
            dropped,
        })
    }

    /// How many entries were lost: refused because the queue was full, or not written because
    /// the disk refused them or the current file was full and could not rotate.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Stops accepting entries, waits until the writer thread has written those already queued,
    /// and stops it. Entries written afterwards are dropped. Called before the process exits so
    /// that the last entries reach the disk.
    pub fn close(&self) {
        drop(
            self.sender
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(writer) = writer {
            // A writer thread that panicked has nothing left to flush.
            let _ = writer.join();
        }
    }
}

fn write_until_closed(mut files: RotatingFiles, receiver: &Receiver<Message>, dropped: &AtomicU64) {
    while let Ok(message) = receiver.recv() {
        match message {
            Message::Entry(entry) => {
                if files.write_entry(&entry).is_err() {
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
            Message::Erase(answer) => {
                answer.send(files.erase().map_err(|_| not_erased()));
            }
        }
    }
}

impl LogSink for RotatingFileSink {
    fn write(&self, entry: LogEntry) {
        let sender = self.sender.lock().unwrap_or_else(PoisonError::into_inner);
        let sent = match sender.as_ref() {
            Some(sender) => match sender.try_send(Message::Entry(entry)) {
                Ok(()) => true,
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
            },
            None => false,
        };
        if !sent {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Hands the erasure to the writer thread, after the entries already queued, and completes
    /// once it is done. It waits for room in the queue, which the writer thread empties.
    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        let (answer, reply) = reply::<()>(not_erased);
        let sender = self
            .sender
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        // A closed sink has no thread: the answer, dropped unsent, reports the failure.
        if let Some(sender) = sender {
            let _ = sender.send(Message::Erase(answer));
        }
        Box::pin(reply)
    }
}

impl Drop for RotatingFileSink {
    fn drop(&mut self) {
        self.close();
    }
}

/// The operating systems whose log locations LOC-005 and LOC-050 give; the store's are the same
/// (see [`crate::paths`]).
pub use crate::paths::Os;

/// The log directory of spec 004, section 3, for this system and user. A build with the test-only
/// `testkit` feature that is given a data folder logs into `logs` inside it, so that a trial leaves
/// nothing in the user's own folders ([`crate::store_setup`]); a release build reads no such
/// variable.
///
/// # Errors
///
/// `Unsupported` with code `log.no_location` when the environment does not say where the user's
/// folders are.
pub fn log_directory() -> Result<PathBuf, Error> {
    log_directory_of_this_build(|name| std::env::var_os(name))
        .ok_or_else(|| Error::new(Category::Unsupported, error_code!("log.no_location")))
}

/// [`log_directory`], from the environment `env` gives.
fn log_directory_of_this_build(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    #[cfg(feature = "testkit")]
    if let Some(folder) = crate::store_setup::test_folder(&env) {
        return Some(folder.join("logs"));
    }
    log_directory_for(Os::current(), env)
}

/// The log directory on `os`, reading environment variables through `env`. A variable that is
/// unset, empty or not an absolute path counts as unset, as the XDG specification asks.
pub fn log_directory_for(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name: &str| {
        env(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    match os {
        Os::Windows => absolute("LOCALAPPDATA").map(|base| base.join("FireCraft").join("logs")),
        Os::MacOs => {
            absolute("HOME").map(|home| home.join("Library").join("Logs").join("FireCraft"))
        }
        Os::Linux => absolute("XDG_STATE_HOME")
            .or_else(|| absolute("HOME").map(|home| home.join(".local").join("state")))
            .map(|state| state.join("firecraft").join("logs")),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use super::{
        Os, ROTATION_RETRY_LINES, RotatingFileSink, RotatingFiles, RotationPolicy, file_name,
        log_directory_for, log_directory_of_this_build,
    };
    use firecraft_model::{Level, Record, UtcTime, text};
    use firecraft_ports::fakes::FakeClock;
    use firecraft_ports::{LogSink, Logger};
    use firecraft_testkit::{TempDir, covers};

    /// A new directory of the test's own, removed on drop.
    fn temp_dir(name: &str) -> TempDir {
        TempDir::new(&format!("firecraft-log-test-{name}")).unwrap()
    }

    fn read(dir: &Path, generation: usize) -> Option<String> {
        fs::read_to_string(dir.join(file_name(generation))).ok()
    }

    #[test]
    fn files_rotate_at_the_size_limit_and_the_oldest_is_deleted() {
        covers!("ARC-080");
        let temp = temp_dir("rotate");
        let policy = RotationPolicy {
            max_file_bytes: 10,
            max_files: 3,
        };
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        // Each line takes 5 bytes with its line break, so two fit in a file.
        for line in ["aaaa", "bbbb", "cccc", "dddd", "eeee", "ffff", "gggg"] {
            files.write_line(line).unwrap();
        }
        assert_eq!(read(temp.path(), 0).unwrap(), "gggg\n");
        assert_eq!(read(temp.path(), 1).unwrap(), "eeee\nffff\n");
        assert_eq!(read(temp.path(), 2).unwrap(), "cccc\ndddd\n");
        assert_eq!(read(temp.path(), 3), None, "only three files are kept");

        // A line longer than the limit is still written, alone in its file.
        files.write_line("a line longer than ten bytes").unwrap();
        assert_eq!(
            read(temp.path(), 0).unwrap(),
            "a line longer than ten bytes\n"
        );
        assert_eq!(read(temp.path(), 1).unwrap(), "gggg\n");
    }

    #[test]
    fn reopening_appends_and_counts_what_is_already_there() {
        covers!("ARC-080");
        let temp = temp_dir("reopen");
        let policy = RotationPolicy {
            max_file_bytes: 10,
            max_files: 2,
        };
        RotatingFiles::open(temp.path(), policy)
            .unwrap()
            .write_line("aaaa")
            .unwrap();
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        files.write_line("bbbb").unwrap();
        assert_eq!(read(temp.path(), 0).unwrap(), "aaaa\nbbbb\n");
        files.write_line("cccc").unwrap();
        assert_eq!(read(temp.path(), 0).unwrap(), "cccc\n");
        assert_eq!(read(temp.path(), 1).unwrap(), "aaaa\nbbbb\n");
    }

    /// Found by the property `the_log_writes_whole_lines_whatever_it_finds_on_disk`: a current
    /// file whose last line was cut short (a crash, a full disk) had the next entry glued to it.
    #[test]
    fn an_entry_after_an_incomplete_last_line_starts_a_line_of_its_own() {
        covers!("ARC-004", "ARC-080");
        let temp = temp_dir("incomplete");
        fs::create_dir_all(temp.path()).unwrap();
        fs::write(temp.path().join(super::CURRENT_FILE), b"a").unwrap();
        let policy = RotationPolicy {
            max_file_bytes: 160,
            max_files: 0,
        };
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        let entry = firecraft_ports::LogEntry {
            time: UtcTime::EPOCH,
            record: Record::new(Level::Error, text!("request sent")),
        };
        files.write_entry(&entry).unwrap();
        files.write_line("next").unwrap();
        assert_eq!(
            read(temp.path(), 0).unwrap(),
            "a\n1970-01-01T00:00:00.000Z ERROR request sent\nnext\n"
        );
        // A file that ends its last line, or is empty, gains no blank line.
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        files.write_line("last").unwrap();
        assert!(
            read(temp.path(), 0)
                .unwrap()
                .ends_with("sent\nnext\nlast\n")
        );
    }

    /// Reading the current file back
    /// needed read access, so a file the user may append to but not read made the whole log fail
    /// to open. Such a file is appended to, and the next entry starts on a line of its own.
    #[test]
    fn a_file_that_can_be_appended_to_but_not_read_is_still_the_log() {
        covers!("ARC-004", "ARC-080");
        let temp = temp_dir("unreadable");
        let policy = RotationPolicy {
            max_file_bytes: 100,
            max_files: 2,
        };
        // The read fails as it does for such a file, on every system.
        let cannot_read = |_: &Path| Err(io::Error::from(io::ErrorKind::PermissionDenied));
        fs::write(temp.path().join(super::CURRENT_FILE), b"cut sh").unwrap();
        let mut files = RotatingFiles::open_reading_with(temp.path(), policy, cannot_read).unwrap();
        files.write_line("next").unwrap();
        // Its last byte unknown, the entry starts with a line break, never glued to the line.
        assert_eq!(read(temp.path(), 0).unwrap(), "cut sh\nnext\n");
        // On Unix, a real file the user may write but not read (mode 0200).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = temp.path().join("write-only");
            fs::create_dir_all(&dir).unwrap();
            let current = dir.join(super::CURRENT_FILE);
            fs::write(&current, b"a\n").unwrap();
            fs::set_permissions(&current, fs::Permissions::from_mode(0o200)).unwrap();
            let mut files = RotatingFiles::open(&dir, policy).unwrap();
            files.write_line("b").unwrap();
            drop(files);
            fs::set_permissions(&current, fs::Permissions::from_mode(0o600)).unwrap();
            // A blank line where the last line was whole: harmless.
            assert_eq!(read(&dir, 0).unwrap(), "a\n\nb\n");
        }
    }

    /// Every failed rotation reopens the current file, and each reopening took the last byte of a
    /// file that cannot be read as unknown again, though this process had just ended a line
    /// there: such a file gained a blank line on every attempt.
    #[test]
    fn a_file_that_cannot_be_read_gains_one_blank_line_however_often_rotation_fails() {
        covers!("ARC-004", "ARC-080");
        let temp = temp_dir("unreadable-stuck");
        let policy = RotationPolicy {
            max_file_bytes: 1_000,
            max_files: 2,
        };
        let cannot_read = |_: &Path| Err(io::Error::from(io::ErrorKind::PermissionDenied));
        // A full current file that ends its last line, and an older generation.
        let mut original = vec![b'o'; 999];
        original.push(b'\n');
        fs::write(temp.path().join(super::CURRENT_FILE), &original).unwrap();
        fs::write(temp.path().join(file_name(1)), b"older\n").unwrap();
        // A non-empty directory where the oldest generation would be moved aside: every
        // rotation fails, on every system.
        let blocker = temp.path().join(super::DOOMED_FILE);
        fs::create_dir_all(&blocker).unwrap();
        fs::write(blocker.join("held"), b"x").unwrap();
        let mut files = RotatingFiles::open_reading_with(temp.path(), policy, cannot_read).unwrap();
        // 300 lines: rotation is tried, and fails, three times; the file stays under twice
        // its limit, so every line is written.
        for _ in 0..300 {
            files.write_line("a").unwrap();
        }
        let content = read(temp.path(), 0).unwrap();
        let blank_lines = content.matches("\n\n").count();
        let mut expected = String::from_utf8(original).unwrap();
        // The one blank line allowed: the last byte was unknown when the file was opened.
        expected.push('\n');
        expected.push_str(&"a\n".repeat(300));
        assert!(
            content == expected,
            "{blank_lines} blank lines, only the one at the original end is allowed"
        );
    }

    /// The line break that ends an
    /// incomplete last line was left out of the size, so the file could pass its limit by a byte.
    #[test]
    fn the_line_break_after_an_incomplete_line_counts_towards_the_limit() {
        covers!("ARC-080");
        let temp = temp_dir("limit");
        fs::write(temp.path().join(super::CURRENT_FILE), b"abc").unwrap();
        let policy = RotationPolicy {
            max_file_bytes: 8,
            max_files: 2,
        };
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        // "abc" + "\n" + "abcd\n" would be 9 bytes: past the limit, so the file rotates first.
        files.write_line("abcd").unwrap();
        assert_eq!(read(temp.path(), 0).unwrap(), "abcd\n");
        assert_eq!(read(temp.path(), 1).unwrap(), "abc");
        // Exactly at the limit, it does not.
        let temp = temp_dir("limit-exact");
        fs::write(temp.path().join(super::CURRENT_FILE), b"ab").unwrap();
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        files.write_line("abcd").unwrap();
        assert_eq!(read(temp.path(), 0).unwrap(), "ab\nabcd\n");
        assert_eq!(read(temp.path(), 1), None);
    }

    #[test]
    fn a_single_file_policy_starts_over() {
        covers!("ARC-080");
        let temp = temp_dir("single");
        let policy = RotationPolicy {
            max_file_bytes: 6,
            max_files: 1,
        };
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        files.write_line("aaaa").unwrap();
        files.write_line("bbbb").unwrap();
        assert_eq!(read(temp.path(), 0).unwrap(), "bbbb\n");
        assert_eq!(read(temp.path(), 1), None);
    }

    #[test]
    fn the_sink_writes_entries_with_the_clocks_time_on_its_own_thread() {
        covers!("ARC-080", "ARC-081");
        let temp = temp_dir("sink");
        let sink =
            Arc::new(RotatingFileSink::open(temp.path(), RotationPolicy::default()).unwrap());
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
        let logger = Logger::new(sink.clone(), Arc::new(clock.clone()));
        logger.log(
            Record::new(Level::Info, text!("command started")).with_command(text!("app.info")),
        );
        clock.advance(Duration::from_millis(7));
        logger.log(
            Record::new(Level::Info, text!("command finished"))
                .with_fact(text!("duration_ms"), 7_u64),
        );
        sink.close();
        assert_eq!(
            read(temp.path(), 0).unwrap(),
            "2025-12-19T00:00:00.000Z INFO command started command=app.info\n\
             2025-12-19T00:00:00.007Z INFO command finished duration_ms=7\n"
        );
        // After closing, entries are dropped and counted, never written or panicked on.
        logger.log(Record::new(Level::Info, text!("too late")));
        assert_eq!(sink.dropped(), 1);
    }

    /// Erasing removes every file of the rotation, the current one included, once the entries
    /// queued before it are written; the next entry lands in a new first file (SEC-092, SEC-043).
    #[test]
    fn erasing_removes_every_file_of_the_log_and_the_next_entry_starts_a_new_one() {
        covers!("SEC-092", "SEC-043");
        let temp = temp_dir("erase");
        let policy = RotationPolicy {
            max_file_bytes: 64,
            max_files: 3,
        };
        // A file moved aside by a rotation cut short is part of the log too.
        fs::write(temp.path().join(super::DOOMED_FILE), b"old\n").unwrap();
        let sink = Arc::new(RotatingFileSink::open(temp.path(), policy).unwrap());
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
        let logger = Logger::new(sink.clone(), Arc::new(clock));
        for _ in 0..12 {
            logger.log(Record::new(Level::Info, text!("command finished")));
        }
        firecraft_testkit::kv::block_on(logger.erase()).unwrap();
        let left: Vec<_> = fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "{left:?}");
        logger.log(Record::new(Level::Info, text!("all data erased")));
        sink.close();
        assert_eq!(
            read(temp.path(), 0).unwrap(),
            "2025-12-19T00:00:00.000Z INFO all data erased\n"
        );
        for generation in 1..3 {
            assert_eq!(read(temp.path(), generation), None);
        }
        assert_eq!(sink.dropped(), 0);
    }

    /// A closed sink cannot erase, and says so rather than waiting for ever.
    #[test]
    fn a_closed_sink_reports_that_it_could_not_erase() {
        covers!("SEC-092");
        let temp = temp_dir("erase-closed");
        let sink = RotatingFileSink::open(temp.path(), RotationPolicy::default()).unwrap();
        sink.close();
        let error = firecraft_testkit::kv::block_on(sink.erase()).unwrap_err();
        assert_eq!(error.code(), super::LOG_NOT_ERASED);
    }

    #[test]
    fn a_log_that_cannot_be_opened_is_an_error_not_a_crash() {
        covers!("ARC-080", "ARC-004");
        let temp = temp_dir("blocked");
        // A file where the directory should be.
        let blocked = temp.path().join("blocked");
        fs::write(&blocked, b"not a directory").unwrap();
        let error = RotatingFileSink::open(&blocked.join("logs"), RotationPolicy::default())
            .err()
            .unwrap();
        assert_eq!(error.code().as_str(), "log.open_failed");
    }

    #[test]
    fn the_sink_never_blocks_the_caller_when_its_queue_is_full() {
        covers!("ARC-040", "ARC-080");
        let temp = temp_dir("full");
        let sink = RotatingFileSink::open(temp.path(), RotationPolicy::default()).unwrap();
        let entry = firecraft_ports::LogEntry {
            time: UtcTime::EPOCH,
            record: Record::new(Level::Info, text!("burst")),
        };
        // Far more than the queue holds: every call returns, and the excess is counted.
        let burst = RotatingFileSink::QUEUE_CAPACITY * 4;
        for _ in 0..burst {
            sink.write(entry.clone());
        }
        sink.close();
        let written = read(temp.path(), 0).unwrap().lines().count();
        let dropped = usize::try_from(sink.dropped()).unwrap();
        assert_eq!(written.checked_add(dropped), Some(burst));
    }

    /// Writes `count` lines `p000`, `p001`, … of five bytes each.
    fn fill(files: &mut RotatingFiles, prefix: char, count: usize) {
        for n in 0..count {
            files.write_line(&format!("{prefix}{n:03}")).unwrap();
        }
    }

    /// Every line on disk: the generation waiting for deletion, then every generation from the
    /// oldest.
    #[cfg(windows)]
    fn all_lines(dir: &Path, generations: usize) -> Vec<String> {
        let doomed = fs::read_to_string(dir.join(super::DOOMED_FILE)).ok();
        doomed
            .into_iter()
            .chain(
                (0..generations)
                    .rev()
                    .filter_map(|generation| read(dir, generation)),
            )
            .flat_map(|text| text.lines().map(String::from).collect::<Vec<_>>())
            .collect()
    }

    #[test]
    fn a_rotation_fills_a_gap_without_deleting_anything() {
        covers!("ARC-080");
        let temp = temp_dir("gap");
        let policy = RotationPolicy {
            max_file_bytes: 10,
            max_files: 4,
        };
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        // Two lines per file: generations 0 to 3 full.
        fill(&mut files, 'a', 8);
        assert_eq!(read(temp.path(), 3).unwrap(), "a000\na001\n");
        // A missing generation (a gap a failed rotation may leave) is filled first.
        fs::remove_file(temp.path().join(file_name(2))).unwrap();
        fill(&mut files, 'b', 1);
        assert_eq!(
            read(temp.path(), 3).unwrap(),
            "a000\na001\n",
            "nothing deleted"
        );
        assert_eq!(read(temp.path(), 2).unwrap(), "a004\na005\n");
        assert_eq!(read(temp.path(), 1).unwrap(), "a006\na007\n");
        assert_eq!(read(temp.path(), 0).unwrap(), "b000\n");
        assert!(!temp.path().join(super::DOOMED_FILE).exists());
    }

    /// The review's case: a reader holds a file open without sharing deletion, so renaming it
    /// fails. Nothing older is lost, every line is written, and rotation resumes later.
    /// Only Windows lets a reader block a rename; elsewhere there is nothing to hold, so the
    /// test is empty there (CI runs it on Windows).
    #[test]
    fn a_file_held_open_by_a_reader_loses_nothing_and_writing_goes_on() {
        covers!("ARC-080", "ARC-004");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE.
            const SHARE_READ_WRITE: u32 = 0x1 | 0x2;
            for held in [0_usize, 1] {
                let temp = temp_dir(&format!("held-{held}"));
                let policy = RotationPolicy {
                    max_file_bytes: 10,
                    max_files: 5,
                };
                let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
                fill(&mut files, 'g', 9);
                let before = all_lines(temp.path(), 5);
                assert_eq!(before.len(), 9);
                let reader = fs::OpenOptions::new()
                    .read(true)
                    .share_mode(SHARE_READ_WRITE)
                    .open(temp.path().join(file_name(held)))
                    .unwrap();
                // Three lines fill the current file to twice its limit, which is as far as it
                // may grow while it cannot rotate.
                fill(&mut files, 'x', 3);
                let during = all_lines(temp.path(), 6);
                for line in &before {
                    assert!(
                        during.contains(line),
                        "held {held}: lost {line}: {during:?}"
                    );
                }
                for n in 0..3 {
                    let line = format!("x{n:03}");
                    assert!(during.contains(&line), "held {held}: {line} not written");
                }
                // Rotation is not retried on every write: the current file grows past its limit.
                assert!(read(temp.path(), 0).unwrap().len() > 10);
                drop(reader);
                // After the retry interval the files rotate again and keep the limit.
                // Lines are dropped until then, since the current file is at twice its limit.
                for n in 0..ROTATION_RETRY_LINES.checked_add(4).unwrap() {
                    let _ = files.write_line(&format!("y{n:03}"));
                }
                assert!(read(temp.path(), 0).unwrap().len() <= 10);
                assert!(read(temp.path(), 4).is_some() && read(temp.path(), 5).is_none());
                assert!(!temp.path().join(super::DOOMED_FILE).exists());
            }
        }
    }

    /// Makes `link` a link to the directory `target` that needs no privilege: a symbolic link on
    /// Unix, a junction on Windows (which `mklink /J` makes for any user).
    fn link_directory(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            #[expect(
                clippy::disallowed_methods,
                reason = "the test makes a junction with `mklink /J`, which no safe library call \
                          makes"
            )]
            let made = std::process::Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
    }

    /// Makes `link` a symbolic link to the file `target`, if this user may: always on Unix, on
    /// Windows only for administrators and in developer mode.
    fn link_file(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(target, link);
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(target, link);
        made.is_ok()
    }

    #[test]
    fn a_log_directory_or_file_that_is_a_link_is_refused() {
        covers!("ARC-080", "SEC-040", "LOC-005");
        let temp = temp_dir("link");
        let target = temp.path().join("elsewhere");
        fs::create_dir_all(&target).unwrap();
        let victim = target.join("victim.txt");
        fs::write(&victim, b"keep").unwrap();

        // The directory, through a link any user can make on each system.
        let logs = temp.path().join("logs");
        link_directory(&target, &logs);
        assert!(
            fs::symlink_metadata(&logs)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(RotatingFiles::open(&logs, RotationPolicy::default()).is_err());
        assert!(
            !target.join(super::CURRENT_FILE).exists(),
            "nothing written there"
        );

        // FireCraft's own folder above it, before anything is made where the link leads.
        let own = temp.path().join("FireCraft");
        link_directory(&target, &own);
        assert!(RotatingFiles::open(&own.join("logs"), RotationPolicy::default()).is_err());
        assert!(!target.join("logs").exists(), "nothing made there");

        // The current file as a symbolic link, where this user may make one.
        let real = temp.path().join("real");
        fs::create_dir_all(&real).unwrap();
        if link_file(&victim, &real.join(super::CURRENT_FILE)) {
            assert!(RotatingFiles::open(&real, RotationPolicy::default()).is_err());
        }
        assert_eq!(fs::read(&victim).unwrap(), b"keep");

        // The current file as a hard link, which needs no privilege anywhere. Refused where the
        // link count can be read (Unix); safe Rust cannot read it on Windows (see the module).
        let hard = temp.path().join("hard");
        fs::create_dir_all(&hard).unwrap();
        fs::hard_link(&victim, hard.join(super::CURRENT_FILE)).unwrap();
        let opened = RotatingFiles::open(&hard, RotationPolicy::default());
        if cfg!(unix) {
            assert!(opened.is_err());
        }
        drop(opened);
        // With one file only, a rotation empties the current file: never through another name.
        let single = temp.path().join("single");
        let mut files = RotatingFiles::open(
            &single,
            RotationPolicy {
                max_file_bytes: 6,
                max_files: 1,
            },
        )
        .unwrap();
        files.write_line("aaaa").unwrap();
        let current = single.join(super::CURRENT_FILE);
        if cfg!(unix) {
            fs::remove_file(&current).unwrap();
            fs::hard_link(&victim, &current).unwrap();
            assert!(files.write_line("bbbb").is_err());
        }
        assert_eq!(fs::read(&victim).unwrap(), b"keep");
    }

    /// Windows has no mode bits: there the profile's own access list decides (see the module).
    #[test]
    fn on_unix_only_the_user_can_read_the_log() {
        covers!("ARC-080", "SEC-040");
        let temp = temp_dir("mode");
        let dir = temp.path().join("logs");
        let mut files = RotatingFiles::open(&dir, RotationPolicy::default()).unwrap();
        files.write_line("a").unwrap();
        drop(files);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            let current = dir.join(super::CURRENT_FILE);
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&current), 0o600);
            // A directory and a file left readable by others, by an older build, say, are
            // narrowed when the log is opened.
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
            fs::set_permissions(&current, fs::Permissions::from_mode(0o644)).unwrap();
            let mut files = RotatingFiles::open(&dir, RotationPolicy::default()).unwrap();
            files.write_line("b").unwrap();
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&current), 0o600);
        }
        assert!(read(&dir, 0).unwrap().starts_with("a\n"));
    }

    #[test]
    fn a_log_that_cannot_rotate_stops_at_twice_the_limit_and_reports_what_it_dropped() {
        covers!("ARC-080", "ARC-004");
        let temp = temp_dir("stuck");
        let policy = RotationPolicy {
            max_file_bytes: 10,
            max_files: 3,
        };
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        // Every generation full: the next rotation must move the oldest aside first.
        fill(&mut files, 'a', 6);
        assert!(read(temp.path(), 2).is_some());
        // A non-empty directory where the oldest generation would be moved aside makes every
        // rotation fail, on every system, as a file held open does on Windows.
        let blocker = temp.path().join(super::DOOMED_FILE);
        fs::create_dir_all(&blocker).unwrap();
        fs::write(blocker.join("held"), b"x").unwrap();
        let mut dropped = 0_u64;
        for n in 0..50 {
            if files.write_line(&format!("b{n:03}")).is_err() {
                dropped = dropped.saturating_add(1);
            }
        }
        // The current file grew past its limit, but not past twice it; the rest was counted.
        let current = read(temp.path(), 0).unwrap();
        assert_eq!(current, "a004\na005\nb000\nb001\n");
        assert_eq!(dropped, 48);
        assert_eq!(files.held_back(), 48);
        let total: usize = (0..3)
            .filter_map(|generation| read(temp.path(), generation))
            .map(|text| text.len())
            .sum();
        assert!(total <= 4 * 10, "{total} bytes on disk");

        // Once nothing blocks it, rotation is tried again after the retry interval, not on the
        // next write: these lines are still dropped.
        fs::remove_dir_all(&blocker).unwrap();
        for n in 0..10 {
            assert!(files.write_line(&format!("c{n:03}")).is_err());
        }
        assert_eq!(read(temp.path(), 0).unwrap(), current, "not rotated yet");
        // Counted from the write after the rotation that failed: `b001` onwards.
        let mut writes = 49_u64.saturating_add(10);
        while files.held_back() > 0 {
            let _ = files.write_line("d000");
            writes = writes.saturating_add(1);
            assert!(
                writes <= ROTATION_RETRY_LINES.saturating_add(1),
                "never rotated"
            );
        }
        // Exactly `ROTATION_RETRY_LINES` lines after the failed attempt, the next one rotates.
        assert_eq!(writes, ROTATION_RETRY_LINES.saturating_add(1));
        // The first lines after the rotation: how many were dropped, then the line itself.
        let lost = writes.saturating_sub(2);
        assert_eq!(
            read(temp.path(), 0).unwrap(),
            format!("WARN log lines dropped while the log could not rotate count={lost}\nd000\n")
        );
        assert_eq!(
            read(temp.path(), 1).unwrap(),
            current,
            "nothing older was lost"
        );
        assert!(!temp.path().join(super::DOOMED_FILE).exists());
    }

    #[test]
    fn the_note_of_dropped_lines_is_an_entry_with_the_time_of_the_next_one() {
        covers!("ARC-080", "ARC-081");
        let temp = temp_dir("note");
        let policy = RotationPolicy {
            max_file_bytes: 60,
            max_files: 2,
        };
        let mut files = RotatingFiles::open(temp.path(), policy).unwrap();
        let entry = |millis: i64| firecraft_ports::LogEntry {
            time: UtcTime::from_millis_since_epoch(millis),
            record: Record::new(Level::Info, text!("tick")),
        };
        // Each entry takes 30 bytes: two fill a file, and two generations exist.
        for millis in 0..4 {
            files.write_entry(&entry(millis)).unwrap();
        }
        let blocker = temp.path().join(super::DOOMED_FILE);
        fs::create_dir_all(&blocker).unwrap();
        fs::write(blocker.join("held"), b"x").unwrap();
        for millis in 4..24 {
            let _ = files.write_entry(&entry(millis));
        }
        assert!(files.held_back() > 0);
        fs::remove_dir_all(&blocker).unwrap();
        let mut millis = 1_000_i64;
        let mut lost = files.held_back();
        loop {
            let written = files.write_entry(&entry(millis)).is_ok();
            if written {
                break;
            }
            lost = lost.saturating_add(1);
            millis = millis.saturating_add(1);
            assert!(millis < 2_000, "never rotated");
        }
        let time = UtcTime::from_millis_since_epoch(millis).to_string();
        assert_eq!(
            read(temp.path(), 0).unwrap(),
            format!(
                "{time} WARN log lines dropped while the log could not rotate count={lost}\n\
                 {time} INFO tick\n"
            )
        );
    }

    #[test]
    fn the_log_location_follows_spec_004() {
        covers!("ARC-080");
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| OsString::from(value))
            }
        };
        // Absolute paths as this system writes them, so that every rule below is checked on
        // every system: `log_directory_for` takes the system to resolve for as a value, but
        // whether a path is absolute is this system's rule.
        let (home, state, local) = if cfg!(windows) {
            (r"C:\home\a", r"C:\state", r"C:\Users\a\AppData\Local")
        } else {
            ("/home/a", "/state", "/local")
        };
        let windows = log_directory_for(Os::Windows, |name: &str| {
            (name == "LOCALAPPDATA").then(|| OsString::from(local))
        });
        assert_eq!(
            windows.unwrap(),
            Path::new(local).join("FireCraft").join("logs")
        );
        let mac = log_directory_for(Os::MacOs, |name: &str| {
            (name == "HOME").then(|| OsString::from(home))
        });
        assert_eq!(
            mac.unwrap(),
            Path::new(home)
                .join("Library")
                .join("Logs")
                .join("FireCraft")
        );
        // LOC-050: `$XDG_STATE_HOME/firecraft/logs/`, by default `~/.local/state/firecraft/logs/`.
        // So the state directory, when it is set, wins over the home directory; and a value that
        // is not absolute counts as unset, as the XDG specification asks.
        let linux = |xdg: Option<&'static str>| {
            log_directory_for(Os::Linux, move |name: &str| match name {
                "HOME" => Some(OsString::from(home)),
                "XDG_STATE_HOME" => xdg.map(OsString::from),
                _ => None,
            })
            .unwrap()
        };
        let default = Path::new(home)
            .join(".local")
            .join("state")
            .join("firecraft")
            .join("logs");
        assert_eq!(linux(None), default);
        assert_eq!(
            linux(Some(state)),
            Path::new(state).join("firecraft").join("logs")
        );
        assert_eq!(linux(Some("state")), default);
        assert_eq!(linux(Some("")), default);
        assert_eq!(log_directory_for(Os::Windows, env(&[])), None);
        assert_eq!(log_directory_for(Os::MacOs, env(&[("HOME", "")])), None);
        assert_eq!(
            log_directory_for(Os::Linux, env(&[("HOME", "relative")])),
            None
        );
    }

    /// Where this build logs when the test folder is named, and where the user's log is.
    fn with_the_test_folder(folder: &'static str) -> (Option<PathBuf>, Option<PathBuf>) {
        let (home, local) = if cfg!(windows) {
            (r"C:\home\a", r"C:\Users\a\AppData\Local")
        } else {
            ("/home/a", "/local")
        };
        let env = move |name: &str| match name {
            "FIRECRAFT_TEST_DATA_DIR" => Some(OsString::from(folder)),
            "LOCALAPPDATA" => Some(OsString::from(local)),
            "HOME" => Some(OsString::from(home)),
            _ => None,
        };
        (
            log_directory_of_this_build(env),
            log_directory_for(Os::current(), env),
        )
    }

    /// A release build reads no test variable, as for the store. Compiled only without the
    /// `testkit` feature, as a release build is.
    #[cfg(not(feature = "testkit"))]
    #[test]
    fn a_build_without_the_test_feature_logs_in_the_users_folder_whatever_the_variable_says() {
        covers!("ARC-080", "ARC-091");
        let folder = if cfg!(windows) { r"C:\trial" } else { "/trial" };
        let (found, users) = with_the_test_folder(folder);
        assert!(users.is_some());
        assert_eq!(found, users);
    }

    /// A test build that is given a data folder logs there; a relative path counts as none.
    #[cfg(feature = "testkit")]
    #[test]
    fn a_test_build_logs_in_the_test_folder_when_it_is_named() {
        covers!("ARC-080");
        let folder = if cfg!(windows) { r"C:\trial" } else { "/trial" };
        let (found, users) = with_the_test_folder(folder);
        assert_eq!(found, Some(Path::new(folder).join("logs")));
        assert_ne!(found, users);
        let (found, users) = with_the_test_folder("trial");
        assert_eq!(found, users);
    }
}
