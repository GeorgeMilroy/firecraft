//! What a copy from a data view writes (UX-105, UX-217): cells as tab-separated text with each
//! value in its plain JSON form (JOB-044), cells as Typed JSON (JOB-040), and columns as CSV,
//! JSON or JSON Lines. These are pure functions of the values; the view writes their result to
//! the clipboard only when the user copies (SEC-033).
//!
//! A string's plain JSON form is the string. Written as a JSON string literal in every cell it
//! would come back from a spreadsheet in quotes; written raw, a tab or a line break in it would
//! split the cell. So a string is written as its text, unless it is empty, holds a tab or a line
//! break, or begins with a double quote: then it is written as a JSON string literal, which holds
//! none of these raw, and which a paste reads back to the same string (UX-206). An absent field
//! is written as nothing, so that it and the empty string (`""`) copy differently (UX-102). In
//! CSV a string is its text, quoted as RFC 4180 says when it needs to be, and a value a
//! spreadsheet would run as a formula is neutralized, unless the caller asks for the text as it
//! is stored (SEC-062).
//!
//! In the JSON forms each field is written under its own name, never under its path as written:
//! a column of a nested field (UX-106) is a nested map, and the identifier column is written
//! under `__id__`, which no field can have (KC-482), in every form (UX-105, UX-217). A metadata
//! column is written likewise under its key between two underscores on each side.

use std::borrow::Cow;
use std::collections::HashSet;

use firecraft_model::firestore::{DatabaseName, FieldPath, Map, Value};
use firecraft_model::json::{self, Style};
use firecraft_model::typed_json::{encode, plain};

/// Cells to copy: a name for each column, and the rows, each with one value per column, `None`
/// where the row lacks the field.
///
/// A column's name is a field path as UX-200 writes it ([`FieldPath::format`]); the identifier
/// column's is [`id_name`] and a metadata column's [`reserved_name`] of its key. CSV writes the
/// names as they are; the JSON forms read each back into the field's own segments.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Copied {
    /// The columns' names.
    pub headers: Vec<String>,
    /// The rows' values, in the order of `headers`.
    pub rows: Vec<Vec<Option<Value>>>,
}

/// Counts only: the names and values are remote data (SEC-091).
impl std::fmt::Debug for Copied {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("copied"))
            .field(crate::wire!("columns"), &self.headers.len())
            .field(crate::wire!("rows"), &self.rows.len())
            .finish()
    }
}

/// `word` between two underscores on each side: the form of a name Firestore reserves
/// (KC-482), which no field can have.
#[must_use]
pub fn reserved_name(word: &str) -> String {
    format!("__{word}__")
}

/// The name of the identifier column in every copy form: `__id__` (UX-105, UX-217), never a
/// translated word.
#[must_use]
pub fn id_name() -> String {
    reserved_name(crate::wire!("id"))
}

impl Copied {
    /// Only the first row of each set of equal rows, in order (UX-217's unique values).
    #[must_use]
    pub fn unique(mut self, this: &DatabaseName) -> Self {
        let mut seen = HashSet::new();
        self.rows.retain(|row| {
            let key = row
                .iter()
                .map(|value| {
                    value.as_ref().map_or_else(String::new, |value| {
                        format!("+{}", json::write(&encode(value, this), Style::Compact))
                    })
                })
                .collect::<Vec<_>>();
            seen.insert(key)
        });
        self
    }

    /// These without the rows that JSON has nothing of, and how many those are: the value of one
    /// column is written alone, and a row that lacks it has none. Several columns are written as an
    /// object for every row (UX-217).
    #[must_use]
    pub fn with_values(mut self) -> (Self, usize) {
        let before = self.rows.len();
        if self.headers.len() == 1 {
            self.rows.retain(|row| matches!(row.as_slice(), [Some(_)]));
        }
        let without = before.saturating_sub(self.rows.len());
        (self, without)
    }
}

/// Whether a string must be written as a JSON string literal in tab-separated text: it is
/// empty, begins with a double quote, or holds a tab or a line break (UX-105). A paste reads a
/// JSON string literal back only when the string it holds is one of these (UX-206).
#[must_use]
pub fn needs_json(text: &str) -> bool {
    text.is_empty() || text.starts_with('"') || text.contains(['\t', '\n', '\r'])
}

/// One value as a cell of tab-separated text: nothing for an absent field; a string as its
/// text, or as a JSON string literal when it is empty, holds a tab or a line break or begins
/// with a quote; anything else as its plain JSON text (JOB-044).
#[must_use]
pub fn cell_text(value: Option<&Value>, this: &DatabaseName) -> String {
    match value {
        None => String::new(),
        Some(Value::String(text)) if needs_json(text) => {
            json::write(&json::Value::String(text.clone()), Style::Compact)
        }
        Some(Value::String(text)) => text.clone(),
        Some(other) => json::write(&plain(other, this), Style::Compact),
    }
}

/// Cells as tab-separated text, one row per line (UX-105).
#[must_use]
pub fn tab_separated(copied: &Copied, this: &DatabaseName) -> String {
    copied
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| cell_text(value.as_ref(), this))
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The segments a column's name stands for: the field path it writes, or the name itself as
/// one segment when it is not one.
fn segments_of(name: &str) -> Vec<String> {
    FieldPath::parse(name).map_or_else(|_| vec![name.to_owned()], |path| path.segments().to_vec())
}

/// Puts `value` at `segments` in `map`, making the nested maps on the way. Where a column and a
/// column of a field nested in it are both copied, the two maps are merged; a nested field is
/// left out where its parent holds a value that is not a map (UX-106).
fn insert_at(map: &mut Map, segments: &[String], value: Value) {
    let Some((first, rest)) = segments.split_first() else {
        return;
    };
    if rest.is_empty() {
        match (map.get_mut(first), value) {
            (Some(Value::Map(existing)), Value::Map(added)) => {
                for (name, inner) in added.iter() {
                    insert_at(existing, std::slice::from_ref(name), inner.clone());
                }
            }
            (Some(Value::Map(_)), _) => {}
            (_, value) => {
                map.insert(first.clone(), value);
            }
        }
        return;
    }
    if map.get(first).is_none() {
        map.insert(first.clone(), Value::Map(Map::new()));
    }
    if let Some(Value::Map(inner)) = map.get_mut(first) {
        insert_at(inner, rest, value);
    }
}

/// One row as a map of the columns it has, each field under its own name and the fields of
/// nested columns as nested maps (UX-105).
fn row_map(headers: &[String], row: &[Option<Value>]) -> Value {
    let mut map = Map::new();
    for (name, value) in headers.iter().zip(row) {
        if let Some(value) = value {
            insert_at(&mut map, &segments_of(name), value.clone());
        }
    }
    Value::Map(map)
}

/// One row as a JSON object of the columns it has, typed or plain.
fn object(
    headers: &[String],
    row: &[Option<Value>],
    this: &DatabaseName,
    typed: bool,
) -> json::Value {
    let map = row_map(headers, row);
    if typed {
        encode(&map, this)
    } else {
        plain(&map, this)
    }
}

/// Cells as Typed JSON (UX-105, JOB-040): a list with one map per row of the copied fields,
/// absent fields left out.
#[must_use]
pub fn typed_rows(copied: &Copied, this: &DatabaseName) -> String {
    let rows = copied
        .rows
        .iter()
        .map(|row| object(&copied.headers, row, this, true))
        .collect();
    json::write(&json::Value::Array(rows), Style::Indented)
}

/// The JSON of one row as JSON and JSON Lines write it: the value itself for one column, an
/// object of the columns for several. `None` for a single column the row lacks.
fn row_json(
    copied: &Copied,
    row: &[Option<Value>],
    this: &DatabaseName,
    typed: bool,
) -> Option<json::Value> {
    if copied.headers.len() == 1 {
        let value = row.first()?.as_ref()?;
        Some(if typed {
            encode(value, this)
        } else {
            plain(value, this)
        })
    } else {
        Some(object(&copied.headers, row, this, typed))
    }
}

/// Columns as JSON (UX-217): an array with one entry per row, Typed JSON or plain.
#[must_use]
pub fn columns_json(copied: &Copied, this: &DatabaseName, typed: bool) -> String {
    let rows = copied
        .rows
        .iter()
        .filter_map(|row| row_json(copied, row, this, typed))
        .collect();
    json::write(&json::Value::Array(rows), Style::Indented)
}

/// Columns as JSON Lines (UX-217): one compact JSON text per row.
#[must_use]
pub fn columns_json_lines(copied: &Copied, this: &DatabaseName, typed: bool) -> String {
    copied
        .rows
        .iter()
        .filter_map(|row| row_json(copied, row, this, typed))
        .map(|value| json::write(&value, Style::Compact))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One field of CSV, quoted as RFC 4180 says when it holds a comma, a quote or a line break.
fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

/// The characters that make a spreadsheet run a field as a formula when it begins with one:
/// `=`, `+`, `-`, `@`, a tab and a carriage return (SEC-062).
const FORMULA_STARTS: [char; 6] = ['=', '+', '-', '@', '\t', '\r'];

/// `text` as a spreadsheet takes it without running it (SEC-062): a text that begins with a
/// character in [`FORMULA_STARTS`] is written after a single quote, which a spreadsheet shows as
/// text and does not run; any other text is left as it is. This changes the data, which is why
/// the copy that applies it offers to turn it off and says so. It is the one place CSV text is
/// neutralized: the export of M3 uses it too.
#[must_use]
pub fn neutralize_formula(text: &str) -> Cow<'_, str> {
    if text.starts_with(FORMULA_STARTS) {
        Cow::Owned(format!("'{text}"))
    } else {
        Cow::Borrowed(text)
    }
}

/// Columns as CSV (UX-217, RFC 4180): a header row of the columns' names, then one record per
/// row, each value in its plain JSON form (a string as its text), records ended by CRLF; every
/// field a spreadsheet would run as a formula neutralized (SEC-062).
#[must_use]
pub fn columns_csv(copied: &Copied, this: &DatabaseName) -> String {
    columns_csv_with(copied, this, true)
}

/// Columns as CSV, neutralizing formulas when `neutralize` (SEC-062, on by default; the option
/// that turns it off is labeled as changing the data when on).
#[must_use]
pub fn columns_csv_with(copied: &Copied, this: &DatabaseName, neutralize: bool) -> String {
    let field = |text: &str| {
        if neutralize {
            csv_field(&neutralize_formula(text))
        } else {
            csv_field(text)
        }
    };
    let mut out = String::new();
    let mut record = |fields: Vec<String>| {
        out.push_str(&fields.join(","));
        out.push_str("\r\n");
    };
    record(copied.headers.iter().map(|name| field(name)).collect());
    for row in &copied.rows {
        record(
            row.iter()
                .map(|value| match value {
                    None => String::new(),
                    Some(Value::String(text)) => field(text),
                    Some(other) => field(&json::write(&plain(other, this), Style::Compact)),
                })
                .collect(),
        );
    }
    out
}
