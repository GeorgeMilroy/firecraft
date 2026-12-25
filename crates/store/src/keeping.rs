//! Keeping connections and their credentials (CON-054, CON-132, SEC-001, SEC-007, SEC-076).
//!
//! Where a credential is kept is decided once, by the configuration of the platform, as a
//! [`CredentialHome`]:
//!
//! - [`CredentialHome::Vault`] (desktop): sealed in the store's `credentials` family under the
//!   device-bound key (SEC-001, ADR-0005).
//! - [`CredentialHome::Session`] (the web until SEC-078): in memory only, for as long as the tab
//!   lives (SEC-076). The store of such a configuration is opened without the `credentials`
//!   family ([`families_for`]), and a [`Keeper`] for it refuses a store that has the family, so
//!   no code path of this configuration can write a credential record: the store itself refuses
//!   to, with `store.family.unknown`.
//!
//! - [`CredentialHome::Passphrase`] (the web from SEC-078): in memory as for the session, unless
//!   the user saves one on the device ([`Keeper::save_on_device`]), which needs a passphrase.
//!   The record is sealed in the `credentials` family, and the key is kept apart, wrapped under
//!   the passphrase ([`Store::save_signing_key`]).
//!
//! A connection is saved with a new credential in one batch, which also deletes a credential the
//! connection named before and that nothing uses any more; removing the last connection
//! that uses a credential deletes the credential in the same batch (CON-054, SEC-007), except a
//! Google sign-in, which stays until the account is signed out (CON-132), and an OAuth client,
//! which stays until the user removes it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{Signer, vault};

use crate::family::{
    ACTIVITY, CONNECTIONS, CREDENTIALS, FAMILIES, FamilySpec, KNOWN_NAMES, QUERY_HISTORY,
    SAVED_QUERIES, SAVED_VIEWS, SETTINGS, UNDO_SNAPSHOTS, USAGE_HISTORY, WORKSPACE_SESSION,
};
use crate::records::{
    ConnectionRecord, Connections, CredentialRecord, Credentials, RecordId, ServiceAccountKeyRecord,
};
use crate::store::{Change, Deletion, Found, SavedCredentials, Store, Witness};

/// Where credentials are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CredentialHome {
    /// Sealed in the store (desktop, SEC-001).
    Vault,
    /// In memory, for the session only (the web until SEC-078, SEC-076).
    Session,
    /// In memory, for the session, unless the user asks to save one on the device, which is
    /// possible only under a passphrase (the web, SEC-076, SEC-078). The store is opened with
    /// the `credentials` family in every session, also one that saves none.
    Passphrase,
}

/// The families a store of `home` is opened with: every family of [`FAMILIES`] for the vault,
/// and the same without `credentials` for the session, so that the store refuses every
/// credential record (SEC-076). A family a later package adds is listed in both.
#[must_use]
pub const fn families_for(home: CredentialHome) -> &'static [FamilySpec] {
    const SESSION: [FamilySpec; 10] = [
        SETTINGS,
        CONNECTIONS,
        WORKSPACE_SESSION,
        SAVED_QUERIES,
        QUERY_HISTORY,
        KNOWN_NAMES,
        ACTIVITY,
        UNDO_SNAPSHOTS,
        USAGE_HISTORY,
        SAVED_VIEWS,
    ];
    match home {
        CredentialHome::Vault | CredentialHome::Passphrase => &FAMILIES,
        CredentialHome::Session => &SESSION,
    }
}

/// A [`Keeper`] for the session was given a store that can hold credentials (SEC-076).
pub const SESSION_STORE_HOLDS_CREDENTIALS: firecraft_model::ErrorCode =
    error_code!("store.keeping.session_store_holds_credentials");

/// A connection names a credential other than the one saved with it, or one that does not
/// exist.
pub const CREDENTIAL_MISMATCH: firecraft_model::ErrorCode =
    error_code!("store.keeping.credential_mismatch");

/// No connection has the ID.
pub const NO_SUCH_CONNECTION: firecraft_model::ErrorCode =
    error_code!("store.keeping.no_such_connection");

/// A credential can be replaced on condition only where it is stored: the session holds its
/// credentials in memory, and no source of the session renews one (CON-135 is desktop only).
pub const REPLACE_NEEDS_VAULT: firecraft_model::ErrorCode =
    error_code!("store.keeping.replace_needs_vault");

/// A Google sign-in or an OAuth client is kept only where credentials are stored: the session
/// keeps no Google sign-in (CON-080 is desktop only in M1).
pub const SIGN_IN_NEEDS_VAULT: firecraft_model::ErrorCode =
    error_code!("store.keeping.sign_in_needs_vault");

/// This configuration saves no credential on the device: a page whose store is opened for the
/// session's credentials alone (SEC-076).
pub const NOT_SAVED_HERE: firecraft_model::ErrorCode = error_code!("store.keeping.not_saved_here");

/// A connection record was given to be saved under another connection's ID.
pub const ID_MISMATCH: firecraft_model::ErrorCode = error_code!("store.keeping.id_mismatch");

/// An OAuth client is used by a Google sign-in, which must be signed out first (CON-133).
pub const CLIENT_IN_USE: firecraft_model::ErrorCode = error_code!("store.keeping.client_in_use");

/// The proof that a credential record was written where it is kept: what an access token that
/// waits for that write takes to be released (CON-132, CON-135, `firecraft_auth::google::kept`).
/// Only the keeper's writes of a credential make one, and only once the store committed the
/// write; it has no public constructor and cannot be cloned:
///
/// ```compile_fail
/// let forged = firecraft_store::keeping::Written { _committed: () };
/// ```
#[derive(Debug)]
#[must_use = "the proof of a write releases the access token that waits for it"]
pub struct Written {
    _committed: (),
}

impl Written {
    const fn committed() -> Self {
        Self { _committed: () }
    }
}

impl firecraft_auth::google::Kept for Written {}

/// A credential as it was read, with what the store held for it ([`Keeper::credential_as_read`]).
#[derive(Debug)]
pub struct ReadCredential {
    /// The record: a copy whose secrets erase themselves.
    pub record: CredentialRecord,
    witness: Witness,
}

/// What removing a connection did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Removal {
    /// The connection and the credential that only it used were deleted together.
    WithCredential,
    /// The connection was deleted; its credential, if it had one, stays: another connection uses
    /// it, or it is a kind that outlives its connections.
    ConnectionOnly,
    /// The connection was deleted. It was the last readable one to use its credential, which
    /// would have gone with it, but some saved connections cannot be read and one of them may
    /// name it: the credential is kept (LOC-015, SEC-007).
    KeptForUnreadable,
}

/// What saving a connection did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Saved {
    /// The connection was saved, and the credential it no longer names, if that one goes with
    /// its last connection, was deleted with the save.
    Done,
    /// The connection was saved. The credential it no longer names would have gone, but some
    /// saved connections cannot be read and one of them may name it: it is kept (LOC-015,
    /// SEC-007).
    OldKeptForUnreadable,
}

/// What becomes of a service account key when one connection no longer uses it, by its removal or by
/// the replacement of its credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GivenUp {
    /// The key is saved on this device for this connection, and not only held for the session.
    pub on_device: bool,
    /// It is deleted: no other connection uses it as it is kept.
    pub destroyed: bool,
    /// How many other connections use it as it is kept.
    pub others: usize,
    /// The other connections that have the same key saved on this device once more.
    pub copies: Copies,
    /// It would be deleted, but some saved connections cannot be read and one of them may name it.
    pub kept_for_unreadable: bool,
}

/// The connections that have a service account key saved on this device under another ID, because its
/// file was given more than once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Copies {
    /// How many have the same key.
    pub same: usize,
    /// How many have a key of the same service account of which it cannot be told whether it is the
    /// same one: a key file named no key, and the keys themselves cannot be read here (SEC-003).
    pub perhaps: usize,
}

/// What a signed-out account's connections became.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignedOut {
    /// Those removed with it.
    pub removed: Vec<RecordId>,
    /// Those that stay, without a credential.
    pub left: Vec<RecordId>,
}

/// The credential that a save or a removal leaves without a readable user.
enum Unused {
    /// None: the connection named none, another connection uses it, or it outlives its
    /// connections.
    None,
    /// This one, which goes.
    Goes(RecordId),
    /// One that would go, kept because a connection that cannot be read may name it.
    Kept,
}

/// Saves, reads and removes connections and their credentials, keeping each credential where
/// its [`CredentialHome`] says.
pub struct Keeper {
    home: CredentialHome,
    /// The credentials of the session ([`CredentialHome::Session`],
    /// [`CredentialHome::Passphrase`]); always empty for the vault.
    session: Mutex<HashMap<RecordId, CredentialRecord>>,
    /// The signer whose keys the session's service account keys name, told to let go of each
    /// one the session drops ([`Keeper::releasing_through`]).
    signer: Option<Arc<dyn Signer>>,
    /// Whether the page is not at the root of its origin, where the credentials saved on the
    /// device are the root's ([`Keeper::below_root`]).
    below_root: bool,
}

impl std::fmt::Debug for Keeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keeper")
            .field("home", &self.home)
            .finish_non_exhaustive()
    }
}

impl Keeper {
    /// A keeper for `store`, keeping credentials in `home`.
    ///
    /// # Errors
    ///
    /// [`SESSION_STORE_HOLDS_CREDENTIALS`] for the session and a store opened with the
    /// `credentials` family: such a configuration could write a credential (SEC-076).
    pub fn new(store: &Store, home: CredentialHome) -> Result<Self, Error> {
        if home == CredentialHome::Session && store.knows(CREDENTIALS.id()) {
            return Err(Error::new(
                Category::Internal,
                SESSION_STORE_HOLDS_CREDENTIALS,
            ));
        }
        Ok(Self {
            home,
            session: Mutex::new(HashMap::new()),
            signer: None,
            below_root: false,
        })
    }

    /// The same keeper, for a page that is not at the root of its origin (SEC-079): it saves no
    /// credential on the device, never reads one that the app at the root saved, and refuses to
    /// remove a connection or a credential while the store holds one
    /// ([`NOT_AT_ROOT`](firecraft_ports::vault::NOT_AT_ROOT)).
    #[must_use]
    pub const fn below_root(mut self, below_root: bool) -> Self {
        self.below_root = below_root;
        self
    }

    /// Whether this keeper uses only what the session holds.
    fn session_only(&self) -> bool {
        self.home == CredentialHome::Session || self.below_root
    }

    /// Refuses a removal below the root while the store holds a credential the app at the root
    /// saved: told by counting its keys, never by reading a record (SEC-079).
    async fn removal_allowed(&self, store: &Store) -> Result<(), Error> {
        if self.below_root && store.holds_any(CREDENTIALS).await? {
            return Err(vault::not_at_root());
        }
        Ok(())
    }

    /// The credentials saved on the device, of which `named` are those the connections name: what
    /// removing the passphrase deletes (SEC-130), whether it can be read or not. None below the
    /// root, and none in the session.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub async fn saved_on_device(
        &self,
        store: &Store,
        named: &[RecordId],
    ) -> Result<SavedCredentials, Error> {
        if self.session_only() {
            return Ok(SavedCredentials::default());
        }
        store.saved_credentials(named).await
    }

    /// The same keeper, which tells `signer` to let go of the key of every service account key
    /// the session drops: when its last connection is removed, when it is replaced, and when the
    /// keeper itself goes, as at **Erase all data** (CON-054, SEC-076, SEC-092). On the web the
    /// signer holds such a key apart from the credential, which is only a handle (SEC-003); on
    /// desktop releasing does nothing, and the vault keeps no credential in the session anyway.
    #[must_use]
    pub fn releasing_through(mut self, signer: Arc<dyn Signer>) -> Self {
        self.signer = Some(signer);
        self
    }

    /// Drops the session's credential `id`, letting the signer go of its key.
    fn drop_from_session(&self, id: &RecordId) {
        let dropped = self.session().remove(id);
        if let Some(record) = dropped {
            self.release(&record);
        }
    }

    /// The credential `id` out of the session of `earlier`, which this keeper then holds instead:
    /// for a store that the same session closed and opened anew. `None` when neither holds it. What
    /// is left with `earlier` goes with it.
    pub fn take_from(&self, earlier: &Self, id: &RecordId) -> Option<CredentialRecord> {
        let taken = earlier.session().remove(id);
        let mut session = self.session();
        if let Some(record) = taken {
            session.insert(id.clone(), record);
        }
        session.get(id).map(CredentialRecord::duplicate)
    }

    /// Tells the signer to let go of the key `record` holds, if it is a service account key.
    fn release(&self, record: &CredentialRecord) {
        if let (Some(signer), CredentialRecord::ServiceAccountKey(key)) = (&self.signer, record) {
            signer.release(&key.signing_key());
        }
    }

    /// Where credentials are kept.
    #[must_use]
    pub const fn home(&self) -> CredentialHome {
        self.home
    }

    fn session(&self) -> std::sync::MutexGuard<'_, HashMap<RecordId, CredentialRecord>> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Saves the connection `id`, and with it `credential`, which it must name. Both are written
    /// in one batch; in the session only the connection is written, and the credential is held
    /// in memory.
    ///
    /// When the stored connection named another credential that this save leaves without a use
    /// and that goes with its last connection (a service account key), that credential is deleted
    /// in the same batch, or dropped from the session's memory (SEC-007, CON-054, CON-101).
    ///
    /// When some saved connections cannot be read, one of them may name that credential: it is
    /// then kept, and the result says so (LOC-015).
    ///
    /// # Errors
    ///
    /// [`ID_MISMATCH`] when the record's ID is not `id`; [`CREDENTIAL_MISMATCH`] when the
    /// connection does not name the credential given, or names one when none is given and none
    /// is kept; otherwise the store's error.
    pub async fn save(
        &self,
        store: &mut Store,
        id: &RecordId,
        connection: ConnectionRecord,
        credential: Option<(RecordId, CredentialRecord)>,
    ) -> Result<Saved, Error> {
        let on_device = self.home == CredentialHome::Vault;
        self.save_in(store, id, connection, credential, on_device)
            .await
    }

    /// [`Keeper::save`], with `credential` saved on the device: what the user asks for with
    /// **Save on this device** under a passphrase (SEC-076, SEC-078). The record's key was saved
    /// just before ([`Store::save_signing_key`]), and the record is written with the connection.
    /// A copy the session held is dropped.
    ///
    /// # Errors
    ///
    /// [`NOT_SAVED_HERE`] in [`CredentialHome::Session`];
    /// [`NOT_AT_ROOT`](firecraft_ports::vault::NOT_AT_ROOT) below the root; otherwise as [`Keeper::save`].
    pub async fn save_on_device(
        &self,
        store: &mut Store,
        id: &RecordId,
        connection: ConnectionRecord,
        credential: (RecordId, CredentialRecord),
    ) -> Result<Saved, Error> {
        if self.home == CredentialHome::Session {
            return Err(Error::new(Category::Unsupported, NOT_SAVED_HERE));
        }
        if self.below_root {
            return Err(vault::not_at_root());
        }
        self.save_in(store, id, connection, Some(credential), true)
            .await
    }

    async fn save_in(
        &self,
        store: &mut Store,
        id: &RecordId,
        connection: ConnectionRecord,
        credential: Option<(RecordId, CredentialRecord)>,
        on_device: bool,
    ) -> Result<Saved, Error> {
        if connection.id != *id {
            return Err(Error::new(Category::InvalidInput, ID_MISMATCH));
        }
        match (&connection.credential, &credential) {
            (Some(named), Some((given, _))) if named == given => {}
            (None, None) => {}
            (Some(named), None) if self.credential(store, named).await?.is_some() => {}
            _ => return Err(Error::new(Category::InvalidInput, CREDENTIAL_MISMATCH)),
        }
        let (replaced, saved) = match self
            .replaced(store, id, connection.credential.as_ref())
            .await?
        {
            Unused::None => (None, Saved::Done),
            Unused::Goes(old) => (Some(old), Saved::Done),
            Unused::Kept => (None, Saved::OldKeptForUnreadable),
        };
        let put_connection = vec![Change::Put(id.record_key(), connection)];
        let mut credentials = Vec::new();
        let mut for_session = None;
        // Saved on the device, a credential leaves no copy in the session.
        let mut leaves_session = None;
        match credential {
            Some((credential_id, record)) if on_device => {
                let record = holding_its_id(&credential_id, record);
                credentials.push(Change::Put(credential_id.record_key(), record));
                leaves_session = Some(credential_id);
            }
            other => for_session = other,
        }
        let old_in_session = replaced.as_ref().is_some_and(|old| self.in_session(old));
        let old_on_device = replaced.as_ref().filter(|_| !old_in_session);
        if let Some(old) = old_on_device {
            credentials.push(Change::Delete(old.record_key()));
        }
        if credentials.is_empty() {
            store.write::<Connections>(put_connection).await?;
        } else if old_on_device.is_some() {
            // The old credential goes (CON-054): a deletion of LOC-073, which takes the copy
            // kept before a migration with it.
            store
                .write_pair_deletion::<Connections, Credentials>(put_connection, credentials)
                .await?;
            Self::drop_saved_keys(store).await;
        } else {
            store
                .write_pair::<Connections, Credentials>(put_connection, credentials)
                .await?;
        }
        for gone in replaced
            .iter()
            .filter(|_| old_in_session)
            .chain(&leaves_session)
        {
            self.drop_from_session(gone);
        }
        if let Some((credential_id, record)) = for_session {
            let previous = self.session().insert(credential_id, record);
            if let Some(previous) = previous {
                self.release(&previous);
            }
        }
        Ok(saved)
    }

    /// Whether the session holds the credential `id`.
    fn in_session(&self, id: &RecordId) -> bool {
        self.session_only() || self.session().contains_key(id)
    }

    /// Drops the saved service account key of a credential whose record was just deleted
    /// (SEC-078: the key goes after its record). The deletion has committed: a key that cannot
    /// be dropped now opens only with the passphrase and is dropped at the next start (LOC-067).
    async fn drop_saved_keys(store: &mut Store) {
        let _ = store.sweep_signing_keys().await;
    }

    /// The credential that saving connection `id` naming `named` leaves without a use, and that
    /// goes with its last connection: the one the stored connection names, when the record being
    /// saved names another (or none), it is a service account key, and no other connection names
    /// it (SEC-007, CON-054). A new connection replaces nothing, and a Google sign-in is kept until
    /// it is signed out (CON-132).
    ///
    /// A stored connection that cannot be read gives `None`: the write that follows is refused
    /// for that record (LOC-015), so nothing is written. A failure to read fails the save before
    /// anything is written.
    async fn replaced(
        &self,
        store: &Store,
        id: &RecordId,
        named: Option<&RecordId>,
    ) -> Result<Unused, Error> {
        let Some(old) = self
            .connection(store, id)
            .await?
            .and_then(|stored| stored.credential)
        else {
            return Ok(Unused::None);
        };
        if named == Some(&old) {
            return Ok(Unused::None);
        }
        self.unused(store, old).await
    }

    /// Whether the credential `old`, used by the connection being saved or removed, goes with
    /// it: when no other readable connection names it and it goes with its last connection. It
    /// is kept when some connections cannot be read, since one of them may name it (LOC-015).
    async fn unused(&self, store: &Store, old: RecordId) -> Result<Unused, Error> {
        let listing = store.list::<Connections>().await?;
        let users = listing
            .records
            .iter()
            .filter(|listed| listed.record.credential.as_ref() == Some(&old))
            .count();
        // The stored connection being saved or removed is one of them.
        if users > 1 {
            return Ok(Unused::None);
        }
        let goes = self
            .credential(store, &old)
            .await?
            .is_some_and(|credential| credential.goes_with_its_last_connection());
        Ok(match (goes, listing.unreadable.is_empty()) {
            (false, _) => Unused::None,
            (true, true) => Unused::Goes(old),
            (true, false) => Unused::Kept,
        })
    }

    /// What becomes of the service account key of the connection `id` when it no longer uses it:
    /// what [`Keeper::save`] with another credential and [`Keeper::remove`] do with it. `None` when
    /// it has none, or its credential is of another kind.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub async fn given_up(&self, store: &Store, id: &RecordId) -> Result<Option<GivenUp>, Error> {
        let stored = self.connection(store, id).await?;
        let Some(key) = stored.and_then(|stored| stored.credential) else {
            return Ok(None);
        };
        let kept = self.credential(store, &key).await?;
        if !matches!(kept, Some(CredentialRecord::ServiceAccountKey(_))) {
            return Ok(None);
        }
        let on_device = match self.home {
            CredentialHome::Vault => true,
            CredentialHome::Session | CredentialHome::Passphrase => {
                let saved = self.saved_on_device(store, std::slice::from_ref(&key));
                saved.await?.named.contains(&key)
            }
        };
        let users = self.users(store, |named| *named == key).await?;
        let copies = self.copies(store, &key).await?;
        let unused = self.unused(store, key).await?;
        Ok(Some(GivenUp {
            on_device,
            destroyed: matches!(unused, Unused::Goes(_)),
            others: users.saturating_sub(1),
            copies,
            kept_for_unreadable: matches!(unused, Unused::Kept),
        }))
    }

    /// The connections that have the service account key that is kept as `id` saved on this device
    /// under another ID: the same key file was given more than once. Where a file named no key, the
    /// keys themselves are compared; in a browser they cannot be read, and it is not known.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub async fn copies(&self, store: &Store, id: &RecordId) -> Result<Copies, Error> {
        let Some(CredentialRecord::ServiceAccountKey(key)) = self.credential(store, id).await?
        else {
            return Ok(Copies::default());
        };
        let (mut same, mut perhaps) = (Vec::new(), Vec::new());
        for other in self.credentials(store).await? {
            let CredentialRecord::ServiceAccountKey(other) = other else {
                continue;
            };
            if other.client_email != key.client_email {
                continue;
            }
            let is_same = match (&other.key_id, &key.key_id) {
                (Some(other), Some(key)) => Some(other == key),
                _ => self.are_one_key(&other, &key),
            };
            let Some(other) = other.id.filter(|other| other != id) else {
                continue;
            };
            match is_same {
                Some(true) => same.push(other),
                Some(false) => {}
                None => perhaps.push(other),
            }
        }
        Ok(Copies {
            same: self.users(store, |named| same.contains(named)).await?,
            perhaps: self.users(store, |named| perhaps.contains(named)).await?,
        })
    }

    /// Whether two records hold one key; `None` where that cannot be told. The vault keeps the key
    /// itself (ADR-0014). Elsewhere a record only names the key that the signer holds, and one key
    /// given twice has two names.
    fn are_one_key(
        &self,
        one: &ServiceAccountKeyRecord,
        other: &ServiceAccountKeyRecord,
    ) -> Option<bool> {
        let equal = one.sealed_key.expose() == other.sealed_key.expose();
        (equal || self.home == CredentialHome::Vault).then_some(equal)
    }

    /// How many readable connections name a credential that `is` one of those looked for.
    async fn users(&self, store: &Store, is: impl Fn(&RecordId) -> bool) -> Result<usize, Error> {
        let listing = store.list::<Connections>().await?;
        let named = listing.records.iter();
        let named = named.filter_map(|listed| listed.record.credential.as_ref());
        Ok(named.filter(|named| is(named)).count())
    }

    /// The connection `id`, if it is stored and readable.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub async fn connection(
        &self,
        store: &Store,
        id: &RecordId,
    ) -> Result<Option<ConnectionRecord>, Error> {
        match store.get::<Connections>(&id.record_key()).await? {
            Found::Present(record) => Ok(Some(record)),
            Found::Missing | Found::Unreadable(_) => Ok(None),
        }
    }

    /// The credential `id`, if it is kept and readable: a copy whose secrets erase themselves.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub async fn credential(
        &self,
        store: &Store,
        id: &RecordId,
    ) -> Result<Option<CredentialRecord>, Error> {
        let held = self.session().get(id).map(CredentialRecord::duplicate);
        if held.is_some() || self.session_only() {
            return Ok(held);
        }
        match store.get::<Credentials>(&id.record_key()).await? {
            Found::Present(record) => Ok(Some(record)),
            Found::Missing | Found::Unreadable(_) => Ok(None),
        }
    }

    /// The credential `id` as it is kept now, with what the store held for it, for
    /// [`Keeper::replace_credential`]: what a source reads before it renews, such as a Google
    /// sign-in's refresh token (CON-135).
    ///
    /// # Errors
    ///
    /// [`REPLACE_NEEDS_VAULT`] in the session; otherwise the store's error.
    pub async fn credential_as_read(
        &self,
        store: &Store,
        id: &RecordId,
    ) -> Result<Option<ReadCredential>, Error> {
        self.vault_only()?;
        Ok(store
            .get_witnessed::<Credentials>(&id.record_key())
            .await?
            .map(|(record, witness)| ReadCredential { record, witness }))
    }

    /// Rewrites the credential record `id` with `record`, only if it is still the record `read`
    /// saw: one batch of the store whose precondition is that record, with nothing else in it
    /// (CON-135, CON-054, SEC-007). A credential removed meanwhile (the connection removed, the
    /// account signed out) is not written back, and one replaced meanwhile is not overwritten.
    ///
    /// Returns the proof of the write, which an access token that waited for it takes
    /// ([`Written`]).
    ///
    /// # Errors
    ///
    /// `store.record.changed` when the record is no longer the one read, and nothing was
    /// written; [`REPLACE_NEEDS_VAULT`] in the session; otherwise the store's error.
    pub async fn replace_credential(
        &self,
        store: &mut Store,
        id: &RecordId,
        read: &ReadCredential,
        record: CredentialRecord,
    ) -> Result<Written, Error> {
        self.vault_only()?;
        store
            .put_if_unchanged::<Credentials>(id.record_key(), &read.witness, record)
            .await?;
        Ok(Written::committed())
    }

    /// Writes a Google sign-in or an OAuth client under its own ID, with no connection: an
    /// account the user kept (CON-132), a grant that replaces the one held (CON-135), a client
    /// the user supplied (CON-129); or the confirmed location of `gcloud` that the user confirmed
    /// again for the connections that share it (SEC-126). Returns the proof of the write ([`Written`]). The caller
    /// holds the store alone, so that nothing changes the record between what it read and this
    /// write.
    ///
    /// # Errors
    ///
    /// [`CREDENTIAL_MISMATCH`] for a service account key, which is kept with its connection;
    /// [`SIGN_IN_NEEDS_VAULT`] in the session; otherwise the store's error.
    pub async fn keep_credential(
        &self,
        store: &mut Store,
        record: CredentialRecord,
    ) -> Result<Written, Error> {
        self.sign_ins_only()?;
        let id = match &record {
            CredentialRecord::GoogleSignIn(sign_in) => sign_in.id.clone(),
            CredentialRecord::OAuthClient(client) => client.id.clone(),
            // A location confirmed again replaces the one its connections share (SEC-126).
            CredentialRecord::GcloudLocation(location) => location.id.clone(),
            // A manual proxy's user name and password, which no connection names (SEC-123).
            CredentialRecord::ManualProxy(proxy) => proxy.id.clone(),
            CredentialRecord::ServiceAccountKey(_) => {
                return Err(Error::new(Category::InvalidInput, CREDENTIAL_MISMATCH));
            }
        };
        store
            .write::<Credentials>(vec![Change::Put(id.record_key(), record)])
            .await?;
        Ok(Written::committed())
    }

    /// Every credential kept that can be read: copies whose secrets erase themselves. The
    /// session keeps no Google sign-in and no client, and lists none.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub async fn credentials(&self, store: &Store) -> Result<Vec<CredentialRecord>, Error> {
        match self.home {
            _ if self.below_root => Ok(Vec::new()),
            CredentialHome::Session => Ok(Vec::new()),
            CredentialHome::Vault | CredentialHome::Passphrase => Ok(store
                .list::<Credentials>()
                .await?
                .records
                .into_iter()
                .map(|listed| listed.record)
                .collect()),
        }
    }

    /// Deletes the Google sign-in `id` and every connection that names it, in one batch: the
    /// last step of **Sign out**, after its revocation (CON-106, CON-109, SEC-007). Returns the
    /// connections removed; the caller discards their tokens at once (CON-054).
    ///
    /// # Errors
    ///
    /// [`CREDENTIAL_MISMATCH`] when `id` is a credential that is not a readable Google sign-in;
    /// [`SIGN_IN_NEEDS_VAULT`] in the session; otherwise the store's error. Nothing is written
    /// then.
    pub async fn sign_out(&self, store: &mut Store, id: &RecordId) -> Result<Vec<RecordId>, Error> {
        let users = self.users_of(store, id).await?;
        let users: Vec<RecordId> = users.into_iter().map(|user| user.id).collect();
        let ended = self.sign_out_with(store, id, &users, Deletion::new());
        Ok(ended.await?.removed)
    }

    /// The readable connections that name the credential `id`.
    async fn users_of(&self, store: &Store, id: &RecordId) -> Result<Vec<ConnectionRecord>, Error> {
        let listed = store.list::<Connections>().await?.records.into_iter();
        let records = listed.map(|listed| listed.record);
        Ok(records
            .filter(|record| record.credential.as_ref() == Some(id))
            .collect())
    }

    /// [`Keeper::sign_out`] with its connections `going` alone, and with `also`, what was saved for
    /// them in the other families, in the same batch (CON-136, ARC-024). Any other connection of the
    /// account stays, without a credential: nobody confirmed its removal (CON-109).
    ///
    /// # Errors
    ///
    /// As [`Keeper::sign_out`]; `also` naming the connections or credentials family is refused.
    /// A credential that is gone by then is signed out: its connections go all the same. One that
    /// cannot be read, or that is no Google sign-in, is a mismatch.
    pub async fn sign_out_with(
        &self,
        store: &mut Store,
        id: &RecordId,
        going: &[RecordId],
        also: Deletion,
    ) -> Result<SignedOut, Error> {
        self.sign_ins_only()?;
        let held = match self.credential(store, id).await? {
            Some(CredentialRecord::GoogleSignIn(_)) => true,
            None => match store.get::<Credentials>(&id.record_key()).await? {
                Found::Missing => false,
                Found::Present(_) | Found::Unreadable(_) => {
                    return Err(Error::new(Category::InvalidInput, CREDENTIAL_MISMATCH));
                }
            },
            Some(_) => return Err(Error::new(Category::InvalidInput, CREDENTIAL_MISMATCH)),
        };
        let mut ended = SignedOut::default();
        let mut changes = Vec::new();
        for mut user in self.users_of(store, id).await? {
            let key = user.id.record_key();
            if going.contains(&user.id) {
                ended.removed.push(user.id);
                changes.push(Change::Delete(key));
            } else {
                ended.left.push(user.id.clone());
                user.credential = None;
                changes.push(Change::Put(key, user));
            }
        }
        // Nothing is left to write, as after an erasure, which left no store to write to.
        if !held && changes.is_empty() {
            return Ok(ended);
        }
        // Signing out deletes the credential (CON-106): a deletion of LOC-073.
        store
            .write_several_deletion(
                also.with::<Connections>(changes)
                    .with::<Credentials>(vec![Change::Delete(id.record_key())]),
            )
            .await?;
        Ok(ended)
    }

    /// Deletes the OAuth client `id` (CON-133), and with it the copy kept before a migration
    /// (LOC-073). Refused while a Google sign-in names it.
    ///
    /// # Errors
    ///
    /// [`CLIENT_IN_USE`] while a Google sign-in names it; [`CREDENTIAL_MISMATCH`] when `id` is
    /// not a client that is kept; [`SIGN_IN_NEEDS_VAULT`] in the session; otherwise the store's
    /// error. Nothing is written then.
    pub async fn remove_client(&self, store: &mut Store, id: &RecordId) -> Result<(), Error> {
        self.sign_ins_only()?;
        let mut found = false;
        for credential in self.credentials(store).await? {
            match credential {
                CredentialRecord::GoogleSignIn(sign_in) if sign_in.client == *id => {
                    return Err(Error::new(Category::InvalidInput, CLIENT_IN_USE));
                }
                CredentialRecord::OAuthClient(client) if client.id == *id => found = true,
                _ => {}
            }
        }
        if !found {
            return Err(Error::new(Category::InvalidInput, CREDENTIAL_MISMATCH));
        }
        // Removing a client is a deletion of LOC-073 (CON-133).
        store
            .write_deletion::<Credentials>(vec![Change::Delete(id.record_key())])
            .await
    }

    fn sign_ins_only(&self) -> Result<(), Error> {
        match self.home {
            CredentialHome::Vault => Ok(()),
            CredentialHome::Session | CredentialHome::Passphrase => {
                Err(Error::new(Category::Unsupported, SIGN_IN_NEEDS_VAULT))
            }
        }
    }

    fn vault_only(&self) -> Result<(), Error> {
        match self.home {
            CredentialHome::Vault => Ok(()),
            CredentialHome::Session | CredentialHome::Passphrase => {
                Err(Error::new(Category::Internal, REPLACE_NEEDS_VAULT))
            }
        }
    }

    /// Saves the settings of several stored connections in one batch, as rearranging them does
    /// (CON-061): each must be stored and readable, and keep the credential it names, so that no
    /// credential is added, replaced or left without a use here.
    ///
    /// # Errors
    ///
    /// [`NO_SUCH_CONNECTION`] when one is not stored or cannot be read; [`CREDENTIAL_MISMATCH`]
    /// when one names another credential than the stored record; otherwise the store's error.
    /// Nothing is written then.
    pub async fn save_connections(
        &self,
        store: &mut Store,
        connections: Vec<(RecordId, ConnectionRecord)>,
    ) -> Result<(), Error> {
        let mut puts = Vec::with_capacity(connections.len());
        for (id, record) in connections {
            let Some(stored) = self.connection(store, &id).await? else {
                return Err(Error::new(Category::NotFound, NO_SUCH_CONNECTION));
            };
            if stored.credential != record.credential {
                return Err(Error::new(Category::InvalidInput, CREDENTIAL_MISMATCH));
            }
            puts.push(Change::Put(id.record_key(), record));
        }
        if puts.is_empty() {
            return Ok(());
        }
        store.write::<Connections>(puts).await
    }

    /// Removes the credential `id` and every connection that names it, in one batch (CON-109,
    /// SEC-007); in the session the credential is dropped from memory, which erases it. Returns
    /// the connections removed. A Google sign-in is not removed here: signing it out revokes it
    /// first (CON-106), which its own command does.
    ///
    /// The caller discards the connections' tokens at once (CON-054).
    ///
    /// # Errors
    ///
    /// [`CREDENTIAL_MISMATCH`] for a Google sign-in or an OAuth client, or a credential that is
    /// not kept; otherwise the store's error. Nothing is written then.
    pub async fn remove_credential(
        &self,
        store: &mut Store,
        id: &RecordId,
    ) -> Result<Vec<RecordId>, Error> {
        self.remove_credential_with(store, id, Deletion::new())
            .await
    }

    /// [`Keeper::remove_credential`], with `also`, what was saved for its connections in the
    /// other families, in the same batch (CON-136, ARC-024).
    ///
    /// # Errors
    ///
    /// As [`Keeper::remove_credential`]; `also` naming the connections or credentials family is
    /// refused.
    pub async fn remove_credential_with(
        &self,
        store: &mut Store,
        id: &RecordId,
        also: Deletion,
    ) -> Result<Vec<RecordId>, Error> {
        self.removal_allowed(store).await?;
        let removable = self
            .credential(store, id)
            .await?
            .is_some_and(|credential| credential.goes_with_its_last_connection());
        if !removable {
            return Err(Error::new(Category::InvalidInput, CREDENTIAL_MISMATCH));
        }
        let users: Vec<RecordId> = store
            .list::<Connections>()
            .await?
            .records
            .into_iter()
            .filter(|listed| listed.record.credential.as_ref() == Some(id))
            .map(|listed| listed.record.id)
            .collect();
        let deletes = users
            .iter()
            .map(|user| Change::Delete(user.record_key()))
            .collect();
        // Removing a credential is a deletion of LOC-073 (SEC-007, CON-106).
        if self.in_session(id) {
            store
                .write_several_deletion(also.with::<Connections>(deletes))
                .await?;
            self.drop_from_session(id);
        } else {
            store
                .write_several_deletion(
                    also.with::<Connections>(deletes)
                        .with::<Credentials>(vec![Change::Delete(id.record_key())]),
                )
                .await?;
            Self::drop_saved_keys(store).await;
        }
        Ok(users)
    }

    /// Removes the connection `id`. When it was the last connection to use its credential and
    /// that credential goes with its last connection (a service account key), the credential is
    /// deleted in the same batch (CON-054, SEC-007); in the session it is dropped from memory,
    /// which erases it. A Google sign-in and an OAuth client stay (CON-132). While some saved
    /// connections cannot be read, such a credential is kept (LOC-015).
    ///
    /// The caller discards the connection's tokens at once (CON-054).
    ///
    /// # Errors
    ///
    /// [`NO_SUCH_CONNECTION`] when there is no readable connection `id`; otherwise the store's
    /// error.
    pub async fn remove(&self, store: &mut Store, id: &RecordId) -> Result<Removal, Error> {
        self.remove_with(store, id, Deletion::new()).await
    }

    /// Removes the connection `id` as [`Keeper::remove`] does, and applies `also`, what was
    /// saved for it in the other families, in the same batch (CON-136, ARC-024): both apply, or
    /// neither does.
    ///
    /// # Errors
    ///
    /// As [`Keeper::remove`]; `also` naming the connections or credentials family is refused as
    /// [`Store::write_several_deletion`] refuses a family named twice.
    pub async fn remove_with(
        &self,
        store: &mut Store,
        id: &RecordId,
        also: Deletion,
    ) -> Result<Removal, Error> {
        let Some(connection) = self.connection(store, id).await? else {
            return Err(Error::new(Category::NotFound, NO_SUCH_CONNECTION));
        };
        self.removal_allowed(store).await?;
        // Removing a connection, and with it a credential only it used, is a deletion of LOC-073
        // (SEC-007, CON-054, CON-136): the copy kept before a migration goes with it.
        let deletion = also.with::<Connections>(vec![Change::Delete(id.record_key())]);
        let Some(credential_id) = connection.credential else {
            store.write_several_deletion(deletion).await?;
            return Ok(Removal::ConnectionOnly);
        };
        let credential_id = match self.unused(store, credential_id).await? {
            Unused::Goes(credential_id) => credential_id,
            Unused::None => {
                store.write_several_deletion(deletion).await?;
                return Ok(Removal::ConnectionOnly);
            }
            Unused::Kept => {
                store.write_several_deletion(deletion).await?;
                return Ok(Removal::KeptForUnreadable);
            }
        };
        if self.in_session(&credential_id) {
            store.write_several_deletion(deletion).await?;
            self.drop_from_session(&credential_id);
        } else {
            store
                .write_several_deletion(
                    deletion.with::<Credentials>(vec![Change::Delete(credential_id.record_key())]),
                )
                .await?;
            Self::drop_saved_keys(store).await;
        }
        Ok(Removal::WithCredential)
    }
}

/// `record`, which is saved under `id`, a service account key holding `id` as its natural key
/// (LOC-068): it is given it here, which is how every key saved from `credentials/v2` holds it.
/// Every other kind holds its own ID from the start.
fn holding_its_id(id: &RecordId, record: CredentialRecord) -> CredentialRecord {
    match record {
        CredentialRecord::ServiceAccountKey(mut key) => {
            key.id = Some(id.clone());
            CredentialRecord::ServiceAccountKey(key)
        }
        other => other,
    }
}

/// The session's credentials end with the keeper: the store was closed or erased, and a new
/// keeper starts with none (SEC-076). The signer lets go of their keys with them.
impl Drop for Keeper {
    fn drop(&mut self) {
        let session = std::mem::take(
            self.session
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for record in session.values() {
            self.release(record);
        }
    }
}

#[cfg(test)]
mod tests;
