//! The local store in the engine: where its ports come from, the states opening can end in, the
//! one place it is held, and the changes the interface is told about.
//!
//! Nothing is opened until it is needed: the store is opened by [`Engine::open_store`] (the
//! desktop app at start) or by the first command that needs it ([`StoreNeed::Open`]), so that a
//! program that runs no such command reads no keychain item and creates no store (LOC-017). A
//! program given no [`StorePorts`] has no store at all: every command that needs one fails with
//! [`STORE_UNAVAILABLE`], and the others run.
//!
//! [`Engine::open_store`]: crate::Engine::open_store
//! [`StoreNeed::Open`]: crate::StoreNeed::Open

pub(crate) mod background;
mod lasting;
mod lock;
pub(crate) mod queries;
pub(crate) mod retention;
pub(crate) mod vault;
pub(crate) mod views;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use firecraft_model::{Category, Error, ErrorCode, Level, Record, StaticText, error_code, text};
use firecraft_ports::kv::{STORE_CLOSED, store_closed};
use firecraft_ports::{
    BoxFuture, Clock, InstanceGuard, KeyProtector, KeyRange, KvStore, MaybeSend, MaybeSync, Random,
    VaultState, shared,
};
use firecraft_store::errors::{
    FORMAT_NEWER, FORMAT_UNREADABLE, KEY_NOT_FOUND, KEY_UNAVAILABLE, KEY_WRONG, META_DAMAGED,
    STORE_LOST, TWO_META_GENERATIONS,
};
use firecraft_store::keeping::{CredentialHome, Keeper, families_for};
use firecraft_store::layout::RECORDS;
use firecraft_store::{Fencing, Store, migrations};

use crate::connections::carry::Carried;
use crate::connections::{self, Book, ConnectionChanges, Net};
use crate::invocation::{Notify, Stop};
use crate::spec::StoreNeed;

pub(crate) use lock::{AsyncLock, Held};

/// The code of the error of a command that needs the store while it is not open; the fact
/// `state` names the store's state, and `cause` the code of what kept it closed, when known.
pub const STORE_UNAVAILABLE: ErrorCode = error_code!("store.unavailable");

/// How often a lock that this instance has just let go is asked for before another instance is
/// taken to hold it: a browser lets one go some turns after it was told to.
const ASKS_ANEW: usize = 20;

/// Where the store's adapters come from. Each is made only when first needed, so that a program
/// that never needs the store touches neither the data folder nor the keychain (LOC-017).
pub trait StoreSource: MaybeSend + MaybeSync {
    /// Tries to take the instance lock (ARC-045): `None` when another instance holds it.
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>>;
    /// Opens the key-value store.
    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>>;
    /// The key protector.
    ///
    /// # Errors
    ///
    /// When it cannot be made, such as a keychain the system does not offer.
    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error>;
    /// Whether the key protector has a vault that a passphrase can lock (SEC-129): the web's.
    /// Where it has, its state is read before the lock is asked for and the store opened
    /// (ADR-0018). Where it has none, `false`, every command of the vault is `Unsupported`
    /// (ARC-022), and the key protector is not made to find out.
    fn has_vault(&self) -> bool {
        false
    }
}

/// The store's ports, as the composition root gives them to the engine.
#[derive(Clone)]
pub struct StorePorts {
    /// The adapters.
    pub source: Arc<dyn StoreSource>,
    /// Nonces (LOC-012).
    pub random: Arc<dyn Random>,
    /// The waits of a takeover that starts again (ARC-045).
    pub clock: Arc<dyn Clock>,
    /// How a second instance is kept from writing: exclusive on desktop, the epoch on the web.
    pub fencing: Fencing,
    /// Where credentials are kept, decided once from what the platform can do: sealed in the
    /// store where it has a vault (desktop, SEC-001), in memory for the session on the web unless
    /// the user saves one under a passphrase (SEC-076, SEC-078). The store of a program that
    /// saves none, [`CredentialHome::Session`], is opened without the credentials family, so that
    /// no credential can be written there.
    pub credentials: CredentialHome,
}

impl std::fmt::Debug for StorePorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorePorts")
            .field("fencing", &self.fencing)
            .field("credentials", &self.credentials)
            .finish_non_exhaustive()
    }
}

/// The state of the local store, as the interface shows it and acts on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum StoreState {
    /// The program has no store: the web app until its adapters exist, the desktop app's
    /// self-test, a test build given no data folder.
    Absent,
    /// Not opened yet, or erased: it is opened when first needed.
    #[default]
    Closed,
    /// Being opened.
    Opening,
    /// Open, and this instance writes to it.
    Ready {
        /// The store did not exist and was created now.
        created: bool,
    },
    /// Open to be read: every change is refused, for the reason given (ARC-045, LOC-023).
    ReadOnly {
        /// Why.
        reason: Error,
    },
    /// Another instance holds the store (ARC-045): nothing was opened.
    HeldElsewhere,
    /// The saved data cannot be read: the device key is missing, cannot be read, or does not
    /// open the store (LOC-016). The error names the cause. Nothing was changed. **Erase all
    /// data** is offered as a separate action, and opening can be retried.
    KeyUnreadable {
        /// The store's error, with its `cause` fact.
        error: Error,
    },
    /// The store is refused and left untouched: newer, or damaged (LOC-023).
    Refused {
        /// The store's error.
        error: Error,
    },
    /// Opening failed for another reason, such as a data folder that cannot be written.
    Failed {
        /// The error.
        error: Error,
    },
}

impl StoreState {
    /// The state's name, as the fact `state` of [`STORE_UNAVAILABLE`] and `data.summary` give it.
    #[must_use]
    pub const fn name(&self) -> StaticText {
        match self {
            Self::Absent => text!("absent"),
            Self::Closed => text!("closed"),
            Self::Opening => text!("opening"),
            Self::Ready { .. } => text!("ready"),
            Self::ReadOnly { .. } => text!("read_only"),
            Self::HeldElsewhere => text!("held_elsewhere"),
            Self::KeyUnreadable { .. } => text!("key_unreadable"),
            Self::Refused { .. } => text!("refused"),
            Self::Failed { .. } => text!("failed"),
        }
    }

    /// The error behind the state, if it has one.
    #[must_use]
    pub const fn error(&self) -> Option<&Error> {
        match self {
            Self::ReadOnly { reason: error }
            | Self::KeyUnreadable { error }
            | Self::Refused { error }
            | Self::Failed { error } => Some(error),
            Self::Absent
            | Self::Closed
            | Self::Opening
            | Self::Ready { .. }
            | Self::HeldElsewhere => None,
        }
    }

    /// Whether the store is open, to be written or only read.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        matches!(self, Self::Ready { .. } | Self::ReadOnly { .. })
    }

    /// The error of a command that needs the store in this state.
    #[must_use]
    pub fn unavailable(&self) -> Error {
        let error = Error::new(Category::Unsupported, STORE_UNAVAILABLE)
            .with_fact(text!("state"), self.name());
        match self.error() {
            Some(cause) => error.with_fact(text!("cause"), cause.code().text()),
            None => error,
        }
    }
}

/// What changed since the interface last asked, so that it can stay current. Each part is a
/// level, not a history, so the record never grows beyond the families there are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// A setting changed: by `settings.set`, `settings.reset` or `settings.import`.
    pub settings: bool,
    /// The store's state changed: read it with [`Engine::store_state`](crate::Engine::store_state).
    pub store: bool,
    /// These record families were cleared.
    pub cleared: BTreeSet<&'static str>,
    /// All data was erased.
    pub erased: bool,
    /// The connections that appeared, changed or went.
    pub connections: ConnectionChanges,
    /// The activity log changed: an entry was begun, completed or cleared.
    pub activity: bool,
    /// A retention pass ended: read what it removed with
    /// [`Engine::last_retention`](crate::Engine::last_retention) (LOC-033).
    pub retention: bool,
}

impl Changes {
    /// Whether nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The store as one command at a time holds it.
#[derive(Default)]
pub(crate) struct Slot {
    pub(crate) state: StoreState,
    pub(crate) store: Option<Store>,
    /// The instance lock, held from the first time the store or its ports were needed until the
    /// program ends or another instance takes it (ARC-045).
    guard: Option<Box<dyn InstanceGuard>>,
    /// Whether what follows the loss of that lock was done at once: by the task that waits for
    /// it or by the next use of the store, whichever came first.
    loss_followed: Arc<AtomicBool>,
    /// Whether the lock was just let go, to be asked for anew.
    asks_anew: bool,
    kv: Option<Arc<dyn KvStore>>,
    keys: Option<Arc<dyn KeyProtector>>,
    /// Whether this tab was locked by a passphrase since it was loaded and not unlocked since: if
    /// none is set any more, another tab removed it (SEC-130).
    was_locked: bool,
    /// Saves and reads connections and credentials, once the store is open; in the session it
    /// holds the session's credentials (SEC-076).
    pub(crate) keeper: Option<Keeper>,
    /// The saved connections, once read.
    pub(crate) book: Option<Book>,
    /// What the session held as the store was closed to be opened anew, until the connections are
    /// read again or the lock is not granted ([`connections::carry`]).
    carried: Option<Carried>,
}

impl Slot {
    /// Whether another instance took the lock this one held (ARC-045). It is asked of the guard
    /// now: what it was before says nothing.
    pub(crate) fn lock_lost(&self) -> bool {
        self.guard.as_ref().is_some_and(|guard| guard.is_lost())
    }

    /// The opened store, or the error that says why there is none.
    pub(crate) fn store(&mut self) -> Result<&mut Store, Error> {
        let state = self.state.clone();
        self.store.as_mut().ok_or_else(|| state.unavailable())
    }

    /// The key-value store, once the ports are held.
    pub(crate) fn kv(&self) -> Result<Arc<dyn KvStore>, Error> {
        self.kv.clone().ok_or_else(|| self.state.unavailable())
    }

    /// The key protector, once the ports are held.
    pub(crate) fn keys(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        self.keys.clone().ok_or_else(|| self.state.unavailable())
    }

    /// Whether the platform closed the store behind this instance: the records
    /// ([`KvStore::is_closed`]) or the keys ([`KeyProtector::is_closed`]), which alone are open in
    /// a tab that a passphrase locks.
    fn is_shut(&self) -> bool {
        self.kv.as_ref().is_some_and(|kv| kv.is_closed())
            || self.keys.as_ref().is_some_and(|keys| keys.is_closed())
    }

    /// Lets go of the key-value store and the key protector once the store is removed from the
    /// device (SEC-092): the next opening asks the source for new ones. The instance lock stays
    /// held.
    pub(crate) fn forget_adapters(&mut self) {
        self.kv = None;
        self.keys = None;
    }

    /// The opened store and its keeper, whether or not the connections were read.
    pub(crate) fn keeper(&mut self) -> Result<(&mut Store, &Keeper), Error> {
        let unavailable = self.state.unavailable();
        match (&mut self.store, &self.keeper) {
            (Some(store), Some(keeper)) => Ok((store, keeper)),
            _ => Err(unavailable),
        }
    }

    /// The opened store, its keeper and the saved connections, once read
    /// ([`Local::read_connections`]).
    pub(crate) fn connections(&mut self) -> Result<(&mut Store, &Keeper, &mut Book), Error> {
        let unavailable = self.state.unavailable();
        match (&mut self.store, &self.keeper, &mut self.book) {
            (Some(store), Some(keeper), Some(book)) => Ok((store, keeper, book)),
            _ => Err(unavailable),
        }
    }
}

/// The engine's part of the store: its ports, the slot, the state the interface reads, and the
/// changes not yet read.
pub(crate) struct Local {
    ports: Option<StorePorts>,
    net: Net,
    slot: Arc<AsyncLock<Slot>>,
    shown: Mutex<StoreState>,
    changes: Arc<Mutex<Changes>>,
    notify: Option<Arc<dyn Notify>>,
    /// This, for the task that waits for the loss of the instance lock. Weak: the task never
    /// keeps the engine.
    me: OnceLock<Weak<Self>>,
    /// How many works on the store go on whose caller was dropped ([`lasting`]).
    alone: Arc<AtomicUsize>,
    /// The running invocations that change remote data, which a loss of the store stops.
    changing: Mutex<Vec<Weak<dyn Stop>>>,
    /// Runs retention on tasks of its own (LOC-032).
    pub(crate) runner: retention::Runner,
    /// Writes the names listings saw and the usage history on tasks of their own (UX-026,
    /// PRD-051).
    pub(crate) background: background::Background,
    /// The saved views kept for the session only, below the root of the origin (SEC-079).
    pub(crate) views: views::SessionViews,
    /// The saved queries and the query history kept for the session only, there too.
    pub(crate) queries: queries::SessionQueries,
    /// The vault's state, as last read (SEC-129).
    vault: Mutex<Option<VaultState>>,
    /// Whether the user went on without saved data from the unlock screen (SEC-129).
    without_saved_data: AtomicBool,
    /// This process, as an activity entry names the instance that began it (JOB-120).
    instance: OnceLock<String>,
}

impl Local {
    pub(crate) fn new(
        ports: Option<StorePorts>,
        mut net: Net,
        notify: Option<Arc<dyn Notify>>,
    ) -> Self {
        let initial = if ports.is_some() {
            StoreState::Closed
        } else {
            StoreState::Absent
        };
        let slot = Slot {
            state: initial.clone(),
            ..Slot::default()
        };
        let slot = shared(AsyncLock::new(slot));
        // A Google sign-in's renewal reads and writes its credential in the slot (CON-135).
        net.slot = Some(Arc::clone(&slot));
        // The last use of a connection is written in the slot, on a task of its own (SEC-009).
        net.uses.set_writer(
            Arc::clone(&slot),
            Arc::clone(&net.spawner),
            net.logger.clone(),
        );
        let changes = shared(Mutex::new(Changes::default()));
        let runner = retention::Runner {
            slot: Arc::downgrade(&slot),
            retention: shared(retention::Retention::new(
                ports.as_ref().map(|ports| ports.fencing),
            )),
            clock: Arc::clone(&net.clock),
            spawner: Arc::clone(&net.spawner),
            changes: Arc::clone(&changes),
            notify: notify.clone(),
        };
        let background = background::Background::new(
            Arc::downgrade(&slot),
            Arc::clone(&net.spawner),
            Arc::clone(&net.clock),
            net.logger.clone(),
            Arc::clone(&net.meter),
        );
        Self {
            ports,
            net,
            slot,
            shown: Mutex::new(initial),
            changes,
            notify,
            me: OnceLock::new(),
            alone: Arc::default(),
            changing: Mutex::new(Vec::new()),
            runner,
            background,
            views: views::SessionViews::default(),
            queries: queries::SessionQueries::default(),
            vault: Mutex::new(None),
            without_saved_data: AtomicBool::new(false),
            instance: OnceLock::new(),
        }
    }

    /// Tells this what it is shared as: whoever makes it does so before anything is opened.
    pub(crate) fn known_as(&self, me: &Arc<Self>) {
        let _ = self.me.set(Arc::downgrade(me));
    }

    /// Keeps `running`, an invocation that changes remote data, to be stopped if this instance
    /// loses the store (ARC-045).
    pub(crate) fn changes_remote_data(&self, running: &Arc<dyn Stop>) {
        let mut changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        changing.retain(|known| known.strong_count() > 0);
        changing.push(Arc::downgrade(running));
    }

    /// Stops the running invocations that change remote data, once for each loss. It needs no
    /// hold of the store, which a long read may have.
    fn stop_changes(&self, followed: &AtomicBool) {
        if followed.swap(true, Ordering::SeqCst) {
            return;
        }
        let changing =
            std::mem::take(&mut *self.changing.lock().unwrap_or_else(PoisonError::into_inner));
        for running in changing.iter().filter_map(Weak::upgrade) {
            running.store_lost();
        }
    }

    /// The token driver, the safety policy's marks and the network ports.
    pub(crate) const fn net(&self) -> &Net {
        &self.net
    }

    /// Where credentials are kept: the session when the program has no store.
    pub(crate) fn home(&self) -> CredentialHome {
        self.ports()
            .map_or(CredentialHome::Session, |ports| ports.credentials)
    }

    /// The `Random` port of the store, for new record IDs.
    pub(crate) fn random(&self) -> Result<Arc<dyn Random>, Error> {
        self.ports()
            .map(|ports| Arc::clone(&ports.random))
            .ok_or_else(|| StoreState::Absent.unavailable())
    }

    /// The instance an activity entry written to `store` names (JOB-120): the epoch the tab holds,
    /// or, where no epoch fences the store, 128 random bits this process draws once.
    pub(crate) fn instance(&self, store: &Store) -> Result<String, Error> {
        if let Some(epoch) = store.epoch() {
            return Ok(epoch.to_string());
        }
        if let Some(drawn) = self.instance.get() {
            return Ok(drawn.clone());
        }
        let mut bits = [0_u8; 16];
        self.random()?.fill(&mut bits)?;
        Ok(self.instance.get_or_init(|| hex(&bits)).clone())
    }

    /// Whether this program has a store at all: without one no connection is ever saved. One that
    /// goes on without its saved data has none (SEC-129).
    pub(crate) fn has_store(&self) -> bool {
        self.ports().is_some()
    }

    /// Reads the saved connections into `slot` if they are not read yet, and attaches each to
    /// the driver and the safety policy.
    ///
    /// # Errors
    ///
    /// [`STORE_UNAVAILABLE`] while the store is not open; the store's error.
    pub(crate) async fn read_connections(&self, slot: &mut Slot) -> Result<(), Error> {
        if slot.book.is_some() {
            return Ok(());
        }
        let unavailable = slot.state.unavailable();
        let (Some(store), Some(keeper)) = (&slot.store, &slot.keeper) else {
            return Err(unavailable);
        };
        let book = connections::load(store, keeper, &self.net, &mut slot.carried).await?;
        slot.book = Some(book);
        // From here the safety policy knows every saved connection (SEC-050).
        self.net.marks.set_saved_read(true);
        self.changed(|changes| changes.connections.reloaded = true);
        Ok(())
    }

    /// Forgets the saved connections: their tokens are discarded, and the safety policy no
    /// longer knows them, until they are read again from the store.
    pub(crate) fn forget_connections(&self, slot: &mut Slot) {
        slot.carried = None;
        // The accounts' own entries and a decision that waits go with the store (CON-132).
        self.net.forget_google();
        self.net.forget_gcloud();
        self.net.standings.forget();
        self.net.marks.set_saved_read(false);
        if let Some(book) = slot.book.take() {
            for id in book.entries.keys() {
                self.net.detach(id);
            }
            // The emulator hosts of the forgotten connections are no longer reachable (CON-035).
            connections::emulators::sync_hosts(&self.net, None);
            self.changed(|changes| changes.connections.reloaded = true);
        }
    }

    pub(crate) fn state(&self) -> StoreState {
        self.shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn take_changes(&self) -> Changes {
        std::mem::take(&mut *self.changes.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// What is called when the interface has something to look at.
    pub(crate) fn notify(&self) -> Option<Arc<dyn Notify>> {
        self.notify.clone()
    }

    /// Records a change and tells the interface.
    pub(crate) fn changed(&self, record: impl FnOnce(&mut Changes)) {
        record(&mut self.changes.lock().unwrap_or_else(PoisonError::into_inner));
        if let Some(notify) = &self.notify {
            notify.notify();
        }
    }

    /// Sets the state of `slot`, and the one the interface reads, and tells the interface.
    pub(crate) fn set_state(&self, slot: &mut Slot, state: StoreState) {
        slot.state = state.clone();
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner) = state;
        self.changed(|changes| changes.store = true);
    }

    /// Opens the store, or tries again after it could not be opened; an open store is left as
    /// it is. Returns the state it ends in.
    pub(crate) async fn open(&self) -> StoreState {
        let mut slot = self.slot.lock().await;
        self.follow_lock(&mut slot);
        if self.follow_shut(&mut slot) {
            return slot.state.clone();
        }
        self.follow_fence(&mut slot).await;
        if slot.state.is_open() || slot.state == StoreState::Absent {
            return slot.state.clone();
        }
        self.open_kept(slot).await.1
    }

    /// The slot, once what `need` asks for is there.
    ///
    /// # Errors
    ///
    /// [`STORE_UNAVAILABLE`] when the program has no store, or `need` is
    /// [`StoreNeed::Open`] and the store cannot be opened, except that a locked vault gives its
    /// own error, [`firecraft_ports::vault::LOCKED`] (SEC-129); for [`StoreNeed::Ports`], the error of
    /// a port that cannot be had, or [`STORE_UNAVAILABLE`] while another instance holds the
    /// store.
    pub(crate) async fn hold(&self, need: StoreNeed) -> Result<Held<Slot>, Error> {
        let mut slot = self.slot.lock().await;
        self.follow_lock(&mut slot);
        if need != StoreNeed::None {
            if self.follow_shut(&mut slot) {
                return Err(slot.state.unavailable());
            }
            self.follow_fence(&mut slot).await;
        }
        match need {
            StoreNeed::None => {}
            StoreNeed::Open => {
                if slot.state == StoreState::Closed {
                    slot = self.open_kept(slot).await.0;
                }
                if !slot.state.is_open() {
                    return Err(Self::closed_error(&slot.state));
                }
            }
            StoreNeed::Ports => {
                let taken;
                (slot, taken) = self
                    .lasting(slot, |local, slot| Box::pin(local.take_ports_held(slot)))
                    .await;
                taken?;
            }
        }
        Ok(slot)
    }

    /// Does `work` on the slot, and gives the slot back with what it gave. Whoever waits for it may
    /// be dropped, as by a cancel, at once and at any time: the work goes on, holds the slot until
    /// it ends, and the next use of the store waits for it ([`lasting`]).
    async fn lasting<T, W>(&self, mut slot: Held<Slot>, work: W) -> (Held<Slot>, T)
    where
        T: MaybeSend + 'static,
        W: for<'a> FnOnce(&'a Self, &'a mut Slot) -> BoxFuture<'a, T> + MaybeSend + 'static,
    {
        let Some(me) = self.me.get().and_then(Weak::upgrade) else {
            let done = work(self, &mut slot).await;
            return (slot, done);
        };
        lasting::Lasting::new(
            Box::pin(async move {
                let done = work(&me, &mut slot).await;
                (slot, done)
            }),
            Arc::clone(&self.net.spawner),
            Arc::clone(&self.alone),
        )
        .await
    }

    /// Opens the store as [`Local::open_held`] does, to its end although the caller is dropped.
    pub(super) async fn open_kept(&self, slot: Held<Slot>) -> (Held<Slot>, StoreState) {
        self.lasting(slot, |local, slot| Box::pin(local.open_held(slot)))
            .await
    }

    /// Whether work on the store goes on that nobody waits for: a program that ends does not
    /// wait for it either.
    pub(crate) fn works_alone(&self) -> bool {
        self.alone.load(Ordering::SeqCst) > 0
    }

    /// Takes the instance lock and makes the adapters, for a command that needs no more.
    async fn take_ports_held(&self, slot: &mut Slot) -> Result<(), Error> {
        let Some(ports) = self.ports() else {
            return Err(slot.state.unavailable());
        };
        if self.take_ports(slot, ports).await? {
            return Ok(());
        }
        let state = StoreState::HeldElsewhere;
        // A locked tab stays on its unlock screen (SEC-129).
        if self.vault_shown() != Some(VaultState::Locked) {
            self.set_state(slot, state.clone());
        }
        Err(state.unavailable())
    }

    /// Tells the phase of the store's opening that begins (ARC-081): at [`Level::Debug`], text
    /// written here only (SEC-041), so that an opening that never ends can be placed. A logger
    /// that does not keep that level keeps nothing.
    fn phase(&self, phase: StaticText) {
        if let Some(logger) = &self.net.logger {
            logger.log(Record::new(Level::Debug, phase));
        }
    }

    /// Asks for the instance lock up to `attempts` times, a turn of the program between two.
    async fn ask_for_lock(
        &self,
        ports: &StorePorts,
        attempts: usize,
    ) -> Result<Option<Box<dyn InstanceGuard>>, Error> {
        let mut granted = ports.source.lock().await?;
        for _ in 1..attempts {
            if granted.is_some() {
                break;
            }
            self.net.spawner.yield_now().await;
            granted = ports.source.lock().await?;
        }
        Ok(granted)
    }

    /// Takes the instance lock and makes the adapters, if not done yet. `false` when another
    /// instance holds the store. Changes of remote data under way go on while a lock that was let
    /// go is asked for anew, and are stopped when it is not granted (ARC-045).
    async fn take_ports(&self, slot: &mut Slot, ports: &StorePorts) -> Result<bool, Error> {
        if slot.guard.is_none() {
            self.phase(text!("engine store: taking the instance lock"));
            let anew = slot.asks_anew;
            let attempts = if anew { ASKS_ANEW } else { 1 };
            let granted = self.ask_for_lock(ports, attempts).await;
            // Only now: whoever is dropped while it asks leaves the asking to the next use.
            slot.asks_anew = false;
            if anew && !matches!(granted, Ok(Some(_))) {
                self.stop_changes(&slot.loss_followed);
            }
            match granted? {
                Some(guard) => {
                    slot.loss_followed = Arc::default();
                    self.watch(&*guard, Arc::clone(&slot.loss_followed));
                    slot.guard = Some(guard);
                }
                None => {
                    slot.carried = None;
                    return Ok(false);
                }
            }
        }
        if slot.kv.is_none() {
            // Another database opened in its place would be a new, empty one (LOC-069).
            if ports.source.has_vault() && Self::protector(slot, ports)?.is_closed() {
                return Err(store_closed());
            }
            self.phase(text!("engine store: opening the key-value store"));
            slot.kv = Some(ports.source.open_kv().await?);
        }
        if slot.keys.is_none() {
            self.phase(text!("engine store: making the key protector"));
            Self::protector(slot, ports)?;
        }
        Ok(true)
    }

    /// Waits on a task for another instance to take the lock of `guard`, so that the interface
    /// learns of it at once and not at its next change (ARC-045). A spawner that refuses leaves
    /// it to the next use of the store.
    fn watch(&self, guard: &dyn InstanceGuard, followed: Arc<AtomicBool>) {
        let Some(me) = self.me.get().cloned() else {
            return;
        };
        let lost = guard.lost();
        let _ = self.net.spawner.spawn(Box::pin(async move {
            lost.await;
            if let Some(local) = me.upgrade() {
                local.stop_changes(&followed);
                let mut slot = local.slot.lock().await;
                local.follow_lock(&mut slot);
            }
        }));
    }

    /// Lets go of the store once another instance took its lock (ARC-045): what was opened and
    /// the adapters are dropped, the changes of remote data under way are stopped, the store is
    /// held elsewhere, and the next opening asks for the lock as the first did.
    ///
    /// [`Local::hold`], [`Local::open`] and the unlocking of the vault ask this first. What takes
    /// the slot by itself does not: the renewal of a Google sign-in (`connections/google.rs`), the
    /// last uses (`connections/uses.rs`), the writers of `local/background.rs` and retention. The
    /// epoch refuses their writes, and the task of [`Local::watch`] lets the store go for them.
    ///
    /// On desktop the lock is exclusive for the life of the process, so its guard never says that
    /// it was lost.
    pub(crate) fn follow_lock(&self, slot: &mut Slot) {
        if !slot.lock_lost() {
            return;
        }
        self.stop_changes(&slot.loss_followed);
        self.forget_connections(slot);
        let was_open = slot.state.is_open();
        slot.store = None;
        slot.keeper = None;
        slot.guard = None;
        slot.forget_adapters();
        // A tab that is locked and had nothing open stays on its unlock screen (SEC-129).
        if was_open || self.vault_shown() != Some(VaultState::Locked) {
            self.set_state(slot, StoreState::HeldElsewhere);
        }
    }

    /// Closes the store when the epoch refused a change although the lock is not known to be lost
    /// (ARC-045): a tab that lost the lock while it was opening raised the epoch after this one.
    /// The use of the store that follows opens it anew.
    ///
    /// The lock is let go and asked for again rather than trusted: of two tabs that both believe
    /// they hold it, only the one that does gets it, so they cannot take the epoch from each
    /// other in turns.
    ///
    /// The session goes on where the lock is granted: what it holds and the store does not is set
    /// aside for the connections that are read again ([`connections::carry`]).
    pub(crate) async fn follow_fence(&self, slot: &mut Slot) {
        if slot.store.as_ref().is_some_and(Store::is_lost) {
            let carried = match slot.carried.take() {
                // The connections were not read since the last time.
                Some(carried) => Some(carried),
                None => Carried::take(&self.net, slot).await,
            };
            self.close(slot);
            slot.carried = carried;
            Self::let_go_of_lock(slot);
        }
    }

    /// Lets go of the opened store for good once the platform closed it behind this instance, as a
    /// browser does when the site's data is cleared or evicted (LOC-069), and says whether it did.
    ///
    /// It is not opened anew here. The database may be gone, and what this page still holds in
    /// memory (keys it unlocked, open tabs, names and uses not yet written) belongs to the store
    /// that was in it: written to a new, empty store it would be mixed into that one. Loading the
    /// page again lets go of all of it. So the closed store stays in the slot, no other is opened
    /// in its place, and the state says that it was closed. The lock stays held, and changes of
    /// remote data under way go on. This is asked before [`Local::follow_fence`], which would let
    /// the lock go and leave nobody to ask for it again; where it was let go before, the changes
    /// that wait for it are stopped (ARC-045).
    ///
    /// It is seen at the next use of the store: [`Local::hold`], [`Local::open`] and the unlocking
    /// of the vault ask it. What takes the slot by itself does not, as [`Local::follow_lock`] lists
    /// it: the writers of `local/background.rs`, retention, the last uses and the renewal of a
    /// Google sign-in only fail, and log it where they log a failure.
    pub(crate) fn follow_shut(&self, slot: &mut Slot) -> bool {
        if slot.state == StoreState::Absent || !slot.is_shut() {
            return false;
        }
        if slot.asks_anew {
            self.stop_changes(&slot.loss_followed);
        }
        let known = slot.state.error().map(Error::code) == Some(STORE_CLOSED);
        if !known {
            self.forget_connections(slot);
            slot.store = None;
            slot.keeper = None;
            let error = store_closed();
            self.set_state(slot, StoreState::Failed { error });
        }
        true
    }

    fn let_go_of_lock(slot: &mut Slot) {
        slot.guard = None;
        slot.asks_anew = true;
    }

    async fn open_held(&self, slot: &mut Slot) -> StoreState {
        let Some(ports) = self.ports().cloned() else {
            return slot.state.clone();
        };
        self.set_state(slot, StoreState::Opening);
        let opening = OpeningOf { local: self, slot };
        let slot = &mut *opening.slot;
        let state = match self.try_open(slot, &ports).await {
            // The lock was taken from this instance while it was opening.
            _ if slot.lock_lost() && self.vault_shown() != Some(VaultState::Locked) => {
                self.follow_lock(slot);
                return slot.state.clone();
            }
            Ok(state) => state,
            Err(error) => {
                if error.code() == STORE_LOST {
                    Self::let_go_of_lock(slot);
                }
                classify(error)
            }
        };
        if slot.guard.is_none() {
            slot.carried = None;
            // The opening ended before the lock that was let go was asked for, or let it go itself.
            if slot.asks_anew {
                self.stop_changes(&slot.loss_followed);
            }
        }
        self.set_state(slot, state.clone());
        // Retention runs once the store is open for writing: now, then daily (LOC-032).
        // The usage history is written from then on, at most once a minute (PRD-051).
        if matches!(state, StoreState::Ready { .. }) {
            self.runner.start();
            self.background.start();
        }
        state
    }

    async fn try_open(&self, slot: &mut Slot, ports: &StorePorts) -> Result<StoreState, Error> {
        self.admit_by_vault(slot, ports).await?;
        if !self.take_ports(slot, ports).await? {
            return Ok(StoreState::HeldElsewhere);
        }
        let kv = slot.kv()?;
        let keys = slot.keys()?;
        self.phase(text!("engine store: looking for a record"));
        let created = kv.scan(RECORDS, KeyRange::all(), 1).await?.is_empty();
        self.phase(text!("engine store: opening the store"));
        let store_ports = firecraft_store::Ports {
            kv,
            keys,
            random: Arc::clone(&ports.random),
            clock: Arc::clone(&ports.clock),
        };
        let families = families_for(ports.credentials);
        // Opening takes the epoch: without the lock that would be the new holder's.
        if slot.lock_lost() {
            return Ok(StoreState::HeldElsewhere);
        }
        let mut store = match &self.net.logger {
            Some(logger) => Store::open_logged(store_ports, families, ports.fencing, logger).await,
            None => Store::open(store_ports, families, ports.fencing).await,
        }?;
        // The program that holds the store migrates it before anything else is written, the CLI
        // as well as the app (LOC-021, LOC-070, LOC-072). A migration that stops leaves its
        // family at its old version, not used, with the reason kept in the store's state of
        // the family, which `data.summary` gives the interface; the others are used as usual.
        if slot.lock_lost() {
            return Ok(StoreState::HeldElsewhere);
        }
        if store.write_refusal().is_none() {
            self.phase(text!("engine store: migrating"));
            if let Err(error) = migrations::migrate(&mut store).await
                && let Some(logger) = &self.net.logger
            {
                logger.log(
                    Record::new(Level::Warn, text!("store migration stopped")).with_error(&error),
                );
            }
        }
        self.phase(text!("engine store: making the keeper"));
        // On the web below the root of the origin the saved credentials are the root's (SEC-079).
        let mut keeper = Keeper::new(&store, ports.credentials)?
            .below_root(ports.source.has_vault() && self.below_root());
        // The signer lets go of a session's key when the session drops its credential: on the
        // web the key is held apart from the credential, which is only a handle (SEC-076).
        if let Some(network) = &self.net.network {
            keeper = keeper.releasing_through(Arc::clone(&network.signer));
        }
        let state = match store.write_refusal() {
            Some(reason) => StoreState::ReadOnly { reason },
            None => StoreState::Ready { created },
        };
        slot.store = Some(store);
        slot.keeper = Some(keeper);
        // The connections are read as the store opens; a failure leaves them to the first
        // command that needs them, which reports it.
        self.phase(text!("engine store: reading the connections"));
        let _ = self.read_connections(slot).await;
        self.phase(text!("engine store: open"));
        Ok(state)
    }

    /// Forgets the opened store, after its data was cleared or erased behind its back: it is
    /// opened again when next needed.
    pub(crate) fn close(&self, slot: &mut Slot) {
        self.forget_connections(slot);
        slot.store = None;
        slot.keeper = None;
        self.set_state(slot, StoreState::Closed);
    }
}

/// An opening of the store under way. A command that is cancelled leaves it to a task
/// ([`Local::lasting`]); a spawner that takes no more tasks, or drops this one, drops it at any
/// `await`.
struct OpeningOf<'a> {
    local: &'a Local,
    slot: &'a mut Slot,
}

impl Drop for OpeningOf<'_> {
    /// Leaves the store of an opening that did not end closed, so that its next use opens it as if
    /// this one had not begun. That is safe wherever it was dropped: a lock that was granted stays
    /// held; one that is asked for anew is asked for again, with what the session carries over; and
    /// a store that was opened, or half migrated, is what a process that ended there leaves, which
    /// opening finishes (LOC-021, LOC-030).
    fn drop(&mut self) {
        if self.slot.state != StoreState::Opening {
            return;
        }
        self.slot.store = None;
        self.slot.keeper = None;
        self.local.set_state(self.slot, StoreState::Closed);
        self.local.follow_lock(self.slot);
    }
}

/// `bytes` as lower-case hexadecimal digits.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a `String` cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The state an error of opening leaves the store in.
fn classify(error: Error) -> StoreState {
    let code = error.code();
    if [KEY_NOT_FOUND, KEY_UNAVAILABLE, KEY_WRONG].contains(&code) {
        StoreState::KeyUnreadable { error }
    } else if [
        FORMAT_NEWER,
        FORMAT_UNREADABLE,
        TWO_META_GENERATIONS,
        META_DAMAGED,
    ]
    .contains(&code)
    {
        StoreState::Refused { error }
    } else {
        StoreState::Failed { error }
    }
}

#[cfg(test)]
mod phase_tests {
    //! The phases the engine tells as it opens the store (ARC-081), with the store's own between
    //! them, for a diagnosis of an opening that never ends.

    use std::sync::Arc;

    use firecraft_model::{Level, UtcTime};
    use firecraft_ports::fakes::{FakeClock, FakeRandom, FakeSpawner, block_on};
    use firecraft_ports::{Logger, RingBufferSink};
    use firecraft_store::Fencing;
    use firecraft_testkit::covers;

    use crate::store_tests::{Source, about, new_source};
    use crate::{CredentialHome, Engine, Ports, StorePorts, StoreState, commands};

    fn engine(source: &Source, level: Level) -> (Engine, Arc<RingBufferSink>) {
        let sink = Arc::new(RingBufferSink::default());
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
        let ports = Ports {
            spawner: Arc::new(FakeSpawner::new()),
            clock: Arc::new(clock.clone()),
            logger: Logger::new(sink.clone(), Arc::new(clock)).with_max_level(level),
        };
        let store = StorePorts {
            source: Arc::new(source.clone()),
            random: Arc::new(FakeRandom::with_seed(7)),
            clock: Arc::new(FakeClock::default()),
            fencing: Fencing::Epoch,
            credentials: CredentialHome::Session,
        };
        let engine = Engine::with_store(
            commands::registry(about()).unwrap(),
            ports,
            Some(store),
            None,
        );
        (engine, sink)
    }

    fn messages(sink: &RingBufferSink) -> Vec<&'static str> {
        sink.entries()
            .iter()
            .map(|entry| entry.record.message().as_str())
            .collect()
    }

    #[test]
    fn opening_the_store_tells_each_phase_with_the_store_s_own_between() {
        covers!("ARC-081", "SEC-041");
        let source = new_source();
        let (first, _) = engine(&source, Level::Debug);
        assert_eq!(
            block_on(first.open_store()),
            Some(StoreState::Ready { created: true })
        );
        drop(first);
        let (engine, sink) = engine(&source, Level::Debug);
        assert_eq!(
            block_on(engine.open_store()),
            Some(StoreState::Ready { created: false })
        );
        let told = messages(&sink);
        let order = [
            "engine store: taking the instance lock",
            "engine store: opening the key-value store",
            "engine store: making the key protector",
            "engine store: looking for a record",
            "engine store: opening the store",
            "store opening: attempt",
            "store opening: taking the store over",
            "store opening: opened",
            "engine store: making the keeper",
            "engine store: reading the connections",
            "engine store: open",
        ];
        // Each phase is found after the one before it.
        let mut rest = told.iter();
        for phase in order {
            assert!(
                rest.any(|message| *message == phase),
                "{phase} is not told in order: {told:?}"
            );
        }
        for entry in sink.entries().iter().filter(|entry| {
            let message = entry.record.message().as_str();
            message.starts_with("engine store: ") || message.starts_with("store opening: ")
        }) {
            assert_eq!(entry.record.level(), Level::Debug);
            assert!(entry.record.facts().is_empty(), "{}", entry.record);
        }
    }

    #[test]
    fn a_logger_at_its_usual_level_keeps_none_of_the_phases() {
        covers!("ARC-081");
        let (engine, sink) = engine(&new_source(), Logger::DEFAULT_MAX_LEVEL);
        assert_eq!(
            block_on(engine.open_store()),
            Some(StoreState::Ready { created: true })
        );
        assert!(
            messages(&sink)
                .iter()
                .all(|message| !message.starts_with("engine store: ")
                    && !message.starts_with("store opening: ")),
            "{:?}",
            messages(&sink)
        );
    }
}
