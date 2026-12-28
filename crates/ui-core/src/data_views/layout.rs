//! The columns of a table (FS-022, UX-101, UX-106, UX-200, UX-203): which there are, found from
//! the loaded rows, and the column layout the user makes of them, as a value the table gives
//! and takes. `app::front::firestore::columns` remembers it for each resource pattern.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use firecraft_model::firestore::{FieldPath, Map, Value};

use super::previews::RecordPreview;
use crate::tokens::data::FIELD_COLUMNS;

/// A column of a table.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ColumnKey {
    /// The row's identifier: pinned by default, never hidden (UX-101).
    Id,
    /// A field, top-level or nested (UX-200).
    Field(FieldPath),
    /// A metadata column the service supplies, by its key (UX-203, FS-203).
    Metadata(String),
}

impl ColumnKey {
    /// The field this column shows, if it shows one.
    #[must_use]
    pub const fn field(&self) -> Option<&FieldPath> {
        match self {
            Self::Field(path) => Some(path),
            _ => None,
        }
    }
}

/// One column of a layout: exactly what a saved layout needs (UX-101).
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutColumn {
    /// Which column.
    pub key: ColumnKey,
    /// The width the user dragged it to, in points; `None` for the automatic width (UX-201).
    pub width: Option<f32>,
    /// Whether it is hidden.
    pub hidden: bool,
    /// Whether it is pinned to the left edge.
    pub pinned: bool,
    /// Whether this map column is split into one column per nested field (UX-106).
    pub split: bool,
    /// Whether the user asked for it by its path, so that it is there without a row that has it
    /// (UX-200).
    pub added: bool,
    /// Whether the user gave it its place. The others stand where the rows bring them.
    pub placed: bool,
    /// How many changes of the layout ago the rows last had it: what a layout that grows too
    /// long forgets first.
    pub unseen: u32,
}

impl LayoutColumn {
    /// A column as a new view shows it: visible unless it is one of metadata (UX-203), unpinned,
    /// its width automatic.
    #[must_use]
    pub const fn new(key: ColumnKey) -> Self {
        let hidden = matches!(key, ColumnKey::Metadata(_));
        Self {
            key,
            width: None,
            hidden,
            pinned: false,
            split: false,
            added: false,
            placed: false,
            unseen: 0,
        }
    }

    /// Whether it is as a new view shows it, wherever it stands.
    #[must_use]
    pub fn is_automatic(&self) -> bool {
        let new = Self {
            pinned: self.key == ColumnKey::Id,
            unseen: self.unseen,
            ..Self::new(self.key.clone())
        };
        *self == new
    }
}

/// The column layout of a table: the columns in their order, each with its width, visibility,
/// pinning and splitting (UX-101). The order is the order of the list; pinned columns are drawn
/// first, in that order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnLayout {
    /// The columns, in order.
    pub columns: Vec<LayoutColumn>,
    /// What a collapsed record of the tree shows on its line; none for what the settings say
    /// (UX-209).
    pub preview: Option<Arc<RecordPreview>>,
    /// How wide the user made the name column of the tree, in points; none for as wide as what it
    /// shows (UX-208).
    pub name_width: Option<f32>,
}

impl ColumnLayout {
    /// The automatic layout before any row is seen: the identifier, pinned (UX-101).
    #[must_use]
    pub fn automatic() -> Self {
        Self {
            columns: vec![LayoutColumn {
                pinned: true,
                ..LayoutColumn::new(ColumnKey::Id)
            }],
            preview: None,
            name_width: None,
        }
    }

    /// The column `key`, if the layout has it.
    #[must_use]
    pub fn get(&self, key: &ColumnKey) -> Option<&LayoutColumn> {
        self.columns.iter().find(|column| &column.key == key)
    }

    /// The column `key`, to change it.
    pub fn get_mut(&mut self, key: &ColumnKey) -> Option<&mut LayoutColumn> {
        self.columns.iter_mut().find(|column| &column.key == key)
    }

    /// Appends `key`, hidden when `hidden`, unless the layout has it; existing columns keep
    /// their place (FS-022). The identifier is always there.
    pub fn ensure(&mut self, key: ColumnKey, hidden: bool) {
        if self.get(&key).is_none() {
            let pinned = key == ColumnKey::Id;
            self.columns.push(LayoutColumn {
                hidden: hidden && !pinned,
                pinned,
                ..LayoutColumn::new(key)
            });
        }
    }

    /// The layout of the columns `found`: as they are found when the user gave none a place, and
    /// else in the order there is, with new ones last (FS-022).
    #[must_use]
    pub fn over<'a>(&self, found: impl IntoIterator<Item = &'a ColumnKey>) -> Self {
        let mut known: Vec<Option<&LayoutColumn>> = self.columns.iter().map(Some).collect();
        let places: HashMap<&ColumnKey, usize> =
            (self.columns.iter().map(|column| &column.key).zip(0..)).collect();
        let mut of_found = Vec::new();
        let is_placed = self.columns.iter().any(|column| column.placed);
        for key in found {
            let there = places.get(key).and_then(|at| known.get_mut(*at));
            match there {
                Some(_) if is_placed => {}
                Some(there) => of_found.extend(there.take().cloned()),
                None => of_found.push(LayoutColumn {
                    pinned: *key == ColumnKey::Id,
                    ..LayoutColumn::new(key.clone())
                }),
            }
        }
        let kept = known.into_iter().flatten().cloned();
        let columns = if is_placed {
            let (nested, others): (Vec<_>, Vec<_>) = of_found.into_iter().partition(|column| {
                let path = column.key.field();
                path.is_some_and(|path| path.segments().len() > 1)
            });
            let mut columns: Vec<LayoutColumn> = kept.chain(others).collect();
            for column in nested {
                // Beside the others of the map that it is a part of.
                let of = |it: &LayoutColumn| match (it.key.field(), column.key.field()) {
                    (Some(it), Some(this)) => this
                        .segments()
                        .split_last()
                        .is_some_and(|(_, above)| it.segments().starts_with(above)),
                    _ => false,
                };
                let after = columns.iter().rposition(of);
                let at = after.map_or(columns.len(), |after| after.saturating_add(1));
                columns.insert(at, column);
            }
            columns
        } else {
            of_found.into_iter().chain(kept).collect()
        };
        Self {
            columns,
            preview: self.preview.clone(),
            name_width: self.name_width,
        }
    }

    /// The layout without what a table shows so by itself.
    #[must_use]
    pub fn differing(mut self) -> Self {
        if self.columns.iter().any(|column| column.placed) {
            // The others tell where those stand; what comes after the last one tells nothing.
            let says = |column: &LayoutColumn| {
                column.placed || column.key == ColumnKey::Id || !column.is_automatic()
            };
            let last = self.columns.iter().rposition(says);
            self.columns
                .truncate(last.map_or(0, |last| last.saturating_add(1)));
        } else {
            self.columns.retain(|column| !column.is_automatic());
        }
        self
    }

    /// Has the column `key` there, shown, whether or not a row has it (UX-200).
    pub fn add(&mut self, key: &ColumnKey) {
        self.ensure(key.clone(), false);
        if let Some(column) = self.get_mut(key) {
            column.added = true;
            column.hidden = false;
        }
    }

    /// The columns as they are drawn: pinned first, then the rest, each group in the layout's
    /// order, without hidden columns and without map columns that are split (their nested
    /// fields' columns are drawn in their place).
    #[must_use]
    pub fn shown(&self) -> Vec<&LayoutColumn> {
        let visible = |column: &&LayoutColumn| !column.hidden && !column.split;
        let pinned = self
            .columns
            .iter()
            .filter(|column| column.pinned)
            .filter(visible);
        let rest = self
            .columns
            .iter()
            .filter(|column| !column.pinned)
            .filter(visible);
        pinned.chain(rest).collect()
    }

    /// Hides or shows `key`. The identifier is never hidden (UX-101).
    pub fn set_hidden(&mut self, key: &ColumnKey, hidden: bool) {
        if key == &ColumnKey::Id {
            return;
        }
        if let Some(column) = self.get_mut(key) {
            column.hidden = hidden;
        }
    }

    /// Pins or unpins `key`.
    pub fn set_pinned(&mut self, key: &ColumnKey, pinned: bool) {
        if let Some(column) = self.get_mut(key) {
            column.pinned = pinned;
        }
    }

    /// Sets the width of `key`; `None` returns it to the automatic width (UX-201).
    pub fn set_width(&mut self, key: &ColumnKey, width: Option<f32>) {
        if let Some(column) = self.get_mut(key) {
            column.width = width.filter(|width| width.is_finite());
        }
    }

    /// Moves `key` before the shown column to its left (`left`) or after the one to its right,
    /// in the group it is in (pinned or not): **Move left** and **Move right** (UX-101).
    /// Returns whether it moved.
    pub fn move_shown(&mut self, key: &ColumnKey, left: bool) -> bool {
        let shown: Vec<ColumnKey> = self.shown().into_iter().map(|c| c.key.clone()).collect();
        let Some(at) = shown.iter().position(|shown| shown == key) else {
            return false;
        };
        let neighbour = if left {
            at.checked_sub(1)
        } else {
            at.checked_add(1)
        };
        let Some(neighbour) = neighbour.and_then(|index| shown.get(index)) else {
            return false;
        };
        let pinned = |layout: &Self, key: &ColumnKey| layout.get(key).is_some_and(|c| c.pinned);
        if pinned(self, key) != pinned(self, neighbour) {
            return false;
        }
        self.move_to(key, neighbour, !left)
    }

    /// Moves `key` next to `target`: after it when `after`, before it otherwise. A column
    /// dragged onto another takes its group, pinned or not. Returns whether it moved.
    pub fn move_to(&mut self, key: &ColumnKey, target: &ColumnKey, after: bool) -> bool {
        if key == target {
            return false;
        }
        let Some(from) = self.columns.iter().position(|column| &column.key == key) else {
            return false;
        };
        let mut moved = self.columns.remove(from);
        let Some(to) = self.columns.iter().position(|column| &column.key == target) else {
            self.columns.insert(from.min(self.columns.len()), moved);
            return false;
        };
        moved.placed = true;
        moved.pinned = self.columns.get(to).is_some_and(|column| column.pinned);
        let place = if after { to.saturating_add(1) } else { to };
        self.columns.insert(place.min(self.columns.len()), moved);
        true
    }

    /// Splits the map column `key` into the columns of `nested`, its nested fields, placed after
    /// it (UX-106).
    pub fn split(&mut self, key: &ColumnKey, nested: Vec<FieldPath>) {
        let Some(at) = self.columns.iter().position(|column| &column.key == key) else {
            return;
        };
        let pinned = self.columns.get(at).is_some_and(|column| column.pinned);
        if let Some(column) = self.columns.get_mut(at) {
            column.split = true;
            column.hidden = false;
        }
        let mut place = at.saturating_add(1);
        for path in nested {
            let child = ColumnKey::Field(path);
            if self.get(&child).is_none() {
                self.columns.insert(
                    place.min(self.columns.len()),
                    LayoutColumn {
                        pinned,
                        ..LayoutColumn::new(child)
                    },
                );
                place = place.saturating_add(1);
            }
        }
    }

    /// Collapses the map column `key` into one cell again, removing its nested fields'
    /// columns (UX-106), but for those that the user asked for by their path.
    pub fn unsplit(&mut self, key: &ColumnKey) {
        let Some(parent) = key.field().cloned() else {
            return;
        };
        self.columns.retain(|column| {
            let path = column.key.field();
            column.added || path.is_none_or(|path| !is_below(path, &parent))
        });
        if let Some(column) = self.get_mut(key) {
            column.split = false;
        }
    }

    /// Collapses every split map column (UX-205's **Unsplit all**).
    pub fn unsplit_all(&mut self) {
        let split: Vec<ColumnKey> = self
            .columns
            .iter()
            .filter(|column| column.split)
            .map(|column| column.key.clone())
            .collect();
        for key in split {
            self.unsplit(&key);
        }
    }
}

/// Whether `path` lies below `parent`: `parent`'s segments, then at least one more.
#[must_use]
pub fn is_below(path: &FieldPath, parent: &FieldPath) -> bool {
    path.segments().len() > parent.segments().len()
        && path.segments().starts_with(parent.segments())
}

/// The value at `path` in `fields`, following nested maps; `None` where a row lacks it.
#[must_use]
pub fn value_at<'a>(fields: &'a Map, path: &FieldPath) -> Option<&'a Value> {
    let (first, rest) = path.segments().split_first()?;
    let mut value = fields.get(first)?;
    for segment in rest {
        match value {
            Value::Map(map) => value = map.get(segment)?,
            _ => return None,
        }
    }
    Some(value)
}

/// The top-level field names of the loaded rows, in the order each first appears, at most
/// 500 (FS-022). Rows are scanned once: a later page adds only its new names, at the end.
#[derive(Clone, Default)]
pub struct Discovery {
    names: Vec<String>,
    seen: HashSet<String>,
    beyond: HashSet<String>,
    scanned: usize,
}

/// Field names are remote data (SEC-091): their counts only.
impl std::fmt::Debug for Discovery {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("discovery"))
            .field(crate::wire!("names"), &self.names.len())
            .field(crate::wire!("beyond"), &self.beyond.len())
            .field(crate::wire!("scanned"), &self.scanned)
            .finish_non_exhaustive()
    }
}

impl Discovery {
    /// Reads the rows not read yet, each through `fields`. Rows fewer than before mean a new
    /// result: it starts over. A view asks in every frame, so the rows read before are not walked
    /// past: `skip` on an iterator that maps them would.
    pub fn scan<T>(&mut self, rows: &[T], fields: impl Fn(&T) -> &Map) {
        if rows.len() < self.scanned {
            *self = Self::default();
        }
        for row in rows.get(self.scanned..).unwrap_or_default() {
            self.read(fields(row));
        }
    }

    /// Reads one row more.
    pub fn read(&mut self, fields: &Map) {
        self.scanned = self.scanned.saturating_add(1);
        for name in fields.names() {
            if self.seen.contains(name) || self.beyond.contains(name) {
                continue;
            }
            if self.names.len() < FIELD_COLUMNS {
                self.seen.insert(name.clone());
                self.names.push(name.clone());
            } else {
                self.beyond.insert(name.clone());
            }
        }
    }

    /// Whether `name` was found when there were columns enough.
    #[must_use]
    pub fn is_beyond(&self, name: &str) -> bool {
        self.beyond.contains(name)
    }

    /// The names found, in order of first appearance.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// How many further names were found that have no column (FS-022).
    #[must_use]
    pub fn not_shown(&self) -> usize {
        self.beyond.len()
    }

    /// How many rows have been read.
    #[must_use]
    pub const fn scanned(&self) -> usize {
        self.scanned
    }
}

/// The nested field names of the map column `path` in `rows`, in order of first appearance:
/// the columns it splits into (UX-106).
#[must_use]
pub fn nested_names<'a>(rows: impl Iterator<Item = &'a Map>, path: &FieldPath) -> Vec<FieldPath> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for fields in rows {
        if let Some(Value::Map(map)) = value_at(fields, path) {
            for name in map.names() {
                if seen.insert(name.clone())
                    && let Some(child) = path.child(name)
                {
                    found.push(child);
                }
            }
        }
        if found.len() >= FIELD_COLUMNS {
            break;
        }
    }
    found
}
