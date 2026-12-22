//! Where the saved views and the remembered layouts are (UX-213, UX-101): in the store, except
//! on the web below the root of the origin, where the `saved_views` family, which may hold remote
//! data, is kept for the session only, and a stored record of it is neither read nor deleted
//! (SEC-079).

use std::sync::{Mutex, MutexGuard, PoisonError};

use firecraft_model::Error;
use firecraft_store::Store;
use firecraft_store::records::RecordId;
use firecraft_store::workspace::{SavedView, SavedViews};
use firecraft_store::{Change, RecordKey};

/// The views kept for the session only.
#[derive(Default)]
pub(crate) struct SessionViews {
    kept: Mutex<Vec<SavedView>>,
}

/// The views as one command reads them.
pub(crate) struct Views {
    /// Every readable one, the remembered layouts among them.
    pub(crate) views: Vec<SavedView>,
    /// How many stored ones cannot be read (LOC-015).
    pub(crate) unreadable: u64,
}

impl SessionViews {
    fn kept(&self) -> MutexGuard<'_, Vec<SavedView>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The views of the session, or with `store` those it holds.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub(crate) async fn read(&self, store: Option<&Store>) -> Result<Views, Error> {
        let Some(store) = store else {
            return Ok(Views {
                views: self.kept().clone(),
                unreadable: 0,
            });
        };
        let listing = store.list::<SavedViews>().await?;
        Ok(Views {
            unreadable: u64::try_from(listing.unreadable.len()).unwrap_or(u64::MAX),
            views: listing
                .records
                .into_iter()
                .map(|listed| listed.record)
                .collect(),
        })
    }

    /// Saves `put` and deletes the views at `gone`, all at once. With `deletion` it is one the
    /// user asked for: the copy kept before a migration goes too (LOC-073).
    ///
    /// # Errors
    ///
    /// The store's error; nothing is changed then.
    pub(crate) async fn write(
        &self,
        store: Option<&mut Store>,
        put: Vec<SavedView>,
        gone: Vec<RecordKey>,
        deletion: bool,
    ) -> Result<(), Error> {
        let mut puts = Vec::with_capacity(put.len());
        for view in put {
            puts.push((view.record_key()?, view));
        }
        if let Some(store) = store {
            let changes = gone
                .into_iter()
                .map(Change::Delete)
                .chain(puts.into_iter().map(|(key, view)| Change::Put(key, view)))
                .collect();
            return if deletion {
                store.write_deletion::<SavedViews>(changes).await
            } else {
                store.write::<SavedViews>(changes).await
            };
        }
        let mut kept = self.kept();
        kept.retain(|view| {
            view.record_key().is_ok_and(|key| {
                !gone.contains(&key) && !puts.iter().any(|(replaced, _)| *replaced == key)
            })
        });
        kept.extend(puts.into_iter().map(|(_, view)| view));
        Ok(())
    }

    /// Forgets every view of the session: the family was cleared (LOC-042).
    pub(crate) fn clear(&self) {
        self.kept().clear();
    }

    /// Forgets the filter values saved on `connection`, which was removed (CON-136).
    pub(crate) fn forget(&self, connection: &RecordId) {
        for view in self.kept().iter_mut() {
            if view
                .filter_values
                .as_ref()
                .is_some_and(|values| values.connection_id == *connection)
            {
                view.filter_values = None;
            }
        }
    }
}
