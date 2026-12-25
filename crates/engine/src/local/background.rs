//! What the engine writes to the store on tasks of its own, which no request waits for: the
//! names a listing saw (UX-026, FS-001, FS-005), the runs of queries (FS-055) and the usage
//! history (PRD-051, PRD-052).
//!
//! - **Known names.** Each listing hands its names over, and one task writes them in one batch.
//!   A write that fails is logged, without the names, and fails nothing.
//! - **The query history.** Each run of a query is recorded by a task ([`Background::record_run`],
//!   FS-055). A write that fails is logged, without the query, and fails nothing.
//! - **The usage history.** Once the store is open for writing, a task takes the session meter's
//!   counts ([`Meter::take`]) at most once a minute, and at the end of each day in the time zone
//!   of `appearance.time_zone`, adds them to the day's record of each connection, service and
//!   resource, and saves the sums in one batch. [`crate::Engine::finish`] writes them when the
//!   program ends. At most [`MAX_DAY_PATHS`] distinct paths are kept per connection, database,
//!   service and day; the rest are counted together under "other paths". Counts not yet written
//!   are held here: a write that fails is logged and tried again a minute later, and a program
//!   that does not hold the store keeps them for the session only, which the history says.
//!
//! The day of a count is the day it is taken in. Counts taken before the settings were read wait
//! with their time, so that none is filed under the day of a zone the user did not choose:
//! "your system's time zone" follows the offset
//! the system's port reports ([`crate::Engine::set_time_format`]); where no port reports one, the
//! day is UTC's, as ARC-072 shows a time then. Time comes from the `Clock` port only.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use firecraft_model::{Error, Level, Record, UtcTime, text};
use firecraft_ports::{BoxFuture, Clock, LocalTimeFormat, Logger, Spawner, shared};
use firecraft_store::Found;
use firecraft_store::Store;
use firecraft_store::queries::{self, HistoryEntry, KnownName};
use firecraft_store::records::{Connections, RecordId};
use firecraft_store::usage::{self, Apart, Source as StoredSource, UsageCount, UsageDay};
use firecraft_store::workspace::Service as StoredService;

use super::queries::SessionQueries;
use super::{AsyncLock, Slot, StoreState};
use crate::commands::settings::COMMIT_FAILED;
use crate::firestore::ListingsOf;
use crate::meter::{self, Meter, PathKey, Taken};
use crate::recorded::Writing;
use crate::settings::{Settings, TimeZone};

/// How often, at most, the usage history is written while the program runs (PRD-051).
pub const USAGE_EVERY: Duration = Duration::from_secs(60);

/// The most distinct paths kept per connection, database, service and day (PRD-052).
pub const MAX_DAY_PATHS: usize = 1_000;

/// A day in milliseconds.
const DAY_MS: i64 = 86_400_000;

/// The most turns [`Background::settle`] gives the writes on their way before it goes on.
const SETTLE_TURNS: usize = 1_000;

/// The usage history's key: connection, service, resource and day.
type DayKey = (String, &'static str, String, String);

/// The counts taken and not yet written.
#[derive(Default)]
struct Usage {
    /// The counts taken whose day is not told yet, each with the time it was taken at: the time
    /// zone may not have been read from the settings.
    taken: Vec<(UtcTime, Taken)>,
    days: BTreeMap<DayKey, UsageDay>,
    /// The time zone the days are counted in, as the settings last read said.
    time_zone: TimeZone,
    /// This program does not hold the store: its counts are kept for the session only.
    session_only: bool,
}

/// The engine's writes on tasks of their own. Cheap to clone; clones share everything.
#[derive(Clone)]
pub(crate) struct Background {
    inner: Arc<Inner>,
}

struct Inner {
    /// Held weakly: the engine holds the slot, and no write of these keeps it.
    slot: Weak<AsyncLock<Slot>>,
    spawner: Arc<dyn Spawner>,
    clock: Arc<dyn Clock>,
    logger: Option<Logger>,
    meter: Arc<Meter>,
    /// How many writes are on their way.
    pending: Arc<AtomicUsize>,
    usage: Mutex<Usage>,
    started: AtomicBool,
    time_format: Mutex<Option<Arc<dyn LocalTimeFormat>>>,
}

/// Counts a write on its way for as long as it lives, also when its task is dropped unrun.
struct OnItsWay(Arc<AtomicUsize>);

impl OnItsWay {
    fn new(pending: &Arc<AtomicUsize>) -> Self {
        pending.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(pending))
    }
}

impl Drop for OnItsWay {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Background {
    pub(crate) fn new(
        slot: Weak<AsyncLock<Slot>>,
        spawner: Arc<dyn Spawner>,
        clock: Arc<dyn Clock>,
        logger: Option<Logger>,
        meter: Arc<Meter>,
    ) -> Self {
        Self {
            inner: shared(Inner {
                slot,
                spawner,
                clock,
                logger,
                meter,
                pending: Arc::new(AtomicUsize::new(0)),
                usage: Mutex::new(Usage::default()),
                started: AtomicBool::new(false),
                time_format: Mutex::new(None),
            }),
        }
    }

    fn usage(&self) -> MutexGuard<'_, Usage> {
        self.inner
            .usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn log(&self, message: firecraft_model::StaticText, error: &Error) {
        if let Some(logger) = &self.inner.logger {
            logger.log(
                Record::new(Level::Warn, message)
                    .with_code(error.code())
                    .with_fact(text!("category"), error.category().text()),
            );
        }
    }

    /// Where the system's time zone comes from (ARC-072).
    pub(crate) fn set_time_format(&self, port: Arc<dyn LocalTimeFormat>) {
        *self
            .inner
            .time_format
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(port);
    }

    /// The offset east of UTC, in minutes, of the days at `at`: the system's when the setting
    /// says so and its port reports one, UTC's otherwise (ARC-072).
    fn offset_at(&self, at: UtcTime, time_zone: TimeZone) -> i32 {
        match time_zone {
            TimeZone::Utc => 0,
            TimeZone::System => self
                .inner
                .time_format
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(|port| port.offset_minutes(at))
                .unwrap_or(0),
        }
    }

    /// The day `YYYY-MM-DD` of `at` in the time zone of the usage history.
    pub(crate) fn day_of(&self, at: UtcTime) -> String {
        self.days_before(at, 0)
    }

    /// The day that is `back` dates before the one of `at`. It counts dates, not times of 24
    /// hours: a day on which the clocks change has 23 or 25.
    pub(crate) fn days_before(&self, at: UtcTime, back: u32) -> String {
        let offset = self.offset_at(at, self.time_zone());
        let earlier = i64::from(back).saturating_mul(DAY_MS);
        date_at(at.millis_since_epoch().saturating_sub(earlier), offset)
    }

    /// The time zone the usage history counts its days in, as the settings last read said.
    pub(crate) fn time_zone(&self) -> TimeZone {
        self.usage().time_zone
    }

    /// Whether this program keeps its counts for the session only (PRD-051).
    pub(crate) fn session_only(&self) -> bool {
        self.usage().session_only
    }

    // ----- known names ---------------------------------------------------------------------

    /// Writes that `names` were seen by a listing `of` a connection and its project, in one batch,
    /// on a task of its own (UX-026), unless the connection is gone or reaches another project by
    /// then (CON-136, LOC-041). Nothing is
    /// written while the store is not open for writing; a write that fails is logged without the
    /// names and fails nothing.
    pub(crate) fn remember_names(&self, of: ListingsOf, names: Vec<KnownName>) {
        if names.is_empty() {
            return;
        }
        let background = self.clone();
        let on_its_way = OnItsWay::new(&self.inner.pending);
        let task: BoxFuture<'static, ()> = Box::pin(async move {
            let _on_its_way = on_its_way;
            let Some(slot) = background.inner.slot.upgrade() else {
                return;
            };
            let mut held = slot.lock().await;
            if !matches!(held.state, StoreState::Ready { .. }) {
                return;
            }
            let Ok(store) = held.store() else { return };
            let written = match store
                .get::<Connections>(&of.connection().record_key())
                .await
            {
                Ok(Found::Present(record)) if ListingsOf::of(&record) == of => {
                    queries::see_names(store, names).await
                }
                Ok(_) => return,
                Err(error) => Err(error),
            };
            if let Err(error) = written {
                background.log(text!("known names not saved"), &error);
            }
        });
        if let Err(error) = self.inner.spawner.spawn(task) {
            self.log(text!("known names not saved"), &error);
        }
    }

    // ----- the query history ---------------------------------------------------------------

    /// Records `run` in the query history (FS-055) on a task of its own, or, given `session`,
    /// for the session only (SEC-079). A run of a connection removed meanwhile leaves nothing
    /// (CON-136), and nothing is written while the store is not open for writing; a write that
    /// fails is logged without the query and fails nothing. `writing` is told the number of the
    /// entry in the store, and says that there is none however else this ends: one that is kept
    /// for the session only is another entry's number in the store.
    pub(crate) fn record_run(
        &self,
        session: Option<SessionQueries>,
        run: HistoryEntry,
        mut writing: Option<Writing>,
    ) {
        let background = self.clone();
        let on_its_way = OnItsWay::new(&self.inner.pending);
        let task: BoxFuture<'static, ()> = Box::pin(async move {
            let _on_its_way = on_its_way;
            let Some(slot) = background.inner.slot.upgrade() else {
                return;
            };
            let mut held = slot.lock().await;
            if session.is_none() && !matches!(held.state, StoreState::Ready { .. }) {
                return;
            }
            let Ok(store) = held.store() else { return };
            let recorded = record(store, session.as_ref(), run).await;
            // Whoever is told may ask for the store at once.
            drop(held);
            match recorded {
                Ok(Some(number)) => {
                    if let Some(writing) = &mut writing {
                        writing.became(number);
                    }
                }
                Ok(None) => {}
                Err(error) => background.log(text!("query run not recorded"), &error),
            }
            drop(writing);
        });
        if let Err(error) = self.inner.spawner.spawn(task) {
            self.log(text!("query run not recorded"), &error);
        }
    }

    // ----- the usage history ---------------------------------------------------------------

    /// Starts the usage history's writer, once: a write at most once a minute and at the end of
    /// each day (PRD-051). The task ends once the engine is gone.
    pub(crate) fn start(&self) {
        if self.inner.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let background = self.clone();
        let task: BoxFuture<'static, ()> = Box::pin(async move {
            loop {
                if background.inner.slot.upgrade().is_none() {
                    return;
                }
                let now = background.inner.clock.now_utc();
                let wait = background.next_wait(now);
                // The counts taken on waking are of the time the wait was planned to end at: a
                // wake that comes late, after the day's end, still gives them to that day.
                background.inner.clock.sleep(wait).await;
                background
                    .write_usage_of(Some(now.saturating_add(wait)))
                    .await;
            }
        });
        if self.inner.spawner.spawn(task).is_err() {
            self.inner.started.store(false, Ordering::SeqCst);
        }
    }

    /// How long the writer sleeps from `now`: a minute, or less to the last millisecond of the
    /// day, so that a day's counts are taken before it ends.
    fn next_wait(&self, now: UtcTime) -> Duration {
        let millis = now.millis_since_epoch();
        let offset = i64::from(self.offset_at(now, self.time_zone())).saturating_mul(60_000);
        let local = millis.saturating_add(offset);
        let into_day = local.rem_euclid(DAY_MS);
        let to_last_millisecond = DAY_MS.saturating_sub(into_day).saturating_sub(1);
        let every = i64::try_from(USAGE_EVERY.as_millis()).unwrap_or(i64::MAX);
        let wait = if to_last_millisecond > 0 && to_last_millisecond < every {
            to_last_millisecond
        } else {
            every
        };
        Duration::from_millis(u64::try_from(wait).unwrap_or(0))
    }

    /// Takes the meter's counts, as taken at `at`. Their day is told by [`Background::file`].
    fn collect(&self, at: UtcTime) {
        let taken = self.inner.meter.take();
        self.usage()
            .taken
            .extend(taken.into_iter().map(|counted| (at, counted)));
    }

    /// Adds every count taken to its day in the time zone of the usage history: once the settings
    /// were read, or could not be.
    fn file(&self) {
        let taken = std::mem::take(&mut self.usage().taken);
        for (at, counted) in taken {
            let day = self.day_of(at);
            add_taken(&mut self.usage().days, &day, counted);
        }
    }

    /// Counts the days in the time zone of `settings` from here. While the settings cannot be
    /// read, the days go on in the time zone last read.
    pub(crate) fn follow_time_zone(&self, settings: &Settings, unreadable: bool) {
        if !unreadable {
            self.usage().time_zone = settings.time_zone;
        }
    }

    /// The days counted and not yet written, of `connection` or of every connection, in the time
    /// zone last read. Whoever adds them to what is saved holds the store meanwhile, since a
    /// write moves them from here to there while it holds the store.
    pub(crate) fn unwritten(&self, connection: Option<&str>) -> Vec<UsageDay> {
        self.collect(self.inner.clock.now_utc());
        self.file();
        self.usage()
            .days
            .values()
            .filter(|day| connection.is_none_or(|id| day.connection_id.as_str() == id))
            .cloned()
            .collect()
    }

    /// Forgets the counts of `connection` not yet written: it was removed (CON-136).
    pub(crate) fn forget_usage(&self, connection: &RecordId) {
        self.collect(self.inner.clock.now_utc());
        let mut usage = self.usage();
        usage.days.retain(|key, _| key.0 != connection.as_str());
        usage
            .taken
            .retain(|(_, counted)| counted.connection != connection.as_str());
    }

    /// Forgets every count not yet written: the history was cleared.
    pub(crate) fn clear_usage(&self) {
        self.collect(self.inner.clock.now_utc());
        let mut usage = self.usage();
        usage.days.clear();
        usage.taken.clear();
    }

    /// Writes the counts taken to the usage history, in one batch, holding the store for that
    /// batch only. While the store is not open for writing nothing is written: a program that
    /// does not hold it keeps its counts for the session only. A write that fails is logged and
    /// its counts are kept for the next.
    pub(crate) async fn write_usage(&self) {
        self.write_usage_of(None).await;
    }

    /// [`Background::write_usage`], the counts taken now counted as taken at `at`, when given.
    async fn write_usage_of(&self, at: Option<UtcTime>) {
        self.collect(at.unwrap_or_else(|| self.inner.clock.now_utc()));
        let Some(slot) = self.inner.slot.upgrade() else {
            return;
        };
        let mut held = slot.lock().await;
        // Not opened yet: a later write may find it open.
        if matches!(held.state, StoreState::Closed | StoreState::Opening) {
            return;
        }
        let ready = matches!(held.state, StoreState::Ready { .. });
        // The time zone before the days are told.
        if let Ok(store) = held.store()
            && let Ok((settings, unreadable)) = crate::commands::settings::load(store).await
        {
            self.follow_time_zone(&settings, unreadable);
        }
        self.file();
        if !ready {
            self.usage().session_only = true;
            return;
        }
        // The store may have been held elsewhere for a while, and taken back.
        self.usage().session_only = false;
        let Ok(store) = held.store() else { return };
        let mut days = std::mem::take(&mut self.usage().days);
        if days.is_empty() {
            return;
        }
        let mut failed = None;
        match missing(store, days.values().map(|day| &day.connection_id)).await {
            Ok(gone) => days.retain(|_, day| !gone.contains(&day.connection_id)),
            Err(error) => failed = Some(error),
        }
        let mut sums = Vec::with_capacity(days.len());
        for day in days.values() {
            if failed.is_some() {
                break;
            }
            match usage::usage_day(store, day).await {
                Ok(stored) => {
                    let mut sum = stored.unwrap_or_else(|| UsageDay {
                        counts: Vec::new(),
                        ..day.clone()
                    });
                    for count in &day.counts {
                        add_count(&mut sum, count.clone());
                    }
                    sums.push(sum);
                }
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        let result = match failed {
            Some(error) => Err(error),
            None => match usage::save_days(store, sums.clone()).await {
                // The changes may have reached the disk all the same: counts that are saved are
                // not added again (PRD-051).
                Err(error)
                    if error.code().as_str() == COMMIT_FAILED && are_saved(store, &sums).await =>
                {
                    Ok(())
                }
                other => other,
            },
        };
        // Held until the counts of a failed write are back: whoever holds the store next finds
        // each count either saved or not yet written.
        if let Err(error) = result {
            self.log(text!("usage history not saved"), &error);
            let mut usage = self.usage();
            for (key, day) in days {
                match usage.days.get_mut(&key) {
                    Some(newer) => {
                        for count in day.counts {
                            add_count(newer, count);
                        }
                    }
                    None => {
                        usage.days.insert(key, day);
                    }
                }
            }
        }
        drop(held);
    }

    /// Lets the writes on their way end, then writes the usage history: what the program does
    /// as it ends (PRD-051).
    pub(crate) async fn settle(&self) {
        for _ in 0..SETTLE_TURNS {
            if self.inner.pending.load(Ordering::SeqCst) == 0 {
                break;
            }
            self.inner.spawner.yield_now().await;
        }
        self.write_usage().await;
    }
}

/// Whether the store holds each of `days` as it is. One that cannot be read is not known to be
/// saved.
async fn are_saved(store: &Store, days: &[UsageDay]) -> bool {
    for day in days {
        if !matches!(usage::usage_day(store, day).await, Ok(Some(saved)) if saved == *day) {
            return false;
        }
    }
    true
}

/// The connections among `named` that the store no longer holds: a request that ended after its
/// connection was removed leaves nothing saved for it (CON-136).
async fn missing<'a>(
    store: &Store,
    named: impl Iterator<Item = &'a RecordId>,
) -> Result<BTreeSet<RecordId>, Error> {
    let named: BTreeSet<&RecordId> = named.collect();
    let mut gone = BTreeSet::new();
    for id in named {
        if matches!(
            store.get::<Connections>(&id.record_key()).await?,
            Found::Missing
        ) {
            gone.insert(id.clone());
        }
    }
    Ok(gone)
}

/// Records `run` in `store`, or in `session`, unless its connection is gone. The number of its
/// entry in the store, when it has one.
async fn record(
    store: &mut Store,
    session: Option<&SessionQueries>,
    run: HistoryEntry,
) -> Result<Option<u64>, Error> {
    if !missing(store, std::iter::once(&run.connection_id))
        .await?
        .is_empty()
    {
        return Ok(None);
    }
    let Some(session) = session else {
        return queries::record_run(store, run).await.map(Some);
    };
    let (settings, _) = crate::commands::settings::load(store).await?;
    let kept = settings.data.policy(settings.time_zone).query_history_items;
    session.record(run, usize::try_from(kept).unwrap_or(usize::MAX));
    Ok(None)
}

/// The date `YYYY-MM-DD` of `millis` in a time zone `offset_minutes` east of UTC.
pub(crate) fn date_at(millis: i64, offset_minutes: i32) -> String {
    let shifted = millis.saturating_add(i64::from(offset_minutes).saturating_mul(60_000));
    UtcTime::from_millis_since_epoch(shifted)
        .to_civil()
        .date()
        .to_string()
}

const fn stored_source(source: meter::Source) -> StoredSource {
    match source {
        meter::Source::Interactive => StoredSource::Interactive,
        meter::Source::Job => StoredSource::Job,
        meter::Source::Automation => StoredSource::Script,
    }
}

const fn stored_service(service: meter::Service) -> StoredService {
    match service {
        meter::Service::Firestore => StoredService::Firestore,
    }
}

/// Adds the counts `counted`, taken on `day`, to `days`.
fn add_taken(days: &mut BTreeMap<DayKey, UsageDay>, day: &str, counted: Taken) {
    let Some(connection_id) = RecordId::parse(&counted.connection) else {
        return;
    };
    let service = stored_service(counted.service);
    let key = (
        counted.connection.clone(),
        service.as_str(),
        counted.database.clone(),
        day.to_owned(),
    );
    let record = days.entry(key).or_insert_with(|| UsageDay {
        connection_id,
        service,
        resource: counted.database.clone(),
        day: day.to_owned(),
        counts: Vec::new(),
    });
    let figures = counted.figures;
    let group = matches!(counted.path, PathKey::Group(_));
    add_count(
        record,
        UsageCount {
            source: stored_source(counted.source),
            path: match counted.path {
                // A request that named no path is counted at the database's root.
                PathKey::None => Some(String::new()),
                // A collection group is kept under its collection ID, marked as one (PRD-052).
                PathKey::Path(path) | PathKey::Group(path) => Some(path),
                PathKey::Other => None,
            },
            group,
            emulator: counted.emulator,
            // What FireCraft estimates Google bills is counted with what it knows (FS-142): the
            // history keeps one figure of reads, and how much of it is an estimate.
            reads: figures.exact.reads.saturating_add(figures.estimated.reads),
            writes: figures.exact.writes,
            deletes: figures.exact.deletes,
            bytes: 0,
            apart: Apart {
                estimated_reads: figures.estimated.reads,
                at_least: figures.at_least,
                failed: figures.exact.failed,
                unknown: figures.exact.unknown,
            },
        },
    );
}

/// Whether two counts are of the same path: a collection group is not the root collection of
/// the same ID (PRD-052).
fn same_path(a: &UsageCount, b: &UsageCount) -> bool {
    a.path == b.path && a.group == b.group
}

/// Adds `count` to the day's record: to its own source, path and label, or, when the day already holds
/// [`MAX_DAY_PATHS`] other paths, to its source's "other paths" (PRD-052).
pub(crate) fn add_count(day: &mut UsageDay, mut count: UsageCount) {
    if count.path.is_some() && !day.counts.iter().any(|kept| same_path(kept, &count)) {
        let paths: BTreeSet<(&String, bool)> = day
            .counts
            .iter()
            .filter_map(|kept| kept.path.as_ref().map(|path| (path, kept.group)))
            .collect();
        if paths.len() >= MAX_DAY_PATHS {
            count.path = None;
            count.group = false;
        }
    }
    match day.counts.iter_mut().find(|kept| {
        kept.source == count.source && kept.emulator == count.emulator && same_path(kept, &count)
    }) {
        Some(kept) => {
            kept.reads = kept.reads.saturating_add(count.reads);
            kept.writes = kept.writes.saturating_add(count.writes);
            kept.deletes = kept.deletes.saturating_add(count.deletes);
            kept.bytes = kept.bytes.saturating_add(count.bytes);
            kept.apart.add(&count.apart);
        }
        None => day.counts.push(count),
    }
}
