//! When each connection's credential was last used, kept with the connection (SEC-009).
//!
//! A use is a request sent through the connection ([`super::join::Joined`]), a listing of its
//! projects, a connection test or the test that adding runs. The time of the last use is held in
//! memory at once, and written to the connection's record:
//!
//! - at once when the connection is added or tested: those commands write it themselves while
//!   they hold the store, through [`Uses::written`];
//! - otherwise at most once an hour per connection ([`WRITE_EVERY`]), on a task of its own, so
//!   that a request never waits for the store and the store is not written on every request. A
//!   write that fails is logged and changes nothing else: the request it came from has already
//!   gone on, and the next use an hour later tries again.
//!
//! The hour is counted from the last write, or from the time a record read from the store holds,
//! so that a restart does not write again sooner.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use firecraft_model::{Error, Level, Record, UtcTime, text};
use firecraft_ports::{Clock, Logger, Spawner};
use firecraft_store::records::RecordId;

use crate::local::{AsyncLock, Slot};

/// How often, at most, the last use of a connection is written to the store while it is used.
pub const WRITE_EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Copy, Debug, Default)]
struct Entry {
    /// The last use seen in this run.
    last: Option<UtcTime>,
    /// The last use written to the store, or read from it.
    written: Option<UtcTime>,
    /// A write is on its way.
    writing: bool,
}

/// The last uses of the connections, and the writes of them (see the module documentation).
#[derive(Default)]
pub(crate) struct Uses {
    entries: Mutex<BTreeMap<RecordId, Entry>>,
    /// Where the writes go and what runs them: set once the engine has its store slot.
    writer: Mutex<Option<Writer>>,
}

#[derive(Clone)]
struct Writer {
    slot: Arc<AsyncLock<Slot>>,
    spawner: Arc<dyn Spawner>,
    logger: Option<Logger>,
}

impl std::fmt::Debug for Uses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Uses").finish_non_exhaustive()
    }
}

/// `at` in the record's form: milliseconds since the epoch.
fn millis(at: UtcTime) -> i64 {
    at.millis_since_epoch()
}

/// Whether a use at `at` is due to be written, after the last write `written`.
fn due(written: Option<UtcTime>, at: UtcTime) -> bool {
    let every = i64::try_from(WRITE_EVERY.as_millis()).unwrap_or(i64::MAX);
    written.is_none_or(|written| millis(at).saturating_sub(millis(written)) >= every)
}

impl Uses {
    fn entries(&self) -> std::sync::MutexGuard<'_, BTreeMap<RecordId, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives the writes their store slot, their spawner and their logger.
    pub(crate) fn set_writer(
        &self,
        slot: Arc<AsyncLock<Slot>>,
        spawner: Arc<dyn Spawner>,
        logger: Option<Logger>,
    ) {
        *self.writer.lock().unwrap_or_else(PoisonError::into_inner) = Some(Writer {
            slot,
            spawner,
            logger,
        });
    }

    /// The connection `id` was read from the store with the last use `stored`.
    pub(crate) fn loaded(&self, id: &RecordId, stored: Option<UtcTime>) {
        let mut entries = self.entries();
        let entry = entries.entry(id.clone()).or_default();
        entry.written = later(entry.written, stored);
        entry.last = later(entry.last, stored);
    }

    /// The last use of `id` written to the store just now, by a command that holds it.
    pub(crate) fn written(&self, id: &RecordId, at: UtcTime) {
        let mut entries = self.entries();
        let entry = entries.entry(id.clone()).or_default();
        entry.written = later(entry.written, Some(at));
        entry.last = later(entry.last, Some(at));
    }

    /// The last use of `id` seen in this run or read from the store.
    pub(crate) fn last(&self, id: &RecordId) -> Option<UtcTime> {
        self.entries().get(id).and_then(|entry| entry.last)
    }

    /// Forgets `id`: the connection went, or its credential was replaced.
    pub(crate) fn forget(&self, id: &RecordId) {
        self.entries().remove(id);
    }

    /// `id` was used at `at`: held at once, and written on a task of its own when the last write
    /// is an hour old or more. Never waits for the store.
    pub(crate) fn used(self: &Arc<Self>, id: &RecordId, at: UtcTime) {
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        {
            let mut entries = self.entries();
            let entry = entries.entry(id.clone()).or_default();
            entry.last = later(entry.last, Some(at));
            if writer.is_none() || entry.writing || !due(entry.written, at) {
                return;
            }
            entry.writing = true;
            // Counted from this attempt, so that a store that refuses is tried once an hour.
            entry.written = Some(at);
        }
        let Some(writer) = writer else { return };
        let uses = Arc::clone(self);
        let task_id = id.clone();
        let task_writer = writer.clone();
        let task = Box::pin(async move {
            let result = write(&task_writer.slot, &task_id, at).await;
            uses.finished(&task_id);
            if let (Err(error), Some(logger)) = (result, &task_writer.logger) {
                log_failure(logger, &error);
            }
        });
        if let Err(error) = writer.spawner.spawn(task) {
            self.finished(id);
            if let Some(logger) = &writer.logger {
                log_failure(logger, &error);
            }
        }
    }

    fn finished(&self, id: &RecordId) {
        if let Some(entry) = self.entries().get_mut(id) {
            entry.writing = false;
        }
    }
}

/// What a connection's requests note their use in: [`Uses`], with the clock that dates it.
#[derive(Clone)]
pub(crate) struct UseNote {
    pub(crate) uses: Arc<Uses>,
    pub(crate) clock: Arc<dyn Clock>,
}

impl UseNote {
    /// The note of `net`'s connections.
    pub(crate) fn of(net: &super::Net) -> Self {
        Self {
            uses: Arc::clone(&net.uses),
            clock: Arc::clone(&net.clock),
        }
    }

    /// `id` sent a request now.
    pub(crate) fn note(&self, id: &RecordId) {
        self.uses.used(id, self.clock.now_utc());
    }
}

/// The later of two times, either of which may be missing.
pub(crate) fn later(a: Option<UtcTime>, b: Option<UtcTime>) -> Option<UtcTime> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if millis(b) > millis(a) { b } else { a }),
        (a, None) => a,
        (None, b) => b,
    }
}

fn log_failure(logger: &Logger, error: &Error) {
    logger.log(
        Record::new(Level::Warn, text!("last use not saved"))
            .with_code(error.code())
            .with_fact(text!("category"), error.category().text()),
    );
}

/// Writes `at` as the last use of the connection `id`, unless the record holds a later one or the
/// connection went.
async fn write(slot: &Arc<AsyncLock<Slot>>, id: &RecordId, at: UtcTime) -> Result<(), Error> {
    let mut slot = slot.lock().await;
    let Ok((store, keeper, book)) = slot.connections() else {
        // The store closed, or its connections were forgotten: nothing to write to.
        return Ok(());
    };
    let Some(entry) = book.entries.get_mut(id) else {
        return Ok(());
    };
    if entry
        .record
        .last_used
        .is_some_and(|stored| stored >= millis(at))
    {
        return Ok(());
    }
    let mut record = entry.record.clone();
    record.last_used = Some(millis(at));
    keeper.save(store, id, record.clone(), None).await?;
    entry.record = record;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::arithmetic_side_effects,
        clippy::unwrap_used,
        reason = "test code; the times are small and fixed"
    )]

    use firecraft_model::UtcTime;
    use firecraft_testkit::covers;

    use super::{WRITE_EVERY, due};

    #[test]
    fn a_use_is_due_an_hour_after_the_last_write() {
        covers!("SEC-009");
        let at = |millis: i64| UtcTime::from_millis_since_epoch(millis);
        let hour = i64::try_from(WRITE_EVERY.as_millis()).unwrap();
        assert!(due(None, at(0)));
        assert!(!due(Some(at(0)), at(hour - 1)));
        assert!(due(Some(at(0)), at(hour)));
        // A clock set back does not make a write due.
        assert!(!due(Some(at(hour)), at(0)));
    }
}
