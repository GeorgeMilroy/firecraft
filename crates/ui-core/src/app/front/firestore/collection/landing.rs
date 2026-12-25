//! What a change does to the rows that are shown: the row of the document takes its new form or
//! comes, and one that was deleted or that the query would not find any more stays, marked
//! (FS-205). Nothing is read for it (FS-012, FS-140).

use std::sync::Arc;

use firecraft_model::firestore::query::Query;
use firecraft_model::firestore::{DocumentPath, Timestamp};

use super::{Collection, Source};
use crate::app::front::firestore::query::check::collection_at;
use crate::app::front::firestore::rows::changed_at as written;
use crate::app::front::firestore::spot::Spot;
use crate::app::front::firestore::versions::{Asks, Version};
use crate::data_views::rows::{DataRow, Mark};
use crate::data_views::tree_nodes::{NodePath, Step};

/// A change that was made while a page was on its way, which may hold the document as it was.
pub(super) struct Patch {
    spot: Spot,
    path: DocumentPath,
    /// None when the document was deleted.
    now: Option<Version>,
    /// When the version that was deleted was written.
    was: Option<Timestamp>,
}

/// `at` after a row came to `new`.
const fn with(at: usize, new: usize) -> usize {
    if at < new { at } else { at.saturating_add(1) }
}

impl Collection {
    fn row_with(&self, spot: &Spot) -> Option<usize> {
        if spot.connection != self.spot.connection || spot.database != self.spot.database {
            return None;
        }
        // Most rows are told apart by their ID, without the path of each being made.
        let path = spot.path().unwrap_or_default();
        let rows = self.shown.rows.iter().enumerate();
        let mut rows = rows.filter(|(_, row)| path.ends_with(row.id.as_str()));
        rows.find(|(_, row)| self.shown.spot_of(&self.spot, row) == *spot)
            .map(|(at, _)| at)
    }

    /// Whether the document at `spot` is shown, or has a place among the rows if it is there.
    pub(in crate::app::front::firestore) fn knows(&self, spot: &Spot, path: &DocumentPath) -> bool {
        self.row_with(spot).is_some() || (self.read && self.place_for(spot, path).is_some())
    }

    /// The document at `spot` is `now`, or is not there any more: the version that was written at
    /// `was`, when that is known, was deleted. It can be a later one than the row held.
    pub(in crate::app::front::firestore) fn landed(
        &mut self,
        spot: &Spot,
        path: &DocumentPath,
        now: Option<&Version>,
        was: Option<Timestamp>,
    ) {
        let at = self.row_with(spot);
        // A read that began before the last change brings what the document was.
        let held = at.and_then(|at| self.shown.rows.get(at));
        let held = held.and_then(|row| written(row));
        if now.is_some_and(|now| held.is_some_and(|held| held > now.updated)) {
            return;
        }
        if self.running.is_some() || self.coming.is_some() {
            let row = at.and_then(|at| self.shown.rows.get(at));
            self.patches.push(Patch {
                spot: spot.clone(),
                path: path.clone(),
                now: now.cloned(),
                was: was.max(row.and_then(|row| written(row))),
            });
        }
        if self.read && self.put_in_place(at, spot, path, now) {
            self.show();
        }
    }

    fn put_in_place(
        &mut self,
        at: Option<usize>,
        spot: &Spot,
        path: &DocumentPath,
        now: Option<&Version>,
    ) -> bool {
        match (at, now) {
            (Some(at), Some(now)) => {
                let row = self.row_of(now, path);
                self.shown.set_missing(at, false);
                self.shown.rows.replace(at, Arc::new(row));
                self.redraw_rows();
                true
            }
            (Some(at), None) => {
                self.mark_deleted(at);
                true
            }
            (None, Some(now)) => {
                let Some(at) = self.place_for(spot, path) else {
                    return false;
                };
                let row = self.row_of(now, path);
                self.put_in(at, row);
                true
            }
            (None, None) => false,
        }
    }

    /// The row of `version` as what is shown would have it.
    fn row_of(&self, version: &Version, path: &DocumentPath) -> DataRow {
        let asks = match &self.shown.by {
            Source::Listing => None,
            Source::Query(asked) => Some(Asks::of(&asked.query, &asked.answers)),
        };
        version.row(path, self.is_group(), asks.as_ref(), Some(&self.this))
    }

    /// Where a document at `spot` that is not shown belongs: among the names of a collection that
    /// is shown whole. Whether a query finds it is the server's to say.
    fn place_for(&self, spot: &Spot, path: &DocumentPath) -> Option<usize> {
        let count = self.shown.rows.len();
        let whole = match &self.shown.by {
            Source::Listing => true,
            Source::Query(asked) => {
                collection_at(&self.spot).is_some_and(|target| asked.query == Query::new(target))
            }
        };
        if !whole || spot.trail().iter().rev().nth(1) != Some(&self.spot) {
            return None;
        }
        let id = path.id().as_bytes();
        let after = |row: &Arc<DataRow>| row.id.as_bytes() > id;
        match self.shown.rows.iter().position(after) {
            Some(at) => Some(at),
            // It may come with the next page.
            None if self.shown.next.is_some() => None,
            None => Some(count),
        }
    }

    /// The document at `at` was deleted. Its row shows what it was, and is a path without a document
    /// to everything that would act on it.
    fn mark_deleted(&mut self, at: usize) {
        let Some(row) = self.shown.rows.get(at) else {
            return;
        };
        let row = DataRow {
            mark: Some(Mark::Deleted),
            ..DataRow::clone(row)
        };
        self.shown.rows.replace(at, Arc::new(row));
        self.shown.set_missing(at, true);
        self.retain_selected(|it| it != at);
        self.current = self.current.filter(|it| *it != at);
        let is_other = |path: &NodePath| path.0.first() != Some(&Step::Row(at));
        self.looks.open.retain(is_other);
        self.redraw_rows();
    }

    /// The text of the rows is written again.
    fn redraw_rows(&mut self) {
        self.looks.json.prepared = Default::default();
        self.written = None;
    }

    fn put_in(&mut self, new: usize, row: DataRow) {
        let rows = &mut self.shown.rows;
        let new = new.min(rows.len());
        // What follows the last whole page is read again, and this is not.
        let new = new.min(self.shown.whole);
        rows.insert(new, Arc::new(row));
        self.shown.whole = self.shown.whole.saturating_add(1);
        if new < self.shown.first {
            self.shown.first = self.shown.first.saturating_add(1);
        }
        self.renumber(|at| with(at, new));
    }

    /// Everything that names a row by its place names the same row again.
    fn renumber(&mut self, to: impl Fn(usize) -> usize) {
        let selected = self.selected.iter().map(|at| to(*at));
        self.selected = Arc::new(selected.collect());
        let missing = self.shown.missing.iter().map(|at| to(*at));
        self.shown.missing = missing.collect();
        self.current = self.current.map(&to);
        let open = std::mem::take(&mut self.looks.open);
        let open = open.into_iter().map(|mut path: NodePath| {
            if let Some(Step::Row(at)) = path.0.first_mut() {
                *at = to(*at);
            }
            path
        });
        self.looks.open = open.collect();
        self.redraw_rows();
    }

    /// Makes good what a page that was asked for before a change brought: the document as it was.
    pub(super) fn patch(&mut self) -> bool {
        if self.coming.is_some() {
            return false;
        }
        let mut patched = false;
        for patch in std::mem::take(&mut self.patches) {
            let at = self.row_with(&patch.spot);
            let held = at.and_then(|at| self.shown.rows.get(at));
            let held = held.and_then(|row| written(row));
            let old = match (&patch.now, held) {
                (Some(now), Some(held)) => held < now.updated,
                // Deleted: what was written since is another document.
                (None, Some(held)) => patch.was.is_none_or(|was| held <= was),
                // It was read before it was created.
                (Some(_), None) => true,
                (None, None) => false,
            };
            if old {
                patched |= self.put_in_place(at, &patch.spot, &patch.path, patch.now.as_ref());
            }
        }
        patched
    }
}
