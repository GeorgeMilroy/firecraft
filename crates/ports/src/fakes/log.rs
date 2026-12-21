//! A log sink that keeps every entry for the test to inspect.

use std::sync::{Arc, Mutex};

use firecraft_model::{Error, Record};

use super::lock;
use crate::BoxFuture;
use crate::log::{LogEntry, LogSink};

/// A [`LogSink`] that keeps every entry, unbounded, in order. Clones share the entries.
#[derive(Clone, Debug, Default)]
pub struct FakeLogSink {
    entries: Arc<Mutex<Vec<LogEntry>>>,
    /// The failure of the next `erase`, if one is queued.
    refuse: Arc<Mutex<Option<Error>>>,
}

impl FakeLogSink {
    /// A sink with no entries.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Every entry written, in order.
    #[must_use]
    pub fn entries(&self) -> Vec<LogEntry> {
        lock(&self.entries).clone()
    }

    /// The records of every entry, in order, without their times.
    #[must_use]
    pub fn records(&self) -> Vec<Record> {
        lock(&self.entries)
            .iter()
            .map(|entry| entry.record.clone())
            .collect()
    }

    /// Forgets every entry.
    pub fn clear(&self) {
        lock(&self.entries).clear();
    }

    /// Makes the next `erase` fail with `error` and keep every entry, as a log folder that
    /// cannot be emptied would.
    pub fn refuse_next_erase(&self, error: Error) {
        *lock(&self.refuse) = Some(error);
    }
}

impl LogSink for FakeLogSink {
    fn write(&self, entry: LogEntry) {
        lock(&self.entries).push(entry);
    }

    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        let result = match lock(&self.refuse).take() {
            Some(error) => Err(error),
            None => {
                self.clear();
                Ok(())
            }
        };
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests {
    use super::FakeLogSink;
    use crate::log::{LogEntry, LogSink};
    use firecraft_model::{Level, Record, UtcTime, text};
    use firecraft_testkit::covers;

    #[test]
    fn the_fake_keeps_every_entry_and_clones_share_them() {
        covers!("ARC-020");
        let sink = FakeLogSink::new();
        let shared = sink.clone();
        for message in [text!("a"), text!("b")] {
            shared.write(LogEntry {
                time: UtcTime::EPOCH,
                record: Record::new(Level::Info, message),
            });
        }
        let messages: Vec<_> = sink.records().iter().map(Record::message).collect();
        assert_eq!(messages, ["a", "b"]);
        assert_eq!(sink.entries().len(), 2);
        sink.clear();
        assert!(shared.entries().is_empty());
    }
}
