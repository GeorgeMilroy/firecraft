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

use firecraft_model::{Category, Error};

use super::{Fencing, OwnRecord, RECORDS, STORE_LOST, Store, errors};

impl Store {
    /// Removes the copy when it is stale: this instance did not make it, and no family, known to
    /// this build or not, has a `next` record, which is how LOC-022's removal rule tells an
    /// unfinished migration. A copy that cannot be removed stops the migration before anything
    /// of it is written.
    pub(crate) async fn drop_stale_backup(&self) -> Result<(), Error> {
        let unfinished = self.families.values().any(|state| state.next.is_some());
        if unfinished || self.made_copy || !self.ports.kv.has_backup().await? {
            return Ok(());
        }
        if self.fencing == Fencing::Epoch {
            // Removing the copy cannot carry a precondition: a tab that has lost the store
            // leaves the copy to the one that holds it, which may have just made it (ARC-045).
            let stored = self
                .ports
                .kv
                .get(RECORDS, OwnRecord::Epoch.key(self.meta).as_bytes())
                .await?;
            if stored != self.epoch_sealed {
                return Err(errors::error(Category::Conflict, STORE_LOST));
            }
        }
        self.ports.kv.remove_backup().await
    }
}
