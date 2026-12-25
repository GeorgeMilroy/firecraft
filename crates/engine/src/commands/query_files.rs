//! `firestore.query_files.export` and `firestore.query_files.import`: the saved queries as a
//! settings file that holds only the `savedQueries` section (FS-058, LOC-045).
//!
//! **An import** is read and checked whole before anything is changed, and is saved in one batch:
//! all of it or none. Without `apply` it only says what it would do. A saved query whose ID is
//! saved here already is skipped, replaced or added as a copy, as the caller chooses for each or
//! for all of them: there is no default. A name that its scope has already gets a number. The
//! same plan is made for the saved queries of a whole settings file (`settings.import`).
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
use firecraft_store::records::{ConnectionRecord, Method, RecordId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::connections::open;
use super::saved_queries::{
    DATABASE_DIFFERS, KeepDatabase, MAX_NAME_CHARACTERS, MAX_QUERIES, NOT_FOUND, TOO_MANY,
    in_folder, kept_text, meta, put, saved, session_only, settle, some_folder, stored_target,
};
use crate::command::{Command, Context};
use crate::connections::Book;
use crate::local::queries::Saved;
use crate::settings::saved_queries::{
    FileDestination, FileQuery, FileScope, FileScopeConnection, FileScopeDatabase, Place,
    ReadQuery, ReadScope,
};
use crate::settings::{self, MAX_FILE_BYTES};
use crate::spec::CommandMeta;

/// The code of an export that would be larger than a settings file may be; the fact `limit` is
/// that bound in bytes. The queries of one folder may fit.
pub const EXPORT_TOO_LARGE: ErrorCode = error_code!("queries.file_too_large");
/// The code of an export that names both a folder and one query.
pub const EXPORT_REFUSED: ErrorCode = error_code!("queries.export_refused");
/// The code of a settings file without saved queries.
pub const NO_SECTION: ErrorCode = error_code!("queries.file_without_queries");
/// The code of an import that is applied without saying what becomes of the queries whose ID is
/// saved here already; the fact `existing` counts them.
pub const CHOICE_MISSING: ErrorCode = error_code!("queries.import_choice_missing");
/// The code of an import with two choices for one query, or with one for a query that is not in
/// the file or not saved here.
pub const CHOICE_REFUSED: ErrorCode = error_code!("queries.import_choice_refused");
/// The code of an import that gives a connection of the file one that it cannot be.
pub const CONNECTION_REFUSED: ErrorCode = error_code!("queries.import_connection_refused");

const fn destination(record: &ConnectionRecord) -> FileDestination {
    match record.method {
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
    /// Only the one with this ID; not together with a folder.
    #[serde(default)]
    pub query: Option<String>,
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
            destination: held.map(|held| destination(&held.record)),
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

/// `all` as a file has them, by folder and name, and how many are not in it: a reader refuses a
/// file with one that it cannot read, so none is written.
pub(crate) fn for_file(book: &Book, mut all: Vec<SavedQuery>) -> (Vec<FileQuery>, usize) {
    all.sort_by(|a, b| (&a.folder, &a.name, &a.id).cmp(&(&b.folder, &b.name, &b.id)));
    let found = all.len();
    let queries: Vec<FileQuery> = all
        .into_iter()
        .map(|query| as_file(book, query))
        .filter(|query| query.read().is_ok())
        .collect();
    let left_out = found.saturating_sub(queries.len());
    (queries, left_out)
}

/// `contents`, when a reader takes a file of that size.
pub(crate) fn within_bound(contents: String) -> Result<String, Error> {
    if contents.len() > MAX_FILE_BYTES {
        return Err(Error::new(Category::InvalidInput, EXPORT_TOO_LARGE)
            .with_fact(text!("limit"), MAX_FILE_BYTES));
    }
    Ok(contents)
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
            let one = params.query.as_deref();
            if folder.is_some() && one.is_some() {
                return Err(Error::new(Category::InvalidInput, EXPORT_REFUSED));
            }
            let mut slot = open(&context).await?;
            let all = saved(&context, &mut slot).await?;
            // Which folder one is in that cannot be read is not known.
            let unreadable = if folder.is_some() || one.is_some() {
                0
            } else {
                usize::try_from(all.unreadable).unwrap_or(usize::MAX)
            };
            let all = match (&folder, one) {
                (Some(folder), _) => in_folder(all, folder)?,
                (None, Some(id)) => {
                    let mut queries = all.queries.into_iter();
                    let found = queries.find(|query| query.id.as_str() == id);
                    vec![found.ok_or_else(|| Error::new(Category::NotFound, NOT_FOUND))?]
                }
                (None, None) => all.queries,
            };
            let (_, _, book) = slot.connections()?;
            let (queries, left_out) = for_file(book, all);
            let contents = within_bound(settings::file_of(None, None, Some(&queries)))?;
            Ok(ExportOutput {
                contents,
                queries: queries.len(),
                left_out: left_out.saturating_add(unreadable),
            })
        })
    }
}

// ----- firestore.query_files.import ------------------------------------------------------------

/// What becomes of a query of the file whose ID is saved here already.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Existing {
    /// The saved one stays as it is.
    Skip,
    /// That of the file takes its place.
    Replace,
    /// That of the file is added beside it.
    Copy,
}

/// What becomes of one query of the file whose ID is saved here already.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryChoice {
    /// Its ID.
    pub id: String,
    /// What becomes of it.
    pub choice: Existing,
}

/// The connection that one of the file is. A file can name one ID with several projects or
/// destinations, which are connections of their own: `project` and `emulator` tell them apart, as
/// `ambiguous` gives them. Without them the choice is for the first with that ID that it can be.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectionChoice {
    /// The ID the file gives.
    pub from: String,
    /// Its project in the file.
    #[serde(default)]
    pub project: Option<String>,
    /// Whether it is an emulator's in the file.
    #[serde(default)]
    pub emulator: Option<bool>,
    /// The ID of one of the `candidates` that the import names for it.
    pub to: String,
}

/// What the user chose for the saved queries of a file.
#[derive(Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryChoices {
    /// What becomes of the queries whose ID is saved here already and that have no choice of
    /// their own: `skip`, `replace` or `copy`.
    #[serde(default)]
    pub existing: Option<Existing>,
    /// What becomes of single ones of them. Each that is saved here already needs a choice, its
    /// own or `existing`, before the file is applied.
    #[serde(default)]
    pub choices: Vec<QueryChoice>,
    /// The connections the user chose where several could be meant.
    #[serde(default)]
    pub connections: Vec<ConnectionChoice>,
    /// Which database is kept for the queries that are saved for one database while their own
    /// text names another. Needed to apply a file that brings in one.
    #[serde(default)]
    pub keep_database: Option<KeepDatabase>,
}

impl fmt::Debug for QueryChoices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueryChoices")
            .field("existing", &self.existing)
            .field("choices", &self.choices.len())
            .field("connections", &self.connections.len())
            .field("keep_database", &self.keep_database)
            .finish()
    }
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
    /// What the user chose for them.
    #[serde(default)]
    pub queries: QueryChoices,
}

impl fmt::Debug for ImportParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportParams")
            .field("bytes", &self.contents.len())
            .field("apply", &self.apply)
            .field("queries", &self.queries)
            .finish()
    }
}

/// The databases of a query that is saved for one while its text names another.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TwoDatabases {
    /// The one it is saved for.
    pub scope: String,
    /// The one its text names.
    pub query: String,
}

/// One saved query of the file.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImportedQuery {
    /// Its ID in the file.
    pub id: String,
    /// Its name in the file.
    pub name: String,
    /// Its folder.
    pub folder: String,
    /// The name of the saved query that has its ID.
    pub saved_as: Option<String>,
    /// What becomes of it when its ID is saved here already, as far as that is chosen.
    pub chosen: Option<Existing>,
    /// The name it gets, when its scope has its own already.
    pub new_name: Option<String>,
    /// How many entries of its scope have no connection here (FS-212).
    pub unresolved: usize,
    /// It is saved for one connection, which is another project's here than in the file.
    pub other_project: bool,
    /// How many of the databases it is saved for are of a connection that is another project's
    /// here than in the file: it does not run on them (FS-212).
    pub project_changed: usize,
    /// The databases of one that is saved for one of them while its text names the other.
    pub databases: Option<TwoDatabases>,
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

/// What an import does, or would do, with the saved queries of a file.
#[derive(Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct QueriesImport {
    /// The saved queries of the file, in its order.
    pub queries: Vec<ImportedQuery>,
    /// How many the file holds.
    pub total: usize,
    /// How many of them have an ID that is saved here already.
    pub existing: usize,
    /// How many of those have no choice yet.
    pub unchosen: usize,
    /// How many of those brought in are saved for one database while their text names another.
    pub differing: usize,
    /// How many entries of scopes are kept without a connection, those that are `ambiguous` and
    /// not chosen among them.
    pub unresolved: usize,
    /// How many databases of scopes are of a connection that is another project's here than in
    /// the file: they are kept, and no query runs on them (FS-212).
    pub project_changed: usize,
    /// The connections of the file that could be several of those saved here.
    pub ambiguous: Vec<Ambiguous>,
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

impl fmt::Debug for QueriesImport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueriesImport")
            .field("total", &self.total)
            .field("existing", &self.existing)
            .finish_non_exhaustive()
    }
}

/// What `firestore.query_files.import` returns.
#[derive(Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImportOutput {
    /// What becomes of the saved queries of the file.
    pub queries: QueriesImport,
    /// The other sections of the file, which are not brought in.
    pub skipped_sections: Vec<&'static str>,
    /// How many members of the file this build does not know.
    pub unknown_sections: usize,
    /// It was applied: the counts are of what was done, and of what would be otherwise.
    pub applied: bool,
}

impl fmt::Debug for ImportOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportOutput")
            .field("queries", &self.queries)
            .field("applied", &self.applied)
            .finish_non_exhaustive()
    }
}

/// `firestore.query_files.import` (FS-058).
#[derive(Clone, Copy, Debug, Default)]
pub struct Import;

/// The connections that a scope of the file can be of, by ID.
pub(crate) type Known<'a> = BTreeMap<&'a RecordId, &'a ConnectionRecord>;

/// The connections saved here.
pub(crate) fn known(book: &Book) -> Known<'_> {
    let all = book.entries.values();
    all.map(|held| (&held.record.id, &held.record)).collect()
}

/// What the connections of the file are here.
struct Matches<'a> {
    found: BTreeMap<&'a Place, &'a ConnectionRecord>,
    ambiguous: Vec<Ambiguous>,
}

impl<'a> Matches<'a> {
    /// Finds each connection that `queries` name in `known`, with what the user chose. A choice
    /// for what is not asked is refused when it is `applied`: it was made for another state of
    /// what is saved here.
    fn of(
        known: &Known<'a>,
        queries: &'a [ReadQuery],
        choices: &[ConnectionChoice],
        applied: bool,
    ) -> Result<Self, Error> {
        let refused = || Error::new(Category::InvalidInput, CONNECTION_REFUSED);
        let mut entries: BTreeMap<&Place, usize> = BTreeMap::new();
        for place in queries.iter().flat_map(|query| query.scope.places()) {
            let count = entries.entry(place).or_default();
            *count = count.saturating_add(1);
        }
        let mut choices: Vec<&ConnectionChoice> = choices.iter().collect();
        let mut matches = Self {
            found: BTreeMap::new(),
            ambiguous: Vec::new(),
        };
        for (place, entries) in entries {
            if let Some(record) = known.get(&place.id) {
                matches.found.insert(place, record);
                continue;
            }
            let (Some(project), Some(goes)) = (&place.project, place.destination) else {
                continue;
            };
            let near: Vec<&ConnectionRecord> = known
                .values()
                .copied()
                .filter(|record| record.project_id == *project && destination(record) == goes)
                .collect();
            match near.as_slice() {
                [] => {}
                [only] => {
                    matches.found.insert(place, only);
                }
                several => {
                    let emulator = goes == FileDestination::Emulator;
                    let is_for = |choice: &ConnectionChoice| {
                        choice.from == place.id.as_str()
                            && choice.project.as_ref().is_none_or(|it| it == project)
                            && choice.emulator.is_none_or(|it| it == emulator)
                    };
                    let chosen = choices.iter().enumerate().find_map(|(at, choice)| {
                        let mut several = several.iter().filter(|_| is_for(choice));
                        let record = several.find(|record| record.id.as_str() == choice.to)?;
                        Some((at, record))
                    });
                    let record = chosen.map(|(at, record)| {
                        choices.remove(at);
                        matches.found.insert(place, record);
                        record
                    });
                    matches.ambiguous.push(Ambiguous {
                        from: place.id.as_str().to_owned(),
                        project: project.clone(),
                        emulator,
                        entries,
                        candidates: several
                            .iter()
                            .map(|record| Candidate {
                                id: record.id.as_str().to_owned(),
                                name: record.name.clone(),
                            })
                            .collect(),
                        chosen: record.map(|record| record.id.as_str().to_owned()),
                    });
                }
            }
        }
        // One that is left was for no connection of the file, or gave it what it cannot be.
        if choices.is_empty() || !applied {
            Ok(matches)
        } else {
            Err(refused())
        }
    }

    fn unresolved(&self, query: &ReadQuery) -> usize {
        let places = query.scope.places().into_iter();
        places.filter(|it| !self.found.contains_key(it)).count()
    }

    /// Whether `query` is for one connection that is another project's here: it follows its
    /// connection, which keeps no project of its own (FS-056).
    fn other_project(&self, query: &ReadQuery) -> bool {
        let ReadScope::Connection(place) = &query.scope else {
            return false;
        };
        let found = self.found.get(place);
        found.is_some_and(|record| {
            let project = place.project.as_ref();
            project.is_some_and(|project| *project != record.project_id)
        })
    }

    /// How many databases of `query` are of a connection that is another project's here.
    fn project_changed(&self, query: &ReadQuery) -> usize {
        let ReadScope::Databases(_) = &query.scope else {
            return 0;
        };
        let changed = |place: &&Place| {
            let here = self
                .found
                .get(*place)
                .filter(|record| record.id == place.id);
            let project = place.project.as_ref();
            here.zip(project)
                .is_some_and(|(record, project)| *project != record.project_id)
        };
        query.scope.places().into_iter().filter(changed).count()
    }

    /// The scope of `query` with the connections of this device.
    fn scope(&self, query: &ReadQuery) -> QueryScope {
        query.scope.kept(|place| {
            let record = self.found.get(place)?;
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

/// What the user chose for each query of the file that is saved here already.
fn chosen<'a>(
    choices: &QueryChoices,
    queries: &'a [ReadQuery],
    by_id: &HashMap<&RecordId, &SavedQuery>,
    applied: bool,
) -> Result<HashMap<&'a RecordId, Existing>, Error> {
    let mut own: HashMap<&str, Existing> = HashMap::with_capacity(choices.choices.len());
    for one in &choices.choices {
        if own.insert(one.id.as_str(), one.choice).is_some() {
            return Err(Error::new(Category::InvalidInput, CHOICE_REFUSED));
        }
    }
    let mut all = HashMap::new();
    let existing = queries.iter().filter(|query| by_id.contains_key(&query.id));
    for query in existing {
        if let Some(choice) = own.remove(query.id.as_str()).or(choices.existing) {
            all.insert(&query.id, choice);
        }
    }
    // As for a connection, one that is not asked for was made for another state.
    if applied && !own.is_empty() {
        return Err(Error::new(Category::InvalidInput, CHOICE_REFUSED));
    }
    Ok(all)
}

/// What bringing in `queries` does with what is saved here, `held`, where the connections are
/// `known`, and what is to be saved for it. With `applied`, everything that waits for a choice
/// has one, or it is refused.
///
/// # Errors
///
/// [`CHOICE_MISSING`], [`CHOICE_REFUSED`], [`CONNECTION_REFUSED`], [`DATABASE_DIFFERS`] and
/// `queries.too_many`; the error of the random numbers.
pub(crate) fn plan(
    context: &Context,
    known: &Known<'_>,
    held: &Saved,
    queries: &[ReadQuery],
    choices: &QueryChoices,
    applied: bool,
) -> Result<(QueriesImport, Vec<SavedQuery>), Error> {
    let matches = Matches::of(known, queries, &choices.connections, applied)?;
    let by_id: HashMap<&RecordId, &SavedQuery> = held
        .queries
        .iter()
        .map(|query| (&query.id, query))
        .collect();
    let chosen = chosen(choices, queries, &by_id, applied)?;
    let existing = queries.iter().filter(|query| by_id.contains_key(&query.id));
    let existing = existing.count();
    let unchosen = existing.saturating_sub(chosen.len());
    if applied && unchosen > 0 {
        return Err(Error::new(Category::InvalidInput, CHOICE_MISSING)
            .with_fact(text!("existing"), unchosen));
    }
    let mut output = QueriesImport {
        queries: Vec::with_capacity(queries.len()),
        total: queries.len(),
        existing,
        unchosen,
        unresolved: queries.iter().map(|query| matches.unresolved(query)).sum(),
        project_changed: queries.iter().map(|it| matches.project_changed(it)).sum(),
        session_only: session_only(context),
        ..QueriesImport::default()
    };
    let mut names = Names::default();
    for query in &held.queries {
        if chosen.get(&query.id) != Some(&Existing::Replace) {
            let name = query.name.clone();
            names.taken.insert((scope_key(&query.scope), name));
        }
    }
    let mut ids: HashSet<RecordId> = held.queries.iter().map(|it| it.id.clone()).collect();
    ids.extend(queries.iter().map(|query| query.id.clone()));
    let random = context.local().random()?;
    let mut puts = Vec::with_capacity(queries.len());
    for query in queries {
        let saved = by_id.get(&query.id);
        let choice = chosen.get(&query.id).copied();
        let mut shown = ImportedQuery {
            id: query.id.as_str().to_owned(),
            name: query.name.clone(),
            folder: query.folder.clone(),
            saved_as: saved.map(|saved| saved.name.clone()),
            chosen: choice,
            new_name: None,
            unresolved: matches.unresolved(query),
            other_project: matches.other_project(query),
            project_changed: matches.project_changed(query),
            databases: None,
        };
        let (id, count) = match (saved.is_some(), choice) {
            // One that is saved and cannot be read may have the ID: it is never written over
            // unseen (LOC-015).
            (false, _) if held.unreadable > 0 => (new_id(&*random, &mut ids)?, &mut output.added),
            (false, _) => (query.id.clone(), &mut output.added),
            (true, Some(Existing::Replace)) => (query.id.clone(), &mut output.replaced),
            (true, Some(Existing::Copy)) => (new_id(&*random, &mut ids)?, &mut output.copied),
            (true, Some(Existing::Skip) | None) => {
                output.skipped = output.skipped.saturating_add(1);
                output.queries.push(shown);
                continue;
            }
        };
        *count = count.saturating_add(1);
        let mut scope = matches.scope(query);
        let mut kept = query.query.clone();
        // The two that it says are listed whether or not one of them was chosen.
        if let Some(two) = settle(&mut scope.clone(), &mut kept.clone(), None) {
            shown.databases = Some(TwoDatabases {
                scope: two.scope,
                query: two.query,
            });
            output.differing = output.differing.saturating_add(1);
            if settle(&mut scope, &mut kept, choices.keep_database).is_some() && applied {
                return Err(Error::new(Category::InvalidInput, DATABASE_DIFFERS));
            }
        }
        let name = names.free(scope_key(&scope), query.name.clone());
        if name != query.name {
            output.renamed = output.renamed.saturating_add(1);
            shown.new_name = Some(name.clone());
        }
        output.queries.push(shown);
        puts.push(SavedQuery {
            id,
            name,
            folder: query.folder.clone(),
            scope,
            target: stored_target(&kept),
            query: kept_text(&kept)?,
        });
    }
    let after = held
        .queries
        .len()
        .saturating_add(usize::try_from(held.unreadable).unwrap_or(usize::MAX))
        .saturating_add(output.added)
        .saturating_add(output.copied);
    if after > MAX_QUERIES {
        return Err(
            Error::new(Category::InvalidInput, TOO_MANY).with_fact(text!("limit"), MAX_QUERIES)
        );
    }
    output.ambiguous = matches.ambiguous;
    Ok((output, puts))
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
            let (output, puts) = plan(
                &context,
                &known(book),
                &held,
                &queries,
                &params.queries,
                params.apply,
            )?;
            if params.apply && !puts.is_empty() {
                put(&context, &mut slot, puts).await?;
            }
            Ok(ImportOutput {
                queries: output,
                skipped_sections: file.skipped,
                unknown_sections: file.unknown_sections,
                applied: params.apply,
            })
        })
    }
}
