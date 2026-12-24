//! `firestore.query_files.export` and `firestore.query_files.import`: the saved queries as a
//! settings file that holds only the `savedQueries` section (FS-058, LOC-045).
//!
//! **An import** is read and checked whole before anything is changed, and is saved in one batch:
//! all of it or none. Without `apply` it only says what it would do. A saved query whose ID is
//! saved here already is skipped, replaced or added as a copy, as the caller chooses for them:
//! there is no default. A name that its scope has already gets a number.
//!
//! **A connection of a scope** is the one with its ID, or else the only one with its project and
//! destination (SEC-054). With several of those it is none of them until the caller chooses, and
//! an entry without one is kept, unresolved (FS-212).
//!
//! Names, projects and queries are in the results only, never in an error, a fact or a `Debug`
//! form (SEC-091).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use firecraft_i18n::key;
use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_ports::{BoxFuture, Random};
use firecraft_store::queries::{QueryScope, SavedQuery};
use firecraft_store::records::{Method, RecordId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::connections::open;
use super::saved_queries::{
    MAX_NAME_CHARACTERS, MAX_QUERIES, TOO_MANY, in_folder, kept_text, meta, put, saved,
    session_only, some_folder, stored_target,
};
use crate::command::{Command, Context};
use crate::connections::{Book, Held};
use crate::settings::saved_queries::{
    FileDestination, FileQuery, FileScope, FileScopeConnection, FileScopeDatabase, Place, ReadQuery,
};
use crate::settings::{self, MAX_FILE_BYTES};
use crate::spec::CommandMeta;

/// The code of an export that would be larger than a settings file may be; the fact `limit` is
/// that bound in bytes. The queries of one folder may fit.
pub const EXPORT_TOO_LARGE: ErrorCode = error_code!("queries.file_too_large");
/// The code of a settings file without saved queries.
pub const NO_SECTION: ErrorCode = error_code!("queries.file_without_queries");
/// The code of an import that is applied without saying what becomes of the queries whose ID is
/// saved here already; the fact `existing` counts them.
pub const CHOICE_MISSING: ErrorCode = error_code!("queries.import_choice_missing");
/// The code of an import that gives a connection of the file one that it cannot be.
pub const CONNECTION_REFUSED: ErrorCode = error_code!("queries.import_connection_refused");

/// The most saved queries that an import lists; it counts all of them.
pub const MAX_LISTED: usize = 200;

const fn destination(held: &Held) -> FileDestination {
    match held.record.method {
        Method::Emulator => FileDestination::Emulator,
        _ => FileDestination::Project,
    }
}

// ----- firestore.query_files.export ------------------------------------------------------------

/// `firestore.query_files.export`: which saved queries the file holds.
#[derive(Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportParams {
    /// Only those in this folder, or in one within it; every one when not given.
    #[serde(default)]
    pub folder: Option<String>,
}

impl fmt::Debug for ExportParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportParams").finish_non_exhaustive()
    }
}

/// What `firestore.query_files.export` returns.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ExportOutput {
    /// The file's contents, in UTF-8. The caller writes it where the user chose.
    pub contents: String,
    /// How many saved queries it holds.
    pub queries: usize,
    /// How many are not in it because this build cannot read them.
    pub left_out: usize,
}

impl fmt::Debug for ExportOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportOutput")
            .field("queries", &self.queries)
            .field("left_out", &self.left_out)
            .finish_non_exhaustive()
    }
}

/// `firestore.query_files.export` (FS-058).
#[derive(Clone, Copy, Debug, Default)]
pub struct Export;

/// `saved` as the file has it.
fn as_file(book: &Book, saved: SavedQuery) -> FileQuery {
    let connection = |id: &RecordId, project: Option<&str>| {
        let held = book.get(id);
        let project = project.filter(|project| !project.is_empty());
        let project = project.or_else(|| held.map(|held| held.record.project_id.as_str()));
        FileScopeConnection {
            id: id.as_str().to_owned(),
            project_id: project.map(str::to_owned),
            destination: held.map(destination),
        }
    };
    FileQuery {
        id: saved.id.as_str().to_owned(),
        name: saved.name,
        folder: saved.folder,
        scope: match &saved.scope {
            QueryScope::All => FileScope::All,
            QueryScope::Connection(id) => FileScope::Connection(connection(id, None)),
            QueryScope::Databases(all) => FileScope::Databases(
                all.iter()
                    .map(|entry| FileScopeDatabase {
                        connection: connection(&entry.connection_id, Some(&entry.project_id)),
                        database: entry.database_id.clone(),
                    })
                    .collect(),
            ),
        },
        query: saved.query,
    }
}

impl Command for Export {
    type Params = ExportParams;
    type Output = ExportOutput;

    const META: CommandMeta = meta(
        text!("firestore.query_files.export"),
        key!("Export the saved queries"),
        key!("Gives the saved queries as a settings file that holds nothing else."),
    );

    fn run<'a>(
        &'a self,
        params: ExportParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ExportOutput, Error>> {
        Box::pin(async move {
            let folder = params.folder.as_deref().map(some_folder).transpose()?;
            let mut slot = open(&context).await?;
            let all = saved(&context, &mut slot).await?;
            // Which folder one is in that cannot be read is not known.
            let unreadable = match &folder {
                Some(_) => 0,
                None => usize::try_from(all.unreadable).unwrap_or(usize::MAX),
            };
            let mut all = match &folder {
                Some(folder) => in_folder(all, folder)?,
                None => all.queries,
            };
            all.sort_by(|a, b| (&a.folder, &a.name, &a.id).cmp(&(&b.folder, &b.name, &b.id)));
            let (_, _, book) = slot.connections()?;
            let found = all.len();
            let queries: Vec<FileQuery> = all
                .into_iter()
                .map(|query| as_file(book, query))
                // A reader refuses a file with one that it cannot read, so none is written.
                .filter(|query| query.read().is_ok())
                .collect();
            let contents = settings::export_saved_queries(&queries);
            if contents.len() > MAX_FILE_BYTES {
                return Err(Error::new(Category::InvalidInput, EXPORT_TOO_LARGE)
                    .with_fact(text!("limit"), MAX_FILE_BYTES));
            }
            Ok(ExportOutput {
                contents,
                queries: queries.len(),
                left_out: found
                    .saturating_sub(queries.len())
                    .saturating_add(unreadable),
            })
        })
    }
}

// ----- firestore.query_files.import ------------------------------------------------------------

/// What becomes of the queries of the file whose ID is saved here already.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Existing {
    /// The saved ones stay as they are.
    Skip,
    /// Those of the file take their place.
    Replace,
    /// Those of the file are added beside them.
    Copy,
}

/// The connection that one of the file is.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectionChoice {
    /// The ID the file gives.
    pub from: String,
    /// The ID of one of the `candidates` that the import names for it.
    pub to: String,
}

/// `firestore.query_files.import`: brings in the saved queries of a settings file.
#[derive(Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    /// The file's contents. Reading the file is the caller's.
    pub contents: String,
    /// Saves what the file holds; without it, the result says what that would do.
    #[serde(default)]
    pub apply: bool,
    /// What becomes of the queries whose ID is saved here already: `skip`, `replace` or `copy`.
    /// Needed to apply a file that holds one.
    #[serde(default)]
    pub existing: Option<Existing>,
    /// The connections the user chose where several could be meant.
    #[serde(default)]
    pub connections: Vec<ConnectionChoice>,
}

impl fmt::Debug for ImportParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportParams")
            .field("bytes", &self.contents.len())
            .field("apply", &self.apply)
            .field("existing", &self.existing)
            .finish_non_exhaustive()
    }
}

/// One saved query of the file.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImportedQuery {
    /// Its name in the file.
    pub name: String,
    /// Its folder.
    pub folder: String,
    /// The name of the saved query that has its ID.
    pub saved_as: Option<String>,
    /// How many entries of its scope have no connection here (FS-212).
    pub unresolved: usize,
}

/// A connection that could be meant.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Candidate {
    /// Its ID.
    pub id: String,
    /// Its name.
    pub name: String,
}

/// A connection of the file that could be several of those saved here.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Ambiguous {
    /// The ID the file gives.
    pub from: String,
    /// Its project.
    pub project: String,
    /// It is an emulator's.
    pub emulator: bool,
    /// How many entries of scopes name it.
    pub entries: usize,
    /// Those it could be.
    pub candidates: Vec<Candidate>,
    /// The one that was chosen.
    pub chosen: Option<String>,
}

/// What `firestore.query_files.import` returns.
#[derive(Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImportOutput {
    /// The saved queries of the file in its order, at most 200 of them.
    pub queries: Vec<ImportedQuery>,
    /// How many the file holds.
    pub total: usize,
    /// How many of them have an ID that is saved here already.
    pub existing: usize,
    /// How many entries of scopes are kept without a connection, those that are `ambiguous` and
    /// not chosen among them.
    pub unresolved: usize,
    /// The connections of the file that could be several of those saved here.
    pub ambiguous: Vec<Ambiguous>,
    /// The other sections of the file, which are not brought in.
    pub skipped_sections: Vec<&'static str>,
    /// How many members of the file this build does not know.
    pub unknown_sections: usize,
    /// It was applied: the counts below are of what was done, and of what would be otherwise.
    pub applied: bool,
    /// How many are added under the ID they have.
    pub added: usize,
    /// How many are added beside the saved one of their ID.
    pub copied: usize,
    /// How many saved ones are replaced.
    pub replaced: usize,
    /// How many are left out.
    pub skipped: usize,
    /// How many get a number, since their scope has their name already.
    pub renamed: usize,
    /// They are kept for the session only (SEC-079).
    pub session_only: bool,
}

impl fmt::Debug for ImportOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportOutput")
            .field("total", &self.total)
            .field("existing", &self.existing)
            .field("applied", &self.applied)
            .finish_non_exhaustive()
    }
}

/// `firestore.query_files.import` (FS-058).
#[derive(Clone, Copy, Debug, Default)]
pub struct Import;

/// What the connections of the file are here.
struct Matches<'a> {
    found: BTreeMap<&'a Place, &'a Held>,
    ambiguous: Vec<Ambiguous>,
}

impl<'a> Matches<'a> {
    /// Finds each connection that `queries` name in `book`, with what the user chose.
    fn of(
        book: &'a Book,
        queries: &'a [ReadQuery],
        choices: &[ConnectionChoice],
    ) -> Result<Self, Error> {
        let mut entries: BTreeMap<&Place, usize> = BTreeMap::new();
        for place in queries.iter().flat_map(|query| query.scope.places()) {
            let count = entries.entry(place).or_default();
            *count = count.saturating_add(1);
        }
        let mut choices: BTreeMap<&str, &str> = choices
            .iter()
            .map(|choice| (choice.from.as_str(), choice.to.as_str()))
            .collect();
        let mut taken = BTreeSet::new();
        let mut matches = Self {
            found: BTreeMap::new(),
            ambiguous: Vec::new(),
        };
        for (place, entries) in entries {
            if let Some(held) = book.get(&place.id) {
                matches.found.insert(place, held);
                continue;
            }
            let (Some(project), Some(goes)) = (&place.project, place.destination) else {
                continue;
            };
            let near: Vec<&Held> = book
                .entries
                .values()
                .filter(|held| held.record.project_id == *project && destination(held) == goes)
                .collect();
            match near.as_slice() {
                [] => {}
                [only] => {
                    matches.found.insert(place, only);
                }
                several => {
                    let chosen = choices.get(place.id.as_str()).copied();
                    let held = chosen.map(|chosen| {
                        let mut several = several.iter();
                        several.find(|held| held.record.id.as_str() == chosen)
                    });
                    if let Some(held) = held {
                        let refused = || Error::new(Category::InvalidInput, CONNECTION_REFUSED);
                        matches.found.insert(place, held.ok_or_else(refused)?);
                        taken.insert(place.id.as_str());
                    }
                    matches.ambiguous.push(Ambiguous {
                        from: place.id.as_str().to_owned(),
                        project: project.clone(),
                        emulator: goes == FileDestination::Emulator,
                        entries,
                        candidates: several
                            .iter()
                            .map(|held| Candidate {
                                id: held.record.id.as_str().to_owned(),
                                name: held.record.name.clone(),
                            })
                            .collect(),
                        chosen: chosen.map(str::to_owned),
                    });
                }
            }
        }
        // A choice for what is not asked was made for another state of what is saved here.
        choices.retain(|from, _| !taken.contains(from));
        if choices.is_empty() {
            Ok(matches)
        } else {
            Err(Error::new(Category::InvalidInput, CONNECTION_REFUSED))
        }
    }

    fn unresolved(&self, query: &ReadQuery) -> usize {
        let places = query.scope.places().into_iter();
        places.filter(|it| !self.found.contains_key(it)).count()
    }

    /// The scope of `query` with the connections of this device.
    fn scope(&self, query: &ReadQuery) -> QueryScope {
        query.scope.kept(|place| {
            let record = &self.found.get(place)?.record;
            // One found by its ID says the project it was for, so that a connection that is
            // another project's now is not taken for it (FS-212).
            let project = match &place.project {
                Some(project) if record.id == place.id => project.clone(),
                _ => record.project_id.clone(),
            };
            Some((record.id.clone(), project))
        })
    }
}

/// What makes a name one of its scope, as `same_scope` compares them (FS-056).
fn scope_key(scope: &QueryScope) -> String {
    match scope {
        QueryScope::All => String::from("all"),
        QueryScope::Connection(id) => format!("on {}", id.as_str()),
        QueryScope::Databases(all) => {
            let all: BTreeSet<String> = all
                .iter()
                .map(|entry| format!("{} {}", entry.connection_id.as_str(), entry.database_id))
                .collect();
            all.into_iter().collect::<Vec<_>>().join(",")
        }
    }
}

/// The names that are taken, by their scope.
#[derive(Default)]
struct Names {
    taken: HashSet<(String, String)>,
    /// The last number that was given for a name.
    numbers: HashMap<(String, String), usize>,
}

impl Names {
    /// `name`, with a number when it is taken in `scope`.
    fn free(&mut self, scope: String, name: String) -> String {
        if self.taken.insert((scope.clone(), name.clone())) {
            return name;
        }
        let mut number = *self
            .numbers
            .get(&(scope.clone(), name.clone()))
            .unwrap_or(&1);
        loop {
            number = number.saturating_add(1);
            let end = format!(" ({number})");
            let room = MAX_NAME_CHARACTERS.saturating_sub(end.chars().count());
            let base: String = name.chars().take(room).collect();
            let numbered = format!("{}{end}", base.trim_end());
            if self.taken.insert((scope.clone(), numbered.clone())) {
                self.numbers.insert((scope, name), number);
                return numbered;
            }
        }
    }
}

/// An ID that neither a saved query nor one of the file has.
fn new_id(random: &dyn Random, ids: &mut HashSet<RecordId>) -> Result<RecordId, Error> {
    loop {
        let id = RecordId::new(random)?;
        if ids.insert(id.clone()) {
            return Ok(id);
        }
    }
}

impl Command for Import {
    type Params = ImportParams;
    type Output = ImportOutput;

    const META: CommandMeta = meta(
        text!("firestore.query_files.import"),
        key!("Import saved queries"),
        key!("Brings in the saved queries of a settings file, or says what that would do."),
    );

    fn run<'a>(
        &'a self,
        params: ImportParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ImportOutput, Error>> {
        Box::pin(async move {
            let file = settings::read_saved_queries(&params.contents)?;
            let queries = file
                .queries
                .ok_or_else(|| Error::new(Category::InvalidInput, NO_SECTION))?;
            let mut slot = open(&context).await?;
            let held = saved(&context, &mut slot).await?;
            let (_, _, book) = slot.connections()?;
            let matches = Matches::of(book, &queries, &params.connections)?;
            let by_id: HashMap<&RecordId, &SavedQuery> = held
                .queries
                .iter()
                .map(|query| (&query.id, query))
                .collect();
            let existing = queries
                .iter()
                .filter(|query| by_id.contains_key(&query.id))
                .count();
            if params.apply && existing > 0 && params.existing.is_none() {
                return Err(Error::new(Category::InvalidInput, CHOICE_MISSING)
                    .with_fact(text!("existing"), existing));
            }
            let mut output = ImportOutput {
                total: queries.len(),
                existing,
                unresolved: queries.iter().map(|query| matches.unresolved(query)).sum(),
                skipped_sections: file.skipped,
                unknown_sections: file.unknown_sections,
                applied: params.apply,
                session_only: session_only(&context),
                ..ImportOutput::default()
            };
            let listed = queries.iter().take(MAX_LISTED);
            output.queries = listed
                .map(|query| ImportedQuery {
                    name: query.name.clone(),
                    folder: query.folder.clone(),
                    saved_as: by_id.get(&query.id).map(|saved| saved.name.clone()),
                    unresolved: matches.unresolved(query),
                })
                .collect();

            let replaces = params.existing == Some(Existing::Replace);
            let of_file: HashSet<&RecordId> = queries.iter().map(|query| &query.id).collect();
            let mut names = Names::default();
            for query in &held.queries {
                if !(replaces && of_file.contains(&query.id)) {
                    let name = query.name.clone();
                    names.taken.insert((scope_key(&query.scope), name));
                }
            }
            let mut ids: HashSet<RecordId> = held.queries.iter().map(|it| it.id.clone()).collect();
            ids.extend(queries.iter().map(|query| query.id.clone()));
            let random = context.local().random()?;
            let mut puts = Vec::with_capacity(queries.len());
            for query in &queries {
                let is_saved = by_id.contains_key(&query.id);
                let (id, count) = match (is_saved, params.existing) {
                    // One that is saved and cannot be read may have the ID: it is never written
                    // over unseen (LOC-015).
                    (false, _) if held.unreadable > 0 => {
                        (new_id(&*random, &mut ids)?, &mut output.added)
                    }
                    (false, _) => (query.id.clone(), &mut output.added),
                    (true, Some(Existing::Replace)) => (query.id.clone(), &mut output.replaced),
                    (true, Some(Existing::Copy)) => {
                        (new_id(&*random, &mut ids)?, &mut output.copied)
                    }
                    (true, Some(Existing::Skip) | None) => {
                        output.skipped = output.skipped.saturating_add(1);
                        continue;
                    }
                };
                *count = count.saturating_add(1);
                let scope = matches.scope(query);
                let name = names.free(scope_key(&scope), query.name.clone());
                if name != query.name {
                    output.renamed = output.renamed.saturating_add(1);
                }
                puts.push(SavedQuery {
                    id,
                    name,
                    folder: query.folder.clone(),
                    scope,
                    target: stored_target(&query.query),
                    query: kept_text(&query.query)?,
                });
            }
            let kept = held
                .queries
                .len()
                .saturating_add(usize::try_from(held.unreadable).unwrap_or(usize::MAX))
                .saturating_add(output.added)
                .saturating_add(output.copied);
            if kept > MAX_QUERIES {
                return Err(Error::new(Category::InvalidInput, TOO_MANY)
                    .with_fact(text!("limit"), MAX_QUERIES));
            }
            output.ambiguous = matches.ambiguous;
            if params.apply && !puts.is_empty() {
                put(&context, &mut slot, puts).await?;
            }
            Ok(output)
        })
    }
}
