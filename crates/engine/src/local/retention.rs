//! Retention as the engine runs it (LOC-032, LOC-033): a pass when the store opens for writing,
//! one a day while the program runs, through the `Clock` port's timer, and one after a change
//! of the settings of saved data (LOC-044). A pass runs on a task of its own and holds the store
//! for one batch at a time, so that a request waits at most for one batch, never for the pass.
//! What the last pass that removed something removed is kept for `data.summary` and the
//! interface (LOC-033, LOC-073), with when the last pass of all ended and what stopped it.
//!
//! **A pass deletes only by what the user chose.** The settings are read again before each batch.
//! While they cannot be read, are of a newer version, or hold a value for saved data that does
//! not fit its setting, the defaults are shown in their place but nothing is deleted by them, in
//! any family and for any reason; the report says so with [`SETTINGS_UNREADABLE`].
//!
//! On the web below the root of the origin a pass follows the limits of SEC-079. Where the app
//! runs is told to the engine by the program ([`crate::Engine::set_place`]); until then a
//! program whose store is fenced by an epoch (the web) counts as below the root, and deletes
//! only what SEC-079 allows there.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use firecraft_model::{Category, Error, ErrorCode, FactValue, StaticText, error_code, text};
use firecraft_ports::{BoxFuture, Clock, Spawner};
use firecraft_store::errors::{FAMILY_NEEDS_MIGRATION, FAMILY_REFUSED};
use firecraft_store::retention::{self, Pass, Place, Policy, Reason, Report};
use firecraft_store::{Fencing, Store};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use super::{AsyncLock, Changes, Slot, StoreState};
use crate::Engine;
use crate::invocation::Notify;
use crate::settings::Settings;

/// How long the engine waits between two passes while it runs: a day (LOC-032).
pub const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// The settings of saved data cannot be read, are of a newer version, or hold a value that does
/// not fit: retention deletes nothing until they are readable or the user resets, clears or
/// changes them (LOC-015, LOC-032).
pub const SETTINGS_UNREADABLE: ErrorCode = error_code!("retention.settings_unreadable");

/// How many records of one family were removed for one reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemovedRecords {
    /// The family's identifier.
    pub family: &'static str,
    /// `age`, `items`, `activity_size` or `size_limit`.
    pub reason: &'static str,
    /// How many records.
    pub records: u64,
}

/// What a retention pass removed and why (LOC-033, LOC-073), or what a change of a setting
/// would remove (LOC-044).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RetentionReport {
    /// When the pass that removed these records ended, in milliseconds since the Unix epoch;
    /// for a preview, when it was made. While no pass has removed any, when the last one ended.
    pub at: i64,
    /// When the last pass ended. A pass that removes nothing leaves what an earlier one removed
    /// in the report, and gives only this, `waits_for_root`, `still_full`, `skipped` and `failed`.
    pub last_pass: i64,
    /// The records removed, by family and reason.
    pub removed: Vec<RemovedRecords>,
    /// How many activity entries were marked "expired" because their snapshots were removed
    /// (JOB-139).
    pub marked: u64,
    /// Whether the copy kept before a migration was deleted too (LOC-073).
    pub copy_removed: bool,
    /// Below the root of the origin: nothing was deleted, because a copy kept before a
    /// migration exists; clean-up waits for the app at the root (SEC-079).
    pub waits_for_root: bool,
    /// Whether the store was still at or above 80% of `store.size_limit_mib` at the end,
    /// because nothing more could be removed (LOC-033).
    pub still_full: bool,
    /// The families of which the last pass deleted nothing, whatever their age and size, because
    /// they, or the family that is cleaned with them, are refused or wait for their migration
    /// (LOC-021, LOC-023).
    pub skipped: Vec<&'static str>,
    /// The code of the error that stopped the last pass, such as `store.premigration.not_removed`:
    /// what it would have deleted in that batch is still there, and the next pass tries again.
    /// `retention.settings_unreadable` while the settings of saved data are not known.
    pub failed: Option<&'static str>,
}

const fn reason(reason: Reason) -> &'static str {
    match reason {
        Reason::Age => "age",
        Reason::Items => "items",
        Reason::ActivitySize => "activity_size",
        Reason::SizeLimit => "size_limit",
    }
}

impl RetentionReport {
    fn of(report: &Report, at: i64, failed: Option<&Error>) -> Self {
        Self {
            at,
            last_pass: at,
            removed: report
                .removed
                .iter()
                .map(|removal| RemovedRecords {
                    family: removal.family,
                    reason: reason(removal.reason),
                    records: removal.records,
                })
                .collect(),
            marked: report.marked,
            copy_removed: report.copy_removed,
            waits_for_root: report.waits_for_root,
            still_full: report.still_full,
            skipped: report.skipped.clone(),
            failed: failed.map(|error| error.code().as_str()),
        }
    }

    /// Whether nothing was, or would be, removed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.marked == 0
    }

    /// The report once a pass ended with `self`, after the report `before`: a pass that removed
    /// nothing keeps what the one before it removed, and when.
    fn after(self, before: Option<Self>) -> Self {
        match before {
            Some(before) if self.is_empty() && !before.is_empty() => Self {
                at: before.at,
                removed: before.removed,
                marked: before.marked,
                copy_removed: before.copy_removed,
                ..self
            },
            _ => self,
        }
    }

    /// The families it leaves out, as facts of a confirmation: `leaves_<family>`.
    pub(crate) fn left_facts(&self) -> impl Iterator<Item = (StaticText, FactValue)> + '_ {
        self.skipped.iter().map(|family| {
            let name = match *family {
                "query_history" => text!("leaves_query_history"),
                "known_names" => text!("leaves_known_names"),
                "activity" => text!("leaves_activity"),
                "undo_snapshots" => text!("leaves_undo_snapshots"),
                "usage_history" => text!("leaves_usage_history"),
                _ => text!("leaves_other"),
            };
            (name, true.into())
        })
    }

    /// What it removes, as facts of a confirmation (LOC-044): `deletes_<family>` with how many
    /// records, whatever the reason, undo snapshots included.
    pub(crate) fn facts(&self) -> Vec<(StaticText, FactValue)> {
        let mut facts: Vec<(StaticText, u64)> = Vec::new();
        for removal in &self.removed {
            let name = match removal.family {
                "query_history" => text!("deletes_query_history"),
                "known_names" => text!("deletes_known_names"),
                "activity" => text!("deletes_activity"),
                "undo_snapshots" => text!("deletes_undo_snapshots"),
                "usage_history" => text!("deletes_usage_history"),
                _ => text!("deletes_other"),
            };
            match facts.iter_mut().find(|(known, _)| *known == name) {
                Some((_, records)) => *records = records.saturating_add(removal.records),
                None => facts.push((name, removal.records)),
            }
        }
        facts
            .into_iter()
            .map(|(name, records)| (name, records.into()))
            .collect()
    }
}

/// What a pass follows under the stored settings.
///
/// # Errors
///
/// [`SETTINGS_UNREADABLE`] when what the user chose is not known, the fact `cause` with why;
/// the store's error.
async fn stored_policy(store: &Store) -> Result<Policy, Error> {
    let unknown = |cause: StaticText| {
        Error::new(Category::Conflict, SETTINGS_UNREADABLE).with_fact(text!("cause"), cause)
    };
    match crate::commands::settings::load(store).await {
        Ok((_, true)) => Err(unknown(text!("unreadable"))),
        Ok((settings, false)) if settings.unfit_data().is_some() => {
            Err(unknown(text!("value_does_not_fit")))
        }
        Ok((settings, false)) => Ok(settings.data.policy(settings.time_zone)),
        Err(error) if [FAMILY_REFUSED, FAMILY_NEEDS_MIGRATION].contains(&error.code()) => {
            Err(unknown(text!("refused")))
        }
        Err(error) => Err(error),
    }
}

/// The engine's retention: where the app runs, the report kept, and whether the daily pass runs.
pub(crate) struct Retention {
    place: Mutex<Place>,
    last: Mutex<Option<RetentionReport>>,
    started: AtomicBool,
}

impl Retention {
    /// Retention for a store fenced by `fencing`: the web counts as below the root of its origin
    /// until the program says otherwise (SEC-079).
    pub(crate) fn new(fencing: Option<Fencing>) -> Self {
        let place = match fencing {
            Some(Fencing::Epoch) => Place::BelowRoot,
            _ => Place::Root,
        };
        Self {
            place: Mutex::new(place),
            last: Mutex::new(None),
            started: AtomicBool::new(false),
        }
    }

    pub(crate) fn place(&self) -> Place {
        *self.place.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn last(&self) -> Option<RetentionReport> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn keep(&self, report: RetentionReport) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        *last = Some(report.after(last.take()));
    }

    /// Forgets the report: everything was erased.
    pub(crate) fn forget(&self) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// What a pass's task needs: the slot, the retention state, the clock and spawner, and how to
/// tell the interface.
#[derive(Clone)]
pub(crate) struct Runner {
    /// Held weakly: the engine holds the slot, and a task of retention never keeps it.
    pub(crate) slot: Weak<AsyncLock<Slot>>,
    pub(crate) retention: Arc<Retention>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) spawner: Arc<dyn Spawner>,
    pub(crate) changes: Arc<Mutex<Changes>>,
    pub(crate) notify: Option<Arc<dyn Notify>>,
}

impl Runner {
    /// Starts the daily pass, once: a pass now, then one a day (LOC-032). The task holds the
    /// store only while a pass runs, and ends once the engine is gone, so that the instance lock
    /// goes with the engine.
    pub(crate) fn start(&self) {
        if self.retention.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let runner = self.clone();
        let slot = self.slot.clone();
        let task: BoxFuture<'static, ()> = Box::pin(async move {
            loop {
                let Some(held) = slot.upgrade() else { return };
                runner.pass_on(&held).await;
                drop(held);
                runner.clock.sleep(EVERY).await;
            }
        });
        if self.spawner.spawn(task).is_err() {
            self.retention.started.store(false, Ordering::SeqCst);
        }
    }

    /// Runs one pass now, on a task of its own: after a change of the settings of saved data
    /// (LOC-044). A spawner that refuses leaves it to the daily pass.
    pub(crate) fn now(&self) {
        let runner = self.clone();
        let slot = self.slot.clone();
        let _ = self.spawner.spawn(Box::pin(async move {
            if let Some(held) = slot.upgrade() {
                runner.pass_on(&held).await;
            }
        }));
    }

    /// One pass: each batch is planned and committed holding the store for that batch only,
    /// under the settings as they are then. The lock is fair, so whoever waits for the store has
    /// it before the next batch. A store that is not open for writing is left alone.
    async fn pass_on(&self, slot_lock: &Arc<AsyncLock<Slot>>) {
        let mut making: Option<Pass> = None;
        let mut failed = None;
        loop {
            let mut slot = slot_lock.lock().await;
            if !matches!(slot.state, StoreState::Ready { .. }) {
                break;
            }
            let Ok(store) = slot.store() else { break };
            let policy = match stored_policy(store).await {
                Ok(policy) => policy,
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            };
            let pass = making.get_or_insert_with(|| Pass::new(policy, self.retention.place()));
            pass.follow(policy);
            match pass.step(store, self.clock.now_utc()).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        if making.is_none() && failed.is_none() {
            // The store was not open for writing: no pass was made.
            return;
        }
        let at = self.clock.now_utc().millis_since_epoch();
        let nothing = Report::default();
        let report = RetentionReport::of(
            making.as_ref().map_or(&nothing, Pass::report),
            at,
            failed.as_ref(),
        );
        let tell = !report.is_empty() || failed.is_some();
        self.retention.keep(report);
        // The interface tells the user what was removed and why, or why nothing is (LOC-033).
        self.changes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retention = true;
        if tell && let Some(notify) = &self.notify {
            notify.notify();
        }
    }
}

/// What a pass under `settings` would remove from `store` at `place` now: what a change of the
/// settings of saved data says beforehand (LOC-044).
///
/// # Errors
///
/// The store's error.
pub(crate) async fn preview(
    store: &Store,
    settings: &Settings,
    place: Place,
    clock: &dyn Clock,
) -> Result<RetentionReport, Error> {
    let now = clock.now_utc();
    if settings.unfit_data().is_some() {
        // Another setting of saved data still holds a value that does not fit: no pass runs.
        let error = Error::new(Category::Conflict, SETTINGS_UNREADABLE);
        let nothing = Report::default();
        return Ok(RetentionReport::of(
            &nothing,
            now.millis_since_epoch(),
            Some(&error),
        ));
    }
    let policy = settings.data.policy(settings.time_zone);
    let report = retention::preview(store, now, &policy, place).await?;
    Ok(RetentionReport::of(&report, now.millis_since_epoch(), None))
}

impl Engine {
    /// Tells the engine where the app runs (SEC-079): [`Place::Root`] on the web at the root of
    /// its origin, a page path of `/` or `/index.html`, which the program knows; a web program
    /// that does not say so counts as below the root.
    pub fn set_place(&self, place: Place) {
        *self
            .runner()
            .retention
            .place
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = place;
    }

    /// What the last retention pass that removed something removed and why, and how the last
    /// pass ended, once one has run (LOC-033).
    #[must_use]
    pub fn last_retention(&self) -> Option<RetentionReport> {
        self.runner().retention.last()
    }

    /// What setting `key` to `value` would delete now, without changing anything (LOC-044):
    /// shown before a change that shortens a retention or lowers a limit is confirmed.
    ///
    /// # Errors
    ///
    /// [`crate::STORE_UNAVAILABLE`] while the store is not open; the setting's own errors, as
    /// `settings.set` gives them; [`SETTINGS_UNREADABLE`] while the settings cannot be read,
    /// since they cannot be changed then; the store's error.
    pub fn retention_preview(
        &self,
        key: &str,
        value: &Value,
    ) -> BoxFuture<'static, Result<RetentionReport, Error>> {
        let runner = self.runner().clone();
        let key = key.to_owned();
        let value = value.clone();
        Box::pin(async move {
            let held = runner
                .slot
                .upgrade()
                .ok_or_else(|| StoreState::Absent.unavailable())?;
            let mut slot = held.lock().await;
            let unavailable = slot.state.unavailable();
            let store = slot.store().map_err(|_| unavailable)?;
            let (mut settings, unreadable) = crate::commands::settings::load(store).await?;
            settings.set(&key, &value)?;
            if unreadable {
                return Err(Error::new(Category::Conflict, SETTINGS_UNREADABLE));
            }
            preview(store, &settings, runner.retention.place(), &*runner.clock).await
        })
    }
}

#[cfg(test)]
mod tests;
