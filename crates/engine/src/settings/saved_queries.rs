//! The `savedQueries` section of the settings file (FS-058, LOC-045): what a file says of a saved
//! query, and how it is read. The JSON Schema of the file fixes its shape (LOC-071).
//!
//! A query is in the file as the text of its query JSON (FS-303), the form it is kept in: read
//! as numbers by another program and written again, a value of it could become another one.
//!
//! Names, folders and queries are the user's: no `Debug` form and no error holds them (SEC-091).

use std::collections::HashSet;
use std::fmt;

use firecraft_model::firestore::query::{Query, read_query};
use firecraft_model::firestore::{DatabaseName, check_database_id};
use firecraft_model::{Category, Error, StaticText, text};
use firecraft_store::queries::{DatabaseRef, QueryScope};
use firecraft_store::records::RecordId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::FILE_INVALID_SECTION;
use crate::commands::saved_queries::{MAX_QUERIES, new_folder, query_name};
use crate::firestore::queries::MAX_TARGETS;

/// The name of the section.
pub const SECTION: &str = "savedQueries";

/// Where the requests of a connection go (SEC-054): a connection of the one is never taken for
/// one of the other.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum FileDestination {
    /// A project at Google.
    Project,
    /// An emulator.
    Emulator,
}

/// The connection of a scope. It is found by its ID, or else by its project and destination.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileScopeConnection {
    /// The connection's ID, a UUID of version 4.
    pub id: String,
    /// Its project, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Where its requests go, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<FileDestination>,
}

/// One database of a scope (FS-212).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileScopeDatabase {
    /// Its connection.
    pub connection: FileScopeConnection,
    /// The database ID.
    pub database: String,
}

/// Where a saved query of the file runs (FS-056).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum FileScope {
    /// One connection.
    Connection(FileScopeConnection),
    /// A chosen set of 1 to 20 databases across connections.
    Databases(Vec<FileScopeDatabase>),
    /// Every connection.
    All,
}

/// One saved query of the file.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileQuery {
    /// Its ID, a UUID of version 4.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its folder, the names joined by `/`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// Where it runs.
    pub scope: FileScope,
    /// Its query JSON (docs/formats/query-v1.schema.json), as text.
    pub query: String,
}

impl fmt::Debug for FileQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileQuery").finish_non_exhaustive()
    }
}

/// A saved query of the file whose every part was checked.
#[derive(Clone, PartialEq)]
pub(crate) struct ReadQuery {
    pub(crate) id: RecordId,
    pub(crate) name: String,
    pub(crate) folder: String,
    pub(crate) scope: ReadScope,
    pub(crate) query: Query,
}

impl fmt::Debug for ReadQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadQuery").finish_non_exhaustive()
    }
}

/// Its scope, with the connections as the file has them.
#[derive(Clone, PartialEq)]
pub(crate) enum ReadScope {
    Connection(Place),
    Databases(Vec<(Place, String)>),
    All,
}

/// A connection as the file names it.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Place {
    pub(crate) id: RecordId,
    pub(crate) project: Option<String>,
    pub(crate) destination: Option<FileDestination>,
}

impl ReadScope {
    /// The connections it names.
    pub(crate) fn places(&self) -> Vec<&Place> {
        match self {
            Self::All => Vec::new(),
            Self::Connection(place) => vec![place],
            Self::Databases(all) => all.iter().map(|(place, _)| place).collect(),
        }
    }

    /// The scope to keep, each connection being what `found` gives for it, or as it is in the
    /// file when it gives none: such an entry is unresolved (FS-212).
    pub(crate) fn kept(&self, found: impl Fn(&Place) -> Option<(RecordId, String)>) -> QueryScope {
        match self {
            Self::All => QueryScope::All,
            Self::Connection(place) => {
                QueryScope::Connection(found(place).map_or_else(|| place.id.clone(), |it| it.0))
            }
            Self::Databases(all) => {
                let mut entries: Vec<DatabaseRef> = Vec::with_capacity(all.len());
                for (place, database) in all {
                    let as_it_is = || {
                        let project = place.project.clone().unwrap_or_default();
                        (place.id.clone(), project)
                    };
                    let (connection_id, project_id) = found(place).unwrap_or_else(as_it_is);
                    let entry = DatabaseRef {
                        connection_id,
                        project_id,
                        database_id: database.clone(),
                    };
                    if !entries.contains(&entry) {
                        entries.push(entry);
                    }
                }
                QueryScope::Databases(entries)
            }
        }
    }
}

fn refusal() -> Error {
    Error::new(Category::InvalidInput, FILE_INVALID_SECTION)
        .with_fact(text!("section"), text!("savedQueries"))
}

fn place(file: &FileScopeConnection) -> Option<Place> {
    let id = RecordId::parse(&file.id)?;
    if let Some(project) = &file.project_id {
        DatabaseName::new(project, "(default)")?;
    }
    Some(Place {
        id,
        project: file.project_id.clone(),
        destination: file.destination,
    })
}

impl FileQuery {
    /// The query with every part checked, or the member that cannot be used.
    pub(crate) fn read(&self) -> Result<ReadQuery, StaticText> {
        let id = RecordId::parse(&self.id).ok_or(text!("id"))?;
        let name = query_name(&self.name).map_err(|_| text!("name"))?;
        let folder = new_folder(&self.folder).map_err(|_| text!("folder"))?;
        let scope = match &self.scope {
            FileScope::All => ReadScope::All,
            FileScope::Connection(file) => {
                ReadScope::Connection(place(file).ok_or(text!("scope"))?)
            }
            FileScope::Databases(all) => {
                if all.is_empty() || all.len() > MAX_TARGETS {
                    return Err(text!("scope"));
                }
                let read = all.iter().map(|entry| {
                    check_database_id(&entry.database).ok()?;
                    Some((place(&entry.connection)?, entry.database.clone()))
                });
                ReadScope::Databases(read.collect::<Option<_>>().ok_or(text!("scope"))?)
            }
        };
        let query = read_query(self.query.as_bytes()).map_err(|_| text!("query"))?;
        Ok(ReadQuery {
            id,
            name,
            folder,
            scope,
            query,
        })
    }
}

/// Reads the section: at most [`MAX_QUERIES`] saved queries, each checked as one that is saved
/// here is, none twice.
///
/// # Errors
///
/// [`FILE_INVALID_SECTION`], located by the facts `section`, `item` and `member`, or by `item`
/// and the `problem` `shape` or `duplicate`; or, for the section as a whole, with the `problem`
/// `not_a_list` or `too_many` and its `limit`. The file is never quoted (SEC-128).
pub(crate) fn read_section(value: &Value) -> Result<Vec<ReadQuery>, Error> {
    let Value::Array(items) = value else {
        return Err(refusal().with_fact(text!("problem"), text!("not_a_list")));
    };
    if items.len() > MAX_QUERIES {
        return Err(refusal()
            .with_fact(text!("problem"), text!("too_many"))
            .with_fact(text!("limit"), MAX_QUERIES));
    }
    let mut seen = HashSet::new();
    let mut read = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let at = || refusal().with_fact(text!("item"), index.saturating_add(1));
        let file: FileQuery = crate::params::from_value(item)
            .map_err(|_| at().with_fact(text!("problem"), text!("shape")))?;
        let query = file
            .read()
            .map_err(|member| at().with_fact(text!("member"), member))?;
        if !seen.insert(query.id.clone()) {
            return Err(at().with_fact(text!("problem"), text!("duplicate")));
        }
        read.push(query);
    }
    Ok(read)
}

/// The JSON Schema of the section, with every part written in place.
pub(super) fn schema() -> Value {
    let mut generator = schemars::generate::SchemaSettings::draft2020_12()
        .with(|settings| settings.inline_subschemas = true)
        .into_generator();
    let mut schema = generator.root_schema_for::<FileQuery>().to_value();
    if let Value::Object(object) = &mut schema {
        object.remove("$schema");
        object.remove("title");
    }
    serde_json::json!({
        "description": format!("The saved queries. At most {MAX_QUERIES}."),
        "type": "array",
        "maxItems": MAX_QUERIES,
        "items": schema,
    })
}
