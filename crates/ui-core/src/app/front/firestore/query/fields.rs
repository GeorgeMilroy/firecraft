//! The field paths of the loaded documents, for completing what is typed (FS-054): from what is
//! here, never from a request.

use std::collections::BTreeMap;

use firecraft_model::firestore::query::DOCUMENT_NAME;
use firecraft_model::firestore::{FieldPath, Kind, Map, Value};

use crate::data_views::rows::DataRow;
use crate::tokens::data::{KNOWN_FIELDS, OFFERED_FIELDS};

/// A field of the loaded documents.
#[derive(Clone, PartialEq, Eq)]
pub struct Known {
    /// Its path, as it is typed.
    pub path: String,
    /// The type of its values, when they share one; a null says that a value is missing.
    pub kind: Option<Kind>,
}

/// The paths of the fields of `rows`, those in maps too, in order.
#[must_use]
pub fn known(rows: &[DataRow]) -> Vec<Known> {
    let mut found: BTreeMap<String, Option<Kind>> = BTreeMap::new();
    for row in rows {
        let mut open: Vec<(Option<FieldPath>, &Map)> = vec![(None, &row.fields)];
        while let Some((above, map)) = open.pop() {
            for (name, value) in map.iter() {
                let path = match &above {
                    Some(above) => above.child(name),
                    None => FieldPath::of(name),
                };
                let Some(path) = path else {
                    continue;
                };
                let text = path.format();
                let kind = value.kind();
                let room = found.len() < KNOWN_FIELDS;
                match found.get_mut(&text) {
                    Some(held) if kind == Kind::Null || *held == Some(kind) => {}
                    Some(held) => {
                        *held = (*held == Some(Kind::Null)).then_some(kind);
                    }
                    None if room => {
                        found.insert(text, Some(kind));
                    }
                    None => {}
                }
                if let Value::Map(inner) = value {
                    open.push((Some(path), inner));
                }
            }
        }
    }
    found
        .into_iter()
        .map(|(path, kind)| Known {
            path,
            kind: kind.filter(|kind| *kind != Kind::Null),
        })
        .collect()
}

/// What completes `typed` among `known`: the paths that begin like it first, then those that
/// hold it; the document's ID with them. None once a path is typed whole.
#[must_use]
pub fn completions(known: &[Known], typed: &str) -> Vec<Known> {
    let typed = typed.trim().to_lowercase();
    let name = Known {
        path: DOCUMENT_NAME.to_owned(),
        kind: None,
    };
    let all = || known.iter().chain([&name]);
    if all().any(|field| field.path.to_lowercase() == typed) {
        return Vec::new();
    }
    let begins = |field: &&Known| field.path.to_lowercase().starts_with(&typed);
    let holds = |field: &&Known| !begins(field) && field.path.to_lowercase().contains(&typed);
    let found = all().filter(begins).chain(all().filter(holds));
    found.take(OFFERED_FIELDS).cloned().collect()
}
