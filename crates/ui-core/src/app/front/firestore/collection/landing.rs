//! What a change does to the rows that are shown: the row of the document takes its new form or
//! comes, and one that was deleted or that the query would not find any more stays, marked
//! (FS-205). Nothing is read for it (FS-012, FS-140).
//!
//! The pages of a query are read as it was when the first was (FS-011), so a page that comes later,
//! or again (FS-044), holds what a change since then made otherwise. The changes are remembered for
//! that. When they become too many, the pages that follow are read at the current time instead.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use firecraft_model::firestore::query::Query;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Timestamp, document_size};

use super::loaded::{Lens, Loaded};
use super::{Collection, Source};
use crate::app::front::firestore::query::check::collection_at;
use crate::app::front::firestore::rows::changed_at as written;
use crate::app::front::firestore::spot::Spot;
use crate::app::front::firestore::versions::{Asks, Version};
use crate::data_views::rows::{DataRow, Mark};
use crate::data_views::tree_nodes::{NodePath, Step};
use crate::tokens::data::{REMEMBERED_CHANGE_BYTES, REMEMBERED_CHANGES};

/// What a change left of a document, which a page read before it holds as it was.
struct Change {
    path: DocumentPath,
    /// None when the document was deleted.
    now: Option<Version>,
    /// When the version that was deleted was written.
    was: Option<Timestamp>,
}

impl Change {
    fn bytes(&self) -> usize {
        let fields = self.now.as_ref().map(|now| &now.fields);
        let size = document_size(&self.path, fields.unwrap_or(&Default::default()));
        usize::try_from(size).unwrap_or(usize::MAX)
    }

    /// Whether `row` holds the document as it was before.
    fn is_after(&self, row: &DataRow) -> bool {
        match (&self.now, written(row)) {
            (Some(now), Some(held)) => held < now.updated,
            // What was written since is another document.
            (None, Some(held)) => !row.is_deleted() && self.was.is_none_or(|was| held <= was),
            (_, None) => false,
        }
    }
}

/// The changes since the first page was read, the last of each document.
#[derive(Default)]
pub(super) struct Changes {
    all: HashMap<Spot, Change>,
    bytes: usize,
    /// There were more than are remembered: what is read from here on is read as it is now.
    lost: bool,
}

impl Changes {
    fn note(&mut self, spot: &Spot, mut change: Change) {
        if let Some(before) = self.all.get(spot) {
            let known = before.now.as_ref().map(|now| now.updated).max(before.was);
            match &change.now {
                // It is said late: a later one is known.
                Some(now) if known.is_some_and(|known| known > now.updated) => return,
                Some(_) => {}
                None => change.was = change.was.max(known),
            }
        }
        self.bytes = self.bytes.saturating_add(change.bytes());
        if let Some(before) = self.all.insert(spot.clone(), change) {
            self.bytes = self.bytes.saturating_sub(before.bytes());
        }
    }

    fn forget(&mut self) {
        self.all = HashMap::new();
        self.bytes = 0;
    }

    /// Those of the documents that `rows` are of, by their places. The rows are told apart by their
    /// ID first, without the path of each being made.
    fn among<'a>(
        &self,
        rows: impl Iterator<Item = &'a DataRow>,
        spot_of: impl Fn(&DataRow) -> Spot,
    ) -> Vec<(usize, Spot)> {
        let ids: HashSet<&str> = self.all.values().map(|it| it.path.id()).collect();
        let is_one = |row: &DataRow| ids.contains(row.id.rsplit('/').next().unwrap_or_default());
        let rows = rows.enumerate().filter(|(_, row)| is_one(row));
        let rows = rows.map(|(at, row)| (at, spot_of(row)));
        rows.filter(|(_, spot)| self.all.contains_key(spot))
            .collect()
    }
}

/// `row` of a document that was deleted: it shows what it was, and is a path without a document to
/// everything that would act on it.
fn deleted(row: &DataRow) -> DataRow {
    DataRow {
        mark: Some(Mark::Deleted),
        ..DataRow::clone(row)
    }
}

impl Loaded {
    /// The time that the pages after the first are read at; none when they are read as it is now.
    pub(super) fn time_of_pages(&self) -> Option<String> {
        self.first_read_time.clone().filter(|_| !self.changes.lost)
    }

    /// Whether a page that is still to come is read at an earlier time than now, or may be.
    const fn remembers(&self) -> bool {
        self.first_read_time.is_some() && !self.changes.lost
    }

    /// Lets go of the changes that no page needs any more, or of all when they are too many.
    fn settle_changes(&mut self) {
        let many = self.changes.all.len() > REMEMBERED_CHANGES;
        if self.remembers() && !many && self.changes.bytes <= REMEMBERED_CHANGE_BYTES {
            return;
        }
        self.changes.lost |= self.first_read_time.is_some();
        self.changes.forget();
    }

    /// `rows` that arrived, each with whether it is a path alone, as they are after the changes.
    pub(super) fn with_changes(
        &self,
        mut rows: Vec<(DataRow, bool)>,
        lens: Lens<'_>,
    ) -> Vec<(DataRow, bool)> {
        if self.changes.all.is_empty() {
            return rows;
        }
        let spot_of = |row: &DataRow| self.spot_of(lens.spot, row);
        let changed = self.changes.among(rows.iter().map(|(row, _)| row), spot_of);
        for (at, spot) in changed {
            let (Some((row, alone)), Some(change)) =
                (rows.get_mut(at), self.changes.all.get(&spot))
            else {
                continue;
            };
            if change.is_after(row) {
                *alone = change.now.is_none();
                *row = match &change.now {
                    Some(now) => self.row_of(now, &change.path, lens.this),
                    None => deleted(row),
                };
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
        let read = if at >= self.last_page() {
            &self.read_time
        } else {
            &self.first_read_time
        };
        let read = read.as_deref();
        let read = read.and_then(|it| Timestamp::parse_rfc3339(it).ok());
        read.is_some_and(|read| read >= time)
    }
}

/// `at` after a row came to `new`.
const fn with(at: usize, new: usize) -> usize {
    if at < new { at } else { at.saturating_add(1) }
}

impl Collection {
    #[cfg(test)]
    pub(in crate::app::front::firestore) fn changes_kept(&self) -> usize {
        self.shown.changes.all.len()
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
        let was = was.max(held);
        let change = || Change {
            path: path.clone(),
            now: now.cloned(),
            was: was.filter(|_| now.is_none()),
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
        if self.read && self.put_in_place(at, spot, path, now) {
            self.show();
        }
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

    fn put_in_place(
        &mut self,
        at: Option<usize>,
        spot: &Spot,
        path: &DocumentPath,
        now: Option<&Version>,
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
                self.mark_deleted(at);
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

    /// The document at `at` was deleted.
    fn mark_deleted(&mut self, at: usize) {
        let Some(row) = self.shown.rows.get(at) else {
            return;
        };
        let row = deleted(row);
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
        let mut new = new.min(self.shown.rows.len());
        // What follows the last whole page is read again: this comes with it, or stays before it.
        let comes_again = self.shown.is_partly_read() && self.shown.remembers();
        if !comes_again {
            new = new.min(self.shown.whole);
        }
        let of_whole = !comes_again || new < self.shown.whole;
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
        self.redraw_rows();
    }

    /// Makes good what a page that was read before a change brought: the document as it was, or
    /// nothing in the place of one that was created.
    pub(super) fn make_good(&mut self) -> bool {
        if self.coming.is_some() || self.shown.changes.all.is_empty() {
            return false;
        }
        let changes = std::mem::take(&mut self.shown.changes);
        let rows = self.shown.rows.iter().map(|row| &**row);
        let there = changes.among(rows, |row| self.shown.spot_of(&self.spot, row));
        let mut patched = false;
        for (at, spot) in &there {
            let row = self.shown.rows.get(*at);
            if let Some(change) = changes.all.get(spot)
                && row.is_some_and(|row| change.is_after(row))
            {
                let now = change.now.as_ref();
                patched |= self.put_in_place(Some(*at), spot, &change.path, now);
            }
        }
        let there: HashSet<Spot> = there.into_iter().map(|(_, spot)| spot).collect();
        for (spot, change) in &changes.all {
            let Some(now) = change.now.as_ref().filter(|_| !there.contains(spot)) else {
                continue;
            };
            let at = self.place_for(spot, &change.path);
            if at.is_some_and(|at| !self.shown.was_read_after(at, now.updated)) {
                patched |= self.put_in_place(None, spot, &change.path, Some(now));
            }
        }
        self.shown.changes = changes;
        self.shown.settle_changes();
        patched
    }
}
