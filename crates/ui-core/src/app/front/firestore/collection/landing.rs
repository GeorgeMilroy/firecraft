//! What a change does to the rows that are shown: the row of the document takes its new form or
//! comes, and one that was deleted or that the query would not find any more stays, marked
//! (FS-205). Nothing is read for it (FS-012, FS-140). What is remembered of it for the pages that
//! come later is in [`changes`](crate::app::front::firestore::changes).

use std::collections::HashSet;
use std::sync::Arc;

use firecraft_model::firestore::query::Query;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Timestamp};

use super::loaded::{Lens, Loaded};
use super::{Collection, Source};
use crate::app::front::firestore::changes::{
    Change, Known, deleted, is_late, place_among, was_read_after,
};
use crate::app::front::firestore::halted::Halted;
use crate::app::front::firestore::query::check::collection_at;
use crate::app::front::firestore::rows::{path_of, stand};
use crate::app::front::firestore::spot::Spot;
use crate::app::front::firestore::versions::{Asks, Version};
use crate::data_views::rows::DataRow;
use crate::data_views::tree_nodes::{NodePath, Step};

impl Loaded {
    /// The time that the pages after the first are read at; none when they are read as it is now.
    pub(super) fn time_of_pages(&self) -> Option<String> {
        self.changes.time_of_pages(self.first_read_time.as_ref())
    }

    /// Whether a page that is still to come is read at an earlier time than now, or may be.
    const fn remembers(&self) -> bool {
        self.changes.are_kept(self.first_read_time.as_ref())
    }

    /// Lets go of the changes that no page needs any more, or of all when they are too many.
    fn settle_changes(&mut self) {
        self.changes.settle(self.first_read_time.as_ref());
    }

    /// `rows` that arrived, each with whether it is a path alone, as they are after the changes.
    pub(super) fn with_changes(
        &self,
        mut rows: Vec<(DataRow, bool)>,
        lens: Lens<'_>,
    ) -> Vec<(DataRow, bool)> {
        if self.changes.is_empty() {
            return rows;
        }
        let spot_of = |row: &DataRow| self.spot_of(lens.spot, row);
        let changed = self.changes.among(rows.iter().map(|(row, _)| row), spot_of);
        for (at, spot) in changed {
            let Some((row, alone)) = rows.get_mut(at) else {
                continue;
            };
            let row_of = |now: &Version, path: &DocumentPath| self.row_of(now, path, lens.this);
            if let Some(new) = self.changes.after(&spot, row, row_of) {
                *alone = new.is_deleted();
                *row = new;
            }
        }
        rows
    }

    /// The row of `version` as these rows would have it.
    fn row_of(&self, version: &Version, path: &DocumentPath, this: &DatabaseName) -> DataRow {
        let asks = match &self.by {
            Source::Listing => None,
            Source::Query(asked) => Some(Asks::of(&asked.query, &asked.answers)),
        };
        version.row(path, self.is_group(), asks.as_ref(), Some(this))
    }

    /// Whether the page that has the place `at` was read after `time`: a document of then that it
    /// did not bring is not there any more.
    fn was_read_after(&self, at: usize, time: Timestamp) -> bool {
        was_read_after(self.read_time_of(at), time)
    }
}

/// `at` after a row came to `new`.
const fn with(at: usize, new: usize) -> usize {
    if at < new { at } else { at.saturating_add(1) }
}

impl Collection {
    #[cfg(test)]
    pub(in crate::app::front::firestore) fn changes_kept(&self) -> usize {
        self.shown.changes.size().0
    }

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
        self.row_with(spot).is_some()
            || (self.read && self.place_for(spot, path).is_some())
            || self
                .path_here(spot)
                .is_some_and(|path| self.below.knows(path))
    }

    /// The document at `spot` is `now`, or was not there at `gone`, so far as that is known.
    pub(in crate::app::front::firestore) fn landed(
        &mut self,
        spot: &Spot,
        path: &DocumentPath,
        now: Option<&Arc<Version>>,
        gone: Option<Timestamp>,
    ) {
        if self.path_here(spot).is_some()
            && self.below.landed(spot, path, now.map(|now| &**now), gone)
        {
            self.redraw_tree();
        }
        let at = self.row_with(spot);
        let held = at.and_then(|at| self.shown.rows.get(at));
        let mut held = Known::of(held.map(|row| &**row)).and(self.shown.changes.known(spot));
        if at.is_none() {
            held = held.and(self.shown.missed.known(spot));
        }
        if is_late(held, now.map(|now| &**now), gone) || self.passed_over(at, spot, path, now) {
            return;
        }
        if self.may_hold(spot) && now.is_none() {
            for loaded in [Some(&mut self.shown), self.coming.as_mut()]
                .into_iter()
                .flatten()
            {
                loaded.missed.note(spot.clone(), gone);
            }
        }
        let change = || Change {
            path: path.clone(),
            now: now.cloned(),
            gone: gone.filter(|_| now.is_none()),
        };
        if self.may_hold(spot) {
            if let Some(coming) = &mut self.coming {
                coming.changes.note(spot, change());
            }
            let on_its_way = self.running.is_some() && self.coming.is_none();
            if on_its_way || self.shown.remembers() {
                self.shown.changes.note(spot, change());
                if !on_its_way {
                    self.shown.settle_changes();
                }
            }
        }
        if self.read && self.put_in_place(at, spot, path, (now.map(|now| &**now), gone)) {
            self.show();
        }
    }

    /// Whether the document at `spot`, which is not shown, was gone when the page was read that has
    /// its place, since that was after it was written as `now`.
    fn passed_over(
        &self,
        at: Option<usize>,
        spot: &Spot,
        path: &DocumentPath,
        now: Option<&Arc<Version>>,
    ) -> bool {
        // The end of a page that is still coming is not known.
        if at.is_some() || !self.read || self.shown.is_partly_read() {
            return false;
        }
        let place = self.place_for(spot, path);
        place
            .zip(now)
            .is_some_and(|(place, now)| self.shown.was_read_after(place, now.updated))
    }

    /// Whether the document at `spot` can be one of a page of this collection, or of the one that
    /// is to take its place.
    fn may_hold(&self, spot: &Spot) -> bool {
        let of_group = self.shown.is_group() || self.is_group_coming();
        let trail = spot.trail();
        let above = trail.iter().rev().nth(1);
        spot.connection == self.spot.connection
            && spot.database == self.spot.database
            && (of_group || above == Some(&self.spot))
    }

    /// The path of `spot`, when it is in the database of this collection.
    pub(super) fn path_here<'a>(&self, spot: &'a Spot) -> Option<&'a str> {
        let here = spot.connection == self.spot.connection && spot.database == self.spot.database;
        spot.path().filter(|_| here)
    }

    /// Whether the document at `spot`, which is not shown, can come with a page that was, or is to
    /// be, read before it was changed: one of this collection, or one below its documents.
    pub(in crate::app::front::firestore) fn awaits(&self, spot: &Spot) -> bool {
        self.awaits_in_page(spot) || self.awaits_below(spot)
    }

    fn awaits_in_page(&self, spot: &Spot) -> bool {
        self.may_hold(spot) && (self.running.is_some() || self.shown.remembers())
    }

    fn awaits_below(&self, spot: &Spot) -> bool {
        self.path_here(spot)
            .is_some_and(|path| self.below.awaits(path))
    }

    /// The document at `spot` was changed, and what it is now could not be read: the pages that
    /// follow are read as it is now, and what is shown of it says that it is from before.
    pub(in crate::app::front::firestore) fn lost(&mut self, spot: &Spot, path: &DocumentPath) {
        if self.knows(spot, path) || self.awaits_below(spot) {
            let _ = self
                .not_refreshed
                .get_or_insert_with(Halted::change_not_read);
            if let Some(coming) = &mut self.coming {
                coming.unheard = true;
            }
        }
        if !self.awaits_in_page(spot) {
            return;
        }
        if let Some(coming) = &mut self.coming {
            coming.changes.lose();
        }
        self.shown.changes.lose();
        if self.running.is_none() {
            self.shown.settle_changes();
        }
    }

    fn put_in_place(
        &mut self,
        at: Option<usize>,
        spot: &Spot,
        path: &DocumentPath,
        (now, gone): (Option<&Version>, Option<Timestamp>),
    ) -> bool {
        match (at, now) {
            (Some(at), Some(now)) => {
                let row = self.shown.row_of(now, path, &self.this);
                self.shown.set_missing(at, false);
                self.shown.rows.replace(at, Arc::new(row));
                self.redraw_rows();
                true
            }
            (Some(at), None) => {
                self.mark_deleted(at, gone);
                true
            }
            (None, Some(now)) => {
                let Some(at) = self.place_for(spot, path) else {
                    return false;
                };
                let row = self.shown.row_of(now, path, &self.this);
                self.put_in(at, row);
                true
            }
            (None, None) => false,
        }
    }

    /// In a collection group a document can stand among the rows and below one of them, and each was
    /// read at its own time: both show the later version. Rows that a query brought some fields of
    /// have none to give.
    pub(super) fn agree(&mut self) {
        if !self.read || !self.shown.is_group() || self.below.paths().next().is_none() {
            return;
        }
        let differs = |(at, row): (usize, &Arc<DataRow>)| {
            let below = self.below.found(path_of(row)?)?;
            (stand(row) != stand(below)).then(|| (at, Arc::clone(row), Arc::clone(below)))
        };
        let rows = self.shown.rows.iter().enumerate();
        let apart: Vec<_> = rows.filter_map(differs).collect();
        let whole = !self.is_partial();
        let (mut above, mut deeper) = (false, false);
        for (at, row, below) in apart {
            let of_rows = stand(&row) > stand(&below);
            let later = if of_rows { &row } else { &below };
            let path = path_of(later).and_then(DocumentPath::from_text);
            let Some((path, now)) = path.zip(Version::of_row(later)) else {
                continue;
            };
            if !of_rows {
                let spot = self.spot.at(path_of(later).unwrap_or_default());
                above |= self.put_in_place(Some(at), &spot, &path, (Some(&now), None));
                if later.is_deleted() {
                    self.mark_deleted(at, later.gone);
                }
            } else if whole {
                let mut now = now.row(&path, false, None, None);
                if later.is_deleted() {
                    now = deleted(&now, later.gone);
                }
                self.below.replace(path_of(&row).unwrap_or_default(), now);
                deeper = true;
            }
        }
        if above {
            self.show();
        }
        if deeper {
            self.redraw_tree();
        }
    }

    /// Puts `above` in the place of the row `at` and `deeper` in that of the same document below
    /// one of the rows, as two reads could have left them, and has them agree.
    #[cfg(test)]
    pub(in crate::app::front::firestore) fn agree_on(
        &mut self,
        at: usize,
        above: DataRow,
        deeper: DataRow,
    ) {
        let path = path_of(&deeper).map(str::to_owned);
        self.shown.rows.replace(at, Arc::new(above));
        self.below.replace(&path.unwrap_or_default(), deeper);
        self.agree();
    }

    /// Where a document at `spot` that is not shown belongs: among the names of a collection that
    /// is shown whole. Whether a query finds it is the server's to say.
    fn place_for(&self, spot: &Spot, path: &DocumentPath) -> Option<usize> {
        let whole = match &self.shown.by {
            Source::Listing => true,
            Source::Query(asked) => {
                collection_at(&self.spot).is_some_and(|target| asked.query == Query::new(target))
            }
        };
        if !whole || spot.trail().iter().rev().nth(1) != Some(&self.spot) {
            return None;
        }
        // One after them all may come with the next page.
        let rows = self.shown.rows.iter().map(|row| &**row);
        place_among(rows, path.id(), self.shown.next.is_some())
    }

    /// The document at `at` was deleted, and was not there at `gone`, as far as that is known.
    fn mark_deleted(&mut self, at: usize, gone: Option<Timestamp>) {
        let Some(row) = self.shown.rows.get(at) else {
            return;
        };
        let row = deleted(row, gone);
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
        let new = new.min(self.shown.rows.len());
        // What follows the last whole page is read again, and this comes with it.
        let of_whole = new < self.shown.whole || !self.shown.is_partly_read();
        self.shown.rows.insert(new, Arc::new(row));
        if of_whole {
            self.shown.made_room(new);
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
        if let Some(expanding) = &mut self.expanding {
            expanding.renumber(&to);
        }
        self.redraw_rows();
    }

    /// Makes good what a page that was read before a change brought: the document as it was, or
    /// nothing in the place of one that was created.
    pub(super) fn make_good(&mut self) -> bool {
        if self.coming.is_some() || self.shown.changes.is_empty() {
            return false;
        }
        let changes = std::mem::take(&mut self.shown.changes);
        let rows = self.shown.rows.iter().map(|row| &**row);
        let there = changes.among(rows, |row| self.shown.spot_of(&self.spot, row));
        let mut patched = false;
        for (at, spot) in &there {
            let row = self.shown.rows.get(*at);
            if let Some(change) = changes.get(spot)
                && row.is_some_and(|row| change.is_after(row))
            {
                let now = (change.now.as_deref(), change.gone);
                patched |= self.put_in_place(Some(*at), spot, &change.path, now);
            }
        }
        let there: HashSet<Spot> = there.into_iter().map(|(_, spot)| spot).collect();
        for (spot, path, now) in changes.created(&there) {
            let at = self.place_for(spot, path);
            if at.is_some_and(|at| !self.shown.was_read_after(at, now.updated)) {
                patched |= self.put_in_place(None, spot, path, (Some(now), None));
            }
        }
        self.shown.changes = changes;
        self.shown.settle_changes();
        patched
    }
}
