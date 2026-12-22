//! Clearing one record family as the store's own operation (LOC-042): every record of the
//! family goes, in one batch fenced as every other batch of the store is, and the family's
//! pointer records stay, so that no seal count starts again under a key that sealed before
//! (LOC-012), and so does its `highest` record, so that no sequence number is given again
//! (LOC-072).

use firecraft_model::Error;
use firecraft_ports::WriteBatch;

use super::{Deleting, OwnChanges, Store};
use crate::family::Family;
use crate::layout::RECORDS;

impl Store {
    /// Deletes every record of `F`, of every generation, records that cannot be read included,
    /// in one batch: the family is cleared whole or not at all (LOC-030). Returns how many
    /// stored entries were deleted.
    ///
    /// Clearing a family is a deletion of LOC-073: the copy kept before a migration is deleted
    /// first, and when it cannot be, nothing is cleared ([`crate::errors::PREMIGRATION_NOT_REMOVED`]).
    /// It is deleted for a family that holds nothing now too, since the copy may hold what was
    /// deleted from it before.
    ///
    /// The family's `current` and `next` records are kept, with their counts: a later record is
    /// sealed under the same key and count as before, never under a count that starts again
    /// (LOC-012). The batch is fenced as every write is: on the web it applies only while this
    /// tab still holds the store (ARC-045). A family this build does not know, or refuses, is
    /// never cleared (LOC-023); one that needs migrating can be.
    ///
    /// # Errors
    ///
    /// [`crate::errors::FAMILY_UNKNOWN`] when `F` is not a family the store was opened with;
    /// [`crate::errors::FAMILY_REFUSED`] when it is refused; the refusal of
    /// [`Store::write_refusal`]; [`crate::errors::STORE_LOST`] when another tab took the store
    /// over; or an error of the `KvStore` port, in which case nothing was deleted.
    pub async fn clear<F: Family>(&mut self) -> Result<u64, Error> {
        let spec = self.declared::<F>()?;
        if let Some(refusal) = self.write_refusal() {
            return Err(refusal);
        }
        self.not_refused(spec)?;
        // The separator keeps a family whose identifier starts with this one's out.
        let keys = self.keys_under(&format!("{}/", spec.id())).await?;
        let removed = u64::try_from(keys.len()).unwrap_or(u64::MAX);
        if keys.is_empty() {
            // The copy may still hold records this family no longer has, and the user was told
            // that it goes (LOC-073).
            self.remove_copy().await?;
            return Ok(0);
        }
        let batch = keys
            .into_iter()
            .fold(WriteBatch::new(), |batch, key| batch.delete(RECORDS, key));
        self.commit_deletion(batch, OwnChanges::default(), Deleting::SavedData)
            .await?;
        Ok(removed)
    }
}
