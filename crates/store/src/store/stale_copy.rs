//! A pre-migration copy left by a migration that finished (LOC-022).
//!
//! The copy is removed when the migrated store has opened with nothing left to migrate
//! (`Store::settle_backup`). That removal can fail, which fails that open, or not run at all: a
//! migration that finishes while the store is open leaves its copy until the next start, and a
//! newer build that finds another family to migrate keeps it at that start. A copy found when a
//! migration is about to start therefore belongs either to a migration that never finished, or to
//! one that did. Only the first is worth keeping, and a copy this instance made itself, since the
//! store it migrated has not been opened since (LOC-022: the copy is kept until the migrated store
//! has been opened successfully once). Any other copy holds a state older than the writes made
//! since, and is replaced by the state just before this migration.

use firecraft_model::Error;

use super::Store;

impl Store {
    /// Removes the copy when it is stale: this instance did not make it, and no family, known to
    /// this build or not, has a `next` record, which is how LOC-022's removal rule tells an
    /// unfinished migration. A copy that cannot be removed stops the migration before anything
    /// of it is written. On the web the removal applies only while this tab holds the store, in
    /// the transaction that removes it, so a tab that lost the store cannot remove the copy the
    /// holder just made (ARC-045); it then fails with [`crate::errors::STORE_LOST`].
    pub(crate) async fn drop_stale_backup(&self) -> Result<(), Error> {
        let unfinished = self.families.values().any(|state| state.next.is_some());
        if unfinished || self.made_copy || !self.ports.kv.has_backup().await? {
            return Ok(());
        }
        self.ports
            .kv
            .remove_backup(self.copy_fence())
            .await
            .map_err(|error| self.fenced_copy_error(error))
    }
}
