//! Setting, changing and removing the web passphrase (SEC-130, ADR-0017, ADR-0018), and what an
//! unlocked vault keeps with the store (SEC-078, LOC-067).
//!
//! Each of the three is one batch over records, keys and the copy kept before a migration,
//! carried by [`firecraft_ports::WholeStoreWrite`] and fenced by the epoch this tab holds: an
//! interruption before it commits leaves the store exactly as it was, one after leaves it exactly
//! in its new state. The key protector prepares the keys ([`Vault`]) and never writes them here;
//! this module prepares the records.
//!
//! On desktop the protector offers no vault and the store no such operation, and each call fails
//! with [`vault::UNSUPPORTED`] (ARC-022).

use std::collections::BTreeSet;
use std::sync::Arc;

use firecraft_model::{Category, Error, SecretBytes};
use firecraft_ports::keys::{NONCE_LEN, TAG_LEN};
use firecraft_ports::kv::PRECONDITION_FAILED;
use firecraft_ports::vault::{self, NotClean};
use firecraft_ports::{
    KeyId, KeyProtector, PendingVault, SealedSigningKey, Vault, VaultState, WholeBatch, WriteBatch,
};

use super::{Opened, PAGE, RecordKey, Store, family_key, own_records};
use crate::activity::{Activity, UndoSnapshots};
use crate::errors::{self, STORE_LOST};
use crate::family::{CREDENTIALS, Family, FamilySpec, Lookup};
use crate::layout::{
    COUNT_BOUND, META_FAMILY, META_SCHEMA, OwnRecord, Pointer, RECORDS, associated_data, envelope,
    generation_prefix, hashed_key, meta_prefix,
};
use crate::queries::{KnownNames, QueryHistory, SavedQueries};
use crate::records::{Connections, Credentials, RecordId};
use crate::usage::UsageHistory;
use crate::workspace::{SavedViews, Session};

/// The credentials saved on this device (SEC-076, SEC-130).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedCredentials {
    /// Those asked about that are saved, each once.
    pub named: Vec<RecordId>,
    /// How many more there are.
    pub others: u64,
}

/// The records of one family, opened, to be sealed again under a new generation.
struct Opening {
    spec: FamilySpec,
    /// Its live pointer; `None` for a family that has never held a record.
    current: Option<Pointer>,
    records: Vec<Reopened>,
}

/// One record, opened.
struct Reopened {
    /// The natural key its plaintext holds, or `None` for a family read in order, whose suffix
    /// is the sequence number it keeps.
    natural: Option<Vec<u8>>,
    suffix: String,
    plaintext: SecretBytes,
}

impl Store {
    /// The vault of the key protector, or [`vault::UNSUPPORTED`].
    fn vault_of(keys: &Arc<dyn KeyProtector>) -> Result<&dyn Vault, Error> {
        keys.vault().ok_or_else(vault::unsupported)
    }

    /// Whether a passphrase is set and this instance holds its keys.
    pub(super) async fn vault_unlocked(&self) -> Result<bool, Error> {
        match self.ports.keys.vault() {
            Some(vault) => Ok(vault.state().await? == VaultState::Unlocked),
            None => Ok(false),
        }
    }

    /// What an unlocked vault still owes once this instance holds the store: the keys the unlock
    /// made are stored (SEC-078, SEC-129), and saved service account keys whose credential is
    /// gone are dropped (LOC-067).
    pub(super) async fn keep_vault(&mut self) -> Result<(), Error> {
        if self.not_held.is_some() || !self.vault_unlocked().await? {
            return Ok(());
        }
        let keys = Arc::clone(&self.ports.keys);
        Self::vault_of(&keys)?
            .keep_made(self.copy_fence())
            .await
            .map_err(|error| self.fenced_copy_error(error))?;
        // Below the root of the origin the saved keys are the root's (SEC-079).
        if !Self::vault_of(&keys)?.tidies_signing_keys() {
            return Ok(());
        }
        self.sweep_signing_keys().await
    }

    /// Drops every saved service account key whose credential has no record any more (LOC-067):
    /// at start, and after a deletion of credentials, whose record goes first (SEC-078). A
    /// record that cannot be read keeps its key, since it exists.
    ///
    /// # Errors
    ///
    /// [`STORE_LOST`] when another tab took the store over; or an error of a port.
    pub async fn sweep_signing_keys(&mut self) -> Result<(), Error> {
        let keys = Arc::clone(&self.ports.keys);
        let Some(vault) = keys.vault() else {
            return Ok(());
        };
        if !self.knows(CREDENTIALS.id()) || !self.vault_unlocked().await? {
            return Ok(());
        }
        let Ok(state) = self.not_refused(CREDENTIALS) else {
            // Which credentials exist is not known: every key is kept.
            return Ok(());
        };
        let mut gone = Vec::new();
        for id in vault.signing_keys().await? {
            let kept = match state.current {
                None => false,
                Some(current) => {
                    let key = RecordKey::Natural(id.as_bytes().to_vec());
                    let key = self
                        .store_key(CREDENTIALS, current.generation, &key)
                        .await?;
                    self.ports.kv.get(RECORDS, key.as_bytes()).await?.is_some()
                }
            };
            if !kept {
                gone.push(id);
            }
        }
        if gone.is_empty() {
            return Ok(());
        }
        vault
            .drop_signing_keys(gone, self.copy_fence())
            .await
            .map_err(|error| self.fenced_copy_error(error))
    }

    /// Whether the store holds any record of `family`, of any generation: told by its store keys,
    /// without reading what a record holds (SEC-079).
    ///
    /// # Errors
    ///
    /// An error of the `KvStore` port.
    pub async fn holds_any(&self, family: FamilySpec) -> Result<bool, Error> {
        let range = firecraft_ports::KeyRange::prefix(format!("{}/", family.id()).as_bytes());
        Ok(!self.ports.kv.scan(RECORDS, range, 1).await?.is_empty())
    }

    /// The credentials saved on this device, told by the store keys and the names of the saved
    /// keys: everything that removing the passphrase deletes (SEC-130), records that cannot be
    /// read and keys without a record included. `named` are those the connections name.
    ///
    /// # Errors
    ///
    /// An error of a port.
    pub async fn saved_credentials(&self, named: &[RecordId]) -> Result<SavedCredentials, Error> {
        // The keyed hash that ends a store key is the same in every generation, so a credential
        // that a migration holds twice counts once.
        let hash = |key: &str| key.rsplit('/').next().map(str::to_owned);
        let mut saved: BTreeSet<String> = self
            .keys_under(&format!("{}/", CREDENTIALS.id()))
            .await?
            .iter()
            .filter_map(|key| hash(&String::from_utf8_lossy(key)))
            .collect();
        let of = async |id: &str| {
            let key = RecordKey::Natural(id.as_bytes().to_vec());
            let key = self.store_key(CREDENTIALS, 1, &key).await?;
            Ok::<_, Error>(hash(&key).unwrap_or_default())
        };
        if let Some(vault) = self.ports.keys.vault() {
            for id in vault.signing_keys().await? {
                saved.insert(of(&id).await?);
            }
        }
        let mut found = Vec::new();
        for id in named {
            if saved.contains(&of(id.as_str()).await?) && !found.contains(id) {
                found.push(id.clone());
            }
        }
        let others = saved.len().saturating_sub(found.len());
        Ok(SavedCredentials {
            named: found,
            others: u64::try_from(others).unwrap_or(u64::MAX),
        })
    }

    /// Fails with [`STORE_LOST`] when the store's own records are no longer those of the meta
    /// generation this instance holds: another tab set the passphrase or replaced the meta key,
    /// and what is missing here may be there under keys this tab does not hold (SEC-130,
    /// ARC-045). Asked only where nothing was found, so that a store under other keys never
    /// looks like an empty one.
    pub(super) async fn still_here(&self) -> Result<(), Error> {
        if self.fencing != super::Fencing::Epoch || self.epoch_sealed.is_none() {
            return Ok(());
        }
        let key = OwnRecord::Epoch.key(self.meta);
        match self.ports.kv.get(RECORDS, key.as_bytes()).await? {
            Some(_) => Ok(()),
            None => Err(errors::error(Category::Conflict, STORE_LOST)),
        }
    }

    /// Saves the service account key of the credential `credential_id` under the passphrase
    /// (SEC-078), and returns the signer's sealed form for the credential's record, which the
    /// caller writes next. A key whose record is never written is dropped at the next start.
    ///
    /// # Errors
    ///
    /// [`vault::NOT_SET`] without a passphrase; [`vault::WRONG`] and the other refusals of
    /// SEC-078; [`STORE_LOST`]; or an error of a port. Nothing was changed then.
    pub async fn save_signing_key(
        &self,
        credential_id: &str,
        private_key_pem: SecretBytes,
        passphrase: SecretBytes,
    ) -> Result<SealedSigningKey, Error> {
        if let Some(refusal) = self.write_refusal() {
            return Err(refusal);
        }
        Self::vault_of(&self.ports.keys)?
            .save_signing_key(
                credential_id.to_owned(),
                private_key_pem,
                passphrase,
                self.copy_fence(),
            )
            .await
            .map_err(|error| self.fenced_copy_error(error))
    }

    /// Writes `records` with what `pending` prepared, in one batch under this tab's epoch, after
    /// which the prepared keys are the live ones (SEC-130).
    async fn commit_pending(
        &self,
        pending: &dyn PendingVault,
        records: WriteBatch,
    ) -> Result<(), Error> {
        let (keys, copy) = pending.changes();
        self.write_whole(WholeBatch {
            records,
            keys,
            copy,
        })
        .await?;
        pending.committed();
        Ok(())
    }

    /// Writes `batch` in one transaction, fenced by the epoch this instance holds (ARC-024,
    /// ARC-045).
    pub(super) async fn write_whole(&self, mut batch: WholeBatch) -> Result<(), Error> {
        let whole = self.ports.kv.whole().ok_or_else(vault::unsupported)?;
        if let Some(fence) = self.copy_fence() {
            batch.records = batch
                .records
                .require(fence.table, fence.key, fence.expected);
        }
        match whole.write_whole(batch).await {
            Err(error) if error.code() == PRECONDITION_FAILED => {
                Err(errors::error(Category::Conflict, STORE_LOST))
            }
            other => other,
        }
    }

    /// Fails unless the store is clean enough for a passphrase to be set (SEC-130, ADR-0018
    /// decision 8): no family refused, and none with a migration or rewrite that has not
    /// finished. Records set aside are found as they are read.
    fn check_clean(&self) -> Result<(), Error> {
        if self.families.values().any(|state| state.refused.is_some()) {
            return Err(vault::store_not_clean(NotClean::Refused));
        }
        let moving = self.families.values().any(|state| state.next.is_some())
            || self.upgrade_due
            || self.migration_pending();
        if moving {
            return Err(vault::store_not_clean(NotClean::Migrating));
        }
        Ok(())
    }

    /// Sets `passphrase` (SEC-130): every record is sealed again under new keys that only the
    /// passphrase opens, each family as a new generation with the sequence numbers its records
    /// had, and the store's own records as a new meta generation; one batch puts them, the
    /// wrapped keys and the `passphrase` record in place of all there was.
    ///
    /// # Errors
    ///
    /// [`vault::UNSUPPORTED`] on desktop; the refusal of [`Store::write_refusal`];
    /// [`vault::ALREADY_SET`]; [`vault::PREMIGRATION_COPY`] while the copy exists;
    /// [`vault::STORE_NOT_CLEAN`] with its reason; [`vault::STORE_TOO_LARGE`]; the refusals of
    /// SEC-078; [`STORE_LOST`] when another tab took the store over; or an error of a port. The
    /// store is exactly as it was then.
    pub async fn set_passphrase(&mut self, passphrase: SecretBytes) -> Result<(), Error> {
        let keys = Arc::clone(&self.ports.keys);
        let vault = Self::vault_of(&keys)?;
        if let Some(refusal) = self.write_refusal() {
            return Err(refusal);
        }
        if vault.state().await? != VaultState::NoPassphrase {
            return Err(vault::already_set());
        }
        if self.has_copy().await? {
            return Err(vault::premigration_copy());
        }
        self.check_clean()?;
        let bytes = self.stored_bytes().await?;
        if bytes > vault::MAX_STORE_BYTES {
            return Err(vault::store_too_large(bytes));
        }
        let mut families = Vec::with_capacity(self.known.len());
        for spec in self.known.clone() {
            families.push(self.open_family(spec).await?);
        }

        let old_meta = self.meta;
        let meta = old_meta.checked_add(1).ok_or_else(errors::exhausted)?;
        let mut live = vec![KeyId::Meta { generation: meta }];
        for family in &families {
            live.push(family_key(family.spec, next_generation(family.current)?));
        }
        let pending = vault.begin_set(passphrase, live).await?;

        // Every key there is goes, and every record goes back in under the new ones.
        let mut batch = WriteBatch::new();
        for prefix in families
            .iter()
            .map(|family| format!("{}/", family.spec.id()))
            .chain([meta_prefix(old_meta)])
        {
            for key in self.keys_under(&prefix).await? {
                batch = batch.delete(RECORDS, key);
            }
        }
        let mut states = self.families.clone();
        for family in families {
            let Some(current) = family.current else {
                continue;
            };
            let generation = next_generation(Some(current))?;
            let key = family_key(family.spec, generation);
            let id = family.spec.id();
            let seals = u64::try_from(family.records.len()).map_err(|_| errors::exhausted())?;
            let count = self
                .raise(key, 0, seals.max(1))?
                .filter(|count| *count < COUNT_BOUND)
                .ok_or_else(errors::exhausted)?;
            for record in family.records {
                let store_key = match &record.natural {
                    None => format!("{}{}", generation_prefix(id, generation), record.suffix),
                    Some(natural) => {
                        let hash = pending
                            .keyed_hash(family.spec.key_family(), natural)
                            .await?;
                        hashed_key(id, generation, &hash)
                    }
                };
                let sealed = self
                    .seal_pending(
                        &*pending,
                        key,
                        id,
                        &store_key,
                        current.schema_version,
                        record.plaintext.expose(),
                    )
                    .await?;
                batch = batch.put(RECORDS, store_key.into_bytes(), sealed);
            }
            states.entry(id.to_owned()).or_default().current = Some(Pointer {
                generation,
                schema_version: current.schema_version,
                count,
            });
        }

        let meta_key = KeyId::Meta { generation: meta };
        let mut own = own_records(self.format, self.epoch, &states);
        let seals = u64::try_from(own.len())
            .map_err(|_| errors::exhausted())?
            .saturating_add(1);
        let count = self
            .raise(meta_key, 0, seals)?
            .filter(|count| *count < COUNT_BOUND)
            .ok_or_else(errors::exhausted)?;
        own.push((OwnRecord::Count, count.to_be_bytes().to_vec()));
        let mut epoch_sealed = None;
        for (record, plaintext) in own {
            let key = record.key(meta);
            let sealed = self
                .seal_pending(
                    &*pending,
                    meta_key,
                    META_FAMILY,
                    &key,
                    META_SCHEMA,
                    &plaintext,
                )
                .await?;
            if record == OwnRecord::Epoch {
                epoch_sealed = Some(sealed.clone());
            }
            batch = batch.put(RECORDS, key.into_bytes(), sealed);
        }
        self.commit_pending(&*pending, batch).await?;
        self.meta = meta;
        self.meta_reserved = count;
        self.epoch_sealed = epoch_sealed;
        self.families = states;
        Ok(())
    }

    /// Changes the passphrase from `current` to `new` (SEC-130): the keys, those of the copy
    /// kept before a migration included, are wrapped again; the records stay as they are.
    ///
    /// # Errors
    ///
    /// [`vault::UNSUPPORTED`] on desktop; the refusal of [`Store::write_refusal`];
    /// [`vault::NOT_SET`]; [`vault::WRONG`]; the refusals of SEC-078; [`STORE_LOST`]; or an error
    /// of a port. Nothing was changed then.
    pub async fn change_passphrase(
        &mut self,
        current: SecretBytes,
        new: SecretBytes,
    ) -> Result<(), Error> {
        let keys = Arc::clone(&self.ports.keys);
        let vault = Self::vault_of(&keys)?;
        if let Some(refusal) = self.write_refusal() {
            return Err(refusal);
        }
        let pending = vault.begin_change(current, new).await?;
        self.commit_pending(&*pending, WriteBatch::new()).await
    }

    /// Removes the passphrase `current` (SEC-130), and with it every saved credential, since
    /// none is kept without one (SEC-076); the other records stay as they are.
    ///
    /// # Errors
    ///
    /// As [`Store::change_passphrase`]; [`vault::PREMIGRATION_COPY`] while the copy exists; and
    /// the refusal of the `credentials` family, whose records would otherwise be left without
    /// the passphrase.
    pub async fn remove_passphrase(&mut self, current: SecretBytes) -> Result<(), Error> {
        let keys = Arc::clone(&self.ports.keys);
        let vault = Self::vault_of(&keys)?;
        if let Some(refusal) = self.write_refusal() {
            return Err(refusal);
        }
        if self.has_copy().await? {
            return Err(vault::premigration_copy());
        }
        self.not_refused(CREDENTIALS)?;
        let pending = vault.begin_removal(current).await?;
        let records = self
            .keys_under(&format!("{}/", CREDENTIALS.id()))
            .await?
            .into_iter()
            .fold(WriteBatch::new(), |batch, key| batch.delete(RECORDS, key));
        self.commit_pending(&*pending, records).await
    }

    /// Opens every record of the live generation of `spec`, with what its new store key is made
    /// of. One that cannot be read refuses the setting (LOC-015, SEC-130), and so does one whose
    /// natural key is not the one its store key was made of, which would be lost under another.
    async fn open_family(&self, spec: FamilySpec) -> Result<Opening, Error> {
        let unreadable = || vault::store_not_clean(NotClean::Unreadable);
        let current = self.state(spec.id()).current;
        let mut records = Vec::new();
        let Some(live) = current else {
            return Ok(Opening {
                spec,
                current,
                records,
            });
        };
        let prefix = generation_prefix(spec.id(), live.generation);
        let mut after = None;
        loop {
            let page = self.scan_page(&prefix, after.take(), PAGE).await?;
            let Some((last, _)) = page.last() else {
                break;
            };
            after = Some(last.clone());
            for (key, stored) in page {
                let store_key = String::from_utf8(key).map_err(|_| unreadable())?;
                let suffix = store_key
                    .strip_prefix(&prefix)
                    .ok_or_else(errors::damaged)?
                    .to_owned();
                let opened = self
                    .open_stored(
                        family_key(spec, live.generation),
                        spec.id(),
                        &store_key,
                        live.schema_version,
                        &stored,
                    )
                    .await?;
                let Opened::Plain(plaintext) = opened else {
                    return Err(unreadable());
                };
                let found = record_key(spec, live.schema_version, plaintext.expose())
                    .ok_or_else(unreadable)?;
                let natural = match (spec.lookup(), found) {
                    (Lookup::InOrder, _) => None,
                    (Lookup::NaturalKey, Some(RecordKey::Natural(natural))) => {
                        let key = RecordKey::Natural(natural);
                        if self.store_key(spec, live.generation, &key).await? != store_key {
                            return Err(unreadable());
                        }
                        let RecordKey::Natural(natural) = key else {
                            return Err(unreadable());
                        };
                        Some(natural)
                    }
                    (Lookup::NaturalKey, _) => return Err(unreadable()),
                };
                records.push(Reopened {
                    natural,
                    suffix,
                    plaintext,
                });
            }
        }
        Ok(Opening {
            spec,
            current,
            records,
        })
    }

    /// [`Store::seal`] under a key that is not live yet, counted before it is made (LOC-012).
    async fn seal_pending(
        &mut self,
        pending: &dyn PendingVault,
        key: KeyId,
        family: &str,
        store_key: &str,
        schema_version: u32,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let used = self.used.entry(key).or_insert(0);
        *used = used.saturating_add(1);
        let mut nonce = [0_u8; NONCE_LEN];
        self.ports.random.fill(&mut nonce)?;
        let data = associated_data(family, store_key, schema_version);
        let sealed = pending.seal(key, nonce, plaintext, &data).await?;
        if sealed.len() != plaintext.len().saturating_add(TAG_LEN) {
            return Err(errors::adapter_contract());
        }
        Ok(envelope(&nonce, &sealed))
    }
}

/// The generation a family's records are sealed under when a passphrase is set: the one after
/// the live one, or the first.
fn next_generation(current: Option<Pointer>) -> Result<u32, Error> {
    match current {
        None => Ok(1),
        Some(current) => current
            .generation
            .checked_add(1)
            .ok_or_else(errors::exhausted),
    }
}

/// The key of the record `plaintext` of `spec` holds: `None` when it is not a record of that
/// family and version, `Some(None)` for a family read in order, whose records do not hold their
/// number, and otherwise its natural key (LOC-068; spec 004, section 2).
#[allow(
    clippy::option_option,
    reason = "the outer option says whether the plaintext is a record at all"
)]
fn record_key(
    spec: FamilySpec,
    schema_version: u32,
    plaintext: &[u8],
) -> Option<Option<RecordKey>> {
    fn read<F: Family>(schema_version: u32, plaintext: &[u8]) -> Option<F::Record> {
        F::decode(schema_version, plaintext)
    }
    let version = schema_version;
    let key = match spec.id() {
        // One record, whose natural key is empty. Its type is the engine's, which reads it
        // before the passphrase is set.
        "settings" => RecordKey::Natural(Vec::new()),
        "connections" => read::<Connections>(version, plaintext)?.id.record_key(),
        "credentials" => read::<Credentials>(version, plaintext)?.id()?.record_key(),
        "workspace_session" => {
            read::<Session>(version, plaintext)?;
            crate::workspace::session_key()
        }
        "saved_queries" => read::<SavedQueries>(version, plaintext)?.id.record_key(),
        "known_names" => read::<KnownNames>(version, plaintext)?.record_key().ok()?,
        "usage_history" => read::<UsageHistory>(version, plaintext)?
            .record_key()
            .ok()?,
        "saved_views" => read::<SavedViews>(version, plaintext)?.record_key().ok()?,
        "query_history" => return read::<QueryHistory>(version, plaintext).map(|_| None),
        "activity" => return read::<Activity>(version, plaintext).map(|_| None),
        "undo_snapshots" => return read::<UndoSnapshots>(version, plaintext).map(|_| None),
        _ => return None,
    };
    Some(Some(key))
}
