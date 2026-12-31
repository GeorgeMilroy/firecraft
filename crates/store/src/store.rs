//! The store: opening (LOC-016, LOC-023, LOC-062, LOC-064), reading and writing the records of a
//! family (LOC-011, LOC-015, LOC-063), seal counts (LOC-012), and the epoch that fences a browser
//! tab that lost the store (ARC-045).
//!
//! A `Store` is used by one task at a time: every method that writes takes `&mut self`, so that a
//! sequence that reads and then writes is never interleaved with another (ARC-024), and writes to
//! a family wait while it is migrated (LOC-021). The engine holds it under the instance lock
//! (ARC-045).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::{Bound, RangeInclusive};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use firecraft_model::{Category, Error, ErrorCode, Level, Record, SecretBytes, StaticText, text};
use firecraft_ports::keys::{AUTHENTICATION_FAILED, KEY_ALREADY_EXISTS, NONCE_LEN, TAG_LEN};
use firecraft_ports::kv::PRECONDITION_FAILED;
use firecraft_ports::{
    Clock, CopyChange, DeviceKeyState, KeyId, KeyProtector, KeyRange, KvEntry, KvStore, Logger,
    MaybeSync, Precondition, Random, WholeBatch, WriteBatch,
};

use crate::errors::{
    self, FAMILY_NEEDS_MIGRATION, FAMILY_REFUSED, FAMILY_UNKNOWN, FORMAT_NEWER, KEY_NOT_CREATED,
    KEY_UNAVAILABLE, KEY_WRONG, META_REPLACEMENT_BLOCKED, MIGRATION_STOPPED, RECORD_READABLE,
    SAME_FAMILY, STORE_LOST, TAKEOVER_FAILED, TWO_META_GENERATIONS, WRONG_RECORD_KEY,
};
use crate::family::{Family, FamilySpec, Lookup};

use crate::layout::{
    COUNT_BOUND, Envelope, FIRST_STORE_FORMAT, META_FAMILY, META_SCHEMA, OwnRecord, Pointer,
    RECORDS, STORE_FORMAT, StoreKey, associated_data, decode_u32, decode_u64, envelope,
    generation_prefix, hashed_key, meta_prefix, ordered_key, parse_envelope, parse_key,
    parse_sequence, reserve,
};

mod clearing;
mod conditional;
mod format;
mod linked;
mod several;
mod stale_copy;
mod vault;
pub use conditional::Witness;
pub(crate) use format::Deleting;
pub use linked::StoredSize;
pub use several::Deletion;
pub use vault::SavedCredentials;

/// How many entries one scan asks for.
const PAGE: usize = 256;

/// Seals counted under each key.
type Seals = BTreeMap<KeyId, u64>;

/// How many records one batch of a migration or rewrite carries.
const COPY_CHUNK: usize = 64;

/// How many times, in all, opening tries to take the store over when another browser tab keeps
/// changing it meanwhile, before it gives up with [`errors::TAKEOVER_FAILED`] (ARC-045). Two tabs
/// that take the store over at the same moment each wait a time of their own before trying again
/// ([`takeover_wait`]); four waits are enough for two tabs to fall apart almost always (see
/// there), and keep a tab that will not succeed from making the user wait for more than about one
/// and a half seconds.
pub(crate) const TAKEOVER_ATTEMPTS: u32 = 5;

/// The longest wait before the second attempt at a takeover; each later wait may be twice as long
/// as the one before (100, 200, 400 and 800 ms at most, so at most 1.5 s in all).
///
/// A takeover reads the store twice and writes one batch. With a store of a few hundred records
/// that takes a few tens of milliseconds in a browser, so two tabs whose waits are drawn
/// uniformly from 100 ms collide again with a probability of about one in two or three at the
/// first retry, and less at each later one, as the span doubles: all four retries collide
/// with a probability below one in a hundred. A larger store takes longer and collides more
/// often, and then the doubling spans still separate the two tabs within the bound.
pub(crate) const TAKEOVER_FIRST_WAIT: Duration = Duration::from_millis(100);

/// The seals a takeover makes under the meta key: the epoch and the count that covers it
/// (ARC-045, LOC-012).
const TAKEOVER_SEALS: u64 = 2;

/// Whether a tab can still take the store over from a meta generation whose count stands at
/// `count`: every seal reserved before counts as made when the store is opened (LOC-012), so the
/// takeover's seals need a count of their own that stays below the bound (LOC-061).
fn takeover_fits(count: u64) -> bool {
    reserve(count, TAKEOVER_SEALS).is_some_and(|raised| raised < COUNT_BOUND)
}

/// How long a tab waits before attempt `attempt + 1` at a takeover, after `attempt` attempts
/// that met another tab's changes (ARC-045): a time drawn from `random`, so that two tabs that
/// started together wait differently, below [`TAKEOVER_FIRST_WAIT`] doubled `attempt - 1` times.
fn takeover_wait(random: &dyn Random, attempt: u32) -> Result<Duration, Error> {
    let first = u64::try_from(TAKEOVER_FIRST_WAIT.as_micros()).map_err(|_| errors::exhausted())?;
    let span = attempt
        .checked_sub(1)
        .and_then(|doublings| first.checked_shl(doublings))
        .filter(|span| *span > 0)
        .ok_or_else(errors::exhausted)?;
    let mut drawn = [0_u8; 8];
    random.fill(&mut drawn)?;
    let micros = u64::from_be_bytes(drawn)
        .checked_rem(span)
        .ok_or_else(errors::exhausted)?;
    Ok(Duration::from_micros(micros))
}

/// The ports the store works through. It holds no key (ARC-023), draws every nonce from `random`
/// (LOC-012), and waits only through `clock` (ARC-045).
#[derive(Clone)]
pub struct Ports {
    /// The records.
    pub kv: Arc<dyn KvStore>,
    /// The keys.
    pub keys: Arc<dyn KeyProtector>,
    /// Nonces, and the waits of a takeover that starts again.
    pub random: Arc<dyn Random>,
    /// The waits of a takeover that starts again (ARC-045).
    pub clock: Arc<dyn Clock>,
}

/// Where an opening tells each phase as it begins (ARC-081), so that an opening that never ends
/// can be placed: one record at [`Level::Debug`] per phase, of text written here only, with no
/// key, record, identifier or count (SEC-041). Nothing is kept unless the logger keeps that
/// level, and an opening given no logger tells nothing.
#[derive(Clone, Default)]
struct Phases(Option<Logger>);

impl Phases {
    fn begin(&self, phase: StaticText) {
        if let Some(logger) = &self.0 {
            logger.log(Record::new(Level::Debug, phase));
        }
    }
}

/// How the store keeps a second instance from writing (ARC-045).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fencing {
    /// The instance lock is exclusive for the life of the process (desktop): no epoch is kept.
    Exclusive,
    /// Opening takes the store over by raising the epoch `_meta/g<m>/epoch`, and every write
    /// applies only while the epoch is still this instance's (the web).
    Epoch,
}

/// The address of a record within its family (LOC-063).
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum RecordKey {
    /// The natural key of a record of a family found by natural key; for settings it is empty.
    Natural(Vec<u8>),
    /// The sequence number of a record of a family read in order, from 1.
    Sequence(u64),
}

impl fmt::Debug for RecordKey {
    // A natural key can be a project ID or a path, which is never shown (LOC-013, SEC-040).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Natural(key) => write!(f, "Natural(<{} bytes>)", key.len()),
            Self::Sequence(sequence) => write!(f, "Sequence({sequence})"),
        }
    }
}

/// One change of [`Store::write`].
pub enum Change<R> {
    /// Stores `R` at the key, replacing a readable record there.
    Put(RecordKey, R),
    /// Removes the readable record at the key, if there is one.
    Delete(RecordKey),
}

/// A stored record that fails authentication or is not valid for its schema version (LOC-015,
/// LOC-068): it is left in the store untouched, is not used as data, and is deleted only by
/// [`Store::delete_unreadable`]. Its store key reveals nothing (LOC-013).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UnreadableRecord {
    family: &'static str,
    key: String,
}

impl UnreadableRecord {
    /// The family.
    #[must_use]
    pub const fn family(&self) -> &'static str {
        self.family
    }

    /// The store key.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }
}

/// What [`Store::get`] found.
pub enum Found<R> {
    /// No record has the key.
    Missing,
    /// The record.
    Present(R),
    /// A record that cannot be read (LOC-015).
    Unreadable(UnreadableRecord),
}

/// A record of a [`Listing`].
pub struct Listed<R> {
    /// The sequence number, for a family read in order.
    pub sequence: Option<u64>,
    /// The bytes of its store key and its stored value (LOC-002).
    pub bytes: u64,
    /// The record.
    pub record: R,
}

/// Every record of a family, in the order of their store keys.
pub struct Listing<R> {
    /// The records that could be read.
    pub records: Vec<Listed<R>>,
    /// The records that could not (LOC-015).
    pub unreadable: Vec<UnreadableRecord>,
}

/// Why a family is refused and left untouched (LOC-023, LOC-066).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// The family identifier is not one this build knows.
    UnknownFamily,
    /// Its `current` or `next` names a schema version newer than this build's.
    NewerSchema {
        /// The newest schema version found.
        found: u32,
    },
    /// One of its records has an envelope version this build does not know.
    UnknownEnvelope,
    /// One of its pointer records cannot be read.
    UnreadablePointer,
    /// Its pointer records can be read but disagree: its `next` does not name the generation one
    /// after the one `current` names (LOC-021).
    InconsistentPointer,
    /// It holds records but has no `current` record.
    MissingPointer,
}

impl Refusal {
    fn text(self) -> StaticText {
        match self {
            Self::UnknownFamily => text!("unknown_family"),
            Self::NewerSchema { .. } => text!("newer_schema"),
            Self::UnknownEnvelope => text!("unknown_envelope"),
            Self::UnreadablePointer => text!("unreadable_pointer"),
            Self::InconsistentPointer => text!("inconsistent_pointer"),
            Self::MissingPointer => text!("missing_pointer"),
        }
    }

    fn error(self) -> Error {
        let error = Error::new(Category::Unsupported, FAMILY_REFUSED)
            .with_fact(text!("reason"), self.text());
        match self {
            Self::NewerSchema { found } => error.with_fact(text!("found"), found),
            _ => error,
        }
    }
}

/// The state of a family in the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FamilyStatus {
    /// Nothing is stored.
    Empty,
    /// Its records can be read and written.
    Ready {
        /// The live generation.
        generation: u32,
        /// Whether a migration or rewrite was interrupted: [`Store::migrate`] finishes it.
        interrupted: bool,
    },
    /// Its records are at an older schema version: [`Store::migrate`] carries them to this
    /// build's (LOC-021). Until then the family is not used.
    NeedsMigration {
        /// The stored schema version.
        from: u32,
        /// This build's.
        to: u32,
    },
    /// The family is left untouched (LOC-023).
    Refused(Refusal),
}

/// Why the migration of a family stopped (LOC-021): the code and category of the error that
/// stopped it, and the family it waits for when it waits for another one. It holds nothing of a
/// record, a key or a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Stopped {
    /// The code of the error that stopped the migration.
    pub code: ErrorCode,
    /// Its category.
    pub category: Category,
    /// The family whose migration must finish, or whose unreadable records must be deleted,
    /// before this one can go on; `None` when the family stopped on its own account.
    pub waits_for: Option<&'static str>,
}

impl Stopped {
    /// The reason `error` gives, for a family that waits for `waits_for` or for none.
    #[must_use]
    pub fn of(error: &Error, waits_for: Option<&'static str>) -> Self {
        Self {
            code: error.code(),
            category: error.category(),
            waits_for,
        }
    }
}

/// The pointer records of one family, as opened, and for a family read in order the highest
/// sequence number ever given in it (LOC-072); and, while its migration is stopped, why
/// (LOC-021).
#[derive(Clone, Copy, Debug, Default)]
struct FamilyState {
    current: Option<Pointer>,
    next: Option<Pointer>,
    highest: Option<u64>,
    refused: Option<Refusal>,
    stopped: Option<Stopped>,
}

/// What opening a stored record gave.
enum Opened {
    Plain(SecretBytes),
    /// The tag does not verify (LOC-015).
    Unauthentic,
    /// Too short to be a record.
    Malformed,
    /// An envelope version this build does not know (LOC-060).
    UnknownEnvelope,
}

/// Own records to put and delete in one batch; they are sealed when the batch is committed.
#[derive(Default)]
struct OwnChanges {
    puts: Vec<(OwnRecord, Vec<u8>)>,
    deletes: Vec<OwnRecord>,
}

impl OwnChanges {
    fn put(record: OwnRecord, plaintext: Vec<u8>) -> Self {
        Self {
            puts: vec![(record, plaintext)],
            deletes: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct GenerationStats {
    unknown_envelope: bool,
}

/// What a scan of the whole store found, before anything is decrypted.
#[derive(Debug, Default)]
struct Inventory {
    empty: bool,
    /// The own records, by meta generation and the rest of their key.
    own: BTreeMap<(u32, String), Vec<u8>>,
    /// Whether a key begins with `_meta/g` without a generation the layout writes.
    malformed_own: bool,
    /// The generations each family holds records of.
    families: BTreeMap<String, BTreeMap<u32, GenerationStats>>,
}

impl Inventory {
    async fn read(kv: &dyn KvStore) -> Result<Self, Error> {
        let mut inventory = Self {
            empty: true,
            ..Self::default()
        };
        let mut after: Option<Vec<u8>> = None;
        loop {
            let mut range = KeyRange::all();
            if let Some(after) = after.take() {
                range.start = Bound::Excluded(after);
            }
            let page = kv.scan(RECORDS, range, PAGE).await?;
            let Some((last, _)) = page.last() else {
                break;
            };
            after = Some(last.clone());
            inventory.empty = false;
            for (key, value) in page {
                match parse_key(&key) {
                    StoreKey::Own { meta, record } => {
                        inventory.own.insert((meta, record.to_owned()), value);
                    }
                    StoreKey::MalformedOwn => inventory.malformed_own = true,
                    StoreKey::Family {
                        family, generation, ..
                    } => {
                        let stats = inventory
                            .families
                            .entry(family.to_owned())
                            .or_default()
                            .entry(generation)
                            .or_default();
                        if parse_envelope(&value) == Envelope::Unknown {
                            stats.unknown_envelope = true;
                        }
                    }
                    StoreKey::Other => {}
                }
            }
        }
        Ok(inventory)
    }
}

/// The encrypted local store, on top of the `KvStore`, `KeyProtector` and `Random` ports.
pub struct Store {
    ports: Ports,
    known: Vec<FamilySpec>,
    fencing: Fencing,
    /// The live meta generation.
    meta: u32,
    /// Its reserved seal count.
    meta_reserved: u64,
    /// The epoch value, if the record exists.
    epoch: Option<u64>,
    /// The epoch record's bytes as last read or written: what this instance holds (ARC-045).
    epoch_sealed: Option<Vec<u8>>,
    /// The pointer records of every family that has any.
    families: BTreeMap<String, FamilyState>,
    /// The seals counted under each key: every reserved seal of a stored count, and every seal
    /// this process made since (LOC-012).
    used: BTreeMap<KeyId, u64>,
    /// Why this instance must not write, when it opened the store without taking it over: the
    /// store is read, and every change is refused with this error (ARC-045, LOC-023).
    not_held: Option<Error>,
    /// Whether this instance made the pre-migration copy: the migrated store has then not yet
    /// been opened, and the copy is kept whatever else it migrates (LOC-022).
    made_copy: bool,
    /// The store format version of `_meta/g<m>/format` (LOC-064).
    format: u32,
    /// Whether the store is of an older format that this instance, which holds it, brings to
    /// [`STORE_FORMAT`] in the first batch it commits, after the copy of LOC-022 is complete
    /// (LOC-072, ADR-0018).
    upgrade_due: bool,
    /// Where the phases are told while the store is being opened; nothing once it is open.
    phases: Phases,
    /// Whether the fence refused a change of this instance ([`Store::is_lost`]).
    lost: AtomicBool,
}

impl fmt::Debug for Store {
    // Generations, counts and family states only: nothing here is a key, a record or a natural
    // key (SEC-040).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store")
            .field("format", &self.format)
            .field("meta", &self.meta)
            .field("meta_reserved", &self.meta_reserved)
            .field("fencing", &self.fencing)
            .field("families", &self.families)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Opens the store of `ports`, which may hold records of `families`, creating it when there
    /// is none.
    ///
    /// A new store is made only when the store holds no record at all: then the device's keys
    /// are created if the keychain reports that they do not exist, and the first batch writes
    /// `_meta/g1/format` and `_meta/g1/count` (LOC-062, LOC-064). An existing store is opened
    /// without writing anything until every check has passed (LOC-016, LOC-023); then, with
    /// [`Fencing::Epoch`], it is taken over (ARC-045) and read again, the meta key is replaced
    /// if no later takeover would fit below its bound (LOC-061), records of generations no
    /// pointer names are deleted (LOC-066), keys of no generation are dropped (LOC-067), and a
    /// pre-migration copy is removed once nothing is left to migrate (LOC-022). Every seal
    /// reserved before counts as made (LOC-012).
    ///
    /// A store whose meta key must be replaced before it can be taken over, while a pointer
    /// record cannot be read (LOC-061), is opened to be read only: the other families are read
    /// as usual (LOC-023), and [`Store::write_refusal`] gives the reason every change is
    /// refused.
    ///
    /// # Errors
    ///
    /// - [`errors::KEY_NOT_FOUND`], [`errors::KEY_UNAVAILABLE`] (with its cause) or
    ///   [`errors::KEY_WRONG`]: the saved data cannot be read, and nothing was changed (LOC-016);
    /// - [`errors::FORMAT_NEWER`], [`errors::FORMAT_UNREADABLE`],
    ///   [`errors::TWO_META_GENERATIONS`] or [`errors::META_DAMAGED`]: the store is refused
    ///   and left untouched (LOC-023);
    /// - an error of a port.
    pub async fn open(
        ports: Ports,
        families: &[FamilySpec],
        fencing: Fencing,
    ) -> Result<Self, Error> {
        Self::open_telling(ports, families, fencing, None).await
    }

    /// [`Store::open`], telling `logger` each phase of the opening as it begins, at
    /// [`Level::Debug`] (ARC-081): a logger that does not keep that level keeps nothing of it.
    ///
    /// # Errors
    ///
    /// As [`Store::open`].
    pub async fn open_logged(
        ports: Ports,
        families: &[FamilySpec],
        fencing: Fencing,
        logger: &Logger,
    ) -> Result<Self, Error> {
        Self::open_telling(ports, families, fencing, Some(logger.clone())).await
    }

    async fn open_telling(
        ports: Ports,
        families: &[FamilySpec],
        fencing: Fencing,
        logger: Option<Logger>,
    ) -> Result<Self, Error> {
        let phases = Phases(logger);
        for (index, spec) in families.iter().enumerate() {
            if families
                .iter()
                .take(index)
                .any(|other| other.id() == spec.id())
            {
                return Err(errors::error(Category::InvalidInput, FAMILY_UNKNOWN));
            }
        }
        let mut attempt = 0_u32;
        // The seals of every attempt whose batch did not commit: the next attempt counts them,
        // so that this process still counts every seal it made (LOC-012).
        let mut carried = Seals::new();
        loop {
            phases.begin(text!("store opening: attempt"));
            match Self::open_once(&ports, families, fencing, &mut carried, &phases).await {
                // Another tab changed the store while this one took it over: this tab waits a
                // time of its own and starts again, a bounded number of times (ARC-045).
                Err(error) if error.code() == PRECONDITION_FAILED => {
                    attempt = attempt.saturating_add(1);
                    if attempt >= TAKEOVER_ATTEMPTS {
                        return Err(errors::error(Category::Conflict, TAKEOVER_FAILED));
                    }
                    let wait = takeover_wait(&*ports.random, attempt)?;
                    phases.begin(text!("store opening: waiting to take over again"));
                    ports.clock.sleep(wait).await;
                }
                Ok(mut store) => {
                    phases.begin(text!("store opening: opened"));
                    store.phases = Phases::default();
                    return Ok(store);
                }
                Err(error) => {
                    phases.begin(text!("store opening: failed"));
                    return Err(error);
                }
            }
        }
    }

    async fn open_once(
        ports: &Ports,
        families: &[FamilySpec],
        fencing: Fencing,
        carried: &mut Seals,
        phases: &Phases,
    ) -> Result<Self, Error> {
        phases.begin(text!("store opening: looking for a record"));
        let empty = ports.kv.scan(RECORDS, KeyRange::all(), 1).await?.is_empty();
        phases.begin(text!("store opening: reading the device key's state"));
        match ports.keys.state().await? {
            DeviceKeyState::Unavailable(cause) => return Err(errors::key_unavailable(cause)),
            // The store exists: a new key would make it unreadable for good (LOC-062).
            DeviceKeyState::Absent if !empty => return Err(errors::key_not_found()),
            DeviceKeyState::Absent => {
                phases.begin(text!("store opening: creating the device key"));
                // Another tab may have made the key since its state was read: that one is used
                // (LOC-062). The state is read once more, never in a loop.
                let existed = match ports.keys.create().await {
                    Err(error) if error.code() == KEY_ALREADY_EXISTS => Some(error),
                    created => created.map(|()| None)?,
                };
                match ports.keys.state().await? {
                    DeviceKeyState::Ready => {}
                    DeviceKeyState::Unavailable(cause) => {
                        return Err(errors::key_unavailable(cause));
                    }
                    DeviceKeyState::Absent => {
                        return Err(existed.unwrap_or_else(|| {
                            errors::error(Category::Internal, KEY_NOT_CREATED)
                        }));
                    }
                }
                Self::create(ports, families, fencing, carried, phases).await?;
            }
            DeviceKeyState::Ready if empty => {
                Self::create(ports, families, fencing, carried, phases).await?;
            }
            DeviceKeyState::Ready => {}
        }
        Self::open_existing(ports, families, fencing, carried, phases).await
    }

    fn empty(
        ports: &Ports,
        families: &[FamilySpec],
        fencing: Fencing,
        meta: u32,
        phases: &Phases,
    ) -> Self {
        Self {
            ports: ports.clone(),
            known: families.to_vec(),
            fencing,
            meta,
            meta_reserved: 0,
            epoch: None,
            epoch_sealed: None,
            families: BTreeMap::new(),
            used: BTreeMap::new(),
            not_held: None,
            made_copy: false,
            format: STORE_FORMAT,
            upgrade_due: false,
            phases: phases.clone(),
            lost: AtomicBool::new(false),
        }
    }

    /// Whether the epoch this instance holds was found to be no longer the store's (ARC-045):
    /// some change of it failed with [`errors::STORE_LOST`], and every later one will. An
    /// instance that still holds the lock opens the store again.
    #[must_use]
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }

    /// The error of a change that the fence refused, which this instance remembers.
    fn found_lost(&self) -> Error {
        self.lost.store(true, Ordering::SeqCst);
        errors::error(Category::Conflict, STORE_LOST)
    }

    /// The first batch of a new store (LOC-064): the format and a count of one step, which
    /// covers the batch's own seals. It applies only while no format record exists, so two
    /// instances cannot both create the store; the seals of a batch that did not commit go to
    /// `carried` (LOC-012).
    async fn create(
        ports: &Ports,
        families: &[FamilySpec],
        fencing: Fencing,
        carried: &mut Seals,
        phases: &Phases,
    ) -> Result<(), Error> {
        phases.begin(text!("store opening: creating the store"));
        let mut store = Self::empty(ports, families, fencing, 1, phases);
        store.count_carried(carried);
        ports.keys.prepare(KeyId::Meta { generation: 1 }).await?;
        let batch = WriteBatch::new().require(RECORDS, OwnRecord::Format.key(1).into_bytes(), None);
        let format = OwnChanges::put(OwnRecord::Format, STORE_FORMAT.to_be_bytes().to_vec());
        let created = store.commit(batch, format).await;
        store.carry_on_error(created, carried)
    }

    /// Opens a store that exists. Every seal made by an attempt whose batch did not commit goes
    /// to `carried`, and each store this attempt reads counts the seals `carried` holds
    /// (LOC-012).
    async fn open_existing(
        ports: &Ports,
        families: &[FamilySpec],
        fencing: Fencing,
        carried: &mut Seals,
        phases: &Phases,
    ) -> Result<Self, Error> {
        let (mut store, mut inventory) =
            Self::load(ports, families, fencing, carried, phases).await?;
        if fencing == Fencing::Epoch {
            let count = inventory
                .own
                .get(&(store.meta, String::from("count")))
                .cloned();
            phases.begin(text!("store opening: taking the store over"));
            let taken = store.take_over(count).await;
            match taken {
                // The store cannot be taken over now: it is read, and changes are refused with
                // the reason (LOC-023, LOC-061, ARC-045).
                Err(error) if error.code() == META_REPLACEMENT_BLOCKED => {
                    store.not_held = Some(error);
                    return Ok(store);
                }
                other => store.carry_on_error(other, carried)?,
            }
            let held = store.epoch_sealed.take();
            let meta = KeyId::Meta {
                generation: store.meta,
            };
            let taken = (store.meta_reserved, store.used.get(&meta).copied());
            // The tab that held the store may have raised a count meanwhile, so everything is
            // read again before anything is sealed (ARC-045).
            phases.begin(text!("store opening: reading the store again"));
            let (mut again, inventory_again) =
                Self::load(ports, families, fencing, carried, phases).await?;
            if again.epoch_sealed != held {
                return Err(firecraft_ports::kv::precondition_failed());
            }
            // The count of the meta generation is the one this takeover wrote, which no other
            // tab can have changed since: the seals this process made are then known exactly,
            // and the start uses one step of the count, not two (ADR-0013 decision 6).
            if let (reserved, Some(used)) = taken
                && again.meta == meta.generation()
                && again.meta_reserved == reserved
                && used <= reserved
            {
                again.used.insert(meta, used);
            }
            store = again;
            inventory = inventory_again;
            // Holding the store, this tab makes room before anything else, so that no own
            // record is written where a later takeover would not fit (LOC-061).
            phases.begin(text!("store opening: making room under the meta key"));
            let room = store.make_meta_room(1).await;
            match room {
                // Every change will be refused with the reason, and the store is read.
                Err(error) if error.code() == META_REPLACEMENT_BLOCKED => {}
                other => store.carry_on_error(other, carried)?,
            }
        }
        // A store of an older format is brought to this build's before anything else is written
        // (LOC-072, ADR-0018). When a family needs migrating, the format goes with the first
        // batch of its migration, and the clean-up waits for the next start, so that nothing is
        // written before that batch: a crash between them would otherwise leave a copy that the
        // migration takes for one left by a migration that finished (LOC-022).
        store.upgrade_due = store.format < STORE_FORMAT && store.not_held.is_none();
        if store.upgrade_due && !store.migration_pending() && store.write_refusal().is_none() {
            let upgraded = store.upgrade().await;
            store.carry_on_error(upgraded, carried)?;
        }
        if !store.upgrade_due {
            phases.begin(text!("store opening: cleaning up"));
            let cleaned = store.clean_up(&inventory).await;
            store.carry_on_error(cleaned, carried)?;
            let kept = store.keep_vault().await;
            store.carry_on_error(kept, carried)?;
        }
        phases.begin(text!("store opening: settling the copy before a migration"));
        let settled = store.settle_backup().await;
        store.carry_on_error(settled, carried)?;
        Ok(store)
    }

    /// Adds the seals of `carried` to what this store counts: seals that an earlier attempt of
    /// this process made in a batch that did not commit, which no stored count covers
    /// (LOC-012).
    fn count_carried(&mut self, carried: &Seals) {
        for (key, seals) in carried {
            let used = self.used.entry(*key).or_insert(0);
            *used = used.saturating_add(*seals);
        }
    }

    /// `result`; when it is an error, first adds to `carried` every seal this store counts
    /// above the counts it knows to be committed, so that the next attempt of the same opening
    /// still counts them (LOC-012).
    fn carry_on_error<T>(&self, result: Result<T, Error>, carried: &mut Seals) -> Result<T, Error> {
        if result.is_err() {
            for (key, seals) in self.unstored() {
                let total = carried.entry(key).or_insert(0);
                *total = total.saturating_add(seals);
            }
        }
        result
    }

    /// The seals counted under each key above the count this store knows to be committed for
    /// it: those of batches that did not commit. A key with no committed count, such as that of
    /// a meta generation whose replacement failed, has all its seals here.
    fn unstored(&self) -> Seals {
        self.used
            .iter()
            .filter_map(|(key, used)| {
                let committed = match *key {
                    KeyId::Meta { generation } if generation == self.meta => self.meta_reserved,
                    KeyId::Meta { .. } => 0,
                    KeyId::Family { family, generation } => self
                        .known
                        .iter()
                        .filter(|spec| spec.key_family() == family)
                        .filter_map(|spec| self.families.get(spec.id()))
                        .flat_map(|state| [state.current, state.next])
                        .flatten()
                        .filter(|pointer| pointer.generation == generation)
                        .map(|pointer| pointer.count)
                        .max()
                        .unwrap_or(0),
                };
                let above = used.saturating_sub(committed);
                (above > 0).then_some((*key, above))
            })
            .collect()
    }

    /// Reads the whole store and opens its own records, writing nothing (LOC-016, LOC-023).
    /// The store counts every seal reserved before, and those of `carried` (LOC-012).
    async fn load(
        ports: &Ports,
        families: &[FamilySpec],
        fencing: Fencing,
        carried: &Seals,
        phases: &Phases,
    ) -> Result<(Self, Inventory), Error> {
        phases.begin(text!("store opening: reading every record"));
        let inventory = Inventory::read(&*ports.kv).await?;
        // A newer format may lay its own records out differently, so the format records are
        // read before the layout of the others is judged (LOC-023).
        phases.begin(text!("store opening: checking the format"));
        Self::refuse_newer_format(ports, families, fencing, &inventory, phases).await?;
        if inventory.malformed_own {
            return Err(errors::format_unreadable());
        }
        let generations: BTreeSet<u32> = inventory.own.keys().map(|(meta, _)| *meta).collect();
        let meta = match (generations.first(), generations.len()) {
            (Some(meta), 1) => *meta,
            (_, 0) => return Err(errors::format_unreadable()),
            _ => return Err(errors::error(Category::Internal, TWO_META_GENERATIONS)),
        };
        phases.begin(text!("store opening: opening the store's own records"));
        let mut store = Self::empty(ports, families, fencing, meta, phases);
        let mut format_found = false;
        let mut count_found = false;
        // The format record first: whether this device's key opens the store is decided by it
        // alone (LOC-023), before any other own record is judged.
        let is_format = |name: &String| name == "format";
        let ordered = inventory
            .own
            .iter()
            .filter(|((_, name), _)| is_format(name))
            .chain(
                inventory
                    .own
                    .iter()
                    .filter(|((_, name), _)| !is_format(name)),
            );
        if !inventory.own.keys().any(|(_, name)| is_format(name)) {
            return Err(errors::format_unreadable());
        }
        for ((_, name), stored) in ordered {
            let record = match name.as_str() {
                "format" => OwnRecord::Format,
                "count" => OwnRecord::Count,
                "epoch" => OwnRecord::Epoch,
                other => match (
                    other.strip_prefix("current/"),
                    other.strip_prefix("next/"),
                    other.strip_prefix("highest/"),
                ) {
                    (Some(family), _, _) => OwnRecord::Current(family.to_owned()),
                    (_, Some(family), _) => OwnRecord::Next(family.to_owned()),
                    // Format 2 adds the highest sequence number of a family (LOC-072), which
                    // format 1 does not define.
                    (_, _, Some(family)) if store.format >= STORE_FORMAT => {
                        OwnRecord::Highest(family.to_owned())
                    }
                    // No format defines another own record.
                    _ => return Err(errors::damaged()),
                },
            };
            let opened = store.open_own(&record, stored).await?;
            match record {
                OwnRecord::Format => {
                    format_found = true;
                    let plain = match opened {
                        Opened::Plain(plain) => plain,
                        // The key that was read does not open the store (LOC-016, LOC-023).
                        Opened::Unauthentic => {
                            return Err(errors::error(Category::Auth, KEY_WRONG));
                        }
                        Opened::Malformed | Opened::UnknownEnvelope => {
                            return Err(errors::format_unreadable());
                        }
                    };
                    match decode_u32(plain.expose()) {
                        Some(version) if version > STORE_FORMAT => {
                            return Err(errors::error(Category::Unsupported, FORMAT_NEWER)
                                .with_fact(text!("found"), version));
                        }
                        Some(version) if version >= FIRST_STORE_FORMAT => store.format = version,
                        _ => return Err(errors::format_unreadable()),
                    }
                }
                OwnRecord::Count => {
                    count_found = true;
                    store.meta_reserved = plain_u64(opened).ok_or_else(errors::damaged)?;
                }
                OwnRecord::Epoch => {
                    store.epoch = Some(plain_u64(opened).ok_or_else(errors::damaged)?);
                    store.epoch_sealed = Some(stored.clone());
                }
                OwnRecord::Current(family) | OwnRecord::Next(family) => {
                    let is_next = name.starts_with("next/");
                    let pointer = match opened {
                        Opened::Plain(plain) => Pointer::decode(plain.expose()),
                        _ => None,
                    };
                    let state = store.families.entry(family).or_default();
                    match (pointer, is_next) {
                        (None, _) => state.refused = Some(Refusal::UnreadablePointer),
                        (Some(pointer), false) => state.current = Some(pointer),
                        (Some(pointer), true) => state.next = Some(pointer),
                    }
                }
                OwnRecord::Highest(family) => {
                    let state = store.families.entry(family).or_default();
                    // A number below 1 was never given (LOC-063). A record that cannot be read
                    // refuses its family as a pointer would: a new record could otherwise take
                    // a number already given, and replacing the meta key would delete it.
                    match plain_u64(opened).filter(|highest| *highest >= 1) {
                        Some(highest) => state.highest = Some(highest),
                        None => state.refused = Some(Refusal::UnreadablePointer),
                    }
                }
            }
        }
        if !format_found {
            return Err(errors::format_unreadable());
        }
        if !count_found {
            return Err(errors::damaged());
        }
        store
            .used
            .insert(KeyId::Meta { generation: meta }, store.meta_reserved);
        for family in inventory.families.keys() {
            store.families.entry(family.clone()).or_default();
        }
        let ids: Vec<String> = store.families.keys().cloned().collect();
        for id in ids {
            store.judge(&id, &inventory);
        }
        store.count_carried(carried);
        Ok((store, inventory))
    }

    /// Refuses the store when any `format` record that opens names a newer format than this
    /// build's (LOC-023). A record that does not open is judged later, with the others.
    async fn refuse_newer_format(
        ports: &Ports,
        families: &[FamilySpec],
        fencing: Fencing,
        inventory: &Inventory,
        phases: &Phases,
    ) -> Result<(), Error> {
        for ((meta, name), stored) in &inventory.own {
            if name != "format" {
                continue;
            }
            let reader = Self::empty(ports, families, fencing, *meta, phases);
            // A keychain that cannot be used ends the opening here (LOC-016): passing over it
            // would leave the format unchecked if the keychain answered the next call. Any
            // other record that does not open is judged later, as said above.
            let plain = match reader.open_own(&OwnRecord::Format, stored).await {
                Ok(Opened::Plain(plain)) => plain,
                Err(error) if error.code() == KEY_UNAVAILABLE => return Err(error),
                Ok(_) | Err(_) => continue,
            };
            if let Some(version) = decode_u32(plain.expose())
                && version > STORE_FORMAT
            {
                return Err(errors::error(Category::Unsupported, FORMAT_NEWER)
                    .with_fact(text!("found"), version));
            }
        }
        Ok(())
    }

    /// Decides whether a family is refused (LOC-023), and counts every seal its pointers
    /// reserved as made (LOC-012).
    fn judge(&mut self, id: &str, inventory: &Inventory) {
        let spec = self.known.iter().copied().find(|spec| spec.id() == id);
        let Some(state) = self.families.get_mut(id) else {
            return;
        };
        if state.refused.is_some() {
            return;
        }
        let Some(spec) = spec else {
            state.refused = Some(Refusal::UnknownFamily);
            return;
        };
        let Some(current) = state.current else {
            state.refused = Some(Refusal::MissingPointer);
            return;
        };
        // A migration or rewrite writes the generation one after the live one (LOC-021); any
        // other `next` would have it write over a generation that holds records.
        if state
            .next
            .is_some_and(|next| Some(next.generation) != current.generation.checked_add(1))
        {
            state.refused = Some(Refusal::InconsistentPointer);
            return;
        }
        let newest = state.next.map_or(current.schema_version, |next| {
            next.schema_version.max(current.schema_version)
        });
        if newest > spec.schema_version() {
            state.refused = Some(Refusal::NewerSchema { found: newest });
            return;
        }
        let unknown_envelope = inventory
            .families
            .get(id)
            .is_some_and(|generations| generations.values().any(|stats| stats.unknown_envelope));
        if unknown_envelope {
            state.refused = Some(Refusal::UnknownEnvelope);
            return;
        }
        let family = spec.key_family();
        for pointer in [Some(current), state.next].into_iter().flatten() {
            self.used.insert(
                KeyId::Family {
                    family,
                    generation: pointer.generation,
                },
                pointer.count,
            );
        }
    }

    /// Raises the epoch by one (ARC-045). The batch applies only while the count record holds
    /// the bytes read at open: every takeover and every raise of the count changes them, so a
    /// takeover that meets another tab's change starts again instead of writing a count lower
    /// than that tab's (LOC-012).
    ///
    /// Nothing that rewrites a pointer record is committed before the store is taken: the tab
    /// that holds it may raise a family's count after this one read it, and only the reading
    /// again after the takeover sees that (ARC-045). Room for the meta key is made afterwards,
    /// by the new holder. Only when no takeover fits below the bound in this meta generation is
    /// the replacement of the meta key itself the takeover (LOC-061): conditional on the same
    /// count bytes, it is safe because no tab writes an own record of a generation whose count
    /// stands there, other than by a replacement, which moves the count record
    /// ([`Store::make_meta_room`]).
    async fn take_over(&mut self, count: Option<Vec<u8>>) -> Result<(), Error> {
        let value = self
            .epoch
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(errors::exhausted)?;
        let Some(count) = count else {
            return Err(errors::damaged());
        };
        if !takeover_fits(self.meta_reserved) {
            return self
                .replace(Some(Takeover {
                    epoch: value,
                    count,
                }))
                .await;
        }
        let batch = WriteBatch::new().require(
            RECORDS,
            OwnRecord::Count.key(self.meta).into_bytes(),
            Some(count),
        );
        self.commit(
            batch,
            OwnChanges::put(OwnRecord::Epoch, value.to_be_bytes().to_vec()),
        )
        .await
    }

    /// Deletes the records of generations that neither `current` nor `next` names, in families
    /// whose pointers were opened and that are not refused (LOC-066), then drops the keys of
    /// generations that hold no record (LOC-067).
    async fn clean_up(&mut self, inventory: &Inventory) -> Result<(), Error> {
        for (id, generations) in &inventory.families {
            let Some(state) = self.families.get(id).copied() else {
                continue;
            };
            let Some(current) = state.current else {
                continue;
            };
            if state.refused.is_some() {
                continue;
            }
            for generation in generations.keys() {
                let named = *generation == current.generation
                    || state
                        .next
                        .is_some_and(|next| next.generation == *generation);
                if !named {
                    self.phases.begin(text!(
                        "store opening: deleting a generation no pointer names"
                    ));
                    self.delete_prefix(&generation_prefix(id, *generation))
                        .await?;
                }
            }
        }
        // Under a passphrase the key of generation 1 of a family with no `current` record was
        // made by the setting or by an unlock, and is kept (LOC-067, ADR-0018 decision 5).
        let keeps_first = self.vault_unlocked().await?;
        for spec in self.known.clone() {
            let state = self.families.get(spec.id()).copied().unwrap_or_default();
            if matches!(
                state.refused,
                Some(Refusal::UnreadablePointer | Refusal::MissingPointer)
            ) {
                // Which generations hold records is not known for sure: keep every key.
                continue;
            }
            let mut live: BTreeSet<u32> = [state.current, state.next]
                .into_iter()
                .flatten()
                .map(|pointer| pointer.generation)
                .collect();
            if keeps_first && live.is_empty() {
                live.insert(1);
            }
            if state.refused.is_some()
                && let Some(generations) = inventory.families.get(spec.id())
            {
                live.extend(generations.keys());
            }
            self.phases.begin(text!(
                "store opening: dropping the keys of a family's old generations"
            ));
            self.ports
                .keys
                .retain(
                    Some(spec.key_family()),
                    live.into_iter().collect(),
                    self.copy_fence(),
                )
                .await
                .map_err(|error| self.fenced_copy_error(error))?;
        }
        self.phases
            .begin(text!("store opening: dropping the old meta keys"));
        self.ports
            .keys
            .retain(None, vec![self.meta], self.copy_fence())
            .await
            .map_err(|error| self.fenced_copy_error(error))
    }

    /// Removes the pre-migration copy once the store opened with nothing left to migrate
    /// (LOC-022). The copy stays while any family, known to this build or not, has a `next`
    /// record, is refused or needs migrating: a build that refuses a family cannot tell whether
    /// another build's migration of it is finished. On the web it is removed only by the tab
    /// that holds the store.
    async fn settle_backup(&self) -> Result<(), Error> {
        let pending = self.families.iter().any(|(id, state)| {
            state.next.is_some()
                || state.refused.is_some()
                || matches!(self.status(id), FamilyStatus::NeedsMigration { .. })
        });
        // A copy this instance made, to bring the store to this format, belongs to a store that
        // has not yet been opened since (LOC-022, LOC-072).
        if pending || self.not_held.is_some() || self.made_copy {
            return Ok(());
        }
        self.phases.begin(text!(
            "store opening: looking for the copy before a migration"
        ));
        if !self.ports.kv.has_backup().await? {
            return Ok(());
        }
        self.phases
            .begin(text!("store opening: removing the copy before a migration"));
        match self.ports.kv.remove_backup(self.copy_fence()).await {
            // A tab that has lost the store leaves the copy to the one that holds it, which may
            // have just made it for its own migration (ARC-045): its next write says why.
            Err(error) if self.fencing == Fencing::Epoch && error.code() == PRECONDITION_FAILED => {
                Ok(())
            }
            other => other,
        }
    }

    /// The condition that fences making and removing the pre-migration copy (LOC-022), and the
    /// key protector's deletion of keys (`forget`, `retain`, LOC-067): on
    /// [`Fencing::Epoch`], that the epoch record still holds what this instance holds, checked
    /// in the same transaction as every step that writes the copy (ARC-045); none where the
    /// instance lock is exclusive.
    fn copy_fence(&self) -> Option<Precondition> {
        (self.fencing == Fencing::Epoch).then(|| Precondition {
            table: RECORDS,
            key: OwnRecord::Epoch.key(self.meta).into_bytes(),
            expected: self.epoch_sealed.clone(),
        })
    }

    /// `error`, or [`errors::STORE_LOST`] when it is the fence of [`Store::copy_fence`] that did
    /// not hold.
    fn fenced_copy_error(&self, error: Error) -> Error {
        if self.fencing == Fencing::Epoch && error.code() == PRECONDITION_FAILED {
            self.found_lost()
        } else {
            error
        }
    }

    /// The state of the family `id`.
    #[must_use]
    pub fn status(&self, id: &str) -> FamilyStatus {
        let Some(state) = self.families.get(id) else {
            return FamilyStatus::Empty;
        };
        if let Some(refusal) = state.refused {
            return FamilyStatus::Refused(refusal);
        }
        let Some(current) = state.current else {
            return FamilyStatus::Empty;
        };
        let build = self
            .known
            .iter()
            .find(|spec| spec.id() == id)
            .map_or(current.schema_version, |spec| spec.schema_version());
        if current.schema_version < build {
            FamilyStatus::NeedsMigration {
                from: current.schema_version,
                to: build,
            }
        } else {
            FamilyStatus::Ready {
                generation: current.generation,
                interrupted: state.next.is_some(),
            }
        }
    }

    /// Why every change to this store is refused, if it is: an instance that opened the store
    /// without taking it over, or whose meta key must be replaced and cannot be while a pointer
    /// record cannot be read (LOC-061, LOC-023, ARC-045). The store can still be read.
    #[must_use]
    pub fn write_refusal(&self) -> Option<Error> {
        if let Some(error) = &self.not_held {
            return Some(error.clone());
        }
        let room = self
            .raise(
                KeyId::Meta {
                    generation: self.meta,
                },
                self.meta_reserved,
                2,
            )
            .ok()?
            .unwrap_or(self.meta_reserved);
        (!takeover_fits(room) && self.replacement_blocked()).then(Self::blocked)
    }

    /// Refuses a change while this instance does not hold the store.
    fn writable(&self) -> Result<(), Error> {
        self.not_held.clone().map_or(Ok(()), Err)
    }

    fn blocked() -> Error {
        errors::error(Category::Conflict, META_REPLACEMENT_BLOCKED)
    }

    /// Whether replacing the meta key would delete a pointer record that cannot be read.
    fn replacement_blocked(&self) -> bool {
        self.families
            .values()
            .any(|state| state.refused == Some(Refusal::UnreadablePointer))
    }

    /// The live meta generation (LOC-064).
    #[must_use]
    pub const fn meta_generation(&self) -> u32 {
        self.meta
    }

    /// The epoch this instance holds the store by, where one fences it: a tab's (ARC-045). An
    /// activity entry names it as the instance that began it (JOB-120).
    #[must_use]
    pub const fn epoch(&self) -> Option<u64> {
        self.epoch
    }

    /// The reserved seal count of the live meta generation (LOC-012).
    #[must_use]
    pub const fn meta_count(&self) -> u64 {
        self.meta_reserved
    }

    /// The seals this instance counts under `key`: every seal reserved before it opened the
    /// store, and every seal this process made since (LOC-012).
    #[cfg(test)]
    pub(crate) fn seals_counted(&self, key: KeyId) -> u64 {
        self.used.get(&key).copied().unwrap_or(0)
    }

    /// The `current` pointer of the family `id`, if it has one: its generation, schema version
    /// and reserved seal count (LOC-064).
    #[must_use]
    pub fn current(&self, id: &str) -> Option<Pointer> {
        self.families.get(id).and_then(|state| state.current)
    }

    /// The `next` pointer of the family `id`, while a migration or rewrite is unfinished.
    #[must_use]
    pub fn next(&self, id: &str) -> Option<Pointer> {
        self.families.get(id).and_then(|state| state.next)
    }

    /// Why the migration of the family `id` stopped, while it has not finished (LOC-021): kept
    /// by [`crate::migrations::migrate`] in this instance, so that the reason can be shown
    /// beside the family, and no longer given once the family is migrated.
    #[must_use]
    pub fn stopped(&self, id: &str) -> Option<Stopped> {
        let state = self.families.get(id)?;
        let unfinished =
            state.next.is_some() || matches!(self.status(id), FamilyStatus::NeedsMigration { .. });
        state.stopped.filter(|_| unfinished)
    }

    /// Keeps why the migration of the family `id` stopped, or forgets it with `None`.
    pub(crate) fn set_stopped(&mut self, id: &str, stopped: Option<Stopped>) {
        if let Some(state) = self.families.get_mut(id) {
            state.stopped = stopped;
        }
    }

    fn declared<F: Family>(&self) -> Result<FamilySpec, Error> {
        if self.known.contains(&F::SPEC) {
            Ok(F::SPEC)
        } else {
            Err(errors::error(Category::InvalidInput, FAMILY_UNKNOWN))
        }
    }

    fn state(&self, id: &str) -> FamilyState {
        self.families.get(id).copied().unwrap_or_default()
    }

    /// The family's state, if it can be used as data now.
    fn usable(&self, spec: FamilySpec) -> Result<FamilyState, Error> {
        self.unusable(spec.id())
            .map_or_else(|| Ok(self.state(spec.id())), Err)
    }

    /// Why the records of the family `id` can be neither read nor written now, if they cannot: it
    /// is refused (LOC-023), or waits for its migration (LOC-021).
    #[must_use]
    pub fn unusable(&self, id: &str) -> Option<Error> {
        match self.status(id) {
            FamilyStatus::Refused(refusal) => Some(refusal.error()),
            FamilyStatus::NeedsMigration { .. } => {
                Some(errors::error(Category::Conflict, FAMILY_NEEDS_MIGRATION))
            }
            FamilyStatus::Empty | FamilyStatus::Ready { .. } => None,
        }
    }

    /// Why the family `id` can be neither read nor cleared, if it is refused (LOC-023).
    #[must_use]
    pub fn refusal(&self, id: &str) -> Option<Error> {
        match self.status(id) {
            FamilyStatus::Refused(refusal) => Some(refusal.error()),
            _ => None,
        }
    }

    /// Whether the records of the family `id` can be read and written now: it is one of this
    /// store's, neither refused (LOC-023) nor waiting for its migration (LOC-021).
    #[must_use]
    pub fn is_usable(&self, id: &str) -> bool {
        self.knows(id) && self.unusable(id).is_none()
    }

    /// How many kinds of saved data that this build does not know hold a record (LOC-023). They
    /// are told by the store keys alone: nothing of them is read.
    ///
    /// # Errors
    ///
    /// An error of the `KvStore` port.
    pub async fn unknown_families(&self) -> Result<u64, Error> {
        let mut found = 0_u64;
        let known = |id: &str| crate::FAMILIES.iter().any(|spec| spec.id() == id);
        let ids = self.families.keys();
        for id in ids.filter(|id| !self.knows(id) && !known(id)) {
            let range = KeyRange::prefix(format!("{id}/").as_bytes());
            if !self.ports.kv.scan(RECORDS, range, 1).await?.is_empty() {
                found = found.saturating_add(1);
            }
        }
        Ok(found)
    }

    /// The family's state, if it is not refused.
    fn not_refused(&self, spec: FamilySpec) -> Result<FamilyState, Error> {
        match self.status(spec.id()) {
            FamilyStatus::Refused(refusal) => Err(refusal.error()),
            _ => Ok(self.state(spec.id())),
        }
    }

    /// The store key of `key` in generation `generation` of `spec` (LOC-063).
    async fn store_key(
        &self,
        spec: FamilySpec,
        generation: u32,
        key: &RecordKey,
    ) -> Result<String, Error> {
        match (spec.lookup(), key) {
            (Lookup::NaturalKey, RecordKey::Natural(natural)) => {
                // A missing index key, or a keychain that cannot be used, is the outcome of
                // LOC-016, found before the change that needs it is sealed or committed: every
                // caller hashes before it seals.
                let hash = self
                    .ports
                    .keys
                    .keyed_hash(spec.key_family(), natural)
                    .await
                    .map_err(errors::unusable_key_or)?;
                Ok(hashed_key(spec.id(), generation, &hash))
            }
            (Lookup::InOrder, RecordKey::Sequence(sequence)) if *sequence >= 1 => {
                Ok(ordered_key(spec.id(), generation, *sequence))
            }
            _ => Err(errors::error(Category::InvalidInput, WRONG_RECORD_KEY)),
        }
    }

    /// Seals `plaintext` under `key` for the record `store_key` of `family`: a nonce from the
    /// `Random` port, the associated data of LOC-011, and the envelope of LOC-060. The seal is
    /// counted before it is made, so a seal whose batch never commits is still counted
    /// (LOC-012).
    async fn seal(
        &mut self,
        key: KeyId,
        family: &str,
        store_key: &str,
        schema_version: u32,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, Error> {
        self.phases.begin(text!("store opening: sealing a record"));
        let used = self.used.entry(key).or_insert(0);
        *used = used.saturating_add(1);
        let mut nonce = [0_u8; NONCE_LEN];
        self.ports.random.fill(&mut nonce)?;
        let data = associated_data(family, store_key, schema_version);
        // A key that is missing while the store needs it is never replaced (LOC-062): the seal
        // fails before its batch is committed, and the outcome is that of LOC-016, as it is for a
        // keychain that cannot be used now, unless the store was lost to another tab, which may
        // have dropped the key (ARC-045).
        let sealed = match self.ports.keys.seal(key, nonce, plaintext, &data).await {
            Ok(sealed) => sealed,
            Err(error) => return Err(self.lost_or(errors::unusable_key_or(error)).await),
        };
        if sealed.len() != plaintext.len().saturating_add(TAG_LEN) {
            return Err(errors::adapter_contract());
        }
        Ok(envelope(&nonce, &sealed))
    }

    /// Encodes `record` of the family `F` and seals it under `key` for `store_key`
    /// ([`Store::seal`]): the one way a record of a family becomes stored bytes, for a write and
    /// for a move to a new generation alike. A record of the credentials family holds secrets in
    /// its plaintext, so the buffer erases itself however this ends: sealed, refused, or dropped
    /// while it waits (SEC-005).
    async fn seal_record<F: Family>(
        &mut self,
        key: KeyId,
        store_key: &str,
        schema_version: u32,
        record: F::Record,
    ) -> Result<Vec<u8>, Error> {
        let plaintext = SecretBytes::new(F::encode(&record)?);
        drop(record);
        self.seal(
            key,
            F::SPEC.id(),
            store_key,
            schema_version,
            plaintext.expose(),
        )
        .await
    }

    /// `error`, or [`errors::STORE_LOST`] when this instance no longer holds the store: the tab
    /// that took it over may have dropped the keys of generations this one still names
    /// (LOC-067), and the reason to give is that the store was lost (ARC-045).
    async fn lost_or(&self, error: Error) -> Error {
        if self.fencing != Fencing::Epoch {
            return error;
        }
        let stored = self
            .ports
            .kv
            .get(RECORDS, OwnRecord::Epoch.key(self.meta).as_bytes())
            .await;
        match stored {
            Ok(stored) if stored != self.epoch_sealed => self.found_lost(),
            _ => error,
        }
    }

    async fn open_stored(
        &self,
        key: KeyId,
        family: &str,
        store_key: &str,
        schema_version: u32,
        stored: &[u8],
    ) -> Result<Opened, Error> {
        let (nonce, sealed) = match parse_envelope(stored) {
            Envelope::V1 { nonce, sealed } => (nonce, sealed),
            Envelope::Unknown => return Ok(Opened::UnknownEnvelope),
            Envelope::Truncated => return Ok(Opened::Malformed),
        };
        let data = associated_data(family, store_key, schema_version);
        match self.ports.keys.open(key, nonce, sealed, &data).await {
            Ok(plain) => Ok(Opened::Plain(plain)),
            Err(error) if error.code() == AUTHENTICATION_FAILED => Ok(Opened::Unauthentic),
            // A key that does not exist while its records do (on the web: a family, index or
            // meta key that is gone) is the outcome of LOC-016 and LOC-062: the saved data
            // cannot be read, cause "not found". The record is neither set aside nor replaced.
            // A keychain that cannot be used now is that outcome too, with the adapter's cause,
            // and the record is kept as it is. Any other failure is passed on as the adapter
            // gave it.
            Err(error) => Err(errors::unusable_key_or(error)),
        }
    }

    async fn open_own(&self, record: &OwnRecord, stored: &[u8]) -> Result<Opened, Error> {
        let key = KeyId::Meta {
            generation: self.meta,
        };
        self.open_stored(
            key,
            META_FAMILY,
            &record.key(self.meta),
            META_SCHEMA,
            stored,
        )
        .await
    }

    /// Opens and decodes a record of `F` stored at `store_key` in the generation `pointer`
    /// names, at that generation's schema version (LOC-011, LOC-068).
    async fn read_record<F: Family>(
        &self,
        pointer: Pointer,
        store_key: String,
        stored: &[u8],
    ) -> Result<Found<F::Record>, Error> {
        let key = KeyId::Family {
            family: F::SPEC.key_family(),
            generation: pointer.generation,
        };
        let opened = self
            .open_stored(
                key,
                F::SPEC.id(),
                &store_key,
                pointer.schema_version,
                stored,
            )
            .await?;
        let record = match opened {
            Opened::Plain(plain) => F::decode(pointer.schema_version, plain.expose()),
            Opened::Unauthentic | Opened::Malformed => None,
            Opened::UnknownEnvelope => return Err(Refusal::UnknownEnvelope.error()),
        };
        Ok(match record {
            Some(record) => Found::Present(record),
            None => Found::Unreadable(UnreadableRecord {
                family: F::SPEC.id(),
                key: store_key,
            }),
        })
    }

    /// The record of `F` at `key` (LOC-015, LOC-063).
    ///
    /// # Errors
    ///
    /// When `F` is not a family the store was opened with, the family is refused or needs
    /// migrating, `key` does not fit how the family is found, or a port fails.
    pub async fn get<F: Family>(&self, key: &RecordKey) -> Result<Found<F::Record>, Error> {
        let spec = self.declared::<F>()?;
        let Some(current) = self.usable(spec)?.current else {
            return Ok(Found::Missing);
        };
        let store_key = self.store_key(spec, current.generation, key).await?;
        match self.ports.kv.get(RECORDS, store_key.as_bytes()).await? {
            None => {
                self.still_here().await?;
                Ok(Found::Missing)
            }
            Some(stored) => self.read_record::<F>(current, store_key, &stored).await,
        }
    }

    /// Every record of `F`, with those that cannot be read listed apart (LOC-015).
    ///
    /// # Errors
    ///
    /// As [`Store::get`].
    pub async fn list<F: Family>(&self) -> Result<Listing<F::Record>, Error> {
        let spec = self.declared::<F>()?;
        let state = self.usable(spec)?;
        self.list_generation::<F>(state.current).await
    }

    /// The records of `F` that cannot be read (LOC-015), also while the family needs migrating,
    /// so that the user can see and delete them (LOC-021).
    ///
    /// # Errors
    ///
    /// When the family is refused, or as [`Store::get`].
    pub async fn unreadable<F: Family>(&self) -> Result<Vec<UnreadableRecord>, Error> {
        let spec = self.declared::<F>()?;
        let state = self.not_refused(spec)?;
        Ok(self.list_generation::<F>(state.current).await?.unreadable)
    }

    async fn list_generation<F: Family>(
        &self,
        current: Option<Pointer>,
    ) -> Result<Listing<F::Record>, Error> {
        let mut listing = Listing {
            records: Vec::new(),
            unreadable: Vec::new(),
        };
        let Some(current) = current else {
            return Ok(listing);
        };
        let prefix = generation_prefix(F::SPEC.id(), current.generation);
        let mut after = None;
        loop {
            let page = self.scan_page(&prefix, after.take(), PAGE).await?;
            let Some((last, _)) = page.last() else {
                break;
            };
            after = Some(last.clone());
            for (key, stored) in page {
                let key = String::from_utf8(key).map_err(|_| errors::damaged())?;
                let sequence = key.strip_prefix(&prefix).and_then(parse_sequence);
                let bytes = key.len().saturating_add(stored.len());
                match self.read_record::<F>(current, key, &stored).await? {
                    Found::Present(record) => listing.records.push(Listed {
                        sequence: sequence.filter(|_| F::SPEC.lookup() == Lookup::InOrder),
                        bytes: u64::try_from(bytes).unwrap_or(u64::MAX),
                        record,
                    }),
                    Found::Unreadable(unreadable) => listing.unreadable.push(unreadable),
                    Found::Missing => {}
                }
            }
        }
        if listing.records.is_empty() && listing.unreadable.is_empty() {
            self.still_here().await?;
        }
        Ok(listing)
    }

    /// Adds `record` to `F`, a family read in order, under the next sequence number, and returns
    /// that number: one more than the highest ever given in the family, which the store keeps in
    /// `_meta/g<m>/highest/<family id>`, so that a number is never given twice, even after every
    /// record was deleted (LOC-063, LOC-072). The number is chosen and the record, its pointer
    /// and the `highest` record are written in this one call, as one batch (ARC-024): no caller
    /// can hold a number that another call could also be given. This is the only way a record
    /// of such a family is created; [`Store::write`] only replaces or deletes one that exists.
    ///
    /// # Errors
    ///
    /// [`errors::WRONG_RECORD_KEY`] when `F` is found by natural key; [`errors::EXHAUSTED`] when
    /// no number is left; or as [`Store::write`].
    pub async fn append<F: Family>(&mut self, record: F::Record) -> Result<u64, Error> {
        let spec = self.declared::<F>()?;
        if spec.lookup() != Lookup::InOrder {
            return Err(errors::error(Category::InvalidInput, WRONG_RECORD_KEY));
        }
        self.writable()?;
        let number = self.next_number(spec).await?;
        self.write_changes::<F>(
            vec![Change::Put(RecordKey::Sequence(number), record)],
            Some(number..=number),
            Deleting::Records,
        )
        .await?;
        Ok(number)
    }

    /// The number the next record of `spec`, a family read in order, takes: one more than the
    /// highest ever given, or than the highest present if a record above it is stored.
    async fn next_number(&self, spec: FamilySpec) -> Result<u64, Error> {
        let state = self.usable(spec)?;
        let given = state.highest.unwrap_or(0);
        let Some(current) = state.current else {
            return given.checked_add(1).ok_or_else(errors::exhausted);
        };
        // A record above the kept number would be one no batch of this build wrote; it is
        // counted all the same, so that its number is not given again.
        let prefix = generation_prefix(spec.id(), current.generation);
        let present = self
            .keys_under(&prefix)
            .await?
            .iter()
            .filter_map(|key| {
                std::str::from_utf8(key)
                    .ok()
                    .and_then(|key| key.strip_prefix(&prefix))
                    .and_then(parse_sequence)
            })
            .max()
            .unwrap_or(0);
        given
            .max(present)
            .checked_add(1)
            .ok_or_else(errors::exhausted)
    }

    /// Stores `record` at `key`, as [`Store::write`] does.
    ///
    /// # Errors
    ///
    /// As [`Store::write`].
    pub async fn put<F: Family>(&mut self, key: RecordKey, record: F::Record) -> Result<(), Error> {
        self.write::<F>(vec![Change::Put(key, record)]).await
    }

    /// Removes the record at `key`, as [`Store::write`] does.
    ///
    /// # Errors
    ///
    /// As [`Store::write`].
    pub async fn delete<F: Family>(&mut self, key: RecordKey) -> Result<(), Error> {
        self.write::<F>(vec![Change::Delete(key)]).await
    }

    /// Applies `changes` to the records of `F` in one batch.
    ///
    /// The seal count of the family's generation is raised, in steps of 4,096, in the same batch
    /// as the seals it covers (LOC-012); a family's first batch also writes its first `current`
    /// record (LOC-064). A change to a key whose stored record cannot be read is refused, so
    /// that the record is never replaced or deleted silently (LOC-015). A family whose key would
    /// reach its bound is rewritten into a new generation first (LOC-012), and the meta key is
    /// replaced the same way (LOC-061). A rewrite of the family that was interrupted is finished
    /// first: writes to a family wait until its switching batch is committed (LOC-021). A record
    /// of a family read in order is created only by [`Store::append`], which gives its number;
    /// here such a record can be replaced or deleted.
    ///
    /// # Errors
    ///
    /// [`errors::WRONG_RECORD_KEY`] for a put of a numbered record that is not stored;
    /// [`errors::RECORD_UNREADABLE`] as above; [`errors::STORE_LOST`] when another tab took the
    /// store over (ARC-045); [`errors::EXHAUSTED`] when even a new generation could not take the
    /// batch below the bound; the refusal of [`Store::write_refusal`]; or as [`Store::get`] and
    /// [`Store::migrate`].
    pub async fn write<F: Family>(&mut self, changes: Vec<Change<F::Record>>) -> Result<(), Error> {
        self.write_changes::<F>(changes, None, Deleting::Records)
            .await
    }

    /// [`Store::write`], where a put of a record not yet stored is allowed only at a number of
    /// `appended`, the numbers [`Store::append`] has just chosen; a batch that deletes is
    /// committed as `deleting` says.
    async fn write_changes<F: Family>(
        &mut self,
        changes: Vec<Change<F::Record>>,
        appended: Option<RangeInclusive<u64>>,
        deleting: Deleting,
    ) -> Result<(), Error> {
        let spec = self.declared::<F>()?;
        self.writable()?;
        self.usable(spec)?;
        let puts = count_puts(&changes)?;
        if !self.has_work(spec, puts) {
            // Nothing is stored, so there is nothing to delete.
            return Ok(());
        }
        self.make_room::<F>(puts).await?;
        self.make_meta_room(1).await?;
        let deletes = count_deletes(&changes);
        let mut batch = WriteBatch::new();
        let mut own = OwnChanges::default();
        let staged = self
            .stage::<F>(changes, puts, appended, &mut batch, &mut own)
            .await?;
        if deletes {
            self.commit_deletion(batch, own, deleting).await?;
        } else {
            self.commit(batch, own).await?;
        }
        self.apply_staged(spec, staged);
        Ok(())
    }

    /// Applies `first` to the records of `F` and `second` to those of `G` in one batch: both
    /// apply, or neither does. A connection and the credential only it used are removed this
    /// way (CON-054, SEC-007), and a connection is saved with a new credential this way, so that
    /// no crash leaves a connection without its credential or a credential nothing uses.
    ///
    /// Each family is treated as [`Store::write`] treats it: its count is raised in the same
    /// batch, a family near its bound is rewritten first, and a change to a record that cannot be
    /// read is refused.
    ///
    /// # Errors
    ///
    /// [`errors::SAME_FAMILY`] when `F` and `G` are one family; otherwise as [`Store::write`] for
    /// either family.
    pub async fn write_pair<F: Family, G: Family>(
        &mut self,
        first: Vec<Change<F::Record>>,
        second: Vec<Change<G::Record>>,
    ) -> Result<(), Error> {
        self.write_pair_as::<F, G>(first, second, Deleting::Records)
            .await
    }

    /// [`Store::write_pair`], a batch that deletes being committed as `deleting` says.
    async fn write_pair_as<F: Family, G: Family>(
        &mut self,
        first: Vec<Change<F::Record>>,
        second: Vec<Change<G::Record>>,
        deleting: Deleting,
    ) -> Result<(), Error> {
        let first_spec = self.declared::<F>()?;
        let second_spec = self.declared::<G>()?;
        if first_spec.id() == second_spec.id() {
            return Err(errors::error(Category::InvalidInput, SAME_FAMILY));
        }
        self.writable()?;
        self.usable(first_spec)?;
        self.usable(second_spec)?;
        let first_puts = count_puts(&first)?;
        let second_puts = count_puts(&second)?;
        let deletes = count_deletes(&first) || count_deletes(&second);
        let first_work = self.has_work(first_spec, first_puts);
        let second_work = self.has_work(second_spec, second_puts);
        if !first_work && !second_work {
            return Ok(());
        }
        // Every rewrite and meta replacement happens before anything is sealed for the batch, so
        // that nothing staged is sealed under a generation that is then replaced.
        if first_work {
            self.make_room::<F>(first_puts).await?;
        }
        if second_work {
            self.make_room::<G>(second_puts).await?;
        }
        self.make_meta_room(2).await?;
        let mut batch = WriteBatch::new();
        let mut own = OwnChanges::default();
        let first_staged = if first_work {
            self.stage::<F>(first, first_puts, None, &mut batch, &mut own)
                .await?
        } else {
            Staged::default()
        };
        let second_staged = if second_work {
            self.stage::<G>(second, second_puts, None, &mut batch, &mut own)
                .await?
        } else {
            Staged::default()
        };
        if deletes {
            self.commit_deletion(batch, own, deleting).await?;
        } else {
            self.commit(batch, own).await?;
        }
        self.apply_staged(first_spec, first_staged);
        self.apply_staged(second_spec, second_staged);
        Ok(())
    }

    /// Whether changes with `puts` puts have anything to do in `spec`: a family with nothing
    /// stored has nothing to delete.
    fn has_work(&self, spec: FamilySpec, puts: u64) -> bool {
        self.state(spec.id()).current.is_some() || puts > 0
    }

    /// Finishes an interrupted rewrite of `F`, and rewrites `F` into a new generation when
    /// `puts` more seals would take its key to the bound (LOC-012, LOC-021).
    async fn make_room<F: Family>(&mut self, puts: u64) -> Result<(), Error> {
        let spec = F::SPEC;
        if self.state(spec.id()).next.is_some() {
            self.move_family::<F>(None).await?;
        }
        if let Some(current) = self.state(spec.id()).current {
            let key = family_key(spec, current.generation);
            if self
                .raise(key, current.count, puts)?
                .is_some_and(|raised| raised >= COUNT_BOUND)
            {
                self.move_family::<F>(None).await?;
            }
        }
        Ok(())
    }

    /// Seals `changes` of `F` into `batch`, and the family's raised `current` record into `own`
    /// (LOC-012, LOC-064), with, for a family read in order, its `highest` record when a record
    /// takes a number above it (LOC-072). A record of such a family that is not stored yet is
    /// put only at a number of `appended`, the numbers the store chose in the same call
    /// ([`Store::append`], [`Store::append_linked`]). Returns what to keep once the batch has
    /// committed.
    async fn stage<F: Family>(
        &mut self,
        changes: Vec<Change<F::Record>>,
        puts: u64,
        appended: Option<RangeInclusive<u64>>,
        batch: &mut WriteBatch,
        own: &mut OwnChanges,
    ) -> Result<Staged, Error> {
        let spec = F::SPEC;
        let current = self.state(spec.id()).current;
        let given = self.state(spec.id()).highest.unwrap_or(0);
        let mut highest = given;
        let generation = current.map_or(1, |current| current.generation);
        let schema_version =
            current.map_or(spec.schema_version(), |current| current.schema_version);
        let reserved = current.map_or(0, |current| current.count);
        let key = family_key(spec, generation);
        if current.is_none() {
            self.ports.keys.prepare(key).await?;
        }
        let pointer = current.unwrap_or(Pointer {
            generation,
            schema_version,
            count: 0,
        });
        let mut addressed = Vec::with_capacity(changes.len());
        for change in changes {
            let (record_key, record) = match change {
                Change::Put(record_key, record) => (record_key, Some(record)),
                Change::Delete(record_key) => (record_key, None),
            };
            let store_key = self.store_key(spec, generation, &record_key).await?;
            let stored = self.ports.kv.get(RECORDS, store_key.as_bytes()).await?;
            if let Some(stored) = &stored {
                let found = self
                    .read_record::<F>(pointer, store_key.clone(), stored)
                    .await?;
                if matches!(found, Found::Unreadable(_)) {
                    return Err(errors::unreadable());
                }
            }
            // A record that takes a number takes the one the store gives it in the same call,
            // never one given before: a number at or below the highest given names a record
            // that exists, or one that was deleted and whose number is not given again; and a
            // number a caller chose could be chosen by another caller too (LOC-072).
            if let (RecordKey::Sequence(sequence), Some(_)) = (&record_key, &record) {
                let chosen = appended
                    .as_ref()
                    .is_some_and(|appended| appended.contains(sequence));
                if stored.is_none() && (*sequence <= given || !chosen) {
                    return Err(errors::error(Category::InvalidInput, WRONG_RECORD_KEY));
                }
                highest = highest.max(*sequence);
            }
            addressed.push((store_key, record));
        }
        // Checked again here, after any rewrite: a batch that a new generation cannot take
        // below the bound either is refused (LOC-012).
        let raised = self.raise(key, reserved, puts)?;
        if raised.is_some_and(|raised| raised >= COUNT_BOUND) {
            return Err(errors::exhausted());
        }
        let mut staged = std::mem::take(batch);
        for (store_key, record) in addressed {
            match record {
                Some(record) => {
                    let sealed = self
                        .seal_record::<F>(key, &store_key, schema_version, record)
                        .await?;
                    staged = staged.put(RECORDS, store_key.into_bytes(), sealed);
                }
                None => staged = staged.delete(RECORDS, store_key.into_bytes()),
            }
        }
        *batch = staged;
        let new_current = raised.map(|count| Pointer {
            generation,
            schema_version,
            count,
        });
        if let Some(pointer) = new_current {
            own.puts
                .push((OwnRecord::Current(spec.id().to_owned()), pointer.encode()));
        }
        let new_highest = (highest > given).then_some(highest);
        if let Some(highest) = new_highest {
            own.puts.push((
                OwnRecord::Highest(spec.id().to_owned()),
                highest.to_be_bytes().to_vec(),
            ));
        }
        Ok(Staged {
            current: new_current,
            highest: new_highest,
        })
    }

    /// Keeps the `current` pointer and the `highest` number a committed batch wrote.
    fn apply_staged(&mut self, spec: FamilySpec, staged: Staged) {
        let state = self.families.entry(spec.id().to_owned()).or_default();
        if let Some(pointer) = staged.current {
            state.current = Some(pointer);
        }
        if let Some(highest) = staged.highest {
            state.highest = Some(highest);
        }
    }

    /// Whether the store was opened with the family `id`: only such a family's records can be
    /// read or written.
    #[must_use]
    pub fn knows(&self, id: &str) -> bool {
        self.known.iter().any(|spec| spec.id() == id)
    }

    /// Deletes a record that cannot be read, at the user's request (LOC-015). A deletion of
    /// saved data that LOC-073 names: the copy kept before a migration is deleted first, and
    /// when it cannot be, nothing is deleted.
    ///
    /// # Errors
    ///
    /// [`errors::RECORD_READABLE`] when the record can be read after all;
    /// [`errors::PREMIGRATION_NOT_REMOVED`] when the copy cannot be deleted; or as
    /// [`Store::get`].
    pub async fn delete_unreadable<F: Family>(
        &mut self,
        record: &UnreadableRecord,
    ) -> Result<(), Error> {
        let spec = self.declared::<F>()?;
        self.writable()?;
        let Some(current) = self.not_refused(spec)?.current else {
            return Ok(());
        };
        let in_family = record.family == spec.id()
            && record
                .key
                .starts_with(&generation_prefix(spec.id(), current.generation));
        if !in_family {
            return Err(errors::error(Category::InvalidInput, WRONG_RECORD_KEY));
        }
        let Some(stored) = self.ports.kv.get(RECORDS, record.key.as_bytes()).await? else {
            return Ok(());
        };
        if let Found::Present(_) = self
            .read_record::<F>(current, record.key.clone(), &stored)
            .await?
        {
            return Err(errors::error(Category::InvalidInput, RECORD_READABLE));
        }
        // One of the deletions of LOC-073: the copy kept before a migration holds the record too.
        let batch = WriteBatch::new().delete(RECORDS, record.key.clone().into_bytes());
        self.commit_deletion(batch, OwnChanges::default(), Deleting::SavedData)
            .await
    }

    /// The count `key` must be raised to for `needed` more seals, if its reserved count does not
    /// cover them: the smallest multiple of 4,096 that covers every seal counted so far and
    /// those, never lower than the reserved count (LOC-012).
    fn raise(&self, key: KeyId, reserved: u64, needed: u64) -> Result<Option<u64>, Error> {
        let used = self.used.get(&key).copied().unwrap_or(0);
        if used.saturating_add(needed) <= reserved {
            return Ok(None);
        }
        let raised = reserve(used, needed).ok_or_else(errors::exhausted)?;
        Ok(Some(raised.max(reserved)))
    }

    /// Replaces the meta key first when the count of the meta generation, raised for `own` more
    /// own records and the count record, would leave no room below the bound for a takeover
    /// (LOC-061, ARC-045). So no own record is written in a generation where a takeover would
    /// not fit, other than by a replacement: that is what lets a tab that finds no room take the
    /// store over by the replacement itself ([`Store::take_over`]), and it keeps every
    /// generation's count below the bound.
    async fn make_meta_room(&mut self, own: u64) -> Result<(), Error> {
        let key = KeyId::Meta {
            generation: self.meta,
        };
        let room = self
            .raise(key, self.meta_reserved, own.saturating_add(1))?
            .unwrap_or(self.meta_reserved);
        if !takeover_fits(room) {
            self.replace_meta_key().await?;
        }
        Ok(())
    }

    /// Seals `own` under the live meta key, raises the meta count in the same batch when it does
    /// not cover those seals (LOC-012), and writes the batch.
    ///
    /// While the store is of an older format ([`Store::upgrade_due`]), the batch is first made
    /// whole with the copy of LOC-022, and writes this build's format with its changes: the first
    /// batch this instance commits brings the store to format 2 (LOC-072, ADR-0018). When a
    /// released migration is still to run, that batch is the run's first: if it is not already
    /// the batch that starts the migration, it also writes the `next` record of the first
    /// family to migrate, so that a write made after a migration that stopped before its first
    /// batch, such as a change of a setting, still leaves a `next` record, and the copy is kept
    /// (LOC-021, LOC-022).
    async fn commit(&mut self, batch: WriteBatch, own: OwnChanges) -> Result<(), Error> {
        self.commit_as(batch, own, false).await
    }

    /// [`Store::commit`], which with `clear_copy` clears the copy of LOC-022 in the same
    /// transaction, by the operation of [`firecraft_ports::WholeStoreWrite`] (LOC-073).
    async fn commit_as(
        &mut self,
        batch: WriteBatch,
        own: OwnChanges,
        clear_copy: bool,
    ) -> Result<(), Error> {
        let mut own = own;
        let upgrading = self.upgrade_due;
        let mut started = None;
        if upgrading {
            self.ensure_copy().await?;
            own.puts
                .push((OwnRecord::Format, STORE_FORMAT.to_be_bytes().to_vec()));
            if let Some(spec) = crate::migrations::first(self) {
                let starts_it = own
                    .puts
                    .iter()
                    .any(|(record, _)| *record == OwnRecord::Next(spec.id().to_owned()));
                if !starts_it {
                    started = self.next_for(spec).await?;
                }
            }
            if let Some((id, pointer)) = started {
                own.puts
                    .push((OwnRecord::Next(id.to_owned()), pointer.encode()));
            }
        }
        let meta_key = KeyId::Meta {
            generation: self.meta,
        };
        let seals = u64::try_from(own.puts.len()).map_err(|_| errors::exhausted())?;
        let raised = match self.raise(meta_key, self.meta_reserved, seals)? {
            None => None,
            // The count record is itself a seal, which its own value covers.
            Some(_) => self.raise(meta_key, self.meta_reserved, seals.saturating_add(1))?,
        };
        if raised.is_some_and(|raised| raised >= COUNT_BOUND) {
            return Err(errors::exhausted());
        }
        let mut puts = own.puts;
        if let Some(count) = raised {
            puts.push((OwnRecord::Count, count.to_be_bytes().to_vec()));
        }
        let mut batch = batch;
        let mut epoch = None;
        for (record, plaintext) in puts {
            let key = record.key(self.meta);
            let sealed = self
                .seal(meta_key, META_FAMILY, &key, META_SCHEMA, &plaintext)
                .await?;
            if record == OwnRecord::Epoch {
                epoch = Some((decode_u64(&plaintext), sealed.clone()));
            }
            batch = batch.put(RECORDS, key.into_bytes(), sealed);
        }
        for record in own.deletes {
            batch = batch.delete(RECORDS, record.key(self.meta).into_bytes());
        }
        if clear_copy {
            let whole = WholeBatch {
                records: batch,
                keys: Vec::new(),
                copy: vec![CopyChange::Clear],
            };
            self.write_whole(whole).await?;
        } else {
            self.write_batch(batch).await?;
        }
        if upgrading {
            self.format = STORE_FORMAT;
            self.upgrade_due = false;
        }
        if let Some((id, pointer)) = started {
            self.families.entry(id.to_owned()).or_default().next = Some(pointer);
        }
        if let Some(count) = raised {
            self.meta_reserved = count;
        }
        if let Some((value, sealed)) = epoch {
            self.epoch = value;
            self.epoch_sealed = Some(sealed);
        }
        Ok(())
    }

    /// Writes `batch`, fenced by the epoch this instance holds when it carries no precondition
    /// of its own (ARC-045).
    async fn write_batch(&self, batch: WriteBatch) -> Result<(), Error> {
        let fenced = self.fencing == Fencing::Epoch && batch.precondition().is_none();
        let batch = if fenced {
            batch.require(
                RECORDS,
                OwnRecord::Epoch.key(self.meta).into_bytes(),
                self.epoch_sealed.clone(),
            )
        } else {
            batch
        };
        self.phases.begin(text!("store opening: writing a batch"));
        match self.ports.kv.write(batch).await {
            Err(error) if fenced && error.code() == PRECONDITION_FAILED => Err(self.found_lost()),
            other => other,
        }
    }

    async fn scan_page(
        &self,
        prefix: &str,
        after: Option<Vec<u8>>,
        limit: usize,
    ) -> Result<Vec<KvEntry>, Error> {
        let mut range = KeyRange::prefix(prefix.as_bytes());
        if let Some(after) = after {
            range.start = Bound::Excluded(after);
        }
        self.ports.kv.scan(RECORDS, range, limit).await
    }

    async fn keys_under(&self, prefix: &str) -> Result<Vec<Vec<u8>>, Error> {
        let mut keys = Vec::new();
        let mut after = None;
        loop {
            let page = self.scan_page(prefix, after.take(), PAGE).await?;
            let Some((last, _)) = page.last() else {
                break;
            };
            after = Some(last.clone());
            keys.extend(page.into_iter().map(|(key, _)| key));
        }
        Ok(keys)
    }

    async fn delete_prefix(&mut self, prefix: &str) -> Result<(), Error> {
        loop {
            let page = self.scan_page(prefix, None, PAGE).await?;
            if page.is_empty() {
                return Ok(());
            }
            let batch = page.into_iter().fold(WriteBatch::new(), |batch, (key, _)| {
                batch.delete(RECORDS, key)
            });
            self.commit(batch, OwnChanges::default()).await?;
        }
    }

    /// Carries `F` to this build's schema version (LOC-021), and finishes a migration or rewrite
    /// that was interrupted. Does nothing when the family is current and nothing is pending.
    ///
    /// # Errors
    ///
    /// [`errors::MIGRATION_STOPPED`] when a record fails authentication: the old generation
    /// stays live, and the migration continues once the user has deleted the unreadable records
    /// (LOC-021); the pre-migration copy cannot be written (LOC-022); or as [`Store::write`].
    pub async fn migrate<F: Family>(&mut self) -> Result<(), Error> {
        let spec = self.declared::<F>()?;
        self.writable()?;
        let state = self.not_refused(spec)?;
        match state.current {
            Some(current)
                if current.schema_version != spec.schema_version() || state.next.is_some() =>
            {
                self.move_family::<F>(None).await
            }
            _ => Ok(()),
        }
    }

    /// Writes every record of `F` again under a new generation and its new key, at this build's
    /// schema version (LOC-012): the way a family key is replaced before it reaches its bound.
    ///
    /// # Errors
    ///
    /// As [`Store::migrate`].
    pub async fn rewrite<F: Family>(&mut self) -> Result<(), Error> {
        self.declared::<F>()?;
        self.writable()?;
        self.move_family::<F>(None).await
    }

    /// [`Store::migrate`], for a family whose records at the older version do not hold their
    /// natural key and must from the newer one (LOC-068): each record is given to `complete`
    /// with the natural key, among `names`, whose keyed hash is its store key's suffix, or `None`
    /// when it is none of them, and the record `complete` returns is written. The store keys
    /// themselves are not changed (LOC-063). A migration of the family that was interrupted is
    /// finished the same way, and does nothing more once finished.
    ///
    /// # Errors
    ///
    /// As [`Store::migrate`].
    pub async fn migrate_naming<F: Family>(
        &mut self,
        names: &[RecordKey],
        complete: &dyn Complete<F::Record>,
    ) -> Result<(), Error> {
        let spec = self.declared::<F>()?;
        self.writable()?;
        let state = self.not_refused(spec)?;
        match state.current {
            Some(current)
                if current.schema_version != spec.schema_version() || state.next.is_some() =>
            {
                self.move_family::<F>(Some(Naming { names, complete }))
                    .await
            }
            _ => Ok(()),
        }
    }

    /// Moves `F` to a new generation (LOC-021, LOC-066, ADR-0013 decision 8): `next` first, with
    /// the records an earlier attempt left under that generation deleted; then every record
    /// again under the new key; then one batch switches `current` and deletes `next`; then the
    /// old generation is deleted. Interrupted at any point, it leaves the old generation live
    /// and intact, or the new one switched in.
    async fn move_family<F: Family>(
        &mut self,
        naming: Option<Naming<'_, F::Record>>,
    ) -> Result<(), Error> {
        let spec = F::SPEC;
        let id = spec.id();
        let state = self.not_refused(spec)?;
        let Some(current) = state.current else {
            return Ok(());
        };
        let target = match state.next {
            Some(next) => next.generation,
            None => current
                .generation
                .checked_add(1)
                .ok_or_else(errors::exhausted)?,
        };
        let schema_version = spec.schema_version();
        let old_prefix = generation_prefix(id, current.generation);
        // A key of the live generation that no longer exists (on the web, LOC-062) is found
        // before anything of the move is written, so the outcome of LOC-016 changes nothing.
        if let Some((key, stored)) = self.scan_page(&old_prefix, None, 1).await?.pop() {
            let key = String::from_utf8(key).map_err(|_| errors::damaged())?;
            self.read_record::<F>(current, key, &stored).await?;
        }
        // The new generation's key is made before anything else of the move, so that one that
        // cannot be made, since the passphrase was not given (SEC-078), changes nothing. A move
        // that ends before its first batch leaves a key without records, which the next start
        // drops (LOC-067).
        self.ports.keys.prepare(family_key(spec, target)).await?;
        if schema_version != current.schema_version {
            // The copy must exist before anything of the migration is written (LOC-022), and
            // must be of the state just before this migration, unless it belongs to one that
            // never finished.
            self.ensure_copy().await?;
        }
        let new_prefix = generation_prefix(id, target);
        // The suffix of each natural key a migration may meet: the keyed hash, which every
        // generation shares (LOC-063).
        let mut named: BTreeMap<String, &RecordKey> = BTreeMap::new();
        if let Some(naming) = &naming {
            for key in naming.names {
                let store_key = self.store_key(spec, target, key).await?;
                if let Some(suffix) = store_key.strip_prefix(&new_prefix) {
                    named.insert(suffix.to_owned(), key);
                }
            }
        }
        let records = u64::try_from(self.keys_under(&old_prefix).await?.len())
            .map_err(|_| errors::exhausted())?;
        let target_key = family_key(spec, target);

        // 1. `next`, reserving the count of every seal to come, and the deletion of what an
        // earlier attempt wrote under the same generation (LOC-012).
        self.make_meta_room(1).await?;
        let earlier = state.next.map_or(0, |next| next.count);
        let count = self
            .raise(target_key, earlier, records.max(1))?
            .unwrap_or(earlier);
        if count >= COUNT_BOUND {
            return Err(errors::exhausted());
        }
        let next = Pointer {
            generation: target,
            schema_version,
            count,
        };
        let batch = self
            .keys_under(&new_prefix)
            .await?
            .into_iter()
            .fold(WriteBatch::new(), |batch, key| batch.delete(RECORDS, key));
        self.commit(
            batch,
            OwnChanges::put(OwnRecord::Next(id.to_owned()), next.encode()),
        )
        .await?;
        self.families.entry(id.to_owned()).or_default().next = Some(next);

        // 2. Every record again, under the new generation's key and schema version.
        let mut after = None;
        loop {
            let page = self
                .scan_page(&old_prefix, after.take(), COPY_CHUNK)
                .await?;
            let Some((last, _)) = page.last() else {
                break;
            };
            after = Some(last.clone());
            let next = self.state(id).next.unwrap_or(next);
            let chunk = u64::try_from(page.len()).map_err(|_| errors::exhausted())?;
            let raised = self.raise(target_key, next.count, chunk)?;
            if raised.is_some_and(|raised| raised >= COUNT_BOUND) {
                return Err(errors::exhausted());
            }
            let mut batch = WriteBatch::new();
            for (key, stored) in page {
                let key = String::from_utf8(key).map_err(|_| errors::damaged())?;
                let suffix = key
                    .strip_prefix(&old_prefix)
                    .ok_or_else(errors::damaged)?
                    .to_owned();
                let record = match self.read_record::<F>(current, key, &stored).await? {
                    Found::Present(record) => record,
                    // A record set aside is never dropped by a migration (LOC-015, LOC-021).
                    Found::Unreadable(_) | Found::Missing => {
                        return Err(errors::error(Category::Conflict, MIGRATION_STOPPED));
                    }
                };
                let record = match &naming {
                    Some(naming) => (naming.complete)(named.get(&suffix).copied(), record),
                    None => record,
                };
                let new_key = format!("{new_prefix}{suffix}");
                let sealed = self
                    .seal_record::<F>(target_key, &new_key, schema_version, record)
                    .await?;
                batch = batch.put(RECORDS, new_key.into_bytes(), sealed);
            }
            let raised = raised.map(|count| Pointer { count, ..next });
            self.make_meta_room(1).await?;
            let own = raised.map_or_else(OwnChanges::default, |pointer| {
                OwnChanges::put(OwnRecord::Next(id.to_owned()), pointer.encode())
            });
            self.commit(batch, own).await?;
            if let Some(pointer) = raised {
                self.families.entry(id.to_owned()).or_default().next = Some(pointer);
            }
        }

        // 3. The switch: `current` names the new generation with the count from `next`. When
        // the same release migrates a family after this one, the switch also writes that
        // family's `next`, so that from the first batch of the run to the last family's switch
        // some family has a `next` record, and the copy made before the run is kept however the
        // run is cut short (LOC-021, LOC-022).
        let following = if schema_version == current.schema_version {
            None
        } else {
            self.following_next(id).await?
        };
        self.make_meta_room(if following.is_some() { 2 } else { 1 })
            .await?;
        let next = self.state(id).next.unwrap_or(next);
        let mut own = OwnChanges {
            puts: vec![(OwnRecord::Current(id.to_owned()), next.encode())],
            deletes: vec![OwnRecord::Next(id.to_owned())],
        };
        if let Some((following, pointer)) = following {
            own.puts
                .push((OwnRecord::Next(following.to_owned()), pointer.encode()));
        }
        self.commit(WriteBatch::new(), own).await?;
        let state = self.families.entry(id.to_owned()).or_default();
        state.current = Some(next);
        state.next = None;
        if let Some((following, pointer)) = following {
            self.families.entry(following.to_owned()).or_default().next = Some(pointer);
        }

        // 4. The old generation, now named by no pointer (LOC-066), and its key (LOC-067).
        self.delete_prefix(&old_prefix).await?;
        self.ports
            .keys
            .forget(family_key(spec, current.generation), self.copy_fence())
            .await
            .map_err(|error| self.fenced_copy_error(error))
    }

    /// The `next` record that the switch of the family `id`'s migration writes for the family
    /// the same release migrates after it ([`crate::migrations::following`]), if there is one
    /// that has none yet (LOC-021).
    async fn following_next(&self, id: &str) -> Result<Option<(&'static str, Pointer)>, Error> {
        match crate::migrations::following(self, id) {
            Some(spec) => self.next_for(spec).await,
            None => Ok(None),
        }
    }

    /// The `next` record with which the migration of `spec` starts, if it has none yet and is
    /// not refused: the generation after its live one, at this build's schema version, with a
    /// count that reserves a seal for each of its records (LOC-012, LOC-021). Its first record
    /// is opened first, as its own migration would, so that a key that no longer exists is
    /// found before anything of that migration is written (LOC-016).
    async fn next_for(&self, spec: FamilySpec) -> Result<Option<(&'static str, Pointer)>, Error> {
        let state = self.state(spec.id());
        let Some(current) = state.current else {
            return Ok(None);
        };
        if state.next.is_some() || state.refused.is_some() {
            return Ok(None);
        }
        let old_prefix = generation_prefix(spec.id(), current.generation);
        if let Some((key, stored)) = self.scan_page(&old_prefix, None, 1).await?.pop() {
            let key = String::from_utf8(key).map_err(|_| errors::damaged())?;
            let opened = self
                .open_stored(
                    family_key(spec, current.generation),
                    spec.id(),
                    &key,
                    current.schema_version,
                    &stored,
                )
                .await?;
            if matches!(opened, Opened::UnknownEnvelope) {
                return Err(Refusal::UnknownEnvelope.error());
            }
        }
        let target = current
            .generation
            .checked_add(1)
            .ok_or_else(errors::exhausted)?;
        let records = u64::try_from(self.keys_under(&old_prefix).await?.len())
            .map_err(|_| errors::exhausted())?;
        let count = self
            .raise(family_key(spec, target), 0, records.max(1))?
            .unwrap_or(0);
        if count >= COUNT_BOUND {
            return Err(errors::exhausted());
        }
        Ok(Some((
            spec.id(),
            Pointer {
                generation: target,
                schema_version: spec.schema_version(),
                count,
            },
        )))
    }

    /// Replaces the meta key (LOC-061): in one batch, every own record is written again under
    /// meta generation *m*+1, with a count of one step that covers those seals, and every key
    /// under `_meta/g<m>/` is deleted. Interrupted, it leaves generation *m* intact and nothing
    /// of *m*+1.
    ///
    /// # Errors
    ///
    /// [`errors::META_REPLACEMENT_BLOCKED`] while a pointer record cannot be read, since
    /// replacing would delete it (LOC-015); [`errors::STORE_LOST`] when another tab took the
    /// store over (ARC-045); or an error of a port.
    pub async fn replace_meta_key(&mut self) -> Result<(), Error> {
        self.writable()?;
        self.replace(None).await
    }

    /// The replacement of [`Store::replace_meta_key`], by the instance that holds the store and
    /// fenced by its epoch, or, with `takeover`, as the takeover itself: then it writes the
    /// takeover's epoch and applies only while the old generation's count record holds the
    /// bytes read at open (ARC-045, [`Store::take_over`]).
    async fn replace(&mut self, takeover: Option<Takeover>) -> Result<(), Error> {
        if self.replacement_blocked() {
            return Err(Self::blocked());
        }
        let old = self.meta;
        let new = old.checked_add(1).ok_or_else(errors::exhausted)?;
        let new_key = KeyId::Meta { generation: new };
        self.ports.keys.prepare(new_key).await?;
        // The format the store is of: a replacement before the store is brought to this
        // build's format keeps the older one (LOC-072).
        let epoch = takeover
            .as_ref()
            .map(|takeover| takeover.epoch)
            .or(self.epoch);
        let mut own = own_records(self.format, epoch, &self.families);
        let seals = u64::try_from(own.len())
            .map_err(|_| errors::exhausted())?
            .saturating_add(1);
        let count = self
            .raise(new_key, 0, seals)?
            .ok_or_else(errors::exhausted)?;
        if count >= COUNT_BOUND {
            return Err(errors::exhausted());
        }
        own.push((OwnRecord::Count, count.to_be_bytes().to_vec()));
        let mut batch = self
            .keys_under(&meta_prefix(old))
            .await?
            .into_iter()
            .fold(WriteBatch::new(), |batch, key| batch.delete(RECORDS, key));
        if let Some(takeover) = takeover {
            batch = batch.require(
                RECORDS,
                OwnRecord::Count.key(old).into_bytes(),
                Some(takeover.count),
            );
        }
        let mut epoch_sealed = None;
        for (record, plaintext) in own {
            let key = record.key(new);
            let sealed = self
                .seal(new_key, META_FAMILY, &key, META_SCHEMA, &plaintext)
                .await?;
            if record == OwnRecord::Epoch {
                epoch_sealed = Some(sealed.clone());
            }
            batch = batch.put(RECORDS, key.into_bytes(), sealed);
        }
        self.write_batch(batch).await?;
        self.meta = new;
        self.meta_reserved = count;
        if epoch_sealed.is_some() {
            self.epoch = epoch;
            self.epoch_sealed = epoch_sealed;
        }
        self.ports
            .keys
            .forget(KeyId::Meta { generation: old }, self.copy_fence())
            .await
            .map_err(|error| self.fenced_copy_error(error))
    }
}

/// How [`Store::migrate_naming`] completes a record from the natural key, if any, whose keyed
/// hash is its store key's suffix.
pub trait Complete<R>: Fn(Option<&RecordKey>, R) -> R + MaybeSync {}

impl<R, T: Fn(Option<&RecordKey>, R) -> R + MaybeSync> Complete<R> for T {}

/// The natural keys a migration may meet, and how it completes a record from the one its store
/// key was made of ([`Store::migrate_naming`]).
struct Naming<'a, R> {
    names: &'a [RecordKey],
    complete: &'a dyn Complete<R>,
}

/// What a takeover by replacement writes and requires: the new epoch, and the bytes of the old
/// meta generation's count record read at open.
struct Takeover {
    epoch: u64,
    count: Vec<u8>,
}

/// What [`Store::stage`] wrote of a family's own records, to keep once the batch has committed.
#[derive(Clone, Copy, Debug, Default)]
struct Staged {
    current: Option<Pointer>,
    highest: Option<u64>,
}

/// Whether any of `changes` deletes a record.
fn count_deletes<R>(changes: &[Change<R>]) -> bool {
    changes
        .iter()
        .any(|change| matches!(change, Change::Delete(_)))
}

/// How many of `changes` store a record: each is one seal (LOC-012).
fn count_puts<R>(changes: &[Change<R>]) -> Result<u64, Error> {
    let puts = changes
        .iter()
        .filter(|change| matches!(change, Change::Put(..)))
        .count();
    u64::try_from(puts).map_err(|_| errors::exhausted())
}

/// The store's own records but the count, as a new meta generation holds them (LOC-061): the
/// format, the epoch, and the pointers and highest numbers of `families`, which are written
/// again and never lowered (LOC-072).
fn own_records(
    format: u32,
    epoch: Option<u64>,
    families: &BTreeMap<String, FamilyState>,
) -> Vec<(OwnRecord, Vec<u8>)> {
    let mut own = vec![(OwnRecord::Format, format.to_be_bytes().to_vec())];
    if let Some(epoch) = epoch {
        own.push((OwnRecord::Epoch, epoch.to_be_bytes().to_vec()));
    }
    for (id, state) in families {
        if let Some(current) = state.current {
            own.push((OwnRecord::Current(id.clone()), current.encode()));
        }
        if let Some(next) = state.next {
            own.push((OwnRecord::Next(id.clone()), next.encode()));
        }
        if let Some(highest) = state.highest {
            own.push((
                OwnRecord::Highest(id.clone()),
                highest.to_be_bytes().to_vec(),
            ));
        }
    }
    own
}

/// The key of generation `generation` of `spec`.
const fn family_key(spec: FamilySpec, generation: u32) -> KeyId {
    KeyId::Family {
        family: spec.key_family(),
        generation,
    }
}

/// The 64-bit value an opened own record holds, if it opened and holds exactly 8 bytes.
fn plain_u64(opened: Opened) -> Option<u64> {
    match opened {
        Opened::Plain(plain) => decode_u64(plain.expose()),
        _ => None,
    }
}

#[cfg(test)]
mod bound_tests {
    //! The bound of LOC-012 where no sequence of the public operations reaches it in a test:
    //! the counts this process holds are set directly.

    use firecraft_ports::{KeyId, WriteBatch};
    use firecraft_testkit::covers;

    use super::{OwnChanges, family_key};
    use crate::errors::EXHAUSTED;
    use crate::family::Family;
    use crate::layout::{COUNT_BOUND, OwnRecord};
    use crate::tests::{Notes, Rig, note, note_key, run};

    #[test]
    fn a_batch_whose_count_would_reach_the_bound_is_refused() {
        covers!("LOC-012");
        let rig = Rig::new();
        let mut store = rig.open().unwrap();
        // As if this process had already made all but one of the seals the bound allows under
        // the family's first key: no rewrite can help a family that has no generation yet.
        store
            .used
            .insert(family_key(Notes::SPEC, 1), COUNT_BOUND - 1);
        let before = rig.entries();
        assert_eq!(
            run(store.put::<Notes>(note_key(1), note(1)))
                .unwrap_err()
                .code(),
            EXHAUSTED
        );
        assert_eq!(rig.entries(), before);
    }

    #[test]
    fn own_records_whose_count_would_reach_the_bound_are_refused() {
        covers!("LOC-012", "LOC-061");
        let rig = Rig::new();
        let mut store = rig.open().unwrap();
        store
            .used
            .insert(KeyId::Meta { generation: 1 }, COUNT_BOUND - 1);
        let before = rig.entries();
        let own = OwnChanges::put(OwnRecord::Epoch, 1_u64.to_be_bytes().to_vec());
        assert_eq!(
            run(store.commit(WriteBatch::new(), own))
                .unwrap_err()
                .code(),
            EXHAUSTED
        );
        assert_eq!(rig.entries(), before);
    }
}

#[cfg(test)]
mod phase_tests {
    //! The phases an opening tells (ARC-081): what a diagnosis of an opening that never ends
    //! reads, and nothing for a logger that does not keep the level.

    use std::sync::Arc;

    use firecraft_model::Level;
    use firecraft_ports::fakes::FakeClock;
    use firecraft_ports::{Logger, RingBufferSink};
    use firecraft_testkit::covers;

    use super::{Fencing, Store};
    use crate::tests::{FAMILIES, Notes, Rig, note, note_key, run};

    fn logger(level: Level) -> (Logger, Arc<RingBufferSink>) {
        let sink = Arc::new(RingBufferSink::default());
        let logger =
            Logger::new(sink.clone(), Arc::new(FakeClock::default())).with_max_level(level);
        (logger, sink)
    }

    fn messages(sink: &RingBufferSink) -> Vec<&'static str> {
        sink.entries()
            .iter()
            .map(|entry| entry.record.message().as_str())
            .collect()
    }

    #[test]
    fn opening_an_existing_store_tells_each_phase_as_it_begins_and_nothing_once_open() {
        covers!("ARC-081", "SEC-041");
        let rig = Rig::fenced();
        drop(rig.open_with(&FAMILIES, Fencing::Epoch).unwrap());
        let (logger, sink) = logger(Level::Debug);
        let mut store = run(Store::open_logged(
            rig.ports(),
            &FAMILIES,
            Fencing::Epoch,
            &logger,
        ))
        .unwrap();
        let told = messages(&sink);
        // In the order the opening of a store that exists takes them.
        let order = [
            "store opening: attempt",
            "store opening: looking for a record",
            "store opening: reading the device key's state",
            "store opening: reading every record",
            "store opening: checking the format",
            "store opening: opening the store's own records",
            "store opening: taking the store over",
            "store opening: sealing a record",
            "store opening: writing a batch",
            "store opening: reading the store again",
            "store opening: making room under the meta key",
            "store opening: cleaning up",
            "store opening: dropping the keys of a family's old generations",
            "store opening: dropping the old meta keys",
            "store opening: settling the copy before a migration",
            "store opening: looking for the copy before a migration",
            "store opening: opened",
        ];
        // Each phase is found after the one before it.
        let mut rest = told.iter();
        for phase in order {
            assert!(
                rest.any(|message| *message == phase),
                "{phase} is not told in order: {told:?}"
            );
        }
        // Static text alone: no code, fact or place that could carry a key, a name or a count.
        for entry in sink.entries() {
            assert_eq!(entry.record.level(), Level::Debug);
            assert!(entry.record.facts().is_empty(), "{}", entry.record);
            assert!(entry.record.code().is_none(), "{}", entry.record);
        }
        // Once open, the store's own writes tell nothing more.
        let before = sink.entries().len();
        run(store.put::<Notes>(note_key(1), note(1))).unwrap();
        assert_eq!(sink.entries().len(), before);
    }

    #[test]
    fn a_logger_that_keeps_no_debug_record_keeps_nothing_of_an_opening() {
        covers!("ARC-081", "SEC-041");
        let rig = Rig::fenced();
        let (logger, sink) = logger(Logger::DEFAULT_MAX_LEVEL);
        drop(
            run(Store::open_logged(
                rig.ports(),
                &FAMILIES,
                Fencing::Epoch,
                &logger,
            ))
            .unwrap(),
        );
        drop(
            run(Store::open_logged(
                rig.ports(),
                &FAMILIES,
                Fencing::Epoch,
                &logger,
            ))
            .unwrap(),
        );
        assert!(sink.entries().is_empty());
    }

    #[test]
    fn a_new_store_tells_that_it_is_created() {
        covers!("ARC-081");
        let rig = Rig::fenced();
        let (logger, sink) = logger(Level::Debug);
        drop(
            run(Store::open_logged(
                rig.ports(),
                &FAMILIES,
                Fencing::Epoch,
                &logger,
            ))
            .unwrap(),
        );
        let told = messages(&sink);
        assert!(
            told.contains(&"store opening: creating the device key"),
            "{told:?}"
        );
        assert!(
            told.contains(&"store opening: creating the store"),
            "{told:?}"
        );
        assert_eq!(told.last(), Some(&"store opening: opened"));
    }
}
