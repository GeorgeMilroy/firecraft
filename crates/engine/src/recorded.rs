//! Which entry of the query history a run became (FS-055, UX-024).
//!
//! The entry is written on a task that no request waits for, so the run's answer cannot name it.
//! The run itself says it instead: [`Invocation::history`](crate::Invocation::history) gives a
//! [`RunRecord`], which stays good after the invocation has ended, was cancelled or was dropped,
//! and which tells the entry once the store has given its number. The engine's
//! [`Notify`] is called then. No query, value or path is in it (SEC-091).

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use firecraft_ports::shared;

use crate::invocation::Notify;

/// What is known of the entry of the query history that a run becomes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recorded {
    /// The run has not come as far as its entry.
    #[default]
    NotYet,
    /// The invocation ended before anything was run, or is no run that the history records.
    NotRun,
    /// The entry is being written.
    OnItsWay,
    /// It is the entry with this sequence number.
    As(u64),
    /// It ran, and no saved entry holds it: it is too large, the history is kept for the session
    /// only, the store is not open for writing, or the entry could not be written.
    NotKept,
}

/// What a run says of its entry, now and later. Clones share it.
#[derive(Clone)]
pub struct RunRecord {
    said: Arc<Mutex<Recorded>>,
}

impl RunRecord {
    pub(crate) fn new() -> Self {
        Self {
            said: shared(Mutex::new(Recorded::NotYet)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Recorded> {
        // A number is written whole, so a poisoned lock is used as it is.
        self.said.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is known now. All but [`Recorded::NotYet`] and [`Recorded::OnItsWay`] is the last
    /// word.
    #[must_use]
    pub fn now(&self) -> Recorded {
        *self.lock()
    }

    /// The invocation ended: what has not begun by now never does.
    pub(crate) fn ends(&self) {
        let mut said = self.lock();
        if *said == Recorded::NotYet {
            *said = Recorded::NotRun;
        }
    }

    /// The entry is handed over to be written. What comes of it is told by the value returned,
    /// to the record and to `notify`.
    pub(crate) fn begins(&self, notify: Option<Arc<dyn Notify>>) -> Writing {
        *self.lock() = Recorded::OnItsWay;
        Writing {
            record: self.clone(),
            notify,
            became: None,
        }
    }
}

/// What is known of it, which names nothing of the user's.
impl fmt::Debug for RunRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("RunRecord").field(&self.now()).finish()
    }
}

/// An entry on its way to the store. However its task ends, also when it is dropped unrun, the
/// record says so then, and nobody waits for it in vain.
pub(crate) struct Writing {
    record: RunRecord,
    notify: Option<Arc<dyn Notify>>,
    became: Option<u64>,
}

impl Writing {
    /// It was written as the entry `number`.
    pub(crate) fn became(&mut self, number: u64) {
        self.became = Some(number);
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        *self.record.lock() = self.became.map_or(Recorded::NotKept, Recorded::As);
        if let Some(notify) = &self.notify {
            notify.notify();
        }
    }
}
