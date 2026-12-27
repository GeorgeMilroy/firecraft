//! What FireCraft changed since the first page of a result was read (FS-205).
//!
//! The pages of a query are read as it was when the first was (FS-011), so a page that comes later,
//! or again (FS-044), holds what a change since then made otherwise. The changes are remembered for
//! that, by each collection and by each target of a query on several. When they become too many,
//! for a collection or for all targets together, the pages that follow are read at the current time
//! instead.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use firecraft_model::firestore::{DocumentPath, Timestamp, document_size};

use super::rows::changed_at as written;
use super::spot::Spot;
use super::versions::Version;
use crate::data_views::rows::{DataRow, Mark};
use crate::tokens::data::{REMEMBERED_CHANGE_BYTES, REMEMBERED_CHANGES};

/// What a change left of a document, which a page read before it holds as it was.
pub(super) struct Change {
    pub path: DocumentPath,
    /// None when the document was deleted. All that remember a version have the same one.
    pub now: Option<Arc<Version>>,
    /// When it was not there, for one that was deleted: every version written until then is gone,
    /// and a later one is another document. None when that is not known, which says nothing.
    pub gone: Option<Timestamp>,
}

/// Whether a change says less than the row that was `held`: one that was read before what changed
/// the document last, or a document that was not there at `gone`, before the row's was written.
///
/// The later read decides, and the time that a version was written at tells which that is: it was
/// there from then until it was read. So one that was missing after that was read before it was
/// missed, and one that was missing before that was read after it, whatever came first.
pub(super) fn is_late(
    held: Option<Timestamp>,
    now: Option<&Version>,
    gone: Option<Timestamp>,
) -> bool {
    let of = now.map_or(gone, |now| Some(now.updated));
    held.zip(of).is_some_and(|(held, of)| held > of)
}

impl Change {
    fn bytes(&self) -> usize {
        let fields = self.now.as_ref().map(|now| &now.fields);
        let size = document_size(&self.path, fields.unwrap_or(&Default::default()));
        usize::try_from(size).unwrap_or(usize::MAX)
    }

    /// Whether `row` holds the document as it was before.
    pub(super) fn is_after(&self, row: &DataRow) -> bool {
        match (&self.now, written(row)) {
            (Some(now), Some(held)) => held < now.updated,
            // What was written since is another document.
            (None, Some(held)) => !row.is_deleted() && self.gone.is_some_and(|gone| held <= gone),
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
    pub(super) fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// How many they are, and how many bytes.
    pub(super) fn size(&self) -> (usize, usize) {
        (self.all.len(), self.bytes)
    }

    pub(super) fn get(&self, spot: &Spot) -> Option<&Change> {
        self.all.get(spot)
    }

    pub(super) fn note(&mut self, spot: &Spot, change: Change) {
        if let Some(before) = self.all.get(spot) {
            let known = before.now.as_ref().map(|now| now.updated).max(before.gone);
            // It is said late: a later one is known.
            if is_late(known, change.now.as_deref(), change.gone) {
                return;
            }
        }
        self.bytes = self.bytes.saturating_add(change.bytes());
        if let Some(before) = self.all.insert(spot.clone(), change) {
            self.bytes = self.bytes.saturating_sub(before.bytes());
        }
    }

    /// The time that the pages after the first, which was read at `first`, are read at; none when
    /// they are read as it is now.
    pub(super) fn time_of_pages(&self, first: Option<&String>) -> Option<String> {
        first.filter(|_| !self.lost).cloned()
    }

    /// Whether a page that is still to come is read at an earlier time than now, or may be, when
    /// the first was read at `first`.
    pub(super) const fn are_kept(&self, first: Option<&String>) -> bool {
        first.is_some() && !self.lost
    }

    /// Lets go of those that no page needs any more, or of all when they are too many.
    pub(super) fn settle(&mut self, first: Option<&String>) {
        if !self.are_kept(first) || are_too_many(self.size()) {
            self.lost |= first.is_some();
            self.let_go();
        }
    }

    /// Lets go of all of them.
    fn let_go(&mut self) {
        self.all = HashMap::new();
        self.bytes = 0;
    }

    /// Lets go of all of them for others: what is read from here on is read as it is now.
    pub(super) fn make_room(&mut self) {
        self.lose();
        self.let_go();
    }

    /// One of them is not known: what is read from here on is read as it is now.
    pub(super) const fn lose(&mut self) {
        self.lost = true;
    }

    /// Those of the documents that `rows` are of, by their places. The rows are told apart by their
    /// ID first, without the path of each being made.
    pub(super) fn among<'a>(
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

    /// `row`, which a page brought of the document at `spot`, as a change since then left it, which
    /// `row_of` makes a row of; none when nothing changed it.
    pub(super) fn after(
        &self,
        spot: &Spot,
        row: &DataRow,
        row_of: impl FnOnce(&Version, &DocumentPath) -> DataRow,
    ) -> Option<DataRow> {
        let change = self.all.get(spot).filter(|change| change.is_after(row))?;
        Some(match &change.now {
            Some(now) => row_of(now, &change.path),
            None => deleted(row),
        })
    }

    /// The documents that are there and are not among `there`: those that a page read before they
    /// were created has nothing of.
    pub(super) fn created(
        &self,
        there: &HashSet<Spot>,
    ) -> impl Iterator<Item = (&Spot, &DocumentPath, &Version)> {
        let all = self.all.iter().filter(|(spot, _)| !there.contains(*spot));
        all.filter_map(|(spot, change)| Some((spot, &change.path, change.now.as_deref()?)))
    }
}

/// Whether so many documents of so many bytes are more than are remembered.
pub(super) const fn are_too_many((count, bytes): (usize, usize)) -> bool {
    count > REMEMBERED_CHANGES || bytes > REMEMBERED_CHANGE_BYTES
}

/// `row` of a document that was deleted: it shows what it was, and is a path without a document to
/// everything that would act on it.
pub(super) fn deleted(row: &DataRow) -> DataRow {
    DataRow {
        mark: Some(Mark::Deleted),
        ..DataRow::clone(row)
    }
}

/// Where the document `id` belongs among `rows`, the documents of a collection by their names; none
/// when it may come with the pages after them, of which there are `more`.
pub(super) fn place_among<'a>(
    rows: impl Iterator<Item = &'a DataRow>,
    id: &str,
    more: bool,
) -> Option<usize> {
    let mut count = 0_usize;
    for row in rows {
        if row.id.as_bytes() > id.as_bytes() {
            return Some(count);
        }
        count = count.saturating_add(1);
    }
    (!more).then_some(count)
}

/// Whether a page that was read at `read` was read after `time`: a document of then that it did not
/// bring is not there any more.
pub(super) fn was_read_after(read: Option<&String>, time: Timestamp) -> bool {
    let read = read.and_then(|it| Timestamp::parse_rfc3339(it).ok());
    read.is_some_and(|read| read >= time)
}
