//! The log facility (ARC-080, ARC-081): the `LogSink` port, the [`Logger`] that every layer and
//! adapter logs through, and the in-memory [`RingBufferSink`].
//!
//! A record is a [`Record`] of `firecraft-model`, which can hold static text, numbers and flags
//! only, so a secret or a data value cannot reach a sink (SEC-040). The [`Logger`] stamps each
//! record with the time from the `Clock` port and hands it to the sink.

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use firecraft_model::{Error, Level, Record, UtcTime};

use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};
use crate::system::Clock;

/// A record with the time it was logged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    /// When it was logged, from the `Clock` port.
    pub time: UtcTime,
    /// What was logged.
    pub record: Record,
}

/// One line: the time in RFC 3339 form, then the record.
impl fmt::Display for LogEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.time, self.record)
    }
}

/// Keeps log entries (spec 002 section 5): rotating files on desktop, a ring buffer in memory on
/// the web (ARC-080).
///
/// An adapter **must** return promptly from [`LogSink::write`], from any thread, including the
/// interface thread (ARC-040): slow work such as writing a file happens elsewhere. It **must
/// not** fail visibly or panic: a log that cannot be written loses entries, never the app. It
/// keeps entries on the device; nothing is sent anywhere.
pub trait LogSink: MaybeSend + MaybeSync {
    /// Keeps `entry`, or drops it if it cannot.
    fn write(&self, entry: LogEntry);

    /// Removes every entry kept, with the crash notes among them, for the erasure of SEC-092:
    /// on desktop every file of the rotation, the current one included; in memory the buffer.
    /// The future completes once they are gone. The sink goes on working: the next entry starts
    /// a new log.
    ///
    /// # Errors
    ///
    /// When what is kept cannot be removed.
    fn erase(&self) -> BoxFuture<'_, Result<(), Error>>;
}

/// The one way to log, for every layer and adapter (ARC-081). Cheap to clone.
///
/// Verbose logging (SEC-041) is a switch that every clone shares: turned on through any of
/// them, every record is kept, down to [`Level::Debug`], until it is turned off. It lives in
/// memory only, so it lasts for the session of the process that turned it on; nothing saves it.
/// A record holds static text only ([`Record`]), so no level, verbose included, can carry an
/// identifier read at run time.
#[derive(Clone)]
pub struct Logger {
    sink: Arc<dyn LogSink>,
    clock: Arc<dyn Clock>,
    max_level: Level,
    verbose: Arc<AtomicBool>,
}

impl Logger {
    /// The level kept unless [`Logger::with_max_level`] says otherwise.
    pub const DEFAULT_MAX_LEVEL: Level = Level::Info;

    /// A logger that stamps records with `clock` and writes them to `sink`, keeping levels up to
    /// [`Logger::DEFAULT_MAX_LEVEL`].
    #[must_use]
    pub fn new(sink: Arc<dyn LogSink>, clock: Arc<dyn Clock>) -> Self {
        Self {
            sink,
            clock,
            max_level: Self::DEFAULT_MAX_LEVEL,
            verbose: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Keeps records up to `level` and drops less severe ones.
    #[must_use]
    pub const fn with_max_level(mut self, level: Level) -> Self {
        self.max_level = level;
        self
    }

    /// Whether a record at `level` would be kept.
    #[must_use]
    pub fn enabled(&self, level: Level) -> bool {
        level <= self.max_level || self.is_verbose()
    }

    /// Turns verbose logging on or off for this logger and every clone of it (SEC-041).
    pub fn set_verbose(&self, on: bool) {
        self.verbose.store(on, Ordering::Relaxed);
    }

    /// Whether verbose logging is on.
    #[must_use]
    pub fn is_verbose(&self) -> bool {
        self.verbose.load(Ordering::Relaxed)
    }

    /// Removes every entry kept so far ([`LogSink::erase`]).
    ///
    /// # Errors
    ///
    /// When what is kept cannot be removed.
    pub fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.sink.erase()
    }

    /// Logs `record`.
    pub fn log(&self, record: Record) {
        if self.enabled(record.level()) {
            self.sink.write(LogEntry {
                time: self.clock.now_utc(),
                record,
            });
        }
    }
}

impl fmt::Debug for Logger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Logger")
            .field("max_level", &self.max_level)
            .field("verbose", &self.is_verbose())
            .finish_non_exhaustive()
    }
}

/// A [`LogSink`] that keeps the most recent entries in memory: the web's log (ARC-080), and a
/// place to collect recent entries on any platform. It works the same on every target.
#[derive(Debug)]
pub struct RingBufferSink {
    capacity: usize,
    entries: Mutex<VecDeque<LogEntry>>,
    dropped: AtomicU64,
}

impl RingBufferSink {
    /// The capacity of [`RingBufferSink::default`]: enough for the recent history a diagnostics
    /// bundle shows, at a few hundred kilobytes.
    pub const DEFAULT_CAPACITY: usize = 2_000;

    /// A buffer that keeps the last `capacity` entries. A capacity of zero keeps none.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: Mutex::new(VecDeque::with_capacity(
                capacity.min(Self::DEFAULT_CAPACITY),
            )),
            dropped: AtomicU64::new(0),
        }
    }

    /// The entries kept, oldest first.
    #[must_use]
    pub fn entries(&self) -> Vec<LogEntry> {
        self.lock().iter().cloned().collect()
    }

    /// How many entries were pushed out to make room since the buffer was created.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<LogEntry>> {
        // A panic while holding the lock cannot leave the queue half-changed, so a poisoned lock
        // is used as it is rather than losing the log.
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for RingBufferSink {
    fn default() -> Self {
        Self::new(Self::DEFAULT_CAPACITY)
    }
}

impl LogSink for RingBufferSink {
    fn write(&self, entry: LogEntry) {
        if self.capacity == 0 {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut entries = self.lock();
        while entries.len() >= self.capacity {
            entries.pop_front();
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        entries.push_back(entry);
    }

    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.lock().clear();
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::{LogEntry, LogSink, Logger, RingBufferSink};
    use crate::fakes::{FakeClock, FakeLogSink};
    use firecraft_model::{Level, Record, UtcTime, text};
    use firecraft_testkit::covers;

    fn entry(n: u64) -> LogEntry {
        LogEntry {
            time: UtcTime::EPOCH,
            record: Record::new(Level::Info, text!("n")).with_fact(text!("n"), n),
        }
    }

    #[test]
    fn the_ring_buffer_keeps_the_most_recent_entries() {
        covers!("ARC-080");
        let sink = RingBufferSink::new(3);
        for n in 0..5 {
            sink.write(entry(n));
        }
        let kept: Vec<_> = sink.entries().into_iter().map(|e| e.record).collect();
        assert_eq!(kept, [entry(2).record, entry(3).record, entry(4).record]);
        assert_eq!(sink.dropped(), 2);

        let none = RingBufferSink::new(0);
        none.write(entry(1));
        assert!(none.entries().is_empty());
        assert_eq!(none.dropped(), 1);
        assert_eq!(
            RingBufferSink::default().capacity,
            RingBufferSink::DEFAULT_CAPACITY
        );
    }

    #[test]
    fn the_logger_stamps_the_clocks_time_and_filters_by_level() {
        covers!("ARC-081");
        let sink = FakeLogSink::new();
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_000));
        let logger = Logger::new(Arc::new(sink.clone()), Arc::new(clock.clone()));
        logger.log(Record::new(Level::Info, text!("kept")));
        logger.log(Record::new(
            Level::Debug,
            text!("dropped at the default level"),
        ));
        clock.advance(Duration::from_millis(5));
        logger.log(Record::new(Level::Error, text!("kept too")));
        let entries = sink.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].time, UtcTime::from_millis_since_epoch(1_000));
        assert_eq!(entries[1].time, UtcTime::from_millis_since_epoch(1_005));
        assert_eq!(
            entries[1].to_string(),
            "1970-01-01T00:00:01.005Z ERROR kept too"
        );

        let verbose = logger.with_max_level(Level::Debug);
        assert!(verbose.enabled(Level::Debug));
        verbose.log(Record::new(Level::Debug, text!("now kept")));
        assert_eq!(sink.records().len(), 3);
        assert!(format!("{verbose:?}").contains("Debug"));
    }

    #[test]
    fn verbose_logging_is_off_at_first_and_one_switch_turns_it_on_for_every_clone() {
        covers!("SEC-041");
        let sink = FakeLogSink::new();
        let logger = Logger::new(Arc::new(sink.clone()), Arc::new(FakeClock::default()));
        let clone = logger.clone();
        assert!(!logger.is_verbose());
        clone.log(Record::new(Level::Debug, text!("dropped")));
        assert!(sink.records().is_empty());
        // Turned on through one clone, it is on for the other: the engine's logger and the
        // interface's handle are clones of one logger.
        logger.set_verbose(true);
        assert!(clone.is_verbose() && clone.enabled(Level::Debug));
        clone.log(Record::new(Level::Debug, text!("kept while verbose")));
        assert_eq!(sink.records().len(), 1);
        logger.set_verbose(false);
        clone.log(Record::new(Level::Debug, text!("dropped again")));
        assert_eq!(sink.records().len(), 1);
        // A logger made anew, as at the next start, begins with it off.
        let next = Logger::new(Arc::new(sink), Arc::new(FakeClock::default()));
        assert!(!next.is_verbose());
    }
}
