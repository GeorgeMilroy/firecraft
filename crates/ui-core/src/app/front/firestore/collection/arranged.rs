//! Which columns the table shows, and in which order (UX-101).

use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::FieldPath;
use firecraft_model::firestore::query::is_document_name;

use super::super::columns::{Arrange, Arranging, arranged, is_arranged, pattern};
use super::loaded::Watched;
use super::{Collection, Column};
use crate::data_views::layout::{ColumnKey, ColumnLayout, is_below};
use crate::tokens::data::WATCHED_COLUMNS;

/// The layout of the columns, and what it makes of those that the loaded rows have.
#[derive(Default)]
pub(super) struct Arranged {
    /// What the user changed of the automatic one.
    layout: ColumnLayout,
    /// It for the columns that the loaded rows have, and those it knows besides.
    whole: ColumnLayout,
    /// The user arranged it, now or before. Otherwise it follows the loaded rows.
    kept: bool,
    /// The layout that the tab came with, for a pattern without one that is remembered.
    pub(super) own: Option<ColumnLayout>,
    /// The saved view that the tab shows; its columns are the tab's own then (UX-213).
    pub(super) applied: Option<Applied>,
    /// The tab was just opened, and the default view of its pattern goes first (UX-101).
    pub(super) fresh: bool,
    /// The pattern whose layout it is, and its version.
    pub(super) of: Option<(String, u64)>,
    shown: Arc<Vec<Column>>,
    /// Counts what changed here.
    changes: u64,
}

impl Arranged {
    /// Of a tab that is opened.
    pub(super) fn fresh() -> Self {
        Self {
            fresh: true,
            ..Self::default()
        }
    }
}

/// A saved view that a tab shows, of this pattern.
pub(super) struct Applied {
    pub name: Arc<str>,
    pub pattern: String,
}

impl Collection {
    /// The resource pattern whose layout the columns have.
    pub(in super::super) fn pattern(&self) -> String {
        pattern(self.spot.path().unwrap_or_default(), self.is_group())
    }

    /// Whether the layout of `pattern` in `version` is not the one that is shown.
    pub(in super::super) fn lacks_layout(&self, pattern: &str, version: u64) -> bool {
        if self.arranged.fresh {
            return false;
        }
        if let Some(applied) = &self.arranged.applied {
            // The rows are of another pattern now, which the view was not saved for.
            return applied.pattern != pattern;
        }
        self.arranged
            .of
            .as_ref()
            .is_none_or(|(of, at)| of != pattern || *at != version)
    }

    /// Shows the columns as the tab showed them before, until the remembered layout of their
    /// pattern is known. That one goes before it.
    pub(super) fn begin_layout(&mut self, layout: Option<ColumnLayout>) {
        self.arranged.kept = layout.is_some();
        self.arranged.layout = layout.clone().unwrap_or_default();
        self.arranged.own = layout;
        self.watch();
    }

    /// Has the columns made that the layout asks for beyond the fields at the top.
    fn watch(&mut self) {
        let watched = Watched::of(&self.arranged.layout);
        if let Some(coming) = &mut self.coming {
            coming.watch(&watched);
        }
        if self.shown.watch(&watched) && self.read {
            self.name_columns(false);
        }
    }

    /// The layout of the columns, when the user arranged them.
    pub(super) fn arranged_columns(&self) -> Option<ColumnLayout> {
        self.arranged.kept.then(|| self.arranged.layout.clone())
    }

    /// Shows the columns as `layout` says, or without one as the tab showed them before, or as
    /// nobody arranged them.
    pub(in super::super) fn take_layout(
        &mut self,
        pattern: String,
        version: u64,
        layout: Option<ColumnLayout>,
    ) {
        let layout = layout.or_else(|| self.arranged.own.clone());
        self.arranged.applied = None;
        self.arranged.of = Some((pattern, version));
        self.lay(layout);
    }

    /// Shows the columns as `layout` says, or as nobody arranged them.
    pub(in super::super) fn lay(&mut self, layout: Option<ColumnLayout>) {
        self.arranged.kept = layout.as_ref().is_some_and(is_arranged);
        self.arranged.layout = layout.unwrap_or_default();
        self.watch();
        self.arrange();
        // Rows do not stand in the order of a column that is not there any more.
        let watched = self.shown.watched();
        let lost = self.shown.sort.iter().any(|key| watched.lacks(&key.column));
        if lost {
            self.sort_loaded(None);
        }
    }

    /// The change that `how` is of this table; none when it changes nothing.
    pub(in super::super) fn arranged_as(&self, how: Arrange) -> Option<Arranging> {
        let how = match how {
            // Which column is beside it is known here only.
            Arrange::Step(key, left) => {
                let neighbour = self.neighbour(&key, left)?;
                Arrange::Place(key, neighbour, !left)
            }
            other => other,
        };
        let found: Vec<_> = self.columns.iter().map(|it| it.key.clone()).collect();
        let layout = arranged(&self.arranged.layout, &how, &found)?;
        Some(Arranging { how, found, layout })
    }

    /// The column drawn beside `key` that it can change places with: one that is pinned as it is.
    #[must_use]
    pub fn neighbour(&self, key: &ColumnKey, left: bool) -> Option<ColumnKey> {
        let shown = &self.arranged.shown;
        let at = shown.iter().position(|column| column.key == *key)?;
        let beside = if left {
            at.checked_sub(1)
        } else {
            at.checked_add(1)
        };
        let beside = &shown.get(beside?)?.key;
        (self.is_pinned(beside) == self.is_pinned(key)).then(|| beside.clone())
    }

    /// Lays out the columns the loaded rows have. New ones come last (FS-022).
    pub(super) fn arrange(&mut self) {
        let Self {
            arranged, columns, ..
        } = self;
        arranged.whole = arranged
            .layout
            .over(columns.iter().map(|column| &column.key));
        let by_key: std::collections::HashMap<_, _> =
            columns.iter().map(|column| (&column.key, column)).collect();
        let layout = arranged.whole.columns.iter();
        let (pinned, others): (Vec<_>, Vec<_>) = layout
            .filter(|column| !column.hidden)
            .filter_map(|column| Some((column.pinned, *by_key.get(&column.key)?)))
            .filter(|(_, column)| column.itself)
            .partition(|(pinned, _)| *pinned);
        let shown = pinned.into_iter().chain(others);
        arranged.shown = Arc::new(shown.map(|(_, column)| column.clone()).collect());
        arranged.changes = arranged.changes.wrapping_add(1);
    }

    /// The columns the table shows, as it shows them: the pinned ones first.
    #[must_use]
    pub const fn shown_columns(&self) -> &Arc<Vec<Column>> {
        &self.arranged.shown
    }

    /// Every column the loaded rows have, in the order of the layout.
    #[must_use]
    pub fn all_columns(&self) -> Vec<&Column> {
        let by_key: std::collections::HashMap<_, _> =
            (self.columns.iter().map(|column| (&column.key, column))).collect();
        let layout = self.arranged.whole.columns.iter();
        let (pinned, others): (Vec<_>, Vec<_>) = layout
            .filter_map(|column| Some((column.pinned, *by_key.get(&column.key)?)))
            .partition(|(pinned, _)| *pinned);
        let all = pinned.into_iter().chain(others);
        all.map(|(_, column)| column).collect()
    }

    /// How many columns of the loaded rows are hidden.
    #[must_use]
    pub fn hidden_columns(&self) -> usize {
        let columns = self.columns.iter();
        columns.filter(|column| self.is_hidden(&column.key)).count()
    }

    /// Whether the map column `key` has a column for each of its fields (UX-106).
    #[must_use]
    pub fn is_split(&self, key: &ColumnKey) -> bool {
        let column = self.arranged.whole.get(key);
        column.is_some_and(|column| column.split)
    }

    /// Whether a map column is split.
    #[must_use]
    pub fn is_any_split(&self) -> bool {
        self.arranged.whole.columns.iter().any(|it| it.split)
    }

    /// The map column that is split around `key`, the nearest one.
    #[must_use]
    pub fn split_around(&self, key: &ColumnKey) -> Option<FieldPath> {
        let path = key.field()?;
        let columns = self.arranged.whole.columns.iter().filter(|it| it.split);
        let around = columns.filter_map(|column| column.key.field());
        let around = around.filter(|it| is_below(path, it));
        around.max_by_key(|it| it.segments().len()).cloned()
    }

    /// Whether the column `key` is there because the user asked for it by its path (UX-200).
    #[must_use]
    pub fn is_added(&self, key: &ColumnKey) -> bool {
        let column = self.arranged.whole.get(key);
        column.is_some_and(|column| column.added)
    }

    /// Whether the table shows the column `key` itself: a map that is split is shown beside its
    /// fields only while a row holds something else there.
    #[must_use]
    pub fn is_shown(&self, key: &ColumnKey) -> bool {
        self.arranged.shown.iter().any(|column| column.key == *key)
    }

    /// Why the column `key` has no column for each of its fields.
    #[must_use]
    pub fn why_not_split(&self, key: &ColumnKey) -> Option<String> {
        let path = key.field();
        if !path.is_some_and(|path| self.shown.tally.has_map(path)) {
            return Some(tr!("No loaded document holds a map there."));
        }
        self.shown.watched().is_full(true).then(|| {
            tr!(
                "No more than {number} columns can be split.",
                number = WATCHED_COLUMNS.to_string()
            )
        })
    }

    /// Why the column `key`, which was added, cannot be taken away again.
    #[must_use]
    pub fn why_not_removed(&self, key: &ColumnKey) -> Option<String> {
        let brought = key.field().is_some_and(|it| self.shown.tally.brings(it));
        brought.then(|| tr!("Loaded documents bring this column. Hide it instead."))
    }

    /// Why no column is added for `path`, when it cannot be: what it asks for is there, or there
    /// are enough.
    #[must_use]
    pub fn why_not_added(&self, path: &FieldPath) -> Option<String> {
        if is_document_name(path) {
            return Some(tr!("The document ID has a column of its own."));
        }
        let key = ColumnKey::Field(path.clone());
        if self.is_shown(&key) {
            return Some(tr!("The table shows this column already."));
        }
        if self.is_split(&key) && !self.is_hidden(&key) {
            return Some(tr!(
                "This map is split: the table shows a column for each of its fields."
            ));
        }
        self.shown.watched().is_full(false).then(|| {
            tr!(
                "No more than {number} columns can be added.",
                number = WATCHED_COLUMNS.to_string()
            )
        })
    }

    #[must_use]
    pub fn is_hidden(&self, key: &ColumnKey) -> bool {
        let column = self.arranged.whole.get(key);
        column.is_some_and(|column| column.hidden)
    }

    #[must_use]
    pub fn is_pinned(&self, key: &ColumnKey) -> bool {
        let column = self.arranged.whole.get(key);
        column.is_some_and(|column| column.pinned)
    }

    /// The width the user gave the column, in points.
    #[must_use]
    pub fn width_of(&self, key: &ColumnKey) -> Option<f32> {
        self.arranged.whole.get(key)?.width
    }

    /// Whether the user arranged the columns.
    #[must_use]
    pub const fn is_arranged(&self) -> bool {
        self.arranged.kept
    }

    /// Counts the changes of the columns that are shown.
    #[must_use]
    pub const fn arrangement(&self) -> u64 {
        self.arranged.changes
    }
}
