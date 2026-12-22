//! A deletion of saved data over several families in one batch (ARC-024): removing a connection
//! deletes, with it, what was saved for it in every family that names it, and marks the activity
//! entries whose undo snapshots go (CON-136, JOB-139). It is a deletion of LOC-073: the copy kept
//! before a migration is deleted first.

use std::marker::PhantomData;

use firecraft_model::{Category, Error};
use firecraft_ports::{BoxFuture, MaybeSend, MaybeSync, WriteBatch};

use super::{Change, Deleting, OwnChanges, Staged, Store, count_deletes, count_puts};
use crate::errors::{self, SAME_FAMILY};
use crate::family::{Family, FamilySpec};

/// The changes of one family in a [`Deletion`], with the family's type kept behind the trait.
trait Part: MaybeSend + MaybeSync {
    fn spec(&self) -> FamilySpec;
    fn puts(&self) -> Result<u64, Error>;
    fn deletes(&self) -> bool;
    fn make_room<'a>(&'a self, store: &'a mut Store, puts: u64)
    -> BoxFuture<'a, Result<(), Error>>;
    fn stage<'a>(
        self: Box<Self>,
        store: &'a mut Store,
        puts: u64,
        batch: &'a mut WriteBatch,
        own: &'a mut OwnChanges,
    ) -> BoxFuture<'a, Result<Staged, Error>>;
}

struct Of<F: Family> {
    changes: Vec<Change<F::Record>>,
    family: PhantomData<fn() -> F>,
}

impl<F: Family + 'static> Part for Of<F>
where
    F::Record: MaybeSync,
{
    fn spec(&self) -> FamilySpec {
        F::SPEC
    }

    fn puts(&self) -> Result<u64, Error> {
        count_puts(&self.changes)
    }

    fn deletes(&self) -> bool {
        count_deletes(&self.changes)
    }

    fn make_room<'a>(
        &'a self,
        store: &'a mut Store,
        puts: u64,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(store.make_room::<F>(puts))
    }

    fn stage<'a>(
        self: Box<Self>,
        store: &'a mut Store,
        puts: u64,
        batch: &'a mut WriteBatch,
        own: &'a mut OwnChanges,
    ) -> BoxFuture<'a, Result<Staged, Error>> {
        Box::pin(store.stage::<F>(self.changes, puts, None, batch, own))
    }
}

/// The changes of several families, written together by [`Store::write_several_deletion`]:
/// records deleted, and records replaced, such as a session without the tabs of a removed
/// connection or an activity entry marked (JOB-139).
#[derive(Default)]
pub struct Deletion {
    parts: Vec<Box<dyn Part>>,
}

impl Deletion {
    /// A deletion that changes nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The same deletion, with `changes` to the records of `F`. Changes that are empty add
    /// nothing.
    #[must_use]
    pub fn with<F: Family + 'static>(mut self, changes: Vec<Change<F::Record>>) -> Self
    where
        F::Record: MaybeSync,
    {
        if !changes.is_empty() {
            self.parts.push(Box::new(Of::<F> {
                changes,
                family: PhantomData,
            }));
        }
        self
    }

    /// The identifiers of the families it changes, in the order they were added.
    #[must_use]
    pub fn families(&self) -> Vec<&'static str> {
        self.parts.iter().map(|part| part.spec().id()).collect()
    }

    /// Whether it changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
}

/// The families only: the records may hold remote data (SEC-091).
impl std::fmt::Debug for Deletion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Deletion")
            .field("families", &self.families())
            .finish()
    }
}

impl Store {
    /// Applies every family's changes of `deletion` in one batch (ARC-024): all apply, or none
    /// does. Each family is treated as [`Store::write`] treats it: its count is raised in the same
    /// batch, a family near its bound is rewritten first, a change to a record that cannot be
    /// read is refused (LOC-015), and a family with nothing stored has nothing to delete. A
    /// deletion of saved data that LOC-073 names: when the batch deletes a record, the copy kept
    /// before a migration is deleted first, and when it cannot be, nothing is written.
    ///
    /// # Errors
    ///
    /// [`errors::SAME_FAMILY`] when a family is named twice; otherwise as [`Store::write`] for
    /// each family, and as [`Store::write_deletion`].
    pub async fn write_several_deletion(&mut self, deletion: Deletion) -> Result<(), Error> {
        self.write_several_as(deletion, Deleting::SavedData).await
    }

    /// [`Store::write_several_deletion`], for changes that no row of LOC-073 names, such as a
    /// connection replaced together with what was only cached for it: the copy kept before a
    /// migration stays.
    ///
    /// # Errors
    ///
    /// [`errors::SAME_FAMILY`] when a family is named twice; otherwise as [`Store::write`] for
    /// each family.
    pub async fn write_several(&mut self, changes: Deletion) -> Result<(), Error> {
        self.write_several_as(changes, Deleting::Records).await
    }

    async fn write_several_as(
        &mut self,
        deletion: Deletion,
        deleting: Deleting,
    ) -> Result<(), Error> {
        let mut seen = Vec::new();
        for part in &deletion.parts {
            let spec = part.spec();
            if !self.known.contains(&spec) {
                return Err(errors::error(
                    Category::InvalidInput,
                    errors::FAMILY_UNKNOWN,
                ));
            }
            if seen.contains(&spec.id()) {
                return Err(errors::error(Category::InvalidInput, SAME_FAMILY));
            }
            seen.push(spec.id());
        }
        self.writable()?;
        let mut working = Vec::new();
        let mut deletes = false;
        for part in deletion.parts {
            let spec = part.spec();
            self.usable(spec)?;
            let puts = part.puts()?;
            if self.has_work(spec, puts) {
                deletes = deletes || part.deletes();
                working.push((part, puts));
            }
        }
        if working.is_empty() {
            return Ok(());
        }
        // Every rewrite and meta replacement happens before anything is sealed for the batch, so
        // that nothing staged is sealed under a generation that is then replaced.
        for (part, puts) in &working {
            part.make_room(self, *puts).await?;
        }
        let own = u64::try_from(working.len()).unwrap_or(u64::MAX);
        self.make_meta_room(own).await?;
        let mut batch = WriteBatch::new();
        let mut own = OwnChanges::default();
        let mut staged = Vec::new();
        for (part, puts) in working {
            let spec = part.spec();
            staged.push((spec, part.stage(self, puts, &mut batch, &mut own).await?));
        }
        if deletes {
            self.commit_deletion(batch, own, deleting).await?;
        } else {
            self.commit(batch, own).await?;
        }
        for (spec, staged) in staged {
            self.apply_staged(spec, staged);
        }
        Ok(())
    }
}
