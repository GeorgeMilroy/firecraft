//! Where the saved queries and the query history are (FS-055, FS-056): in the store, except on
//! the web below the root of the origin, where the `saved_queries` and `query_history` families,
//! which may hold remote data, are kept for the session only, and a stored record of them is
//! neither read nor deleted (SEC-079).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use firecraft_model::Error;
use firecraft_store::Store;
use firecraft_store::queries::{self, HistoryEntry, QueryHistory, SavedQueries, SavedQuery};
use firecraft_store::records::RecordId;
use firecraft_store::{Change, RecordKey};

/// The saved queries and the history kept for the session only.
#[derive(Default)]
struct Kept {
    saved: Vec<SavedQuery>,
    /// The runs, in the order they were added, each with its number.
    history: Vec<(u64, HistoryEntry)>,
    /// The highest number given: never given again (LOC-072).
    highest: u64,
}

/// The saved queries and the history kept for the session only. Cheap to clone; clones share
/// everything.
#[derive(Clone, Default)]
pub(crate) struct SessionQueries {
    kept: Arc<Mutex<Kept>>,
}

/// The saved queries as one command reads them.
pub(crate) struct Saved {
    /// Every readable one.
    pub(crate) queries: Vec<SavedQuery>,
    /// How many stored ones cannot be read (LOC-015).
    pub(crate) unreadable: u64,
}

/// The query history as one command reads it.
pub(crate) struct History {
    /// Every readable entry with its number, the oldest first.
    pub(crate) entries: Vec<(u64, HistoryEntry)>,
    /// How many stored ones cannot be read (LOC-015).
    pub(crate) unreadable: u64,
}

fn count(number: usize) -> u64 {
    u64::try_from(number).unwrap_or(u64::MAX)
}

impl SessionQueries {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ----- the saved queries ---------------------------------------------------------------

    /// The saved queries of the session, or with `store` those it holds.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub(crate) async fn saved(&self, store: Option<&Store>) -> Result<Saved, Error> {
        let Some(store) = store else {
            return Ok(Saved {
                queries: self.kept().saved.clone(),
                unreadable: 0,
            });
        };
        let listing = store.list::<SavedQueries>().await?;
        Ok(Saved {
            unreadable: count(listing.unreadable.len()),
            queries: listing
                .records
                .into_iter()
                .map(|listed| listed.record)
                .collect(),
        })
    }

    /// Saves `put`, each in place of the query of its ID, at once.
    ///
    /// # Errors
    ///
    /// The store's error; nothing is changed then.
    pub(crate) async fn save(
        &self,
        store: Option<&mut Store>,
        put: Vec<SavedQuery>,
    ) -> Result<(), Error> {
        if let Some(store) = store {
            return store
                .write::<SavedQueries>(
                    put.into_iter()
                        .map(|query| Change::Put(query.id.record_key(), query))
                        .collect(),
                )
                .await;
        }
        let mut kept = self.kept();
        kept.saved
            .retain(|query| !put.iter().any(|new| new.id == query.id));
        kept.saved.extend(put);
        Ok(())
    }

    /// Deletes the saved queries `gone`, at once: a deletion the user asked for, with which the
    /// copy kept before a migration goes too (LOC-073).
    ///
    /// # Errors
    ///
    /// The store's error; nothing is changed then.
    pub(crate) async fn delete(
        &self,
        store: Option<&mut Store>,
        gone: &[RecordId],
    ) -> Result<(), Error> {
        if let Some(store) = store {
            return store
                .write_deletion::<SavedQueries>(
                    gone.iter()
                        .map(|id| Change::Delete(id.record_key()))
                        .collect(),
                )
                .await;
        }
        self.kept().saved.retain(|query| !gone.contains(&query.id));
        Ok(())
    }

    // ----- the history ---------------------------------------------------------------------

    /// The history of the session, or with `store` the one it holds.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub(crate) async fn history(&self, store: Option<&Store>) -> Result<History, Error> {
        let Some(store) = store else {
            return Ok(History {
                entries: self.kept().history.clone(),
                unreadable: 0,
            });
        };
        let listing = store.list::<QueryHistory>().await?;
        let mut entries: Vec<(u64, HistoryEntry)> = listing
            .records
            .into_iter()
            .filter_map(|listed| listed.sequence.map(|number| (number, listed.record)))
            .collect();
        entries.sort_unstable_by_key(|(number, _)| *number);
        Ok(History {
            unreadable: count(listing.unreadable.len()),
            entries,
        })
    }

    /// The history entry `number`, if it is kept and can be read.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub(crate) async fn entry(
        &self,
        store: Option<&Store>,
        number: u64,
    ) -> Result<Option<HistoryEntry>, Error> {
        match store {
            Some(store) => queries::history_entry(store, number).await,
            None => Ok(self
                .kept()
                .history
                .iter()
                .find(|(kept, _)| *kept == number)
                .map(|(_, entry)| entry.clone())),
        }
    }

    /// Records `run` for the session only, as [`queries::record_run`] does in the store, and
    /// keeps the newest `items` of its connection and database, as retention does there
    /// (LOC-032).
    pub(crate) fn record(&self, run: HistoryEntry, items: usize) {
        let mut kept = self.kept();
        let of_run = |entry: &HistoryEntry| {
            entry.connection_id == run.connection_id && entry.database_id == run.database_id
        };
        if let Some((_, newest)) = kept
            .history
            .iter_mut()
            .rev()
            .find(|(_, entry)| of_run(entry))
            && newest.same_run(&run)
        {
            newest.time = run.time;
            return;
        }
        let beyond = kept
            .history
            .iter()
            .filter(|(_, entry)| of_run(entry))
            .count()
            .saturating_add(1)
            .saturating_sub(items);
        let mut left = beyond;
        kept.history.retain(|(_, entry)| {
            let goes = left > 0 && of_run(entry);
            if goes {
                left = left.saturating_sub(1);
            }
            !goes
        });
        kept.highest = kept.highest.saturating_add(1);
        let number = kept.highest;
        kept.history.push((number, run));
    }

    /// Deletes the history entries `gone`, at once, as [`SessionQueries::delete`] deletes.
    ///
    /// # Errors
    ///
    /// The store's error; nothing is changed then.
    pub(crate) async fn delete_history(
        &self,
        store: Option<&mut Store>,
        gone: &[u64],
    ) -> Result<(), Error> {
        if let Some(store) = store {
            return store
                .write_deletion::<QueryHistory>(
                    gone.iter()
                        .map(|number| Change::Delete(RecordKey::Sequence(*number)))
                        .collect(),
                )
                .await;
        }
        self.kept()
            .history
            .retain(|(number, _)| !gone.contains(number));
        Ok(())
    }

    // ----- what goes with others -----------------------------------------------------------

    /// Forgets the session's saved queries: the family was cleared (LOC-042).
    pub(crate) fn clear_saved(&self) {
        self.kept().saved.clear();
    }

    /// Forgets the session's history, and says how many runs it held: it, or the family, was
    /// cleared (FS-055, LOC-042).
    pub(crate) fn clear_history(&self) -> u64 {
        count(std::mem::take(&mut self.kept().history).len())
    }

    /// Forgets the history of `connection`, which was removed (CON-136). Its saved queries stay:
    /// they are the user's work, and say that their connection is gone (FS-212).
    pub(crate) fn forget(&self, connection: &RecordId) {
        self.kept()
            .history
            .retain(|(_, entry)| entry.connection_id != *connection);
    }
}
