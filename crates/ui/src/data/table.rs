//! The table of the shared data views (UX-100 to UX-108, UX-200 to UX-207, UX-217, UX-043,
//! UX-128, FS-021 to FS-023): rows handed in, drawn only where visible, with what the user asks
//! for coming back as [`TableAction`]s.
//!
//! The table knows no service and sends no request. What is local it does itself: sorting the
//! loaded rows, selecting, copying, finding, arranging columns. What needs a request or a write
//! (sorting on the server, a condition added to the query, editing a cell, a paste, a field
//! action) it returns as an action for the caller, which confirms, writes and reloads.
//!
//! [`TableState`] is what the caller keeps per tab: the column layout, the sort, the selection,
//! the find bar, whether the Compact class shows cards or the table. [`TableInput`] is what the
//! caller hands in each frame: the rows, whether more may exist, what the service allows.

use std::collections::{BTreeSet, HashMap};

use egui::accesskit::{Live, Role};
use egui::{
    Align2, Area, Event, FontId, Frame, Id, Key, Modifiers, Order, Pos2, Rect, Response, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use firecraft_i18n::tr;
use firecraft_model::firestore::query::{compare_ids, compare_values};
use firecraft_model::firestore::{DatabaseName, FieldPath, FieldPathRule, Kind, Map, Value};

use super::copy::{self, Copied};
use super::find::{self, FindState};
use super::glyphs::{DataIcon, KINDS, type_name};
use super::layout::{ColumnKey, ColumnLayout, Discovery, nested_names, value_at};
use super::paste::{self, PasteError, PasteTarget, PastedCell, Refusal};
use super::settings::DisplaySettings;
use super::value::{self, ShowContext, Shown};
use super::{
    APPROXIMATE_MARK, CELL_TEXT, CURRENT_MATCH, HEADER_TEXT, MATCH_FRAME, SELECTED_EDGE_INK,
    SORT_MARK, STAND_IN_TEXT, TYPE_ICON,
};
use crate::a11y;
use crate::appearance::Look;
use crate::components::chip::{self, Status, Tone};
use crate::components::menu::MenuItem;
use crate::components::{Button, TextField, choice, feedback};
use crate::dates::SystemTime;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::Palette;
use crate::tokens::data::{
    self as limits, COLUMN_MAX, COLUMN_MIN, FIRST_PAGE_ROWS, PAGE_ROWS, POPOVER_HEIGHT,
    RESIZE_GRIP, SELECTED_EDGE,
};
use crate::tokens::{self, SEARCH_ABOVE, shape, space, stroke};

/// One row handed to the table: its identifier, its fields, and the values of the metadata
/// columns the caller supplies, in the order of [`TableInput::metadata`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataRow {
    /// The identifier (for Firestore, the document ID).
    pub id: String,
    /// The fields.
    pub fields: Map,
    /// One value per metadata column; `None` where the row has none.
    pub metadata: Vec<Option<MetaValue>>,
}

/// The value of a metadata column for one row (FS-203).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MetaValue {
    /// A value.
    Value(Value),
    /// Not known for this row: the read time of a page read by listing (FS-011).
    NotKnown,
}

/// A metadata column a service supplies (UX-203, FS-203): offered in the column chooser,
/// hidden by default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetadataColumn {
    /// Its key, which a layout names it by.
    pub key: String,
    /// Its name in the header, translated.
    pub label: String,
    /// Whether its values are estimates, which the header says (FS-203).
    pub estimate: bool,
}

/// Whether rows beyond those loaded exist (FS-009, UX-161).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum More {
    /// Every row of the result is loaded.
    #[default]
    None,
    /// More may exist: the last page came back full.
    MayExist,
    /// More exist: the listing returned a token.
    Exist,
}

/// What the caller hands the table each frame.
#[derive(Clone, Copy, Debug)]
pub struct TableInput<'a> {
    /// The table's accessible name, such as the collection's path.
    pub label: &'a str,
    /// The loaded rows, in the order they were loaded.
    pub rows: &'a [DataRow],
    /// Whether more rows exist beyond them.
    pub more: More,
    /// The count of the whole result, when one was taken (FS-010).
    pub count: Option<u64>,
    /// Whether the result can be queried again: then a sort or a filter can go to the server
    /// (UX-103, UX-205); otherwise both are local.
    pub requeryable: bool,
    /// Whether the service allows editing cells in place (UX-105, FS-095).
    pub editable: bool,
    /// Whether the service offers field actions from a column header (FS-218).
    pub field_actions: bool,
    /// The metadata columns the service supplies (UX-203).
    pub metadata: &'a [MetadataColumn],
    /// How many field columns a card of the Compact class shows (UX-043; FS-021 says 4).
    pub card_fields: usize,
    /// Whether the layout is in the Compact class, where the table defaults to cards.
    pub compact: bool,
    /// The display settings (UX-212).
    pub settings: &'a DisplaySettings,
    /// The database references are written relative to.
    pub this: &'a DatabaseName,
    /// The system's time zone, for timestamps that follow it.
    pub system: Option<&'a SystemTime>,
}

/// One key of a sort.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SortKey {
    /// The column.
    pub column: ColumnKey,
    /// Whether it sorts descending.
    pub descending: bool,
}

/// A field action of a column header (FS-218).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldAction {
    /// Add a field with a typed value.
    Add,
    /// Rename the field.
    Rename,
    /// Remove the field.
    Remove,
}

/// A paste parsed and ready to be shown as a difference and confirmed (UX-206).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastePlan {
    /// Every cell, with the value it replaces and the new one.
    pub cells: Vec<PastedCell>,
    /// How many pasted cells fell outside the loaded rows and columns or on cells that cannot
    /// take a value (the identifier, a metadata column), and were left out. A cell that holds a
    /// value FireCraft does not edit is never left out: it refuses the whole paste (UX-206).
    pub left_out: usize,
}

/// What the user asked of the table that the caller carries out.
#[derive(Clone, Debug, PartialEq)]
pub enum TableAction {
    /// Add this order to the query and run it again (UX-103): it reads the first page again
    /// and may need an index.
    SortOnServer(Vec<SortKey>),
    /// Open a condition on this field (UX-205): in the query builder when `in_query`, as a
    /// local filter otherwise.
    FilterByColumn {
        /// The field.
        column: FieldPath,
        /// Whether it goes into the query builder.
        in_query: bool,
    },
    /// Start editing a cell in place (UX-105): Enter, F2 or a double click.
    StartEdit {
        /// The row's index in the rows handed in.
        row: usize,
        /// The field.
        column: FieldPath,
    },
    /// Commit the edit (Enter or `Mod+S`).
    CommitEdit,
    /// Cancel the edit (Escape).
    CancelEdit,
    /// A parsed paste, to show as a difference, confirm and write (UX-206).
    Paste(PastePlan),
    /// A field action on a column (FS-218), for these rows (the selected ones, or every loaded
    /// row when none is selected).
    Field {
        /// Which.
        action: FieldAction,
        /// The field.
        column: FieldPath,
        /// The rows' indexes in the rows handed in.
        rows: Vec<usize>,
    },
    /// Follow the reference in this cell (FS-024, FS-089).
    FollowReference {
        /// The row's index.
        row: usize,
        /// The field holding the reference.
        column: FieldPath,
    },
    /// Open the link in this cell, after the confirmation of SEC-032.
    OpenLink(String),
    /// The column layout changed: the caller may remember it (UX-101).
    LayoutChanged(ColumnLayout),
}

/// Where the selection is: the selected rows, and the cell the keyboard is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Selection {
    /// Selected rows, by index in the rows handed in.
    rows: BTreeSet<usize>,
    /// The cell a range starts from: (position in the view, column).
    anchor: Option<(usize, usize)>,
    /// The cell the keyboard is on.
    focus: Option<(usize, usize)>,
}

/// A rectangle being dragged to select rows (UX-207).
#[derive(Clone, Debug, PartialEq, Eq)]
struct RectangleDrag {
    from: usize,
    before: Selection,
}

/// Which menu is open.
#[derive(Clone, Debug, PartialEq)]
enum Menu {
    /// The header's menu of a column (UX-205).
    Header {
        column: ColumnKey,
        at: Rect,
        keyboard: bool,
    },
    /// UX-103's choice between sorting the loaded rows and sorting on the server.
    SortChoice { keys: Vec<SortKey>, at: Rect },
    /// The context menu of a cell, with its column's items.
    Cell {
        position: usize,
        column: ColumnKey,
        at: Rect,
        keyboard: bool,
    },
    /// The column chooser (UX-101, UX-200).
    Chooser { at: Rect },
}

/// A paste waiting for the type of the cells that have no value (UX-206).
#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingPaste {
    cells: Vec<(String, PasteTarget)>,
    left_out: usize,
    kind: usize,
}

/// What a table keeps between frames: the caller keeps one per view, per tab.
#[derive(Clone, Debug, Default)]
pub struct TableState {
    layout: ColumnLayout,
    sort: Vec<SortKey>,
    sorted_locally_while_more: bool,
    /// Whether the Compact class shows the table instead of cards (UX-043).
    pub show_as_table: bool,
    /// The view's own choice of previews, over `appearance.inline_previews` (UX-204).
    pub previews: Option<bool>,
    /// The find bar.
    pub find: FindState,
    selection: Selection,
    drag: Option<RectangleDrag>,
    column_drag: Option<ColumnKey>,
    discovery: Discovery,
    order: Vec<usize>,
    order_for: Option<(Vec<SortKey>, usize)>,
    order_version: u64,
    auto_widths: HashMap<ColumnKey, f32>,
    first_page: Option<usize>,
    expanded: Option<(usize, ColumnKey)>,
    menu: Option<Menu>,
    chooser_search: String,
    chooser_path: String,
    chooser_error: Option<String>,
    unique_values: bool,
    notice: Option<String>,
    sort_notes: Vec<String>,
    error: Option<(String, Vec<String>)>,
    pending_paste: Option<PendingPaste>,
    editing: Option<(usize, ColumnKey)>,
    matches: Vec<(usize, usize)>,
    matches_for: Option<(String, bool, usize, u64, Vec<ColumnKey>)>,
    scroll_to: Option<(usize, usize)>,
    page_rows: usize,
    focus_grid: bool,
    focus_menu: bool,
}

impl TableState {
    /// A table that opens with `layout`: the pattern's default saved view or its remembered
    /// layout (UX-101), or the automatic layout when there is none.
    #[must_use]
    pub fn new(layout: Option<ColumnLayout>) -> Self {
        let mut layout = layout.unwrap_or_else(ColumnLayout::automatic);
        layout.ensure(ColumnKey::Id, false);
        Self {
            layout,
            ..Self::default()
        }
    }

    /// The column layout, to remember (UX-101).
    #[must_use]
    pub const fn layout(&self) -> &ColumnLayout {
        &self.layout
    }

    /// The current sort.
    #[must_use]
    pub fn sort(&self) -> &[SortKey] {
        &self.sort
    }

    /// The selected rows, by index in the rows handed in, in the view's order.
    #[must_use]
    pub fn selected(&self) -> Vec<usize> {
        self.order
            .iter()
            .copied()
            .filter(|row| self.selection.rows.contains(row))
            .collect()
    }

    /// The cell being edited, if one is: the row's index and the column.
    #[must_use]
    pub const fn editing(&self) -> Option<&(usize, ColumnKey)> {
        self.editing.as_ref()
    }

    /// Ends the edit the caller committed or cancelled.
    pub fn finish_edit(&mut self) {
        self.editing = None;
        self.focus_grid = true;
    }

    /// The result was loaded again (run or refresh): the selection is cleared (UX-207), and
    /// the rows are read anew.
    pub fn reloaded(&mut self) {
        self.selection = Selection::default();
        self.drag = None;
        self.discovery = Discovery::default();
        self.order.clear();
        self.order_for = None;
        self.matches_for = None;
        self.expanded = None;
        self.editing = None;
        self.first_page = None;
        self.pending_paste = None;
        self.error = None;
    }

    /// The matches of the find bar, as (position in the view, column) in reading order.
    #[must_use]
    pub fn matches(&self) -> &[(usize, usize)] {
        &self.matches
    }

    /// The cell the keyboard is on: (position in the view, column).
    #[must_use]
    pub const fn focused_cell(&self) -> Option<(usize, usize)> {
        self.selection.focus
    }

    /// Moves the keyboard to a cell and selects its row, as a click does.
    pub fn focus_cell(&mut self, position: usize, column: usize) {
        if let Some(row) = self.order.get(position) {
            self.selection.rows = BTreeSet::from([*row]);
        }
        self.selection.anchor = Some((position, column));
        self.selection.focus = Some((position, column));
        self.scroll_to = Some((position, column));
    }

    /// The notice the view shows for what it did last: a sort of the loaded rows, a condition
    /// added, a copy.
    #[must_use]
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }
}

/// One column as drawn this frame.
#[derive(Clone, Debug)]
pub(crate) struct Col {
    key: ColumnKey,
    title: String,
    width: f32,
    pinned: bool,
}

/// What a cell holds.
enum CellValue<'a> {
    Id(&'a str),
    Value(Option<&'a Value>),
    NotKnown,
}

/// The value of `key` in `row`.
fn cell_of<'a>(row: &'a DataRow, key: &ColumnKey, metadata: &[MetadataColumn]) -> CellValue<'a> {
    match key {
        ColumnKey::Id => CellValue::Id(&row.id),
        ColumnKey::Field(path) => CellValue::Value(value_at(&row.fields, path)),
        ColumnKey::Metadata(name) => {
            let index = metadata.iter().position(|column| &column.key == name);
            match index
                .and_then(|index| row.metadata.get(index))
                .and_then(Option::as_ref)
            {
                Some(MetaValue::Value(value)) => CellValue::Value(Some(value)),
                Some(MetaValue::NotKnown) => CellValue::NotKnown,
                None => CellValue::Value(None),
            }
        }
    }
}

/// The value of `key` in `row`, owned, as a copy writes it: the identifier as a string.
fn owned_value(row: &DataRow, key: &ColumnKey, metadata: &[MetadataColumn]) -> Option<Value> {
    match cell_of(row, key, metadata) {
        CellValue::Id(id) => Some(Value::String(id.to_owned())),
        CellValue::Value(value) => value.cloned(),
        CellValue::NotKnown => None,
    }
}

/// How a cell shows.
fn shown_of(cell: &CellValue<'_>, cx: &ShowContext<'_>) -> Shown {
    match cell {
        CellValue::Id(id) => value::show_id(id, cx.settings),
        CellValue::Value(value) => value::show(*value, cx),
        CellValue::NotKnown => {
            let mut shown = value::show(None, cx);
            shown.text = tr!("not known");
            shown.accessible = shown.text.clone();
            shown.stand_in = true;
            shown
        }
    }
}

/// The text Find searches in a cell (UX-108).
fn searched_text(cell: &CellValue<'_>, cx: &ShowContext<'_>) -> String {
    match cell {
        CellValue::Value(value) => value::display_text(*value, cx),
        other => shown_of(other, cx).text,
    }
}

/// The settings with the view's own choice of previews applied.
fn effective_settings(state: &TableState, input: &TableInput<'_>) -> DisplaySettings {
    let mut settings = input.settings.clone();
    if let Some(previews) = state.previews {
        settings.inline_previews = previews;
    }
    settings
}

/// The header of a column.
fn title_of(key: &ColumnKey, metadata: &[MetadataColumn]) -> String {
    match key {
        ColumnKey::Id => tr!(context: "the identifier column", "ID"),
        ColumnKey::Field(path) => value::inert(&path.format()).0,
        ColumnKey::Metadata(name) => metadata
            .iter()
            .find(|column| &column.key == name)
            .map_or_else(
                || value::inert(name).0,
                |column| {
                    if column.estimate {
                        tr!("{name} (estimate)", name = column.label.as_str())
                    } else {
                        column.label.clone()
                    }
                },
            ),
    }
}

/// Reads the rows: new field names become columns at the end (FS-022), metadata columns are
/// offered hidden (UX-203), and the sort is applied again when the rows or the sort changed.
fn prepare(state: &mut TableState, input: &TableInput<'_>) {
    if input.rows.len() < state.discovery.scanned() {
        state.reloaded();
    }
    if state.first_page.is_none() && !input.rows.is_empty() {
        state.first_page = Some(input.rows.len().min(FIRST_PAGE_ROWS));
    }
    state
        .discovery
        .scan(input.rows.iter().map(|row| &row.fields));
    state.layout.ensure(ColumnKey::Id, false);
    for name in state.discovery.names() {
        if let Some(path) = FieldPath::of(name) {
            state.layout.ensure(ColumnKey::Field(path), false);
        }
    }
    for column in input.metadata {
        state
            .layout
            .ensure(ColumnKey::Metadata(column.key.clone()), true);
    }
    let wanted = (state.sort.clone(), input.rows.len());
    if state.order_for.as_ref() != Some(&wanted) {
        sort_rows(state, input);
        state.order_for = Some(wanted);
        state.order_version = state.order_version.wrapping_add(1);
    }
}

/// Puts the rows in the order of the sort (UX-202), stably, and notes what in it is
/// FireCraft's own.
fn sort_rows(state: &mut TableState, input: &TableInput<'_>) {
    let rows = input.rows;
    if state.sort.is_empty() {
        let have = state.order.len();
        if have > rows.len() || state.order.iter().enumerate().any(|(at, row)| at != *row) {
            state.order = (0..rows.len()).collect();
        } else {
            state.order.extend(have..rows.len());
        }
        state.sort_notes.clear();
        return;
    }
    let mut order: Vec<usize> = (0..rows.len()).collect();
    let keys = state.sort.clone();
    order.sort_by(|left, right| {
        let (Some(left_row), Some(right_row)) = (rows.get(*left), rows.get(*right)) else {
            return std::cmp::Ordering::Equal;
        };
        for key in &keys {
            let directed = |order: std::cmp::Ordering| {
                if key.descending {
                    order.reverse()
                } else {
                    order
                }
            };
            // The model's order of values (KC-489) and of identifiers (UX-202); a row that
            // lacks the field comes first in either direction, as the model's
            // `compare_documents` puts it.
            let order = match &key.column {
                ColumnKey::Id => directed(compare_ids(&left_row.id, &right_row.id)),
                other => match (
                    owned_ref(left_row, other, input.metadata),
                    owned_ref(right_row, other, input.metadata),
                ) {
                    (None, None) => std::cmp::Ordering::Equal,
                    (None, Some(_)) => std::cmp::Ordering::Less,
                    (Some(_), None) => std::cmp::Ordering::Greater,
                    (Some(left), Some(right)) => directed(compare_values(&left, &right)),
                },
            };
            if order != std::cmp::Ordering::Equal {
                return order;
            }
        }
        std::cmp::Ordering::Equal
    });
    state.order = order;
    let mut notes = Vec::new();
    if keys.iter().any(|key| key.column == ColumnKey::Id)
        && rows.iter().any(|row| is_numeric_id(&row.id))
    {
        notes.push(tr!(
            "Identifiers of digits only come first, in numeric order: FireCraft's own order."
        ));
    }
    let lacking = keys.iter().any(|key| {
        key.column.field().is_some()
            && rows.iter().any(|row| {
                matches!(
                    cell_of(row, &key.column, input.metadata),
                    CellValue::Value(None)
                )
            })
    });
    if lacking {
        notes.push(tr!(
            "Rows without the field come first: FireCraft's own order. A sort on the server leaves them out."
        ));
    }
    state.sort_notes = notes;
}

/// Whether an identifier holds only digits, which the sort orders by numeric value: FireCraft's
/// own order, which the view states (UX-202).
fn is_numeric_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())
}

/// A cell's value for the sort, borrowed where it can be.
fn owned_ref<'a>(
    row: &'a DataRow,
    key: &ColumnKey,
    metadata: &[MetadataColumn],
) -> Option<std::borrow::Cow<'a, Value>> {
    match cell_of(row, key, metadata) {
        CellValue::Id(id) => Some(std::borrow::Cow::Owned(Value::String(id.to_owned()))),
        CellValue::Value(value) => value.map(std::borrow::Cow::Borrowed),
        CellValue::NotKnown => None,
    }
}

/// The automatic width of a column (UX-201): its header and the values of the first page,
/// between 64 and 480 points.
fn auto_width(
    ui: &Ui,
    key: &ColumnKey,
    title: &str,
    input: &TableInput<'_>,
    cx: &ShowContext<'_>,
    first_page: usize,
) -> f32 {
    let font = cx.settings.data_font_id();
    let header = Type::Small.font();
    let padding = space::S + space::S + tokens::icon::XS + space::XS;
    ui.fonts_mut(|fonts| {
        let measure = |fonts: &mut egui::epaint::text::FontsView<'_>, text: &str, font: &FontId| {
            let mut width = 0.0_f32;
            for character in text.chars() {
                width += fonts.glyph_width(font, character);
                if width > COLUMN_MAX {
                    break;
                }
            }
            width
        };
        let mut widest = measure(fonts, title, &header) + tokens::icon::XS + space::XS;
        for row in input.rows.iter().take(first_page) {
            let shown = shown_of(&cell_of(row, key, input.metadata), cx);
            widest = widest.max(measure(fonts, &shown.text, &font));
            if widest >= COLUMN_MAX {
                break;
            }
        }
        (widest + padding).clamp(COLUMN_MIN, COLUMN_MAX)
    })
}

/// The columns drawn this frame, with their widths.
fn columns(
    ui: &Ui,
    state: &mut TableState,
    input: &TableInput<'_>,
    cx: &ShowContext<'_>,
) -> Vec<Col> {
    let first_page = state.first_page.unwrap_or(0);
    let shown: Vec<(ColumnKey, Option<f32>, bool)> = state
        .layout
        .shown()
        .into_iter()
        .map(|column| (column.key.clone(), column.width, column.pinned))
        .collect();
    shown
        .into_iter()
        .map(|(key, width, pinned)| {
            let title = title_of(&key, input.metadata);
            let width = match width {
                Some(width) => width.clamp(COLUMN_MIN, COLUMN_MAX),
                None if cx.settings.fixed_column_width => cx.settings.column_width(),
                None => match state.auto_widths.get(&key) {
                    Some(width) => *width,
                    None => {
                        let width = auto_width(ui, &key, &title, input, cx, first_page);
                        if first_page > 0 {
                            state.auto_widths.insert(key.clone(), width);
                        }
                        width
                    }
                },
            };
            Col {
                key,
                title,
                width,
                pinned,
            }
        })
        .collect()
}

/// Draws the table, or in the Compact class the card list (UX-043), and returns what the user
/// asked for that the caller carries out.
pub fn table(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    state: &mut TableState,
    input: &TableInput<'_>,
) -> Vec<TableAction> {
    let id = ui.make_persistent_id(id_salt);
    let mut actions = Vec::new();
    prepare(state, input);
    let settings = effective_settings(state, input);
    let cx = ShowContext {
        settings: &settings,
        this: input.this,
        system: input.system,
    };
    let cols = columns(ui, state, input, &cx);
    let layout_before = state.layout.clone();
    ui.vertical(|ui| {
        toolbar(ui, state, input);
        let find_events = find::find_bar(ui, &mut state.find, state.matches.len());
        let before = state.matches.len();
        if refresh_matches(state, input, &cols, &cx, find_events.changed)
            && state.matches.len() != before
        {
            // The bar above was drawn with the count before this search: draw it again.
            ui.ctx().request_repaint();
        }
        if (find_events.moved || find_events.changed)
            && let Some((position, column)) = state.matches.get(state.find.current).copied()
        {
            state.focus_cell(position, column);
        }
        if find_events.closed {
            state.focus_grid = true;
        }
        notices(ui, state, input, &mut actions);
        if input.compact && !state.show_as_table {
            super::cards::cards(ui, id, state, input, &cols, &cx, &mut actions);
        } else {
            grid(ui, id, state, input, &cols, &cx, &mut actions);
        }
    });
    menus(ui, id, state, input, &cols, &mut actions);
    expand_popover(ui, id, state, input, &cx);
    if state.layout != layout_before {
        actions.push(TableAction::LayoutChanged(state.layout.clone()));
    }
    actions
}

/// Finds again when the text, the rows, their order or the columns changed (UX-108). Returns
/// whether it searched.
fn refresh_matches(
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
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
        state.order_version,
        cols.iter().map(|col| col.key.clone()).collect::<Vec<_>>(),
    );
    if !changed && state.matches_for.as_ref() == Some(&key) {
        return false;
    }
    let mut found = Vec::new();
    for (position, row) in state.order.iter().enumerate() {
        let Some(row) = input.rows.get(*row) else {
            continue;
        };
        for (column, col) in cols.iter().enumerate() {
            let text = searched_text(&cell_of(row, &col.key, input.metadata), cx);
            if find::matches(&text, &state.find.query, state.find.match_case) {
                found.push((position, column));
            }
        }
    }
    state.matches = found;
    state.matches_for = Some(key);
    if state.find.current >= state.matches.len() {
        state.find.current = 0;
    }
    true
}

/// The toolbar: the column chooser, previews, Find, Show as table, and what is loaded.
fn toolbar(ui: &mut Ui, state: &mut TableState, input: &TableInput<'_>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::S;
        let columns = Button::new(tr!("Columns")).icon(Icon::Menu).show(ui);
        if columns.clicked() {
            state.focus_menu = true;
            state.menu = Some(Menu::Chooser { at: columns.rect });
        }
        let mut previews = state.previews.unwrap_or(input.settings.inline_previews);
        if choice::checkbox(ui, &mut previews, &tr!("Previews"), false, None).changed() {
            state.previews = Some(previews);
        }
        if Button::new(tr!("Find"))
            .icon(Icon::Search)
            .show(ui)
            .clicked()
        {
            state.find.open();
        }
        if input.compact {
            let showing = state.show_as_table;
            if Button::new(tr!("Show as table"))
                .selected(showing)
                .show(ui)
                .clicked()
            {
                state.show_as_table = !showing;
            }
        }
        let status = ui.label(loaded_text(input, state));
        a11y::node(&status, |node| {
            node.set_role(Role::Status);
            node.set_live(Live::Polite);
        });
    });
}

/// "N rows loaded", whether more exist, and the count when one was taken (UX-161, UX-128).
fn loaded_text(input: &TableInput<'_>, state: &TableState) -> String {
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
    let selected = state.selection.rows.len();
    if selected > 1 {
        text = tr!(
            "{loaded}; {selected} selected",
            loaded = text,
            selected = selected.to_string()
        );
    }
    text
}

/// The notices of the view: the sort and what of it is FireCraft's own, the last thing done,
/// how many fields have no column, a refused paste, a paste waiting for a type.
fn notices(
    ui: &mut Ui,
    state: &mut TableState,
    input: &TableInput<'_>,
    actions: &mut Vec<TableAction>,
) {
    if !state.sort.is_empty() {
        ui.horizontal_wrapped(|ui| {
            let words = if state.sorted_locally_while_more {
                tr!("Sorted loaded rows only")
            } else {
                tr!("Sorted loaded rows")
            };
            let said = ui.label(words);
            a11y::node(&said, |node| {
                node.set_role(Role::Status);
                node.set_live(Live::Polite);
            });
            if state.sorted_locally_while_more {
                chip::chip(ui, &tr!("Loaded rows only"), None, Tone::Neutral);
            }
            for note in &state.sort_notes {
                value::outside_label(ui, note);
            }
        });
    }
    if let Some(notice) = &state.notice {
        value::outside_label(ui, notice);
    }
    let beyond = state.discovery.not_shown();
    if beyond > 0 {
        ui.label(tr!(
            one: "{count} more field is not shown as a column; the tree, the JSON view and the inspector show it.",
            other: "{count} more fields are not shown as columns; the tree, the JSON view and the inspector show them.",
            count = beyond
        ));
    }
    if let Some((message, cells)) = state.error.clone() {
        let dismiss = feedback::banner(ui, Status::Danger, &message, Some(&tr!("Dismiss")));
        if !cells.is_empty() {
            ScrollArea::vertical()
                .id_salt(ident!("paste-refused"))
                .max_height(POPOVER_HEIGHT)
                .show(ui, |ui| {
                    for cell in &cells {
                        value::outside_label(ui, cell);
                    }
                });
        }
        if dismiss {
            state.error = None;
        }
    }
    if let Some(mut pending) = state.pending_paste.clone() {
        let mut decided = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!("Some cells of the paste have no value. Paste them as:"));
            let names: Vec<String> = KINDS.iter().map(|kind| type_name(*kind)).collect();
            choice::select(
                ui,
                &tr!("Type of the new values"),
                &mut pending.kind,
                &names,
                None,
            );
            if Button::primary(tr!("Paste")).show(ui).clicked() {
                decided = Some(true);
            }
            if Button::new(tr!("Cancel")).show(ui).clicked() {
                decided = Some(false);
            }
        });
        match decided {
            Some(true) => {
                state.pending_paste = None;
                let kind = KINDS.get(pending.kind).copied().unwrap_or(Kind::String);
                finish_paste(state, input, pending.cells, pending.left_out, kind, actions);
            }
            Some(false) => state.pending_paste = None,
            None => state.pending_paste = Some(pending),
        }
    }
}

/// The rectangle of the grid's content, and where each column starts.
struct Geometry {
    row_height: f32,
    header_height: f32,
    /// Each column's left edge within the content, pinned columns measured from the viewport.
    lefts: Vec<f32>,
    pinned_width: f32,
    total_width: f32,
}

fn geometry(ui: &Ui, cols: &[Col]) -> Geometry {
    let look = Look::of(ui.ctx());
    let mut lefts = Vec::with_capacity(cols.len());
    let mut x = 0.0;
    for col in cols {
        lefts.push(x);
        x += col.width;
    }
    let pinned_width = cols
        .iter()
        .filter(|col| col.pinned)
        .map(|col| col.width)
        .sum();
    Geometry {
        row_height: look.row_height(),
        header_height: look.row_height(),
        lefts,
        pinned_width,
        total_width: x,
    }
}

/// The screen rectangle of column `column` in a band from `top` to `bottom`, given the
/// content's origin and the viewport; pinned columns stay at the viewport's left edge.
fn column_rect(
    geometry: &Geometry,
    cols: &[Col],
    column: usize,
    origin: Pos2,
    viewport: Rect,
    top: f32,
    bottom: f32,
) -> Option<Rect> {
    let col = cols.get(column)?;
    let left = *geometry.lefts.get(column)?;
    let x = if col.pinned {
        origin.x + viewport.min.x + left
    } else {
        origin.x + left
    };
    Some(Rect::from_min_max(
        Pos2::new(x, top),
        Pos2::new(x + col.width, bottom),
    ))
}

/// The grid: header and visible rows, the keyboard, the pointer, and what assistive technology
/// is told (UX-100, UX-128).
#[allow(
    clippy::too_many_lines,
    reason = "one pass over the visible rows and their input"
)]
fn grid(
    ui: &mut Ui,
    id: Id,
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
    cx: &ShowContext<'_>,
    actions: &mut Vec<TableAction>,
) {
    let geometry = geometry(ui, cols);
    let rows = state.order.len();
    let palette = *Palette::of(ui.visuals().dark_mode);
    let grid_id = id.with(ident!("grid"));
    let height = geometry.header_height + geometry.row_height * rows as f32;
    let scroll = ScrollArea::both()
        .id_salt(id.with(ident!("scroll")))
        .auto_shrink([false, false]);
    scroll.show_viewport(ui, |ui, viewport| {
        ui.set_min_size(Vec2::new(
            geometry.total_width.max(viewport.width()),
            height,
        ));
        let origin = ui.min_rect().min;
        let screen = viewport.translate(origin.to_vec2());
        let body = Rect::from_min_max(
            Pos2::new(screen.min.x, screen.min.y + geometry.header_height),
            screen.max,
        );
        state.page_rows = ((body.height() / geometry.row_height).floor() as usize).max(1);
        let first = (((viewport.min.y).max(0.0)) / geometry.row_height).floor() as usize;
        let last = ((((viewport.max.y - geometry.header_height).max(0.0)) / geometry.row_height)
            .ceil() as usize)
            .saturating_add(1)
            .min(rows);
        let first = first.min(last);

        // The grid itself: one node, focusable, that holds the keyboard.
        let response = ui.interact(body, grid_id, Sense::click_and_drag());
        if state.focus_grid {
            response.request_focus();
            state.focus_grid = false;
        }
        if response.has_focus() {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    grid_id,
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
            node.set_role(Role::Grid);
            node.set_label(label.as_str());
            node.set_description(description.as_str());
            node.set_row_count(rows);
            node.set_column_count(cols.len());
        });

        // Rows: background, cells, and their nodes.
        let painter = ui.painter().with_clip_rect(body);
        let font = cx.settings.data_font_id();
        let current = state.matches.get(state.find.current).copied();
        let match_set: std::collections::HashSet<(usize, usize)> = state
            .matches
            .iter()
            .filter(|(position, _)| (first..last).contains(position))
            .copied()
            .collect();
        for position in first..last {
            let Some(row_index) = state.order.get(position).copied() else {
                continue;
            };
            let Some(row) = input.rows.get(row_index) else {
                continue;
            };
            let top = origin.y + geometry.header_height + geometry.row_height * position as f32;
            let row_rect = Rect::from_min_max(
                Pos2::new(screen.min.x, top),
                Pos2::new(screen.max.x, top + geometry.row_height),
            );
            let selected = state.selection.rows.contains(&row_index);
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
            let row_ui_id = grid_id.with((ident!("row"), row_index));
            let mut row_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt((ident!("row"), row_index))
                    .max_rect(row_rect.intersect(body))
                    .accessibility_parent(grid_id),
            );
            let row_response = row_ui.interact(row_rect.intersect(body), row_ui_id, Sense::hover());
            let id_text = value::show_id(&row.id, cx.settings).text;
            let bounds = a11y::bounds(row_response.rect);
            a11y::node(&row_response, |node| {
                node.set_role(Role::Row);
                node.set_bounds(bounds);
                node.set_label(id_text.as_str());
                node.set_row_index(position);
                if selected {
                    node.set_selected(true);
                }
            });
            let cells_ui = row_ui.new_child(
                UiBuilder::new()
                    .id_salt((ident!("cells"), row_index))
                    .max_rect(row_rect.intersect(body))
                    .accessibility_parent(row_ui_id),
            );
            // Unpinned columns first, then the pinned ones over them.
            for pass_pinned in [false, true] {
                for (column, col) in cols.iter().enumerate() {
                    if col.pinned != pass_pinned {
                        continue;
                    }
                    let Some(rect) = column_rect(
                        &geometry,
                        cols,
                        column,
                        origin,
                        viewport,
                        top,
                        top + geometry.row_height,
                    ) else {
                        continue;
                    };
                    let clip = if col.pinned {
                        body
                    } else {
                        Rect::from_min_max(
                            Pos2::new(body.min.x + geometry.pinned_width, body.min.y),
                            body.max,
                        )
                    };
                    if !rect.intersects(clip) {
                        continue;
                    }
                    let cell_painter = painter.with_clip_rect(clip.intersect(rect));
                    if col.pinned {
                        cell_painter.rect_filled(rect, 0.0, fill);
                    }
                    let mut shown = shown_of(&cell_of(row, &col.key, input.metadata), cx);
                    value::mark_missing_glyphs(ui.ctx(), &font, &mut shown);
                    let elided = paint_cell(
                        &cell_painter,
                        rect,
                        &shown,
                        &font,
                        &palette,
                        cx.settings.grid_lines,
                    );
                    if elided && !shown.cut {
                        shown.accessible = value::cut_accessible(&shown.text, shown.full_chars);
                    }
                    if match_set.contains(&(position, column)) {
                        let is_current = current == Some((position, column));
                        let (ink, width) = if is_current {
                            (CURRENT_MATCH.color(&palette), stroke::STRIPE)
                        } else {
                            (MATCH_FRAME.color(&palette), stroke::HAIRLINE)
                        };
                        cell_painter.rect_stroke(
                            rect.shrink(width),
                            0.0,
                            Stroke::new(width, ink),
                            StrokeKind::Inside,
                        );
                    }
                    if state.selection.focus == Some((position, column)) && response.has_focus() {
                        crate::focus::paint(
                            &cell_painter,
                            rect.shrink(stroke::MARK + tokens::focus::OFFSET),
                            &palette,
                        );
                    }
                    if state.editing.as_ref() == Some(&(row_index, col.key.clone())) {
                        cell_painter.rect_stroke(
                            rect,
                            0.0,
                            Stroke::new(stroke::MARK, SELECTED_EDGE_INK.color(&palette)),
                            StrokeKind::Inside,
                        );
                    }
                    let cell_id = row_ui_id.with(column);
                    let cell_response =
                        cells_ui.interact(rect.intersect(clip), cell_id, Sense::hover());
                    let name = col.title.clone();
                    let accessible = shown.accessible.clone();
                    let kind = shown.kind.map(type_name);
                    let tooltip = shown.tooltip();
                    let bounds = a11y::bounds(cell_response.rect);
                    a11y::node(&cell_response, |node| {
                        node.set_role(Role::Cell);
                        node.set_bounds(bounds);
                        node.set_label(name.as_str());
                        node.set_value(accessible.as_str());
                        node.set_column_index(column);
                        node.set_row_index(position);
                        let mut description = Vec::new();
                        if let Some(kind) = &kind {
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
                        && cell_response.hovered()
                    {
                        cell_response.show_tooltip_text(tooltip);
                    }
                }
            }
            if selected {
                let edge = Rect::from_min_size(
                    row_rect.min,
                    Vec2::new(SELECTED_EDGE, geometry.row_height),
                );
                painter.rect_filled(edge, 0.0, SELECTED_EDGE_INK.color(&palette));
            }
        }
        if rows == 0 {
            painter.text(
                Pos2::new(body.min.x + space::M, body.min.y + space::M),
                Align2::LEFT_TOP,
                tr!("No rows loaded"),
                Type::Small.font(),
                STAND_IN_TEXT.color(&palette),
            );
        }

        // The header, above the rows, where the viewport starts.
        header(
            ui, id, state, input, cols, &geometry, origin, viewport, &palette,
        );

        // The focused cell, when the keyboard moved it, is scrolled into view.
        if let Some((position, column)) = state.scroll_to.take() {
            let top = origin.y + geometry.header_height + geometry.row_height * position as f32;
            if let Some(rect) = column_rect(
                &geometry,
                cols,
                column,
                origin,
                viewport,
                top - geometry.header_height,
                top + geometry.row_height,
            ) {
                ui.scroll_to_rect(rect, None);
            }
        }

        pointer(
            ui, state, input, cols, &geometry, origin, viewport, &response, actions,
        );
        if response.has_focus() {
            keyboard(ui, state, input, cols, origin, viewport, actions);
        }
    });
}

/// Paints one cell: the type icon, the text cut to the width with an ellipsis, the mark of a
/// value shown approximately, and the grid lines. Returns whether the width cut the text.
fn paint_cell(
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
    let width = (inner.max.x - left - mark_width).max(0.0);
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
        max_width: width,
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
        // Inside the cell's own edges, which its clip leaves out.
        let line = Stroke::new(stroke::HAIRLINE, palette.border);
        let inset = stroke::HAIRLINE * shape::HALF;
        painter.hline(rect.x_range(), rect.max.y - inset, line);
        painter.vline(rect.max.x - inset, rect.y_range(), line);
    }
    elided
}

/// The header: each visible column's name, its sort direction and position, the grip that
/// resizes it, and its click, drag and menu (UX-101, UX-103, UX-202, UX-205).
#[allow(
    clippy::too_many_arguments,
    reason = "the parts of one frame of the grid"
)]
fn header(
    ui: &mut Ui,
    id: Id,
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
    geometry: &Geometry,
    origin: Pos2,
    viewport: Rect,
    palette: &Palette,
) {
    let top = origin.y + viewport.min.y;
    let bottom = top + geometry.header_height;
    let band = Rect::from_min_max(
        Pos2::new(origin.x + viewport.min.x, top),
        Pos2::new(origin.x + viewport.max.x, bottom),
    );
    let painter = ui.painter().with_clip_rect(band);
    painter.rect_filled(band, 0.0, palette.raised);
    let mut dropped: Option<(ColumnKey, bool)> = None;
    for pass_pinned in [false, true] {
        for (column, col) in cols.iter().enumerate() {
            if col.pinned != pass_pinned {
                continue;
            }
            let Some(rect) = column_rect(geometry, cols, column, origin, viewport, top, bottom)
            else {
                continue;
            };
            let clip = if col.pinned {
                band
            } else {
                Rect::from_min_max(
                    Pos2::new(band.min.x + geometry.pinned_width, band.min.y),
                    band.max,
                )
            };
            if !rect.intersects(clip) {
                continue;
            }
            let cell_painter = painter.with_clip_rect(clip.intersect(rect));
            cell_painter.rect_filled(rect, 0.0, palette.raised);
            let sort_at = state.sort.iter().position(|key| key.column == col.key);
            let mut x = rect.min.x + space::S;
            if col.pinned && col.key != ColumnKey::Id {
                cell_painter.text(
                    Pos2::new(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    DataIcon::Pin.glyph().to_string(),
                    FontId::new(tokens::icon::XS, crate::fonts::icons()),
                    SORT_MARK.color(palette),
                );
                x += tokens::icon::XS + space::XS;
            }
            let (title, _) = value::drawable(ui.ctx(), &Type::Small.font(), &col.title);
            cell_painter.text(
                Pos2::new(x, rect.center().y),
                Align2::LEFT_CENTER,
                title,
                Type::Small.font(),
                HEADER_TEXT.color(palette),
            );
            if let Some(at) = sort_at {
                let descending = state.sort.get(at).is_some_and(|key| key.descending);
                let icon = if descending {
                    DataIcon::Descending
                } else {
                    DataIcon::Ascending
                };
                let mut mark = rect.max.x - space::S - RESIZE_GRIP;
                if state.sort.len() > 1 {
                    let galley = cell_painter.text(
                        Pos2::new(mark, rect.center().y),
                        Align2::RIGHT_CENTER,
                        at.saturating_add(1).to_string(),
                        Type::Caption.font(),
                        SORT_MARK.color(palette),
                    );
                    mark = galley.min.x - space::XXS;
                }
                cell_painter.text(
                    Pos2::new(mark, rect.center().y),
                    Align2::RIGHT_CENTER,
                    icon.glyph().to_string(),
                    FontId::new(tokens::icon::XS, crate::fonts::icons()),
                    SORT_MARK.color(palette),
                );
            }
            cell_painter.vline(
                rect.max.x,
                rect.y_range(),
                Stroke::new(stroke::HAIRLINE, palette.border),
            );
            // The header cell: clicked to sort, dragged to reorder, its menu on a secondary
            // click. It is not a stop of its own for the keyboard: the grid's context menu holds
            // every one of its actions.
            let cell_id = id.with((ident!("header"), &col.key));
            let response = ui.interact(rect.intersect(clip), cell_id, Sense::CLICK | Sense::DRAG);
            let sort_words = sort_at.map(|at| {
                let descending = state.sort.get(at).is_some_and(|key| key.descending);
                let place = at.saturating_add(1).to_string();
                if descending {
                    tr!("Sorted descending, {place} in the sort", place = place)
                } else {
                    tr!("Sorted ascending, {place} in the sort", place = place)
                }
            });
            let title = col.title.clone();
            let bounds = a11y::bounds(response.rect);
            a11y::node(&response, |node| {
                node.set_role(Role::ColumnHeader);
                node.set_bounds(bounds);
                node.set_label(title.as_str());
                node.set_column_index(column);
                if let Some(words) = &sort_words {
                    node.set_description(words.as_str());
                }
            });
            if response.clicked() {
                let add = ui.input(|input| input.modifiers.shift);
                header_clicked(state, input, &col.key, add, rect);
            }
            if response.secondary_clicked() {
                state.menu = Some(Menu::Header {
                    column: col.key.clone(),
                    at: rect,
                    keyboard: false,
                });
            }
            if response.drag_started() {
                state.column_drag = Some(col.key.clone());
            }
            if let Some(dragging) = state.column_drag.clone()
                && ui.input(|input| input.pointer.any_released())
                && let Some(pointer) = ui.input(|input| input.pointer.interact_pos())
                && rect.contains(pointer)
                && dragging != col.key
            {
                dropped = Some((col.key.clone(), pointer.x > rect.center().x));
            }
            // The grip on the right edge: dragged to resize, double-clicked for the automatic
            // width (UX-201).
            let grip =
                Rect::from_min_max(Pos2::new(rect.max.x - RESIZE_GRIP, rect.min.y), rect.max);
            let grip_response = ui.interact(
                grip,
                cell_id.with(ident!("grip")),
                Sense::CLICK | Sense::DRAG,
            );
            if grip_response.hovered() || grip_response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
            }
            a11y::node(&grip_response, |node| node.set_hidden());
            if grip_response.double_clicked() {
                state.layout.set_width(&col.key, None);
                state.auto_widths.remove(&col.key);
            } else if grip_response.dragged() {
                let delta = grip_response.drag_delta().x;
                let width = (col.width + delta).clamp(COLUMN_MIN, COLUMN_MAX);
                state.layout.set_width(&col.key, Some(width));
            }
        }
    }
    if let (Some(dragging), Some((target, after))) = (state.column_drag.clone(), dropped) {
        state.layout.move_to(&dragging, &target, after);
    }
    if ui.input(|input| input.pointer.any_released()) {
        state.column_drag = None;
    }
}

/// What a click on a header does (UX-103, UX-202): with every row loaded, sort them; with
/// more that may exist, ask whether to sort the loaded rows only or on the server. Shift adds
/// the column to the sort.
fn header_clicked(
    state: &mut TableState,
    input: &TableInput<'_>,
    key: &ColumnKey,
    add: bool,
    at: Rect,
) {
    let mut keys = if add { state.sort.clone() } else { Vec::new() };
    match keys.iter_mut().find(|sort| &sort.column == key) {
        Some(existing) => existing.descending = !existing.descending,
        None => {
            let descending = !add
                && state.sort.len() == 1
                && state
                    .sort
                    .first()
                    .is_some_and(|sort| &sort.column == key && !sort.descending);
            keys.push(SortKey {
                column: key.clone(),
                descending,
            });
        }
    }
    if input.more == More::None {
        sort_locally(state, keys, false);
    } else {
        state.menu = Some(Menu::SortChoice { keys, at });
        state.focus_menu = true;
    }
}

/// Sorts the loaded rows by `keys` and says so (UX-103).
fn sort_locally(state: &mut TableState, keys: Vec<SortKey>, while_more: bool) {
    state.sort = keys;
    state.sorted_locally_while_more = while_more;
    // The line above the grid says it for as long as the sort holds.
    state.notice = None;
}

/// The pointer on the rows: a click selects, with Shift a range and with `Mod` a toggle; a
/// double click edits; a secondary click opens the cell's menu; a drag selects a rectangle of
/// rows, which Escape cancels (UX-104, UX-105, UX-207).
#[allow(
    clippy::too_many_arguments,
    reason = "the parts of one frame of the grid"
)]
fn pointer(
    ui: &Ui,
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
    geometry: &Geometry,
    origin: Pos2,
    viewport: Rect,
    response: &Response,
    actions: &mut Vec<TableAction>,
) {
    let rows_len = state.order.len();
    let cell_at = |pointer: Pos2| -> Option<(usize, usize)> {
        let y = pointer.y - origin.y - geometry.header_height;
        if y < 0.0 {
            return None;
        }
        let position = (y / geometry.row_height).floor() as usize;
        if position >= rows_len {
            return None;
        }
        let pinned_x = pointer.x - (origin.x + viewport.min.x);
        let column = cols
            .iter()
            .enumerate()
            .find(|(column, col)| {
                let left = geometry.lefts.get(*column).copied().unwrap_or_default();
                let x = if col.pinned {
                    pinned_x
                } else {
                    pointer.x - origin.x
                };
                col.pinned == (pinned_x < geometry.pinned_width)
                    && x >= left
                    && x < left + col.width
            })
            .map(|(column, _)| column)?;
        Some((position, column))
    };
    let modifiers = ui.input(|input| input.modifiers);
    if response.clicked()
        && let Some((position, column)) = response.interact_pointer_pos().and_then(cell_at)
    {
        click_cell(state, position, column, modifiers);
        // A click on the ellipsis of a cut value opens Expand value (UX-107).
        if let (Some(pointer), Some(col)) = (response.interact_pointer_pos(), cols.get(column))
            && let Some(row) = state
                .order
                .get(position)
                .and_then(|row| input.rows.get(*row))
        {
            let left = geometry.lefts.get(column).copied().unwrap_or_default();
            let right = if col.pinned {
                origin.x + viewport.min.x + left + col.width
            } else {
                origin.x + left + col.width
            };
            let cut = matches!(
                cell_of(row, &col.key, input.metadata),
                CellValue::Value(Some(_))
            );
            if cut && pointer.x > right - space::L - tokens::icon::XS && is_cut(ui, row, col, input)
            {
                state.expanded = state.order.get(position).map(|row| (*row, col.key.clone()));
            }
        }
    }
    if response.double_clicked()
        && let Some((position, column)) = response.interact_pointer_pos().and_then(cell_at)
    {
        start_edit(state, input, cols, position, column, actions);
    }
    if response.secondary_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && let Some((position, column)) = cell_at(pointer)
    {
        let row = state.order.get(position).copied();
        if row.is_some_and(|row| !state.selection.rows.contains(&row)) {
            click_cell(state, position, column, Modifiers::NONE);
        }
        if let Some(col) = cols.get(column) {
            state.menu = Some(Menu::Cell {
                position,
                column: col.key.clone(),
                at: Rect::from_min_size(pointer, Vec2::ZERO),
                keyboard: false,
            });
        }
    }
    // The rectangle (UX-207).
    // The rectangle starts where the button went down, not where the drag was first noticed.
    if response.drag_started()
        && let Some((position, _)) = ui
            .input(|input| input.pointer.press_origin())
            .or_else(|| response.interact_pointer_pos())
            .and_then(cell_at)
    {
        state.drag = Some(RectangleDrag {
            from: position,
            before: state.selection.clone(),
        });
    }
    if let Some(drag) = state.drag.clone() {
        if ui.input(|input| input.key_pressed(Key::Escape)) {
            state.selection = drag.before;
            state.drag = None;
            return;
        }
        if let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) {
            let y = pointer.y - origin.y - geometry.header_height;
            let to = ((y.max(0.0) / geometry.row_height).floor() as usize)
                .min(state.order.len().saturating_sub(1));
            let (low, high) = (drag.from.min(to), drag.from.max(to));
            let mut rows = if modifiers.command {
                drag.before.rows.clone()
            } else {
                BTreeSet::new()
            };
            rows.extend(
                state
                    .order
                    .get(low..=high)
                    .unwrap_or_default()
                    .iter()
                    .copied(),
            );
            state.selection.rows = rows;
            state.selection.focus =
                Some((to, state.selection.focus.map_or(0, |(_, column)| column)));
            let top = origin.y + geometry.header_height + geometry.row_height * low as f32;
            let bottom = origin.y
                + geometry.header_height
                + geometry.row_height * high.saturating_add(1) as f32;
            let palette = *Palette::of(ui.visuals().dark_mode);
            ui.painter().rect_stroke(
                Rect::from_min_max(
                    Pos2::new(origin.x + viewport.min.x, top),
                    Pos2::new(origin.x + viewport.max.x, bottom),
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

/// Whether the text of a cell is cut, by length or by width.
fn is_cut(ui: &Ui, row: &DataRow, col: &Col, input: &TableInput<'_>) -> bool {
    let settings = input.settings;
    let cx = ShowContext {
        settings,
        this: input.this,
        system: input.system,
    };
    let shown = shown_of(&cell_of(row, &col.key, input.metadata), &cx);
    if shown.cut {
        return true;
    }
    let font = settings.data_font_id();
    let width: f32 = ui.fonts_mut(|fonts| {
        shown
            .text
            .chars()
            .map(|character| fonts.glyph_width(&font, character))
            .sum()
    });
    width > col.width - space::L - tokens::icon::XS
}

/// A click on a cell, with the modifiers held (UX-104).
fn click_cell(state: &mut TableState, position: usize, column: usize, modifiers: Modifiers) {
    let Some(row) = state.order.get(position).copied() else {
        return;
    };
    if modifiers.shift
        && let Some((anchor, _)) = state.selection.anchor
    {
        let (low, high) = (anchor.min(position), anchor.max(position));
        state.selection.rows = state
            .order
            .get(low..=high)
            .unwrap_or_default()
            .iter()
            .copied()
            .collect();
        state.selection.focus = Some((position, column));
    } else if modifiers.command {
        if !state.selection.rows.remove(&row) {
            state.selection.rows.insert(row);
        }
        state.selection.anchor = Some((position, column));
        state.selection.focus = Some((position, column));
    } else {
        state.selection.rows = BTreeSet::from([row]);
        state.selection.anchor = Some((position, column));
        state.selection.focus = Some((position, column));
    }
}

/// Starts editing a cell, where the service allows it and the value is a scalar that is not
/// read-only (UX-105, FS-095, FS-094).
fn start_edit(
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
    position: usize,
    column: usize,
    actions: &mut Vec<TableAction>,
) {
    if !input.editable {
        return;
    }
    let (Some(row), Some(col)) = (state.order.get(position).copied(), cols.get(column)) else {
        return;
    };
    let Some(path) = col.key.field().cloned() else {
        return;
    };
    let value = input
        .rows
        .get(row)
        .and_then(|data| value_at(&data.fields, &path));
    let editable = value.is_none_or(|value| {
        !value.is_read_only()
            && !matches!(value, Value::Array(_) | Value::Map(_) | Value::Vector(_))
    });
    if editable {
        state.editing = Some((row, col.key.clone()));
        actions.push(TableAction::StartEdit { row, column: path });
    }
}

/// The keyboard on the grid (UX-104, UX-105, section 10).
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one pass over the keys of the grid"
)]
fn keyboard(
    ui: &Ui,
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
    origin: Pos2,
    viewport: Rect,
    actions: &mut Vec<TableAction>,
) {
    let rows = state.order.len();
    let columns = cols.len();
    if rows == 0 || columns == 0 {
        return;
    }
    if state.editing.is_some() {
        let (commit, cancel) = ui.input_mut(|input| {
            (
                input.consume_key(Modifiers::NONE, Key::Enter)
                    || input.consume_key(Modifiers::COMMAND, Key::S),
                input.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if commit {
            actions.push(TableAction::CommitEdit);
        }
        if cancel {
            actions.push(TableAction::CancelEdit);
        }
        return;
    }
    let page = if state.page_rows == 0 {
        PAGE_ROWS
    } else {
        state.page_rows
    };
    let last_row = rows.saturating_sub(1);
    let last_column = columns.saturating_sub(1);
    let (focus_row, focus_column) = state.selection.focus.unwrap_or((0, 0));
    let mut moved: Option<(usize, usize, bool)> = None;
    let events = ui.input(|input| input.events.clone());
    // A platform sends `Mod+C` both as the key and as a copy event: they are one copy.
    let copy_event = events.iter().any(|event| matches!(event, Event::Copy));
    for event in &events {
        if let Event::Paste(text) = event {
            paste(state, input, cols, text, actions);
        }
    }
    ui.input_mut(|input| {
        let mut key = |modifiers: Modifiers, key: Key| input.consume_key(modifiers, key);
        // With Shift first: a key asked for without modifiers matches it with Shift held too.
        for (shift, modifiers) in [(true, Modifiers::SHIFT), (false, Modifiers::NONE)] {
            if key(modifiers, Key::ArrowDown) {
                moved = Some((
                    focus_row.saturating_add(1).min(last_row),
                    focus_column,
                    shift,
                ));
            }
            if key(modifiers, Key::ArrowUp) {
                moved = Some((focus_row.saturating_sub(1), focus_column, shift));
            }
            if key(modifiers, Key::ArrowRight) {
                moved = Some((
                    focus_row,
                    focus_column.saturating_add(1).min(last_column),
                    shift,
                ));
            }
            if key(modifiers, Key::ArrowLeft) {
                moved = Some((focus_row, focus_column.saturating_sub(1), shift));
            }
            if key(modifiers, Key::PageDown) {
                moved = Some((
                    focus_row.saturating_add(page).min(last_row),
                    focus_column,
                    shift,
                ));
            }
            if key(modifiers, Key::PageUp) {
                moved = Some((focus_row.saturating_sub(page), focus_column, shift));
            }
            if key(modifiers, Key::Home) {
                moved = Some((focus_row, 0, shift));
            }
            if key(modifiers, Key::End) {
                moved = Some((focus_row, last_column, shift));
            }
        }
        if key(Modifiers::COMMAND, Key::Home) {
            moved = Some((0, focus_column, false));
        }
        if key(Modifiers::COMMAND, Key::End) {
            moved = Some((last_row, focus_column, false));
        }
    });
    if let Some((position, column, extend)) = moved {
        if extend {
            let anchor = state.selection.anchor.unwrap_or((focus_row, focus_column));
            let (low, high) = (anchor.0.min(position), anchor.0.max(position));
            state.selection.rows = state
                .order
                .get(low..=high)
                .unwrap_or_default()
                .iter()
                .copied()
                .collect();
            state.selection.anchor = Some(anchor);
            state.selection.focus = Some((position, column));
            state.scroll_to = Some((position, column));
        } else {
            state.focus_cell(position, column);
        }
    }
    let (space_pressed, edit, select_all, copy_json, copy_cells, find_open, menu_key, escape) = ui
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
    let (focus_row, focus_column) = state.selection.focus.unwrap_or((0, 0));
    if space_pressed && let Some(row) = state.order.get(focus_row).copied() {
        state.selection.rows = BTreeSet::from([row]);
        state.selection.anchor = Some((focus_row, focus_column));
        state.selection.focus = Some((focus_row, focus_column));
    }
    if edit {
        start_edit(state, input, cols, focus_row, focus_column, actions);
    }
    if select_all {
        state.selection.rows = state.order.iter().copied().collect();
        state.notice = Some(tr!(
            one: "Selected all {count} loaded row",
            other: "Selected all {count} loaded rows",
            count = rows
        ));
    }
    if copy_json {
        copy_block(ui, state, input, cols, true);
    } else if copy_cells || copy_event {
        copy_block(ui, state, input, cols, false);
    }
    if find_open {
        state.find.open();
    }
    if menu_key && let Some(col) = cols.get(focus_column) {
        state.menu = Some(Menu::Cell {
            position: focus_row,
            column: col.key.clone(),
            at: Rect::from_min_size(
                Pos2::new(origin.x + viewport.min.x, origin.y + viewport.min.y),
                Vec2::ZERO,
            ),
            keyboard: true,
        });
        state.focus_menu = true;
    }
    if escape && state.drag.is_none() {
        state.expanded = None;
    }
}

/// The block that a copy takes: the selected rows in the view's order, and the columns from
/// the range's first cell to the focused one.
fn block(state: &TableState, input: &TableInput<'_>, cols: &[Col]) -> Copied {
    let (anchor_column, focus_column) = match (state.selection.anchor, state.selection.focus) {
        (Some((_, anchor)), Some((_, focus))) => (anchor, focus),
        (None, Some((_, focus))) => (focus, focus),
        _ => (0, 0),
    };
    let (low, high) = (
        anchor_column.min(focus_column),
        anchor_column.max(focus_column),
    );
    let picked: Vec<&Col> = cols.get(low..=high).unwrap_or_default().iter().collect();
    let rows = state
        .selected()
        .into_iter()
        .filter_map(|row| input.rows.get(row))
        .map(|row| {
            picked
                .iter()
                .map(|col| owned_value(row, &col.key, input.metadata))
                .collect()
        })
        .collect();
    Copied {
        headers: picked.iter().map(|col| header_name(col)).collect(),
        rows,
    }
}

/// A column's name in a copy: its field path as UX-200 writes it, or its header.
fn header_name(col: &Col) -> String {
    match &col.key {
        ColumnKey::Field(path) => path.format(),
        _ => col.title.clone(),
    }
}

/// Copies the block as tab-separated text, or as Typed JSON (UX-105). The clipboard is
/// written only here, when the user copies (SEC-033).
fn copy_block(ui: &Ui, state: &mut TableState, input: &TableInput<'_>, cols: &[Col], typed: bool) {
    let copied = block(state, input, cols);
    if copied.rows.is_empty() {
        return;
    }
    let text = if typed {
        copy::typed_rows(&copied, input.this)
    } else {
        copy::tab_separated(&copied, input.this)
    };
    ui.ctx().copy_text(text);
    let cells = copied.rows.len().saturating_mul(copied.headers.len());
    state.notice = Some(if typed {
        tr!(one: "Copied {count} cell as Typed JSON", other: "Copied {count} cells as Typed JSON", count = cells)
    } else {
        tr!(one: "Copied {count} cell", other: "Copied {count} cells", count = cells)
    });
}

/// The formats of a copy of columns (UX-217).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColumnsFormat {
    Csv,
    Json { typed: bool },
    JsonLines { typed: bool },
}

/// Copies the columns of the block, from the selected rows, in `format` (UX-217).
fn copy_columns(
    ui: &Ui,
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
    format: ColumnsFormat,
) {
    let mut copied = block(state, input, cols);
    if state.unique_values {
        copied = copied.unique(input.this);
    }
    let text = match format {
        ColumnsFormat::Csv => copy::columns_csv(&copied, input.this),
        ColumnsFormat::Json { typed } => copy::columns_json(&copied, input.this, typed),
        ColumnsFormat::JsonLines { typed } => copy::columns_json_lines(&copied, input.this, typed),
    };
    ui.ctx().copy_text(text);
    state.notice = Some(tr!(
        one: "Copied {count} row of the columns",
        other: "Copied {count} rows of the columns",
        count = copied.rows.len()
    ));
}

/// A paste of tab-separated text at the focused cell (UX-206).
fn paste(
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
    text: &str,
    actions: &mut Vec<TableAction>,
) {
    // A paste writes as an edit in place does: only where the service allows it (UX-105).
    if !input.editable {
        state.error = Some((
            tr!("This view's values cannot be edited, so nothing was pasted."),
            Vec::new(),
        ));
        return;
    }
    let lines = paste::split_tab_separated(text);
    if let Err(error) = paste::check_size(&lines) {
        let PasteError::TooLarge(cells) = error else {
            return;
        };
        state.error = Some((
            tr!(
                "The paste holds {cells} cells, more than the {limit} a paste may fill. Nothing was pasted.",
                cells = cells.to_string(),
                limit = limits::PASTE_CELLS.to_string()
            ),
            Vec::new(),
        ));
        return;
    }
    let (start_row, start_column) = state.selection.focus.unwrap_or((0, 0));
    let mut cells = Vec::new();
    let mut left_out = 0_usize;
    for (line_at, line) in lines.into_iter().enumerate() {
        for (cell_at, text) in line.into_iter().enumerate() {
            let target = start_row
                .checked_add(line_at)
                .and_then(|position| state.order.get(position).copied())
                .zip(
                    start_column
                        .checked_add(cell_at)
                        .and_then(|column| cols.get(column)),
                );
            let Some((row, col)) = target else {
                left_out = left_out.saturating_add(1);
                continue;
            };
            let (Some(path), Some(data)) = (col.key.field(), input.rows.get(row)) else {
                left_out = left_out.saturating_add(1);
                continue;
            };
            // A value FireCraft does not edit stays a target: the paste lists it as refused
            // (UX-206, FS-094) rather than leaving it out unsaid.
            let before = value_at(&data.fields, path).cloned();
            cells.push((
                text,
                PasteTarget {
                    row,
                    row_id: data.id.clone(),
                    column: path.clone(),
                    before,
                },
            ));
        }
    }
    if cells.iter().any(|(_, target)| target.before.is_none()) {
        state.pending_paste = Some(PendingPaste {
            cells,
            left_out,
            kind: KINDS
                .iter()
                .position(|kind| *kind == Kind::String)
                .unwrap_or(0),
        });
        return;
    }
    finish_paste(state, input, cells, left_out, Kind::String, actions);
}

/// Parses the paste's cells, and hands the plan over or lists what did not parse (UX-206).
fn finish_paste(
    state: &mut TableState,
    input: &TableInput<'_>,
    cells: Vec<(String, PasteTarget)>,
    left_out: usize,
    absent: Kind,
    actions: &mut Vec<TableAction>,
) {
    match paste::parse_cells(cells, absent, input.this) {
        Ok(cells) => {
            state.error = None;
            actions.push(TableAction::Paste(PastePlan { cells, left_out }));
        }
        Err(PasteError::Unparsed(refused)) => {
            let listed = refused
                .iter()
                .map(|cell| {
                    let mut pasted = value::inert(&cell.text).0;
                    if let Some((at, _)) = pasted.char_indices().nth(limits::SHOWN_CHARACTERS) {
                        pasted.truncate(at);
                        pasted.push(firecraft_model::outside::ELLIPSIS);
                    }
                    match cell.reason {
                        Refusal::NotOfType => tr!(
                            "Row {row}, field {field}: {value} is not of type {kind}",
                            row = value::inert(&cell.target.row_id).0,
                            field = value::inert(&cell.target.column.format()).0,
                            value = pasted,
                            kind = type_name(cell.kind)
                        ),
                        Refusal::NotEdited => tr!(
                            "Row {row}, field {field}: holds a value FireCraft does not edit (a vector, or a map with a reserved name), which takes no pasted value",
                            row = value::inert(&cell.target.row_id).0,
                            field = value::inert(&cell.target.column.format()).0
                        ),
                    }
                })
                .collect();
            let heading = if refused.iter().all(|cell| cell.reason == Refusal::NotOfType) {
                tr!(
                    one: "{count} pasted value does not parse as the type of its cell. Nothing was pasted.",
                    other: "{count} pasted values do not parse as the types of their cells. Nothing was pasted.",
                    count = refused.len()
                )
            } else {
                tr!(
                    one: "{count} pasted value cannot be applied: it does not parse as its cell's type, or its cell holds a value FireCraft does not edit. Nothing was pasted.",
                    other: "{count} pasted values cannot be applied: they do not parse as their cells' types, or their cells hold values FireCraft does not edit. Nothing was pasted.",
                    count = refused.len()
                )
            };
            state.error = Some((heading, listed));
        }
        Err(PasteError::TooLarge(_)) => {}
    }
}

/// The open menu, if any: a header's, a cell's, the sort choice or the column chooser.
fn menus(
    ui: &mut Ui,
    id: Id,
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
    actions: &mut Vec<TableAction>,
) {
    let Some(menu) = state.menu.clone() else {
        return;
    };
    let at = match &menu {
        Menu::Header { at, .. } | Menu::SortChoice { at, .. } | Menu::Chooser { at } => {
            at.left_bottom()
        }
        Menu::Cell { at, .. } => at.min,
    };
    let area_id = id.with(ident!("menu"));
    let mut close = false;
    let focus_first = std::mem::take(&mut state.focus_menu);
    let shown = Area::new(area_id)
        .order(Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_max_width(shape::SWITCHER_WIDTH);
                let mut first = true;
                let mut item = |ui: &mut Ui, item: MenuItem| -> bool {
                    let response = item.show(ui);
                    if first && focus_first {
                        response.request_focus();
                    }
                    first = false;
                    response.clicked()
                };
                match &menu {
                    Menu::SortChoice { keys, .. } => {
                        if item(ui, MenuItem::new(tr!("Sort loaded rows only"))) {
                            sort_locally(state, keys.clone(), true);
                            close = true;
                        }
                        if item(ui, MenuItem::new(tr!("Sort on the server"))) {
                            actions.push(TableAction::SortOnServer(keys.clone()));
                            close = true;
                        }
                        ui.label(tr!(
                            "Sorting on the server adds the order to the query and runs it again: it reads the first page again and may need an index."
                        ));
                    }
                    Menu::Header { column, .. } => {
                        column_items(ui, state, input, column, actions, &mut close, &mut item);
                    }
                    Menu::Cell { position, column, .. } => {
                        cell_items(ui, state, input, cols, *position, column, actions, &mut close, &mut item);
                        ui.separator();
                        column_items(ui, state, input, column, actions, &mut close, &mut item);
                    }
                    Menu::Chooser { .. } => chooser(ui, state, input, focus_first),
                }
            });
        });
    let escape = ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
    let clicked_outside = ui.input(|input| input.pointer.any_click())
        && ui
            .input(|input| input.pointer.interact_pos())
            .is_some_and(|pointer| !shown.response.rect.contains(pointer));
    if close
        || escape
        || (clicked_outside && !matches!(menu, Menu::Chooser { .. }) && !just_opened(&menu, ui))
    {
        state.menu = None;
        if matches!(
            menu,
            Menu::Cell { keyboard: true, .. } | Menu::Header { keyboard: true, .. }
        ) || escape
        {
            state.focus_grid = true;
        }
    } else if clicked_outside && matches!(menu, Menu::Chooser { .. }) && !just_opened(&menu, ui) {
        state.menu = None;
    }
}

/// Whether the click that is ending this frame is the one that opened `menu`.
fn just_opened(menu: &Menu, ui: &Ui) -> bool {
    let at = match menu {
        Menu::Header { at, .. } | Menu::SortChoice { at, .. } | Menu::Chooser { at } => *at,
        Menu::Cell { at, .. } => at.expand(space::XXS),
    };
    ui.input(|input| input.pointer.interact_pos())
        .is_some_and(|pointer| at.contains(pointer))
}

/// The items of a cell's context menu: Expand value, copy, edit, follow, open.
#[allow(clippy::too_many_arguments, reason = "the parts of one menu")]
fn cell_items(
    ui: &mut Ui,
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
    position: usize,
    column: &ColumnKey,
    actions: &mut Vec<TableAction>,
    close: &mut bool,
    item: &mut dyn FnMut(&mut Ui, MenuItem) -> bool,
) {
    let row = state.order.get(position).copied();
    let data = row.and_then(|row| input.rows.get(row));
    let cell = data.map(|data| cell_of(data, column, input.metadata));
    let has_value = matches!(cell, Some(CellValue::Value(Some(_)) | CellValue::Id(_)));
    if has_value && item(ui, MenuItem::new(tr!("Expand value")).icon(Icon::Eye)) {
        state.expanded = row.map(|row| (row, column.clone()));
        *close = true;
    }
    if item(
        ui,
        MenuItem::new(tr!("Copy"))
            .icon(Icon::Copy)
            .shortcut(egui::KeyboardShortcut::new(Modifiers::COMMAND, Key::C)),
    ) {
        copy_block(ui, state, input, cols, false);
        *close = true;
    }
    if item(
        ui,
        MenuItem::new(tr!("Copy as Typed JSON")).shortcut(egui::KeyboardShortcut::new(
            Modifiers::COMMAND | Modifiers::SHIFT,
            Key::C,
        )),
    ) {
        copy_block(ui, state, input, cols, true);
        *close = true;
    }
    let mut unique = state.unique_values;
    choice::checkbox(ui, &mut unique, &tr!("Unique values only"), false, None);
    state.unique_values = unique;
    for (label, format) in [
        (
            tr!("Copy columns as CSV (does not preserve types)"),
            ColumnsFormat::Csv,
        ),
        (
            tr!("Copy columns as JSON (Typed JSON)"),
            ColumnsFormat::Json { typed: true },
        ),
        (
            tr!("Copy columns as JSON (plain, does not preserve types)"),
            ColumnsFormat::Json { typed: false },
        ),
        (
            tr!("Copy columns as JSON Lines (Typed JSON)"),
            ColumnsFormat::JsonLines { typed: true },
        ),
        (
            tr!("Copy columns as JSON Lines (plain, does not preserve types)"),
            ColumnsFormat::JsonLines { typed: false },
        ),
    ] {
        if item(ui, MenuItem::new(label)) {
            copy_columns(ui, state, input, cols, format);
            *close = true;
        }
    }
    if input.editable
        && let (Some(path), Some(column_index)) = (
            column.field(),
            cols.iter().position(|col| &col.key == column),
        )
    {
        let value = data.and_then(|data| value_at(&data.fields, path));
        let reason = value.and_then(|value| {
            if value.is_read_only() {
                Some(tr!(
                    "This value is read-only: FireCraft carries it unchanged."
                ))
            } else if matches!(value, Value::Array(_) | Value::Map(_)) {
                Some(tr!(
                    "Maps and arrays are edited in the inspector, not in a cell."
                ))
            } else {
                None
            }
        });
        let edit = MenuItem::new(tr!("Edit"))
            .icon(Icon::Pencil)
            .shortcut(egui::KeyboardShortcut::new(Modifiers::NONE, Key::F2));
        let edit = match reason {
            Some(reason) => edit.disabled(reason),
            None => edit,
        };
        if item(ui, edit) {
            start_edit(state, input, cols, position, column_index, actions);
            *close = true;
        }
    }
    if let (Some(Value::Reference(_)), Some(row), Some(path)) = (
        data.and_then(|data| column.field().and_then(|path| value_at(&data.fields, path))),
        row,
        column.field(),
    ) && item(ui, MenuItem::new(tr!("Follow reference")))
    {
        actions.push(TableAction::FollowReference {
            row,
            column: path.clone(),
        });
        *close = true;
    }
    if let Some(CellValue::Value(Some(Value::String(text)))) = &cell
        && let Some(url) = value::link(text)
        && item(
            ui,
            MenuItem::new(tr!("Open link…")).icon(Icon::ExternalLink),
        )
    {
        actions.push(TableAction::OpenLink(url.to_owned()));
        *close = true;
    }
}

/// The items of a column's header menu (UX-205).
#[allow(clippy::too_many_arguments, reason = "the parts of one menu")]
fn column_items(
    ui: &mut Ui,
    state: &mut TableState,
    input: &TableInput<'_>,
    column: &ColumnKey,
    actions: &mut Vec<TableAction>,
    close: &mut bool,
    item: &mut dyn FnMut(&mut Ui, MenuItem) -> bool,
) {
    for descending in [false, true] {
        let keys = vec![SortKey {
            column: column.clone(),
            descending,
        }];
        if input.more == More::None {
            let label = if descending {
                tr!("Sort descending")
            } else {
                tr!("Sort ascending")
            };
            if item(ui, MenuItem::new(label)) {
                sort_locally(state, keys, false);
                *close = true;
            }
        } else {
            let (local, server) = if descending {
                (
                    tr!("Sort descending: loaded rows only"),
                    tr!("Sort descending on the server"),
                )
            } else {
                (
                    tr!("Sort ascending: loaded rows only"),
                    tr!("Sort ascending on the server"),
                )
            };
            if item(ui, MenuItem::new(local)) {
                sort_locally(state, keys.clone(), true);
                *close = true;
            }
            if input.requeryable && item(ui, MenuItem::new(server)) {
                actions.push(TableAction::SortOnServer(keys));
                *close = true;
            }
        }
    }
    if let Some(path) = column.field()
        && item(
            ui,
            MenuItem::new(tr!("Filter by this column")).icon(Icon::Search),
        )
    {
        actions.push(TableAction::FilterByColumn {
            column: path.clone(),
            in_query: input.requeryable,
        });
        state.notice = Some(if input.requeryable {
            tr!(
                "Added a condition on {field} to the query builder; it runs when you run the query.",
                field = value::inert(&path.format()).0
            )
        } else {
            tr!(
                "Filtering the loaded rows by {field}: loaded rows only.",
                field = value::inert(&path.format()).0
            )
        });
        *close = true;
    }
    let hide = MenuItem::new(tr!("Hide column"));
    let hide = if column == &ColumnKey::Id {
        hide.disabled(tr!("The identifier column cannot be hidden."))
    } else {
        hide
    };
    if item(ui, hide) {
        state.layout.set_hidden(column, true);
        *close = true;
    }
    let pinned = state.layout.get(column).is_some_and(|layout| layout.pinned);
    let pin = if pinned {
        tr!("Unpin column")
    } else {
        tr!("Pin column")
    };
    if item(ui, MenuItem::new(pin)) {
        state.layout.set_pinned(column, !pinned);
        *close = true;
    }
    if item(ui, MenuItem::new(tr!("Move left")).icon(Icon::ChevronLeft)) {
        state.layout.move_shown(column, true);
        *close = true;
    }
    if item(
        ui,
        MenuItem::new(tr!("Move right")).icon(Icon::ChevronRight),
    ) {
        state.layout.move_shown(column, false);
        *close = true;
    }
    if let Some(path) = column.field() {
        let is_map = input
            .rows
            .iter()
            .any(|row| matches!(value_at(&row.fields, path), Some(Value::Map(_))));
        // The split column this one is, or the one it was split from.
        let split = state
            .layout
            .columns
            .iter()
            .find(|layout| {
                layout.split
                    && layout.key.field().is_some_and(|parent| {
                        parent == path || super::layout::is_below(path, parent)
                    })
            })
            .map(|layout| layout.key.clone());
        if let Some(parent) = split {
            if item(ui, MenuItem::new(tr!("Unsplit column"))) {
                state.layout.unsplit(&parent);
                *close = true;
            }
        } else if is_map && item(ui, MenuItem::new(tr!("Split into nested fields"))) {
            let nested = nested_names(input.rows.iter().map(|row| &row.fields), path);
            state.layout.split(column, nested);
            *close = true;
        }
    }
    let unsplit_all = MenuItem::new(tr!("Unsplit all"));
    let unsplit_all = if state.layout.columns.iter().any(|layout| layout.split) {
        unsplit_all
    } else {
        unsplit_all.disabled(tr!("No column is split."))
    };
    if item(ui, unsplit_all) {
        state.layout.unsplit_all();
        *close = true;
    }
    if input.field_actions
        && let Some(path) = column.field()
    {
        for (label, action) in [
            (tr!("Add a field…"), FieldAction::Add),
            (tr!("Rename field…"), FieldAction::Rename),
            (tr!("Remove field…"), FieldAction::Remove),
        ] {
            let menu_item = MenuItem::new(label);
            let menu_item = if action == FieldAction::Remove {
                menu_item.danger()
            } else {
                menu_item
            };
            if item(ui, menu_item) {
                let selected = state.selected();
                let rows = if selected.is_empty() {
                    state.order.clone()
                } else {
                    selected
                };
                actions.push(TableAction::Field {
                    action,
                    column: path.clone(),
                    rows,
                });
                *close = true;
            }
        }
    }
}

/// The words of a field path that does not parse (UX-200).
fn path_error(rule: FieldPathRule, at: usize) -> String {
    let at = at.to_string();
    match rule {
        FieldPathRule::EmptySegment => tr!("A segment is empty, at character {at}.", at = at),
        FieldPathRule::UnquotedCharacter => tr!(
            "At character {at}: a segment other than letters, digits and underscores, or one that starts with a digit, goes in backquotes.",
            at = at
        ),
        FieldPathRule::Unclosed => tr!("The backquote at character {at} is not closed.", at = at),
        FieldPathRule::Escape => tr!(
            "At character {at}: inside backquotes, a backslash may only come before a backslash or a backquote.",
            at = at
        ),
        FieldPathRule::AfterQuote => tr!(
            "At character {at}: a dot or the end must follow a closing backquote.",
            at = at
        ),
        FieldPathRule::TooLong => tr!("The path is longer than 1,500 bytes."),
    }
}

/// The column chooser (UX-101, UX-200, UX-203): every column with its visibility and pin, a
/// search field when there are more than eight, and a column for any field path.
fn chooser(ui: &mut Ui, state: &mut TableState, input: &TableInput<'_>, focus_first: bool) {
    let total = state.layout.columns.len();
    if total > SEARCH_ABOVE {
        let search = TextField::search(tr!("Search columns"), &mut state.chooser_search).show(ui);
        if focus_first {
            search.request_focus();
        }
    }
    let wanted = state.chooser_search.to_lowercase();
    let keys: Vec<(ColumnKey, bool, bool)> = state
        .layout
        .columns
        .iter()
        .map(|column| (column.key.clone(), column.hidden, column.pinned))
        .collect();
    ScrollArea::vertical()
        .id_salt(ident!("chooser"))
        .max_height(POPOVER_HEIGHT)
        .show(ui, |ui| {
            for (key, hidden, pinned) in keys {
                let title = title_of(&key, input.metadata);
                if !wanted.is_empty() && !title.to_lowercase().contains(&wanted) {
                    continue;
                }
                let font = egui::FontId::proportional(Type::Body.font().size);
                let (title, _) = value::drawable(ui.ctx(), &font, &title);
                ui.push_id(&key, |ui| {
                    ui.horizontal(|ui| {
                        let mut visible = !hidden;
                        let reason = (key == ColumnKey::Id)
                            .then(|| tr!("The identifier column cannot be hidden."));
                        if choice::checkbox(ui, &mut visible, &title, false, reason.as_deref())
                            .changed()
                        {
                            state.layout.set_hidden(&key, !visible);
                        }
                        let mut pin = pinned;
                        if choice::checkbox(
                            ui,
                            &mut pin,
                            &tr!("Pinned: {column}", column = title.as_str()),
                            false,
                            None,
                        )
                        .changed()
                        {
                            state.layout.set_pinned(&key, pin);
                        }
                    });
                });
            }
        });
    ui.separator();
    let error = state.chooser_error.clone();
    let field = TextField::new(
        tr!("Add a column for a field path"),
        &mut state.chooser_path,
    )
    .hint(tr!(
        "Segments joined by dots; backquotes around any other segment, as `order id`.total"
    ))
    .error(error)
    .show(ui);
    let submitted = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
    if Button::new(tr!("Add column"))
        .icon(Icon::Plus)
        .show(ui)
        .clicked()
        || submitted
    {
        match FieldPath::parse(state.chooser_path.trim()) {
            Ok(path) => {
                let key = ColumnKey::Field(path);
                state.layout.ensure(key.clone(), false);
                state.layout.set_hidden(&key, false);
                state.chooser_path.clear();
                state.chooser_error = None;
            }
            Err(error) => state.chooser_error = Some(path_error(error.rule, error.at)),
        }
    }
}

/// **Expand value** (UX-107): the whole value in a scrollable popover over the table, from
/// which it can be copied; Escape closes it. A value larger than 1 MiB is shown as the JSON
/// view shows one: with a warning and without coloring (UX-111).
fn expand_popover(
    ui: &mut Ui,
    id: Id,
    state: &mut TableState,
    input: &TableInput<'_>,
    cx: &ShowContext<'_>,
) {
    let Some((row, key)) = state.expanded.clone() else {
        return;
    };
    let Some(data) = input.rows.get(row) else {
        state.expanded = None;
        return;
    };
    let value = owned_value(data, &key, input.metadata);
    let text = match (&key, &value) {
        (ColumnKey::Id, _) => value::inert(&data.id).0,
        (_, Some(value)) => value::full_text(value, cx),
        (_, None) => value::show(None, cx).text,
    };
    let title = title_of(&key, input.metadata);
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
                let heading = tr!("Expand value: {column}", column = title.as_str());
                let (heading, _) = value::drawable(ui.ctx(), &Type::Heading.font(), &heading);
                ui.label(RichText::new(heading).text_style(Type::Heading.style()));
                if text.len() > limits::LARGE_VALUE_BYTES {
                    feedback::banner(ui, Status::Warning, &tr!("This value is larger than 1 MiB: it is shown without coloring or folding."), None);
                }
                ScrollArea::both()
                    .id_salt(ident!("expanded-value"))
                    .max_height(POPOVER_HEIGHT)
                    .show(ui, |ui| {
                        let font = cx.settings.data_font_id();
                        let (drawn, _) = value::drawable(ui.ctx(), &font, &text);
                        let shown = ui.label(RichText::new(drawn).font(font));
                        let length = text.chars().count();
                        a11y::node(&shown, |node| {
                            node.set_description(tr!(one: "{count} character", other: "{count} characters", count = length));
                        });
                    });
                ui.horizontal(|ui| {
                    let copy = Button::new(tr!("Copy value")).icon(Icon::Copy).show(ui);
                    if copy.clicked() {
                        let exact = match (&key, &value) {
                            (ColumnKey::Id, _) => data.id.clone(),
                            (_, Some(Value::String(text))) => text.clone(),
                            (_, value) => copy::cell_text(value.as_ref(), input.this),
                        };
                        ui.ctx().copy_text(exact);
                    }
                    let close_button = Button::new(tr!("Close")).icon(Icon::X).show(ui);
                    if close_button.clicked() {
                        close = true;
                    }
                    if ui.memory(|memory| memory.focused().is_none()) {
                        copy.request_focus();
                    }
                });
            });
        });
    if close || ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
        state.expanded = None;
        state.focus_grid = true;
    }
}

/// The cells of the card list draw through this, shared with [`super::cards`].
pub(super) fn card_cell(
    row: &DataRow,
    key: &ColumnKey,
    metadata: &[MetadataColumn],
    cx: &ShowContext<'_>,
) -> Shown {
    shown_of(&cell_of(row, key, metadata), cx)
}

/// Copies the selection as tab-separated text, for the card list's `Mod+C`.
pub(super) fn copy_selection(
    ui: &Ui,
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Col],
) {
    copy_block(ui, state, input, cols, false);
}

/// The card list's access to the selection.
pub(super) fn select_only(state: &mut TableState, position: usize) {
    state.focus_cell(position, 0);
}

/// The card list's access to the order of rows.
pub(super) fn order(state: &TableState) -> &[usize] {
    &state.order
}

/// The card list's access to the selected rows.
pub(super) fn is_selected(state: &TableState, row: usize) -> bool {
    state.selection.rows.contains(&row)
}

/// The card list's access to select all.
pub(super) fn select_all(state: &mut TableState) {
    state.selection.rows = state.order.iter().copied().collect();
}

/// The card list's columns, for its labels.
pub(super) fn col_parts(col: &Col) -> (&ColumnKey, &str, bool) {
    (&col.key, &col.title, col.pinned)
}

pub(super) use Col as Column;
