//! The released migrations of the store (LOC-021), in the order they need: the first, from
//! `connections/v1` and `credentials/v1` to version 2 (LOC-070).
//!
//! **The order is fixed: connections first, then credentials.** The migration of the
//! credentials gives each service account key the ID of the connection whose `credential` names
//! it (LOC-068), so it reads the connections, and it reads them at this build's version: the
//! store uses a family as data only once it is migrated. So the credentials wait until the
//! connections are migrated, and while any connection cannot be read, since that one may name a
//! key (LOC-015).
//!
//! What a crash leaves at each step, when a store of format 1 that holds connections is opened
//! by the program that holds its instance lock (each step is a batch, or a few, of the store):
//!
//! 1. The copy of LOC-022 is made (`premigration/` on desktop, made whole by one rename). A
//!    crash leaves the store as it was, and a partial copy that the next attempt removes.
//! 2. The first batch of the connections' migration writes format 2 and their `next` record
//!    (LOC-072). A crash after it leaves a store of format 2, which an M1 build refuses as
//!    newer (LOC-023), whose connections are still live at version 1, with a `next` record: the
//!    copy is kept, and the next start finishes the migration under the same generation.
//! 3. The connections are written again at version 2, then `current` is switched and `next`
//!    deleted in one batch, then the old generation is deleted. A crash before the switch leaves
//!    version 1 live and the migration is finished at the next start; after it, version 2.
//! 4. The same three steps for the credentials. A crash between the two families leaves the
//!    connections at version 2 and the credentials at version 1 with no `next` record; the next
//!    start migrates the credentials, reading the connections at version 2. The copy found then
//!    belongs to a migration that finished (LOC-022's rule): it is removed and made again, of the
//!    store as it stands, just before the migration of the credentials.
//! 5. The copy is removed when the migrated store has been opened once more with nothing left
//!    to migrate (LOC-022).

use firecraft_model::{Category, Error};

use crate::family::{CONNECTIONS, CREDENTIALS};
use crate::records::{Connections, CredentialRecord, Credentials, RecordId};
use crate::store::{FamilyStatus, RecordKey, Store};

/// Carries every family this build knows that needs it to this build's schema version, in the
/// order above, and finishes a migration or rewrite that was interrupted. Does nothing for a
/// store whose families are current. A family the store was not opened with, such as the
/// credentials of a store that keeps them in the session (SEC-076), is left alone.
///
/// # Errors
///
/// [`crate::errors::MIGRATION_STOPPED`] when a record of the family being migrated fails
/// authentication (LOC-021), or when the credentials wait for a connection that cannot be read;
/// [`crate::errors::FAMILY_NEEDS_MIGRATION`] when the credentials wait for the connections;
/// otherwise as [`Store::migrate`]. A family whose migration stopped keeps its old generation
/// live and is not used until it is migrated.
pub async fn migrate(store: &mut Store) -> Result<(), Error> {
    if store.knows(CONNECTIONS.id()) && pending(store, CONNECTIONS.id()) {
        store.migrate::<Connections>().await?;
    }
    if store.knows(CREDENTIALS.id()) && pending(store, CREDENTIALS.id()) {
        migrate_credentials(store).await?;
    }
    Ok(())
}

/// Whether the family `id` needs migrating, or has a migration or rewrite to finish.
fn pending(store: &Store, id: &str) -> bool {
    matches!(store.status(id), FamilyStatus::NeedsMigration { .. }) || store.next(id).is_some()
}

/// Migrates the credentials, giving each service account key of version 1 the ID of the
/// connection that names it, or none when no connection does (LOC-070).
pub(crate) async fn migrate_credentials(store: &mut Store) -> Result<(), Error> {
    // Read at this build's version: an error here, the connections not yet migrated, stops the
    // credentials' migration before anything of it is written.
    let listing = store.list::<Connections>().await?;
    if !listing.unreadable.is_empty() {
        return Err(Error::new(
            Category::Conflict,
            crate::errors::MIGRATION_STOPPED,
        ));
    }
    let mut named: Vec<RecordId> = listing
        .records
        .into_iter()
        .filter_map(|listed| listed.record.credential)
        .collect();
    named.sort();
    named.dedup();
    let names: Vec<RecordKey> = named.iter().map(RecordId::record_key).collect();
    store
        .migrate_naming::<Credentials>(&names, &complete_credential)
        .await
}

/// A credential of version 1 at version 2: a service account key without an ID takes the one
/// its store key was made of, when a connection names it; any other record is unchanged.
fn complete_credential(name: Option<&RecordKey>, record: CredentialRecord) -> CredentialRecord {
    match record {
        CredentialRecord::ServiceAccountKey(mut key) if key.id.is_none() => {
            key.id = match name {
                Some(RecordKey::Natural(bytes)) => {
                    std::str::from_utf8(bytes).ok().and_then(RecordId::parse)
                }
                _ => None,
            };
            CredentialRecord::ServiceAccountKey(key)
        }
        other => other,
    }
}
