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
//! **The copy is kept across both.** The batch that switches the connections to version 2 also
//! writes the credentials' `next` record (LOC-021), so that from the first batch of the run to
//! the credentials' switch some family has a `next` record, and the copy of LOC-022 made before
//! the run is kept whether the run is cut by a crash or stopped by an error. A family that needs
//! no migration is passed over when the following one is chosen ([`following`]).
//!
//! The batches, when a store of format 1 that holds connections and credentials is opened by
//! the program that holds its instance lock, and what a crash after each leaves:
//!
//! 1. The copy of LOC-022 is made (`premigration/` on desktop, made whole by one rename). A
//!    crash leaves the store as it was, and a partial copy that the next attempt removes.
//! 2. The connections' first batch writes format 2 and their `next` record (LOC-072). A crash
//!    after it leaves a store of format 2, which an M1 build refuses as newer (LOC-023), with
//!    the connections live at version 1 and a `next` record: the copy is kept, and the next
//!    start finishes the migration under the same generation.
//! 3. The connections' records, a chunk per batch, at version 2. A crash leaves the same.
//! 4. The connections' switch: `current` names version 2, their `next` is deleted, and the
//!    credentials' `next` is written. A crash leaves the connections at version 2 and the
//!    credentials at version 1 with a `next` record: the copy is kept, and the next start
//!    migrates the credentials, reading the connections at version 2.
//! 5. The connections' old generation is deleted. A crash leaves the same as after 4, and the
//!    old generation goes at the next start (LOC-066).
//! 6. The credentials' first batch (their `next` again, with what an earlier attempt left under
//!    the new generation deleted), their records, and their switch, which deletes the last
//!    `next`. A crash before the switch leaves the credentials at version 1 with a `next`
//!    record, and the copy kept; after it, every family at version 2 and no `next`: the run
//!    has finished.
//! 7. The credentials' old generation is deleted. The copy stays while this run goes on, since
//!    it made it, and is removed when the migrated store is next opened with nothing left to
//!    migrate (LOC-022), the start after a crash included.
//!
//! The credentials wait while a connection cannot be read; their `next` record then stays, and
//! so does the copy, until the unreadable connection is deleted and a start goes on.
//!
//! A migration that stops is not used until it finishes, and the reason is kept with the family
//! ([`Store::stopped`]) for the interface to show (LOC-021).

use firecraft_model::{Category, Error};

use crate::family::{CONNECTIONS, CREDENTIALS, FamilySpec};
use crate::records::{Connections, CredentialRecord, Credentials, RecordId};
use crate::store::{FamilyStatus, RecordKey, Stopped, Store};

/// The families the released migrations move, in the order they run.
const ORDER: [FamilySpec; 2] = [CONNECTIONS, CREDENTIALS];

/// Carries every family this build knows that needs it to this build's schema version, in the
/// order above, and finishes a migration or rewrite that was interrupted. Does nothing for a
/// store whose families are current. A family the store was not opened with, such as the
/// credentials of a store that keeps them in the session (SEC-076), is left alone.
///
/// A family whose migration stops keeps why ([`Store::stopped`]); a family after it that needs
/// migrating waits, and keeps that it waits for the one that stopped.
///
/// # Errors
///
/// The first error that stopped a family: [`crate::errors::MIGRATION_STOPPED`] when a record of
/// the family being migrated fails authentication (LOC-021), or when the credentials wait for a
/// connection that cannot be read; otherwise as [`Store::migrate`]. A family whose migration
/// stopped keeps its old generation live and is not used until it is migrated.
pub async fn migrate(store: &mut Store) -> Result<(), Error> {
    let connections = if store.knows(CONNECTIONS.id()) && pending(store, CONNECTIONS.id()) {
        store.migrate::<Connections>().await
    } else {
        Ok(())
    };
    let stopped = connections
        .as_ref()
        .err()
        .map(|error| Stopped::of(error, None));
    store.set_stopped(CONNECTIONS.id(), stopped);
    if !(store.knows(CREDENTIALS.id()) && pending(store, CREDENTIALS.id())) {
        store.set_stopped(CREDENTIALS.id(), None);
        return connections;
    }
    if let Err(error) = connections {
        // The credentials read the connections at version 2: they wait for them.
        let waiting = Error::new(Category::Conflict, crate::errors::FAMILY_NEEDS_MIGRATION);
        store.set_stopped(
            CREDENTIALS.id(),
            Some(Stopped::of(&waiting, Some(CONNECTIONS.id()))),
        );
        return Err(error);
    }
    let credentials = credentials_migrated(store).await;
    let stopped = credentials
        .as_ref()
        .err()
        .map(|(error, waits_for)| Stopped::of(error, *waits_for));
    store.set_stopped(CREDENTIALS.id(), stopped);
    credentials.map_err(|(error, _)| error)
}

/// Whether the family `id` needs migrating, or has a migration or rewrite to finish.
fn pending(store: &Store, id: &str) -> bool {
    matches!(store.status(id), FamilyStatus::NeedsMigration { .. }) || store.next(id).is_some()
}

/// The first family the released migrations move that needs migrating now: the one whose
/// `next` record the batch that brings the store to format 2 writes when that batch is not the
/// migration's own (LOC-021, LOC-072).
pub(crate) fn first(store: &Store) -> Option<FamilySpec> {
    ORDER
        .iter()
        .copied()
        .find(|spec| needs_migration(store, *spec))
}

/// Whether `spec` is a family the store was opened with whose records are at an older version.
fn needs_migration(store: &Store, spec: FamilySpec) -> bool {
    store.knows(spec.id()) && matches!(store.status(spec.id()), FamilyStatus::NeedsMigration { .. })
}

/// The family the same release migrates after the family `id` and that needs migrating now,
/// passing over those that do not: the one whose `next` record the switch of `id`'s migration
/// writes (LOC-021). `None` after the last, and for a family not in the order.
pub(crate) fn following(store: &Store, id: &str) -> Option<FamilySpec> {
    let at = ORDER.iter().position(|spec| spec.id() == id)?;
    ORDER
        .iter()
        .skip(at.saturating_add(1))
        .copied()
        .find(|spec| needs_migration(store, *spec))
}

/// Migrates the credentials, giving each service account key of version 1 the ID of the
/// connection that names it, or none when no connection does (LOC-070): the credentials' step
/// alone, as a test runs it.
#[cfg(test)]
pub(crate) async fn migrate_credentials(store: &mut Store) -> Result<(), Error> {
    credentials_migrated(store)
        .await
        .map_err(|(error, _)| error)
}

/// The migration of the credentials, with the family they wait for when they wait for one.
async fn credentials_migrated(store: &mut Store) -> Result<(), (Error, Option<&'static str>)> {
    // Read at this build's version: an error here, the connections not yet migrated, stops the
    // credentials' migration before anything of it is written. The connections not migrated or
    // refused is a wait for them; an error of a port is the credentials' own.
    let listing = store.list::<Connections>().await.map_err(|error| {
        let waits = [
            crate::errors::FAMILY_NEEDS_MIGRATION,
            crate::errors::FAMILY_REFUSED,
        ]
        .contains(&error.code());
        (error, waits.then(|| CONNECTIONS.id()))
    })?;
    if !listing.unreadable.is_empty() {
        return Err((
            Error::new(Category::Conflict, crate::errors::MIGRATION_STOPPED),
            Some(CONNECTIONS.id()),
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
        .map_err(|error| (error, None))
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
