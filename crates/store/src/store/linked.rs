//! Operations over two families at once, the deletions of saved data that take the copy kept
//! before a migration with them (LOC-073), and the sizes retention and the size limit measure
//! (LOC-032, LOC-033).
//!
//! An activity entry and its undo snapshots are written in one batch, the entry naming its
//! snapshots' numbers and each snapshot its entry's (JOB-120, JOB-130, JOB-139): the numbers of
//! both families are chosen inside [`Store::append_linked`], as [`Store::append`] chooses one,
//! so that no caller ever holds a number another call could be given (LOC-072).

use std::ops::Bound;

use firecraft_model::{Category, Error};
use firecraft_ports::{KeyRange, MaybeSend, WriteBatch};

use super::{Change, Deleting, Found, OwnChanges, RecordKey, Staged, Store, count_puts};
use crate::errors::{self, SAME_FAMILY, WRONG_RECORD_KEY};
use crate::family::{Family, FamilySpec, Lookup};
use crate::layout::{RECORDS, generation_prefix, ordered_key, parse_sequence};

/// One record of a family read in order, with the size of its stored key and value as written
/// (LOC-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredSize {
    /// Its sequence number.
    pub sequence: u64,
    /// The bytes of its store key and its stored value.
    pub bytes: u64,
}

impl Store {
    /// Adds `first` to `F` and every record of `second` to `G`, both families read in order, in
    /// one batch (ARC-024): `F` gets the next number of its own, and the records of `G` the next
    /// numbers of `G` in their order, every number one more than the highest ever given in its
    /// family (LOC-072). `link` is called with those numbers before anything is sealed, so that
    /// each record can name the others (JOB-120, JOB-139). Returns the numbers.
    ///
    /// With `second` empty nothing of `G` is read or written, so it need not be usable: an entry
    /// that keeps no snapshot needs the activity log alone (SEC-055, LOC-023).
    ///
    /// # Errors
    ///
    /// [`errors::SAME_FAMILY`] when `F` and `G` are one family; [`errors::WRONG_RECORD_KEY`]
    /// when either is found by natural key; [`errors::EXHAUSTED`] when no number is left; or as
    /// [`Store::write_pair`].
    pub async fn append_linked<F: Family, G: Family>(
        &mut self,
        mut first: F::Record,
        mut second: Vec<G::Record>,
        link: impl FnOnce(u64, &[u64], &mut F::Record, &mut [G::Record]) + MaybeSend,
    ) -> Result<(u64, Vec<u64>), Error> {
        let first_spec = self.declared::<F>()?;
        let second_spec = self.declared::<G>()?;
        if first_spec.id() == second_spec.id() {
            return Err(errors::error(Category::InvalidInput, SAME_FAMILY));
        }
        if first_spec.lookup() != Lookup::InOrder || second_spec.lookup() != Lookup::InOrder {
            return Err(errors::error(Category::InvalidInput, WRONG_RECORD_KEY));
        }
        self.writable()?;
        self.usable(first_spec)?;
        let second_puts = u64::try_from(second.len()).map_err(|_| errors::exhausted())?;
        if second_puts > 0 {
            self.usable(second_spec)?;
        }
        // Every rewrite and meta replacement happens before a number is read and anything is
        // sealed, so that nothing staged is sealed under a generation that is then replaced; a
        // rewrite keeps every number (LOC-021, LOC-072).
        self.make_room::<F>(1).await?;
        if second_puts > 0 {
            self.make_room::<G>(second_puts).await?;
        }
        self.make_meta_room(2).await?;
        let number = self.next_number(first_spec).await?;
        let numbers = if second_puts == 0 {
            Vec::new()
        } else {
            let start = self.next_number(second_spec).await?;
            let last = start
                .checked_add(second_puts.saturating_sub(1))
                .ok_or_else(errors::exhausted)?;
            (start..=last).collect()
        };
        link(number, &numbers, &mut first, &mut second);
        let mut batch = WriteBatch::new();
        let mut own = OwnChanges::default();
        let first_staged = self
            .stage::<F>(
                vec![Change::Put(RecordKey::Sequence(number), first)],
                1,
                Some(number..=number),
                &mut batch,
                &mut own,
            )
            .await?;
        let second_staged = match (numbers.first(), numbers.last()) {
            (Some(start), Some(last)) => {
                let changes = numbers
                    .iter()
                    .zip(second)
                    .map(|(number, record)| Change::Put(RecordKey::Sequence(*number), record))
                    .collect();
                self.stage::<G>(
                    changes,
                    second_puts,
                    Some(*start..=*last),
                    &mut batch,
                    &mut own,
                )
                .await?
            }
            _ => Staged::default(),
        };
        self.commit(batch, own).await?;
        self.apply_staged(first_spec, first_staged);
        if second_puts > 0 {
            self.apply_staged(second_spec, second_staged);
        }
        Ok((number, numbers))
    }

    /// [`Store::write`], for a deletion of saved data that LOC-073 names (retention, clearing,
    /// deleting undo snapshots, removing a credential or what was saved for a connection): the
    /// copy kept before a migration is deleted first, and when it cannot be, nothing is written
    /// and the call fails with [`errors::PREMIGRATION_NOT_REMOVED`]. A batch that deletes
    /// nothing leaves the copy.
    ///
    /// # Errors
    ///
    /// As [`Store::write`], and as above.
    pub async fn write_deletion<F: Family>(
        &mut self,
        changes: Vec<Change<F::Record>>,
    ) -> Result<(), Error> {
        self.write_changes::<F>(changes, None, Deleting::SavedData)
            .await
    }

    /// [`Store::write_pair`], for a deletion of saved data that LOC-073 names, as
    /// [`Store::write_deletion`] says.
    ///
    /// # Errors
    ///
    /// As [`Store::write_pair`], and as [`Store::write_deletion`].
    pub async fn write_pair_deletion<F: Family, G: Family>(
        &mut self,
        first: Vec<Change<F::Record>>,
        second: Vec<Change<G::Record>>,
    ) -> Result<(), Error> {
        self.write_pair_as::<F, G>(first, second, Deleting::SavedData)
            .await
    }

    /// Clears `G` whole, as [`Store::clear`] does, and applies `first` to `F` in the same batch
    /// (ARC-024): every undo snapshot deleted and the entries that named them marked (JOB-139),
    /// or, with `first` empty, nothing written to `F`. When `clear_first` is set, `F` is cleared
    /// whole in the same batch too, and `first` must be empty: the activity log cleared with its
    /// snapshots (LOC-042, JOB-123). A deletion of LOC-073. Returns how many stored entries of
    /// `F` and of `G` were deleted.
    ///
    /// # Errors
    ///
    /// [`errors::SAME_FAMILY`] when `F` and `G` are one family; [`errors::WRONG_RECORD_KEY`] when
    /// `clear_first` is set and `first` is not empty; otherwise as [`Store::clear`] for each
    /// family and as [`Store::write`] for `first`.
    pub async fn clear_with<F: Family, G: Family>(
        &mut self,
        first: Vec<Change<F::Record>>,
        clear_first: bool,
    ) -> Result<(u64, u64), Error> {
        let first_spec = self.declared::<F>()?;
        let second_spec = self.declared::<G>()?;
        if first_spec.id() == second_spec.id() {
            return Err(errors::error(Category::InvalidInput, SAME_FAMILY));
        }
        if clear_first && !first.is_empty() {
            return Err(errors::error(Category::InvalidInput, WRONG_RECORD_KEY));
        }
        if let Some(refusal) = self.write_refusal() {
            return Err(refusal);
        }
        self.not_refused(second_spec)?;
        let first_keys = if clear_first {
            self.not_refused(first_spec)?;
            self.family_keys(first_spec).await?
        } else {
            Vec::new()
        };
        let puts = count_puts(&first)?;
        let mut batch = WriteBatch::new();
        let mut own = OwnChanges::default();
        let staged = if first.is_empty() {
            Staged::default()
        } else {
            self.usable(first_spec)?;
            self.make_room::<F>(puts).await?;
            self.make_meta_room(1).await?;
            self.stage::<F>(first, puts, None, &mut batch, &mut own)
                .await?
        };
        let second_keys = self.family_keys(second_spec).await?;
        let counted = |keys: &[Vec<u8>]| u64::try_from(keys.len()).unwrap_or(u64::MAX);
        let removed = (counted(&first_keys), counted(&second_keys));
        if batch.is_empty() && first_keys.is_empty() && second_keys.is_empty() {
            // As in [`Store::clear`]: the copy may hold what these families no longer do.
            self.remove_copy().await?;
            return Ok(removed);
        }
        let batch = first_keys
            .into_iter()
            .chain(second_keys)
            .fold(batch, |batch, key| batch.delete(RECORDS, key));
        self.commit_deletion(batch, own, Deleting::SavedData)
            .await?;
        self.apply_staged(first_spec, staged);
        Ok(removed)
    }

    /// Every stored key of `spec`, of every generation, records that cannot be read included.
    async fn family_keys(&self, spec: FamilySpec) -> Result<Vec<Vec<u8>>, Error> {
        // The separator keeps a family whose identifier starts with this one's out.
        self.keys_under(&format!("{}/", spec.id())).await
    }

    /// The sequence numbers present in the live generation of `F`, a family read in order,
    /// readable or not, in order.
    ///
    /// # Errors
    ///
    /// [`errors::WRONG_RECORD_KEY`] for a family found by natural key; or as [`Store::get`].
    pub async fn sequences<F: Family>(&self) -> Result<Vec<u64>, Error> {
        Ok(self
            .sizes::<F>()
            .await?
            .into_iter()
            .map(|size| size.sequence)
            .collect())
    }

    /// The numbers of [`Store::sequences`] that are greater than `number`. Nothing up to it is
    /// read.
    ///
    /// # Errors
    ///
    /// As [`Store::sequences`].
    pub async fn sequences_after<F: Family>(&self, number: u64) -> Result<Vec<u64>, Error> {
        let sizes = self.sizes_after::<F>(Some(number)).await?;
        Ok(sizes.into_iter().map(|size| size.sequence).collect())
    }

    /// The records of `F`, a family read in order, numbered from the first of `numbers` to the
    /// last, in order, each with its number; `numbers` are some that [`Store::sequences`] gave, in
    /// order. A caller that goes through a long family reads so much of it as it needs, and no
    /// more.
    ///
    /// # Errors
    ///
    /// [`errors::WRONG_RECORD_KEY`] for a family found by natural key; or as [`Store::get`].
    pub async fn numbered<F: Family>(
        &self,
        numbers: &[u64],
    ) -> Result<Vec<(u64, Found<F::Record>)>, Error> {
        let spec = self.declared::<F>()?;
        if spec.lookup() != Lookup::InOrder {
            return Err(errors::error(Category::InvalidInput, WRONG_RECORD_KEY));
        }
        let current = self.usable(spec)?.current;
        let (Some(current), [first, .., last] | [first @ last]) = (current, numbers) else {
            return Ok(Vec::new());
        };
        let prefix = generation_prefix(spec.id(), current.generation);
        let range = KeyRange {
            start: Bound::Included(ordered_key(spec.id(), current.generation, *first).into()),
            end: Bound::Included(ordered_key(spec.id(), current.generation, *last).into()),
        };
        let stored = self.ports.kv.scan(RECORDS, range, numbers.len()).await?;
        let mut records = Vec::with_capacity(stored.len());
        for (key, value) in stored {
            let key = String::from_utf8(key).map_err(|_| errors::damaged())?;
            if let Some(number) = key.strip_prefix(&prefix).and_then(parse_sequence) {
                records.push((number, self.read_record::<F>(current, key, &value).await?));
            }
        }
        Ok(records)
    }

    /// The stored size of each record of the live generation of `F`, a family read in order,
    /// readable or not, in order of their numbers: what retention counts against
    /// `retention.activity_mib` and the size limit against `store.size_limit_mib` (LOC-032,
    /// LOC-033).
    ///
    /// # Errors
    ///
    /// [`errors::WRONG_RECORD_KEY`] for a family found by natural key; or as [`Store::get`].
    pub async fn sizes<F: Family>(&self) -> Result<Vec<StoredSize>, Error> {
        self.sizes_after::<F>(None).await
    }

    /// The same for the records with a number greater than `number`, if one is given.
    async fn sizes_after<F: Family>(&self, number: Option<u64>) -> Result<Vec<StoredSize>, Error> {
        let spec = self.declared::<F>()?;
        if spec.lookup() != Lookup::InOrder {
            return Err(errors::error(Category::InvalidInput, WRONG_RECORD_KEY));
        }
        let Some(current) = self.not_refused(spec)?.current else {
            return Ok(Vec::new());
        };
        let prefix = generation_prefix(spec.id(), current.generation);
        let mut sizes = Vec::new();
        let mut after =
            number.map(|number| ordered_key(spec.id(), current.generation, number).into());
        loop {
            let page = self.scan_page(&prefix, after.take(), super::PAGE).await?;
            let Some((last, _)) = page.last() else {
                break;
            };
            after = Some(last.clone());
            for (key, value) in page {
                let sequence = std::str::from_utf8(&key)
                    .ok()
                    .and_then(|key| key.strip_prefix(&prefix))
                    .and_then(parse_sequence);
                if let Some(sequence) = sequence {
                    let bytes = key.len().saturating_add(value.len());
                    sizes.push(StoredSize {
                        sequence,
                        bytes: u64::try_from(bytes).unwrap_or(u64::MAX),
                    });
                }
            }
        }
        Ok(sizes)
    }

    /// The stored size of the whole store: every key and value as written, the store's own
    /// records included (LOC-002, LOC-033).
    ///
    /// # Errors
    ///
    /// An error of the `KvStore` port.
    pub async fn stored_bytes(&self) -> Result<u64, Error> {
        let mut total = 0_u64;
        let mut after = None;
        loop {
            let page = self.scan_page("", after.take(), super::PAGE).await?;
            let Some((last, _)) = page.last() else {
                break;
            };
            after = Some(last.clone());
            for (key, value) in page {
                let size = u64::try_from(key.len().saturating_add(value.len())).unwrap_or(u64::MAX);
                total = total.saturating_add(size);
            }
        }
        Ok(total)
    }

    /// Whether a whole copy kept before a migration exists (LOC-022, LOC-073).
    ///
    /// # Errors
    ///
    /// An error of the `KvStore` port.
    pub async fn has_copy(&self) -> Result<bool, Error> {
        self.ports.kv.has_backup().await
    }

    /// The size of that copy in bytes, where the adapter can tell it (LOC-073).
    ///
    /// # Errors
    ///
    /// An error of the `KvStore` port.
    pub async fn copy_size(&self) -> Result<Option<u64>, Error> {
        self.ports.kv.backup_size().await
    }

    /// Deletes the copy kept before a migration, at the user's request (LOC-073): a migration
    /// that has not settled can then no longer fall back to it. Returns whether there was one.
    ///
    /// # Errors
    ///
    /// The refusal of [`Store::write_refusal`]; [`errors::PREMIGRATION_NOT_REMOVED`] when it
    /// cannot be removed; [`errors::STORE_LOST`] when another tab took the store over.
    pub async fn delete_copy(&mut self) -> Result<bool, Error> {
        if let Some(refusal) = self.write_refusal() {
            return Err(refusal);
        }
        let existed = self.has_copy().await?;
        self.remove_copy().await?;
        Ok(existed)
    }
}
