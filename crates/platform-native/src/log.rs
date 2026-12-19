//! The desktop log (ARC-080): size-capped rotating files in the log location of LOC-005, written
//! on a thread of their own so that logging never waits for the disk.
//!
//! The newest entries are in `firecraft.log`; when it would grow past the size limit it becomes
//! `firecraft.1.log`, the previous `firecraft.1.log` becomes `firecraft.2.log`, and so on, and the
//! oldest file is deleted. With the defaults (5 files of 2 MiB) the log never takes more than
//! 10 MiB.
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
//! # Permissions and links
//!
//! On Unix the directory is created with mode `0700` and files with `0600`, so other users of
//! the machine cannot read the log. A directory that already exists keeps its mode. On Windows
//! both inherit the access control list of `%LOCALAPPDATA%`, which grants the user, the system
//! and administrators only.
//!
//! A log directory or current file that is a symbolic link (or, on Windows, a junction) is
//! refused, so that a link planted there cannot send the log into another file. The check comes
//! just before the directory or file is opened; a link created in the instant between the check
//! and the open is still followed. That race needs someone able to write into the user's own
//! log directory, who could change the log anyway.
//!
//! [`RotatingFileSink::write`] hands the entry to the writer thread through a bounded queue and
//! returns at once. When the queue is full, or the disk refuses a write, entries are dropped and
//! counted: a log that cannot be written must never stop or slow the app.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{LogEntry, LogSink};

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
}

impl RotatingFiles {
    /// Creates `dir` if needed and opens the current file there for appending.
    ///
    /// # Errors
    ///
    /// When the directory cannot be created, the file cannot be opened, or either is a
    /// symbolic link.
    pub fn open(dir: &Path, policy: RotationPolicy) -> io::Result<Self> {
        create_private_dir(dir)?;
        refuse_link(dir)?;
        let mut files = Self {
            dir: dir.to_path_buf(),
            policy,
            current: None,
            current_size: 0,
            retry_in: 0,
        };
        files.reopen()?;
        Ok(files)
    }

    fn reopen(&mut self) -> io::Result<()> {
        let path = self.dir.join(CURRENT_FILE);
        refuse_link(&path)?;
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        private_file(&mut options);
        let file = options.open(path)?;
        self.current_size = file.metadata()?.len();
        self.current = Some(file);
        Ok(())
    }

    /// Appends `line` and a line break, rotating first if the current file would pass the size
    /// limit.
    ///
    /// # Errors
    ///
    /// When rotating or writing fails. The next call tries again from a freshly opened file.
    pub fn write_line(&mut self, line: &str) -> io::Result<()> {
        let length = u64::try_from(line.len())
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        if self.current_size > 0
            && self.current_size.saturating_add(length) > self.policy.max_file_bytes
        {
            if self.retry_in == 0 {
                // A rotation that fails loses nothing; the line goes to the current file.
                if self.rotate().is_err() {
                    self.retry_in = ROTATION_RETRY_LINES;
                }
            } else {
                self.retry_in = self.retry_in.saturating_sub(1);
            }
        }
        if self.current.is_none() {
            self.reopen()?;
        }
        let Some(file) = self.current.as_mut() else {
            return Err(io::Error::other("the log file is not open"));
        };
        let mut bytes = Vec::with_capacity(line.len().saturating_add(1));
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        if let Err(error) = file.write_all(&bytes) {
            // Start from a fresh handle next time; the size on disk is read again then.
            self.current = None;
            return Err(error);
        }
        self.current_size = self.current_size.saturating_add(length);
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

    /// With one file only, the current file is the oldest: it is emptied.
    fn start_over(&self) -> io::Result<()> {
        let path = self.dir.join(CURRENT_FILE);
        refuse_link(&path)?;
        OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(path)
            .map(drop)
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

/// Whether something, a link included, is at `path`.
fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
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

/// Creates `dir` and its parents; on Unix with mode `0700`.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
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

/// The desktop [`LogSink`]: hands entries to a writer thread that appends them to
/// [`RotatingFiles`].
#[derive(Debug)]
pub struct RotatingFileSink {
    sender: Mutex<Option<SyncSender<LogEntry>>>,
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
    /// the disk refused them.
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

fn write_until_closed(
    mut files: RotatingFiles,
    receiver: &Receiver<LogEntry>,
    dropped: &AtomicU64,
) {
    while let Ok(entry) = receiver.recv() {
        if files.write_line(&entry.to_string()).is_err() {
            dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl LogSink for RotatingFileSink {
    fn write(&self, entry: LogEntry) {
        let sender = self.sender.lock().unwrap_or_else(PoisonError::into_inner);
        let sent = match sender.as_ref() {
            Some(sender) => match sender.try_send(entry) {
                Ok(()) => true,
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
            },
            None => false,
        };
        if !sent {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Drop for RotatingFileSink {
    fn drop(&mut self) {
        self.close();
    }
}

/// The operating systems whose log locations LOC-005 and LOC-050 give.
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

/// The log directory of spec 004, section 3, for this system and user.
///
/// # Errors
///
/// `Unsupported` with code `log.no_location` when the environment does not say where the user's
/// folders are.
pub fn log_directory() -> Result<PathBuf, Error> {
    log_directory_for(Os::current(), |name| std::env::var_os(name))
        .ok_or_else(|| Error::new(Category::Unsupported, error_code!("log.no_location")))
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
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use super::{
        Os, ROTATION_RETRY_LINES, RotatingFileSink, RotatingFiles, RotationPolicy, file_name,
        log_directory_for,
    };
    use firecraft_model::{Level, Record, UtcTime, text};
    use firecraft_ports::fakes::FakeClock;
    use firecraft_ports::{LogSink, Logger};
    use firecraft_testkit::covers;

    /// A directory of the test's own under the system's temporary directory, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("firecraft-log-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn read(dir: &Path, generation: usize) -> Option<String> {
        fs::read_to_string(dir.join(file_name(generation))).ok()
    }

    #[test]
    fn files_rotate_at_the_size_limit_and_the_oldest_is_deleted() {
        covers!("ARC-080");
        let temp = TempDir::new("rotate");
        let policy = RotationPolicy {
            max_file_bytes: 10,
            max_files: 3,
        };
        let mut files = RotatingFiles::open(&temp.0, policy).unwrap();
        // Each line takes 5 bytes with its line break, so two fit in a file.
        for line in ["aaaa", "bbbb", "cccc", "dddd", "eeee", "ffff", "gggg"] {
            files.write_line(line).unwrap();
        }
        assert_eq!(read(&temp.0, 0).unwrap(), "gggg\n");
        assert_eq!(read(&temp.0, 1).unwrap(), "eeee\nffff\n");
        assert_eq!(read(&temp.0, 2).unwrap(), "cccc\ndddd\n");
        assert_eq!(read(&temp.0, 3), None, "only three files are kept");

        // A line longer than the limit is still written, alone in its file.
        files.write_line("a line longer than ten bytes").unwrap();
        assert_eq!(read(&temp.0, 0).unwrap(), "a line longer than ten bytes\n");
        assert_eq!(read(&temp.0, 1).unwrap(), "gggg\n");
    }

    #[test]
    fn reopening_appends_and_counts_what_is_already_there() {
        covers!("ARC-080");
        let temp = TempDir::new("reopen");
        let policy = RotationPolicy {
            max_file_bytes: 10,
            max_files: 2,
        };
        RotatingFiles::open(&temp.0, policy)
            .unwrap()
            .write_line("aaaa")
            .unwrap();
        let mut files = RotatingFiles::open(&temp.0, policy).unwrap();
        files.write_line("bbbb").unwrap();
        assert_eq!(read(&temp.0, 0).unwrap(), "aaaa\nbbbb\n");
        files.write_line("cccc").unwrap();
        assert_eq!(read(&temp.0, 0).unwrap(), "cccc\n");
        assert_eq!(read(&temp.0, 1).unwrap(), "aaaa\nbbbb\n");
    }

    #[test]
    fn a_single_file_policy_starts_over() {
        covers!("ARC-080");
        let temp = TempDir::new("single");
        let policy = RotationPolicy {
            max_file_bytes: 6,
            max_files: 1,
        };
        let mut files = RotatingFiles::open(&temp.0, policy).unwrap();
        files.write_line("aaaa").unwrap();
        files.write_line("bbbb").unwrap();
        assert_eq!(read(&temp.0, 0).unwrap(), "bbbb\n");
        assert_eq!(read(&temp.0, 1), None);
    }

    #[test]
    fn the_sink_writes_entries_with_the_clocks_time_on_its_own_thread() {
        covers!("ARC-080", "ARC-081");
        let temp = TempDir::new("sink");
        let sink = Arc::new(RotatingFileSink::open(&temp.0, RotationPolicy::default()).unwrap());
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
            read(&temp.0, 0).unwrap(),
            "2025-12-19T00:00:00.000Z INFO command started command=app.info\n\
             2025-12-19T00:00:00.007Z INFO command finished duration_ms=7\n"
        );
        // After closing, entries are dropped and counted, never written or panicked on.
        logger.log(Record::new(Level::Info, text!("too late")));
        assert_eq!(sink.dropped(), 1);
    }

    #[test]
    fn a_log_that_cannot_be_opened_is_an_error_not_a_crash() {
        covers!("ARC-080", "ARC-004");
        let temp = TempDir::new("blocked");
        // A file where the directory should be.
        fs::write(&temp.0, b"not a directory").unwrap();
        let error = RotatingFileSink::open(&temp.0.join("logs"), RotationPolicy::default())
            .err()
            .unwrap();
        assert_eq!(error.code().as_str(), "log.open_failed");
        let _ = fs::remove_file(&temp.0);
    }

    #[test]
    fn the_sink_never_blocks_the_caller_when_its_queue_is_full() {
        covers!("ARC-040", "ARC-080");
        let temp = TempDir::new("full");
        let sink = RotatingFileSink::open(&temp.0, RotationPolicy::default()).unwrap();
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
        let written = read(&temp.0, 0).unwrap().lines().count();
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
        let temp = TempDir::new("gap");
        let policy = RotationPolicy {
            max_file_bytes: 10,
            max_files: 4,
        };
        let mut files = RotatingFiles::open(&temp.0, policy).unwrap();
        // Two lines per file: generations 0 to 3 full.
        fill(&mut files, 'a', 8);
        assert_eq!(read(&temp.0, 3).unwrap(), "a000\na001\n");
        // A missing generation (a gap a failed rotation may leave) is filled first.
        fs::remove_file(temp.0.join(file_name(2))).unwrap();
        fill(&mut files, 'b', 1);
        assert_eq!(read(&temp.0, 3).unwrap(), "a000\na001\n", "nothing deleted");
        assert_eq!(read(&temp.0, 2).unwrap(), "a004\na005\n");
        assert_eq!(read(&temp.0, 1).unwrap(), "a006\na007\n");
        assert_eq!(read(&temp.0, 0).unwrap(), "b000\n");
        assert!(!temp.0.join(super::DOOMED_FILE).exists());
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
                let temp = TempDir::new(&format!("held-{held}"));
                let policy = RotationPolicy {
                    max_file_bytes: 10,
                    max_files: 5,
                };
                let mut files = RotatingFiles::open(&temp.0, policy).unwrap();
                fill(&mut files, 'g', 9);
                let before = all_lines(&temp.0, 5);
                assert_eq!(before.len(), 9);
                let reader = fs::OpenOptions::new()
                    .read(true)
                    .share_mode(SHARE_READ_WRITE)
                    .open(temp.0.join(file_name(held)))
                    .unwrap();
                fill(&mut files, 'x', 6);
                let during = all_lines(&temp.0, 6);
                for line in &before {
                    assert!(
                        during.contains(line),
                        "held {held}: lost {line}: {during:?}"
                    );
                }
                for n in 0..6 {
                    let line = format!("x{n:03}");
                    assert!(during.contains(&line), "held {held}: {line} not written");
                }
                // Rotation is not retried on every write: the current file grows past its limit.
                assert!(read(&temp.0, 0).unwrap().len() > 10);
                drop(reader);
                // After the retry interval the files rotate again and keep the limit.
                fill(
                    &mut files,
                    'y',
                    usize::try_from(ROTATION_RETRY_LINES)
                        .unwrap()
                        .checked_add(4)
                        .unwrap(),
                );
                assert!(read(&temp.0, 0).unwrap().len() <= 10);
                assert!(read(&temp.0, 4).is_some() && read(&temp.0, 5).is_none());
                assert!(!temp.0.join(super::DOOMED_FILE).exists());
            }
        }
    }

    #[test]
    fn a_log_directory_or_file_that_is_a_link_is_refused() {
        covers!("ARC-080", "SEC-040");
        let temp = TempDir::new("link");
        let target = temp.0.join("elsewhere");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("victim.txt"), b"keep").unwrap();
        let logs = temp.0.join("logs");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&target, &logs);
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(&target, &logs);
        // Windows lets only administrators and developer mode create links: without that,
        // nobody else could have planted one either, and there is nothing to test.
        if linked.is_err() {
            return;
        }
        assert!(RotatingFiles::open(&logs, RotationPolicy::default()).is_err());
        let real = temp.0.join("real");
        fs::create_dir_all(&real).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(target.join("victim.txt"), real.join(super::CURRENT_FILE))
            .unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(
            target.join("victim.txt"),
            real.join(super::CURRENT_FILE),
        )
        .unwrap();
        assert!(RotatingFiles::open(&real, RotationPolicy::default()).is_err());
        assert_eq!(fs::read(target.join("victim.txt")).unwrap(), b"keep");
    }

    /// Windows has no mode bits: there the profile's own access list decides (see the module).
    #[test]
    fn on_unix_only_the_user_can_read_the_log() {
        covers!("ARC-080", "SEC-040");
        let temp = TempDir::new("mode");
        let dir = temp.0.join("logs");
        let mut files = RotatingFiles::open(&dir, RotationPolicy::default()).unwrap();
        files.write_line("a").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&dir.join(super::CURRENT_FILE)), 0o600);
        }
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
        let windows = log_directory_for(
            Os::Windows,
            env(&[("LOCALAPPDATA", r"C:\Users\a\AppData\Local")]),
        );
        let mac = log_directory_for(Os::MacOs, env(&[("HOME", "/Users/a")]));
        let linux = log_directory_for(Os::Linux, env(&[("HOME", "/home/a")]));
        let xdg = log_directory_for(
            Os::Linux,
            env(&[("HOME", "/home/a"), ("XDG_STATE_HOME", "/state")]),
        );
        let relative = log_directory_for(
            Os::Linux,
            env(&[("HOME", "/home/a"), ("XDG_STATE_HOME", "state")]),
        );
        if cfg!(windows) {
            assert_eq!(
                windows.unwrap(),
                Path::new(r"C:\Users\a\AppData\Local\FireCraft\logs")
            );
        } else {
            assert_eq!(mac.unwrap(), Path::new("/Users/a/Library/Logs/FireCraft"));
            assert_eq!(
                linux.unwrap(),
                Path::new("/home/a/.local/state/firecraft/logs")
            );
            assert_eq!(xdg.unwrap(), Path::new("/state/firecraft/logs"));
            assert_eq!(
                relative.unwrap(),
                Path::new("/home/a/.local/state/firecraft/logs")
            );
        }
        assert_eq!(log_directory_for(Os::Windows, env(&[])), None);
        assert_eq!(log_directory_for(Os::MacOs, env(&[("HOME", "")])), None);
    }
}
