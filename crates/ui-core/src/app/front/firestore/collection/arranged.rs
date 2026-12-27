//! Which columns a table shows, and in which order (UX-101): the same for the table of a
//! collection and for that of a query on several targets.

use std::collections::HashMap;
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::FieldPath;
use firecraft_model::firestore::query::is_document_name;

use super::super::columns::{
    Arrange, Arranging, arranged, has_arranged_columns, is_arranged, pattern,
};
use super::super::rows::metadata;
use super::loaded::{Tally, Watched};
use super::{Collection, Column};
use crate::data_views::layout::{ColumnKey, ColumnLayout, is_below};
use crate::data_views::previews::RecordPreview;
use crate::data_views::rows::title_of;
use crate::tokens::data::WATCHED_COLUMNS;

/// The layout of the columns, and what it makes of those that the loaded rows have.
#[derive(Default)]
pub(in super::super) struct Arranged {
    /// What the user changed of the automatic one.
    layout: ColumnLayout,
    /// It for the columns that the loaded rows have, and those it knows besides.
    whole: ColumnLayout,
    /// The user arranged it, now or before. Otherwise it follows the loaded rows.
    kept: bool,
    /// The layout that the tab came with, for a pattern without one that is remembered.
    own: Option<ColumnLayout>,
    /// The saved view that the tab shows; its columns are the tab's own then (UX-213).
    applied: Option<Applied>,
    /// The tab was just opened, and the default view of its pattern goes first (UX-101).
    fresh: bool,
    /// The pattern whose layout it is, and its version.
    of: Option<(String, u64)>,
    shown: Arc<Vec<Column>>,
    /// Counts what changed here.
    changes: u64,
}

impl Arranged {
    /// Of a tab that is opened.
    pub(in super::super) fn fresh() -> Self {
        Self {
            fresh: true,
            ..Self::default()
        }
    }

    /// The columns are as the tab showed them before, until the remembered layout of their
    /// pattern is known. That one goes before it.
    pub(in super::super) fn begin(&mut self, layout: Option<ColumnLayout>) {
        self.kept = layout.is_some();
        self.layout = layout.clone().unwrap_or_default();
        self.own = layout;
    }

    /// The same for another tab, or for when this one is read again: the default view is for what
    /// is opened.
    pub(in super::super) fn copied(&self) -> Self {
        let mut copy = Self {
            applied: self.applied.clone(),
            ..Self::default()
        };
        copy.begin(self.layout());
        copy
    }

    /// The layout, when the user arranged the columns.
    pub(in super::super) fn layout(&self) -> Option<ColumnLayout> {
        self.kept.then(|| self.layout.clone())
    }

    /// The columns that the layout asks for beyond the fields at the top.
    pub(in super::super) fn watched(&self) -> Watched {
        Watched::of(&self.layout)
    }

    /// The columns are the tab's own from now on, without a layout before them.
    pub(in super::super) fn forget_own(&mut self) {
        self.own = None;
    }

    /// The columns are as `layout` says, or as nobody arranged them.
    pub(in super::super) fn set(&mut self, layout: Option<ColumnLayout>) {
        self.kept = layout.as_ref().is_some_and(is_arranged);
        self.layout = layout.unwrap_or_default();
    }

    /// Lays out `columns`, those that the loaded rows have. New ones come last (FS-022).
    pub(in super::super) fn arrange(&mut self, columns: &[Column]) {
        self.whole = self.layout.over(columns.iter().map(|column| &column.key));
        let by_key: HashMap<_, _> = columns.iter().map(|column| (&column.key, column)).collect();
        let layout = self.whole.columns.iter();
        let (pinned, others): (Vec<_>, Vec<_>) = layout
            .filter(|column| !column.hidden)
            .filter_map(|column| Some((column.pinned, *by_key.get(&column.key)?)))
            .filter(|(_, column)| column.itself)
            .partition(|(pinned, _)| *pinned);
        let shown = pinned.into_iter().chain(others);
        self.shown = Arc::new(shown.map(|(_, column)| column.clone()).collect());
        self.changes = self.changes.wrapping_add(1);
    }
}

/// A saved view that a tab shows, of this pattern.
#[derive(Clone)]
pub(in super::super) struct Applied {
    pub name: Arc<str>,
    pub pattern: String,
}

/// How the identifiers of the rows are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Ids {
    /// By the ID alone: they are of one collection.
    Short,
    /// By the path: they are of every collection with an ID (FS-046).
    Paths,
    /// Those of one target are one, and those of another the other.
    Either,
}

/// The columns of a table, and what the user made of them.
#[derive(Clone, Copy)]
pub struct Laid<'a> {
    columns: &'a [Column],
    arranged: &'a Arranged,
    tally: &'a Tally,
    ids: Ids,
    /// The layout is not remembered for the pattern: it is the tab's alone.
    own: bool,
}

/// How many: the names of the columns are the project's data (SEC-091).
impl std::fmt::Debug for Laid<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(crate::wire!("laid"))
            .field(&self.columns.len())
            .finish()
    }
}

/// What has a table whose columns the user arranges.
pub(in super::super) trait Arranges {
    /// The resource pattern whose layout the columns have; none for rows of several patterns.
    fn pattern(&self) -> Option<String>;

    fn laid(&self) -> Laid<'_>;

    fn arranged(&mut self) -> &mut Arranged;

    /// Shows the columns as `layout` says, or as nobody arranged them.
    fn lay(&mut self, layout: Option<ColumnLayout>);

    /// Whether the layout of `pattern` in `version` is not the one that is shown.
    fn lacks_layout(&self, pattern: &str, version: u64) -> bool {
        let arranged = self.laid().arranged;
        if arranged.fresh {
            return false;
        }
        if let Some(applied) = &arranged.applied {
            // The rows are of another pattern now, which the view was not saved for.
            return applied.pattern != pattern;
        }
        arranged
            .of
            .as_ref()
            .is_none_or(|(of, at)| of != pattern || *at != version)
    }

    /// Shows the columns as `layout` says, or without one as the tab showed them before, or as
    /// nobody arranged them.
    fn take_layout(&mut self, pattern: String, version: u64, layout: Option<ColumnLayout>) {
        let arranged = self.arranged();
        let layout = layout.or_else(|| arranged.own.clone());
        arranged.applied = None;
        arranged.of = Some((pattern, version));
        self.lay(layout);
    }

    /// Whether the default view of its pattern may still be applied: the tab was opened, and it
    /// is not known yet which one that is.
    fn is_fresh(&self) -> bool {
        self.laid().arranged.fresh
    }

    fn be_settled(&mut self) {
        self.arranged().fresh = false;
    }

    /// The tab shows what is saved under `name` by now.
    fn be_view(&mut self, name: &str) {
        let Some(pattern) = self.pattern() else {
            return;
        };
        let name = Arc::from(name);
        let arranged = self.arranged();
        arranged.applied = Some(Applied { name, pattern });
        arranged.fresh = false;
    }

    /// The tab shows no saved view: the layout of its pattern is taken over next.
    fn be_no_view(&mut self) {
        let arranged = self.arranged();
        arranged.applied = None;
        arranged.of = None;
        arranged.fresh = false;
    }
}

impl Arranges for Collection {
    fn pattern(&self) -> Option<String> {
        let path = self.spot.path().unwrap_or_default();
        Some(pattern(path, self.is_group()))
    }

    fn laid(&self) -> Laid<'_> {
        let ids = if self.is_group() {
            Ids::Paths
        } else {
            Ids::Short
        };
        Laid::new(&self.columns, &self.arranged, &self.shown.tally, ids, false)
    }

    fn arranged(&mut self) -> &mut Arranged {
        &mut self.arranged
    }

    fn lay(&mut self, layout: Option<ColumnLayout>) {
        self.arranged.set(layout);
        self.watch();
        self.arranged.arrange(&self.columns);
        // Rows do not stand in the order of a column that is not there any more.
        let watched = self.shown.watched();
        let mut sort = self.shown.sort.clone();
        sort.retain(|key| !watched.lacks(&key.column));
        if sort.len() < self.shown.sort.len() {
            self.sort_by(sort);
        }
    }
}

impl Collection {
    /// The columns of its table, as the user arranged them.
    #[must_use]
    pub fn laid(&self) -> Laid<'_> {
        Arranges::laid(self)
    }

    /// Begins with `layout` ([`Arranged::begin`]).
    pub(super) fn begin_layout(&mut self, layout: Option<ColumnLayout>) {
        self.arranged.begin(layout);
        self.watch();
    }

    /// Has the columns made that the layout asks for beyond the fields at the top.
    fn watch(&mut self) {
        let watched = self.arranged.watched();
        if let Some(coming) = &mut self.coming {
            coming.watch(&watched);
        }
        if self.shown.watch(&watched) && self.read {
            self.name_columns(false);
        }
    }
}

impl<'a> Laid<'a> {
    pub(in super::super) const fn new(
        columns: &'a [Column],
        arranged: &'a Arranged,
        tally: &'a Tally,
        ids: Ids,
        own: bool,
    ) -> Self {
        Self {
            columns,
            arranged,
            tally,
            ids,
            own,
        }
    }

    /// The columns the loaded rows have.
    #[must_use]
    pub const fn columns(self) -> &'a [Column] {
        self.columns
    }

    /// What the header says of `column`.
    #[must_use]
    pub fn label(self, column: &Column) -> String {
        match (&column.key, self.ids) {
            (ColumnKey::Id, Ids::Short) => tr!("ID"),
            (ColumnKey::Id, Ids::Paths) => tr!("Path"),
            (ColumnKey::Id, Ids::Either) => tr!("ID or path"),
            (ColumnKey::Metadata(_), _) => title_of(&column.key, &metadata()),
            _ => column.name(),
        }
    }

    /// The name of the saved view that the tab was opened with or saved as.
    #[must_use]
    pub fn saved_view(self) -> Option<&'a str> {
        self.arranged.applied.as_ref().map(|it| &*it.name)
    }

    /// Whether a change of the columns is remembered for their resource pattern, or is the tab's
    /// alone: that of a saved view, or of rows of several patterns.
    #[must_use]
    pub const fn is_own(self) -> bool {
        self.own || self.arranged.applied.is_some()
    }

    /// Whether the rows are of several resource patterns, which share no layout.
    #[must_use]
    pub const fn is_of_several(self) -> bool {
        self.own
    }

    /// How many fields the loaded documents have that no column shows, since there are columns
    /// enough.
    #[must_use]
    pub fn not_shown(self) -> usize {
        self.tally.not_shown()
    }

    /// The change that `how` is of this table; none when it changes nothing.
    pub(in super::super) fn arranged_as(self, how: Arrange) -> Option<Arranging> {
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
    pub fn neighbour(self, key: &ColumnKey, left: bool) -> Option<ColumnKey> {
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

    /// The columns the table shows, as it shows them: the pinned ones first.
    #[must_use]
    pub const fn shown_columns(self) -> &'a Arc<Vec<Column>> {
        &self.arranged.shown
    }

    /// Every column the loaded rows have, in the order of the layout.
    #[must_use]
    pub fn all_columns(self) -> Vec<&'a Column> {
        let by_key: HashMap<_, _> =
            (self.columns.iter().map(|column| (&column.key, column))).collect();
        let layout = self.arranged.whole.columns.iter();
        let (pinned, others): (Vec<_>, Vec<_>) = layout
            .filter_map(|column| Some((column.pinned, *by_key.get(&column.key)?)))
            .partition(|(pinned, _)| *pinned);
        let all = pinned.into_iter().chain(others);
        all.map(|(_, column)| column).collect()
    }

    /// How many columns of the loaded rows are hidden. Those of metadata are no part of the
    /// documents, and nobody hid them.
    #[must_use]
    pub fn hidden_columns(self) -> usize {
        let columns = self.columns.iter();
        let columns = columns.filter(|it| !matches!(it.key, ColumnKey::Metadata(_)));
        columns.filter(|column| self.is_hidden(&column.key)).count()
    }

    /// Whether the map column `key` has a column for each of its fields (UX-106).
    #[must_use]
    pub fn is_split(self, key: &ColumnKey) -> bool {
        let column = self.arranged.whole.get(key);
        column.is_some_and(|column| column.split)
    }

    /// Whether a map column is split.
    #[must_use]
    pub fn is_any_split(self) -> bool {
        self.arranged.whole.columns.iter().any(|it| it.split)
    }

    /// The map column that is split around `key`, the nearest one.
    #[must_use]
    pub fn split_around(self, key: &ColumnKey) -> Option<FieldPath> {
        let path = key.field()?;
        let columns = self.arranged.whole.columns.iter().filter(|it| it.split);
        let around = columns.filter_map(|column| column.key.field());
        let around = around.filter(|it| is_below(path, it));
        around.max_by_key(|it| it.segments().len()).cloned()
    }

    /// Whether the column `key` is there because the user asked for it by its path (UX-200).
    #[must_use]
    pub fn is_added(self, key: &ColumnKey) -> bool {
        let column = self.arranged.whole.get(key);
        column.is_some_and(|column| column.added)
    }

    /// Whether the table shows the column `key` itself: a map that is split is shown beside its
    /// fields only while a row holds something else there.
    #[must_use]
    pub fn is_shown(self, key: &ColumnKey) -> bool {
        self.arranged.shown.iter().any(|column| column.key == *key)
    }

    /// Why the column `key` has no column for each of its fields.
    #[must_use]
    pub fn why_not_split(self, key: &ColumnKey) -> Option<String> {
        let path = key.field();
        if !path.is_some_and(|path| self.tally.has_map(path)) {
            return Some(tr!("No loaded document holds a map there."));
        }
        self.tally.watched().is_full(true).then(|| {
            tr!(
                "No more than {number} columns can be split.",
                number = WATCHED_COLUMNS.to_string()
            )
        })
    }

    /// Why the column `key`, which was added, cannot be taken away again.
    #[must_use]
    pub fn why_not_removed(self, key: &ColumnKey) -> Option<String> {
        let brought = key.field().is_some_and(|it| self.tally.brings(it));
        brought.then(|| tr!("Loaded documents bring this column. Hide it instead."))
    }

    /// Why no column is added for `path`, when it cannot be: what it asks for is there, or there
    /// are enough.
    #[must_use]
    pub fn why_not_added(self, path: &FieldPath) -> Option<String> {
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
        self.tally.watched().is_full(false).then(|| {
            tr!(
                "No more than {number} columns can be added.",
                number = WATCHED_COLUMNS.to_string()
            )
        })
    }

    #[must_use]
    pub fn is_hidden(self, key: &ColumnKey) -> bool {
        let column = self.arranged.whole.get(key);
        column.is_some_and(|column| column.hidden)
    }

    #[must_use]
    pub fn is_pinned(self, key: &ColumnKey) -> bool {
        let column = self.arranged.whole.get(key);
        column.is_some_and(|column| column.pinned)
    }

    /// The width the user gave the column, in points.
    #[must_use]
    pub fn width_of(self, key: &ColumnKey) -> Option<f32> {
        self.arranged.whole.get(key)?.width
    }

    /// Whether the user arranged the columns.
    #[must_use]
    pub fn is_arranged(self) -> bool {
        self.arranged.kept && has_arranged_columns(&self.arranged.layout)
    }

    /// What a closed document of the tree shows on its line, chosen for its resource pattern or
    /// in the saved view (UX-209); none for what the settings say.
    #[must_use]
    pub const fn preview(self) -> Option<&'a Arc<RecordPreview>> {
        self.arranged.layout.preview.as_ref()
    }

    /// How wide the user made the name column of the tree, in points; none for as wide as what it
    /// shows (UX-208).
    #[must_use]
    pub const fn name_width(self) -> Option<f32> {
        self.arranged.layout.name_width
    }

    /// Counts the changes of the columns that are shown.
    #[must_use]
    pub const fn arrangement(self) -> u64 {
        self.arranged.changes
    }
}
