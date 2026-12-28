//! The rows of the shared data views as they are handed in, what the user can ask of them, and
//! what each cell holds and says (UX-100 to UX-108, UX-200 to UX-207). Nothing here draws.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use firecraft_i18n::tr;
use firecraft_model::firestore::query::{compare_ids, compare_values};
use firecraft_model::firestore::{
    DatabaseName, FieldNameRule, FieldPath, FieldPathRule, Map, Timestamp, Value, check_field_name,
};

use super::layout::{ColumnKey, ColumnLayout, value_at};
use super::paste::PastedCell;
use super::settings::DisplaySettings;
use super::value::{self, ShowContext, Shown};
use crate::dates::SystemTime;

/// One row handed to the table: its identifier, its fields, and the values of the metadata
/// columns the caller supplies, in the order of [`TableInput::metadata`].
#[derive(Clone, PartialEq, Eq)]
pub struct DataRow {
    /// The identifier (for Firestore, the document ID).
    pub id: String,
    /// The fields.
    pub fields: Map,
    /// One value per metadata column; `None` where the row has none.
    pub metadata: Vec<Option<MetaValue>>,
    /// What became of it since it was read.
    pub mark: Option<Mark>,
    /// When it was known not to be there any more, for one that is marked as deleted.
    pub gone: Option<Timestamp>,
}

/// What a change made of a document that is still shown (FS-205).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// It was deleted: what is shown is what it was, and nothing can be done with it.
    Deleted,
    /// The query that brought it would not find it any more.
    Unmatched,
}

impl Mark {
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Deleted => tr!("Deleted"),
            Self::Unmatched => tr!("No longer matches"),
        }
    }

    /// The ID of a row with the mark after it.
    #[must_use]
    pub fn after(self, id: &str) -> String {
        tr!("{id} · {mark}", id = id, mark = self.name())
    }
}

impl DataRow {
    #[must_use]
    pub fn is_deleted(&self) -> bool {
        self.mark == Some(Mark::Deleted)
    }
}

/// How many rows have each [`Mark`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub deleted: usize,
    pub unmatched: usize,
}

impl Marks {
    pub fn count(&mut self, row: &DataRow) {
        let one = match row.mark {
            Some(Mark::Deleted) => &mut self.deleted,
            Some(Mark::Unmatched) => &mut self.unmatched,
            None => return,
        };
        *one = one.saturating_add(1);
    }

    /// What is said of them below the rows.
    #[must_use]
    pub fn said(self) -> Vec<String> {
        let mut said = Vec::new();
        if self.deleted > 0 {
            said.push(tr!(
                one: "{count} deleted since",
                other: "{count} deleted since",
                count = self.deleted
            ));
        }
        if self.unmatched > 0 {
            said.push(tr!(
                one: "{count} no longer matches the query",
                other: "{count} no longer match the query",
                count = self.unmatched
            ));
        }
        said
    }
}

/// Lengths and counts only: the identifier, the names and the values are remote data (SEC-091).
impl std::fmt::Debug for DataRow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("data_row"))
            .field(crate::wire!("id_bytes"), &self.id.len())
            .field(crate::wire!("fields"), &self.fields.len())
            .field(crate::wire!("metadata"), &self.metadata.len())
            .finish()
    }
}

/// When a page was read, which its rows share: the end of the page says it, after they came.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadAt(Arc<OnceLock<Value>>);

impl ReadAt {
    /// The page was read at `time`. What was said once stays.
    pub fn is(&self, time: Timestamp) {
        let _ = self.0.set(Value::Timestamp(time));
    }
}

/// The value of a metadata column for one row (FS-203).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MetaValue {
    /// A value.
    Value(Value),
    /// When its page was read; not known until the page is whole.
    Read(ReadAt),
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
#[derive(Clone, Copy)]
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

/// The label may name a collection (SEC-091).
impl std::fmt::Debug for TableInput<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("table_input"))
            .field(crate::wire!("label"), &self.label.len())
            .field(crate::wire!("rows"), &self.rows.len())
            .field(crate::wire!("more"), &self.more)
            .field(crate::wire!("count"), &self.count)
            .field(crate::wire!("editable"), &self.editable)
            .field(crate::wire!("compact"), &self.compact)
            .finish_non_exhaustive()
    }
}

pub use crate::tokens::data::MAX_SORT_KEYS;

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
    /// How many pasted cells fell on the identifier or a metadata column, which take no value,
    /// and were left out. A block that does not fit, and a cell that holds a value FireCraft does
    /// not edit, are never left out: they refuse the whole paste (UX-206).
    pub left_out: usize,
}

/// What the user asked of the table that the caller carries out.
#[derive(Clone, PartialEq)]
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

/// Which action, its rows and its plan's size; a link's address is remote data and is not
/// printed (SEC-091). Field paths print redacted, as the model writes them.
impl std::fmt::Debug for TableAction {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SortOnServer(keys) => formatter
                .debug_tuple(crate::wire!("sort_on_server"))
                .field(keys)
                .finish(),
            Self::FilterByColumn { column, in_query } => formatter
                .debug_struct(crate::wire!("filter_by_column"))
                .field(crate::wire!("column"), column)
                .field(crate::wire!("in_query"), in_query)
                .finish(),
            Self::StartEdit { row, column } => formatter
                .debug_struct(crate::wire!("start_edit"))
                .field(crate::wire!("row"), row)
                .field(crate::wire!("column"), column)
                .finish(),
            Self::CommitEdit => formatter.write_str(crate::wire!("commit_edit")),
            Self::CancelEdit => formatter.write_str(crate::wire!("cancel_edit")),
            Self::Paste(plan) => formatter
                .debug_tuple(crate::wire!("paste"))
                .field(plan)
                .finish(),
            Self::Field {
                action,
                column,
                rows,
            } => formatter
                .debug_struct(crate::wire!("field"))
                .field(crate::wire!("action"), action)
                .field(crate::wire!("column"), column)
                .field(crate::wire!("rows"), &rows.len())
                .finish(),
            Self::FollowReference { row, column } => formatter
                .debug_struct(crate::wire!("follow_reference"))
                .field(crate::wire!("row"), row)
                .field(crate::wire!("column"), column)
                .finish(),
            Self::OpenLink(link) => formatter
                .debug_struct(crate::wire!("open_link"))
                .field(crate::wire!("bytes"), &link.len())
                .finish(),
            Self::LayoutChanged(layout) => formatter
                .debug_struct(crate::wire!("layout_changed"))
                .field(crate::wire!("columns"), &layout.columns.len())
                .finish(),
        }
    }
}

/// Where the selection is: the selected rows, and the cell the keyboard is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// Selected rows, by index in the rows handed in.
    pub rows: BTreeSet<usize>,
    /// The cell a range starts from: (position in the view, column).
    pub anchor: Option<(usize, usize)>,
    /// The cell the keyboard is on.
    pub focus: Option<(usize, usize)>,
}

/// What a cell holds.
pub enum CellValue<'a> {
    Id(&'a str),
    Value(Option<&'a Value>),
    NotKnown,
}

/// What the cell of a metadata column holds.
pub fn meta_cell(value: Option<&MetaValue>) -> CellValue<'_> {
    match value {
        Some(MetaValue::Value(value)) => CellValue::Value(Some(value)),
        Some(MetaValue::Read(at)) => match at.0.get() {
            Some(time) => CellValue::Value(Some(time)),
            None => CellValue::NotKnown,
        },
        Some(MetaValue::NotKnown) => CellValue::NotKnown,
        None => CellValue::Value(None),
    }
}

/// The value of `key` in `row`.
pub fn cell_of<'a>(
    row: &'a DataRow,
    key: &ColumnKey,
    metadata: &[MetadataColumn],
) -> CellValue<'a> {
    match key {
        ColumnKey::Id => CellValue::Id(&row.id),
        ColumnKey::Field(path) => CellValue::Value(value_at(&row.fields, path)),
        ColumnKey::Metadata(name) => {
            let index = metadata.iter().position(|column| &column.key == name);
            let value = index.and_then(|index| row.metadata.get(index));
            meta_cell(value.and_then(Option::as_ref))
        }
    }
}

/// What a cell of a field column is to an edit in place or a paste (UX-105, UX-206).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CellPlace {
    /// A value may be written there: the row has an editable one, or lacks the field.
    Open,
    /// It holds a value FireCraft does not edit, at any depth, or lies inside one (FS-094).
    NotEdited,
    /// The column is of a nested field, and in this row what is around it is not a map: a value
    /// written there would replace what the row holds instead.
    NotAMap,
}

/// What the cell of the field `path` is in a row with `fields`. Whether a value is one FireCraft
/// does not edit is the value's own to say ([`Value::holds_read_only`]); an edit in place and a
/// paste both ask here.
#[must_use]
pub fn cell_place(fields: &Map, path: &FieldPath) -> CellPlace {
    let reserved =
        |segment: &String| matches!(check_field_name(segment), Err(FieldNameRule::Reserved));
    if path.segments().iter().any(reserved) {
        return CellPlace::NotEdited;
    }
    let mut around = fields;
    let mut segments = path.segments().iter().peekable();
    while let Some(segment) = segments.next() {
        let Some(value) = around.get(segment) else {
            return CellPlace::Open;
        };
        if segments.peek().is_none() {
            return if value.holds_read_only() {
                CellPlace::NotEdited
            } else {
                CellPlace::Open
            };
        }
        if value.is_read_only() {
            return CellPlace::NotEdited;
        }
        let Value::Map(inner) = value else {
            return CellPlace::NotAMap;
        };
        around = inner;
    }
    CellPlace::Open
}

/// The value of `key` in `row`, owned, as a copy writes it: the identifier as a string.
pub fn owned_value(row: &DataRow, key: &ColumnKey, metadata: &[MetadataColumn]) -> Option<Value> {
    match cell_of(row, key, metadata) {
        CellValue::Id(id) => Some(Value::String(id.to_owned())),
        CellValue::Value(value) => value.cloned(),
        CellValue::NotKnown => None,
    }
}

/// How a cell shows.
pub fn shown_of(cell: &CellValue<'_>, cx: &ShowContext<'_>) -> Shown {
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
pub fn searched_text(cell: &CellValue<'_>, cx: &ShowContext<'_>) -> String {
    match cell {
        CellValue::Value(value) => value::display_text(*value, cx),
        other => shown_of(other, cx).text,
    }
}

/// The header of a column.
pub fn title_of(key: &ColumnKey, metadata: &[MetadataColumn]) -> String {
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

/// The words of a field path that does not parse (UX-200).
pub fn path_error(rule: FieldPathRule, at: usize) -> String {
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

/// How `left` stands to `right` in the order of `keys` (UX-202).
#[must_use]
pub fn compared(
    left: &DataRow,
    right: &DataRow,
    keys: &[SortKey],
    metadata: &[MetadataColumn],
) -> Ordering {
    for key in keys {
        let directed = |order: Ordering| {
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
            ColumnKey::Id => directed(compare_ids(&left.id, &right.id)),
            other => match (
                owned_ref(left, other, metadata),
                owned_ref(right, other, metadata),
            ) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
                (Some(left), Some(right)) => directed(compare_values(&left, &right)),
            },
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

/// What in the order of rows is FireCraft's own, as far as they were read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SortNotes {
    numeric: bool,
    lacking: bool,
}

impl SortNotes {
    /// Takes in `row`, one of those that `keys` order.
    pub fn read(&mut self, row: &DataRow, keys: &[SortKey]) {
        self.numeric |=
            keys.iter().any(|key| key.column == ColumnKey::Id) && is_numeric_id(&row.id);
        let lacks = |key: &SortKey| {
            let field = key.column.field();
            field.is_some_and(|path| value_at(&row.fields, path).is_none())
        };
        self.lacking |= keys.iter().any(lacks);
    }

    /// It in sentences.
    #[must_use]
    pub fn said(self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.numeric {
            notes.push(tr!(
                "Identifiers of digits only come first, in numeric order: FireCraft's own order."
            ));
        }
        if self.lacking {
            notes.push(tr!(
                "Rows without the field come first: FireCraft's own order. A sort on the server leaves them out."
            ));
        }
        notes
    }
}

/// The rows in the order of `keys` (UX-202), stably, as indexes in `rows`, and what in that order
/// is FireCraft's own, in sentences.
#[must_use]
pub fn sorted<R: Borrow<DataRow>>(
    rows: &[R],
    keys: &[SortKey],
    metadata: &[MetadataColumn],
) -> (Vec<usize>, Vec<String>) {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|left, right| match (rows.get(*left), rows.get(*right)) {
        (Some(left), Some(right)) => compared(left.borrow(), right.borrow(), keys, metadata),
        _ => Ordering::Equal,
    });
    let mut notes = SortNotes::default();
    for row in rows {
        notes.read(row.borrow(), keys);
    }
    (order, notes.said())
}

impl Selection {
    /// A click on the cell `at` (position in the view, column) of rows shown in `order`
    /// (UX-104): alone it selects the row; `extend` selects from the anchor to it; `toggle` adds
    /// the row to the selection or takes it out.
    pub fn click(&mut self, order: &[usize], at: (usize, usize), extend: bool, toggle: bool) {
        let (position, _) = at;
        let Some(row) = order.get(position).copied() else {
            return;
        };
        if extend && let Some((anchor, _)) = self.anchor {
            let (low, high) = (anchor.min(position), anchor.max(position));
            self.rows = order
                .get(low..=high)
                .unwrap_or_default()
                .iter()
                .copied()
                .collect();
            self.focus = Some(at);
            return;
        }
        if toggle {
            if !self.rows.remove(&row) {
                self.rows.insert(row);
            }
        } else {
            self.rows = BTreeSet::from([row]);
        }
        self.anchor = Some(at);
        self.focus = Some(at);
    }
}
