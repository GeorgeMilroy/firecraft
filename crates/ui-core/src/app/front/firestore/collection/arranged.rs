//! Which columns the table shows, and in which order (UX-101).

use std::sync::Arc;

use super::super::columns::{Arrange, pattern};
use super::{Collection, Column};
use crate::data_views::layout::{ColumnKey, ColumnLayout};

/// The layout of the columns, and what it makes of those that the loaded rows have.
#[derive(Default)]
pub(super) struct Arranged {
    layout: ColumnLayout,
    /// The user arranged it, now or before. Otherwise it follows the loaded rows.
    kept: bool,
    /// The pattern whose layout it is, and its version.
    of: Option<(String, u64)>,
    shown: Arc<Vec<Column>>,
    /// Counts what changed here.
    changes: u64,
}

impl Collection {
    /// The resource pattern whose layout the columns have.
    pub(in super::super) fn pattern(&self) -> String {
        pattern(self.spot.path().unwrap_or_default(), self.is_group())
    }

    /// Whether the layout of `pattern` in `version` is not the one that is shown.
    pub(in super::super) fn lacks_layout(&self, pattern: &str, version: u64) -> bool {
        self.arranged
            .of
            .as_ref()
            .is_none_or(|(of, at)| of != pattern || *at != version)
    }

    /// Shows the columns as `layout` says, or as nobody arranged them.
    pub(in super::super) fn take_layout(
        &mut self,
        pattern: String,
        version: u64,
        layout: Option<ColumnLayout>,
    ) {
        self.arranged.kept = layout.is_some();
        self.arranged.layout = layout.unwrap_or_default();
        self.arranged.of = Some((pattern, version));
        self.arrange();
    }

    /// The layout after `how`; none when that changes nothing.
    pub(in super::super) fn arranged_as(&self, how: &Arrange) -> Option<ColumnLayout> {
        let before = &self.arranged.layout;
        let mut layout = before.clone();
        match how {
            Arrange::Hide(key, hidden) => layout.set_hidden(key, *hidden),
            Arrange::Pin(key, pinned) => layout.set_pinned(key, *pinned),
            Arrange::Step(key, left) => {
                let neighbour = self.neighbour(key, *left)?;
                layout.move_to(key, &neighbour, !left);
            }
            Arrange::Place(key, target, after) => {
                layout.move_to(key, target, *after);
            }
            Arrange::Width(key, width) => layout.set_width(key, *width),
            Arrange::Reset => {
                layout = ColumnLayout::automatic();
                for column in self.columns.iter() {
                    layout.ensure(column.key.clone(), false);
                }
            }
        }
        (layout != *before).then_some(layout)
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
        if !arranged.kept {
            arranged.layout = ColumnLayout::automatic();
        }
        for column in columns.iter() {
            arranged.layout.ensure(column.key.clone(), false);
        }
        let by_key: std::collections::HashMap<_, _> =
            columns.iter().map(|column| (&column.key, column)).collect();
        let layout = arranged.layout.columns.iter();
        // A column kept as split is shown itself as long as nothing shows its parts (UX-106).
        let (pinned, others): (Vec<_>, Vec<_>) = layout
            .filter(|column| !column.hidden)
            .filter_map(|column| Some((column.pinned, *by_key.get(&column.key)?)))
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
        let layout = self.arranged.layout.columns.iter();
        let (pinned, others): (Vec<_>, Vec<_>) = layout
            .filter_map(|column| Some((column.pinned, *by_key.get(&column.key)?)))
            .partition(|(pinned, _)| *pinned);
        let all = pinned.into_iter().chain(others);
        all.map(|(_, column)| column).collect()
    }

    /// How many columns of the loaded rows are hidden.
    #[must_use]
    pub fn hidden_columns(&self) -> usize {
        self.columns.len().saturating_sub(self.arranged.shown.len())
    }

    #[must_use]
    pub fn is_hidden(&self, key: &ColumnKey) -> bool {
        let column = self.arranged.layout.get(key);
        column.is_some_and(|column| column.hidden)
    }

    #[must_use]
    pub fn is_pinned(&self, key: &ColumnKey) -> bool {
        let column = self.arranged.layout.get(key);
        column.is_some_and(|column| column.pinned)
    }

    /// The width the user gave the column, in points.
    #[must_use]
    pub fn width_of(&self, key: &ColumnKey) -> Option<f32> {
        self.arranged.layout.get(key)?.width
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
