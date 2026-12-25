//! Pasting tab-separated text into cells (UX-206): the text split into cells, at most 1,000
//! (`table.paste_too_large` above), each parsed with the editor of the type of the value it
//! replaces (FS-023), a cell the row lacks as the type the user chose once for the paste. When
//! any cell does not parse, every such cell is listed and nothing is applied
//! (`table.paste_unparsed`). A cell that holds a value FireCraft does not edit (FS-094: a vector,
//! or a map with a reserved name) takes no pasted value, whatever the text: it is listed with
//! the cells that did not parse, with that reason, and nothing is applied. Showing the
//! difference, confirming and writing are the caller's. How long the text is, is looked at before
//! anything else is, and splitting it ends where it holds more cells than a paste may fill.
//!
//! The text is split as a spreadsheet writes it: a field that begins with a double quote and
//! holds a tab, a line break or a doubled quote inside its quotes is one cell, however many
//! lines it spans. A block that does not fit into the loaded rows and the shown columns from the
//! focused cell is refused whole (`table.paste_does_not_fit`).
//!
//! Each cell is read as the type's editor reads it (FS-085) and also in the form a copy writes
//! it (JOB-044): a timestamp, bytes or reference as a JSON string literal, a double's `"NaN"` or
//! `"-0"`, a geopoint as `{"latitude": …, "longitude": …}`. A string is read from a JSON string
//! literal only where a copy would have written that very text (the empty string, or a string that
//! begins with a quote or holds a tab or a line break); any other text in quotes is the text with
//! its quotes, as typing it gives.
//!
//! A map or an array is read as Typed JSON. A copy writes it as plain JSON, which does not keep
//! every type, so nothing whose plain JSON is as it was changes: a text equal to what a copy of
//! the cell writes leaves its value as it is, and within an edited map or array so does every
//! part whose plain JSON did not change ([`decode_over`]). Plain JSON pasted over another value
//! brings the strings and numbers it wrote, as the difference then shows.

use firecraft_i18n::tr;
use firecraft_model::error::{Category, Error};
use firecraft_model::firestore::{DatabaseName, FieldPath, GeoPoint, Kind, Map, Value};
use firecraft_model::json::{self, Limits};
use firecraft_model::outside::ELLIPSIS;
use firecraft_model::typed_json::{decode_over, read_value, text as editor};

use super::copy;
use super::glyphs::type_name;
use super::layout::{ColumnKey, value_at};
use super::rows::{CellPlace, DataRow, cell_place};
use super::value::inert;
use crate::dates::number;
use crate::tokens::data::{PASTE_BYTES, PASTE_CELLS, PASTE_JSON_DEPTH, SHOWN_CHARACTERS};

/// How deep one pasted cell's JSON may be. Its size is the clipboard's, already in memory: a
/// limit here would make a long text read as something else than a short one.
const fn limits(text: &str) -> Limits {
    Limits {
        max_bytes: text.len(),
        max_depth: PASTE_JSON_DEPTH,
    }
}

/// The field a spreadsheet wrote in quotes at the start of `text`, and the bytes it took: the
/// text inside the quotes with each doubled quote made one, when the closing quote is followed
/// by a tab, a line break or the end, and what is inside holds a tab, a line break or a quote,
/// which is what makes a spreadsheet quote a field. `None` for any other text, which is then
/// read as it is.
fn spreadsheet_field(text: &str) -> Option<(String, usize)> {
    let inner = text.strip_prefix('"')?;
    let mut out = String::new();
    let mut characters = inner.char_indices().peekable();
    while let Some((at, character)) = characters.next() {
        if character != '"' {
            out.push(character);
            continue;
        }
        match characters.peek() {
            Some((_, '"')) => {
                out.push('"');
                characters.next();
            }
            next => {
                let ends = next.is_none_or(|(_, after)| matches!(after, '\t' | '\n' | '\r'));
                let quoted = out.contains(['\t', '\n', '\r', '"']);
                return (ends && quoted).then(|| (out, at.saturating_add(1).saturating_add(1)));
            }
        }
    }
    None
}

/// The cell at the start of `text` and the bytes it took. A JSON string literal comes first, since
/// that is what a copy writes: read as a spreadsheet's field, one that ends in an escaped quote
/// would run on into the next cells.
fn first_cell(text: &str) -> (String, usize) {
    let end = text.find(['\t', '\n']).unwrap_or(text.len());
    let plain = text.get(..end).unwrap_or_default();
    let cell = plain.strip_suffix('\r').unwrap_or(plain);
    if json_string(cell).is_none()
        && let Some(quoted) = spreadsheet_field(text)
    {
        return quoted;
    }
    (cell.to_owned(), end)
}

/// Tab-separated text as lines of cells. A final line break ends the last line and adds no
/// empty line; a carriage return before a line break is dropped. A field in quotes as a
/// spreadsheet writes it is one cell, its tabs and line breaks inside (UX-206).
#[must_use]
pub fn split_tab_separated(text: &str) -> Vec<Vec<String>> {
    split_at_most(text, usize::MAX)
}

/// The same for a text that nobody bounded, as the clipboard holds it: nothing is copied of one
/// that is too long, and no more cells are split off than show that they are too many (UX-206).
///
/// # Errors
///
/// [`PasteError::TooLong`] and [`PasteError::TooLarge`]: the paste is refused whole.
pub fn split_bounded(text: &str) -> Result<Vec<Vec<String>>, PasteError> {
    if text.len() > PASTE_BYTES {
        return Err(PasteError::TooLong(text.len()));
    }
    let lines = split_at_most(text, PASTE_CELLS.saturating_add(1));
    check_size(&lines)?;
    Ok(lines)
}

/// The lines of `text`, up to the one in which the cell number `most` is.
fn split_at_most(text: &str, most: usize) -> Vec<Vec<String>> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut rest = text;
    let mut split = 0_usize;
    loop {
        let (cell, used) = first_cell(rest);
        rest = rest.get(used..).unwrap_or_default();
        line.push(cell);
        split = split.saturating_add(1);
        if split >= most {
            lines.push(line);
            return lines;
        }
        let rest_after_return = rest.strip_prefix('\r').unwrap_or(rest);
        if let Some(after) = rest_after_return.strip_prefix('\n') {
            lines.push(std::mem::take(&mut line));
            rest = after;
        } else if let Some(after) = rest.strip_prefix('\t') {
            rest = after;
        } else {
            lines.push(line);
            return lines;
        }
    }
}

/// The number of cells in lines of cells.
#[must_use]
pub fn cell_count(lines: &[Vec<String>]) -> usize {
    lines
        .iter()
        .fold(0_usize, |sum, line| sum.saturating_add(line.len()))
}

/// The cell a pasted text lands in.
#[derive(Clone, PartialEq, Eq)]
pub struct PasteTarget {
    /// The row's index in the rows the view was handed.
    pub row: usize,
    /// The row's identifier.
    pub row_id: String,
    /// The field.
    pub column: FieldPath,
    /// The value the paste replaces; `None` where the row lacks the field.
    pub before: Option<Value>,
    /// Whether a value may be written there ([`cell_place`]).
    pub place: CellPlace,
}

impl PasteTarget {
    /// The cell of `column` in the row at `row`, which has the identifier `id` and the `fields`.
    #[must_use]
    pub fn at(row: usize, id: &str, column: &FieldPath, fields: &Map) -> Self {
        Self {
            row,
            row_id: id.to_owned(),
            column: column.clone(),
            before: value_at(fields, column).cloned(),
            place: cell_place(fields, column),
        }
    }

    /// Whether a type has to be chosen for `text` to be written here: no value is here, and one
    /// may be.
    #[must_use]
    pub fn needs_type(&self, text: &str) -> bool {
        self.before.is_none() && self.place == CellPlace::Open && !text.is_empty()
    }
}

/// Where in the rows, and the kind of value it replaces; never the row's identifier, the field's
/// name or a value (SEC-091).
impl std::fmt::Debug for PasteTarget {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("paste_target"))
            .field(crate::wire!("row"), &self.row)
            .field(crate::wire!("segments"), &self.column.segments().len())
            .field(
                crate::wire!("before"),
                &self.before.as_ref().map(Value::kind),
            )
            .field(crate::wire!("place"), &self.place)
            .finish()
    }
}

/// One cell of a paste, parsed: what the caller shows as a difference (UX-114) and, once
/// confirmed, writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastedCell {
    /// Where it lands.
    pub target: PasteTarget,
    /// The new value.
    pub after: Value,
}

/// Why a pasted cell is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// Its text does not parse as the type of its cell.
    NotOfType,
    /// Its cell holds a value FireCraft does not edit, at any depth, or lies inside one (FS-094),
    /// or the text reads as one: such a cell takes no pasted value, whatever the text (UX-206).
    NotEdited,
    /// Its column is of a nested field, and what the row holds around it is not a map.
    NotAMap,
}

/// A cell whose text was refused: it did not parse as its type, or its cell takes no pasted
/// value.
#[derive(Clone, PartialEq, Eq)]
pub struct Unparsed {
    /// Where it was to land.
    pub target: PasteTarget,
    /// The type it was read as.
    pub kind: Kind,
    /// The text that was pasted there.
    pub text: String,
    /// Why it was refused.
    pub reason: Refusal,
}

/// The target, the kind and the reason, and the length of the pasted text, never the text
/// (SEC-091).
impl std::fmt::Debug for Unparsed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("unparsed"))
            .field(crate::wire!("target"), &self.target)
            .field(crate::wire!("kind"), &self.kind)
            .field(crate::wire!("text_bytes"), &self.text.len())
            .field(crate::wire!("reason"), &self.reason)
            .finish()
    }
}

impl Unparsed {
    /// Which cell it is, and why, with as much of the text as is shown of any.
    #[must_use]
    pub fn said(&self) -> String {
        let row = inert(&self.target.row_id).0;
        let field = inert(&self.target.column.format()).0;
        match self.reason {
            Refusal::NotOfType => {
                let start = self.text.char_indices().nth(SHOWN_CHARACTERS);
                let start = start.and_then(|(at, _)| self.text.get(..at));
                let mut pasted = inert(start.unwrap_or(&self.text)).0;
                if start.is_some() {
                    pasted.push(ELLIPSIS);
                }
                tr!(
                    "Row {row}, field {field}: {value} is not of type {kind}",
                    row = row,
                    field = field,
                    value = pasted,
                    kind = type_name(self.kind)
                )
            }
            Refusal::NotEdited => tr!(
                "Row {row}, field {field}: holds a value FireCraft does not edit (a vector, or a map with a reserved name), which takes no pasted value",
                row = row,
                field = field
            ),
            Refusal::NotAMap => tr!(
                "Row {row}, field {field}: the row holds a value that is not a map around this field, and a paste does not replace it",
                row = row,
                field = field
            ),
        }
    }
}

/// The size of a pasted block and of what it lands in, in rows and columns (UX-206).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockSize {
    /// Rows: the lines of the paste, or the loaded rows from the focused one.
    pub rows: usize,
    /// Columns: the most cells of a line, or the shown columns from the focused one.
    pub columns: usize,
}

/// Why a paste is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteError {
    /// The text is longer than a paste may be: how many bytes it has.
    TooLong(usize),
    /// More than 1,000 cells: how many, as far as they were split.
    TooLarge(usize),
    /// Cells that did not parse, every one of them.
    Unparsed(Vec<Unparsed>),
    /// The block does not fit into the loaded rows and the shown columns from the focused cell:
    /// the block's size, and the room there is.
    DoesNotFit {
        /// The pasted block.
        block: BlockSize,
        /// The rows and columns from the focused cell to the last loaded row and shown column.
        room: BlockSize,
    },
}

impl PasteError {
    /// Why nothing was pasted, in words that name no value and no field. The cells of
    /// [`Self::Unparsed`] say themselves what is wrong with each ([`Unparsed::said`]).
    #[must_use]
    pub fn said(&self) -> String {
        match self {
            Self::TooLong(_) => tr!(
                "The text is longer than the {limit} MiB a paste may bring. Nothing was pasted.",
                limit = (PASTE_BYTES / (1_024 * 1_024)).to_string()
            ),
            Self::TooLarge(_) => tr!(
                "The paste holds more than the {limit} cells a paste may fill. Nothing was pasted.",
                limit = number(PASTE_CELLS)
            ),
            Self::DoesNotFit { block, room } => tr!(
                "The pasted block is {rows} rows by {columns} columns, but from the focused cell there are {room_rows} rows and {room_columns} columns. Nothing was pasted.",
                rows = number(block.rows),
                columns = number(block.columns),
                room_rows = number(room.rows),
                room_columns = number(room.columns)
            ),
            Self::Unparsed(refused) => {
                if refused.iter().all(|cell| cell.reason == Refusal::NotOfType) {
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
                }
            }
        }
    }

    /// `InvalidInput`: `table.paste_too_large`, `table.paste_unparsed` or
    /// `table.paste_does_not_fit`. None names a value or a field (SEC-091); the view says the
    /// counts and sizes itself.
    #[must_use]
    pub fn to_error(&self) -> Error {
        match self {
            Self::TooLong(_) | Self::TooLarge(_) => Error::new(
                Category::InvalidInput,
                firecraft_model::error_code!("table.paste_too_large"),
            ),
            Self::Unparsed(_) => Error::new(
                Category::InvalidInput,
                firecraft_model::error_code!("table.paste_unparsed"),
            ),
            Self::DoesNotFit { .. } => Error::new(
                Category::InvalidInput,
                firecraft_model::error_code!("table.paste_does_not_fit"),
            ),
        }
    }
}

/// The size of a pasted block: its lines, and the most cells of one line.
#[must_use]
pub fn block_size(lines: &[Vec<String>]) -> BlockSize {
    BlockSize {
        rows: lines.len(),
        columns: lines.iter().map(Vec::len).max().unwrap_or(0),
    }
}

/// Refuses a block larger than the `room` there is from the focused cell, whole (UX-206).
///
/// # Errors
///
/// [`PasteError::DoesNotFit`] with both sizes.
pub fn check_fit(lines: &[Vec<String>], room: BlockSize) -> Result<(), PasteError> {
    let block = block_size(lines);
    if block.rows > room.rows || block.columns > room.columns {
        Err(PasteError::DoesNotFit { block, room })
    } else {
        Ok(())
    }
}

/// Where each cell of a paste lands (UX-206).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaidOut {
    /// The texts, each with its cell.
    pub cells: Vec<(String, PasteTarget)>,
    /// How many fell on the identifier or a metadata column, which take no value.
    pub left_out: usize,
}

impl LaidOut {
    /// Whether the user has to choose a type once for the paste: a text lands in a cell that has
    /// no value and may take one (UX-206).
    #[must_use]
    pub fn needs_type(&self) -> bool {
        let mut cells = self.cells.iter();
        cells.any(|(text, target)| target.needs_type(text))
    }
}

/// Lays the `lines` of a paste out from the focused cell: `focus` is its position in `order`, the
/// view's order of `rows` as indexes, and in `columns`, the columns shown.
///
/// # Errors
///
/// [`PasteError::TooLarge`] and [`PasteError::DoesNotFit`]: the paste is refused whole.
pub fn lay_out(
    lines: Vec<Vec<String>>,
    focus: (usize, usize),
    order: &[usize],
    columns: &[ColumnKey],
    rows: &[DataRow],
) -> Result<LaidOut, PasteError> {
    check_size(&lines)?;
    let shown_rows = order.get(focus.0..).unwrap_or_default();
    let shown_columns = columns.get(focus.1..).unwrap_or_default();
    check_fit(
        &lines,
        BlockSize {
            rows: shown_rows.len(),
            columns: shown_columns.len(),
        },
    )?;
    let mut cells = Vec::new();
    let mut left_out = 0_usize;
    for (line, row) in lines.into_iter().zip(shown_rows) {
        for (text, column) in line.into_iter().zip(shown_columns) {
            let (Some(path), Some(data)) = (column.field(), rows.get(*row)) else {
                left_out = left_out.saturating_add(1);
                continue;
            };
            cells.push((text, PasteTarget::at(*row, &data.id, path, &data.fields)));
        }
    }
    Ok(LaidOut { cells, left_out })
}

/// Refuses a paste of more than 1,000 cells (UX-206).
///
/// # Errors
///
/// [`PasteError::TooLarge`].
pub fn check_size(lines: &[Vec<String>]) -> Result<(), PasteError> {
    let cells = cell_count(lines);
    if cells > PASTE_CELLS {
        Err(PasteError::TooLarge(cells))
    } else {
        Ok(())
    }
}

/// The string a JSON string literal holds, when `text` is one.
fn json_string(text: &str) -> Option<String> {
    if !text.starts_with('"') {
        return None;
    }
    match json::read(text.as_bytes(), limits(text)) {
        Ok(json::Value::String(inner)) => Some(inner),
        _ => None,
    }
}

/// The text a cell's editor reads: the string inside a JSON string literal, or the text.
fn unquoted(text: &str) -> String {
    json_string(text).unwrap_or_else(|| text.to_owned())
}

/// A geopoint written as plain JSON writes it.
fn plain_geopoint(text: &str) -> Option<GeoPoint> {
    let object = json::read(text.as_bytes(), limits(text)).ok()?;
    let number = |name: &str| -> Option<f64> {
        match object.get(name)? {
            json::Value::Number(number) => number.as_f64(),
            json::Value::String(text) => editor::parse_double(text).ok(),
            _ => None,
        }
    };
    let point = GeoPoint {
        latitude: number(crate::wire!("latitude"))?,
        longitude: number(crate::wire!("longitude"))?,
    };
    firecraft_model::firestore::check_geopoint(point).ok()?;
    Some(point)
}

/// `text` read as a value of `kind`, or `None` when it is not one (UX-206, FS-085). A string is
/// read from a JSON string literal only where a copy would have written one.
#[must_use]
pub fn parse_as(kind: Kind, text: &str, this: &DatabaseName) -> Option<Value> {
    let inner = unquoted(text);
    match kind {
        Kind::Null => {
            (text == json::write(&json::Value::Null, json::Style::Compact)).then_some(Value::Null)
        }
        Kind::Boolean => editor::parse_boolean(text).ok().map(Value::Boolean),
        Kind::Integer => editor::parse_integer(&inner).ok().map(Value::Integer),
        Kind::Double => editor::parse_double(&inner).ok().map(Value::Double),
        Kind::Timestamp => editor::parse_timestamp(&inner).ok().map(Value::Timestamp),
        Kind::String => {
            let read = Value::String(inner);
            Some(if copy::cell_text(Some(&read), this) == text {
                read
            } else {
                Value::String(text.to_owned())
            })
        }
        Kind::Bytes => editor::parse_bytes(&inner).ok().map(Value::Bytes),
        Kind::Reference => editor::parse_reference(&inner, this)
            .ok()
            .map(Value::Reference),
        Kind::GeoPoint => editor::parse_geopoint(text)
            .ok()
            .or_else(|| plain_geopoint(text))
            .map(Value::GeoPoint),
        Kind::Array | Kind::Map | Kind::Vector => read_value(text.as_bytes(), limits(text), this)
            .ok()
            .filter(|value| value.kind() == kind),
    }
}

/// `text` read as the value that replaces `before`, or as `kind` where the row lacks the field
/// (UX-206): as [`parse_as`], but a text a copy of `before` would write leaves it as it is, and
/// in an edited map or array every part whose plain JSON did not change stays as it was.
#[must_use]
pub fn parse_over(
    before: Option<&Value>,
    kind: Kind,
    text: &str,
    this: &DatabaseName,
) -> Option<Value> {
    if let Some(before @ (Value::Map(_) | Value::Array(_))) = before {
        let read = json::read(text.as_bytes(), limits(text)).ok()?;
        return decode_over(&read, before, this)
            .ok()
            .filter(|value| value.kind() == kind);
    }
    parse_as(kind, text, this)
}

/// Parses every pasted cell against its target: the type of the value it replaces, or
/// `absent_kind` where the row lacks the field. A cell that holds a value FireCraft does not
/// edit (FS-094), at any depth, or lies inside one, is refused whatever the text, and so is a
/// text that reads as such a value: no paste writes one. An empty text over a field the row lacks
/// is what a copy writes for a field that is not there, so nothing is written there.
///
/// # Errors
///
/// [`PasteError::Unparsed`] listing every cell that does not parse or takes no pasted value;
/// nothing is applied.
pub fn parse_cells(
    cells: Vec<(String, PasteTarget)>,
    absent_kind: Kind,
    this: &DatabaseName,
) -> Result<Vec<PastedCell>, PasteError> {
    let (parsed, refused) = judge_cells(cells, absent_kind, this);
    if refused.is_empty() {
        Ok(parsed)
    } else {
        Err(PasteError::Unparsed(refused))
    }
}

/// The same, with the cells that parse beside those that do not.
#[must_use]
pub fn judge_cells(
    cells: Vec<(String, PasteTarget)>,
    absent_kind: Kind,
    this: &DatabaseName,
) -> (Vec<PastedCell>, Vec<Unparsed>) {
    let mut parsed = Vec::with_capacity(cells.len());
    let mut refused = Vec::new();
    for (text, target) in cells {
        if target.before.is_none() && text.is_empty() {
            continue;
        }
        let kind = target.before.as_ref().map_or(absent_kind, Value::kind);
        match read_cell(&text, &target, kind, this) {
            Ok(after) => parsed.push(PastedCell { target, after }),
            Err(reason) => refused.push(Unparsed {
                target,
                kind,
                text,
                reason,
            }),
        }
    }
    (parsed, refused)
}

/// The value `text` puts in the cell `target`, or why it is refused.
fn read_cell(
    text: &str,
    target: &PasteTarget,
    kind: Kind,
    this: &DatabaseName,
) -> Result<Value, Refusal> {
    let before = target.before.as_ref();
    match target.place {
        CellPlace::NotEdited => return Err(Refusal::NotEdited),
        CellPlace::NotAMap => return Err(Refusal::NotAMap),
        CellPlace::Open if before.is_some_and(Value::holds_read_only) => {
            return Err(Refusal::NotEdited);
        }
        CellPlace::Open => {}
    }
    match parse_over(before, kind, text, this) {
        Some(after) if after.holds_read_only() => Err(Refusal::NotEdited),
        Some(after) => Ok(after),
        None => Err(Refusal::NotOfType),
    }
}
