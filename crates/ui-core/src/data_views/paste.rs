//! Pasting tab-separated text into cells (UX-206): the text split into cells, at most 1,000
//! (`table.paste_too_large` above), each parsed with the editor of the type of the value it
//! replaces (FS-023), a cell the row lacks as the type the user chose once for the paste. When
//! any cell does not parse, every such cell is listed and nothing is applied
//! (`table.paste_unparsed`). A cell that holds a value FireCraft does not edit (FS-094: a vector,
//! or a map with a reserved name) takes no pasted value, whatever the text: it is listed with
//! the cells that did not parse, with that reason, and nothing is applied. Showing the
//! difference, confirming and writing are the caller's.
//!
//! Each cell is read as the type's editor reads it (FS-085) and also in the form a copy writes
//! it (JOB-044): a string, timestamp, bytes or reference as a JSON string literal, a double's
//! `"NaN"` or `"-0"`, a geopoint as `{"latitude": …, "longitude": …}`, so that what a copy
//! wrote pastes back as the same value. A map, an array or a vector is read as Typed JSON.

use firecraft_model::error::{Category, Error};
use firecraft_model::firestore::{DatabaseName, FieldPath, GeoPoint, Kind, Value};
use firecraft_model::json::{self, Limits};
use firecraft_model::typed_json::{read_value, text as editor};

use crate::tokens::data::{LARGE_VALUE_BYTES, PASTE_CELLS, PASTE_JSON_DEPTH};

/// How deep and how large one pasted cell's JSON may be.
const LIMITS: Limits = Limits {
    max_bytes: LARGE_VALUE_BYTES,
    max_depth: PASTE_JSON_DEPTH,
};

/// Tab-separated text as lines of cells. A final line break ends the last line and adds no
/// empty line; a carriage return before a line break is dropped.
#[must_use]
pub fn split_tab_separated(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    text.split('\n')
        .map(|line| {
            line.strip_suffix('\r')
                .unwrap_or(line)
                .split('\t')
                .map(str::to_owned)
                .collect()
        })
        .collect()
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
    /// Its cell holds a value FireCraft does not edit (FS-094), or the text reads as one: such
    /// a cell takes no pasted value, whatever the text (UX-206).
    NotEdited,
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

/// Why a paste is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteError {
    /// More than 1,000 cells: how many.
    TooLarge(usize),
    /// Cells that did not parse, every one of them.
    Unparsed(Vec<Unparsed>),
}

impl PasteError {
    /// `InvalidInput`: `table.paste_too_large` or `table.paste_unparsed`. Neither names a value
    /// or a field (SEC-091); the view says the counts itself.
    #[must_use]
    pub fn to_error(&self) -> Error {
        match self {
            Self::TooLarge(_) => Error::new(
                Category::InvalidInput,
                firecraft_model::error_code!("table.paste_too_large"),
            ),
            Self::Unparsed(_) => Error::new(
                Category::InvalidInput,
                firecraft_model::error_code!("table.paste_unparsed"),
            ),
        }
    }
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
    match json::read(text.as_bytes(), LIMITS) {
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
    let object = json::read(text.as_bytes(), LIMITS).ok()?;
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

/// `text` read as a value of `kind`, or `None` when it is not one (UX-206, FS-085).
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
        Kind::String => Some(Value::String(inner)),
        Kind::Bytes => editor::parse_bytes(&inner).ok().map(Value::Bytes),
        Kind::Reference => editor::parse_reference(&inner, this)
            .ok()
            .map(Value::Reference),
        Kind::GeoPoint => editor::parse_geopoint(text)
            .ok()
            .or_else(|| plain_geopoint(text))
            .map(Value::GeoPoint),
        Kind::Array | Kind::Map | Kind::Vector => read_value(text.as_bytes(), LIMITS, this)
            .ok()
            .filter(|value| value.kind() == kind),
    }
}

/// Parses every pasted cell against its target: the type of the value it replaces, or
/// `absent_kind` where the row lacks the field. A cell that holds a value FireCraft does not
/// edit (FS-094) is refused whatever the text, and so is a text that reads as such a value:
/// no paste writes one.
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
    let mut parsed = Vec::with_capacity(cells.len());
    let mut refused = Vec::new();
    for (text, target) in cells {
        let kind = target.before.as_ref().map_or(absent_kind, Value::kind);
        if target.before.as_ref().is_some_and(Value::is_read_only) {
            refused.push(Unparsed {
                target,
                kind,
                text,
                reason: Refusal::NotEdited,
            });
            continue;
        }
        match parse_as(kind, &text, this) {
            Some(after) if after.is_read_only() => refused.push(Unparsed {
                target,
                kind,
                text,
                reason: Refusal::NotEdited,
            }),
            Some(after) => parsed.push(PastedCell { target, after }),
            None => refused.push(Unparsed {
                target,
                kind,
                text,
                reason: Refusal::NotOfType,
            }),
        }
    }
    if refused.is_empty() {
        Ok(parsed)
    } else {
        Err(PasteError::Unparsed(refused))
    }
}
