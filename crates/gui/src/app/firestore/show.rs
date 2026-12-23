//! Documents as the rows of a table, of a tree and of a text. Each is a view over what is
//! loaded: a cell is written only when it is drawn.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Kind, Reference, Value};
use firecraft_ui_core::app::front::firestore::collection::Column as FieldColumn;
use firecraft_ui_core::app::front::firestore::rows::metadata;
use firecraft_ui_core::data_views::copy::cell_text;
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::json::{Markers, Piece, inert_json, lex_line, value_text};
use firecraft_ui_core::data_views::json_state::{JsonViewState, Prepared};
use firecraft_ui_core::data_views::layout::{ColumnKey, value_at};
use firecraft_ui_core::data_views::line_marks::LineMarks;
use firecraft_ui_core::data_views::previews::RecordPreview;
use firecraft_ui_core::data_views::rows::{DataRow, More};
use firecraft_ui_core::data_views::settings::DisplaySettings;
use firecraft_ui_core::data_views::tree_nodes::{
    self, Flat, LoadedChildren, Node, NodePath, Step, TreeInput,
};
use firecraft_ui_core::data_views::value::{self, ShowContext, Shown, show, show_id};
use firecraft_ui_core::dates::SystemTime;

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

/// The cell of a value. With `typed`, it says its type too, since nothing else does.
fn cell_of(shown: &Shown, typed: bool) -> Cell {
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
    match shown.tooltip() {
        Some(tip) => cell.tip(tip),
        None => cell,
    }
}

fn id_cell(id: &str, missing: bool, show: &Showing) -> Cell {
    let shown = show_id(id, &show.settings);
    if missing {
        let text = tr!("{id} · No document", id = shown.text.as_str());
        return Cell::new(text).manner(Manner::Quiet).icon(Icon::Minus);
    }
    let cell = Cell::new(shown.text.clone()).spoken(shown.accessible.clone());
    match shown.tooltip() {
        Some(tip) => cell.mark(DataIcon::Approximate).tip(tip),
        None => cell,
    }
}

/// The documents of a collection, one in each row and a field in each column (FS-022).
pub(super) struct Documents {
    pub rows: Arc<Vec<DataRow>>,
    pub order: Arc<Vec<usize>>,
    pub missing: Arc<BTreeSet<usize>>,
    /// By the columns' names: where the value is, and whether the column's values share a type.
    pub columns: HashMap<String, (ColumnKey, bool)>,
    pub show: Showing,
}

impl Documents {
    pub(super) fn new(
        rows: &Arc<Vec<DataRow>>,
        order: &Arc<Vec<usize>>,
        missing: &Arc<BTreeSet<usize>>,
        columns: &[FieldColumn],
        show: Showing,
    ) -> Self {
        Self {
            rows: rows.clone(),
            order: order.clone(),
            missing: missing.clone(),
            columns: columns
                .iter()
                .map(|column| (column.name(), (column.key.clone(), column.kind.is_some())))
                .collect(),
            show,
        }
    }

    pub(super) fn row(&self, place: usize) -> Option<(usize, &DataRow)> {
        let at = *self.order.get(place)?;
        Some((at, self.rows.get(at)?))
    }

    pub(super) fn key(&self, name: &str) -> Option<&ColumnKey> {
        self.columns.get(name).map(|(key, _)| key)
    }

    pub(super) const fn this(&self) -> &DatabaseName {
        &self.show.this
    }

    /// The text of the cell at `place` in the column `name`, uncut.
    pub(super) fn text(&self, place: usize, name: &str) -> Option<String> {
        let (_, row) = self.row(place)?;
        match &self.columns.get(name)?.0 {
            ColumnKey::Id => Some(show_id(&row.id, &self.show.settings).text),
            ColumnKey::Field(path) => {
                let value = value_at(&row.fields, path)?;
                Some(value::display_text(Some(value), &self.show.context()))
            }
            ColumnKey::Metadata(_) => None,
        }
    }

    /// The value of the document at `place` in the column `name`; its ID as text.
    pub(super) fn value(&self, place: usize, name: &str) -> Option<Value> {
        let (_, row) = self.row(place)?;
        match &self.columns.get(name)?.0 {
            ColumnKey::Id => Some(Value::String(row.id.clone())),
            ColumnKey::Field(path) => value_at(&row.fields, path).cloned(),
            ColumnKey::Metadata(_) => None,
        }
    }
}

impl Rows for Documents {
    fn count(&self) -> usize {
        self.order.len()
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        let (Some((at, row)), Some((key, shared))) = (self.row(row), self.columns.get(column))
        else {
            return Cell::default();
        };
        match key {
            ColumnKey::Id => id_cell(&row.id, self.missing.contains(&at), &self.show),
            ColumnKey::Field(path) => cell_of(
                &show(value_at(&row.fields, path), &self.show.context()),
                !shared,
            ),
            ColumnKey::Metadata(_) => Cell::default(),
        }
    }
}

/// The columns of the tree.
pub(super) const NAME: &str = "name";
pub(super) const KIND: &str = "kind";
pub(super) const VALUE: &str = "value";

/// Takes a node: its steps below its document, its name and its value.
type Visit<'a> = dyn FnMut(&[Step], &str, Option<&str>) + 'a;

/// Documents, or the fields of one, as a tree (UX-110).
pub(super) struct Nodes {
    rows: Arc<Vec<DataRow>>,
    missing: Arc<BTreeSet<usize>>,
    flats: Vec<Flat>,
    /// The documents that the local filter lets through; none while nothing is filtered.
    passes: Option<BTreeSet<usize>>,
    /// The nodes that are open.
    open: HashSet<NodePath>,
    /// The tree shows one document, whose fields are at the top.
    alone: bool,
    show: Showing,
    children: LoadedChildren,
    preview: RecordPreview,
}

impl Nodes {
    /// The tree of `rows`, of which the nodes in `open` are open. `alone` shows the fields of
    /// the one document there is.
    pub(super) fn new(
        rows: Arc<Vec<DataRow>>,
        missing: Arc<BTreeSet<usize>>,
        open: &HashSet<NodePath>,
        alone: bool,
        show: Showing,
    ) -> Self {
        let mut open = open.clone();
        if alone {
            open.insert(NodePath::row(0));
        }
        let mut nodes = Self {
            rows,
            missing,
            flats: Vec::new(),
            passes: None,
            open,
            alone,
            show,
            children: LoadedChildren::default(),
            preview: RecordPreview::None,
        };
        let mut flats = tree_nodes::nodes(&nodes.input(), Some(&nodes.open));
        if alone && !flats.is_empty() {
            flats.remove(0);
        }
        nodes.flats = flats;
        nodes
    }

    /// Without the documents that are not in `passes`, when it is given (FS-053).
    pub(super) fn only(mut self, passes: Option<&BTreeSet<usize>>) -> Self {
        if let Some(passes) = passes {
            self.flats.retain(|flat| match flat.path.steps().first() {
                Some(Step::Row(row)) => passes.contains(row),
                _ => true,
            });
        }
        self.passes = passes.cloned();
        self
    }

    /// Everything that the document at `at` holds and that is a row of the tree when all is open,
    /// each with its name and, unless it holds others, its value. What it holds counts there.
    pub(super) fn each_of(&self, at: usize, visit: &mut Visit<'_>) {
        let Some(row) = self.rows.get(at..=at) else {
            return;
        };
        if self
            .passes
            .as_ref()
            .is_some_and(|passes| !passes.contains(&at))
        {
            return;
        }
        let input = TreeInput {
            rows: row,
            ..self.input()
        };
        for flat in tree_nodes::nodes(&input, None) {
            let steps = flat.path.steps();
            let below = steps.get(1..).unwrap_or_default();
            if below.is_empty() && self.alone {
                continue;
            }
            let node = tree_nodes::resolve(&input, steps);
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

    /// The row of the node at `path`, when it is not in a closed one.
    pub(super) fn place(&self, path: &NodePath) -> Option<usize> {
        self.flats.iter().position(|flat| flat.path == *path)
    }

    pub(super) fn documents(&self) -> &[DataRow] {
        &self.rows
    }

    fn input(&self) -> TreeInput<'_> {
        TreeInput {
            label: "",
            rows: &self.rows,
            more: More::None,
            count: None,
            editable: false,
            lazy: false,
            children: &self.children,
            record_kind: "",
            group_kind: "",
            metadata: &[],
            system_fields: &[],
            record_preview: &self.preview,
            expand_all_requests: 0,
            settings: &self.show.settings,
            this: &self.show.this,
            system: Some(&self.show.system),
        }
    }

    pub(super) fn path(&self, row: usize) -> Option<&NodePath> {
        self.flats.get(row).map(|flat| &flat.path)
    }

    /// The document that `row` is, or is in, as its place among the rows, and whether it is the
    /// document itself.
    pub(super) fn document(&self, row: usize) -> Option<(usize, bool)> {
        let path = self.path(row)?;
        let (_, at, _) = path.cell()?;
        Some((at, path.steps().len() == 1))
    }

    /// The value at `row`; none for a document.
    pub(super) fn value(&self, row: usize) -> Option<&Value> {
        match tree_nodes::resolve(&self.input(), self.path(row)?.steps())? {
            Node::Value(value) => Some(value),
            _ => None,
        }
    }

    /// The name at `row` as it is stored, for copying; what is drawn is marked and cut.
    pub(super) fn raw_name(&self, row: usize) -> String {
        match self.path(row).and_then(|path| path.steps().last()) {
            Some(Step::Row(at)) => self
                .rows
                .get(*at)
                .map_or_else(String::new, |row| row.id.clone()),
            Some(Step::Field(name) | Step::Group(name)) => name.clone(),
            Some(Step::Index(at)) => format!("[{at}]"),
            Some(Step::Status) | None => String::new(),
        }
    }
}

impl Rows for Nodes {
    fn count(&self) -> usize {
        self.flats.len()
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        let Some(flat) = self.flats.get(row) else {
            return Cell::default();
        };
        let input = self.input();
        let node = tree_nodes::resolve(&input, flat.path.steps());
        match (column, &node) {
            (NAME, Some(Node::Record(record))) => {
                let missing = self
                    .document(row)
                    .is_some_and(|(at, _)| self.missing.contains(&at));
                let cell = id_cell(&record.id, missing, &self.show);
                if missing {
                    cell
                } else {
                    cell.icon(Icon::FileText)
                }
            }
            (NAME, _) => Cell::new(tree_nodes::name_of(flat, node.as_ref(), &input)),
            (KIND, Some(Node::Record(_))) => Cell::new(tr!("Document")).manner(Manner::Quiet),
            (KIND, Some(Node::Value(value))) => {
                Cell::new(type_name(value.kind())).manner(Manner::Quiet)
            }
            (VALUE, Some(Node::Record(record))) => Cell::new(tr!(
                one: "{count} field",
                other: "{count} fields",
                count = record.fields.len()
            ))
            .manner(Manner::Quiet),
            (VALUE, Some(Node::Value(value))) => {
                cell_of(&show(Some(value), &self.show.context()), false)
            }
            _ => Cell::default(),
        }
    }

    fn level(&self, row: usize) -> usize {
        self.flats
            .get(row)
            .map_or(0, |flat| flat.depth.saturating_sub(usize::from(self.alone)))
    }

    fn open(&self, row: usize) -> Option<bool> {
        let flat = self.flats.get(row).filter(|flat| flat.expandable)?;
        Some(self.open.contains(&flat.path))
    }
}

/// The column of a text.
pub(super) const LINE: &str = "line";

/// JSON as its lines, folded as the user folded them (UX-111).
pub(super) struct Lines {
    prepared: Rc<Prepared>,
    visible: Vec<usize>,
    folded: BTreeSet<usize>,
    markers: Option<Markers>,
    marks: RefCell<LineMarks>,
}

impl Lines {
    pub(super) fn new(state: &JsonViewState, prepared: Rc<Prepared>) -> Self {
        Self {
            prepared,
            visible: state.visible.clone(),
            folded: state.folded.clone(),
            markers: state.markers.clone(),
            marks: RefCell::default(),
        }
    }

    /// The line of the text that `row` shows.
    pub(super) fn line(&self, row: usize) -> Option<usize> {
        self.visible.get(row).copied()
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
        self.prepared.outline.len()
    }

    /// What tells a line from the others by the document and the field it shows. Those before it
    /// are read for it once.
    pub(super) fn mark(&self, line: usize) -> u64 {
        let Prepared { text, outline, .. } = &*self.prepared;
        self.marks.borrow_mut().of(text, outline, line)
    }

    /// A line of the text as it is drawn, folded away or not.
    pub(super) fn drawn(&self, line: usize) -> String {
        inert_json(self.prepared.outline.line(&self.prepared.text, line))
    }

    fn written(&self, row: usize, whole: bool) -> String {
        let Some(line) = self.line(row) else {
            return String::new();
        };
        let outline = &self.prepared.outline;
        let end = outline.folds.get(line).copied().flatten();
        let last = end.filter(|_| whole).unwrap_or(line);
        (line..=last)
            .map(|line| outline.line(&self.prepared.text, line))
            .collect::<Vec<_>>()
            .join("\n")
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
        self.visible.len()
    }

    fn cell(&self, row: usize, _: &str) -> Cell {
        let Some(line) = self.line(row) else {
            return Cell::default();
        };
        let mut text = inert_json(self.prepared.outline.line(&self.prepared.text, line));
        let mut inks: Vec<(Range<usize>, Ink)> = Vec::new();
        if !self.prepared.large
            && let Some(markers) = &self.markers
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
        self.prepared.outline.folds.get(line).copied().flatten()?;
        Some(!self.folded.contains(&line))
    }
}

/// The fields of a document for the details panel, and what each refers to.
pub(super) fn fields_of(row: &DataRow, show: &Showing) -> (Vec<Field>, Vec<Option<Reference>>) {
    row.fields
        .iter()
        .map(|(name, value)| {
            let kind = value.kind();
            let label = value::inert(name).0;
            let shown = firecraft_ui_core::data_views::value::show(Some(value), &show.context());
            let field = match value {
                Value::Array(_) | Value::Map(_) => {
                    Field::json(label, type_name(kind), value_text(value, &show.this))
                }
                _ if shown.stand_in => Field::new(label, type_name(kind), shown.text, Color::Null),
                _ => Field::new(
                    label,
                    type_name(kind),
                    value::full_text(value, &show.context()),
                    color_of(kind),
                ),
            };
            match value {
                Value::Reference(reference)
                    if reference.database.project() == show.this.project() =>
                {
                    let name = tr!("Open {path}", path = shown.accessible.as_str());
                    (field.opens(name), Some(reference.clone()))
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
