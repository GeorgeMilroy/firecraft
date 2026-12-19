//! The desktop log (ARC-080): size-capped rotating files in the log location of LOC-005, written
//! on a thread of their own so that logging never waits for the disk.
//!
//! The newest entries are in `firecraft.log`; when it would grow past the size limit it becomes
//! `firecraft.1.log`, the previous `firecraft.1.log` becomes `firecraft.2.log`, and so on, and the
//! oldest file is deleted. With the defaults (5 files of 2 MiB) the log never takes more than
//! 10 MiB.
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
}

impl RotatingFiles {
    /// Creates `dir` if needed and opens the current file there for appending.
    ///
    /// # Errors
    ///
    /// When the directory cannot be created or the file cannot be opened.
    pub fn open(dir: &Path, policy: RotationPolicy) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut files = Self {
            dir: dir.to_path_buf(),
            policy,
            current: None,
            current_size: 0,
        };
        files.reopen()?;
        Ok(files)
    }

    fn reopen(&mut self) -> io::Result<()> {
        let path = self.dir.join(CURRENT_FILE);
        let file = OpenOptions::new().create(true).append(true).open(path)?;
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
            self.rotate()?;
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

    /// Shifts every file one generation older, deleting the oldest, and starts an empty current
    /// file.
    fn rotate(&mut self) -> io::Result<()> {
        self.current = None;
        let oldest = self.policy.max_files.max(1).saturating_sub(1);
        remove_if_present(&self.dir.join(file_name(oldest)))?;
        for generation in (0..oldest).rev() {
            let from = self.dir.join(file_name(generation));
            let to = self.dir.join(file_name(generation.saturating_add(1)));
            match fs::rename(&from, &to) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        // With one file only, the current file was the oldest and has been deleted.
        self.reopen()
    }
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
        Os, RotatingFileSink, RotatingFiles, RotationPolicy, file_name, log_directory_for,
    };
    use firecraft_model::{Level, Record, UtcTime};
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
        logger.log(Record::new(Level::Info, "command started").with_command("app.info"));
        clock.advance(Duration::from_millis(7));
        logger.log(Record::new(Level::Info, "command finished").with_fact("duration_ms", 7_u64));
        sink.close();
        assert_eq!(
            read(&temp.0, 0).unwrap(),
            "2025-12-19T00:00:00.000Z INFO command started command=app.info\n\
             2025-12-19T00:00:00.007Z INFO command finished duration_ms=7\n"
        );
        // After closing, entries are dropped and counted, never written or panicked on.
        logger.log(Record::new(Level::Info, "too late"));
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
            record: Record::new(Level::Info, "burst"),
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
