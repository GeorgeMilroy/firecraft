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
//! A connection is saved with a new credential in one batch, and removing the last connection
//! that uses a credential deletes the credential in the same batch (CON-054, SEC-007), except a
//! Google sign-in, which stays until the account is signed out (CON-132), and an OAuth client,
//! which stays until the user removes it.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use firecraft_model::{Category, Error, error_code};

use crate::family::{CONNECTIONS, CREDENTIALS, FamilySpec, M1_FAMILIES, SETTINGS};
use crate::records::{ConnectionRecord, Connections, CredentialRecord, Credentials, RecordId};
use crate::store::{Change, Found, Store};

/// Where credentials are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CredentialHome {
    /// Sealed in the store (desktop, SEC-001).
    Vault,
    /// In memory, for the session only (the web until SEC-078, SEC-076).
    Session,
}

/// The families a store of `home` is opened with: without `credentials` for the session, so
/// that the store refuses every credential record (SEC-076).
#[must_use]
pub const fn families_for(home: CredentialHome) -> &'static [FamilySpec] {
    const SESSION: [FamilySpec; 2] = [SETTINGS, CONNECTIONS];
    match home {
        CredentialHome::Vault => &M1_FAMILIES,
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

/// What removing a connection did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Removal {
    /// The connection and the credential that only it used were deleted together.
    WithCredential,
    /// The connection was deleted; its credential, if it had one, stays: another connection uses
    /// it, or it is a kind that outlives its connections.
    ConnectionOnly,
}

/// Saves, reads and removes connections and their credentials, keeping each credential where
/// its [`CredentialHome`] says.
pub struct Keeper {
    home: CredentialHome,
    /// The credentials of the session ([`CredentialHome::Session`]); always empty for the vault.
    session: Mutex<HashMap<RecordId, CredentialRecord>>,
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
        })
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
    /// # Errors
    ///
    /// [`CREDENTIAL_MISMATCH`] when the connection does not name the credential given, or names
    /// one when none is given and none is kept; otherwise the store's error.
    pub async fn save(
        &self,
        store: &mut Store,
        id: &RecordId,
        connection: ConnectionRecord,
        credential: Option<(RecordId, CredentialRecord)>,
    ) -> Result<(), Error> {
        match (&connection.credential, &credential) {
            (Some(named), Some((given, _))) if named == given => {}
            (None, None) => {}
            (Some(named), None) if self.credential(store, named).await?.is_some() => {}
            _ => return Err(Error::new(Category::InvalidInput, CREDENTIAL_MISMATCH)),
        }
        let put_connection = vec![Change::Put(id.record_key(), connection)];
        match (self.home, credential) {
            (_, None) => store.write::<Connections>(put_connection).await,
            (CredentialHome::Vault, Some((credential_id, record))) => {
                store
                    .write_pair::<Connections, Credentials>(
                        put_connection,
                        vec![Change::Put(credential_id.record_key(), record)],
                    )
                    .await
            }
            (CredentialHome::Session, Some((credential_id, record))) => {
                store.write::<Connections>(put_connection).await?;
                self.session().insert(credential_id, record);
                Ok(())
            }
        }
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
        match self.home {
            CredentialHome::Session => Ok(self.session().get(id).map(CredentialRecord::duplicate)),
            CredentialHome::Vault => match store.get::<Credentials>(&id.record_key()).await? {
                Found::Present(record) => Ok(Some(record)),
                Found::Missing | Found::Unreadable(_) => Ok(None),
            },
        }
    }

    /// Removes the connection `id`. When it was the last connection to use its credential and
    /// that credential goes with its last connection (a service account key), the credential is
    /// deleted in the same batch (CON-054, SEC-007); in the session it is dropped from memory,
    /// which erases it. A Google sign-in and an OAuth client stay (CON-132).
    ///
    /// The caller discards the connection's tokens at once (CON-054).
    ///
    /// # Errors
    ///
    /// [`NO_SUCH_CONNECTION`] when there is no readable connection `id`; otherwise the store's
    /// error.
    pub async fn remove(&self, store: &mut Store, id: &RecordId) -> Result<Removal, Error> {
        let Some(connection) = self.connection(store, id).await? else {
            return Err(Error::new(Category::NotFound, NO_SUCH_CONNECTION));
        };
        let delete_connection = vec![Change::Delete(id.record_key())];
        let Some(credential_id) = connection.credential else {
            store.write::<Connections>(delete_connection).await?;
            return Ok(Removal::ConnectionOnly);
        };
        let others = store
            .list::<Connections>()
            .await?
            .records
            .iter()
            .filter(|listed| listed.record.credential.as_ref() == Some(&credential_id))
            .count();
        // The connection being removed is one of them.
        let still_used = others > 1;
        let goes = !still_used
            && self
                .credential(store, &credential_id)
                .await?
                .is_some_and(|credential| credential.goes_with_its_last_connection());
        if !goes {
            store.write::<Connections>(delete_connection).await?;
            return Ok(Removal::ConnectionOnly);
        }
        match self.home {
            CredentialHome::Vault => {
                store
                    .write_pair::<Connections, Credentials>(
                        delete_connection,
                        vec![Change::Delete(credential_id.record_key())],
                    )
                    .await?;
            }
            CredentialHome::Session => {
                store.write::<Connections>(delete_connection).await?;
                self.session().remove(&credential_id);
            }
        }
        Ok(Removal::WithCredential)
    }
}

#[cfg(test)]
mod tests;
