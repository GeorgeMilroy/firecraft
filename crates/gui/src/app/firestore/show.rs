//! Documents as the rows of a table, of a tree and of a text. Each is a view over what is
//! loaded: a cell is written only when it is drawn.

use std::borrow::Cow;
use std::cell::{Cell as Counter, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Kind, Reference, Value};
use firecraft_ui_core::app::front::firestore::collection::{
    Collection, Ordered, PanelTree, Rows as Loaded, TableView,
};
use firecraft_ui_core::app::front::firestore::rows::{meta_of, metadata};
use firecraft_ui_core::data_views::copy::cell_text;
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::json::{Markers, Piece, inert_json, lex_line, value_text};
use firecraft_ui_core::data_views::json_state::{JsonForm, JsonViewState, Prepared};
use firecraft_ui_core::data_views::layout::{ColumnKey, value_at};
use firecraft_ui_core::data_views::line_marks::LineMarks;
use firecraft_ui_core::data_views::list::{List, touch};
use firecraft_ui_core::data_views::listed_json::{ListedJson, ListedLines};
use firecraft_ui_core::data_views::picked::{Pick, Picked};
use firecraft_ui_core::data_views::previews::{Previewing, RecordPreview};
use firecraft_ui_core::data_views::rows::{
    CellValue, DataRow, Mark, More, searched_text, shown_of, title_of,
};
use firecraft_ui_core::data_views::settings::DisplaySettings;
use firecraft_ui_core::data_views::tree_nodes::{
    self, Flat, Kind as NodeKind, Lazy, LoadedChildren, Node, NodePath, StatusKind, Step, Tail,
    TreeInput,
};
use firecraft_ui_core::data_views::value::{self, ShowContext, Shown, show, show_id};
use firecraft_ui_core::dates::SystemTime;
use firecraft_ui_core::tokens::data::TREE_MEASURED_NODES;

use super::previewing::{Origin, Writes};
use crate::components::details::Field;
use crate::components::table::{Cell, Ink, Manner, Rows};
use crate::components::value::Value as Color;
use crate::icons::{DataIcon, Icon};

/// How values are written: the user's settings, the database they are from and the system's
/// time zone.
#[derive(Clone)]
pub(super) struct Showing {
    pub settings: DisplaySettings,
    pub this: DatabaseName,
    pub system: Rc<SystemTime>,
}

impl Showing {
    pub(super) fn context(&self) -> ShowContext<'_> {
        ShowContext {
            settings: &self.settings,
            this: &self.this,
            system: Some(&self.system),
        }
    }
}

const fn color_of(kind: Kind) -> Color {
    match kind {
        Kind::Integer | Kind::Double | Kind::Vector | Kind::GeoPoint => Color::Number,
        Kind::Boolean => Color::Truth,
        Kind::Timestamp => Color::Time,
        Kind::Reference => Color::Reference,
        Kind::Null => Color::Null,
        Kind::String | Kind::Bytes | Kind::Array | Kind::Map => Color::Text,
    }
}

/// `cell` of `row`: what a deleted document held is quiet.
pub(super) fn of_row(row: &DataRow, cell: Cell) -> Cell {
    if row.is_deleted() {
        cell.manner(Manner::Quiet)
    } else {
        cell
    }
}

/// The text of `row` in the column `key`, uncut; none where the document lacks the field.
pub(super) fn text_in(row: &DataRow, key: &ColumnKey, show: &Showing) -> Option<String> {
    match key {
        ColumnKey::Id => Some(show_id(&row.id, &show.settings).text),
        ColumnKey::Field(path) => {
            let value = value_at(&row.fields, path)?;
            Some(value::display_text(Some(value), &show.context()))
        }
        ColumnKey::Metadata(key) => Some(searched_text(&meta_of(row, key), &show.context())),
    }
}

/// The cell of a metadata column (FS-203).
pub(super) fn meta_shown(row: &DataRow, key: &str, show: &Showing) -> Cell {
    cell_of(&shown_of(&meta_of(row, key), &show.context()), false)
}

/// What a metadata column holds, as a copy writes it; none where that is not known.
pub(super) fn meta_value(row: &DataRow, key: &str) -> Option<Value> {
    match meta_of(row, key) {
        CellValue::Value(value) => value.cloned(),
        CellValue::Id(_) | CellValue::NotKnown => None,
    }
}

/// The cell of a value. With `typed`, it says its type too, since nothing else does.
pub(super) fn cell_of(shown: &Shown, typed: bool) -> Cell {
    let Some(kind) = shown.kind else {
        return Cell::new("").spoken(shown.accessible.clone());
    };
    let manner = if shown.stand_in {
        Manner::Quiet
    } else {
        Manner::Data(color_of(kind))
    };
    let spoken = if typed && kind != Kind::Null {
        tr!(
            "{value}, {kind}",
            value = shown.accessible.as_str(),
            kind = type_name(kind)
        )
    } else {
        shown.accessible.clone()
    };
    let mut cell = Cell::new(shown.text.clone())
        .manner(manner)
        .type_icon(DataIcon::of(kind))
        .spoken(spoken);
    if !shown.approximate.is_empty() {
        cell = cell.mark(DataIcon::Approximate);
    }
    // The label of the empty string.
    if shown.stand_in && kind == Kind::String {
        cell = cell.label();
    }
    match shown.tooltip() {
        Some(tip) => cell.tip_lines(tip),
        None => cell,
    }
}

/// The cell of the ID of `row`, with what became of its document (FS-205). `missing` says that
/// there is none at its path.
pub(super) fn id_cell(row: &DataRow, missing: bool, show: &Showing) -> Cell {
    let shown = show_id(&row.id, &show.settings);
    if let Some(mark) = row.mark {
        let (tip, icon) = match mark {
            Mark::Deleted => (
                tr!(
                    "It was deleted since it was read. Its row stays until the rows are read again."
                ),
                Icon::Trash,
            ),
            Mark::Unmatched => (
                tr!(
                    "The query would not find it any more, as it is now. Its row stays until the \
                     rows are read again."
                ),
                Icon::Info,
            ),
        };
        let cell = Cell::new(mark.after(&shown.text))
            .spoken(mark.after(&shown.accessible))
            .icon(icon)
            .tip(tip);
        return match mark {
            Mark::Deleted => cell.manner(Manner::Quiet),
            Mark::Unmatched => cell,
        };
    }
    if missing {
        let text = tr!("{id} · No document", id = shown.text.as_str());
        return Cell::new(text).manner(Manner::Quiet).icon(Icon::Minus);
    }
    let cell = Cell::new(shown.text.clone()).spoken(shown.accessible.clone());
    match shown.tooltip() {
        Some(tip) => cell.mark(DataIcon::Approximate).tip_lines(tip),
        None => cell,
    }
}

/// A column as the cells of it are written.
pub(super) struct Written {
    /// Where its values are.
    pub key: ColumnKey,
    /// They all have one type.
    shared: bool,
    /// The first row that has one.
    since: usize,
}

/// Whether the document of `before` was deleted since, as `now` says.
pub(super) fn went(before: &DataRow, now: &DataRow) -> bool {
    now.is_deleted() && !before.is_deleted()
}

/// Where the documents at `places` of `before` are among those that are loaded `now`. They are
/// known by their IDs, which are paths where the rows are of several collections: a place is
/// another document's once one came before it or went. One that was deleted since is not there any
/// more, though its row still is.
fn documents_from(
    now: &Loaded,
    before: &Loaded,
    places: impl Iterator<Item = usize>,
) -> HashMap<usize, usize> {
    let mut found = HashMap::new();
    let mut sought: HashMap<&str, usize> = HashMap::new();
    for at in places {
        let Some(row) = before.get(at) else {
            continue;
        };
        // Most often rows were only added after it.
        if let Some(there) = now.get(at).filter(|there| there.id == row.id) {
            if !went(row, there) {
                found.insert(at, at);
            }
        } else {
            sought.insert(&row.id, at);
        }
    }
    if !sought.is_empty() {
        for (at, row) in now.iter().enumerate() {
            if let Some(was) = sought.remove(row.id.as_str())
                && before.get(was).is_some_and(|before| !went(before, row))
            {
                found.insert(was, at);
            }
        }
    }
    found
}

/// The documents of a collection, one in each row and a field in each column (FS-022).
pub(super) struct Documents {
    rows: Loaded,
    order: Ordered,
    missing: List<usize>,
    /// By their names.
    pub columns: HashMap<String, Written>,
    pub show: Showing,
    /// What stays the same while rows are only added after these.
    base: (u64, u64, u64),
}

impl Documents {
    pub(super) fn new(table: TableView<'_>, show: Showing) -> Self {
        let columns = table.laid().columns().iter().map(|column| {
            let written = Written {
                key: column.key.clone(),
                shared: column.kind.is_some(),
                since: table.first_with(&column.key),
            };
            (column.name(), written)
        });
        Self {
            rows: table.rows().clone(),
            order: table.order(),
            missing: table.missing().clone(),
            columns: columns.collect(),
            show,
            base: table.since(),
        }
    }

    /// The document that is shown at `place`, and its own place among those that were read.
    pub(super) fn row(&self, place: usize) -> Option<(usize, &DataRow)> {
        let at = self.order.row_at(place)?;
        Some((at, self.rows.get(at)?))
    }

    /// Where the documents that `before` shows at `places` are shown now.
    pub(super) fn places_from(
        &self,
        before: &Self,
        places: &BTreeSet<usize>,
    ) -> HashMap<usize, usize> {
        let row = |place: &usize| Some((*place, before.order.row_at(*place)?));
        let rows: Vec<(usize, usize)> = places.iter().filter_map(row).collect();
        let now = documents_from(&self.rows, &before.rows, rows.iter().map(|(_, at)| *at));
        let place = |(place, at): (usize, usize)| Some((place, self.place_of(*now.get(&at)?)?));
        rows.into_iter().filter_map(place).collect()
    }

    /// The documents that were `chosen` in `before`, by the keys that they have here. One that was
    /// deleted since is none of them.
    pub(super) fn chosen_from(&self, before: &Self, chosen: &BTreeSet<usize>) -> BTreeSet<usize> {
        let now = documents_from(&self.rows, &before.rows, chosen.iter().copied());
        now.into_values().collect()
    }

    /// Whether there is no document at the path that is the row `at`.
    pub(super) fn is_missing(&self, at: usize) -> bool {
        self.missing.contains(&at)
    }

    pub(super) fn key(&self, name: &str) -> Option<&ColumnKey> {
        self.columns.get(name).map(|column| &column.key)
    }

    /// How many rows from the first on are here in the columns `names` as they were in `before`
    /// in the columns `then`: all of those, or none.
    pub(super) fn same_as(&self, names: &[String], before: &Self, then: &[String]) -> usize {
        let is_new = |name: &String| {
            let column = self.columns.get(name);
            column.is_none_or(|column| column.since >= before.rows.len())
        };
        let more = names.strip_prefix(then);
        let grew = self.base == before.base && before.order.grows_at_its_end();
        if grew && more.is_some_and(|more| more.iter().all(is_new)) {
            before.order.len()
        } else {
            0
        }
    }

    /// The text of the cell at `place` in the column `name`, uncut.
    pub(super) fn text(&self, place: usize, name: &str) -> Option<String> {
        let (_, row) = self.row(place)?;
        text_in(row, &self.columns.get(name)?.key, &self.show)
    }

    /// The value of the document at `place` in the column `name`; its ID as text.
    pub(super) fn value(&self, place: usize, name: &str) -> Option<Value> {
        let (_, row) = self.row(place)?;
        match &self.columns.get(name)?.key {
            ColumnKey::Id => Some(Value::String(row.id.clone())),
            ColumnKey::Field(path) => value_at(&row.fields, path).cloned(),
            ColumnKey::Metadata(key) => meta_value(row, key),
        }
    }
}

impl Rows for Documents {
    fn count(&self) -> usize {
        self.order.len()
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        let (Some((at, row)), Some(column)) = (self.row(row), self.columns.get(column)) else {
            return Cell::default();
        };
        let cell = match &column.key {
            ColumnKey::Id => id_cell(row, self.missing.contains(&at), &self.show),
            ColumnKey::Field(path) => cell_of(
                &show(value_at(&row.fields, path), &self.show.context()),
                !column.shared,
            ),
            ColumnKey::Metadata(key) => meta_shown(row, key, &self.show),
        };
        of_row(row, cell)
    }

    fn label(&self, column: &str) -> gpui::SharedString {
        match self.columns.get(column).map(|column| &column.key) {
            Some(key @ ColumnKey::Metadata(_)) => title_of(key, &metadata()).into(),
            _ => column.to_owned().into(),
        }
    }

    fn refers(&self, row: usize, column: &str) -> bool {
        matches!(self.value(row, column), Some(Value::Reference(_)))
    }

    fn key_of(&self, row: usize) -> usize {
        self.order.row_at(row).unwrap_or(usize::MAX)
    }

    fn place_of(&self, key: usize) -> Option<usize> {
        self.order.place_of(key)
    }
}

thread_local! {
    static LOOKED_AT: Counter<u64> = const { Counter::new(0) };
}

/// Notes that a node was looked at to find another. A test holds their number to what is sought;
/// a build without debug assertions does not count.
fn look() {
    if cfg!(debug_assertions) {
        LOOKED_AT.with(|count| count.set(count.get().saturating_add(1)));
    }
}

/// The columns of the tree.
pub(super) const NAME: &str = "name";
pub(super) const KIND: &str = "kind";
pub(super) const VALUE: &str = "value";

/// Takes a node: its steps below its document, its name and its value.
type Visit<'a> = dyn FnMut(&[Step], &str, Option<&str>) + 'a;

/// A document whose fields are shown below it.
struct Unfolded {
    /// Its place among the documents that are shown.
    nth: usize,
    /// The row of the tree that it is, or that the first of it is where only what is below a node
    /// is shown.
    first: usize,
    flats: Vec<Flat>,
}

impl Unfolded {
    /// The row after the last of it.
    fn end(&self) -> usize {
        self.first.saturating_add(self.flats.len())
    }
}

/// What a row of the tree is.
enum At<'a> {
    /// A closed document, by its place among the rows.
    Closed(usize),
    Open(&'a Flat),
}

/// Documents, or the fields of one, as a tree (UX-110). A closed document is known by its place
/// alone, so that only the open ones are gone through when more documents come.
pub(super) struct Nodes {
    rows: Loaded,
    missing: List<usize>,
    /// The documents that the local filter lets through; none while nothing is filtered.
    passes: Option<List<usize>>,
    /// Those that are open, as they rise.
    unfolded: Vec<Unfolded>,
    /// The nodes that are open.
    open: HashSet<NodePath>,
    /// The tree shows only what is below this node of one document; none for all documents.
    root: Option<NodePath>,
    /// Of what is directly below that, only these are shown; none for all of it.
    only: Option<HashSet<Step>>,
    /// Collections can be loaded below the documents.
    lazy: bool,
    show: Showing,
    /// What is loaded below the documents, and the state of it.
    children: LoadedChildren,
    below: u64,
    /// Items under different parents are selected together (UX-218).
    across: bool,
    /// What writes the lines of closed documents.
    writes: Writes,
    /// What stays the same while rows were only added after these; none for one document.
    base: Option<((u64, u64), String)>,
}

impl Nodes {
    /// The tree of the loaded documents, without those that do not pass the local filter
    /// (FS-053).
    pub(super) fn of(collection: &Collection, preview: Arc<RecordPreview>, show: Showing) -> Self {
        let mut nodes = Self {
            rows: collection.rows().clone(),
            missing: collection.missing().clone(),
            passes: collection.passes().cloned(),
            unfolded: Vec::new(),
            open: collection.looks.open.clone(),
            root: None,
            only: None,
            lazy: true,
            show,
            children: collection.children(),
            below: collection.tree_revision(),
            across: false,
            writes: Writes {
                previewing: Rc::new(Previewing::new(preview)),
                origin: Origin::of(collection),
            },
            base: Some((
                (collection.loads(), collection.grows_since()),
                String::new(),
            )),
        };
        nodes.unfold();
        nodes
    }

    /// The tree of a panel (UX-214). Of what is in a document or a value only the nodes `only` are
    /// shown at the top, where they are given.
    pub(super) fn of_panel(
        tree: PanelTree,
        only: Option<HashSet<Step>>,
        collection: &Collection,
        preview: Arc<RecordPreview>,
        show: Showing,
    ) -> Self {
        let mut open = tree.open;
        // What it is of is open, or nothing would be seen of it.
        let mut above = tree.root.clone();
        while let Some(node) = above.filter(|node| !node.steps().is_empty()) {
            above = Some(NodePath(node.parent().to_vec()));
            open.insert(node);
        }
        let mut nodes = Self {
            rows: tree.rows,
            missing: tree.missing,
            passes: tree.passes,
            unfolded: Vec::new(),
            open,
            root: tree.root,
            only,
            lazy: true,
            show,
            children: tree.children,
            below: collection.tree_revision(),
            across: false,
            writes: Writes {
                previewing: Rc::new(Previewing::new(preview)),
                origin: Origin::of_place(collection, &tree.place),
            },
            base: tree.since,
        };
        nodes.unfold();
        nodes
    }

    /// Items under different parents are selected together when `across`.
    pub(super) const fn across(mut self, across: bool) -> Self {
        self.across = across;
        self
    }

    /// Whether the rows `one` and `other` are directly below the same document, collection or
    /// value, or both are at the top.
    pub(super) fn are_siblings(&self, one: usize, other: usize) -> bool {
        match (self.at(one), self.at(other)) {
            (Some(At::Closed(_)), Some(At::Closed(_))) => true,
            (Some(At::Open(flat)), Some(At::Closed(_)))
            | (Some(At::Closed(_)), Some(At::Open(flat))) => flat.path.steps().len() == 1,
            (Some(At::Open(one)), Some(At::Open(other))) => {
                one.path.parent() == other.path.parent()
            }
            _ => false,
        }
    }

    /// Whether `row` is a document, there or not, and not a part of one.
    pub(super) fn is_document(&self, row: usize) -> bool {
        match self.at(row) {
            Some(At::Closed(_)) => true,
            Some(At::Open(flat)) => matches!(flat.path.steps().last(), Some(Step::Row(_))),
            None => false,
        }
    }

    /// The fields of `row`, of which the nodes in `open` are open.
    pub(super) fn alone(row: DataRow, open: &HashSet<NodePath>, show: Showing) -> Self {
        let mut open = open.clone();
        open.insert(NodePath::row(0));
        let mut nodes = Self {
            rows: [Arc::new(row)].into_iter().collect(),
            missing: List::default(),
            passes: None,
            unfolded: Vec::new(),
            open,
            root: Some(NodePath::row(0)),
            only: None,
            lazy: false,
            show,
            children: LoadedChildren::default(),
            below: 0,
            across: false,
            writes: Writes::default(),
            base: None,
        };
        nodes.unfold();
        nodes
    }

    /// Goes through the documents that are open.
    fn unfold(&mut self) {
        let documents = self.open.iter().filter_map(|path| match path.steps() {
            [Step::Row(at)] => Some((self.nth(*at)?, *at)),
            _ => None,
        });
        let mut documents: Vec<(usize, usize)> = documents.collect();
        documents.sort_unstable();
        let mut unfolded: Vec<Unfolded> = Vec::with_capacity(documents.len());
        for (nth, at) in documents {
            let mut flats = self.flats_of(at, Some(&self.open));
            flats.retain(|flat| self.is_seen(flat.path.steps()));
            if self.only.is_some() {
                self.count_anew(&mut flats);
            }
            let first = unfolded.last().map_or(nth, |before| {
                let closed = nth.saturating_sub(before.nth).saturating_sub(1);
                before.end().saturating_add(closed)
            });
            unfolded.push(Unfolded { nth, first, flats });
        }
        self.unfolded = unfolded;
    }

    /// Gives those of `flats` that are at the top their places among those that are left.
    fn count_anew(&self, flats: &mut [Flat]) {
        let depth = self.top().saturating_add(1);
        let is_top = |flat: &Flat| flat.path.steps().len() == depth;
        let siblings = flats.iter().filter(|flat| is_top(flat)).count();
        let tops = flats.iter_mut().filter(|flat| is_top(flat));
        for (at, flat) in tops.enumerate() {
            flat.position = at.saturating_add(1);
            flat.siblings = siblings;
        }
    }

    /// Whether the node at `steps` is one of those the tree is of, open or not.
    pub(super) fn is_seen(&self, steps: &[Step]) -> bool {
        let Some(root) = &self.root else {
            return true;
        };
        let first = steps.strip_prefix(root.steps()).and_then(<[Step]>::first);
        first.is_some_and(|first| {
            let only = self.only.as_ref();
            // What says that something is not loaded has no name to be found by.
            matches!(first, Step::Status) || only.is_none_or(|only| only.contains(first))
        })
    }

    /// How deep the nodes at the top are in their document.
    fn top(&self) -> usize {
        self.root.as_ref().map_or(0, |root| root.steps().len())
    }

    /// The first step of `row` below what the tree is of, where it is at the top.
    pub(super) fn at_top(&self, row: usize) -> Option<Step> {
        let path = self.path(row)?;
        let mut steps = path.steps().iter().skip(self.top());
        steps.next().filter(|_| steps.next().is_none()).cloned()
    }

    /// The row of the document with this `id`.
    pub(super) fn row_with(&self, id: &str) -> Option<usize> {
        let at = self.rows.iter().position(|row| row.id == id)?;
        self.place(&NodePath::row(at))
    }

    /// The row at the top that `step` leads to from what the tree is of.
    pub(super) fn row_at_top(&self, step: Step) -> Option<usize> {
        let mut path = self.root.clone()?;
        path.0.push(step);
        self.place(&path)
    }

    /// The document at the top whose node `row` is.
    pub(super) fn id(&self, row: usize) -> Option<&str> {
        match self.path(row)?.steps() {
            [Step::Row(at)] => self.rows.get(*at).map(|row| row.id.as_str()),
            _ => None,
        }
    }

    /// The nodes of the document at `at`, itself first, of which those in `open` are open.
    fn flats_of(&self, at: usize, open: Option<&HashSet<NodePath>>) -> Vec<Flat> {
        self.rows.get(at).map_or_else(Vec::new, |row| {
            tree_nodes::nodes_of(&self.input(), at, row, open)
        })
    }

    /// The place among the documents that are shown of the one at `at`.
    fn nth(&self, at: usize) -> Option<usize> {
        match &self.passes {
            None => (at < self.rows.len()).then_some(at),
            Some(passes) => {
                let nth = passes.partition_point(|row| *row < at);
                (passes.get(nth) == Some(&at)).then_some(nth)
            }
        }
    }

    /// The row of the document that `row` is, or is in, while no document is open.
    pub(super) fn folded(&self, row: usize) -> Option<usize> {
        let at = match self.at(row)? {
            At::Closed(at) => at,
            At::Open(flat) => match flat.path.steps().first() {
                Some(Step::Row(at)) => *at,
                _ => return None,
            },
        };
        self.nth(at)
    }

    /// How many documents are shown.
    fn shown(&self) -> usize {
        match &self.passes {
            None => self.rows.len(),
            Some(passes) => passes.len(),
        }
    }

    fn at(&self, row: usize) -> Option<At<'_>> {
        touch(1);
        let after = self.unfolded.partition_point(|it| it.first <= row);
        let before = after.checked_sub(1).and_then(|at| self.unfolded.get(at));
        let nth = match before {
            None => row,
            Some(before) => {
                if let Some(flat) = before.flats.get(row.saturating_sub(before.first)) {
                    return Some(At::Open(flat));
                }
                let below = row.saturating_sub(before.end());
                before.nth.saturating_add(below).saturating_add(1)
            }
        };
        if self.root.is_some() {
            return None;
        }
        match &self.passes {
            None => (nth < self.rows.len()).then_some(At::Closed(nth)),
            Some(passes) => passes.get(nth).map(|at| At::Closed(*at)),
        }
    }

    fn flat(&self, row: usize) -> Option<Cow<'_, Flat>> {
        match self.at(row)? {
            At::Open(flat) => Some(Cow::Borrowed(flat)),
            At::Closed(at) => {
                let mut flats = self.flats_of(at, Some(&self.open)).into_iter();
                flats.next().map(Cow::Owned)
            }
        }
    }

    /// Everything that the document at `at` holds and that is a row of the tree when all is open,
    /// each with its name and, unless it holds others, its value. What it holds counts there.
    pub(super) fn each_of(&self, at: usize, visit: &mut Visit<'_>) {
        if self.nth(at).is_none() {
            return;
        }
        let input = self.input();
        for flat in self.flats_of(at, None) {
            let steps = flat.path.steps();
            let below = steps.get(1..).unwrap_or_default();
            // A line that says what is not loaded is no part of the document.
            if !self.is_seen(steps) || matches!(flat.kind, NodeKind::Status(_)) {
                continue;
            }
            let node = self.resolve(&input, steps);
            let name = tree_nodes::name_of(&flat, node.as_ref(), &input);
            let value = match node {
                Some(Node::Value(Value::Map(_) | Value::Array(_))) => None,
                Some(Node::Value(value)) => {
                    Some(value::display_text(Some(value), &self.show.context()))
                }
                _ => None,
            };
            visit(below, &name, value.as_deref());
        }
    }

    fn resolve<'a>(&'a self, input: &TreeInput<'a>, steps: &[Step]) -> Option<Node<'a>> {
        let Some(Step::Row(at)) = steps.first() else {
            return None;
        };
        tree_nodes::resolve_in(input, self.rows.get(*at)?, steps)
    }

    /// The row of the node at `path`, when it is not in a closed one.
    pub(super) fn place(&self, path: &NodePath) -> Option<usize> {
        let Some(Step::Row(at)) = path.steps().first() else {
            return None;
        };
        let nth = self.nth(*at)?;
        match self.shown_at(nth) {
            Ok(open) => {
                let mut flats = open.flats.iter().inspect(|_| look());
                let within = flats.position(|flat| flat.path == *path)?;
                Some(open.first.saturating_add(within))
            }
            Err(row) => (path.steps().len() == 1).then_some(row),
        }
    }

    /// How the document `nth` among those that are shown is: open, or closed at a row.
    fn shown_at(&self, nth: usize) -> Result<&Unfolded, usize> {
        let after = self.unfolded.partition_point(|it| it.nth <= nth);
        let before = after.checked_sub(1).and_then(|at| self.unfolded.get(at));
        match before {
            Some(open) if open.nth == nth => Ok(open),
            Some(before) => {
                let closed = nth.saturating_sub(before.nth).saturating_sub(1);
                Err(before.end().saturating_add(closed))
            }
            None => Err(nth),
        }
    }

    /// The rows of many nodes, as [`Self::place`] finds that of one: each document that is open is
    /// gone through once.
    fn places<'a>(&'a self, paths: &[NodePath]) -> Vec<Option<usize>> {
        let mut open: HashMap<usize, HashMap<&'a [Step], usize>> = HashMap::new();
        let place = |path: &NodePath| {
            let Some(Step::Row(at)) = path.steps().first() else {
                return None;
            };
            let nth = self.nth(*at)?;
            match self.shown_at(nth) {
                Ok(shown) => {
                    let rows = open.entry(nth).or_insert_with(|| {
                        let flats = shown.flats.iter().inspect(|_| look());
                        let rows = (shown.first..).zip(flats);
                        rows.map(|(row, flat)| (flat.path.steps(), row)).collect()
                    });
                    rows.get(path.steps()).copied()
                }
                Err(row) => (path.steps().len() == 1).then_some(row),
            }
        };
        paths.iter().map(place).collect()
    }

    /// The nodes of `before` at `paths`, each with what it is asked for by, as they are named here.
    /// Those of a document that is not there any more are left out.
    fn paths_from<K>(
        &self,
        before: &Self,
        paths: impl Iterator<Item = (K, NodePath)>,
    ) -> (Vec<K>, Vec<NodePath>) {
        let document = |path: &NodePath| match path.steps().first() {
            Some(Step::Row(at)) => Some(*at),
            _ => None,
        };
        let paths: Vec<(K, NodePath)> = paths.collect();
        let documents = paths.iter().filter_map(|(_, path)| document(path));
        let documents: BTreeSet<usize> = documents.collect();
        let now = documents_from(&self.rows, &before.rows, documents.into_iter());
        let named = paths.into_iter().filter_map(|(key, mut path)| {
            let at = *now.get(&document(&path)?)?;
            *path.0.first_mut()? = Step::Row(at);
            Some((key, path))
        });
        named.unzip()
    }

    /// Where the nodes that `before` shows at `rows` are now. With `or_above`, one that is folded
    /// away or gone is where what held it is.
    pub(super) fn places_from(
        &self,
        before: &Self,
        rows: &BTreeSet<usize>,
        or_above: bool,
    ) -> HashMap<usize, usize> {
        let paths = rows
            .iter()
            .filter_map(|row| Some((*row, before.path(*row)?)));
        let (rows, mut paths) = self.paths_from(before, paths);
        let mut places = self.places(&paths);
        if or_above {
            for (path, place) in paths.iter_mut().zip(&mut places) {
                while place.is_none() && path.0.len() > 1 {
                    path.0.pop();
                    *place = self.place(path);
                }
            }
        }
        let found = rows.into_iter().zip(places);
        found
            .filter_map(|(row, place)| Some((row, place?)))
            .collect()
    }

    /// Where the selected `rows` of `before` are now, with the nodes that were `folded` away. A
    /// node that is there and is not shown is folded away; one that a filter hides is not selected
    /// any more.
    pub(super) fn selection_from(
        &self,
        before: &Self,
        rows: &BTreeSet<usize>,
        folded: &mut Vec<NodePath>,
    ) -> BTreeSet<usize> {
        let shown = rows.iter().filter_map(|row| before.path(*row));
        let all = shown.chain(std::mem::take(folded));
        let (_, paths): (Vec<()>, _) = self.paths_from(before, all.map(|path| ((), path)));
        let places = self.places(&paths);
        let mut selected = BTreeSet::new();
        for (path, place) in paths.into_iter().zip(places) {
            if let Some(place) = place {
                selected.insert(place);
            } else if self.has(&path) {
                folded.push(path);
            }
        }
        selected
    }

    /// Whether the node at `path` is there, shown or folded away.
    fn has(&self, path: &NodePath) -> bool {
        let steps = path.steps();
        let shown = matches!(steps.first(), Some(Step::Row(at)) if self.nth(*at).is_some());
        shown && self.resolve(&self.input(), steps).is_some()
    }

    pub(super) const fn documents(&self) -> &Loaded {
        &self.rows
    }

    /// How many documents from the first on are as they were in `before`: all of those, or none.
    pub(super) fn same_as(&self, before: &Self) -> usize {
        if self.base.is_some() && self.base == before.base && self.below == before.below {
            before.rows.len()
        } else {
            0
        }
    }

    fn input(&self) -> TreeInput<'_> {
        TreeInput {
            label: "",
            rows: &[],
            more: More::None,
            count: None,
            editable: false,
            lazy: self.lazy,
            children: &self.children,
            record_kind: "",
            group_kind: "",
            metadata: &[],
            system_fields: &[],
            record_preview: self.writes.previewing.preview(),
            expand_all_requests: 0,
            settings: &self.show.settings,
            this: &self.show.this,
            system: Some(&self.show.system),
        }
    }

    pub(super) fn path(&self, row: usize) -> Option<NodePath> {
        match self.at(row)? {
            At::Open(flat) => Some(flat.path.clone()),
            At::Closed(at) => Some(NodePath::row(at)),
        }
    }

    /// The document that `row` is, or a value in it; none for a collection below one and for the
    /// line that says what is not loaded, which are no part of it.
    pub(super) fn document(&self, row: usize) -> Option<InTree<'_>> {
        if let At::Closed(at) = self.at(row)? {
            return Some(InTree {
                row: self.rows.get(at)?,
                there: !self.missing.contains(&at),
                itself: true,
            });
        }
        let path = self.path(row)?;
        if let Some(Step::Group(_) | Step::Status) = path.steps().last() {
            return None;
        }
        let (document, at, _) = path.cell()?;
        let Node::Record(row) = self.resolve(&self.input(), document.steps())? else {
            return None;
        };
        Some(InTree {
            row,
            there: match document.steps() {
                [_] => !self.missing.contains(&at),
                _ => !row.is_deleted(),
            },
            itself: document == path,
        })
    }

    /// Whether `row` only says what is not loaded.
    pub(super) fn is_status(&self, row: usize) -> bool {
        matches!(self.at(row), Some(At::Open(flat)) if matches!(flat.kind, NodeKind::Status(_)))
    }

    /// Whether `row` is a collection below a document.
    pub(super) fn is_group(&self, row: usize) -> bool {
        matches!(
            self.path(row).as_ref().map(NodePath::steps),
            Some([.., Step::Group(_)])
        )
    }

    /// The node that a press on `row` loads something below: what the line that says that it is
    /// not loaded is about, or a collection that is opened for the first time.
    pub(super) fn to_load(&self, row: usize) -> Option<NodePath> {
        let path = self.path(row)?;
        match path.steps().split_last()? {
            (Step::Status, above) => {
                let node = self.flat(row)?.kind;
                let loads = matches!(
                    node,
                    NodeKind::Status(StatusKind::NotLoaded | StatusKind::Failed | StatusKind::More)
                );
                loads.then(|| NodePath(above.to_vec()))
            }
            (Step::Group(_), _) => self.children.get(path.steps()).is_none().then_some(path),
            _ => None,
        }
    }

    /// How many characters wide the names are, of the first nodes that are open, each with how
    /// deep it is: the level of each counts for `indent` characters (UX-208).
    pub(super) fn widest(&self, indent: usize) -> usize {
        let input = self.input();
        let flats = self.unfolded.iter().flat_map(|open| &open.flats);
        let wide = |flat: &Flat| {
            let node = self.resolve(&input, flat.path.steps());
            let name = match tree_status(flat, node.as_ref()) {
                Some([name, _]) => name.chars().count(),
                None => tree_nodes::name_of(flat, node.as_ref(), &input)
                    .chars()
                    .count(),
            };
            let depth = flat.depth.saturating_sub(self.top());
            name.saturating_add(depth.saturating_mul(indent))
        };
        let flats = flats.take(TREE_MEASURED_NODES);
        flats.map(wide).max().unwrap_or(0)
    }

    /// What the closed document `record` at `row` shows on its line (UX-209).
    fn line(&self, row: usize, record: &DataRow) -> Option<String> {
        if !self.document(row)?.there || self.open.contains(&self.path(row)?) {
            return None;
        }
        let Writes { previewing, origin } = &self.writes;
        origin.line(record, previewing, &self.show)
    }

    /// The value at `row`; none for a document.
    pub(super) fn value(&self, row: usize) -> Option<&Value> {
        match self.resolve(&self.input(), self.path(row)?.steps())? {
            Node::Value(value) => Some(value),
            _ => None,
        }
    }

    /// What is at `rows`, by the documents it is of, and how many of those rows hold no value: a
    /// collection, or a path without a document.
    pub(super) fn picked(&self, rows: &[usize]) -> (Vec<Picked<'_>>, usize) {
        let mut picked: Vec<Picked<'_>> = Vec::new();
        let mut without = 0_usize;
        for row in rows {
            // A value of a document that was deleted is still shown.
            let holds = self.document(*row).filter(|it| it.there || !it.itself);
            let Some(document) = holds else {
                without = without.saturating_add(1);
                continue;
            };
            let pick = match self.at(*row) {
                Some(At::Open(flat)) if !document.itself => {
                    let steps = flat.path.steps();
                    let is_document = |step: &Step| matches!(step, Step::Row(_));
                    let above = steps.iter().rposition(is_document);
                    let below = above.map_or(0, |at| at.saturating_add(1));
                    Pick::Value(steps.get(below..).unwrap_or_default())
                }
                _ => Pick::Document,
            };
            match picked.last_mut() {
                // What is in a document stands together.
                Some(last) if std::ptr::eq(last.row, document.row) => last.picks.push(pick),
                _ => picked.push(Picked {
                    row: document.row,
                    picks: vec![pick],
                }),
            }
        }
        (picked, without)
    }

    /// The name at `row` as it is stored, for copying; what is drawn is marked and cut.
    pub(super) fn raw_name(&self, row: usize) -> String {
        let path = self.path(row);
        match path.as_ref().and_then(|path| path.steps().last()) {
            Some(Step::Row(_)) => self
                .document(row)
                .map_or_else(String::new, |document| document.row.id.clone()),
            Some(Step::Field(name) | Step::Group(name)) => name.clone(),
            Some(Step::Index(at)) => format!("[{at}]"),
            Some(Step::Status) | None => String::new(),
        }
    }
}

/// A document of the tree, as [`Nodes::document`] finds it.
pub(super) struct InTree<'a> {
    pub row: &'a DataRow,
    /// There is one at its path.
    pub there: bool,
    /// What was asked about is the document itself, not a value in it.
    pub itself: bool,
}

/// What the line `flat` says of what is not loaded: its state, and what the user can do. None for
/// a node of the data.
fn tree_status(flat: &Flat, node: Option<&Node<'_>>) -> Option<[String; 2]> {
    let NodeKind::Status(kind) = flat.kind else {
        return None;
    };
    let below_document = matches!(flat.path.parent().last(), Some(Step::Row(_)));
    let unread = match node {
        Some(Node::Status(Some(Lazy::Rows { unread, .. }), _)) => *unread,
        _ => 0,
    };
    let what = if below_document {
        tr!("Collections")
    } else {
        tr!("Documents")
    };
    Some(match kind {
        StatusKind::NotLoaded => [what, tr!("Not loaded. Press Enter to load them.")],
        StatusKind::Loading => [tr!("Loading…"), String::new()],
        StatusKind::Failed => [
            tr!("Not loaded"),
            tr!(
                "{why}. Press Enter to try again.",
                why = failure(node).unwrap_or_default()
            ),
        ],
        StatusKind::More => [
            tr!("More may exist"),
            tr!("Press Enter to load the next page."),
        ],
        StatusKind::Empty if unread > 0 => [unread_words(unread), String::new()],
        StatusKind::Empty => [tr!("No documents"), String::new()],
    })
}

/// Why what the line `node` stands for could not be loaded, with a capital letter at first.
fn failure(node: Option<&Node<'_>>) -> Option<String> {
    let Some(Node::Status(Some(Lazy::Failed(why)), _) | Node::Status(_, Some(Tail::Failed(why)))) =
        node
    else {
        return None;
    };
    Some(capital(why))
}

/// `text` with a capital letter at first.
pub(super) fn capital(text: &str) -> String {
    let mut characters = text.chars();
    let first = characters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(characters).collect()
}

/// What stands over a text of JSON: that it is for reading only (UX-111), and which JSON it is.
pub(super) fn read_only_words(json: &JsonViewState) -> String {
    if json.is_large() {
        tr!("Read-only. The text is above 1 MiB, so it is drawn without colors and folding.")
    } else if json.form == JsonForm::Plain {
        tr!("Read-only. Plain JSON loses the types of values.")
    } else {
        tr!("Read-only. Typed JSON keeps the type of every value.")
    }
}

pub(super) fn unread_words(count: u64) -> String {
    tr!(
        one: "{count} document cannot be read here",
        other: "{count} documents cannot be read here",
        count = count
    )
}

pub(super) fn documents_words(count: usize, more: bool) -> String {
    if more {
        tr!(
            one: "{count} document loaded, more may exist",
            other: "{count} documents loaded, more may exist",
            count = count
        )
    } else {
        tr!(one: "{count} document", other: "{count} documents", count = count)
    }
}

/// What the line of a collection says of what is loaded of it.
fn group_words(lazy: Option<&Lazy>, more: bool) -> String {
    let Some(Lazy::Rows {
        rows,
        deleted,
        unread,
        ..
    }) = lazy
    else {
        return tr!("Not loaded");
    };
    let count = rows.len().saturating_sub(*deleted);
    let mut said = documents_words(count, more);
    if *unread > 0 {
        said = [said, unread_words(*unread)].join(". ");
    }
    said
}

impl Rows for Nodes {
    fn count(&self) -> usize {
        let below = |sum: usize, it: &Unfolded| sum.saturating_add(it.flats.len());
        let unfolded = self.unfolded.iter().fold(0, below);
        if self.root.is_some() {
            return unfolded;
        }
        let closed = self.shown().saturating_sub(self.unfolded.len());
        closed.saturating_add(unfolded)
    }

    fn among(&self, row: usize) -> Option<(usize, usize)> {
        let at = match self.at(row)? {
            At::Closed(at) => at,
            At::Open(flat) => match flat.path.steps() {
                [Step::Row(at)] => *at,
                _ => return Some((flat.position, flat.siblings)),
            },
        };
        Some((self.nth(at)?.saturating_add(1), self.shown()))
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        let Some(flat) = self.flat(row) else {
            return Cell::default();
        };
        let input = self.input();
        let node = self.resolve(&input, flat.path.steps());
        if let Some([name, said]) = tree_status(&flat, node.as_ref()) {
            let cell = |text: String| Cell::new(text).manner(Manner::Quiet);
            return match column {
                NAME => cell(name),
                VALUE if !said.is_empty() => {
                    let cell = cell(said);
                    match failure(node.as_ref()) {
                        Some(why) => cell.tip(why),
                        None => cell,
                    }
                }
                _ => cell(String::new()).spoken(tr!("empty")),
            };
        }
        match (column, &node) {
            (NAME, Some(Node::Record(record))) => {
                let missing = self.document(row).is_some_and(|document| !document.there);
                let cell = id_cell(record, missing, &self.show);
                if missing {
                    cell
                } else {
                    cell.icon(Icon::FileText)
                }
            }
            (NAME, Some(Node::Group(_))) => {
                Cell::new(tree_nodes::name_of(&flat, node.as_ref(), &input)).icon(Icon::Folder)
            }
            (KIND, Some(Node::Group(_))) => Cell::new(tr!("Collection")).manner(Manner::Quiet),
            (VALUE, Some(Node::Group(lazy))) => {
                let more = self.children.tail(flat.path.steps()).is_some();
                Cell::new(group_words(*lazy, more)).manner(Manner::Quiet)
            }
            (NAME, _) => Cell::new(tree_nodes::name_of(&flat, node.as_ref(), &input)),
            (KIND, Some(Node::Record(_))) => Cell::new(tr!("Document")).manner(Manner::Quiet),
            (KIND, Some(Node::Value(value))) => {
                Cell::new(type_name(value.kind())).manner(Manner::Quiet)
            }
            (VALUE, Some(Node::Record(record))) => {
                let count = tr!(
                    one: "{count} field",
                    other: "{count} fields",
                    count = record.fields.len()
                );
                match self.line(row, record) {
                    // Nothing of what is chosen is in it.
                    Some(line) if line.is_empty() => Cell::new(line).spoken(count),
                    Some(line) => Cell::new(line),
                    None => Cell::new(count).manner(Manner::Quiet),
                }
            }
            (VALUE, Some(Node::Value(value))) => {
                cell_of(&show(Some(value), &self.show.context()), false)
            }
            _ => Cell::default(),
        }
    }

    fn beside(&self, with: usize, row: usize) -> bool {
        // A line that says what is not loaded is none of the items.
        !self.is_status(row)
            && (self.are_siblings(with, row)
                || self.across && self.is_document(with) && self.is_document(row))
    }

    fn joins(&self, with: usize, row: usize) -> bool {
        !self.is_status(row) && (self.across || self.are_siblings(with, row))
    }

    fn gathers(&self) -> bool {
        self.across
    }

    fn refers(&self, row: usize, column: &str) -> bool {
        column == VALUE && matches!(self.value(row), Some(Value::Reference(_)))
    }

    fn level(&self, row: usize) -> usize {
        match self.at(row) {
            Some(At::Open(flat)) => flat.depth.saturating_sub(self.top()),
            _ => 0,
        }
    }

    fn open(&self, row: usize) -> Option<bool> {
        let flat = self.flat(row).filter(|flat| flat.expandable)?;
        Some(self.open.contains(&flat.path))
    }
}

/// The column of a text.
pub(super) const LINE: &str = "line";

/// A text that is there as a whole, folded as the user folded it.
pub(super) struct Whole {
    prepared: Rc<Prepared>,
    visible: Vec<usize>,
    folded: BTreeSet<usize>,
    markers: Option<Markers>,
    marks: RefCell<LineMarks>,
    /// The documents whose text it is, by their lines; none for a value or one document.
    documents: Option<ListedJson>,
    /// The one document that all of it is of, or is a part of.
    single: Option<Arc<DataRow>>,
}

/// JSON as its lines, folded as the user folded them (UX-111). A large one is written a document
/// at a time as it is read, and has no folds.
pub(super) enum Lines {
    Whole(Whole),
    Listed(ListedLines),
}

impl Lines {
    pub(super) fn new(state: &JsonViewState, prepared: Rc<Prepared>) -> Self {
        Self::Whole(Whole {
            prepared,
            visible: state.visible.clone(),
            folded: state.folded.clone(),
            markers: state.markers.clone(),
            marks: RefCell::default(),
            documents: None,
            single: None,
        })
    }

    /// The text of `documents`, whose lines are known by them.
    pub(super) fn of(mut self, documents: Option<ListedJson>) -> Self {
        if let Self::Whole(whole) = &mut self {
            whole.documents = documents;
        }
        self
    }

    /// The text of `row`, or of a value in it.
    pub(super) fn of_one(mut self, row: Option<Arc<DataRow>>) -> Self {
        if let Self::Whole(whole) = &mut self {
            whole.single = row;
        }
        self
    }

    /// The document that the line at `row` is of; none for those around all documents.
    pub(super) fn shown_at(&self, row: usize) -> Option<&DataRow> {
        let of_all = match self {
            Self::Whole(whole) => whole.single.as_deref(),
            Self::Listed(_) => None,
        };
        of_all.or_else(|| Some(self.document(row)?.0))
    }

    /// The document that `row` shows a line of, and all lines it is on.
    pub(super) fn document(&self, row: usize) -> Option<(&DataRow, Range<usize>)> {
        let documents = match self {
            Self::Whole(whole) => whole.documents.as_ref()?,
            Self::Listed(listed) => listed.json(),
        };
        let (document, lines) = documents.document_at(self.line(row)?)?;
        Some((document, lines))
    }

    /// The documents whose first line, which names them, is among `rows`.
    pub(super) fn documents_among(&self, rows: &BTreeSet<usize>) -> Vec<&DataRow> {
        let mut found = Vec::new();
        let mut from = 0;
        while let Some(row) = rows.range(from..).next().copied() {
            let Some((document, lines)) = self.document(row) else {
                from = row.saturating_add(1);
                continue;
            };
            if self.line(row) == Some(lines.start) {
                found.push(document);
            }
            // The rest of it names no other.
            from = self.row_from(lines.end).max(row.saturating_add(1));
        }
        found
    }

    /// The first row that shows `line` or one after it.
    fn row_from(&self, line: usize) -> usize {
        match self {
            Self::Whole(whole) => whole.visible.partition_point(|shown| *shown < line),
            Self::Listed(_) => line,
        }
    }

    pub(super) fn listed(json: ListedJson) -> Self {
        Self::Listed(ListedLines::new(json))
    }

    /// The line of the text that `row` shows.
    pub(super) fn line(&self, row: usize) -> Option<usize> {
        match self {
            Self::Whole(whole) => whole.visible.get(row).copied(),
            Self::Listed(_) => (row < self.lines()).then_some(row),
        }
    }

    /// Where the lines that `before` shows at `rows` are now, by the document and the field each
    /// shows. With `or_above`, one that is folded away is where the line that folds it is.
    pub(super) fn places_from(
        &self,
        before: &Self,
        rows: &BTreeSet<usize>,
        or_above: bool,
    ) -> HashMap<usize, usize> {
        let lines = rows
            .iter()
            .filter_map(|row| Some((*row, before.line(*row)?)));
        let (rows, lines): (Vec<usize>, Vec<usize>) = lines.unzip();
        let found = rows.into_iter().zip(self.lines_from(before, &lines));
        found
            .filter_map(|(row, line)| Some((row, self.place_of_line(line?, or_above)?)))
            .collect()
    }

    /// Where the selected `rows` of `before` are now, with the lines that were `folded` away. A
    /// line that is there and is not shown is folded away.
    pub(super) fn selection_from(
        &self,
        before: &Self,
        rows: &BTreeSet<usize>,
        folded: &mut Vec<usize>,
    ) -> BTreeSet<usize> {
        let shown = rows.iter().filter_map(|row| before.line(*row));
        let lines: Vec<usize> = shown.chain(std::mem::take(folded)).collect();
        let mut selected = BTreeSet::new();
        for line in self.lines_from(before, &lines).into_iter().flatten() {
            match self.place_of_line(line, false) {
                Some(row) => {
                    selected.insert(row);
                }
                None => folded.push(line),
            }
        }
        selected
    }

    /// Where `lines` of `before` are now, in the same order, folded away or not.
    fn lines_from(&self, before: &Self, lines: &[usize]) -> Vec<Option<usize>> {
        let mut found = match (self, before) {
            (Self::Listed(now), Self::Listed(before)) => now.lines_from(before, lines),
            // Only its folds are others.
            (Self::Whole(now), Self::Whole(before))
                if now.prepared.text == before.prepared.text =>
            {
                lines.iter().copied().map(Some).collect()
            }
            _ if lines.is_empty() => Vec::new(),
            _ => {
                let now: HashMap<u64, usize> = (0..self.lines())
                    .map(|line| (self.mark(line), line))
                    .collect();
                let place = |line: &usize| now.get(&before.mark(*line)).copied();
                lines.iter().map(place).collect()
            }
        };
        // The first line begins the text, whatever it holds.
        for (line, found) in lines.iter().zip(&mut found) {
            if *line == 0 {
                *found = Some(0);
            }
        }
        found
    }

    /// The row that shows `line`, or with `or_above` the one that folds it away.
    fn place_of_line(&self, line: usize, or_above: bool) -> Option<usize> {
        match self {
            Self::Whole(whole) => match whole.visible.binary_search(&line) {
                Ok(row) => Some(row),
                Err(after) => after.checked_sub(1).filter(|_| or_above),
            },
            Self::Listed(_) => (line < self.lines()).then_some(line),
        }
    }

    /// The text of `row` as it was written, with what it folds away.
    pub(super) fn text(&self, row: usize) -> String {
        self.written(row, self.open(row) == Some(false))
    }

    /// The text of `row` with all that it opens, folded or not.
    pub(super) fn part(&self, row: usize) -> String {
        self.written(row, true)
    }

    /// Whether `row` opens the whole text, so that its part is all of it.
    pub(super) fn opens_all(&self, row: usize) -> bool {
        self.line(row) == Some(0) && self.open(row).is_some()
    }

    pub(super) fn lines(&self) -> usize {
        match self {
            Self::Whole(whole) => whole.prepared.outline.len(),
            Self::Listed(listed) => listed.json().lines(),
        }
    }

    /// The first line that is not as it was in `before`.
    pub(super) fn same_as(&self, before: &Self) -> usize {
        match (self, before) {
            (Self::Listed(now), Self::Listed(before)) => now.json().changed_since(before.json()),
            _ => 0,
        }
    }

    /// What tells a line from the others by the document and the field it shows. Those before it
    /// are read for it once.
    pub(super) fn mark(&self, line: usize) -> u64 {
        match self {
            Self::Whole(whole) => {
                let Prepared { text, outline, .. } = &*whole.prepared;
                whole.marks.borrow_mut().of(text, outline, line)
            }
            Self::Listed(listed) => listed.mark(line),
        }
    }

    /// A line of the text as it is drawn, folded away or not.
    pub(super) fn drawn(&self, line: usize) -> String {
        inert_json(&self.raw(line))
    }

    /// A line of the text as it is written.
    fn raw(&self, line: usize) -> Cow<'_, str> {
        touch(1);
        match self {
            Self::Whole(whole) => {
                let Prepared { text, outline, .. } = &*whole.prepared;
                Cow::Borrowed(outline.line(text, line))
            }
            Self::Listed(listed) => Cow::Owned(listed.line(line)),
        }
    }

    /// The line that ends what `line` opens.
    fn end_of(&self, line: usize) -> Option<usize> {
        match self {
            Self::Whole(whole) => whole.prepared.outline.folds.get(line).copied().flatten(),
            Self::Listed(_) => None,
        }
    }

    fn written(&self, row: usize, whole: bool) -> String {
        let Some(line) = self.line(row) else {
            return String::new();
        };
        let last = self.end_of(line).filter(|_| whole).unwrap_or(line);
        let lines: Vec<_> = (line..=last).map(|line| self.raw(line)).collect();
        lines.join("\n")
    }
}

const fn ink_of(piece: Piece) -> Option<Ink> {
    match piece {
        Piece::String => Some(Ink::Data(Color::Text)),
        Piece::Number => Some(Ink::Data(Color::Number)),
        Piece::Literal => Some(Ink::Data(Color::Truth)),
        Piece::Marker => Some(Ink::Data(Color::Time)),
        Piece::Punctuation => Some(Ink::Quiet),
        Piece::Key | Piece::Space | Piece::Other => None,
    }
}

impl Rows for Lines {
    fn count(&self) -> usize {
        match self {
            Self::Whole(whole) => whole.visible.len(),
            Self::Listed(_) => self.lines(),
        }
    }

    fn drawing(&self, rows: Range<usize>) {
        if let Self::Listed(listed) = self {
            listed.show(rows);
        }
    }

    fn cell(&self, row: usize, _: &str) -> Cell {
        let Some(line) = self.line(row) else {
            return Cell::default();
        };
        let mut text = self.drawn(line);
        let mut inks: Vec<(Range<usize>, Ink)> = Vec::new();
        if let Self::Whole(whole) = self
            && !whole.prepared.large
            && let Some(markers) = &whole.markers
        {
            inks.extend(
                lex_line(&text, markers)
                    .into_iter()
                    .filter_map(|token| Some((token.range, ink_of(token.piece)?))),
            );
        }
        if self.open(row) == Some(false) {
            let from = text.len();
            text.push_str(" …");
            inks.push((from..text.len(), Ink::Quiet));
        }
        Cell::new(text).inks(inks)
    }

    fn number(&self, row: usize) -> usize {
        self.line(row).unwrap_or(row).saturating_add(1)
    }

    fn open(&self, row: usize) -> Option<bool> {
        let line = self.line(row)?;
        self.end_of(line)?;
        match self {
            Self::Whole(whole) => Some(!whole.folded.contains(&line)),
            Self::Listed(_) => None,
        }
    }
}

/// Where a field leads.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Lead {
    /// To the document that it refers to.
    Document(Reference),
    /// To the web address that it holds, after a question (SEC-032).
    Address(String),
}

/// The fields of a document for the details panel, and where each leads.
pub(super) fn fields_of(row: &DataRow, show: &Showing) -> (Vec<Field>, Vec<Option<Lead>>) {
    row.fields
        .iter()
        .map(|(name, value)| {
            let kind = value.kind();
            let label = value::inert(name).0;
            let shown = value::show_whole(value, &show.context());
            let about = shown.tooltip();
            let field = match value {
                Value::Array(_) | Value::Map(_) => {
                    Field::json(label, type_name(kind), value_text(value, &show.this))
                }
                Value::String(_) if shown.stand_in => {
                    Field::new(label, type_name(kind), shown.text, Color::Null).label()
                }
                _ if shown.stand_in => Field::new(label, type_name(kind), shown.text, Color::Null),
                _ => Field::new(label, type_name(kind), shown.text, color_of(kind)),
            };
            let field = match about {
                Some(about) if shown.approximate.is_empty() => field.about(about),
                Some(about) => field.approximate(about),
                None => field,
            };
            match value {
                Value::Reference(reference)
                    if reference.database.project() == show.this.project() =>
                {
                    let name = tr!("Open {path}", path = shown.accessible.as_str());
                    (field.opens(name), Some(Lead::Document(reference.clone())))
                }
                Value::String(text) if value::link(text).is_some() => {
                    let name = tr!(
                        "Open the web address in {field}…",
                        field = value::inert(name).0
                    );
                    (field.opens(name), Some(Lead::Address(text.clone())))
                }
                Value::String(text) if value::is_long_link(text) => {
                    let name = tr!(
                        "Open the web address in {field}…",
                        field = value::inert(name).0
                    );
                    let field = field.opens(name).unless(value::long_link_words());
                    (field, None)
                }
                _ => (field, None),
            }
        })
        .unzip()
}

/// The times of a document with their names, as the server gave them.
pub(super) fn times_of(row: &DataRow, show: &Showing) -> Vec<(String, String)> {
    metadata()
        .into_iter()
        .zip(&row.metadata)
        // When it was created and last changed. Its page says nothing of a document in its tab.
        .take(2)
        .map(|(column, value)| {
            let text = match value {
                Some(firecraft_ui_core::data_views::rows::MetaValue::Value(value)) => {
                    let shown =
                        firecraft_ui_core::data_views::value::show(Some(value), &show.context());
                    match shown.utc {
                        Some(utc) if utc != shown.text => {
                            tr!("{time} ({utc})", time = shown.text, utc = utc)
                        }
                        _ => shown.text,
                    }
                }
                _ => tr!("not known"),
            };
            (column.label, text)
        })
        .collect()
}

/// A value as a copied cell writes it.
pub(super) fn copied(value: Option<&Value>, show: &Showing) -> String {
    cell_text(value, &show.this)
}

#[cfg(test)]
mod tests {
    use firecraft_ports::UnknownTimeFormat;
    use firecraft_testkit::covers;

    use super::*;

    #[test]
    fn the_rows_of_the_tree_are_those_of_all_documents_gone_through() {
        covers!(UI: "UX-110", "FS-053");
        let row = |at: usize| {
            let inner = Value::Map([("deep".to_owned(), Value::Null)].into_iter().collect());
            let fields = [("a".to_owned(), Value::Null), ("map".to_owned(), inner)];
            DataRow {
                mark: None,
                gone: None,
                id: format!("d{at}"),
                // One that has nothing to open.
                fields: fields.into_iter().filter(|_| at != 4).collect(),
                metadata: Vec::new(),
            }
        };
        let rows: Vec<DataRow> = (0..9).map(row).collect();
        let map = |at: usize| NodePath::row(at).with(Step::Field("map".to_owned()));
        let opens = [
            vec![],
            vec![NodePath::row(0)],
            vec![NodePath::row(8), map(8), NodePath::row(2), map(3)],
            vec![NodePath::row(4), NodePath::row(5), NodePath::row(6), map(6)],
        ];
        for open in opens {
            for passes in [
                None,
                Some(vec![]),
                Some(vec![0, 2, 3, 6]),
                Some(vec![4, 5, 8]),
            ] {
                let show = Showing {
                    settings: DisplaySettings::default(),
                    this: DatabaseName::new("demo-project", "(default)").unwrap(),
                    system: Rc::new(SystemTime::new(Arc::new(UnknownTimeFormat))),
                };
                let mut nodes = Nodes {
                    rows: rows.iter().cloned().map(Arc::new).collect(),
                    missing: List::default(),
                    passes: passes.clone().map(|it| it.into_iter().collect()),
                    unfolded: Vec::new(),
                    open: open.iter().cloned().collect(),
                    root: None,
                    only: None,
                    lazy: true,
                    show,
                    children: LoadedChildren::default(),
                    below: 0,
                    across: false,
                    writes: Writes::default(),
                    base: Some(((0, 0), String::new())),
                };
                nodes.unfold();
                let input = TreeInput {
                    rows: &rows,
                    ..nodes.input()
                };
                let mut all = tree_nodes::nodes(&input, Some(&nodes.open));
                all.retain(|flat| match (flat.path.steps().first(), &passes) {
                    (Some(Step::Row(at)), Some(passes)) => passes.contains(at),
                    _ => true,
                });
                assert_eq!(nodes.count(), all.len());
                for (at, flat) in all.iter().enumerate() {
                    assert_eq!(nodes.path(at).as_ref(), Some(&flat.path));
                    assert_eq!(nodes.place(&flat.path), Some(at));
                    assert_eq!(nodes.level(at), flat.depth);
                    assert_eq!(nodes.open(at).is_some(), flat.expandable);
                }
                assert!(nodes.path(all.len()).is_none());
                assert!(nodes.place(&NodePath::row(9)).is_none());
            }
        }
    }

    #[test]
    fn many_nodes_are_found_again_in_one_pass_over_their_document() {
        covers!(UI: "UX-110", "UX-207");
        const COUNT: i64 = 400;
        let row = |id: &str, items: std::ops::Range<i64>| {
            let items = Value::Array(items.map(Value::Integer).collect());
            Arc::new(DataRow {
                mark: None,
                gone: None,
                id: id.to_owned(),
                fields: [("items".to_owned(), items)].into_iter().collect(),
                metadata: Vec::new(),
            })
        };
        let nodes = |rows: Vec<Arc<DataRow>>, open: Vec<NodePath>| {
            let mut nodes = Nodes {
                rows: rows.into_iter().collect(),
                missing: List::default(),
                passes: None,
                unfolded: Vec::new(),
                open: open.into_iter().collect(),
                root: None,
                only: None,
                lazy: true,
                show: Showing {
                    settings: DisplaySettings::default(),
                    this: DatabaseName::new("demo-project", "(default)").unwrap(),
                    system: Rc::new(SystemTime::new(Arc::new(UnknownTimeFormat))),
                },
                children: LoadedChildren::default(),
                below: 0,
                across: false,
                writes: Writes::default(),
                base: Some(((0, 0), String::new())),
            };
            nodes.unfold();
            nodes
        };
        let items = |at: usize| NodePath::row(at).with(Step::Field("items".to_owned()));
        let before = nodes(
            vec![row("b", 0..COUNT), row("c", 0..1)],
            vec![NodePath::row(0), items(0)],
        );
        let all: BTreeSet<usize> = (0..before.count()).collect();
        // Another came before it and is open, and it has one element fewer.
        let now = nodes(
            vec![row("a", 0..COUNT), row("b", 1..COUNT), row("c", 0..1)],
            vec![NodePath::row(0), items(0), NodePath::row(1), items(1)],
        );
        let looked = LOOKED_AT.with(Counter::get);
        let mut folded = Vec::new();
        let selected = now.selection_from(&before, &all, &mut folded);
        let places = now.places_from(&before, &all, false);
        let spent = LOOKED_AT.with(Counter::get).saturating_sub(looked);
        assert_eq!(selected.len(), all.len().saturating_sub(1));
        assert_eq!(places.len(), selected.len());
        assert!(folded.is_empty(), "what is gone is not folded away");
        let count = u64::try_from(all.len()).unwrap();
        assert!(spent <= count.saturating_mul(2), "{spent} for {count}");
        // Folded, what it holds waits for being opened again.
        let closed = nodes(vec![row("b", 0..COUNT), row("c", 0..1)], Vec::new());
        let two = closed.selection_from(&before, &all, &mut folded);
        assert_eq!(two, BTreeSet::from([0, 1]));
        assert_eq!(folded.len(), all.len().saturating_sub(2));
        assert_eq!(before.selection_from(&closed, &two, &mut folded), all);
        assert!(folded.is_empty());
    }
}
