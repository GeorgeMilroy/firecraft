//! The web vault in the engine (SEC-078, SEC-129, SEC-130): which of its three states it is in,
//! what a locked tab may still do, and the four operations on the passphrase.
//!
//! The order at start is ADR-0018's (decision 7): the vault's state is read first, from the
//! `passphrase` record alone. A locked tab stops there: it asks for no lock, opens no store,
//! reads no record and raises no epoch. Its store is [`StoreState::Failed`] with
//! [`vault::LOCKED`], which is also the one error of every command that needs the store, so that
//! an interface has one thing to turn into the unlock screen. Two things stay possible: **Erase
//! all data**, and going on without saved data ([`Engine::continue_without_saved_data`]).
//!
//! Every operation holds the store's slot from its first check to its end, so whatever else would
//! read or write the store waits, and finds the keys that are then live (SEC-130).

use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;
use std::time::Duration;

use firecraft_model::{Error, SecretBytes, text};
use firecraft_ports::vault::{self, NotClean};
use firecraft_ports::{BoxFuture, KeyFamily, KeyProtector, Unlocking, VaultState};
use firecraft_store::keeping::families_for;
use firecraft_store::retention::Place;
use firecraft_store::{Store, migrations};

use super::{Held, Local, Slot, StorePorts, StoreState};
use crate::Engine;
use crate::command::Context;
use crate::invocation::Progress;
use crate::settings::SettingsFamily;
use crate::spec::StoreNeed;

/// How long a derivation waits after its progress is told: the derivation holds the browser's one
/// thread until it ends (KC-410), so the interface draws the progress before it begins (ARC-042).
const DRAWN: Duration = Duration::from_millis(50);

/// Tells that a derivation begins, and lets the interface draw it.
pub(crate) async fn deriving(context: &Context) {
    context.progress(Progress {
        done: 0,
        total: None,
        waiting: None,
    });
    context.ports().clock.sleep(DRAWN).await;
}

impl Local {
    /// The store's ports, unless the program has none or goes on without saved data.
    pub(super) fn ports(&self) -> Option<&StorePorts> {
        self.ports
            .as_ref()
            .filter(|_| !self.without_saved_data.load(Ordering::SeqCst))
    }

    /// The vault's state as last read: `None` on a platform without a vault, and before it was
    /// first read.
    pub(crate) fn vault_shown(&self) -> Option<VaultState> {
        *self.vault.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps `state` as the one the interface reads, and tells it when it changed.
    pub(super) fn show_vault(&self, state: VaultState) {
        let before = self
            .vault
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(state);
        if before != Some(state) {
            self.changed(|changes| changes.store = true);
        }
    }

    /// The ports of a platform that has a vault.
    ///
    /// # Errors
    ///
    /// [`vault::UNSUPPORTED`] on any other (ARC-022), before anything of the store is touched.
    fn vault_ports(&self) -> Result<StorePorts, Error> {
        self.ports
            .clone()
            .filter(|ports| ports.source.has_vault())
            .ok_or_else(vault::unsupported)
    }

    /// Whether this platform has a vault a passphrase can lock.
    ///
    /// # Errors
    ///
    /// [`vault::UNSUPPORTED`] where it has none.
    pub(crate) fn needs_a_vault(&self) -> Result<(), Error> {
        self.vault_ports().map(|_| ())
    }

    /// The key protector, made now when there is none yet.
    pub(super) fn protector(
        slot: &mut Slot,
        ports: &StorePorts,
    ) -> Result<Arc<dyn KeyProtector>, Error> {
        if let Some(keys) = &slot.keys {
            return Ok(Arc::clone(keys));
        }
        let keys = ports.source.key_protector()?;
        slot.keys = Some(Arc::clone(&keys));
        Ok(keys)
    }

    /// Reads the vault's state, and nothing else.
    async fn read_vault(&self, slot: &mut Slot, ports: &StorePorts) -> Result<VaultState, Error> {
        let keys = Self::protector(slot, ports)?;
        let state = keys.vault().ok_or_else(vault::unsupported)?.state().await?;
        if state == VaultState::Locked {
            slot.was_locked = true;
        }
        self.show_vault(state);
        Ok(state)
    }

    /// The vault's state now; `None` where the platform has no vault, or the program goes on
    /// without saved data.
    pub(crate) async fn vault_now(&self, slot: &mut Slot) -> Result<Option<VaultState>, Error> {
        match self.ports().cloned() {
            Some(ports) if ports.source.has_vault() => {
                self.read_vault(slot, &ports).await.map(Some)
            }
            _ => Ok(None),
        }
    }

    /// The first step of opening the store (ADR-0018, decision 7).
    ///
    /// # Errors
    ///
    /// [`vault::LOCKED`]; [`vault::KEYS_CHANGED`] when this tab was locked by a passphrase that
    /// another tab removed since (SEC-130); an error of the port.
    pub(super) async fn admit_by_vault(
        &self,
        slot: &mut Slot,
        ports: &StorePorts,
    ) -> Result<(), Error> {
        if !ports.source.has_vault() {
            return Ok(());
        }
        self.phase(text!("engine store: reading the state of the vault"));
        match self.read_vault(slot, ports).await? {
            VaultState::Locked => Err(vault::locked()),
            VaultState::NoPassphrase if slot.was_locked => Err(self.passphrase_went(slot)),
            VaultState::NoPassphrase | VaultState::Unlocked => Ok(()),
        }
    }

    /// Another tab removed the passphrase that locked this one (SEC-130): this tab lets go of
    /// everything it held under it, so that opening the store again, which only the user asks
    /// for, finds what a tab just loaded finds. Returns the error that says so.
    fn passphrase_went(&self, slot: &mut Slot) -> Error {
        self.forget_connections(slot);
        slot.store = None;
        slot.keeper = None;
        slot.keys = None;
        slot.was_locked = false;
        vault::keys_changed()
    }

    /// The error of a command that needs the store while it is not open: the vault's own where the
    /// vault is what keeps it closed.
    pub(super) fn closed_error(state: &StoreState) -> Error {
        match state.error() {
            Some(error) if [vault::LOCKED, vault::KEYS_CHANGED].contains(&error.code()) => {
                error.clone()
            }
            _ => state.unavailable(),
        }
    }

    /// Whether the app runs below the root of its origin (SEC-079).
    pub(crate) fn below_root(&self) -> bool {
        self.runner.retention.place() == Place::BelowRoot
    }

    /// What follows an attempt to erase everything (SEC-092): a locked tab whose store is gone is
    /// one without a passphrase; one whose erasure failed before anything went is locked as
    /// before, and holds no lock.
    pub(crate) fn after_erasure(&self, slot: &mut Slot, erased: bool) {
        slot.was_locked = false;
        if erased {
            self.runner.retention.forget();
            if self.needs_a_vault().is_ok() {
                self.show_vault(VaultState::NoPassphrase);
            }
        } else if self.vault_shown() == Some(VaultState::Locked) {
            slot.guard = None;
        }
    }

    /// Unlocks the vault and opens the store (SEC-129). Given the passphrase again while it is
    /// unlocked, it makes the keys a migration waits for and runs it (SEC-078). With the slot it
    /// returns the error of reading the connections afterwards, if there was one: the vault is
    /// unlocked all the same.
    pub(crate) async fn unlock(
        &self,
        context: &Context,
        passphrase: SecretBytes,
    ) -> Result<(Held<Slot>, Option<Error>), Error> {
        let ports = self.vault_ports()?;
        let mut slot = self.slot.lock().await;
        self.follow_lock(&mut slot);
        if self.ports().is_none() {
            return Err(StoreState::Absent.unavailable());
        }
        if self.follow_shut(&mut slot) {
            return Err(slot.state.unavailable());
        }
        self.follow_fence(&mut slot).await;
        // What becomes of a lock that was let go is settled before the passphrase is tried, so that
        // a wrong one leaves no change under way without an answer to it (ARC-045). The opening
        // asks for the lock, or ends without asking where another tab has set a passphrase
        // meanwhile: the vault is locked then, the changes are stopped, and what the session
        // carried is dropped.
        if slot.asks_anew {
            let state;
            (slot, state) = self.open_kept(slot).await;
            if let StoreState::Failed { error } = state
                && error.code() == vault::KEYS_CHANGED
            {
                return Err(error);
            }
        }
        let state = self.read_vault(&mut slot, &ports).await?;
        match state {
            // The tab is locked no more, and its store's state says why it is still not open.
            VaultState::NoPassphrase if slot.was_locked => {
                let error = self.passphrase_went(&mut slot);
                let state = StoreState::Failed {
                    error: error.clone(),
                };
                self.set_state(&mut slot, state);
                return Err(error);
            }
            VaultState::NoPassphrase => return Err(vault::not_set()),
            // Another tab set it while this one had the store open without one.
            VaultState::Locked if slot.store.is_some() => return Err(vault::keys_changed()),
            VaultState::Locked | VaultState::Unlocked => {}
        }
        let families: Vec<KeyFamily> = families_for(ports.credentials)
            .iter()
            .map(|family| family.key_family())
            .collect();
        deriving(context).await;
        let keys = Self::protector(&mut slot, &ports)?;
        keys.vault()
            .ok_or_else(vault::unsupported)?
            .unlock(
                passphrase,
                Unlocking {
                    families,
                    renew: state == VaultState::Unlocked,
                    below_root: self.below_root(),
                },
            )
            .await?;
        self.show_vault(VaultState::Unlocked);
        slot.was_locked = false;
        let mut unread = None;
        if slot.store.is_none() {
            slot = self.open_kept(slot).await.0;
        } else if let Some(store) = slot.store.as_mut()
            && store.write_refusal().is_none()
        {
            // A migration that stops again keeps its reason in the family's state.
            let _ = migrations::migrate(store).await;
            self.forget_connections(&mut slot);
            unread = self.read_connections(&mut slot).await.err();
        }
        Ok((slot, unread))
    }

    /// Refuses, below the root, an operation that reads or deletes what is the app's at the root
    /// (SEC-079).
    fn at_root(&self) -> Result<(), Error> {
        if self.below_root() {
            Err(vault::not_at_root())
        } else {
            Ok(())
        }
    }

    /// Sets the passphrase (SEC-130). Below the root it is refused: it opens every record.
    pub(crate) async fn set_passphrase(
        &self,
        context: &Context,
        passphrase: SecretBytes,
    ) -> Result<Held<Slot>, Error> {
        self.vault_ports()?;
        let mut slot = self.hold(StoreNeed::Open).await?;
        self.at_root()?;
        let store = slot.store()?;
        // The settings' records are typed here, so the store cannot tell one it could seal again
        // and that no build could read (LOC-015).
        if store.write_refusal().is_none()
            && !store.unreadable::<SettingsFamily>().await?.is_empty()
        {
            return Err(vault::store_not_clean(NotClean::Unreadable));
        }
        deriving(context).await;
        store.set_passphrase(passphrase).await?;
        self.show_vault(VaultState::Unlocked);
        Ok(slot)
    }

    /// Changes the passphrase (SEC-130). It reads no record, so it is allowed below the root.
    pub(crate) async fn change_passphrase(
        &self,
        context: &Context,
        current: SecretBytes,
        new: SecretBytes,
    ) -> Result<Held<Slot>, Error> {
        self.vault_ports()?;
        let mut slot = self.hold(StoreNeed::Open).await?;
        let store = slot.store()?;
        deriving(context).await;
        store.change_passphrase(current, new).await?;
        Ok(slot)
    }

    /// Refuses removing the passphrase below the root while a credential is saved, which would
    /// be deleted (SEC-079).
    pub(crate) async fn removal_allowed(&self, store: &Store) -> Result<(), Error> {
        if store.holds_any(firecraft_store::CREDENTIALS).await? {
            self.at_root()?;
        }
        Ok(())
    }

    /// Removes the passphrase, and every saved credential with it (SEC-130, SEC-076), under the
    /// caller's hold of the store. Once the removal has committed nothing fails any more: the
    /// error of reading the connections afterwards, if there was one, is returned as a value.
    pub(crate) async fn remove_passphrase(
        &self,
        context: &Context,
        slot: &mut Slot,
        current: SecretBytes,
    ) -> Result<Option<Error>, Error> {
        self.vault_ports()?;
        let store = slot.store()?;
        self.removal_allowed(store).await?;
        deriving(context).await;
        store.remove_passphrase(current).await?;
        self.show_vault(VaultState::NoPassphrase);
        // A connection whose credential went has none now, and its tokens are discarded.
        self.forget_connections(slot);
        Ok(self.read_connections(slot).await.err())
    }
}

impl Engine {
    /// The state of the web vault, for the shell to show persistently (SEC-129): `None` on a
    /// platform without one, and until the store was first opened or `vault.status` run. The
    /// interface is told when it changes, as a change of the store
    /// ([`Changes::store`](crate::Changes)).
    #[must_use]
    pub fn vault_state(&self) -> Option<VaultState> {
        self.local_shared().vault_shown()
    }

    /// **Continue without saved data** on the unlock screen (SEC-129): the tab goes on in the
    /// session-only mode of SEC-125, as a program without a store, until it is loaded again.
    /// Nothing is read or changed. It does nothing unless the vault is locked. Returns the
    /// store's state: [`StoreState::Absent`] from then on.
    pub fn continue_without_saved_data(&self) -> BoxFuture<'static, StoreState> {
        let local = Arc::clone(self.local_shared());
        Box::pin(async move {
            let mut slot = local.slot.lock().await;
            if slot.store.is_none() && local.vault_shown() == Some(VaultState::Locked) {
                local.without_saved_data.store(true, Ordering::SeqCst);
                local.set_state(&mut slot, StoreState::Absent);
            }
            slot.state.clone()
        })
    }
}
