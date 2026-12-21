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
    /// of the copy kept before a migration that LOC-073 adds to each of them is made in one
    /// place.
    pub(super) async fn commit_deletion(
        &mut self,
        batch: WriteBatch,
        own: OwnChanges,
    ) -> Result<(), Error> {
        self.commit(batch, own).await
    }
}
