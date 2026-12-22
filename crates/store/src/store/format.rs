//! Store format 2 (LOC-072, ADR-0017, ADR-0018): a store of format 1 is brought to format 2 by
//! the instance that holds it, before it writes anything else and once the copy of LOC-022 is
//! complete; and the one place through which every deletion of saved data is committed.
//!
//! The format is written by the first batch this instance commits ([`Store::commit`]). When a
//! family needs migrating, that batch writes the `next` record of the first family the released
//! migrations move: it is the migration's own first batch, or, when another write comes first
//! because the migration stopped before it began, that write carries the record. A crash or an
//! error after it leaves a `next` record, so that the copy is kept as the copy of a migration
//! that has not finished (LOC-021, LOC-022). When no family needs migrating, opening commits a
//! batch of its own that writes the format alone ([`Store::upgrade`]).

use firecraft_model::Error;
use firecraft_ports::WriteBatch;

use super::{FamilyStatus, OwnChanges, Store};
use crate::errors::PREMIGRATION_NOT_REMOVED;

impl Store {
    /// The store format version of the store as it stands (LOC-064, LOC-072): 2 once this
    /// instance, or an earlier one of an M2 build, brought it there.
    #[must_use]
    pub const fn format(&self) -> u32 {
        self.format
    }

    /// The highest sequence number ever given in the family `id` read in order, as its
    /// `highest` record keeps it (LOC-072); `None` before its first record.
    #[must_use]
    pub fn highest(&self, id: &str) -> Option<u64> {
        self.families.get(id).and_then(|state| state.highest)
    }

    /// Whether a family this build knows needs migrating: the store is then brought to this
    /// build's format by the first batch of that migration.
    pub(super) fn migration_pending(&self) -> bool {
        self.known
            .iter()
            .any(|spec| matches!(self.status(spec.id()), FamilyStatus::NeedsMigration { .. }))
    }

    /// Brings a store of an older format to this build's, in a batch that writes the format
    /// alone, after the copy of LOC-022 is complete (LOC-072). Does nothing for a store of this
    /// build's format.
    pub(super) async fn upgrade(&mut self) -> Result<(), Error> {
        if !self.upgrade_due {
            return Ok(());
        }
        self.phases
            .begin(firecraft_model::text!("store opening: writing the format"));
        self.commit(WriteBatch::new(), OwnChanges::default()).await
    }

    /// Makes sure the copy of LOC-022 is complete before the first batch of a migration or of
    /// the change of format: a copy left by a migration that finished is removed first, so that
    /// the copy always holds the state just before the oldest change that has not settled.
    pub(super) async fn ensure_copy(&mut self) -> Result<(), Error> {
        self.drop_stale_backup().await?;
        self.ports
            .kv
            .make_backup(self.copy_fence())
            .await
            .map_err(|error| self.fenced_copy_error(error))?;
        self.made_copy = true;
        Ok(())
    }

    /// Commits a batch that deletes saved data: a record, a family cleared, a record set aside
    /// as unreadable. Every such deletion of the store goes through here, so that the deletion
    /// of the copy kept before a migration that LOC-073 adds to the deletions it names is made
    /// in one place, and only for those (`deleting`).
    ///
    /// For a deletion of LOC-073, a store still due to be brought to this build's format is
    /// brought there first (its copy is made then, LOC-072); then the copy, when one exists, is
    /// removed whole, as the store removes it once a migration has settled (on desktop renamed
    /// to `premigration.partial/` and then removed); then the batch is committed. A crash
    /// between the two leaves the data that was to be deleted and no copy: the deletion was not
    /// made, and is made again when it is next asked for or by the next retention pass. When
    /// the copy cannot be removed, nothing is committed and the deletion fails with
    /// [`PREMIGRATION_NOT_REMOVED`]. On the web the removal is fenced by the epoch this tab
    /// holds, as every removal of the copy is (ARC-045).
    ///
    /// Where the store keeps the copy in the records' own database (the web), the two are one
    /// transaction instead ([`firecraft_ports::WholeStoreWrite`]): either both are gone or
    /// neither is.
    pub(super) async fn commit_deletion(
        &mut self,
        batch: WriteBatch,
        own: OwnChanges,
        deleting: Deleting,
    ) -> Result<(), Error> {
        if deleting == Deleting::SavedData {
            self.upgrade().await?;
            if self.ports.kv.whole().is_some() {
                if self.ports.kv.has_backup().await.map_err(not_removed)? {
                    self.commit_as(batch, own, true)
                        .await
                        .map_err(|error| match error.code() {
                            crate::errors::STORE_LOST => error,
                            _ => not_removed(error),
                        })?;
                    self.made_copy = false;
                    return Ok(());
                }
            } else {
                self.remove_copy().await?;
            }
        }
        self.commit(batch, own).await
    }

    /// Removes the copy kept before a migration, if there is one (LOC-073): fenced as every
    /// removal of the copy is, and failing with [`PREMIGRATION_NOT_REMOVED`] when it cannot be
    /// removed, or [`crate::errors::STORE_LOST`] when another tab took the store over.
    pub(super) async fn remove_copy(&mut self) -> Result<(), Error> {
        if !self.ports.kv.has_backup().await.map_err(not_removed)? {
            return Ok(());
        }
        self.ports
            .kv
            .remove_backup(self.copy_fence())
            .await
            .map_err(|error| {
                let error = self.fenced_copy_error(error);
                if error.code() == crate::errors::STORE_LOST {
                    error
                } else {
                    not_removed(error)
                }
            })?;
        // A copy this instance made is gone with the rest: what it kept is no longer kept.
        self.made_copy = false;
        Ok(())
    }
}

/// The error of a copy that could not be deleted, with what stopped it: nothing was deleted.
fn not_removed(error: Error) -> Error {
    Error::new(error.category(), PREMIGRATION_NOT_REMOVED)
        .with_fact(firecraft_model::text!("cause"), error.code().text())
}

/// Whether a batch that deletes is one of the deletions of saved data that LOC-073 names, which
/// take the copy kept before a migration with them, or a deletion of records alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deleting {
    /// A deletion no row of LOC-073 names (a record replaced or removed by its own command): the
    /// copy stays.
    Records,
    /// A deletion LOC-073 names: removing a credential (SEC-007, CON-054, CON-106), clearing a
    /// family (LOC-042), retention (LOC-032, LOC-033), deleting undo snapshots (JOB-136),
    /// removing what was saved for a connection (CON-136), deleting a record set aside as
    /// unreadable (LOC-015) and removing a Google OAuth client (CON-133).
    SavedData,
}
