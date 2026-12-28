//! What FireCraft changed since the first page of a result was read (FS-205).
//!
//! The pages of a query are read as it was when the first was (FS-011), so a page that comes later,
//! or again (FS-044), holds what a change since then made otherwise. The changes are remembered for
//! that, by each collection and by each target of a query on several. When they become too many,
//! for a collection or for all targets together, the pages that follow are read at the current time
//! instead.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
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

/// What is known of a document where it is shown or remembered.
#[derive(Clone, Copy, Default)]
pub(super) struct Known {
    /// When the version that is held was written.
    pub written: Option<Timestamp>,
    /// When there was none last.
    pub gone: Option<Timestamp>,
}

impl Known {
    pub(super) fn of(row: Option<&DataRow>) -> Self {
        Self {
            written: row.and_then(written),
            gone: row.and_then(|row| row.gone),
        }
    }

    /// What is known with `other` of the same document.
    pub(super) fn and(self, other: Self) -> Self {
        Self {
            written: self.written.max(other.written),
            gone: self.gone.max(other.gone),
        }
    }
}

/// Whether a change says less than what is `known`: one that was read before what changed the
/// document last or before it was missed, or a document that was not there at `gone`, before the
/// version that is held was written.
///
/// The later read decides, and the time that a version was written at tells which that is: it was
/// there from then until it was read. So one that was missing after that was read before it was
/// missed, and one that was missing before that was read after it, whatever came first.
pub(super) fn is_late(known: Known, now: Option<&Version>, gone: Option<Timestamp>) -> bool {
    match now {
        Some(now) => {
            let written = Some(now.updated);
            known.written > written || known.gone >= written
        }
        None => gone.is_some() && known.written.max(known.gone) > gone,
    }
}

/// When documents that are not shown were found not to be there: a version from before that, which
/// is told late, brings none of them.
#[derive(Clone)]
pub(super) struct Missed<K>(HashMap<K, Timestamp>);

impl<K> Default for Missed<K> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Eq + Hash + Clone> Missed<K> {
    pub(super) fn known<Q>(&self, document: &Q) -> Known
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        Known {
            written: None,
            gone: self.0.get(document).copied(),
        }
    }

    /// The document was not there at `gone`. Of too many the one that was missed first is let go.
    pub(super) fn note(&mut self, document: K, gone: Option<Timestamp>) {
        let Some(gone) = gone else {
            return;
        };
        let last = self.0.entry(document).or_insert(gone);
        *last = gone.max(*last);
        if self.0.len() > REMEMBERED_CHANGES {
            let first = self.0.iter().min_by_key(|(_, gone)| **gone);
            if let Some(first) = first.map(|(document, _)| document.clone()) {
                self.0.remove(&first);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}

impl Change {
    fn bytes(&self) -> usize {
        let fields = self.now.as_ref().map(|now| &now.fields);
        let size = document_size(&self.path, fields.unwrap_or(&Default::default()));
        usize::try_from(size).unwrap_or(usize::MAX)
    }

    fn known(&self) -> Known {
        Known {
            written: self.now.as_ref().map(|now| now.updated),
            gone: self.gone,
        }
    }

    /// Whether `row` holds the document as it was before.
    pub(super) fn is_after(&self, row: &DataRow) -> bool {
        match (&self.now, written(row)) {
            (Some(now), Some(held)) => Some(held).max(row.gone) < Some(now.updated),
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

    /// What is remembered of the document at `spot`.
    pub(super) fn known(&self, spot: &Spot) -> Known {
        self.all.get(spot).map(Change::known).unwrap_or_default()
    }

    pub(super) fn note(&mut self, spot: &Spot, change: Change) {
        if let Some(before) = self.all.get(spot) {
            // It is said late: a later one is known.
            if is_late(before.known(), change.now.as_deref(), change.gone) {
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
            None => deleted(row, change.gone),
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
/// everything that would act on it. It was not there at `gone`, as far as that is known.
pub(super) fn deleted(row: &DataRow, gone: Option<Timestamp>) -> DataRow {
    DataRow {
        mark: Some(Mark::Deleted),
        gone: gone.max(row.gone),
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

#[cfg(test)]
mod tests {
    use firecraft_model::firestore::{Map, Value};
    use firecraft_testkit::covers;

    use super::*;
    use crate::data_views::rows::MetaValue;

    #[test]
    fn no_more_documents_are_known_to_be_missed_than_are_remembered() {
        covers!("FS-205");
        let time = |seconds: usize| Timestamp::new(i64::try_from(seconds).unwrap(), 0).unwrap();
        let mut missed = Missed::<usize>::default();
        for at in 0..REMEMBERED_CHANGES + 5 {
            missed.note(at, Some(time(at.saturating_add(1))));
        }
        missed.note(7, None);
        assert_eq!(missed.len(), REMEMBERED_CHANGES);
        // Those that were missed first went.
        assert!(missed.known(&4).gone.is_none() && missed.known(&5).gone.is_some());
        // An earlier time than that which is known says nothing.
        missed.note(9, Some(time(1)));
        assert_eq!(missed.known(&9).gone, Some(time(10)));
    }

    #[test]
    fn a_change_from_before_a_document_was_missed_does_not_bring_it_back() {
        covers!("FS-205");
        let at = |seconds| Timestamp::new(seconds, 0).unwrap();
        let row = |gone: Option<Timestamp>| DataRow {
            id: "ada".into(),
            fields: Map::default(),
            metadata: vec![None, Some(MetaValue::Value(Value::Timestamp(at(10))))],
            mark: gone.map(|_| Mark::Deleted),
            gone,
        };
        let change = Change {
            path: DocumentPath::from_text("users/ada").unwrap(),
            now: Some(Arc::new(Version {
                fields: Map::default(),
                created: None,
                updated: at(20),
            })),
            gone: None,
        };
        assert!(change.is_after(&row(None)));
        assert!(change.is_after(&row(Some(at(15)))));
        assert!(!change.is_after(&row(Some(at(25)))));
    }
}
