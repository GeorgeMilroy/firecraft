//! The passphrase of the web app's saved data (SEC-129, SEC-130): unlocking it, going on without
//! it, and setting, changing and removing it.
//!
//! A passphrase is here only on its way: the view takes it from its field, and the engine's
//! parameter erases it. Nothing of it is kept, and no text made here holds it.

use std::sync::Arc;

use firecraft_engine::commands::vault::{
    Change, ChangeParams, Remove, RemoveParams, Set, SetParams, Status, StatusParams, Unlock,
    UnlockParams, VaultStatus,
};
use firecraft_engine::{Changes, Given, Invocation, Invoker, StatedChange, StoreState, VaultState};
use firecraft_model::{Error, SecretBytes};
use firecraft_ports::{Spawner, vault};

use super::home::Outcome;
use crate::app::add::secret::parameter;
use crate::app::following::{all_ended, ended};
use crate::app::vault::{done, warned, why_not};
use crate::app::view::{self, ErrorReport, Load};
use crate::wire;

/// What the user does with the passphrase in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    Set,
    Change,
    Remove,
}

/// See the module documentation.
#[derive(Default)]
pub struct Vault {
    status: Option<Load<VaultStatus>>,
    reading: Option<Invocation<VaultStatus>>,
    stale: bool,
    /// The question open in Settings.
    pub asked: Option<Deed>,
    working: Vec<(Deed, Invocation<VaultStatus>)>,
    unlocking: Option<Invocation<VaultStatus>>,
    /// Why the last attempt failed, said beside the field until the next one.
    pub problem: Option<ErrorReport>,
    /// How many attempts failed: the view clears its field after each.
    pub failures: u64,
    pub outcomes: Vec<Outcome>,
}

impl Vault {
    /// The passphrase's state and what it protects, once read.
    #[must_use]
    pub const fn status(&self) -> Option<&Load<VaultStatus>> {
        self.status.as_ref()
    }

    /// Whether a key is being derived: a passphrase was given and not answered.
    #[must_use]
    pub const fn is_working(&self) -> bool {
        self.unlocking.is_some() || !self.working.is_empty()
    }

    pub(super) fn follow(
        &mut self,
        engine: &Invoker,
        state: &StoreState,
        changes: &Changes,
        previous: &StoreState,
        shown: bool,
    ) {
        if state != previous
            || changes.store
            || changes.erased
            || !changes.connections.appeared.is_empty()
            || !changes.connections.went.is_empty()
        {
            self.stale = true;
        }
        if let Some(unlocking) = &mut self.unlocking
            && let Some(result) = ended(unlocking)
        {
            self.unlocking = None;
            match result {
                Ok(status) => {
                    self.outcomes.extend(warned(&status).map(Outcome::Done));
                    self.status = Some(Load::Ready(status));
                }
                Err(error) => self.failed(&error),
            }
        }
        for (deed, result) in all_ended(&mut self.working) {
            match result {
                Ok(status) => {
                    if self.asked == Some(deed) {
                        self.asked = None;
                    }
                    self.outcomes.push(Outcome::Done(done(deed)));
                    self.outcomes.extend(warned(&status).map(Outcome::Done));
                    self.status = Some(Load::Ready(status));
                }
                Err(error) => {
                    self.failed(&error);
                    // The question was closed meanwhile, so nothing there says it.
                    if self.asked != Some(deed) {
                        self.outcomes
                            .extend(self.problem.take().map(Outcome::Failed));
                    }
                }
            }
        }
        if let Some(reading) = &mut self.reading
            && let Some(result) = ended(reading)
        {
            self.reading = None;
            self.status = Some(match result {
                Ok(status) => Load::Ready(status),
                Err(error) => Load::Failed(why_not(&error)),
            });
        }
        if shown && self.reading.is_none() && (self.stale || self.status.is_none()) {
            self.stale = false;
            if self.status.is_none() {
                self.status = Some(Load::Loading);
            }
            self.reading = Some(engine.call::<Status>(StatusParams {}));
        }
    }

    /// What is saved changed: it is read again.
    pub(super) const fn outdated(&mut self) {
        self.stale = true;
    }

    fn failed(&mut self, error: &Error) {
        self.problem = Some(why_not(error));
        // What was shown may be why: it is read again.
        self.stale = true;
        self.failures = self.failures.saturating_add(1);
    }

    /// Whether `deed` can be confirmed: removing it only once it was said what goes with it.
    #[must_use]
    pub const fn can_confirm(&self, deed: Deed) -> bool {
        !matches!(deed, Deed::Remove) || matches!(self.status, Some(Load::Ready(_)))
    }

    /// Opens the question of `deed`.
    pub fn ask(&mut self, engine: &Invoker, deed: Deed) {
        // Removing the passphrase needs it.
        self.read_again(engine);
        self.outcomes.clear();
        self.problem = None;
        self.asked = Some(deed);
    }

    /// Has the status read again when it could not be read.
    pub fn read_again(&mut self, engine: &Invoker) {
        if matches!(self.status, Some(Load::Failed(_))) {
            self.status = Some(Load::Loading);
            self.reading = Some(engine.call::<Status>(StatusParams {}));
        }
    }

    pub fn cancel(&mut self) {
        self.asked = None;
        self.problem = None;
    }

    /// Gives the passphrase of a locked vault. A second press while the key is derived does
    /// nothing: each attempt costs a whole derivation.
    pub fn unlock(&mut self, engine: &Invoker, passphrase: &SecretBytes) {
        if self.is_working() {
            return;
        }
        self.problem = None;
        self.unlocking = Some(engine.call::<Unlock>(UnlockParams {
            passphrase: parameter(passphrase),
        }));
    }

    pub fn set(&mut self, engine: &Invoker, new: &SecretBytes) {
        if self.is_working() {
            return;
        }
        self.problem = None;
        let running = engine.call::<Set>(SetParams {
            passphrase: parameter(new),
        });
        self.working.push((Deed::Set, running));
    }

    pub fn change(&mut self, engine: &Invoker, current: &SecretBytes, new: &SecretBytes) {
        if self.is_working() {
            return;
        }
        self.problem = None;
        let running = engine.call::<Change>(ChangeParams {
            current_passphrase: parameter(current),
            new_passphrase: parameter(new),
        });
        self.working.push((Deed::Change, running));
    }

    /// Removes the passphrase, for the saved credentials named in the question alone.
    pub fn remove(&mut self, engine: &Invoker, current: &SecretBytes) {
        let Some(Load::Ready(status)) = &self.status else {
            return;
        };
        if self.is_working() {
            return;
        }
        self.problem = None;
        let named: Vec<String> = status
            .saved_credentials
            .iter()
            .map(|saved| saved.connection.clone())
            .collect();
        let stated = StatedChange::passphrase_removed(&named, status.unnamed_credentials);
        let given = Given::of(vec![wire!("remove").to_owned()], vec![stated]);
        let running = engine.call_confirming::<Remove>(
            RemoveParams {
                current_passphrase: parameter(current),
            },
            given,
        );
        self.working.push((Deed::Remove, running));
    }
}

/// Whether the tab shows the unlock screen and nothing else (SEC-129).
#[must_use]
pub fn is_locked(engine: &Invoker, state: &StoreState) -> bool {
    engine.engine().vault_state() == Some(VaultState::Locked)
        && matches!(state, StoreState::Failed { error } if error.code() == vault::LOCKED)
}

/// Goes on for the session with nothing saved.
pub(super) fn go_on_without(engine: &Invoker, spawner: &Arc<dyn Spawner>) -> Option<ErrorReport> {
    let going = engine.engine().continue_without_saved_data();
    spawner
        .spawn(Box::pin(async move {
            let _ = going.await;
        }))
        .err()
        .map(|error| view::report(&error, &crate::app::vault::did_not_go_on()))
}
