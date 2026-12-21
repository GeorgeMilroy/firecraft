//! Retention as the engine runs it (LOC-032, LOC-033): a pass when the store opens for writing,
//! one a day while the program runs, through the `Clock` port's timer, and one after a change
//! of the settings of saved data (LOC-044). A pass runs on a task of its own and holds the store
//! for one batch at a time, so that a request waits at most for one batch, never for the pass.
//! What the last pass removed is kept for `data.summary` and the interface (LOC-033, LOC-073).
//!
//! On the web below the root of the origin a pass follows the limits of SEC-079. Where the app
//! runs is told to the engine by the program ([`crate::Engine::set_place`]); until then a
//! program whose store is fenced by an epoch (the web) counts as below the root, and deletes
//! only what SEC-079 allows there.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use firecraft_model::Error;
use firecraft_ports::{BoxFuture, Clock, Spawner};
use firecraft_store::retention::{self, Pass, Place, Reason, Report};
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
    /// When the pass ended, in milliseconds since the Unix epoch; for a preview, when it was
    /// made.
    pub at: i64,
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
    /// The code of the error that stopped the pass, such as `store.premigration.not_removed`:
    /// what it would have deleted in that batch is still there, and the next pass tries again.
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
            failed: failed.map(|error| error.code().as_str()),
        }
    }

    /// Whether nothing was, or would be, removed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.marked == 0
    }
}

/// The engine's retention: where the app runs, the last pass's report, and whether the daily
/// pass runs.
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

    /// One pass: the settings are read, then each batch is committed holding the store for that
    /// batch only. A store that is not open for writing is left alone.
    async fn pass_on(&self, slot_lock: &Arc<AsyncLock<Slot>>) {
        let policy = {
            let mut slot = slot_lock.lock().await;
            if !matches!(slot.state, StoreState::Ready { .. }) {
                return;
            }
            let Ok(store) = slot.store() else { return };
            let Ok((settings, _)) = crate::commands::settings::load(store).await else {
                return;
            };
            settings.data.policy(settings.time_zone)
        };
        let mut pass = Pass::new(policy, self.retention.place());
        let mut failed = None;
        loop {
            let mut slot = slot_lock.lock().await;
            if !matches!(slot.state, StoreState::Ready { .. }) {
                break;
            }
            let Ok(store) = slot.store() else { break };
            match pass.step(store, self.clock.now_utc()).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        let at = self.clock.now_utc().millis_since_epoch();
        let report = RetentionReport::of(pass.report(), at, failed.as_ref());
        let removed = !report.is_empty();
        *self
            .retention
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(report);
        // The interface tells the user what was removed and why (LOC-033).
        self.changes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retention = true;
        if removed && let Some(notify) = &self.notify {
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

    /// What the last retention pass removed and why, once one has run (LOC-033).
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
    /// `settings.set` gives them; the store's error.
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
            let (mut settings, _) = crate::commands::settings::load(store).await?;
            settings.set(&key, &value)?;
            preview(store, &settings, runner.retention.place(), &*runner.clock).await
        })
    }
}

#[cfg(test)]
mod tests;
