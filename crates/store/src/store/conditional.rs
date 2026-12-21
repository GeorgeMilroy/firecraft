//! A record replaced only if it is still the one read before (CON-135, CON-054, SEC-007): the
//! read gives what the store held as a [`Witness`], and the write carries it as the batch's
//! precondition (ARC-024), so the check and the write are one atomic step of the `KvStore` port.

use std::fmt;

use firecraft_model::{Category, Error};
use firecraft_ports::kv::PRECONDITION_FAILED;

use super::{Change, Fencing, Found, OwnChanges, RecordKey, Store};
use crate::errors::{self, CONDITION_UNFENCED, RECORD_CHANGED};
use crate::family::Family;
use crate::layout::RECORDS;

/// What the store held for a record when it was read: its family, generation, store key and
/// sealed bytes. It shows none of them.
pub struct Witness {
    family: &'static str,
    generation: u32,
    store_key: String,
    stored: Vec<u8>,
}

impl fmt::Debug for Witness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Witness")
            .field("family", &self.family)
            .finish_non_exhaustive()
    }
}

fn changed() -> Error {
    errors::error(Category::Conflict, RECORD_CHANGED)
}

impl Store {
    /// The record of `F` at `key` and what the store held for it, if it is present and readable,
    /// for [`Store::put_if_unchanged`].
    ///
    /// # Errors
    ///
    /// As [`Store::get`].
    pub async fn get_witnessed<F: Family>(
        &self,
        key: &RecordKey,
    ) -> Result<Option<(F::Record, Witness)>, Error> {
        let spec = self.declared::<F>()?;
        let Some(current) = self.usable(spec)?.current else {
            return Ok(None);
        };
        let store_key = self.store_key(spec, current.generation, key).await?;
        let Some(stored) = self.ports.kv.get(RECORDS, store_key.as_bytes()).await? else {
            return Ok(None);
        };
        match self
            .read_record::<F>(current, store_key.clone(), &stored)
            .await?
        {
            Found::Present(record) => Ok(Some((
                record,
                Witness {
                    family: spec.id(),
                    generation: current.generation,
                    store_key,
                    stored,
                },
            ))),
            Found::Missing | Found::Unreadable(_) => Ok(None),
        }
    }

    /// Stores `record` at `key` only if the store still holds there what `witness` saw, in one
    /// batch whose precondition is that record (ARC-024). Nothing else is in the batch but the
    /// store's own count records. A record changed or removed meanwhile, or a family rewritten
    /// into another generation, writes nothing.
    ///
    /// # Errors
    ///
    /// [`errors::RECORD_CHANGED`] as above; [`errors::CONDITION_UNFENCED`] for a store fenced by its epoch; or
    /// as [`Store::write`].
    pub async fn put_if_unchanged<F: Family>(
        &mut self,
        key: RecordKey,
        witness: &Witness,
        record: F::Record,
    ) -> Result<(), Error> {
        let spec = self.declared::<F>()?;
        if self.fencing == Fencing::Epoch {
            return Err(errors::error(Category::Internal, CONDITION_UNFENCED));
        }
        self.writable()?;
        self.usable(spec)?;
        if witness.family != spec.id() {
            return Err(changed());
        }
        self.make_room::<F>(1).await?;
        self.make_meta_room(1).await?;
        let generation = self
            .state(spec.id())
            .current
            .map(|current| current.generation);
        if generation != Some(witness.generation)
            || self.store_key(spec, witness.generation, &key).await? != witness.store_key
        {
            return Err(changed());
        }
        let mut batch = firecraft_ports::WriteBatch::new();
        let mut own = OwnChanges::default();
        let staged = self
            .stage::<F>(
                vec![Change::Put(key, record)],
                1,
                None,
                &mut batch,
                &mut own,
            )
            .await?;
        let batch = batch.require(
            RECORDS,
            witness.store_key.clone().into_bytes(),
            Some(witness.stored.clone()),
        );
        match self.commit(batch, own).await {
            Err(error) if error.code() == PRECONDITION_FAILED => Err(changed()),
            other => other,
        }?;
        self.apply_staged(spec, staged);
        Ok(())
    }
}
