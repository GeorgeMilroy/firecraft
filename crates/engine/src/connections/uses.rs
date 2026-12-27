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
//!
//! A use is of the credential its request was sent with. A request can be answered after its
//! connection was given another credential, or was replaced by one that has none and never used
//! any (LOC-041): its use is then dropped, in memory and before the write, since the record would
//! say of the new credential what was true of the old one (CON-101). [`Uses::now`] gives what a
//! request is told apart by, and [`Uses::forget`] ends it. What replaces a credential does
//! so with [`Net::replace`](super::Net::replace), which changes the token driver's source first and
//! calls [`Uses::forget`] then, so that no request goes with the old source as a use of the new one.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use firecraft_model::{Error, Level, Record, UtcTime, text};
use firecraft_ports::{Clock, Logger, Spawner};
use firecraft_store::records::RecordId;

use crate::local::{AsyncLock, Slot};

/// How often, at most, the last use of a connection is written to the store while it is used.
pub const WRITE_EVERY: Duration = Duration::from_secs(60 * 60);

/// The credential that a connection has at a time, as its uses are told apart by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Credential(u64);

#[derive(Clone, Copy, Debug)]
struct Entry {
    /// Which credential the uses are of.
    credential: Credential,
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
    /// The number of the next [`Credential`]: none is given twice in a run.
    next: AtomicU64,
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

    /// Changes the entry of `id`, which is made when there is none.
    fn with<T>(&self, id: &RecordId, change: impl FnOnce(&mut Entry) -> T) -> T {
        let mut entries = self.entries();
        change(entries.entry(id.clone()).or_insert_with(|| Entry {
            credential: Credential(self.next.fetch_add(1, Ordering::Relaxed)),
            last: None,
            written: None,
            writing: false,
        }))
    }

    /// The credential that `id` has now, for a request that is about to be sent.
    pub(crate) fn now(&self, id: &RecordId) -> Credential {
        self.with(id, |entry| entry.credential)
    }

    /// Whether `id` still has `credential`.
    pub(crate) fn is(&self, id: &RecordId, credential: Credential) -> bool {
        let entries = self.entries();
        entries
            .get(id)
            .is_some_and(|entry| entry.credential == credential)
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
        self.with(id, |entry| {
            entry.written = later(entry.written, stored);
            entry.last = later(entry.last, stored);
        });
    }

    /// The last use of `id` written to the store just now, by a command that holds it.
    pub(crate) fn written(&self, id: &RecordId, at: UtcTime) {
        self.with(id, |entry| {
            entry.written = later(entry.written, Some(at));
            entry.last = later(entry.last, Some(at));
        });
    }

    /// The last use of `id` seen in this run or read from the store.
    pub(crate) fn last(&self, id: &RecordId) -> Option<UtcTime> {
        self.entries().get(id).and_then(|entry| entry.last)
    }

    /// Forgets `id`: the connection went, or its credential was replaced. A use of the credential
    /// it had that is told later is dropped.
    pub(crate) fn forget(&self, id: &RecordId) {
        self.entries().remove(id);
    }

    /// `id` was used at `at` with `credential`: held at once, and written on a task of its own when
    /// the last write is an hour old or more; dropped when it has another by now. Never waits for
    /// the store.
    pub(crate) fn used(self: &Arc<Self>, id: &RecordId, credential: Credential, at: UtcTime) {
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        {
            let mut entries = self.entries();
            let Some(entry) = entries
                .get_mut(id)
                .filter(|entry| entry.credential == credential)
            else {
                return;
            };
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
            let result = write(&uses, &task_writer.slot, &task_id, credential, at).await;
            uses.finished(&task_id, credential);
            if let (Err(error), Some(logger)) = (result, &task_writer.logger) {
                log_failure(logger, &error);
            }
        });
        if let Err(error) = writer.spawner.spawn(task) {
            self.finished(id, credential);
            if let Some(logger) = &writer.logger {
                log_failure(logger, &error);
            }
        }
    }

    fn finished(&self, id: &RecordId, credential: Credential) {
        let mut entries = self.entries();
        let entry = entries.get_mut(id);
        if let Some(entry) = entry.filter(|entry| entry.credential == credential) {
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

    /// `id` was answered now a request that it sent with `credential`.
    pub(crate) fn note(&self, id: &RecordId, credential: Credential) {
        self.uses.used(id, credential, self.clock.now_utc());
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

/// Writes `at` as the last use of the connection `id`, unless the record holds a later one, or the
/// connection went or has no longer the `credential` that was used. A credential is replaced only
/// by who holds the slot, so it stays the same until the write has ended.
async fn write(
    uses: &Uses,
    slot: &Arc<AsyncLock<Slot>>,
    id: &RecordId,
    credential: Credential,
    at: UtcTime,
) -> Result<(), Error> {
    let mut slot = slot.lock().await;
    if !uses.is(id, credential) {
        return Ok(());
    }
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

    use std::sync::Arc;

    use firecraft_model::UtcTime;
    use firecraft_store::records::RecordId;
    use firecraft_testkit::covers;

    use super::{Uses, WRITE_EVERY, due};

    #[test]
    fn a_use_of_the_credential_before_is_none_of_the_next_one() {
        covers!("SEC-009");
        let at = |millis: i64| Some(UtcTime::from_millis_since_epoch(millis));
        let uses = Arc::new(Uses::default());
        let id = RecordId::parse("33333333-0000-4000-8000-000000000001").unwrap();
        let before = uses.now(&id);
        uses.used(&id, before, at(1).unwrap());
        assert_eq!(uses.last(&id), at(1));
        uses.forget(&id);
        let next = uses.now(&id);
        uses.used(&id, before, at(3).unwrap());
        assert_eq!(uses.last(&id), None);
        uses.used(&id, next, at(2).unwrap());
        uses.used(&id, before, at(3).unwrap());
        assert_eq!(uses.last(&id), at(2));
    }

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
