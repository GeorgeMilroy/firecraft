//! The tree view of the shared data views (UX-110, UX-208, UX-209, UX-211, UX-218, and for the
//! tree UX-104, UX-105, UX-107, UX-108, UX-128, UX-207): the same rows the table shows, each a
//! record whose fields, maps and arrays open below it, and whose child groups (for Firestore,
//! subcollections) are loaded only when they are opened.
//!
//! Like the table it knows no service and sends no request. It lays out only the nodes in view
//! of a flat list that it builds again only when what is expanded, the rows or the loaded
//! children change. What needs a request (the children of a record or a group, more records of
//! a group) or a write (an edit in place) comes back as a [`TreeAction`]; the caller loads, puts
//! what it loaded into [`LoadedChildren`], and edits through the table's own edit actions.
//!
//! [`TreeState`] is what the caller keeps per tab. Its `find` is the [`FindState`] the table
//! keeps too, so that a caller who switches between the views (FS-020) can hand the one find
//! bar's state from one to the other; its selection can be handed over as the selected rows
//! ([`TreeState::selected_rows`], [`TreeState::select_rows`]).

use std::borrow::Borrow;
use std::collections::{BTreeSet, HashMap, HashSet};

use egui::accesskit::{Live, Role};
use egui::{
    Align2, Area, Event, FontId, Frame, Id, Key, Modifiers, Order, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, FieldPath, Value};

use super::copy::{self, Copied};
use super::find::{self, FindState};
use super::glyphs::{DataIcon, type_name};
use super::previews::{self, PreviewRecord, RecordPreview, SystemField, Template};
use super::settings::DisplaySettings;
use super::table::{DataRow, MetaValue, MetadataColumn, More, TableAction};
use super::value::{self, ShowContext, Shown};
use super::{
    APPROXIMATE_MARK, CELL_TEXT, CURRENT_MATCH, HEADER_TEXT, MATCH_FRAME, SELECTED_EDGE_INK,
    STAND_IN_TEXT, TYPE_ICON,
};
use crate::a11y;
use crate::appearance::Look;
use crate::components::chip::Status;
use crate::components::menu::MenuItem;
use crate::components::{Button, TextField, choice, feedback};
use crate::dates::SystemTime;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::Palette;
use crate::tokens::data::{
    self as limits, COLUMN_MIN, EXPAND_ALL_REQUESTS_MAX, EXPAND_ALL_REQUESTS_MIN, PAGE_ROWS,
    POPOVER_HEIGHT, RESIZE_GRIP, SELECTED_EDGE, TREE_INDENT, TREE_MEASURED_NODES, TREE_NAME_MAX,
    TREE_NAME_MIN,
};
use crate::tokens::{self, shape, space, stroke};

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

// Field and group names are a project's data (SEC-091): a `Debug` form names the step's kind
// and an index only.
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

    fn parent(&self) -> &[Step] {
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
        rows: Vec<DataRow>,
        /// Whether more exist beyond them.
        more: More,
    },
}

/// The children the caller has loaded, by the path of the record or group they belong to.
/// Every change counts, so that the tree knows to read them again.
#[derive(Clone, Default)]
pub struct LoadedChildren {
    loaded: HashMap<NodePath, Lazy>,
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

    /// Forgets what is loaded below `path`.
    pub fn remove(&mut self, path: &[Step]) {
        if self.loaded.remove(path).is_some() {
            self.version = self.version.wrapping_add(1);
        }
    }

    /// Forgets everything: the result was loaded again.
    pub fn clear(&mut self) {
        self.loaded.clear();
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
#[derive(Clone, Copy, Debug)]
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

/// What the user asked of the tree that the caller carries out.
#[derive(Clone, Debug, PartialEq)]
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

/// What a node of the flat list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Record,
    Value,
    Group,
    Status(StatusKind),
}

/// What a status line says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusKind {
    NotLoaded,
    Loading,
    Failed,
    More,
    Empty,
}

/// One node of the flat list of what is expanded.
#[derive(Clone, Debug)]
struct Flat {
    path: NodePath,
    depth: usize,
    kind: Kind,
    /// Its place among its siblings, from 1, and how many they are.
    position: usize,
    siblings: usize,
    expandable: bool,
}

/// A node resolved against the rows and the loaded children.
enum Node<'a> {
    Record(&'a DataRow),
    Value(&'a Value),
    Group(Option<&'a Lazy>),
    Status(Option<&'a Lazy>),
}

/// An Expand all that is under way (UX-208).
#[derive(Clone, Debug, Default)]
struct ExpandAll {
    root: NodePath,
    /// Requests waiting for the user's answer: more than the setting allows.
    asking: Option<Vec<NodePath>>,
    /// The children version it last looked at.
    seen: Option<u64>,
}

/// Which menu is open.
#[derive(Clone, Debug, PartialEq)]
enum Menu {
    /// The context menu of a node.
    Node {
        position: usize,
        at: Rect,
        keyboard: bool,
    },
    /// The choice of a record's preview (UX-209).
    Preview { at: Rect },
}

/// The kinds of preview, in the order the choice offers them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PreviewMode {
    #[default]
    None,
    Whole,
    Fields,
    Template,
}

impl PreviewMode {
    const ALL: [Self; 4] = [Self::None, Self::Whole, Self::Fields, Self::Template];

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|mode| *mode == self)
            .unwrap_or_default()
    }
}

/// The choice of preview being made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PreviewDraft {
    mode: usize,
    fields: String,
    template: String,
    error: Option<String>,
}

/// What a tree keeps between frames: the caller keeps one per view, per tab.
#[derive(Clone, Debug, Default)]
pub struct TreeState {
    /// The find bar, the same state the table keeps.
    pub find: FindState,
    /// The view's own choice of map and array previews, over `appearance.inline_previews`
    /// (UX-204).
    pub previews: Option<bool>,
    /// **Select across parents** (UX-218): off by default, never kept or restored.
    pub across_parents: bool,
    preview: Option<RecordPreview>,
    template: Option<(String, Option<Template>)>,
    name_width: Option<f32>,
    auto_name_width: Option<f32>,
    expanded: HashSet<NodePath>,
    expansion_version: u64,
    flat: Vec<Flat>,
    flat_for: Option<(usize, usize, u64, u64, bool)>,
    selected: BTreeSet<NodePath>,
    anchor: Option<usize>,
    focus: Option<usize>,
    focus_path: Option<NodePath>,
    drag: Option<(usize, BTreeSet<NodePath>)>,
    requested: HashSet<NodePath>,
    expand_all: Option<ExpandAll>,
    menu: Option<Menu>,
    draft: PreviewDraft,
    editing: Option<NodePath>,
    expanded_value: Option<NodePath>,
    matches: Vec<NodePath>,
    matches_for: Option<(String, bool, usize, usize, u64, Option<bool>)>,
    scroll_to: Option<usize>,
    page_rows: usize,
    focus_tree: bool,
    focus_menu: bool,
    notice: Option<String>,
}

impl TreeState {
    /// A tree that opens with the pattern's name column width and preview, as its layout keeps
    /// them (UX-208, UX-209): `None` for the automatic width and the app's preview.
    #[must_use]
    pub fn new(name_width: Option<f32>, preview: Option<RecordPreview>) -> Self {
        Self {
            name_width,
            preview,
            ..Self::default()
        }
    }

    /// The name column's width, `None` when automatic.
    #[must_use]
    pub const fn name_width(&self) -> Option<f32> {
        self.name_width
    }

    /// The preview chosen for the pattern, `None` when the app's setting applies.
    #[must_use]
    pub const fn preview(&self) -> Option<&RecordPreview> {
        self.preview.as_ref()
    }

    /// Whether the node at `path` is expanded.
    #[must_use]
    pub fn is_expanded(&self, path: &[Step]) -> bool {
        self.expanded.contains(path)
    }

    /// Expands the node at `path`; the caller is asked for its children, if it has to load
    /// them, when the tree is next drawn.
    pub fn expand(&mut self, path: NodePath) {
        if self.expanded.insert(path) {
            self.expansion_version = self.expansion_version.wrapping_add(1);
        }
    }

    /// Collapses the node at `path`.
    pub fn collapse(&mut self, path: &[Step]) {
        if self.expanded.remove(path) {
            self.expansion_version = self.expansion_version.wrapping_add(1);
        }
    }

    /// The selected nodes.
    #[must_use]
    pub fn selected(&self) -> Vec<NodePath> {
        self.selected.iter().cloned().collect()
    }

    /// The selected records at the top, by index in the rows handed in: what the table would
    /// select when the view is switched (FS-020).
    #[must_use]
    pub fn selected_rows(&self) -> Vec<usize> {
        self.selected
            .iter()
            .filter_map(|path| match path.0.as_slice() {
                [Step::Row(row)] => Some(*row),
                _ => None,
            })
            .collect()
    }

    /// Selects these records at the top, as the table had them selected (FS-020).
    pub fn select_rows(&mut self, rows: &[usize]) {
        self.selected = rows.iter().map(|row| NodePath::row(*row)).collect();
    }

    /// The node the keyboard is on, by its place in the list of what is shown.
    #[must_use]
    pub const fn focused(&self) -> Option<usize> {
        self.focus
    }

    /// Moves the keyboard to the node shown at `position` and selects it, as a click does.
    pub fn focus_node(&mut self, position: usize) {
        if let Some(flat) = self.flat.get(position) {
            self.selected = BTreeSet::from([flat.path.clone()]);
            self.focus_path = Some(flat.path.clone());
        }
        self.anchor = Some(position);
        self.focus = Some(position);
        self.scroll_to = Some(position);
    }

    /// The number of nodes shown, the collapsed ones' descendants not counted.
    #[must_use]
    pub fn shown(&self) -> usize {
        self.flat.len()
    }

    /// The node being edited, if one is.
    #[must_use]
    pub const fn editing(&self) -> Option<&NodePath> {
        self.editing.as_ref()
    }

    /// Ends the edit the caller committed or cancelled.
    pub fn finish_edit(&mut self) {
        self.editing = None;
        self.focus_tree = true;
    }

    /// The matches of the find bar, in the tree's order, expanded or not.
    #[must_use]
    pub fn matches(&self) -> &[NodePath] {
        &self.matches
    }

    /// The notice the view shows for what it did last.
    #[must_use]
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The result was loaded again (run or refresh): the selection is cleared (UX-207), and
    /// what was expanded, which named rows by their place, is closed.
    pub fn reloaded(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.focus = None;
        self.focus_path = None;
        self.drag = None;
        self.expanded.clear();
        self.expansion_version = self.expansion_version.wrapping_add(1);
        self.requested.clear();
        self.expand_all = None;
        self.editing = None;
        self.expanded_value = None;
        self.matches_for = None;
        self.auto_name_width = None;
        self.flat_for = None;
        self.menu = None;
    }

    /// The rows changed in place (an edit was applied): the tree reads them again.
    pub fn rows_changed(&mut self) {
        self.flat_for = None;
        self.matches_for = None;
    }
}

/// The settings with the view's own choice of previews applied.
fn effective_settings(state: &TreeState, input: &TreeInput<'_>) -> DisplaySettings {
    let mut settings = input.settings.clone();
    if let Some(previews) = state.previews {
        settings.inline_previews = previews;
    }
    settings
}

/// The node at `steps`, resolved against the rows and the loaded children.
fn resolve<'a>(input: &TreeInput<'a>, steps: &[Step]) -> Option<Node<'a>> {
    let mut rows: &'a [DataRow] = input.rows;
    let mut node: Option<Node<'a>> = None;
    for (at, step) in steps.iter().enumerate() {
        node = Some(match (step, node) {
            (Step::Row(index), None | Some(Node::Group(_))) => Node::Record(rows.get(*index)?),
            (Step::Field(name), Some(Node::Record(row))) => Node::Value(row.fields.get(name)?),
            (Step::Field(name), Some(Node::Value(Value::Map(map)))) => Node::Value(map.get(name)?),
            (Step::Index(index), Some(Node::Value(Value::Array(items)))) => {
                Node::Value(items.get(*index)?)
            }
            (Step::Group(_), Some(Node::Record(_))) => {
                let lazy = input.children.get(steps.get(..=at)?);
                if let Some(Lazy::Rows { rows: loaded, .. }) = lazy {
                    rows = loaded;
                }
                Node::Group(lazy)
            }
            (Step::Status, Some(_)) => Node::Status(input.children.get(steps.get(..at)?)),
            _ => return None,
        });
    }
    node
}

/// Builds the flat list of what is shown: the records, and below each expanded node its
/// children, with each one's place among its siblings.
struct Builder<'a, 'b> {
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
        self.out.push(Flat {
            path: NodePath(self.path.clone()),
            depth,
            kind,
            position: place.0,
            siblings: place.1,
            expandable,
        });
    }

    fn rows(&mut self, rows: &[DataRow], more: More, depth: usize) {
        let status = (more != More::None).then_some(StatusKind::More);
        let total = rows.len().saturating_add(usize::from(status.is_some()));
        for (index, row) in rows.iter().enumerate() {
            self.path.push(Step::Row(index));
            self.record(row, depth, (index.saturating_add(1), total));
            self.path.pop();
        }
        if let Some(status) = status {
            self.status(status, depth, (total, total));
        }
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
            Below::Groups(names) => names.len(),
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
            Some(Lazy::Rows { rows, more }) if rows.is_empty() && *more == More::None => {
                self.status(StatusKind::Empty, child, (1, 1));
            }
            Some(Lazy::Rows { rows, more }) => self.rows(rows, *more, child),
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

/// What a record shows below its fields.
enum Below<'a> {
    Nothing,
    Status(StatusKind),
    Groups(&'a [String]),
}

/// Every node of the tree, `expanded` or, when `None`, all that is loaded.
fn nodes(input: &TreeInput<'_>, expanded: Option<&HashSet<NodePath>>) -> Vec<Flat> {
    let mut builder = Builder {
        input,
        expanded,
        out: Vec::new(),
        path: Vec::new(),
    };
    builder.rows(input.rows, More::None, 0);
    builder.out
}

/// Builds the flat list again when what is expanded, the rows or the loaded children changed.
fn prepare(state: &mut TreeState, input: &TreeInput<'_>) -> bool {
    let rows_seen = state.flat_for.map(|(rows, ..)| rows);
    if rows_seen.is_some_and(|rows| input.rows.len() < rows) {
        state.reloaded();
    }
    let wanted = (
        input.rows.len(),
        input.rows.as_ptr().addr(),
        input.children.version(),
        state.expansion_version,
        input.lazy,
    );
    if state.flat_for == Some(wanted) {
        return false;
    }
    state.flat = nodes(input, Some(&state.expanded));
    state.flat_for = Some(wanted);
    if let Some(path) = &state.focus_path {
        state.focus = state.flat.iter().position(|flat| &flat.path == path);
    }
    if state.focus.is_none_or(|focus| focus >= state.flat.len()) {
        state.focus = None;
    }
    state.anchor = state.anchor.filter(|anchor| *anchor < state.flat.len());
    true
}

/// The name a node shows in the name column.
fn name_of(flat: &Flat, node: Option<&Node<'_>>, input: &TreeInput<'_>) -> String {
    match (flat.path.0.last(), node) {
        (Some(Step::Row(_)), Some(Node::Record(row))) => {
            value::show_id(&row.id, input.settings).text
        }
        // A name is cut as a value is: inert, on one line, at most 1,000 characters (FS-026).
        (Some(Step::Field(name) | Step::Group(name)), _) => previews::one_line(name),
        (Some(Step::Index(index)), _) => format!("[{index}]"),
        (Some(Step::Status), Some(Node::Status(lazy))) => match flat.kind {
            Kind::Status(StatusKind::NotLoaded) => tr!("Not loaded: press Enter to load"),
            Kind::Status(StatusKind::Loading) => tr!("Loading…"),
            Kind::Status(StatusKind::Failed) => match lazy {
                Some(Lazy::Failed(why)) => tr!(
                    "Could not load: {why}. Press Enter to try again.",
                    why = why.as_str()
                ),
                _ => tr!("Could not load. Press Enter to try again."),
            },
            Kind::Status(StatusKind::More) => tr!("More may exist: press Enter to load more"),
            _ => tr!("Nothing here"),
        },
        _ => String::new(),
    }
}

/// The system fields of a record, from the metadata columns the caller named for them.
fn system_values(row: &DataRow, input: &TreeInput<'_>) -> Vec<(SystemField, MetaValue)> {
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

/// The preview that applies: the pattern's, or the app's.
fn effective_preview<'a>(state: &'a TreeState, input: &'a TreeInput<'_>) -> &'a RecordPreview {
    state.preview.as_ref().unwrap_or(input.record_preview)
}

/// Parses the template of the preview that applies, once for each text.
fn refresh_template(state: &mut TreeState, input: &TreeInput<'_>) {
    let RecordPreview::Template(text) = effective_preview(state, input).clone() else {
        state.template = None;
        return;
    };
    if state
        .template
        .as_ref()
        .is_some_and(|(seen, _)| *seen == text)
    {
        return;
    }
    let parsed = Template::parse(&text).ok();
    state.template = Some((text, parsed));
}

/// How a node shows in the value column.
fn shown_of(
    state: &TreeState,
    flat: &Flat,
    node: Option<&Node<'_>>,
    input: &TreeInput<'_>,
    cx: &ShowContext<'_>,
) -> Shown {
    let open = state.expanded.contains(&flat.path);
    match node {
        Some(Node::Value(value)) => {
            if open && matches!(value, Value::Map(_) | Value::Array(_)) {
                let settings = DisplaySettings {
                    inline_previews: false,
                    ..cx.settings.clone()
                };
                value::show(
                    Some(value),
                    &ShowContext {
                        settings: &settings,
                        ..*cx
                    },
                )
            } else {
                value::show(Some(value), cx)
            }
        }
        Some(Node::Record(row)) if !open => {
            let system = system_values(row, input);
            let record = PreviewRecord {
                fields: &row.fields,
                system: &system,
            };
            let template = state
                .template
                .as_ref()
                .and_then(|(_, parsed)| parsed.as_ref());
            let text =
                previews::preview_line(effective_preview(state, input), template, &record, cx)
                    .unwrap_or_default();
            let mut shown = value::show(None, cx);
            shown.text = text;
            shown.accessible = shown.text.clone();
            shown.full_chars = shown.text.chars().count();
            shown
        }
        Some(Node::Group(Some(Lazy::Rows { rows, more }))) => {
            let mut shown = value::show(None, cx);
            shown.text = match more {
                More::None => tr!(
                    one: "{count} record loaded",
                    other: "{count} records loaded",
                    count = rows.len()
                ),
                _ => tr!(
                    one: "{count} record loaded, more may exist",
                    other: "{count} records loaded, more may exist",
                    count = rows.len()
                ),
            };
            shown.accessible = shown.text.clone();
            shown.stand_in = true;
            shown
        }
        _ => {
            let mut shown = value::show(None, cx);
            shown.accessible = String::new();
            shown
        }
    }
}

/// The text Find searches in a node (UX-108): its name and what its value column displays.
fn searched_text(
    state: &TreeState,
    flat: &Flat,
    input: &TreeInput<'_>,
    cx: &ShowContext<'_>,
) -> String {
    let node = resolve(input, &flat.path.0);
    let name = name_of(flat, node.as_ref(), input);
    // A map or an array is searched by its name only: what it holds is searched at the nodes
    // below it, so each loaded value counts once.
    let shown = match &node {
        Some(Node::Value(Value::Map(_) | Value::Array(_))) => String::new(),
        Some(Node::Value(value)) => value::display_text(Some(value), cx),
        _ => shown_of(state, flat, node.as_ref(), input, cx).text,
    };
    if shown.is_empty() {
        name
    } else {
        format!("{name}\t{shown}")
    }
}

/// Finds again when the text, the rows or the loaded children changed (UX-108). Every loaded
/// node is searched, those under collapsed nodes too.
fn refresh_matches(
    state: &mut TreeState,
    input: &TreeInput<'_>,
    cx: &ShowContext<'_>,
    changed: bool,
) -> bool {
    if !state.find.open || state.find.query.is_empty() {
        let had = !state.matches.is_empty();
        state.matches.clear();
        state.matches_for = None;
        return had;
    }
    let key = (
        state.find.query.clone(),
        state.find.match_case,
        input.rows.len(),
        input.rows.as_ptr().addr(),
        input.children.version(),
        state.previews,
    );
    if !changed && state.matches_for.as_ref() == Some(&key) {
        return false;
    }
    let all = nodes(input, None);
    state.matches = all
        .iter()
        .filter(|flat| !matches!(flat.kind, Kind::Status(_)))
        .filter(|flat| {
            find::matches(
                &searched_text(state, flat, input, cx),
                &state.find.query,
                state.find.match_case,
            )
        })
        .map(|flat| flat.path.clone())
        .collect();
    state.matches_for = Some(key);
    if state.find.current >= state.matches.len() {
        state.find.current = 0;
    }
    true
}

/// Opens every node above `path`, so that it is shown, and moves the keyboard to it.
fn reveal(state: &mut TreeState, path: &NodePath) {
    for end in 1..path.0.len() {
        if let Some(prefix) = path.0.get(..end)
            && !state.expanded.contains(prefix)
        {
            state.expanded.insert(NodePath(prefix.to_vec()));
            state.expansion_version = state.expansion_version.wrapping_add(1);
        }
    }
    state.focus_path = Some(path.clone());
    state.selected = BTreeSet::from([path.clone()]);
    state.flat_for = None;
    state.focus = None;
}

/// "N rows loaded", whether more exist, the count when one was taken, and how many nodes are
/// shown (UX-128).
fn loaded_text(input: &TreeInput<'_>, state: &TreeState) -> String {
    let loaded = input.rows.len();
    let mut text = match input.more {
        More::None => tr!(one: "{count} row loaded", other: "{count} rows loaded", count = loaded),
        More::MayExist => tr!(
            one: "{count} row loaded, more may exist",
            other: "{count} rows loaded, more may exist",
            count = loaded
        ),
        More::Exist => tr!(
            one: "{count} row loaded, more exist",
            other: "{count} rows loaded, more exist",
            count = loaded
        ),
    };
    if let Some(count) = input.count {
        text = tr!(
            "{loaded} of {total} counted",
            loaded = text,
            total = count.to_string()
        );
    }
    text = tr!(
        one: "{loaded}; {count} item shown",
        other: "{loaded}; {count} items shown",
        count = state.flat.len(),
        loaded = text
    );
    let selected = state.selected.len();
    if selected > 1 {
        text = tr!(
            "{loaded}; {selected} selected",
            loaded = text,
            selected = selected.to_string()
        );
    }
    text
}

/// Draws the tree and returns what the user asked for that the caller carries out.
pub fn tree(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    state: &mut TreeState,
    input: &TreeInput<'_>,
) -> Vec<TreeAction> {
    let id = ui.make_persistent_id(id_salt);
    let mut actions = Vec::new();
    let rebuilt = prepare(state, input);
    refresh_template(state, input);
    let settings = effective_settings(state, input);
    let cx = ShowContext {
        settings: &settings,
        this: input.this,
        system: input.system,
    };
    if rebuilt || state.auto_name_width.is_none() {
        state.auto_name_width = Some(auto_name_width(ui, state, input));
    }
    ui.vertical(|ui| {
        toolbar(ui, state, input);
        let find_events = find::find_bar(ui, &mut state.find, state.matches.len());
        let before = state.matches.len();
        if refresh_matches(state, input, &cx, find_events.changed) && state.matches.len() != before
        {
            ui.ctx().request_repaint();
        }
        if (find_events.moved || find_events.changed)
            && let Some(path) = state.matches.get(state.find.current).cloned()
        {
            reveal(state, &path);
            prepare(state, input);
            if let Some(position) = state.focus {
                state.anchor = Some(position);
                state.scroll_to = Some(position);
            }
        }
        if find_events.closed {
            state.focus_tree = true;
        }
        expand_all_progress(ui, state, input, &mut actions);
        notices(ui, state);
        body(ui, id, state, input, &cx, &mut actions);
    });
    menus(ui, id, state, input, &cx, &mut actions);
    expand_popover(ui, id, state, input, &cx);
    actions
}

/// The automatic width of the name column (UX-208): the widest name of the first nodes shown,
/// with its indentation and marks.
fn auto_name_width(ui: &Ui, state: &TreeState, input: &TreeInput<'_>) -> f32 {
    let font = input.settings.data_font_id();
    let marks = tokens::icon::XS + space::XS + tokens::icon::XS + space::XS + space::S + space::S;
    let mut widest = 0.0_f32;
    ui.fonts_mut(|fonts| {
        for flat in state.flat.iter().take(TREE_MEASURED_NODES) {
            let node = resolve(input, &flat.path.0);
            let name = name_of(flat, node.as_ref(), input);
            let mut width = TREE_INDENT * flat.depth as f32 + marks;
            for character in name.chars() {
                width += fonts.glyph_width(&font, character);
                if width > TREE_NAME_MAX {
                    break;
                }
            }
            widest = widest.max(width);
            if widest >= TREE_NAME_MAX {
                break;
            }
        }
    });
    widest.clamp(TREE_NAME_MIN, TREE_NAME_MAX)
}

/// The toolbar: Find, previews of maps and arrays, the record preview, Select across parents,
/// and what is loaded.
fn toolbar(ui: &mut Ui, state: &mut TreeState, input: &TreeInput<'_>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::S;
        if Button::new(tr!("Find"))
            .icon(Icon::Search)
            .show(ui)
            .clicked()
        {
            state.find.open();
        }
        let mut previews = state.previews.unwrap_or(input.settings.inline_previews);
        if choice::checkbox(ui, &mut previews, &tr!("Previews"), false, None).changed() {
            state.previews = Some(previews);
        }
        let preview = Button::new(tr!("Record preview…")).icon(Icon::Eye).show(ui);
        if preview.clicked() {
            open_preview_menu(state, input, preview.rect);
        }
        let mut across = state.across_parents;
        if choice::checkbox(ui, &mut across, &tr!("Select across parents"), false, None).changed() {
            state.across_parents = across;
            if !across {
                keep_one_parent(state);
            }
        }
        let status = ui.label(loaded_text(input, state));
        a11y::node(&status, |node| {
            node.set_role(Role::Status);
            node.set_live(Live::Polite);
        });
    });
}

/// With **Select across parents** off, keeps only the selected nodes of the focused node's
/// parent, or of the first selected node's.
fn keep_one_parent(state: &mut TreeState) {
    let parent = state
        .focus
        .and_then(|focus| state.flat.get(focus))
        .map(|flat| flat.path.parent().to_vec())
        .or_else(|| {
            state
                .selected
                .iter()
                .next()
                .map(|path| path.parent().to_vec())
        });
    if let Some(parent) = parent {
        state
            .selected
            .retain(|path| path.parent() == parent.as_slice());
    }
}

/// Opens the choice of preview, with the preview that applies in it.
fn open_preview_menu(state: &mut TreeState, input: &TreeInput<'_>, at: Rect) {
    let current = effective_preview(state, input).clone();
    state.draft = match current {
        RecordPreview::None => PreviewDraft::default(),
        RecordPreview::Whole => PreviewDraft {
            mode: PreviewMode::Whole.index(),
            ..PreviewDraft::default()
        },
        RecordPreview::Fields(paths) => PreviewDraft {
            mode: PreviewMode::Fields.index(),
            fields: paths
                .iter()
                .map(FieldPath::format)
                .collect::<Vec<_>>()
                .join(", "),
            ..PreviewDraft::default()
        },
        RecordPreview::Template(text) => PreviewDraft {
            mode: PreviewMode::Template.index(),
            template: text,
            ..PreviewDraft::default()
        },
    };
    state.menu = Some(Menu::Preview { at });
    state.focus_menu = true;
}

/// The notices of the view: the last thing done.
fn notices(ui: &mut Ui, state: &TreeState) {
    if let Some(notice) = &state.notice {
        value::outside_label(ui, notice);
    }
}

/// The requests Expand all needs below its node: records whose groups and groups whose
/// records are not loaded, not asked for already.
fn to_load(
    state: &TreeState,
    input: &TreeInput<'_>,
    all: &[Flat],
    root: &NodePath,
) -> Vec<NodePath> {
    if !input.lazy {
        return Vec::new();
    }
    all.iter()
        .filter(|flat| flat.path.0.starts_with(&root.0))
        .filter(|flat| matches!(flat.kind, Kind::Record | Kind::Group))
        .filter(|flat| input.children.get(&flat.path.0).is_none())
        .filter(|flat| !state.requested.contains(&flat.path))
        .map(|flat| flat.path.clone())
        .collect()
}

/// Expand all on the node at `root` (UX-208): every node below it expanded, and what is not
/// loaded asked for, unless that needs more requests than the setting allows: then it asks.
fn expand_all(state: &mut TreeState, root: NodePath) {
    state.expand_all = Some(ExpandAll {
        root,
        asking: None,
        seen: None,
    });
    state.notice = None;
}

/// Carries an Expand all on as children arrive, and shows its question or its progress.
fn expand_all_progress(
    ui: &mut Ui,
    state: &mut TreeState,
    input: &TreeInput<'_>,
    actions: &mut Vec<TreeAction>,
) {
    let Some(mut job) = state.expand_all.clone() else {
        return;
    };
    if job.asking.is_none() && job.seen != Some(input.children.version()) {
        job.seen = Some(input.children.version());
        let all = nodes(input, None);
        let mut opened = false;
        for flat in &all {
            if flat.expandable
                && flat.path.0.starts_with(&job.root.0)
                && !state.expanded.contains(&flat.path)
            {
                state.expanded.insert(flat.path.clone());
                opened = true;
            }
        }
        if opened {
            state.expansion_version = state.expansion_version.wrapping_add(1);
        }
        let needed = to_load(state, input, &all, &job.root);
        let loading = all.iter().any(|flat| {
            flat.path.0.starts_with(&job.root.0)
                && matches!(input.children.get(&flat.path.0), Some(Lazy::Loading))
        }) || needed.is_empty()
            && state.requested.iter().any(|path| {
                path.0.starts_with(&job.root.0) && input.children.get(&path.0).is_none()
            });
        let limit = input
            .expand_all_requests
            .clamp(EXPAND_ALL_REQUESTS_MIN, EXPAND_ALL_REQUESTS_MAX);
        if needed.len() > usize::try_from(limit).unwrap_or(usize::MAX) {
            job.asking = Some(needed);
        } else if !needed.is_empty() {
            state.requested.extend(needed.iter().cloned());
            actions.push(TreeAction::LoadChildren(needed));
        } else if !loading {
            state.expand_all = None;
            state.notice = Some(tr!(
                "Expanded every node below; everything below is loaded."
            ));
            return;
        }
    }
    let mut decided = None;
    ui.horizontal_wrapped(|ui| {
        if let Some(asking) = &job.asking {
            let limit = input
                .expand_all_requests
                .clamp(EXPAND_ALL_REQUESTS_MIN, EXPAND_ALL_REQUESTS_MAX);
            feedback::banner(
                ui,
                Status::Warning,
                &tr!(
                    one: "Expand all needs {count} request to load what is not loaded yet, more than the {limit} it sends without asking. Deeper levels may need more.",
                    other: "Expand all needs {count} requests to load what is not loaded yet, more than the {limit} it sends without asking. Deeper levels may need more.",
                    count = asking.len(),
                    limit = limit.to_string()
                ),
                None,
            );
            if Button::primary(tr!("Load them")).show(ui).clicked() {
                decided = Some(true);
            }
            if Button::new(tr!("Cancel")).show(ui).clicked() {
                decided = Some(false);
            }
        } else {
            let said = ui.label(tr!("Expanding all: loading what is below…"));
            a11y::node(&said, |node| {
                node.set_role(Role::Status);
                node.set_live(Live::Polite);
            });
            if Button::new(tr!("Cancel expand all")).show(ui).clicked() {
                decided = Some(false);
            }
        }
    });
    match decided {
        Some(true) => {
            if let Some(asking) = job.asking.take() {
                state.requested.extend(asking.iter().cloned());
                actions.push(TreeAction::LoadChildren(asking));
            }
            state.expand_all = Some(job);
        }
        Some(false) => {
            state.expand_all = None;
            actions.push(TreeAction::CancelLoads);
            state.notice = Some(tr!("Expand all cancelled; what loaded is kept."));
        }
        None => state.expand_all = Some(job),
    }
}

/// Collapse all on the node at `root` (UX-208): it and every node below it.
fn collapse_all(state: &mut TreeState, root: &NodePath) {
    let before = state.expanded.len();
    state.expanded.retain(|path| !path.0.starts_with(&root.0));
    if state.expanded.len() != before {
        state.expansion_version = state.expansion_version.wrapping_add(1);
    }
}

/// Opens or closes the node at `position`, asking for its children when it has to load them.
fn set_open(
    state: &mut TreeState,
    input: &TreeInput<'_>,
    position: usize,
    open: bool,
    actions: &mut Vec<TreeAction>,
) {
    let Some(flat) = state.flat.get(position).cloned() else {
        return;
    };
    if !flat.expandable {
        return;
    }
    if open {
        state.expand(flat.path.clone());
        ask_children(state, input, &flat, actions);
    } else {
        state.collapse(&flat.path.0);
    }
}

/// Asks for a record's or a group's children when they are not loaded.
fn ask_children(
    state: &mut TreeState,
    input: &TreeInput<'_>,
    flat: &Flat,
    actions: &mut Vec<TreeAction>,
) {
    if input.lazy
        && matches!(flat.kind, Kind::Record | Kind::Group)
        && input.children.get(&flat.path.0).is_none()
        && state.requested.insert(flat.path.clone())
    {
        actions.push(TreeAction::LoadChildren(vec![flat.path.clone()]));
    }
}

/// What Enter does on a status line: load what it says is not loaded, again after a failure,
/// or more records.
fn activate_status(state: &mut TreeState, flat: &Flat, actions: &mut Vec<TreeAction>) {
    let parent = NodePath(flat.path.parent().to_vec());
    match flat.kind {
        Kind::Status(StatusKind::More) => actions.push(TreeAction::LoadMore(parent)),
        Kind::Status(StatusKind::NotLoaded | StatusKind::Failed) => {
            state.requested.insert(parent.clone());
            actions.push(TreeAction::LoadChildren(vec![parent]));
        }
        _ => {}
    }
}

/// The geometry of the rows.
struct Geometry {
    row_height: f32,
    name_width: f32,
}

/// The header, the visible nodes, the keyboard and the pointer (UX-110, UX-128).
#[allow(
    clippy::too_many_lines,
    reason = "one pass over the visible nodes and their input"
)]
fn body(
    ui: &mut Ui,
    id: Id,
    state: &mut TreeState,
    input: &TreeInput<'_>,
    cx: &ShowContext<'_>,
    actions: &mut Vec<TreeAction>,
) {
    let look = Look::of(ui.ctx());
    let width_now = state
        .name_width
        .or(state.auto_name_width)
        .unwrap_or(TREE_NAME_MIN)
        .clamp(TREE_NAME_MIN, TREE_NAME_MAX)
        // The value column keeps its least width: a narrow pane narrows the names first.
        .min((ui.available_width() - COLUMN_MIN).max(TREE_NAME_MIN));
    let geometry = Geometry {
        row_height: look.row_height(),
        name_width: width_now,
    };
    header(ui, id, state, input, &geometry, actions);
    let palette = *Palette::of(ui.visuals().dark_mode);
    let tree_id = id.with(ident!("tree"));
    let count = state.flat.len();
    ScrollArea::vertical()
        .id_salt(id.with(ident!("scroll")))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            ui.set_min_size(Vec2::new(
                viewport.width().max(geometry.name_width + COLUMN_MIN),
                geometry.row_height * count as f32,
            ));
            let origin = ui.min_rect().min;
            let screen = viewport.translate(origin.to_vec2());
            state.page_rows = ((screen.height() / geometry.row_height).floor() as usize).max(1);
            let first = (viewport.min.y.max(0.0) / geometry.row_height).floor() as usize;
            let last = ((viewport.max.y.max(0.0) / geometry.row_height).ceil() as usize)
                .saturating_add(1)
                .min(count);
            let first = first.min(last);

            let response = ui.interact(screen, tree_id, Sense::click_and_drag());
            if state.focus_tree {
                response.request_focus();
                state.focus_tree = false;
            }
            if response.has_focus() {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        tree_id,
                        egui::EventFilter {
                            tab: false,
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            escape: true,
                        },
                    );
                });
            }
            let description = loaded_text(input, state);
            let label = input.label.to_owned();
            a11y::node(&response, |node| {
                node.set_role(Role::Tree);
                node.set_label(label.as_str());
                node.set_description(description.as_str());
                node.set_row_count(count);
            });

            let painter = ui.painter().with_clip_rect(screen);
            let font = cx.settings.data_font_id();
            let current = state.matches.get(state.find.current).cloned();
            let visible_matches: HashSet<NodePath> = if state.matches.is_empty() {
                HashSet::new()
            } else {
                state
                    .flat
                    .get(first..last)
                    .unwrap_or_default()
                    .iter()
                    .filter(|flat| state.matches.contains(&flat.path))
                    .map(|flat| flat.path.clone())
                    .collect()
            };
            for position in first..last {
                let Some(flat) = state.flat.get(position).cloned() else {
                    continue;
                };
                let node = resolve(input, &flat.path.0);
                let top = origin.y + geometry.row_height * position as f32;
                let row_rect = Rect::from_min_max(
                    Pos2::new(screen.min.x, top),
                    Pos2::new(screen.max.x, top + geometry.row_height),
                );
                let selected = state.selected.contains(&flat.path);
                let fill = if selected {
                    palette.selected
                } else if response.hovered()
                    && response
                        .hover_pos()
                        .is_some_and(|pointer| row_rect.contains(pointer))
                {
                    palette.hover
                } else {
                    palette.surface
                };
                painter.rect_filled(row_rect, 0.0, fill);
                let open = state.expanded.contains(&flat.path);
                let name = name_of(&flat, node.as_ref(), input);
                let name_rect = Rect::from_min_max(
                    row_rect.min,
                    Pos2::new(row_rect.min.x + geometry.name_width, row_rect.max.y),
                );
                paint_name(
                    &painter.with_clip_rect(name_rect.intersect(screen)),
                    ui.ctx(),
                    name_rect,
                    &flat,
                    open,
                    &name,
                    &font,
                    &palette,
                );
                let value_rect =
                    Rect::from_min_max(Pos2::new(name_rect.max.x, row_rect.min.y), row_rect.max);
                let mut shown = shown_of(state, &flat, node.as_ref(), input, cx);
                value::mark_missing_glyphs(ui.ctx(), &font, &mut shown);
                let elided = paint_value(
                    &painter.with_clip_rect(value_rect.intersect(screen)),
                    value_rect,
                    &shown,
                    &font,
                    &palette,
                    cx.settings.grid_lines,
                );
                if elided && !shown.cut {
                    shown.accessible = value::cut_accessible(&shown.text, shown.full_chars);
                }
                if visible_matches.contains(&flat.path) {
                    let (ink, width) = if current.as_ref() == Some(&flat.path) {
                        (CURRENT_MATCH.color(&palette), stroke::STRIPE)
                    } else {
                        (MATCH_FRAME.color(&palette), stroke::HAIRLINE)
                    };
                    painter.rect_stroke(
                        row_rect.shrink(width),
                        0.0,
                        Stroke::new(width, ink),
                        StrokeKind::Inside,
                    );
                }
                if state.focus == Some(position) && response.has_focus() {
                    crate::focus::paint(
                        &painter,
                        row_rect.shrink(stroke::MARK + tokens::focus::OFFSET),
                        &palette,
                    );
                }
                if state.editing.as_ref() == Some(&flat.path) {
                    painter.rect_stroke(
                        value_rect,
                        0.0,
                        Stroke::new(stroke::MARK, SELECTED_EDGE_INK.color(&palette)),
                        StrokeKind::Inside,
                    );
                }
                if selected {
                    painter.rect_filled(
                        Rect::from_min_size(
                            row_rect.min,
                            Vec2::new(SELECTED_EDGE, geometry.row_height),
                        ),
                        0.0,
                        SELECTED_EDGE_INK.color(&palette),
                    );
                }
                // The node, as the tree pattern tells it to assistive technology.
                let item_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt((ident!("node"), position))
                        .max_rect(row_rect.intersect(screen))
                        .accessibility_parent(tree_id),
                );
                let item = item_ui.interact(
                    row_rect.intersect(screen),
                    tree_id.with((ident!("node"), position)),
                    Sense::hover(),
                );
                let kind_name = match (&flat.kind, &node) {
                    (Kind::Record, _) => Some(input.record_kind.to_owned()),
                    (Kind::Group, _) => Some(input.group_kind.to_owned()),
                    (Kind::Value, Some(Node::Value(value))) => Some(type_name(value.kind())),
                    _ => None,
                };
                let tooltip = shown.tooltip();
                let accessible = shown.accessible.clone();
                let bounds = a11y::bounds(item.rect);
                let flat_for_node = flat.clone();
                a11y::node(&item, |node| {
                    node.set_role(Role::TreeItem);
                    node.set_bounds(bounds);
                    node.set_label(name.as_str());
                    if !accessible.is_empty() {
                        node.set_value(accessible.as_str());
                    }
                    node.set_level(flat_for_node.depth.saturating_add(1));
                    node.set_position_in_set(flat_for_node.position);
                    node.set_size_of_set(flat_for_node.siblings);
                    node.set_row_index(position);
                    if flat_for_node.expandable {
                        node.set_expanded(open);
                    }
                    if selected {
                        node.set_selected(true);
                    }
                    let mut description = Vec::new();
                    if let Some(kind) = &kind_name {
                        description.push(kind.clone());
                    }
                    if let Some(tooltip) = &tooltip {
                        description.push(tooltip.clone());
                    }
                    if !description.is_empty() {
                        node.set_description(description.join(". "));
                    }
                });
                if let Some(tooltip) = tooltip
                    && item.hovered()
                {
                    item.show_tooltip_text(tooltip);
                }
            }
            if count == 0 {
                painter.text(
                    Pos2::new(screen.min.x + space::M, screen.min.y + space::M),
                    Align2::LEFT_TOP,
                    tr!("No rows loaded"),
                    Type::Small.font(),
                    STAND_IN_TEXT.color(&palette),
                );
            }
            if let Some(position) = state.scroll_to.take() {
                let top = origin.y + geometry.row_height * position as f32;
                ui.scroll_to_rect(
                    Rect::from_min_max(
                        Pos2::new(screen.min.x, top),
                        Pos2::new(
                            screen.min.x + geometry.name_width,
                            top + geometry.row_height,
                        ),
                    ),
                    None,
                );
            }
            pointer(ui, state, input, &geometry, origin, &response, actions);
            if response.has_focus() {
                keyboard(ui, state, input, actions);
            }
        });
}

/// The header: the name column, its grip that resizes it, and the value column, whose menu
/// chooses the record preview (UX-208, UX-209).
fn header(
    ui: &mut Ui,
    id: Id,
    state: &mut TreeState,
    input: &TreeInput<'_>,
    geometry: &Geometry,
    actions: &mut Vec<TreeAction>,
) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let (band, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), geometry.row_height),
        Sense::hover(),
    );
    let painter = ui.painter().with_clip_rect(band);
    painter.rect_filled(band, 0.0, palette.raised);
    let name_rect = Rect::from_min_max(
        band.min,
        Pos2::new(band.min.x + geometry.name_width, band.max.y),
    );
    let value_rect = Rect::from_min_max(Pos2::new(name_rect.max.x, band.min.y), band.max);
    for (rect, title) in [
        (
            name_rect,
            tr!(context: "the tree's column of names", "Name"),
        ),
        (
            value_rect,
            tr!(context: "the tree's column of values", "Value"),
        ),
    ] {
        painter.text(
            Pos2::new(rect.min.x + space::S, rect.center().y),
            Align2::LEFT_CENTER,
            title.clone(),
            Type::Small.font(),
            HEADER_TEXT.color(&palette),
        );
        let cell = ui.interact(
            rect.intersect(band),
            id.with((ident!("header"), title.as_str())),
            Sense::click(),
        );
        let bounds = a11y::bounds(cell.rect);
        a11y::node(&cell, |node| {
            node.set_role(Role::ColumnHeader);
            node.set_bounds(bounds);
            node.set_label(title.as_str());
        });
        if rect == value_rect && cell.secondary_clicked() {
            open_preview_menu(state, input, rect);
        }
    }
    painter.vline(
        name_rect.max.x,
        band.y_range(),
        Stroke::new(stroke::HAIRLINE, palette.border),
    );
    // The grip on the name column's right edge: dragged to resize, double-clicked for the
    // automatic width (UX-208).
    let grip = Rect::from_min_max(
        Pos2::new(name_rect.max.x - RESIZE_GRIP, band.min.y),
        Pos2::new(name_rect.max.x + RESIZE_GRIP, band.max.y),
    );
    let grip_response = ui.interact(
        grip,
        id.with(ident!("name-grip")),
        Sense::CLICK | Sense::DRAG,
    );
    if grip_response.hovered() || grip_response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
    }
    a11y::node(&grip_response, |node| node.set_hidden());
    if grip_response.double_clicked() {
        state.name_width = None;
        actions.push(TreeAction::NameWidth(None));
    } else if grip_response.dragged() {
        let width = (geometry.name_width + grip_response.drag_delta().x)
            .clamp(TREE_NAME_MIN, TREE_NAME_MAX);
        if state.name_width != Some(width) {
            state.name_width = Some(width);
            actions.push(TreeAction::NameWidth(Some(width)));
        }
    }
}

/// Paints a node's name: indentation, the disclosure mark of a node that opens, the icon of a
/// record or a group, and the name, cut to the column.
#[allow(clippy::too_many_arguments, reason = "the parts of one painted line")]
fn paint_name(
    painter: &egui::Painter,
    ctx: &egui::Context,
    rect: Rect,
    flat: &Flat,
    open: bool,
    name: &str,
    font: &FontId,
    palette: &Palette,
) {
    let icons = FontId::new(tokens::icon::XS, crate::fonts::icons());
    let mut left = rect.min.x + space::S + TREE_INDENT * flat.depth as f32;
    if flat.expandable {
        let mark = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        painter.text(
            Pos2::new(left, rect.center().y),
            Align2::LEFT_CENTER,
            mark.glyph().to_string(),
            icons.clone(),
            TYPE_ICON.color(palette),
        );
    }
    left += tokens::icon::XS + space::XS;
    let icon = match flat.kind {
        Kind::Record => Some(Icon::File),
        Kind::Group => Some(Icon::Folder),
        _ => None,
    };
    if let Some(icon) = icon {
        painter.text(
            Pos2::new(left, rect.center().y),
            Align2::LEFT_CENTER,
            icon.glyph().to_string(),
            icons,
            TYPE_ICON.color(palette),
        );
        left += tokens::icon::XS + space::XS;
    }
    let color = if matches!(flat.kind, Kind::Status(_)) {
        STAND_IN_TEXT.color(palette)
    } else {
        CELL_TEXT.color(palette)
    };
    let (drawn, _) = value::drawable(ctx, font, name);
    let mut job =
        egui::text::LayoutJob::single_section(drawn, egui::TextFormat::simple(font.clone(), color));
    job.wrap = egui::text::TextWrapping {
        max_width: (rect.max.x - left - space::S).max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some(firecraft_model::outside::ELLIPSIS),
    };
    let galley = painter.layout_job(job);
    let y = rect.center().y - galley.size().y * shape::HALF;
    painter.galley(Pos2::new(left, y), galley, color);
}

/// Paints a node's value as a table cell paints it: the type icon, the text cut to the width
/// with an ellipsis, the mark of a value shown approximately, the grid line. Returns whether
/// the width cut the text.
fn paint_value(
    painter: &egui::Painter,
    rect: Rect,
    shown: &Shown,
    font: &FontId,
    palette: &Palette,
    grid_lines: bool,
) -> bool {
    let inner = rect.shrink2(Vec2::new(space::S, 0.0));
    let mut left = inner.min.x;
    if let Some(kind) = shown.kind {
        painter.text(
            Pos2::new(left, inner.center().y),
            Align2::LEFT_CENTER,
            DataIcon::of(kind).glyph().to_string(),
            FontId::new(tokens::icon::XS, crate::fonts::icons()),
            TYPE_ICON.color(palette),
        );
        left += tokens::icon::XS + space::XS;
    }
    let mark_width = if shown.approximate.is_empty() {
        0.0
    } else {
        tokens::icon::XS + space::XS
    };
    let color = if shown.stand_in {
        STAND_IN_TEXT.color(palette)
    } else {
        CELL_TEXT.color(palette)
    };
    let mut job = egui::text::LayoutJob::single_section(
        shown.text.clone(),
        egui::TextFormat::simple(font.clone(), color),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: (inner.max.x - left - mark_width).max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some(firecraft_model::outside::ELLIPSIS),
    };
    let galley = painter.layout_job(job);
    let elided = galley.elided;
    let y = inner.center().y - galley.size().y * shape::HALF;
    painter.galley(Pos2::new(left, y), galley, color);
    if !shown.approximate.is_empty() {
        painter.text(
            Pos2::new(inner.max.x, inner.center().y),
            Align2::RIGHT_CENTER,
            DataIcon::Approximate.glyph().to_string(),
            FontId::new(tokens::icon::XS, crate::fonts::icons()),
            APPROXIMATE_MARK.color(palette),
        );
    }
    if grid_lines {
        let line = Stroke::new(stroke::HAIRLINE, palette.border);
        let inset = stroke::HAIRLINE * shape::HALF;
        painter.hline(rect.x_range(), rect.max.y - inset, line);
    }
    elided
}

/// The nodes from `low` to `high` that a range may select: all of them across parents, else
/// those of `anchor`'s parent (UX-218).
fn range(state: &TreeState, anchor: usize, low: usize, high: usize) -> BTreeSet<NodePath> {
    let parent = state
        .flat
        .get(anchor)
        .map(|flat| flat.path.parent().to_vec());
    state
        .flat
        .get(low..=high)
        .unwrap_or_default()
        .iter()
        .filter(|flat| !matches!(flat.kind, Kind::Status(_)))
        .filter(|flat| state.across_parents || parent.as_deref() == Some(flat.path.parent()))
        .map(|flat| flat.path.clone())
        .collect()
}

/// How a key that moves the focus treats the selection.
#[derive(Clone, Copy)]
enum Moving {
    /// The focused node alone is selected.
    Select,
    /// The selection runs from the anchor to the focused node.
    Extend,
    /// The selection stays as it is.
    FocusOnly,
}

/// A click on a node, with the modifiers held (UX-104, UX-218).
fn click(state: &mut TreeState, position: usize, modifiers: Modifiers) {
    let Some(path) = state.flat.get(position).map(|flat| flat.path.clone()) else {
        return;
    };
    if modifiers.shift
        && let Some(anchor) = state.anchor
    {
        state.selected = range(state, anchor, anchor.min(position), anchor.max(position));
    } else if modifiers.command {
        let same_parent = state
            .selected
            .iter()
            .all(|selected| selected.parent() == path.parent());
        if state.across_parents || same_parent {
            if !state.selected.remove(&path) {
                state.selected.insert(path.clone());
            }
        } else {
            // Without Select across parents, a node of another parent starts the selection
            // again (UX-218).
            state.selected = BTreeSet::from([path.clone()]);
        }
        state.anchor = Some(position);
    } else {
        state.selected = BTreeSet::from([path.clone()]);
        state.anchor = Some(position);
    }
    state.focus = Some(position);
    state.focus_path = Some(path);
}

/// The pointer on the nodes: a click selects, with Shift a range and with `Mod` a toggle; a
/// click on the disclosure mark or a double click on a node that opens opens or closes it; a
/// double click on a value edits it; a secondary click opens the node's menu; a drag selects a
/// rectangle of nodes, which Escape cancels (UX-104, UX-207, UX-211, UX-218).
fn pointer(
    ui: &Ui,
    state: &mut TreeState,
    input: &TreeInput<'_>,
    geometry: &Geometry,
    origin: Pos2,
    response: &egui::Response,
    actions: &mut Vec<TreeAction>,
) {
    let count = state.flat.len();
    let at = |pointer: Pos2| -> Option<usize> {
        let y = pointer.y - origin.y;
        if y < 0.0 {
            return None;
        }
        let position = (y / geometry.row_height).floor() as usize;
        (position < count).then_some(position)
    };
    let modifiers = ui.input(|input| input.modifiers);
    if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && let Some(position) = at(pointer)
    {
        let on_mark = state.flat.get(position).is_some_and(|flat| {
            let left = origin.x + space::S + TREE_INDENT * flat.depth as f32;
            flat.expandable && pointer.x >= left && pointer.x < left + tokens::icon::XS + space::XS
        });
        if on_mark {
            let open = state
                .flat
                .get(position)
                .is_some_and(|flat| state.expanded.contains(&flat.path));
            set_open(state, input, position, !open, actions);
        } else {
            click(state, position, modifiers);
        }
    }
    if response.double_clicked()
        && let Some(position) = response.interact_pointer_pos().and_then(at)
    {
        activate(state, input, position, actions);
    }
    if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && let Some(position) = at(pointer)
    {
        let path = state.flat.get(position).map(|flat| flat.path.clone());
        if path.is_some_and(|path| !state.selected.contains(&path)) {
            click(state, position, Modifiers::NONE);
        }
        state.menu = Some(Menu::Node {
            position,
            at: Rect::from_min_size(pointer, Vec2::ZERO),
            keyboard: false,
        });
    }
    // The rectangle (UX-207), from where the button went down.
    if response.drag_started()
        && let Some(position) = ui
            .input(|input| input.pointer.press_origin())
            .or_else(|| response.interact_pointer_pos())
            .and_then(at)
    {
        state.drag = Some((position, state.selected.clone()));
    }
    if let Some((from, before)) = state.drag.clone() {
        if ui.input(|input| input.key_pressed(Key::Escape)) {
            state.selected = before;
            state.drag = None;
            return;
        }
        if let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) {
            let to = (((pointer.y - origin.y).max(0.0) / geometry.row_height).floor() as usize)
                .min(count.saturating_sub(1));
            let mut selected = if modifiers.command {
                before.clone()
            } else {
                BTreeSet::new()
            };
            selected.extend(range(state, from, from.min(to), from.max(to)));
            state.selected = selected;
            state.focus = Some(to);
            state.focus_path = state.flat.get(to).map(|flat| flat.path.clone());
            state.anchor = Some(from);
            let palette = *Palette::of(ui.visuals().dark_mode);
            let top = origin.y + geometry.row_height * from.min(to) as f32;
            let bottom = origin.y + geometry.row_height * from.max(to).saturating_add(1) as f32;
            ui.painter().rect_stroke(
                Rect::from_min_max(
                    Pos2::new(response.rect.min.x, top),
                    Pos2::new(response.rect.max.x, bottom),
                ),
                0.0,
                Stroke::new(stroke::MARK, SELECTED_EDGE_INK.color(&palette)),
                StrokeKind::Inside,
            );
        }
        if response.drag_stopped()
            || !response.dragged() && ui.input(|input| input.pointer.any_released())
        {
            state.drag = None;
        }
    }
}

/// What Enter or a double click does on a node: edit a value where it may be edited, load what
/// a status line says, or open or close the node.
fn activate(
    state: &mut TreeState,
    input: &TreeInput<'_>,
    position: usize,
    actions: &mut Vec<TreeAction>,
) {
    let Some(flat) = state.flat.get(position).cloned() else {
        return;
    };
    match flat.kind {
        Kind::Status(_) => activate_status(state, &flat, actions),
        Kind::Value if editable(input, &flat.path).is_ok() => {
            start_edit(state, input, &flat.path, actions)
        }
        _ if flat.expandable => {
            let open = state.expanded.contains(&flat.path);
            set_open(state, input, position, !open, actions);
        }
        _ => {}
    }
}

/// Whether the value at `path` may be edited in place, under the table's rules (UX-211,
/// UX-105, FS-094): the service allows it, the value is a scalar reached through maps only, and
/// neither it nor a map around it is a value FireCraft does not edit. Otherwise why not.
fn editable(
    input: &TreeInput<'_>,
    path: &NodePath,
) -> Result<(NodePath, usize, FieldPath), String> {
    if !input.editable {
        return Err(tr!("This view's values cannot be edited."));
    }
    let Some((record, row, Some(column))) = path.cell() else {
        return Err(tr!(
            "Values inside an array are edited in the inspector, not in the tree."
        ));
    };
    for end in record.0.len().saturating_add(1)..=path.0.len() {
        if let Some(Node::Value(value)) = path.0.get(..end).and_then(|steps| resolve(input, steps))
        {
            if value.is_read_only() {
                return Err(tr!(
                    "This value is read-only: FireCraft carries it unchanged."
                ));
            }
            if end == path.0.len() && matches!(value, Value::Array(_) | Value::Map(_)) {
                return Err(tr!(
                    "Maps and arrays are edited in the inspector, not in place."
                ));
            }
        }
    }
    Ok((record, row, column))
}

/// Starts editing the value at `path` with the table's edit action (UX-211).
fn start_edit(
    state: &mut TreeState,
    input: &TreeInput<'_>,
    path: &NodePath,
    actions: &mut Vec<TreeAction>,
) {
    if let Ok((record, row, column)) = editable(input, path) {
        state.editing = Some(path.clone());
        actions.push(TreeAction::Cell {
            record,
            action: TableAction::StartEdit { row, column },
        });
    }
}

/// The keyboard on the tree, by the tree pattern: Up and Down move, Right opens a closed node
/// or moves to its first child, Left closes an open node or moves to its parent, Home and End,
/// Page Up and Page Down; Shift extends the selection; with the command key the focus moves
/// alone and `Mod+Space` adds or removes the focused node; Space selects; Enter or F2 edits or
/// opens; `Mod+A`, `Mod+C`, the copy-as-JSON shortcut, `Mod+F` and the context menu's keys
/// (UX-110, UX-104, UX-105, UX-211, section 10).
#[allow(clippy::too_many_lines, reason = "one pass over the keys of the tree")]
fn keyboard(ui: &Ui, state: &mut TreeState, input: &TreeInput<'_>, actions: &mut Vec<TreeAction>) {
    let count = state.flat.len();
    if count == 0 {
        return;
    }
    if let Some(editing) = state.editing.clone() {
        let (commit, cancel) = ui.input_mut(|input| {
            (
                input.consume_key(Modifiers::NONE, Key::Enter)
                    || input.consume_key(Modifiers::COMMAND, Key::S),
                input.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        let record = editing
            .cell()
            .map(|(record, ..)| record)
            .unwrap_or_default();
        if commit {
            actions.push(TreeAction::Cell {
                record: record.clone(),
                action: TableAction::CommitEdit,
            });
        }
        if cancel {
            actions.push(TreeAction::Cell {
                record,
                action: TableAction::CancelEdit,
            });
        }
        return;
    }
    let page = if state.page_rows == 0 {
        PAGE_ROWS
    } else {
        state.page_rows
    };
    let last = count.saturating_sub(1);
    let focus = state.focus.unwrap_or(0).min(last);
    let mut moved: Option<(usize, Moving)> = None;
    let mut open: Option<bool> = None;
    let copy_event = ui.input(|input| {
        input
            .events
            .iter()
            .any(|event| matches!(event, Event::Copy))
    });
    ui.input_mut(|input| {
        let mut key = |modifiers: Modifiers, key: Key| input.consume_key(modifiers, key);
        // With Shift first: a key asked for without modifiers matches it with Shift held too.
        // With the command key, focus moves and the selection stays, so that Mod+Space can add
        // nodes far apart to it (the tree pattern's multiple selection).
        for (how, modifiers) in [
            (Moving::Extend, Modifiers::SHIFT),
            (Moving::FocusOnly, Modifiers::COMMAND),
            (Moving::Select, Modifiers::NONE),
        ] {
            if key(modifiers, Key::ArrowDown) {
                moved = Some((focus.saturating_add(1).min(last), how));
            }
            if key(modifiers, Key::ArrowUp) {
                moved = Some((focus.saturating_sub(1), how));
            }
            if key(modifiers, Key::PageDown) {
                moved = Some((focus.saturating_add(page).min(last), how));
            }
            if key(modifiers, Key::PageUp) {
                moved = Some((focus.saturating_sub(page), how));
            }
            if key(modifiers, Key::Home) {
                moved = Some((0, how));
            }
            if key(modifiers, Key::End) {
                moved = Some((last, how));
            }
        }
        if key(Modifiers::NONE, Key::ArrowRight) {
            open = Some(true);
        }
        if key(Modifiers::NONE, Key::ArrowLeft) {
            open = Some(false);
        }
    });
    if let Some(open) = open
        && let Some(flat) = state.flat.get(focus).cloned()
    {
        let is_open = state.expanded.contains(&flat.path);
        if open {
            if flat.expandable && !is_open {
                set_open(state, input, focus, true, actions);
            } else if flat.expandable {
                // Open: Right moves to the first child.
                if state
                    .flat
                    .get(focus.saturating_add(1))
                    .is_some_and(|child| child.path.parent() == flat.path.0.as_slice())
                {
                    moved = Some((focus.saturating_add(1), Moving::Select));
                }
            }
        } else if flat.expandable && is_open {
            set_open(state, input, focus, false, actions);
        } else {
            // Closed or a leaf: Left moves to the parent.
            let parent = flat.path.parent();
            if let Some(position) = state.flat.get(..focus).and_then(|above| {
                above
                    .iter()
                    .rposition(|candidate| candidate.path.0.as_slice() == parent)
            }) {
                moved = Some((position, Moving::Select));
            }
        }
    }
    if let Some((position, how)) = moved {
        match how {
            Moving::Extend => {
                let anchor = state.anchor.unwrap_or(focus);
                state.selected = range(state, anchor, anchor.min(position), anchor.max(position));
                state.anchor = Some(anchor);
                state.focus = Some(position);
                state.focus_path = state.flat.get(position).map(|flat| flat.path.clone());
                state.scroll_to = Some(position);
            }
            Moving::FocusOnly => {
                state.focus = Some(position);
                state.focus_path = state.flat.get(position).map(|flat| flat.path.clone());
                state.scroll_to = Some(position);
            }
            Moving::Select => state.focus_node(position),
        }
    }
    let toggle = ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Space));
    let (space_pressed, enter, select_all, copy_json, copy_plain, find_open, menu_key, escape) = ui
        .input_mut(|input| {
            (
                input.consume_key(Modifiers::NONE, Key::Space),
                input.consume_key(Modifiers::NONE, Key::Enter)
                    || input.consume_key(Modifiers::NONE, Key::F2),
                input.consume_key(Modifiers::COMMAND, Key::A),
                input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::C)
                    || input.consume_key(Modifiers::ALT | Modifiers::SHIFT, Key::C),
                input.consume_key(Modifiers::COMMAND, Key::C),
                input.consume_key(Modifiers::COMMAND, Key::F),
                input.consume_key(Modifiers::SHIFT, Key::F10)
                    || input.consume_key(Modifiers::NONE, Key::Menu),
                input.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
    let focus = state.focus.unwrap_or(0).min(last);
    if toggle {
        click(state, focus, Modifiers::COMMAND);
    } else if space_pressed {
        click(state, focus, Modifiers::NONE);
    }
    if enter {
        activate(state, input, focus, actions);
    }
    if select_all && let Some(flat) = state.flat.get(focus) {
        let parent = flat.path.parent().to_vec();
        state.selected = state
            .flat
            .iter()
            .filter(|flat| !matches!(flat.kind, Kind::Status(_)))
            .filter(|flat| flat.path.parent() == parent.as_slice())
            .map(|flat| flat.path.clone())
            .collect();
        state.notice = Some(tr!(
            one: "Selected all {count} loaded item at this level",
            other: "Selected all {count} loaded items at this level",
            count = state.selected.len()
        ));
    }
    if copy_json {
        copy_selection(ui, state, input, true);
    } else if copy_plain || copy_event {
        copy_selection(ui, state, input, false);
    }
    if find_open {
        state.find.open();
    }
    if menu_key {
        let top = state
            .flat
            .get(focus)
            .map(|_| ui.min_rect().min)
            .unwrap_or_default();
        state.menu = Some(Menu::Node {
            position: focus,
            at: Rect::from_min_size(top, Vec2::ZERO),
            keyboard: true,
        });
        state.focus_menu = true;
    }
    if escape && state.drag.is_none() {
        state.expanded_value = None;
    }
}

/// A node's name in a copy: its field path from its record, `[n]` for an element, or its
/// identifier for a record.
fn copy_name(path: &NodePath, input: &TreeInput<'_>) -> String {
    let start = path
        .0
        .iter()
        .rposition(|step| matches!(step, Step::Row(_)))
        .map_or(0, |at| at.saturating_add(1));
    let mut name = String::new();
    for step in path.0.get(start..).unwrap_or_default() {
        match step {
            Step::Field(field) => {
                let segment =
                    FieldPath::of(field).map_or_else(|| field.clone(), |one| one.format());
                if !name.is_empty() {
                    name.push('.');
                }
                name.push_str(&segment);
            }
            Step::Index(index) => name.push_str(&format!("[{index}]")),
            _ => {}
        }
    }
    if name.is_empty()
        && let Some(Node::Record(row)) = resolve(input, &path.0)
    {
        return row.id.clone();
    }
    name
}

/// The selection as the table's copy takes it (UX-105): one row per record that holds
/// selected nodes, one column per selected name; a selected record gives all its fields.
fn selection_copied(state: &TreeState, input: &TreeInput<'_>) -> Copied {
    let mut headers: Vec<String> = Vec::new();
    let mut rows: Vec<(NodePath, Vec<(String, Value)>)> = Vec::new();
    let ordered: Vec<&NodePath> = state.selected.iter().collect();
    for path in ordered {
        let Some((record, ..)) = path.cell() else {
            continue;
        };
        let entries: Vec<(String, Value)> = match resolve(input, &path.0) {
            Some(Node::Record(row)) => row
                .fields
                .iter()
                .map(|(name, value)| {
                    (
                        FieldPath::of(name).map_or_else(|| name.clone(), |one| one.format()),
                        value.clone(),
                    )
                })
                .collect(),
            Some(Node::Value(value)) => vec![(copy_name(path, input), value.clone())],
            _ => continue,
        };
        let at = match rows.iter().position(|(seen, _)| *seen == record) {
            Some(at) => at,
            None => {
                rows.push((record, Vec::new()));
                rows.len().saturating_sub(1)
            }
        };
        for (name, value) in entries {
            if !headers.contains(&name) {
                headers.push(name.clone());
            }
            if let Some((_, row)) = rows.get_mut(at) {
                row.push((name, value));
            }
        }
    }
    let rows = rows
        .into_iter()
        .map(|(_, entries)| {
            headers
                .iter()
                .map(|header| {
                    entries
                        .iter()
                        .find(|(name, _)| name == header)
                        .map(|(_, value)| value.clone())
                })
                .collect()
        })
        .collect();
    Copied { headers, rows }
}

/// Whether the selection holds nodes of more than one parent (UX-218).
fn spans_parents(state: &TreeState) -> bool {
    let mut parents = state.selected.iter().map(NodePath::parent);
    let first = parents.next();
    parents.any(|parent| Some(parent) != first)
}

/// Copies the selection as tab-separated text or as Typed JSON (UX-105), through the table's
/// copy functions. The clipboard is written only here, when the user copies (SEC-033).
fn copy_selection(ui: &Ui, state: &mut TreeState, input: &TreeInput<'_>, typed: bool) {
    let copied = selection_copied(state, input);
    if copied.rows.is_empty() {
        return;
    }
    let text = if typed {
        copy::typed_rows(&copied, input.this)
    } else {
        copy::tab_separated(&copied, input.this)
    };
    ui.ctx().copy_text(text);
    let paths = state.selected.len();
    state.notice = Some(match (typed, spans_parents(state)) {
        (false, false) => {
            tr!(one: "Copied {count} item", other: "Copied {count} items", count = paths)
        }
        (true, false) => tr!(
            one: "Copied {count} item as Typed JSON",
            other: "Copied {count} items as Typed JSON",
            count = paths
        ),
        (false, true) => tr!(
            one: "Copied each of the {count} selected path",
            other: "Copied each of the {count} selected paths",
            count = paths
        ),
        (true, true) => tr!(
            one: "Copied each of the {count} selected path as Typed JSON",
            other: "Copied each of the {count} selected paths as Typed JSON",
            count = paths
        ),
    });
}

/// The open menu, if any: a node's, or the choice of preview.
fn menus(
    ui: &mut Ui,
    id: Id,
    state: &mut TreeState,
    input: &TreeInput<'_>,
    cx: &ShowContext<'_>,
    actions: &mut Vec<TreeAction>,
) {
    let Some(menu) = state.menu.clone() else {
        return;
    };
    let at = match &menu {
        Menu::Node { at, .. } => at.min,
        Menu::Preview { at } => at.left_bottom(),
    };
    let mut close = false;
    let focus_first = std::mem::take(&mut state.focus_menu);
    let shown = Area::new(id.with(ident!("menu")))
        .order(Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_max_width(shape::SWITCHER_WIDTH);
                match &menu {
                    Menu::Node { position, .. } => {
                        let mut first = true;
                        let mut item = |ui: &mut Ui, item: MenuItem| -> bool {
                            let response = item.show(ui);
                            if first && focus_first {
                                response.request_focus();
                            }
                            first = false;
                            response.clicked()
                        };
                        node_items(ui, state, input, *position, actions, &mut close, &mut item);
                    }
                    Menu::Preview { .. } => {
                        preview_choice(ui, state, input, cx, actions, &mut close, focus_first);
                    }
                }
            });
        });
    let escape = ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
    let clicked_outside = ui.input(|input| input.pointer.any_click())
        && ui
            .input(|input| input.pointer.interact_pos())
            .is_some_and(|pointer| !shown.response.rect.contains(pointer));
    let opened_now = match &menu {
        Menu::Node { at, .. } => at.expand(space::XXS),
        Menu::Preview { at } => *at,
    };
    let just_opened = ui
        .input(|input| input.pointer.interact_pos())
        .is_some_and(|pointer| opened_now.contains(pointer));
    if close || escape || (clicked_outside && !just_opened) {
        state.menu = None;
        if matches!(menu, Menu::Node { keyboard: true, .. }) || escape {
            state.focus_tree = true;
        }
    }
}

/// The items of a node's menu (UX-028): open or close, Expand all and Collapse all, Expand
/// value, copy, edit, follow, open a link, load, the record preview, and Add to selection.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the parts of one menu"
)]
fn node_items(
    ui: &mut Ui,
    state: &mut TreeState,
    input: &TreeInput<'_>,
    position: usize,
    actions: &mut Vec<TreeAction>,
    close: &mut bool,
    item: &mut dyn FnMut(&mut Ui, MenuItem) -> bool,
) {
    let Some(flat) = state.flat.get(position).cloned() else {
        *close = true;
        return;
    };
    let node = resolve(input, &flat.path.0);
    let open = state.expanded.contains(&flat.path);
    if flat.expandable {
        let label = if open { tr!("Collapse") } else { tr!("Expand") };
        if item(ui, MenuItem::new(label)) {
            set_open(state, input, position, !open, actions);
            *close = true;
        }
    }
    if matches!(flat.kind, Kind::Record | Kind::Group | Kind::Value) && flat.expandable {
        if item(ui, MenuItem::new(tr!("Expand all"))) {
            expand_all(state, flat.path.clone());
            *close = true;
        }
        if item(ui, MenuItem::new(tr!("Collapse all"))) {
            collapse_all(state, &flat.path);
            *close = true;
        }
    }
    if let Kind::Status(status) = flat.kind
        && matches!(
            status,
            StatusKind::NotLoaded | StatusKind::Failed | StatusKind::More
        )
    {
        let label = if status == StatusKind::More {
            tr!("Load more")
        } else {
            tr!("Load")
        };
        if item(ui, MenuItem::new(label).icon(Icon::RefreshCw)) {
            activate_status(state, &flat, actions);
            *close = true;
        }
    }
    if matches!(node, Some(Node::Value(_)))
        && item(ui, MenuItem::new(tr!("Expand value")).icon(Icon::Eye))
    {
        state.expanded_value = Some(flat.path.clone());
        *close = true;
    }
    let spans = spans_parents(state);
    let paths = state.selected.len();
    let (copy_label, json_label) = if spans {
        (
            tr!(
                one: "Copy each of the {count} selected path",
                other: "Copy each of the {count} selected paths",
                count = paths
            ),
            tr!(
                one: "Copy each of the {count} selected path as Typed JSON",
                other: "Copy each of the {count} selected paths as Typed JSON",
                count = paths
            ),
        )
    } else {
        (tr!("Copy"), tr!("Copy as Typed JSON"))
    };
    if item(
        ui,
        MenuItem::new(copy_label)
            .icon(Icon::Copy)
            .shortcut(egui::KeyboardShortcut::new(Modifiers::COMMAND, Key::C)),
    ) {
        copy_selection(ui, state, input, false);
        *close = true;
    }
    if item(
        ui,
        MenuItem::new(json_label).shortcut(egui::KeyboardShortcut::new(
            Modifiers::COMMAND | Modifiers::SHIFT,
            Key::C,
        )),
    ) {
        copy_selection(ui, state, input, true);
        *close = true;
    }
    if matches!(flat.kind, Kind::Value) {
        let edit = MenuItem::new(tr!("Edit"))
            .icon(Icon::Pencil)
            .shortcut(egui::KeyboardShortcut::new(Modifiers::NONE, Key::F2));
        let edit = match editable(input, &flat.path) {
            Ok(_) => edit,
            Err(reason) => edit.disabled(reason),
        };
        if item(ui, edit) {
            start_edit(state, input, &flat.path, actions);
            *close = true;
        }
    }
    if let (Some(Node::Value(Value::Reference(_))), Some((record, row, Some(column)))) =
        (&node, flat.path.cell())
        && item(ui, MenuItem::new(tr!("Follow reference")))
    {
        actions.push(TreeAction::Cell {
            record,
            action: TableAction::FollowReference { row, column },
        });
        *close = true;
    }
    if let Some(Node::Value(Value::String(text))) = &node
        && let Some(url) = value::link(text)
        && item(
            ui,
            MenuItem::new(tr!("Open link…")).icon(Icon::ExternalLink),
        )
    {
        let record = flat
            .path
            .cell()
            .map(|(record, ..)| record)
            .unwrap_or_default();
        actions.push(TreeAction::Cell {
            record,
            action: TableAction::OpenLink(url.to_owned()),
        });
        *close = true;
    }
    if matches!(flat.kind, Kind::Record) && item(ui, MenuItem::new(tr!("Record preview…"))) {
        let at = Rect::from_min_size(ui.min_rect().left_top(), Vec2::ZERO);
        open_preview_menu(state, input, at);
        return;
    }
    if state.across_parents
        && !matches!(flat.kind, Kind::Status(_))
        && item(ui, MenuItem::new(tr!("Add to selection")).icon(Icon::Plus))
    {
        state.selected.insert(flat.path.clone());
        *close = true;
    }
}

/// Splits a list of field paths at the commas outside backquotes.
fn split_paths(text: &str) -> Vec<String> {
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

/// The choice of a record's preview (UX-209, UX-210): none, the whole record, chosen fields,
/// or a template, whose error is shown with its position as it is typed.
#[allow(clippy::too_many_arguments, reason = "the parts of one menu")]
fn preview_choice(
    ui: &mut Ui,
    state: &mut TreeState,
    input: &TreeInput<'_>,
    cx: &ShowContext<'_>,
    actions: &mut Vec<TreeAction>,
    close: &mut bool,
    focus_first: bool,
) {
    let options = [
        tr!("None"),
        tr!("Whole record"),
        tr!("Chosen fields"),
        tr!("Template"),
    ];
    let mut draft = state.draft.clone();
    let group = choice::radio_group(ui, &tr!("Record preview"), &mut draft.mode, &options, None);
    if focus_first {
        group.request_focus();
    }
    let mode = PreviewMode::ALL
        .get(draft.mode)
        .copied()
        .unwrap_or_default();
    let mut chosen: Option<RecordPreview> = match mode {
        PreviewMode::None => Some(RecordPreview::None),
        PreviewMode::Whole => Some(RecordPreview::Whole),
        _ => None,
    };
    draft.error = None;
    if mode == PreviewMode::Fields {
        TextField::new(tr!("Fields"), &mut draft.fields)
            .hint(tr!(
                "Field paths separated by commas, as name, address.city"
            ))
            .show(ui);
        let mut paths = Vec::new();
        for part in split_paths(&draft.fields) {
            match FieldPath::parse(&part) {
                Ok(path) => paths.push(path),
                Err(error) => {
                    draft.error = Some(tr!(
                        "A field path does not parse at character {at}.",
                        at = error.at.to_string()
                    ));
                }
            }
        }
        if draft.error.is_none() {
            chosen = Some(RecordPreview::Fields(paths));
        }
    }
    if mode == PreviewMode::Template {
        let error = Template::parse(&draft.template)
            .err()
            .map(|error| error.message());
        TextField::new(tr!("Template"), &mut draft.template)
            .hint(tr!(
                "Text with field paths in braces, as {{name}} ({{$id}}), {{total|.2}} or {{at|yyyy-MM-dd}}"
            ))
            .error(error.clone())
            .show(ui);
        match Template::parse(&draft.template) {
            Ok(_) => chosen = Some(RecordPreview::Template(draft.template.clone())),
            Err(error) => draft.error = Some(error.message()),
        }
    }
    if let (Some(RecordPreview::Template(text)), Some(row)) = (&chosen, input.rows.first())
        && let Ok(template) = Template::parse(text)
    {
        let system = system_values(row, input);
        let line = template.render(
            &PreviewRecord {
                fields: &row.fields,
                system: &system,
            },
            cx,
        );
        value::outside_label(ui, &tr!("First row: {line}", line = line));
    }
    ui.horizontal(|ui| {
        let apply = Button::primary(tr!("Apply"))
            .disabled_if(draft.error.clone())
            .show(ui);
        if apply.clicked()
            && let Some(chosen) = chosen.clone()
        {
            state.preview = Some(chosen.clone());
            actions.push(TreeAction::PreviewChanged(Some(chosen)));
            *close = true;
        }
        if Button::new(tr!("Use the app's setting")).show(ui).clicked() {
            state.preview = None;
            actions.push(TreeAction::PreviewChanged(None));
            *close = true;
        }
        if Button::new(tr!("Close")).icon(Icon::X).show(ui).clicked() {
            *close = true;
        }
    });
    state.draft = draft;
}

/// **Expand value** (UX-107) for a node: the whole value in a scrollable popover, from which
/// it can be copied; Escape closes it.
fn expand_popover(
    ui: &mut Ui,
    id: Id,
    state: &mut TreeState,
    input: &TreeInput<'_>,
    cx: &ShowContext<'_>,
) {
    let Some(path) = state.expanded_value.clone() else {
        return;
    };
    let Some(Node::Value(value)) = resolve(input, &path.0) else {
        state.expanded_value = None;
        return;
    };
    let text = value::full_text(value, cx);
    let title = copy_name(&path, input);
    let mut close = false;
    let center = ui.ctx().content_rect().center();
    Area::new(id.with(ident!("expand")))
        .order(Order::Foreground)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(center)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(shape::DIALOG_MAX_WIDTH);
                let heading = tr!("Expand value: {column}", column = value::inert(&title).0);
                let (heading, _) = value::drawable(ui.ctx(), &Type::Heading.font(), &heading);
                ui.label(RichText::new(heading).text_style(Type::Heading.style()));
                if text.len() > limits::LARGE_VALUE_BYTES {
                    feedback::banner(
                        ui,
                        Status::Warning,
                        &tr!("This value is larger than 1 MiB: it is shown without coloring or folding."),
                        None,
                    );
                }
                ScrollArea::both()
                    .id_salt(ident!("expanded-node"))
                    .max_height(POPOVER_HEIGHT)
                    .show(ui, |ui| {
                        let font = cx.settings.data_font_id();
                        let (drawn, _) = value::drawable(ui.ctx(), &font, &text);
                        let shown = ui.label(RichText::new(drawn).font(font));
                        let length = text.chars().count();
                        a11y::node(&shown, |node| {
                            node.set_description(tr!(
                                one: "{count} character",
                                other: "{count} characters",
                                count = length
                            ));
                        });
                    });
                ui.horizontal(|ui| {
                    let copy = Button::new(tr!("Copy value")).icon(Icon::Copy).show(ui);
                    if copy.clicked() {
                        let exact = match value {
                            Value::String(text) => text.clone(),
                            other => copy::cell_text(Some(other), input.this),
                        };
                        ui.ctx().copy_text(exact);
                    }
                    if Button::new(tr!("Close")).icon(Icon::X).show(ui).clicked() {
                        close = true;
                    }
                    if ui.memory(|memory| memory.focused().is_none()) {
                        copy.request_focus();
                    }
                });
            });
        });
    if close || ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
        state.expanded_value = None;
        state.focus_tree = true;
    }
}
