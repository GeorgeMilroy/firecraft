//! Documents as the data views take them: a row per document, with what is known about it besides
//! its fields as metadata (FS-203).

use firecraft_engine::commands::firestore::ListedEntry;
use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Document, Map, Timestamp, Value, document_size};
use firecraft_model::json::Limits;
use firecraft_model::typed_json::{MAX_JSON_DEPTH, read_document};

use crate::data_views::rows::{CellValue, DataRow, MetaValue, MetadataColumn, ReadAt, meta_cell};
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
/// (FS-046), its fields and its metadata: when it was created and last changed, where it is, when
/// it was read, which nobody says of one without a page, and its size.
pub(super) fn row(document: Document, whole_path: bool, read: Option<&ReadAt>) -> DataRow {
    let time = |at: Option<_>| {
        let known = at.map(|at| MetaValue::Value(Value::Timestamp(at)));
        Some(known.unwrap_or(MetaValue::NotKnown))
    };
    let size = i64::try_from(document_size(&document.path, &document.fields)).ok();
    let metadata = vec![
        time(document.create_time),
        time(document.update_time),
        Some(path_value(document.path.format())),
        Some(read.map_or(MetaValue::NotKnown, |at| MetaValue::Read(at.clone()))),
        size.map(|size| MetaValue::Value(Value::Integer(size))),
    ];
    DataRow {
        mark: None,
        gone: None,
        id: if whole_path {
            document.path.format()
        } else {
            document.path.id().to_owned()
        },
        fields: document.fields,
        metadata,
    }
}

const fn path_value(path: String) -> MetaValue {
    MetaValue::Value(Value::String(path))
}

/// `row` of a document of which only some fields were read (FS-045): how large it is, they do not
/// say.
pub(super) fn in_part(row: &mut DataRow) {
    let size = KEYS.iter().position(|key| *key == SIZE);
    if let Some(size) = size.and_then(|at| row.metadata.get_mut(at)) {
        *size = Some(MetaValue::NotKnown);
    }
}

/// The key of the size of a document.
const SIZE: &str = wire!("size");

/// The key of the time at which the page of a document was read.
pub(super) const READ_TIME: &str = wire!("read_time");

/// The key of the whole path of a document.
pub(super) const PATH: &str = wire!("path");

/// The path of the document of `row`, as the server gave it.
#[must_use]
pub fn path_of(row: &DataRow) -> Option<&str> {
    match row.metadata.as_slice() {
        [_, _, Some(MetaValue::Value(Value::String(path))), ..] => Some(path),
        _ => None,
    }
}

/// What the cell of the metadata column `key` holds in `row`.
#[must_use]
pub fn meta_of<'a>(row: &'a DataRow, key: &str) -> CellValue<'a> {
    let place = KEYS.iter().position(|it| *it == key);
    let value = place.and_then(|at| row.metadata.get(at));
    meta_cell(value.and_then(Option::as_ref))
}

/// When the document of `row` was last changed, as [`row`] noted it.
pub(super) fn changed_at(row: &DataRow) -> Option<Timestamp> {
    match row.metadata.get(1) {
        Some(Some(MetaValue::Value(Value::Timestamp(time)))) => Some(*time),
        _ => None,
    }
}

/// Which of two rows of one document is the later: the one that was changed last, or was known to be
/// deleted after that, and of the same time the one that says that it was. An answer that comes
/// late is not later by that.
pub(super) fn stand(row: &DataRow) -> (Option<Timestamp>, bool) {
    (changed_at(row).max(row.gone), row.is_deleted())
}

/// The keys of the metadata of [`row`], in its order.
const KEYS: [&str; 5] = [
    wire!("create_time"),
    wire!("update_time"),
    PATH,
    READ_TIME,
    SIZE,
];

/// The metadata columns of [`row`] (FS-203), in its order.
#[must_use]
pub fn metadata() -> Vec<MetadataColumn> {
    let labels = [
        tr!("Created"),
        tr!("Last changed"),
        tr!("Full path"),
        tr!("Read"),
        tr!("Size in bytes"),
    ];
    let columns = KEYS.into_iter().zip(labels);
    let columns = columns.map(|(key, label)| MetadataColumn {
        key: key.to_owned(),
        label,
        estimate: key == SIZE,
    });
    columns.collect()
}

/// A page of a listing: its rows, and which of them are paths without a document.
pub(super) fn listed(entry: &ListedEntry, this: &DatabaseName) -> Option<(DataRow, bool)> {
    match entry {
        ListedEntry::Found(json) => {
            Some((row(document(&json.to_string(), this)?, false, None), false))
        }
        ListedEntry::Missing(path) => Some((
            DataRow {
                mark: None,
                gone: None,
                id: path.rsplit('/').next().unwrap_or(path).to_owned(),
                fields: Map::new(),
                metadata: vec![None, None, Some(path_value(path.clone())), None, None],
            },
            true,
        )),
    }
}

#[cfg(test)]
mod of_two_rows_of_one_document {
    use firecraft_model::firestore::{Map, Timestamp, Value};
    use firecraft_testkit::covers;

    use super::stand;
    use crate::data_views::rows::{DataRow, Mark, MetaValue};

    #[test]
    fn the_later_is_that_of_the_last_change_and_a_deletion_goes_before_an_older_answer() {
        covers!("FS-205");
        let row = |changed: i64, mark| DataRow {
            id: "ada".into(),
            fields: Map::default(),
            metadata: vec![
                None,
                Some(MetaValue::Value(Value::Timestamp(
                    Timestamp::new(changed, 0).unwrap(),
                ))),
            ],
            mark,
            gone: None,
        };
        let deleted = row(20, Some(Mark::Deleted));
        assert!(stand(&row(20, None)) > stand(&row(10, None)));
        assert!(stand(&deleted) > stand(&row(20, None)));
        assert!(stand(&deleted) > stand(&row(10, None)));
        assert!(stand(&row(30, None)) > stand(&deleted));
        // One that was missed after another version was written is gone in that one too.
        let missed = DataRow {
            gone: Timestamp::new(25, 0),
            ..deleted
        };
        assert!(stand(&missed) > stand(&row(22, None)));
        assert!(stand(&row(30, None)) > stand(&missed));
        // One that the query does not find any more is there.
        assert!(stand(&row(20, Some(Mark::Unmatched))) == stand(&row(20, None)));
    }
}
