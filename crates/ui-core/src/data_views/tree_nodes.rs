//! The nodes of the tree view (UX-110, UX-208 to UX-211): the paths that name them, what the
//! caller has loaded below records, the flat list of what is shown, and what each node says.
//! Nothing here draws.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, FieldPath, Value};

use super::list::{List, touch};
use super::previews::{self, RecordPreview, SystemField};
use super::rows::{DataRow, MetaValue, MetadataColumn, More, TableAction};
use super::settings::DisplaySettings;
use super::value;
use crate::dates::SystemTime;

/// One step from the top of the tree to a node.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Step {
    /// A record, by its index in the rows above it: the rows handed in at the top, or the rows
    /// loaded for a group.
    Row(usize),
    /// A field of a record or of a map, by name.
    Field(String),
    /// An element of an array, by index.
    Index(usize),
    /// A group of records below a record (for Firestore, a subcollection), by name.
    Group(String),
    /// The line that says what is not loaded yet below its parent.
    Status,
}

/// The step's kind and an index only: field and group names are the project's data (SEC-091).
impl std::fmt::Debug for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Row(index) => f.debug_tuple(crate::wire!("row")).field(index).finish(),
            Self::Field(_) => f.write_str(crate::wire!("field")),
            Self::Index(index) => f.debug_tuple(crate::wire!("index")).field(index).finish(),
            Self::Group(_) => f.write_str(crate::wire!("group")),
            Self::Status => f.write_str(crate::wire!("status")),
        }
    }
}

/// Where a node is: the steps from the top of the tree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodePath(pub Vec<Step>);

impl Borrow<[Step]> for NodePath {
    fn borrow(&self) -> &[Step] {
        &self.0
    }
}

impl NodePath {
    /// The path of the record at `index` of the rows handed in.
    #[must_use]
    pub fn row(index: usize) -> Self {
        Self(vec![Step::Row(index)])
    }

    /// This path with one more step.
    #[must_use]
    pub fn with(&self, step: Step) -> Self {
        let mut steps = self.0.clone();
        steps.push(step);
        Self(steps)
    }

    /// The steps.
    #[must_use]
    pub fn steps(&self) -> &[Step] {
        &self.0
    }

    /// The path of the record this node is or is in, and the field path of the node within it
    /// when it is reached through maps only: the cell of the table it is (UX-211).
    #[must_use]
    pub fn cell(&self) -> Option<(Self, usize, Option<FieldPath>)> {
        let last_row = self
            .0
            .iter()
            .rposition(|step| matches!(step, Step::Row(_)))?;
        let record = Self(self.0.get(..=last_row)?.to_vec());
        let Some(Step::Row(row)) = self.0.get(last_row) else {
            return None;
        };
        let mut names = Vec::new();
        for step in self.0.get(last_row.saturating_add(1)..).unwrap_or_default() {
            match step {
                Step::Field(name) => names.push(name.clone()),
                _ => return Some((record, *row, None)),
            }
        }
        let column = if names.is_empty() {
            None
        } else {
            FieldPath::new(names)
        };
        Some((record, *row, column))
    }

    /// Whether this node is the one at `other`, or below it.
    #[must_use]
    pub fn is_in(&self, other: &Self) -> bool {
        self.0.starts_with(&other.0)
    }

    pub fn parent(&self) -> &[Step] {
        self.0.split_last().map_or(&[], |(_, parent)| parent)
    }
}

/// What the caller has loaded below a record or a group (UX-110).
#[derive(Clone, PartialEq, Eq)]
pub enum Lazy {
    /// The request is out.
    Loading,
    /// It failed: why, in words that name no remote data.
    Failed(String),
    /// A record's child groups, by name (for Firestore, its subcollections).
    Groups(Vec<String>),
    /// A group's records, and whether more exist.
    Rows {
        /// The records loaded.
        rows: List<Arc<DataRow>>,
        /// Whether more exist beyond them.
        more: More,
        /// How many of them were deleted since (FS-205).
        deleted: usize,
        /// How many arrived that cannot be read here (SEC-061).
        unread: u64,
    },
}

/// What stands after the children that are loaded, when there are more of them.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum Tail {
    /// More exist, and load on request.
    #[default]
    More,
    /// The request for more is out.
    Loading,
    /// It failed: why, in words that name no remote data.
    Failed(String),
}

/// The children the caller has loaded, by the path of the record or group they belong to.
/// Every change counts, so that the tree knows to read them again.
#[derive(Clone, Default)]
pub struct LoadedChildren {
    loaded: HashMap<NodePath, Lazy>,
    /// What stands after some of them. Without one, the records of a group say it themselves.
    tails: HashMap<NodePath, Tail>,
    version: u64,
}

impl std::fmt::Debug for LoadedChildren {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(crate::wire!("loaded_children"))
            .field(crate::wire!("entries"), &self.loaded.len())
            .field(crate::wire!("version"), &self.version)
            .finish()
    }
}

impl LoadedChildren {
    /// Sets what is loaded below `path`.
    pub fn set(&mut self, path: NodePath, lazy: Lazy) {
        self.loaded.insert(path, lazy);
        self.version = self.version.wrapping_add(1);
    }

    /// Says what stands after what is loaded below `path`.
    pub fn set_tail(&mut self, path: NodePath, tail: Tail) {
        self.tails.insert(path, tail);
        self.version = self.version.wrapping_add(1);
    }

    /// What stands after what is loaded below `path`; none when that is all there is, as far as is
    /// known.
    #[must_use]
    pub fn tail(&self, path: &[Step]) -> Option<&Tail> {
        self.tails.get(path)
    }

    /// Forgets what is loaded below `path`.
    pub fn remove(&mut self, path: &[Step]) {
        self.tails.remove(path);
        if self.loaded.remove(path).is_some() {
            self.version = self.version.wrapping_add(1);
        }
    }

    /// Forgets everything: the result was loaded again.
    pub fn clear(&mut self) {
        self.loaded.clear();
        self.tails.clear();
        self.version = self.version.wrapping_add(1);
    }

    /// What is loaded below `path`, if anything.
    #[must_use]
    pub fn get(&self, path: &[Step]) -> Option<&Lazy> {
        self.loaded.get(path)
    }

    /// A number that changes with every change.
    #[must_use]
    pub const fn version(&self) -> u64 {
        self.version
    }
}

/// What the caller hands the tree each frame.
#[derive(Clone, Copy)]
pub struct TreeInput<'a> {
    /// The tree's accessible name, such as the collection's path.
    pub label: &'a str,
    /// The records at the top, in the order they were loaded: the rows the table shows.
    pub rows: &'a [DataRow],
    /// Whether more records exist beyond them.
    pub more: More,
    /// The count of the whole result, when one was taken (FS-010).
    pub count: Option<u64>,
    /// Whether the service allows editing values in place (UX-211, FS-095).
    pub editable: bool,
    /// Whether a record may have child groups that load on request (for Firestore,
    /// subcollections).
    pub lazy: bool,
    /// What the caller has loaded below records and groups.
    pub children: &'a LoadedChildren,
    /// The service's name of a record (for Firestore, "Document"), translated.
    pub record_kind: &'a str,
    /// The service's name of a group (for Firestore, "Collection"), translated.
    pub group_kind: &'a str,
    /// The metadata columns the service supplies for each row (UX-203), in the order of
    /// [`DataRow::metadata`].
    pub metadata: &'a [MetadataColumn],
    /// Which metadata column holds each system field a template may write (FS-203, UX-210),
    /// by the column's key. `$id` is the row's identifier when no column is named for it.
    pub system_fields: &'a [(SystemField, &'a str)],
    /// The app-wide preview of a collapsed record, `appearance.record_preview` (UX-209).
    pub record_preview: &'a RecordPreview,
    /// `behavior.expand_all_requests` (UX-208): the most requests Expand all sends without
    /// asking first.
    pub expand_all_requests: u32,
    /// The display settings (UX-212).
    pub settings: &'a DisplaySettings,
    /// The database references are written relative to.
    pub this: &'a DatabaseName,
    /// The system's time zone, for timestamps that follow it.
    pub system: Option<&'a SystemTime>,
}

/// The label may name a collection (SEC-091).
impl std::fmt::Debug for TreeInput<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("tree_input"))
            .field(crate::wire!("label"), &self.label.len())
            .field(crate::wire!("rows"), &self.rows.len())
            .field(crate::wire!("more"), &self.more)
            .field(crate::wire!("count"), &self.count)
            .field(crate::wire!("editable"), &self.editable)
            .field(crate::wire!("lazy"), &self.lazy)
            .finish_non_exhaustive()
    }
}

/// What the user asked of the tree that the caller carries out.
#[derive(Clone, PartialEq)]
pub enum TreeAction {
    /// One of the table's actions on a value of the record at `record` (UX-211): `StartEdit`
    /// (its `row` is the record's index in the rows above it), `CommitEdit`, `CancelEdit`,
    /// `FollowReference` or `OpenLink`.
    Cell {
        /// The record.
        record: NodePath,
        /// The table's action.
        action: TableAction,
    },
    /// Load what is below these records (their groups) and groups (their records).
    LoadChildren(Vec<NodePath>),
    /// Load more records of this group.
    LoadMore(NodePath),
    /// Expand all was cancelled: stop the loads it asked for, keeping what loaded (UX-208).
    CancelLoads,
    /// The name column's width changed, `None` for the automatic width: the caller keeps it in
    /// the pattern's layout (UX-208, UX-101).
    NameWidth(Option<f32>),
    /// The preview chosen for this resource pattern, `None` to follow the app's setting: the
    /// caller keeps it in the pattern's layout (UX-209).
    PreviewChanged(Option<RecordPreview>),
}

/// Which action and its counts; the paths' names print redacted as [`Step`] writes them, and a
/// template's text is not printed (SEC-091).
impl std::fmt::Debug for TreeAction {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cell { record, action } => formatter
                .debug_struct(crate::wire!("cell"))
                .field(crate::wire!("record"), record)
                .field(crate::wire!("action"), action)
                .finish(),
            Self::LoadChildren(paths) => formatter
                .debug_tuple(crate::wire!("load_children"))
                .field(&paths.len())
                .finish(),
            Self::LoadMore(path) => formatter
                .debug_tuple(crate::wire!("load_more"))
                .field(path)
                .finish(),
            Self::CancelLoads => formatter.write_str(crate::wire!("cancel_loads")),
            Self::NameWidth(width) => formatter
                .debug_tuple(crate::wire!("name_width"))
                .field(width)
                .finish(),
            Self::PreviewChanged(preview) => formatter
                .debug_tuple(crate::wire!("preview_changed"))
                .field(&preview.is_some())
                .finish(),
        }
    }
}

/// What a node of the flat list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Record,
    Value,
    Group,
    Status(StatusKind),
}

/// What a status line says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    NotLoaded,
    Loading,
    Failed,
    More,
    Empty,
}

/// One node of the flat list of what is expanded.
#[derive(Clone, Debug)]
pub struct Flat {
    pub path: NodePath,
    pub depth: usize,
    pub kind: Kind,
    /// Its place among its siblings, from 1, and how many they are.
    pub position: usize,
    pub siblings: usize,
    pub expandable: bool,
}

/// A node resolved against the rows and the loaded children.
pub enum Node<'a> {
    Record(&'a DataRow),
    Value(&'a Value),
    Group(Option<&'a Lazy>),
    Status(Option<&'a Lazy>, Option<&'a Tail>),
}

/// The node at `steps`, resolved against the rows and the loaded children.
pub fn resolve<'a>(input: &TreeInput<'a>, steps: &[Step]) -> Option<Node<'a>> {
    let Some(Step::Row(row)) = steps.first() else {
        return None;
    };
    resolve_in(input, input.rows.get(*row)?, steps)
}

/// The node at `steps`, the first of which leads to the record `row`, whether or not the rows
/// handed in have it.
pub fn resolve_in<'a>(input: &TreeInput<'a>, row: &'a DataRow, steps: &[Step]) -> Option<Node<'a>> {
    let mut rows: Option<&'a List<Arc<DataRow>>> = None;
    let mut node = Some(Node::Record(row));
    for (at, step) in steps.iter().enumerate().skip(1) {
        node = Some(match (step, node) {
            (Step::Row(index), Some(Node::Group(_))) => Node::Record(rows?.get(*index)?),
            (Step::Field(name), Some(Node::Record(row))) => Node::Value(row.fields.get(name)?),
            (Step::Field(name), Some(Node::Value(Value::Map(map)))) => Node::Value(map.get(name)?),
            (Step::Index(index), Some(Node::Value(Value::Array(items)))) => {
                Node::Value(items.get(*index)?)
            }
            (Step::Group(_), Some(Node::Record(_))) => {
                let lazy = input.children.get(steps.get(..=at)?);
                rows = match lazy {
                    Some(Lazy::Rows { rows, .. }) => Some(rows),
                    _ => None,
                };
                Node::Group(lazy)
            }
            (Step::Status, Some(_)) => {
                let above = steps.get(..at)?;
                Node::Status(input.children.get(above), input.children.tail(above))
            }
            _ => return None,
        });
    }
    node
}

/// Builds the flat list of what is shown: the records, and below each expanded node its
/// children, with each one's place among its siblings.
pub struct Builder<'a, 'b> {
    input: &'b TreeInput<'a>,
    expanded: Option<&'b HashSet<NodePath>>,
    out: Vec<Flat>,
    path: Vec<Step>,
}

impl Builder<'_, '_> {
    fn is_open(&self) -> bool {
        self.expanded
            .is_none_or(|expanded| expanded.contains(self.path.as_slice()))
    }

    fn push(&mut self, depth: usize, kind: Kind, place: (usize, usize), expandable: bool) {
        touch(1);
        self.out.push(Flat {
            path: NodePath(self.path.clone()),
            depth,
            kind,
            position: place.0,
            siblings: place.1,
            expandable,
        });
    }

    fn rows<'r>(
        &mut self,
        rows: impl Iterator<Item = &'r DataRow>,
        count: usize,
        more: More,
        depth: usize,
    ) {
        let status = self
            .tail()
            .or_else(|| (more != More::None).then_some(StatusKind::More));
        let total = count.saturating_add(usize::from(status.is_some()));
        for (index, row) in rows.enumerate() {
            self.path.push(Step::Row(index));
            self.record(row, depth, (index.saturating_add(1), total));
            self.path.pop();
        }
        if let Some(status) = status {
            self.status(status, depth, (total, total));
        }
    }

    /// The line after what is loaded below the node that is gone through.
    fn tail(&self) -> Option<StatusKind> {
        self.input.children.tail(&self.path).map(|tail| match tail {
            Tail::More => StatusKind::More,
            Tail::Loading => StatusKind::Loading,
            Tail::Failed(_) => StatusKind::Failed,
        })
    }

    fn status(&mut self, status: StatusKind, depth: usize, place: (usize, usize)) {
        self.path.push(Step::Status);
        self.push(depth, Kind::Status(status), place, false);
        self.path.pop();
    }

    fn record(&mut self, row: &DataRow, depth: usize, place: (usize, usize)) {
        let lazy = self.input.lazy;
        let expandable = lazy || !row.fields.is_empty();
        self.push(depth, Kind::Record, place, expandable);
        if !expandable || !self.is_open() {
            return;
        }
        let below = if lazy {
            match self.input.children.get(&self.path) {
                None => Below::Status(StatusKind::NotLoaded),
                Some(Lazy::Loading) => Below::Status(StatusKind::Loading),
                Some(Lazy::Failed(_)) => Below::Status(StatusKind::Failed),
                Some(Lazy::Groups(names)) => Below::Groups(names),
                Some(Lazy::Rows { .. }) => Below::Nothing,
            }
        } else {
            Below::Nothing
        };
        let extra = match below {
            Below::Nothing => 0,
            Below::Status(_) => 1,
            Below::Groups(names) => names
                .len()
                .saturating_add(usize::from(self.tail().is_some())),
        };
        let total = row.fields.len().saturating_add(extra);
        let child = depth.saturating_add(1);
        let mut place = 0_usize;
        for (name, value) in row.fields.iter() {
            place = place.saturating_add(1);
            self.path.push(Step::Field(name.clone()));
            self.value(value, child, (place, total));
            self.path.pop();
        }
        match below {
            Below::Nothing => {}
            Below::Status(status) => self.status(status, child, (total, total)),
            Below::Groups(names) => {
                for name in names {
                    place = place.saturating_add(1);
                    self.path.push(Step::Group(name.clone()));
                    self.group(child, (place, total));
                    self.path.pop();
                }
                if let Some(tail) = self.tail() {
                    self.status(tail, child, (total, total));
                }
            }
        }
    }

    fn group(&mut self, depth: usize, place: (usize, usize)) {
        self.push(depth, Kind::Group, place, true);
        if !self.is_open() {
            return;
        }
        let child = depth.saturating_add(1);
        match self.input.children.get(&self.path) {
            None => self.status(StatusKind::NotLoaded, child, (1, 1)),
            Some(Lazy::Loading) => self.status(StatusKind::Loading, child, (1, 1)),
            Some(Lazy::Failed(_)) => self.status(StatusKind::Failed, child, (1, 1)),
            Some(Lazy::Rows { rows, more, .. })
                if rows.is_empty() && *more == More::None && self.tail().is_none() =>
            {
                self.status(StatusKind::Empty, child, (1, 1));
            }
            Some(Lazy::Rows { rows, more, .. }) => {
                self.rows(rows.iter().map(|row| &**row), rows.len(), *more, child);
            }
            Some(Lazy::Groups(_)) => self.status(StatusKind::Empty, child, (1, 1)),
        }
    }

    fn value(&mut self, value: &Value, depth: usize, place: (usize, usize)) {
        let expandable = match value {
            Value::Map(map) => !map.is_empty(),
            Value::Array(items) => !items.is_empty(),
            _ => false,
        };
        self.push(depth, Kind::Value, place, expandable);
        if !expandable || !self.is_open() {
            return;
        }
        let child = depth.saturating_add(1);
        match value {
            Value::Map(map) => {
                let total = map.len();
                for (index, (name, inner)) in map.iter().enumerate() {
                    self.path.push(Step::Field(name.clone()));
                    self.value(inner, child, (index.saturating_add(1), total));
                    self.path.pop();
                }
            }
            Value::Array(items) => {
                let total = items.len();
                for (index, inner) in items.iter().enumerate() {
                    self.path.push(Step::Index(index));
                    self.value(inner, child, (index.saturating_add(1), total));
                    self.path.pop();
                }
            }
            _ => {}
        }
    }
}

/// The nodes of `row`, which is at `path`, that hold others: itself first, then its maps and
/// arrays, whether or not they are open.
pub fn holders(row: &DataRow, path: &NodePath, into: &mut Vec<NodePath>) {
    into.push(path.clone());
    for (name, value) in row.fields.iter() {
        holders_in(value, &path.with(Step::Field(name.clone())), into);
    }
}

/// The same for `value` at `path`.
pub fn holders_in(value: &Value, path: &NodePath, into: &mut Vec<NodePath>) {
    match value {
        Value::Map(map) if !map.is_empty() => {
            into.push(path.clone());
            for (name, inner) in map.iter() {
                holders_in(inner, &path.with(Step::Field(name.clone())), into);
            }
        }
        Value::Array(items) if !items.is_empty() => {
            into.push(path.clone());
            for (index, inner) in items.iter().enumerate() {
                holders_in(inner, &path.with(Step::Index(index)), into);
            }
        }
        _ => {}
    }
}

/// What a record shows below its fields.
pub enum Below<'a> {
    Nothing,
    Status(StatusKind),
    Groups(&'a [String]),
}

/// Every node of the tree, `expanded` or, when `None`, all that is loaded.
pub fn nodes(input: &TreeInput<'_>, expanded: Option<&HashSet<NodePath>>) -> Vec<Flat> {
    let mut builder = Builder {
        input,
        expanded,
        out: Vec::new(),
        path: Vec::new(),
    };
    builder.rows(input.rows.iter(), input.rows.len(), More::None, 0);
    builder.out
}

/// The nodes of `row` alone, itself first, which is the record at `index`.
pub fn nodes_of(
    input: &TreeInput<'_>,
    index: usize,
    row: &DataRow,
    expanded: Option<&HashSet<NodePath>>,
) -> Vec<Flat> {
    let mut builder = Builder {
        input,
        expanded,
        out: Vec::new(),
        path: vec![Step::Row(index)],
    };
    builder.record(row, 0, (1, 1));
    builder.out
}

/// The name a node shows in the name column.
pub fn name_of(flat: &Flat, node: Option<&Node<'_>>, input: &TreeInput<'_>) -> String {
    match (flat.path.0.last(), node) {
        (Some(Step::Row(_)), Some(Node::Record(row))) => {
            value::show_id(&row.id, input.settings).text
        }
        // A name is cut as a value is: inert, on one line, at most 1,000 characters (FS-026).
        (Some(Step::Field(name) | Step::Group(name)), _) => previews::one_line(name),
        (Some(Step::Index(index)), _) => format!("[{index}]"),
        (Some(Step::Status), Some(Node::Status(lazy, tail))) => match flat.kind {
            Kind::Status(StatusKind::NotLoaded) => tr!("Not loaded: press Enter to load"),
            Kind::Status(StatusKind::Loading) => tr!("Loading…"),
            Kind::Status(StatusKind::Failed) => match (lazy, tail) {
                (Some(Lazy::Failed(why)), _) | (_, Some(Tail::Failed(why))) => tr!(
                    "Could not load: {why}. Press Enter to try again.",
                    why = why.as_str()
                ),
                _ => tr!("Could not load. Press Enter to try again."),
            },
            Kind::Status(StatusKind::More) => tr!("More may exist: press Enter to load more"),
            _ => match lazy {
                Some(Lazy::Rows { unread, .. }) if *unread > 0 => tr!(
                    one: "{count} document cannot be read here",
                    other: "{count} documents cannot be read here",
                    count = unread
                ),
                _ => tr!("Nothing here"),
            },
        },
        _ => String::new(),
    }
}

/// The system fields of a record, from the metadata columns the caller named for them.
pub fn system_values(row: &DataRow, input: &TreeInput<'_>) -> Vec<(SystemField, MetaValue)> {
    let mut values: Vec<(SystemField, MetaValue)> = input
        .system_fields
        .iter()
        .filter_map(|(field, key)| {
            let index = input
                .metadata
                .iter()
                .position(|column| column.key == *key)?;
            let value = row.metadata.get(index)?.clone()?;
            Some((*field, value))
        })
        .collect();
    if !values.iter().any(|(field, _)| *field == SystemField::Id) {
        values.push((
            SystemField::Id,
            MetaValue::Value(Value::String(row.id.clone())),
        ));
    }
    values
}

/// Splits a list of field paths at the commas outside backquotes.
pub fn split_paths(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quote = false;
    let mut escaped = false;
    for character in text.chars() {
        if in_quote {
            current.push(character);
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '`' {
                in_quote = false;
            }
            continue;
        }
        match character {
            '`' => {
                in_quote = true;
                current.push(character);
            }
            ',' => parts.push(std::mem::take(&mut current)),
            other => current.push(other),
        }
    }
    parts.push(current);
    parts
        .into_iter()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect()
}
