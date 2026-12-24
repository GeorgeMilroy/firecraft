//! Documents as the data views take them: a row per document, with its times as metadata.

use firecraft_engine::commands::firestore::ListedEntry;
use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Document, Map, Timestamp, Value};
use firecraft_model::json::Limits;
use firecraft_model::typed_json::{MAX_JSON_DEPTH, read_document};

use crate::data_views::rows::{DataRow, MetaValue, MetadataColumn};
use crate::tokens::data::DOCUMENT_JSON_BYTES;
use crate::wire;

/// What `text`, a document's Typed JSON, holds.
pub(super) fn document(text: &str, this: &DatabaseName) -> Option<Document> {
    let limits = Limits {
        max_bytes: DOCUMENT_JSON_BYTES,
        max_depth: MAX_JSON_DEPTH,
    };
    read_document(text.as_bytes(), limits, this).ok()
}

/// The row of `document`: its ID, or its whole path when its collection does not say where it is
/// (FS-046), its fields, and when it was created and last changed.
pub(super) fn row(document: Document, whole_path: bool) -> DataRow {
    let time = |at: Option<_>| at.map(|at| MetaValue::Value(Value::Timestamp(at)));
    DataRow {
        id: if whole_path {
            document.path.format()
        } else {
            document.path.id().to_owned()
        },
        fields: document.fields,
        metadata: vec![time(document.create_time), time(document.update_time)],
    }
}

/// When the document of `row` was last changed, as [`row`] noted it.
pub(super) fn changed_at(row: &DataRow) -> Option<Timestamp> {
    match row.metadata.get(1) {
        Some(Some(MetaValue::Value(Value::Timestamp(time)))) => Some(*time),
        _ => None,
    }
}

/// The metadata of [`row`], in its order.
#[must_use]
pub fn metadata() -> Vec<MetadataColumn> {
    let column = |key: &str, label: String| MetadataColumn {
        key: key.to_owned(),
        label,
        estimate: false,
    };
    vec![
        column(wire!("create_time"), tr!("Created")),
        column(wire!("update_time"), tr!("Last changed")),
    ]
}

/// A page of a listing: its rows, and which of them are paths without a document.
pub(super) fn listed(entry: &ListedEntry, this: &DatabaseName) -> Option<(DataRow, bool)> {
    match entry {
        ListedEntry::Found(json) => Some((row(document(&json.to_string(), this)?, false), false)),
        ListedEntry::Missing(path) => Some((
            DataRow {
                id: path.rsplit('/').next().unwrap_or(path).to_owned(),
                fields: Map::new(),
                metadata: vec![None, None],
            },
            true,
        )),
    }
}
