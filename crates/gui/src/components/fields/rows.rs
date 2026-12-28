//! The rows of the fields while they are edited, kept from frame to frame: which there are, where
//! each one is, and what of a value takes a walk through all that it holds. A change of the
//! values, of what is folded or of whether anything can be typed makes them anew, and a frame
//! looks only at those in view.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use firecraft_model::firestore::Kind;
use firecraft_ui_core::app::front::firestore::drafts::Drafts;
use firecraft_ui_core::data_views::editor_ops::holds_read_only;
use firecraft_ui_core::data_views::editors::Draft;
use firecraft_ui_core::data_views::list::touch;

use super::super::inview::Heights;

/// A row, by the place of what it is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Row {
    /// A value with its name.
    Value(Vec<usize>),
    /// The change of its type that is looked at.
    Change(Vec<usize>),
    /// What adds a value to the array or map there, or a field to the document.
    Add(Vec<usize>),
}

impl Row {
    /// What the rows are in the order of: a value, the change of its type, what it holds, and what
    /// adds to it.
    fn order(&self) -> impl Iterator<Item = (u8, usize)> {
        let (at, last) = match self {
            Self::Value(at) => (at, None),
            Self::Change(at) => (at, Some((0, 0))),
            Self::Add(at) => (at, Some((2, 0))),
        };
        at.iter().map(|index| (1, *index)).chain(last)
    }

    fn compare(&self, other: &Self) -> Ordering {
        self.order().cmp(other.order())
    }
}

/// The places of the values that are folded.
#[derive(Default)]
pub(super) struct Folds {
    at: HashSet<Vec<usize>>,
    /// Counts the changes.
    changes: u64,
}

impl Folds {
    pub(super) fn contains(&self, at: &[usize]) -> bool {
        self.at.contains(at)
    }

    pub(super) fn unfold(&mut self, at: &[usize]) {
        if self.at.remove(at) {
            self.changes = self.changes.wrapping_add(1);
        }
    }

    pub(super) fn turn(&mut self, at: &[usize]) {
        if !self.at.remove(at) {
            self.at.insert(at.to_vec());
        }
        self.changes = self.changes.wrapping_add(1);
    }

    /// The places below `parent` are those of other values now.
    pub(super) fn forget_below(&mut self, parent: &[usize]) {
        self.at.retain(|at| !at.starts_with(parent));
        self.changes = self.changes.wrapping_add(1);
    }

    pub(super) fn clear(&mut self) {
        self.forget_below(&[]);
    }
}

/// Up to how many rows a build with debug assertions compares those that are kept with new ones.
const COMPARED: usize = 500;

/// The rows as they are now.
pub(super) struct Rows {
    /// The shape of the drafts, the changes of the folds, and whether nothing can be typed.
    of: (u64, u64, bool),
    all: Vec<Row>,
    pub(super) heights: Heights,
    /// Those that the last frame built, of which the heights are taken over with the next one.
    pub(super) built: Vec<usize>,
}

impl Rows {
    /// Whether these are the rows of `drafts` with these `folds`, of which nothing changed.
    pub(super) fn are_of(&self, drafts: &Drafts, folds: &Folds, closed: bool) -> bool {
        let same = self.of == (drafts.shape(), folds.changes, closed);
        // Nothing changed the rows without a change of what they are kept by.
        debug_assert!(
            !same || self.all.len() > COMPARED || self.all == rows(drafts, folds, closed)
        );
        same
    }

    pub(super) fn new(
        drafts: &Drafts,
        folds: &Folds,
        closed: bool,
        height: impl Fn(&Row) -> Option<f32>,
    ) -> Self {
        let all = rows(drafts, folds, closed);
        touch(all.len());
        Self {
            of: (drafts.shape(), folds.changes, closed),
            heights: Heights::new(all.iter().map(height)),
            all,
            built: Vec::new(),
        }
    }

    /// Takes over how high the rows that were built are now, and that none is built yet for the
    /// next frame.
    pub(super) fn measure(&mut self, height: impl Fn(&Row) -> Option<f32>) {
        for at in std::mem::take(&mut self.built) {
            if let Some(high) = self.all.get(at).and_then(&height) {
                self.heights.set(at, high);
            }
        }
    }

    pub(super) const fn len(&self) -> usize {
        self.all.len()
    }

    pub(super) fn get(&self, at: usize) -> Option<&Row> {
        self.all.get(at)
    }

    pub(super) fn place_of(&self, row: &Row) -> Option<usize> {
        self.all.binary_search_by(|other| other.compare(row)).ok()
    }
}

/// Every row of `drafts`, in order.
fn rows(drafts: &Drafts, folds: &Folds, closed: bool) -> Vec<Row> {
    let changing = drafts.changing().map(|changing| changing.at.as_slice());
    let mut rows = Vec::new();
    for (index, entry) in drafts.entries().iter().enumerate() {
        walk(&entry.draft, vec![index], folds, changing, &mut rows);
    }
    rows.push(Row::Add(Vec::new()));
    if closed {
        rows.retain(|row| matches!(row, Row::Value(_)));
    }
    rows
}

fn walk(
    draft: &Draft,
    at: Vec<usize>,
    folds: &Folds,
    changing: Option<&[usize]>,
    rows: &mut Vec<Row>,
) {
    rows.push(Row::Value(at.clone()));
    if changing == Some(at.as_slice()) {
        rows.push(Row::Change(at.clone()));
    }
    let children: Vec<&Draft> = match draft {
        Draft::Map(children) => children.iter().map(|child| &child.draft).collect(),
        Draft::Array(items) => items.iter().collect(),
        _ => return,
    };
    if folds.contains(&at) {
        return;
    }
    for (index, child) in children.into_iter().enumerate() {
        let mut below = at.clone();
        below.push(index);
        walk(child, below, folds, changing, rows);
    }
    rows.push(Row::Add(at));
}

/// What a change of type makes of a value.
#[derive(Clone)]
pub(super) struct Converted {
    pub kind: Kind,
    /// What the value is, and what it would be, in words.
    pub was: String,
    pub becomes: String,
    pub loses: bool,
}

/// What is known of the values as they are now, of each since a frame asked for it first: it
/// takes a look at all that the value holds, or at all fields beside it.
#[derive(Default)]
pub(super) struct Known {
    /// The shape and the changes of the drafts that it was found in.
    of: Cell<(u64, u64)>,
    fixed: RefCell<HashMap<Vec<usize>, bool>>,
    readable: RefCell<HashMap<Vec<usize>, bool>>,
    /// Which fields of a map have the name of another one.
    namesakes: RefCell<HashMap<Vec<usize>, HashSet<usize>>>,
    said: RefCell<HashMap<Vec<usize>, String>>,
    converted: RefCell<HashMap<Vec<usize>, Option<Converted>>>,
}

impl Known {
    /// Forgets what is not of `drafts` as they are now.
    fn keep(&self, drafts: &Drafts) {
        let now = (drafts.shape(), drafts.changes());
        if self.of.replace(now) != now {
            self.fixed.borrow_mut().clear();
            self.readable.borrow_mut().clear();
            self.namesakes.borrow_mut().clear();
            self.said.borrow_mut().clear();
            self.converted.borrow_mut().clear();
        }
    }

    /// Whether `draft`, at `at`, is or holds a value that is not edited.
    pub(super) fn is_fixed(&self, drafts: &Drafts, at: &[usize], draft: &Draft) -> bool {
        match draft {
            Draft::Map(_) | Draft::Array(_) => {
                self.keep(drafts);
                once(&self.fixed, at, || holds_read_only(draft))
            }
            _ => holds_read_only(draft),
        }
    }

    /// Whether `draft`, at `at`, reads back as a value.
    pub(super) fn is_readable(&self, drafts: &Drafts, at: &[usize], draft: &Draft) -> bool {
        self.keep(drafts);
        once(&self.readable, at, || {
            draft.value(drafts.this(), drafts.edition()).is_ok()
        })
    }

    /// Whether another field of the same map has the name of the one at `at`.
    pub(super) fn has_namesake(&self, drafts: &Drafts, at: &[usize]) -> bool {
        self.keep(drafts);
        let Some((last, parent)) = at.split_last() else {
            return false;
        };
        let mut known = self.namesakes.borrow_mut();
        if !known.contains_key(parent) {
            known.insert(parent.to_vec(), drafts.namesakes(parent));
        }
        known.get(parent).is_some_and(|all| all.contains(last))
    }

    /// The words for the `value` at `at` that is not edited.
    pub(super) fn said(
        &self,
        drafts: &Drafts,
        at: &[usize],
        say: impl FnOnce() -> String,
    ) -> String {
        self.keep(drafts);
        once(&self.said, at, say)
    }

    /// What the change of type that is looked at makes of the value at `at`.
    pub(super) fn converted(
        &self,
        drafts: &Drafts,
        at: &[usize],
        convert: impl FnOnce() -> Option<Converted>,
    ) -> Option<Converted> {
        self.keep(drafts);
        once(&self.converted, at, convert)
    }
}

/// What `known` holds for `at`, which `find` finds the first time.
fn once<T: Clone>(
    known: &RefCell<HashMap<Vec<usize>, T>>,
    at: &[usize],
    find: impl FnOnce() -> T,
) -> T {
    if let Some(found) = known.borrow().get(at) {
        return found.clone();
    }
    let found = find();
    known.borrow_mut().insert(at.to_vec(), found.clone());
    found
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition, Kind, Map, Value};
    use firecraft_testkit::covers;
    use firecraft_testkit::property::config;
    use firecraft_testkit::property::proptest::prelude::*;
    use firecraft_ui_core::app::front::firestore::drafts::Drafts;
    use firecraft_ui_core::data_views::editor_ops::{Changing, Op, holds_read_only};
    use firecraft_ui_core::data_views::editors::{Draft, Entry};

    use super::{Folds, Known, Row, Rows, rows};

    /// A map with fields of every kind that matters here: held values, empty ones, one that is
    /// not edited, and one that does not read back once its text is changed.
    fn fields(level: usize) -> Map {
        let mut map = Map::new();
        map.insert("a".to_owned(), Value::Integer(1));
        map.insert("b".to_owned(), Value::Array(vec![Value::Null; 3]));
        map.insert("empty".to_owned(), Value::Map(Map::new()));
        if level < 2 {
            map.insert("m".to_owned(), Value::Map(fields(level.saturating_add(1))));
        } else {
            map.insert("v".to_owned(), Value::Vector(vec![1.0, 2.0]));
        }
        map
    }

    fn drafts() -> Drafts {
        let this = DatabaseName::new("demo-project", "(default)").expect("a name");
        let path = DocumentPath::from_text("users/ada").expect("a path");
        Drafts::of(fields(0), path, this, Edition::Standard)
    }

    /// The draft at `at`, and whether a field beside it has its name, looked up without what is
    /// kept.
    fn found<'a>(entries: &'a [Entry], at: &[usize]) -> Option<(&'a Draft, bool)> {
        let (first, rest) = at.split_first()?;
        let entry = entries.get(*first)?;
        let same = entries.iter().filter(|other| other.name == entry.name);
        let mut found = (&entry.draft, same.count() > 1);
        for (depth, index) in rest.iter().enumerate() {
            found = match found.0 {
                Draft::Map(children) => {
                    return self::found(children, rest.get(depth..)?)
                        .filter(|_| children.get(*index).is_some());
                }
                Draft::Array(items) => (items.get(*index)?, false),
                _ => return None,
            };
        }
        Some(found)
    }

    /// Does the `deed` to the row at a share of all rows, as the buttons and the fields do.
    fn act(drafts: &mut Drafts, folds: &mut Folds, row: &Row, deed: u8, text: &str) {
        let (Row::Value(at) | Row::Change(at) | Row::Add(at)) = row;
        let at = at.clone();
        let parent = at.split_last().map_or(&[][..], |(_, parent)| parent);
        match deed {
            0 | 1 => folds.turn(&at),
            2 => {
                folds.forget_below(parent);
                drafts.change(Op::Remove(at));
            }
            3 => {
                folds.forget_below(parent);
                drafts.change(Op::Move(at, true));
            }
            4 => {
                folds.forget_below(parent);
                drafts.change(Op::Insert(at, Kind::Map));
            }
            5 => drafts.change(Op::Add(at, Kind::Array)),
            6 => {
                let kind = Some(Kind::String);
                let changing = Changing {
                    at,
                    kind,
                    loss_confirmed: false,
                };
                drafts.change(Op::Changing(Some(changing)));
            }
            7 => drafts.set_name(&at, text.to_owned()),
            8 => {
                folds.forget_below(&at);
                drafts.change(Op::Replace(at, Draft::String(text.to_owned())));
            }
            9 => {
                let is_integer = found(drafts.entries(), &at)
                    .is_some_and(|(draft, _)| matches!(draft, Draft::Integer(_)));
                if is_integer {
                    drafts.set_draft(&at, Draft::Integer(text.to_owned()));
                }
            }
            _ => folds.unfold(&at),
        }
    }

    proptest! {
        #![proptest_config(config(128))]

        // After each step of an edit, the rows that are kept are those of the drafts, each is
        // found where it is, and what is kept of a value is what a look at it says.
        #[test]
        fn what_is_kept_of_the_rows_is_what_they_are(
            steps in prop::collection::vec(
                (0_usize..1_000, 0_u8..11, "[ab1]{0,2}", prop::bool::weighted(0.1)),
                1..25,
            )
        ) {
            covers!(P: "FS-084");
            let (mut drafts, mut folds) = (drafts(), Folds::default());
            let known = Known::default();
            let mut kept = Rows::new(&drafts, &folds, false, |_| None);
            for (share, deed, text, closed) in steps {
                let count = kept.len().max(1);
                if let Some(row) = kept.get(share.rem_euclid(count)).cloned() {
                    act(&mut drafts, &mut folds, &row, deed, &text);
                }
                if !kept.are_of(&drafts, &folds, closed) {
                    kept = Rows::new(&drafts, &folds, closed, |_| None);
                }
                let all = rows(&drafts, &folds, closed);
                prop_assert_eq!(&kept.all, &all);
                let one_of_each: HashSet<&Row> = all.iter().collect();
                prop_assert_eq!(one_of_each.len(), all.len());
                for (at, row) in all.iter().enumerate() {
                    prop_assert_eq!(kept.place_of(row), Some(at));
                    let Row::Value(at) = row else { continue };
                    let Some((draft, has_namesake)) = found(drafts.entries(), at) else {
                        return Err(TestCaseError::fail("a row without a value"));
                    };
                    prop_assert_eq!(known.has_namesake(&drafts, at), has_namesake);
                    prop_assert_eq!(known.is_fixed(&drafts, at, draft), holds_read_only(draft));
                    let is_readable = draft.value(drafts.this(), drafts.edition()).is_ok();
                    prop_assert_eq!(known.is_readable(&drafts, at, draft), is_readable);
                }
            }
        }
    }
}
