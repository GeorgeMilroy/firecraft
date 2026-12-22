//! What a copy from a data view writes (UX-105, UX-217): cells as tab-separated text with each
//! value in its plain JSON form (JOB-044), cells as Typed JSON (JOB-040), and columns as CSV,
//! JSON or JSON Lines. These are pure functions of the values; the view writes their result to
//! the clipboard only when the user copies (SEC-033).
//!
//! A string's plain JSON form is the string. Written as a JSON string literal in every cell it
//! would come back from a spreadsheet in quotes; written raw, a tab or a line break in it would
//! split the cell. So a string is written as its text, unless it holds a tab, a line break or
//! begins with a double quote: then it is written as a JSON string literal, which holds none of
//! these raw, and which a paste reads back to the same string (UX-206). In CSV a string is its
//! text, quoted as RFC 4180 says when it needs to be.

use std::collections::HashSet;

use firecraft_model::firestore::{DatabaseName, Value};
use firecraft_model::json::{self, Style};
use firecraft_model::typed_json::{encode, plain};

/// Cells to copy: a name for each column (a field path as UX-200 writes it, or the label of the
/// identifier or a metadata column), and the rows, each with one value per column, `None`
/// where the row lacks the field.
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
}

/// Whether a string must be written as a JSON string literal in tab-separated text.
fn needs_json(text: &str) -> bool {
    text.starts_with('"') || text.contains(['\t', '\n', '\r'])
}

/// One value as a cell of tab-separated text: nothing for an absent field; a string as its
/// text, or as a JSON string literal when it holds a tab or a line break or begins with a
/// quote; anything else as its plain JSON text (JOB-044).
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

/// One row as a JSON object of the columns it has, typed or plain.
fn object(
    headers: &[String],
    row: &[Option<Value>],
    this: &DatabaseName,
    typed: bool,
) -> json::Value {
    json::Value::Object(
        headers
            .iter()
            .zip(row)
            .filter_map(|(name, value)| {
                value.as_ref().map(|value| {
                    let written = if typed {
                        encode(value, this)
                    } else {
                        plain(value, this)
                    };
                    (name.clone(), written)
                })
            })
            .collect(),
    )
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

/// Columns as CSV (UX-217, RFC 4180): a header row of the columns' names, then one record per
/// row, each value in its plain JSON form (a string as its text), records ended by CRLF.
#[must_use]
pub fn columns_csv(copied: &Copied, this: &DatabaseName) -> String {
    let mut out = String::new();
    let mut record = |fields: Vec<String>| {
        out.push_str(&fields.join(","));
        out.push_str("\r\n");
    };
    record(copied.headers.iter().map(|name| csv_field(name)).collect());
    for row in &copied.rows {
        record(
            row.iter()
                .map(|value| match value {
                    None => String::new(),
                    Some(Value::String(text)) => csv_field(text),
                    Some(other) => csv_field(&json::write(&plain(other, this), Style::Compact)),
                })
                .collect(),
        );
    }
    out
}
