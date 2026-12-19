//! The note of an unrecoverable error (SEC-043).
//!
//! When the program panics, [`install_crash_hook`]'s hook writes a [`CrashNote`] through the log
//! facility: the version, the platform and the source location of the panic, and nothing else.
//! The panic's message is never recorded or printed, because it can hold data (a value formatted
//! into an assertion, a path, text from a dependency). The location is a
//! [`std::panic::Location`], which only the compiler creates, so it cannot carry run-time data
//! either. Nothing is uploaded.
//!
//! Each composition root installs the hook once, at start, with its own sink and what it does
//! after writing the note (the CLI prints the note as its error and exits; the desktop and
//! browser apps leave the rest to the runtime).

use std::panic::PanicHookInfo;
use std::sync::Arc;

use firecraft_model::{Level, Record, SourceLocation, StaticText, text};

use crate::capability::PlatformKind;
use crate::log::{LogEntry, LogSink};
use crate::system::Clock;

/// What is recorded about a panic: exactly the version, the platform and where it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrashNote {
    /// The release version.
    pub version: StaticText,
    /// Desktop or web.
    pub platform: PlatformKind,
    /// Where the panic happened, when the runtime says so.
    pub location: Option<SourceLocation>,
}

impl CrashNote {
    /// The note of a panic at `location`.
    #[must_use]
    pub fn new(
        version: StaticText,
        platform: PlatformKind,
        location: Option<&std::panic::Location<'_>>,
    ) -> Self {
        Self {
            version,
            platform,
            location: location.map(SourceLocation::new),
        }
    }

    /// The note as a log record: `ERROR the program crashed version=… platform=… at=…`.
    #[must_use]
    pub fn to_record(&self) -> Record {
        let record = Record::new(Level::Error, text!("the program crashed"))
            .with_fact(text!("version"), self.version)
            .with_fact(text!("platform"), self.platform.text());
        match &self.location {
            Some(location) => record.with_location(location.clone()),
            None => record,
        }
    }
}

/// What a composition root does after the note has been written, such as printing it and
/// ending the process.
pub type AfterCrash = Box<dyn Fn(&CrashNote) + Send + Sync + 'static>;

/// Replaces the panic hook with one that writes a [`CrashNote`] to `sink`, stamped by `clock`,
/// and then calls `after`. The default hook, which prints the panic's message, no longer runs.
///
/// The sink and the clock must be `Send` and `Sync` on every target, because the hook is shared
/// by every thread; [`crate::RingBufferSink`] and the platforms' clocks are.
pub fn install_crash_hook(
    sink: Arc<dyn LogSink + Send + Sync>,
    clock: Arc<dyn Clock + Send + Sync>,
    version: StaticText,
    platform: PlatformKind,
    after: AfterCrash,
) {
    std::panic::set_hook(Box::new(move |info: &PanicHookInfo<'_>| {
        let note = CrashNote::new(version, platform, info.location());
        sink.write(LogEntry {
            time: clock.now_utc(),
            record: note.to_record(),
        });
        after(&note);
    }));
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{CrashNote, install_crash_hook};
    use crate::capability::PlatformKind;
    use crate::fakes::{FakeClock, FakeLogSink};
    use firecraft_model::{UtcTime, text};
    use firecraft_testkit::covers;

    #[test]
    fn a_panic_writes_a_note_with_the_version_platform_and_location_only() {
        covers!("SEC-043");
        let sink = FakeLogSink::new();
        let after = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&after);
        let previous = std::panic::take_hook();
        install_crash_hook(
            Arc::new(sink.clone()),
            Arc::new(FakeClock::new(UtcTime::EPOCH)),
            text!("1.2.3"),
            PlatformKind::Desktop,
            // Under `cargo test` another test's panic may reach this hook while it is
            // installed; only this file's panic is counted.
            Box::new(move |note: &CrashNote| {
                if note
                    .location
                    .as_ref()
                    .is_some_and(|at| at.file() == "crates/ports/src/crash.rs")
                {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
            }),
        );
        let secret = String::from("ya29.secret-token");
        let result = std::panic::catch_unwind(|| {
            std::panic::panic_any(format!("failed with {secret}"));
        });
        std::panic::set_hook(previous);
        assert!(result.is_err());
        assert_eq!(after.load(Ordering::SeqCst), 1);
        let lines: Vec<String> = sink
            .entries()
            .iter()
            .map(ToString::to_string)
            .filter(|line| line.contains("crates/ports/src/crash.rs"))
            .collect();
        let [line] = lines.as_slice() else {
            panic!("{lines:?}");
        };
        assert!(
            line.starts_with(
                "1970-01-01T00:00:00.000Z ERROR the program crashed version=1.2.3 \
                 platform=desktop at=crates/ports/src/crash.rs:"
            ),
            "{line}"
        );
        assert!(!line.contains("secret"), "{line}");
        assert!(!line.contains("failed"), "{line}");
    }
}
