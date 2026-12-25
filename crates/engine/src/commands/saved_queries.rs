//! The saved queries (spec 007, section 9; FS-056, FS-057, FS-210, FS-212, FS-214, FS-303):
//! `firestore.queries.list`, `.get`, `.save`, `.duplicate`, `.delete`, `.export`, `.import`,
//! `.run`, and `firestore.query_folders.move` and `.delete`.
//!
//! **A saved query** has a name, unique among the saved queries of its scope, a folder, a scope and
//! the query JSON of FS-303, whose target it is found by. The query is always read by the model's
//! reader and kept as the model writes it. A folder is a name on a saved query and nothing of its
//! own: names joined by `/`, gone with its last query.
//!
//! **The database.** A query's own `database` (FS-303) and its scope may name two databases. Every
//! answer that shows, saves or runs a saved query says where it runs ([`DatabaseUse`]) and which
//! database its text names in vain. Where the scope is one database and the text names another,
//! a save, an import and a run are refused ([`DATABASE_DIFFERS`]) until the caller chooses.
//!
//! **Where they are** (SEC-079): in the store, and on the web below the root of the origin in the
//! session only ([`crate::local::queries`]), which every answer says.
//!
//! **Bounds.** At most [`MAX_QUERIES`] saved queries of at most 1 MiB of query JSON each, names of
//! at most [`MAX_NAME_CHARACTERS`] characters, folders [`MAX_FOLDER_DEPTH`] deep, and pages of at
//! most [`MAX_LIMIT`] items and about [`MAX_PAGE_BYTES`].
//!
//! A name, a folder, a target and a query are the user's, and a query may hold values of a
//! project: they are in the results only, never in an error, a fact or a `Debug` form (SEC-091).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use firecraft_i18n::key;
use firecraft_model::firestore::query::{
    AggregationFunction, Condition, MAX_AGGREGATIONS, MAX_QUERY_BYTES, Operand, ParentSegment,
    Part, PartRule, Query, QueryTextError, check_query, kind_rest_name, read_pasted, read_query,
    write_query,
};
use firecraft_model::firestore::{DatabaseName, Edition, check_database_id, rest};
use firecraft_model::json::{self, ReadError, Style};
use firecraft_model::literal::must_escape;
use firecraft_model::typed_json::Step;
use firecraft_model::{
    Category, Confirm, Effect, Error, ErrorCode, RunsAs, Scope, StaticText, Undo, error_code, text,
};
use firecraft_ports::BoxFuture;
use firecraft_store::Store;
use firecraft_store::queries::{DatabaseRef, QueryScope, QueryTarget, SavedQuery};
use firecraft_store::records::RecordId;
use firecraft_store::retention::Place;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::connections::open;
use super::firestore::read_meta;
use super::firestore_queries::{
    Aggregate, AggregateOutput, AggregateParams, AnswersParams, MAX_ANSWER_DEPTH, PageOutput,
    PlaceParams, QueryParams, RunMany, RunManyOutput, RunManyParams, RunQuery, TargetParams,
    read_query_param,
};
use super::usage_history::copy_facts;
use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::connections::Book;
use crate::connections::view::{Shown, UNKNOWN, parse_id};
use crate::dispatch::outdated;
use crate::firestore::queries::{CURSOR_INVALID, MAX_TARGETS};
use crate::firestore::writes::connection_changed;
use crate::given::{Given, StatedChange};
use crate::local::Slot;
use crate::local::queries::Saved;
use crate::spec::{CommandMeta, StoreNeed};

/// The code of a save whose parameters do not make a saved query: the fact `rule` says why.
pub const SAVE_INVALID: ErrorCode = error_code!("queries.save_invalid");
/// The code of a name that is empty, or longer than [`MAX_NAME_CHARACTERS`], or holds a character
/// that is not seen or changes how the rest reads (SEC-128): the fact `rule` is then
/// `hidden_character`. The fact `limit` is that bound.
pub const NAME_INVALID: ErrorCode = error_code!("queries.name_invalid");
/// The code of a folder that cannot be one: the fact `rule` says why.
pub const FOLDER_INVALID: ErrorCode = error_code!("queries.folder_invalid");
/// The code of a folder that holds no saved query.
pub const FOLDER_NOT_FOUND: ErrorCode = error_code!("queries.folder_not_found");
/// The code of a name another saved query of the scope has (FS-056).
pub const NAME_EXISTS: ErrorCode = error_code!("queries.name_exists");
/// The code of a query that is not saved.
pub const NOT_FOUND: ErrorCode = error_code!("queries.not_found");
/// The code of a save beyond [`MAX_QUERIES`]; the fact `limit` is that bound.
pub const TOO_MANY: ErrorCode = error_code!("queries.too_many");
/// The code of a listing whose parameters cannot be used: the fact `rule` says why.
pub const LIST_INVALID: ErrorCode = error_code!("queries.list_invalid");
/// The code of a run of a saved query that has nothing to run on: the fact `rule` says why.
pub const TARGET_MISSING: ErrorCode = error_code!("queries.target_missing");
/// The code of a run of a saved query outside its scope (FS-212); the fact `scope` names the
/// scope's kind.
pub const OUT_OF_SCOPE: ErrorCode = error_code!("firestore.query_out_of_scope");

/// The code of a save, an import or a run of a query whose scope is one database while its own
/// `database` is another (FS-303): neither is taken for the other. The two are named for the
/// screen in a partial result. A save or an import is given `keep_database`, a run the `database`.
pub const DATABASE_DIFFERS: ErrorCode = error_code!("queries.database_differs");

/// The most saved queries kept.
pub const MAX_QUERIES: usize = 1_000;
/// The most characters of a saved query's name, and of one folder's.
pub const MAX_NAME_CHARACTERS: usize = 120;
/// The deepest folder.
pub const MAX_FOLDER_DEPTH: usize = 8;
/// The most characters of a search.
pub const MAX_SEARCH_CHARACTERS: usize = 256;
/// The items of a page when the call gives no limit.
pub const DEFAULT_LIMIT: usize = 50;
/// The most items of a page.
pub const MAX_LIMIT: usize = 200;
/// About how many bytes a page holds at most: it ends before the item that would pass it, and
/// always holds one.
pub const MAX_PAGE_BYTES: usize = 1 << 20;
/// The most characters of the place of such a part.
const MAX_PLACE_CHARACTERS: usize = 200;

// ----- what both listings share ----------------------------------------------------------------

/// Whether the saved queries and the history are kept for the session only (SEC-079).
pub(crate) fn session_only(context: &Context) -> bool {
    context.local().runner.retention.place() == Place::BelowRoot
}

/// The store they are in, or none where they are kept for the session only.
pub(crate) fn kept_in<'a>(
    context: &Context,
    slot: &'a mut Slot,
) -> Result<Option<&'a mut Store>, Error> {
    if session_only(context) {
        Ok(None)
    } else {
        slot.store().map(Some)
    }
}

/// The facts of a deletion's confirmation that tell of the copy kept before a migration
/// (LOC-073).
pub(crate) async fn deletion_facts(
    context: &Context,
    slot: &mut Slot,
) -> Result<Vec<(StaticText, firecraft_model::FactValue)>, Error> {
    let copy = match kept_in(context, slot)? {
        Some(store) => store.has_copy().await?,
        None => false,
    };
    Ok(copy_facts(copy))
}

/// Refuses, as `outdated`, a confirmation of another `question` than the one there is now, when
/// the caller says what the user was shown.
pub(crate) fn still_as_shown(context: &Context, question: Confirmation) -> Result<(), Error> {
    let Some(shown) = context.given().shown() else {
        return Ok(());
    };
    let refusal = outdated(vec![question]);
    if shown == [StatedChange::cleared(&refusal)] {
        Ok(())
    } else {
        Err(refusal)
    }
}

pub(crate) fn list_invalid(rule: StaticText) -> Error {
    Error::new(Category::InvalidInput, LIST_INVALID).with_fact(text!("rule"), rule)
}

/// The number of items a page may have: what the call gives, from 1 to [`MAX_LIMIT`].
pub(crate) fn limit_of(given: Option<usize>) -> Result<usize, Error> {
    let limit = given.unwrap_or(DEFAULT_LIMIT);
    if (1..=MAX_LIMIT).contains(&limit) {
        Ok(limit)
    } else {
        Err(list_invalid(text!("limit")).with_fact(text!("limit"), MAX_LIMIT))
    }
}

/// A search, in lower case; none for an empty one.
pub(crate) fn search_of(given: Option<&str>) -> Result<Option<String>, Error> {
    let Some(search) = given.map(str::trim).filter(|search| !search.is_empty()) else {
        return Ok(None);
    };
    if search.chars().count() > MAX_SEARCH_CHARACTERS {
        return Err(list_invalid(text!("search")).with_fact(text!("limit"), MAX_SEARCH_CHARACTERS));
    }
    Ok(Some(search.to_lowercase()))
}

/// The first of `items` that make one page, and whether more follow.
pub(crate) fn page_of<T: Serialize>(
    items: impl Iterator<Item = T>,
    limit: usize,
) -> (Vec<T>, bool) {
    let mut page = Vec::new();
    let mut bytes = 0_usize;
    for item in items {
        if page.len() >= limit {
            return (page, true);
        }
        let size = serde_json::to_vec(&item).map_or(0, |text| text.len());
        bytes = bytes.saturating_add(size);
        if bytes > MAX_PAGE_BYTES && !page.is_empty() {
            return (page, true);
        }
        page.push(item);
    }
    (page, false)
}

/// What a query reads.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TargetView {
    /// The collection's path, with its wildcards (`users/{uid}/orders`), or the collection ID of a
    /// collection group.
    pub path: String,
    /// `path` is the collection ID of a collection group.
    pub collection_group: bool,
    /// The document below which a collection group is read, when it is not the database's root.
    pub parent: Option<String>,
}

/// One declared parameter of a query (FS-057, FS-208).
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ParameterView {
    /// Its name.
    pub name: String,
    /// The REST name of its type, such as `timestampValue`.
    #[serde(rename = "type")]
    pub kind: &'static str,
    /// What an empty answer does: `error` or `dropCondition`.
    pub when_empty: &'static str,
}

/// What a kept query text says, or why this build cannot read it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct QueryView {
    /// The database its text names (FS-303); none when it is that of where it runs.
    pub database: Option<String>,
    /// What it reads.
    pub target: Option<TargetView>,
    /// It is an aggregation (FS-047).
    pub aggregation: bool,
    /// The parameters it declares, in order: their values are asked for when it runs.
    pub parameters: Vec<ParameterView>,
    /// The wildcards of its pattern, in order: each one's document ID is asked for too.
    pub wildcards: Vec<String>,
    /// It cannot run without answers.
    pub needs_answers: bool,
    /// The editions, `standard` and `enterprise`, whose limits it breaks as it is kept (FS-048):
    /// it is not sent to a database of theirs.
    pub refused_on: Vec<&'static str>,
    /// The code of the refusal of its text, when this build cannot read it.
    pub problem: Option<&'static str>,
}

/// The user's text and a project's names are not in a `Debug` form (SEC-091).
impl fmt::Debug for QueryView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueryView")
            .field("aggregation", &self.aggregation)
            .field("parameters", &self.parameters.len())
            .field("wildcards", &self.wildcards.len())
            .field("problem", &self.problem)
            .finish_non_exhaustive()
    }
}

/// The name of `edition` in [`QueryView::refused_on`].
#[must_use]
pub const fn edition_name(edition: Edition) -> &'static str {
    match edition {
        Edition::Standard => "standard",
        Edition::Enterprise => "enterprise",
    }
}

fn target_view(query: &Query) -> TargetView {
    let target = &query.target;
    let parent = target.parent_text();
    if target.all_descendants {
        return TargetView {
            path: target.collection_id.clone(),
            collection_group: true,
            parent: (!parent.is_empty()).then_some(parent),
        };
    }
    let collection = ParentSegment::Id(target.collection_id.clone()).format();
    TargetView {
        path: if parent.is_empty() {
            collection
        } else {
            format!("{parent}/{collection}")
        },
        collection_group: false,
        parent: None,
    }
}

/// What the kept query text `text` says.
pub(crate) fn query_view(read: &Result<Query, Error>) -> QueryView {
    let query = match read {
        Ok(query) => query,
        Err(error) => {
            return QueryView {
                problem: Some(error.code().as_str()),
                ..QueryView::default()
            };
        }
    };
    QueryView {
        database: query.database.clone(),
        target: Some(target_view(query)),
        aggregation: !query.aggregations.is_empty(),
        parameters: query
            .parameters
            .iter()
            .map(|parameter| ParameterView {
                name: parameter.name.clone(),
                kind: kind_rest_name(parameter.kind).unwrap_or("vectorValue"),
                when_empty: parameter.when_empty.json_name(),
            })
            .collect(),
        wildcards: query
            .target
            .wildcards()
            .into_iter()
            .map(str::to_owned)
            .collect(),
        needs_answers: query.needs_answers(),
        refused_on: [Edition::Standard, Edition::Enterprise]
            .into_iter()
            .filter(|edition| check_query(query, *edition).is_err())
            .map(edition_name)
            .collect(),
        problem: None,
    }
}

/// A query text read from the store.
pub(crate) fn read_kept(text: &str) -> Result<Query, Error> {
    read_query(text.as_bytes()).map_err(|error| error.to_error())
}

/// Every text, number and member name in `value`.
fn leaves(value: &json::Value, found: &mut impl FnMut(&str)) {
    match value {
        json::Value::Null => {}
        json::Value::Bool(flag) => found(if *flag { "true" } else { "false" }),
        json::Value::Number(number) => found(number.as_text()),
        json::Value::String(text) => found(text),
        json::Value::Array(items) => {
            for item in items {
                leaves(item, found);
            }
        }
        json::Value::Object(members) => {
            for (name, member) in members {
                // A map's own fields, not the names of the REST form around them.
                if name == "fields"
                    && let json::Value::Object(fields) = member
                {
                    for (field, _) in fields {
                        found(field);
                    }
                }
                leaves(member, found);
            }
        }
    }
}

/// Whether the text `search`, in lower case, is in what the user sees of `query`: its target, its
/// fields, its values and its parameters' names.
pub(crate) fn query_holds(query: &Query, search: &str) -> bool {
    let mut held = false;
    let mut look = |text: &str| held = held || text.to_lowercase().contains(search);
    let target = target_view(query);
    look(&target.path);
    if let Some(parent) = &target.parent {
        look(parent);
    }
    let operand = |operand: &Operand, look: &mut dyn FnMut(&str)| match operand {
        Operand::Value(value) => leaves(&rest::write_value(value), &mut |text| look(text)),
        Operand::Parameter(name) => look(name),
    };
    for condition in query.conditions() {
        look(&condition.field_path().format());
        if let Condition::Field { operand: value, .. } = condition {
            operand(value, &mut look);
        }
    }
    for cursor in [&query.start_at, &query.end_at].into_iter().flatten() {
        for value in &cursor.values {
            operand(value, &mut look);
        }
    }
    for order in &query.orders {
        look(&order.field.format());
    }
    for field in query.projection.iter().flatten() {
        look(&field.format());
    }
    for aggregation in &query.aggregations {
        if let AggregationFunction::Sum(field) | AggregationFunction::Average(field) =
            &aggregation.function
        {
            look(&field.format());
        }
    }
    held
}

/// Whether `text`, a REST value's JSON text, holds `search`.
pub(crate) fn value_text_holds(text: &str, search: &str) -> bool {
    let mut held = false;
    if let Ok(value) = json::read(
        text.as_bytes(),
        json::Limits {
            max_bytes: usize::MAX,
            max_depth: MAX_ANSWER_DEPTH,
        },
    ) {
        leaves(&value, &mut |leaf| {
            held = held || leaf.to_lowercase().contains(search);
        });
    }
    held
}

// ----- names, folders and scopes ---------------------------------------------------------------

fn save_invalid(rule: StaticText) -> Error {
    Error::new(Category::InvalidInput, SAVE_INVALID).with_fact(text!("rule"), rule)
}

/// `name` as a query is saved under it: trimmed, not empty, and with nothing hidden in it, so
/// that two names that look the same are the same (SEC-128).
pub(crate) fn query_name(name: &str) -> Result<String, Error> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARACTERS {
        return Err(Error::new(Category::InvalidInput, NAME_INVALID)
            .with_fact(text!("limit"), MAX_NAME_CHARACTERS));
    }
    if name.contains(must_escape) {
        return Err(Error::new(Category::InvalidInput, NAME_INVALID)
            .with_fact(text!("rule"), text!("hidden_character"))
            .with_fact(text!("limit"), MAX_NAME_CHARACTERS));
    }
    Ok(name.to_owned())
}

fn folder_invalid(rule: StaticText) -> Error {
    Error::new(Category::InvalidInput, FOLDER_INVALID).with_fact(text!("rule"), rule)
}

/// `folder` as it is kept: its names trimmed and joined by `/`, empty for no folder.
fn folder_name(folder: &str) -> Result<String, Error> {
    if folder.trim().is_empty() {
        return Ok(String::new());
    }
    let names: Vec<&str> = folder.split('/').map(str::trim).collect();
    if names.len() > MAX_FOLDER_DEPTH {
        return Err(folder_invalid(text!("too_deep")).with_fact(text!("limit"), MAX_FOLDER_DEPTH));
    }
    if names.iter().any(|name| name.is_empty()) {
        return Err(folder_invalid(text!("empty_name")));
    }
    if names
        .iter()
        .any(|name| name.chars().count() > MAX_NAME_CHARACTERS)
    {
        return Err(
            folder_invalid(text!("name_too_long")).with_fact(text!("limit"), MAX_NAME_CHARACTERS)
        );
    }
    Ok(names.join("/"))
}

/// `folder` as a query is put in it: as [`folder_name`] has it, and with nothing hidden in it
/// (SEC-128). A folder that is only looked for may be one another build kept, and is not held to
/// that, so that it can still be renamed and deleted.
pub(crate) fn new_folder(folder: &str) -> Result<String, Error> {
    let folder = folder_name(folder)?;
    if folder.contains(must_escape) {
        return Err(folder_invalid(text!("hidden_character")));
    }
    Ok(folder)
}

/// A folder that must be one, not the place outside every folder.
pub(crate) fn some_folder(folder: &str) -> Result<String, Error> {
    let folder = folder_name(folder)?;
    if folder.is_empty() {
        return Err(folder_invalid(text!("empty_name")));
    }
    Ok(folder)
}

/// Whether `folder` is `parent` or lies in it.
fn is_within(folder: &str, parent: &str) -> bool {
    folder
        .strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// One database of a scope.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DatabaseParams {
    /// The connection's ID.
    pub connection: String,
    /// The database ID.
    pub database: String,
}

/// Where a saved query runs (FS-056): `{"connection": "<ID>"}`, `{"databases": [{"connection":
/// "<ID>", "database": "<ID>"}]}` (1 to 20 of them, FS-212), or `"all"` for every connection.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScopeParams {
    /// One connection, by its ID.
    Connection(String),
    /// A chosen set of databases across connections.
    Databases(Vec<DatabaseParams>),
    /// Every connection.
    All,
}

impl fmt::Debug for ScopeParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connection(_) => f.write_str("Connection"),
            Self::Databases(databases) => write!(f, "Databases({})", databases.len()),
            Self::All => f.write_str("All"),
        }
    }
}

/// One database of a saved query's scope, and why it is not run on when it is not (FS-212).
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DatabaseView {
    /// The connection's ID.
    pub connection: String,
    /// The project the connection had when the query was saved, when it is known.
    pub project: Option<String>,
    /// The database ID.
    pub database: String,
    /// Why it is unresolved: `connection_unknown`, the connection is not saved any more, or
    /// `project_changed`, it now is another project's.
    pub unresolved: Option<&'static str>,
}

impl fmt::Debug for DatabaseView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseView")
            .field("unresolved", &self.unresolved)
            .finish_non_exhaustive()
    }
}

/// The connection of a saved query's scope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ScopeConnection {
    /// The connection's ID.
    pub id: String,
    /// Why it is unresolved: `connection_unknown` when it is not saved any more.
    pub unresolved: Option<&'static str>,
}

/// Where a saved query runs, as the listing shows it (FS-056, FS-212).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScopeView {
    /// One connection.
    Connection(ScopeConnection),
    /// A chosen set of databases across connections.
    Databases(Vec<DatabaseView>),
    /// Every connection, on the database of the tab it is run in.
    All,
}

const CONNECTION_UNKNOWN: &str = "connection_unknown";
const PROJECT_CHANGED: &str = "project_changed";

fn database_view(book: &Book, entry: &DatabaseRef) -> DatabaseView {
    DatabaseView {
        connection: entry.connection_id.as_str().to_owned(),
        project: (!entry.project_id.is_empty()).then(|| entry.project_id.clone()),
        database: entry.database_id.clone(),
        unresolved: match book.get(&entry.connection_id) {
            None => Some(CONNECTION_UNKNOWN),
            Some(held)
                if !entry.project_id.is_empty() && held.record.project_id != entry.project_id =>
            {
                Some(PROJECT_CHANGED)
            }
            Some(_) => None,
        },
    }
}

fn scope_view(book: &Book, scope: &QueryScope) -> ScopeView {
    match scope {
        QueryScope::Connection(id) => ScopeView::Connection(ScopeConnection {
            id: id.as_str().to_owned(),
            unresolved: book.get(id).is_none().then_some(CONNECTION_UNKNOWN),
        }),
        QueryScope::Databases(databases) => ScopeView::Databases(
            databases
                .iter()
                .map(|entry| database_view(book, entry))
                .collect(),
        ),
        QueryScope::All => ScopeView::All,
    }
}

/// `scope` as it is kept: every connection is saved, and each database is named once with the
/// project its connection has now (FS-212). One chosen for another place than its connection leads
/// to by now is refused (LOC-041).
fn stored_scope(book: &Book, scope: &ScopeParams, given: &Given) -> Result<QueryScope, Error> {
    let known = |id: &str| -> Result<(RecordId, String), Error> {
        let id = parse_id(id)?;
        let held = book
            .get(&id)
            .ok_or_else(|| Error::new(Category::NotFound, UNKNOWN))?;
        if !given.fits(&held.record) {
            return Err(connection_changed());
        }
        Ok((id, held.record.project_id.clone()))
    };
    match scope {
        ScopeParams::All => Ok(QueryScope::All),
        ScopeParams::Connection(id) => Ok(QueryScope::Connection(known(id)?.0)),
        ScopeParams::Databases(databases) => {
            if databases.is_empty() || databases.len() > MAX_TARGETS {
                return Err(
                    save_invalid(text!("scope_count")).with_fact(text!("limit"), MAX_TARGETS)
                );
            }
            let mut entries: Vec<DatabaseRef> = Vec::with_capacity(databases.len());
            for database in databases {
                let (connection_id, project_id) = known(&database.connection)?;
                check_database_id(&database.database)
                    .map_err(|_| save_invalid(text!("scope_database")))?;
                let entry = DatabaseRef {
                    connection_id,
                    project_id,
                    database_id: database.database.clone(),
                };
                if !entries.contains(&entry) {
                    entries.push(entry);
                }
            }
            Ok(QueryScope::Databases(entries))
        }
    }
}

/// What makes two scopes the same for a name (FS-056): the connection, or the set of databases in
/// any order.
fn same_scope(left: &QueryScope, right: &QueryScope) -> bool {
    let set = |databases: &[DatabaseRef]| -> BTreeSet<(String, String)> {
        databases
            .iter()
            .map(|entry| {
                (
                    entry.connection_id.as_str().to_owned(),
                    entry.database_id.clone(),
                )
            })
            .collect()
    };
    match (left, right) {
        (QueryScope::Connection(left), QueryScope::Connection(right)) => left == right,
        (QueryScope::Databases(left), QueryScope::Databases(right)) => set(left) == set(right),
        (QueryScope::All, QueryScope::All) => true,
        _ => false,
    }
}

// ----- the database ----------------------------------------------------------------------------

/// Which database is kept when the scope is one database and the query names another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeepDatabase {
    /// The scope's: it is written into the query.
    Scope,
    /// The query's: the scope becomes that database of its connection.
    Query,
}

/// A place a saved query runs on.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RunsOn {
    /// The connection's ID; none for the one the run gives.
    pub connection: Option<String>,
    /// The database ID; none for the one the run gives, or its connection's default database.
    pub database: Option<String>,
}

/// Which databases a saved query runs on when a run gives none, and the one it names in vain.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DatabaseUse {
    /// Where it runs. A database of the scope that is unresolved is not here.
    pub runs_on: Vec<RunsOn>,
    /// The database its text names, or that the entry of the history ran on, when it does not run
    /// there or runs elsewhere too.
    pub overridden: Option<String>,
    /// Its scope is one database and its text names another: a run is refused with
    /// `queries.database_differs` until it gives the database.
    pub needs_choice: bool,
}

/// The databases are not in a `Debug` form (SEC-091).
impl fmt::Debug for DatabaseUse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseUse")
            .field("runs_on", &self.runs_on.len())
            .field("overridden", &self.overridden.is_some())
            .field("needs_choice", &self.needs_choice)
            .finish()
    }
}

/// `named` when a database in `used` is another, or not known.
fn overridden<'a>(
    named: Option<&str>,
    mut used: impl Iterator<Item = Option<&'a str>>,
) -> Option<String> {
    named
        .filter(|named| used.any(|used| used != Some(*named)))
        .map(str::to_owned)
}

/// Where a query of `scope` runs whose text names the database `own`. `ran_on` is the database it
/// ran on, when it is saved from the history.
fn database_use(
    book: &Book,
    scope: &QueryScope,
    own: Option<&str>,
    ran_on: Option<&str>,
) -> DatabaseUse {
    let runs_on = match scope {
        QueryScope::All => vec![RunsOn {
            connection: None,
            database: own.map(str::to_owned),
        }],
        QueryScope::Connection(id) => vec![RunsOn {
            connection: Some(id.as_str().to_owned()),
            database: own.map(str::to_owned).or_else(|| default_of(book, id)),
        }],
        QueryScope::Databases(databases) => databases
            .iter()
            .filter(|entry| database_view(book, entry).unresolved.is_none())
            .map(|entry| RunsOn {
                connection: Some(entry.connection_id.as_str().to_owned()),
                database: Some(entry.database_id.clone()),
            })
            .collect(),
    };
    let named = ran_on.or(own);
    DatabaseUse {
        overridden: match scope {
            QueryScope::Databases(databases) => overridden(
                named,
                databases.iter().map(|entry| Some(&*entry.database_id)),
            ),
            _ => overridden(named, runs_on.iter().map(|place| place.database.as_deref())),
        },
        needs_choice: differing(scope, own).is_some(),
        runs_on,
    }
}

/// The default database of the connection `id`, when it is saved.
fn default_of(book: &Book, id: &RecordId) -> Option<String> {
    book.get(id)
        .map(|held| held.record.default_database.clone())
}

/// Two databases that disagree, by their IDs.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Differing {
    pub(crate) scope: String,
    pub(crate) query: String,
}

/// The one database of `scope` and the one the query names, `own`, when they are not the same.
fn differing(scope: &QueryScope, own: Option<&str>) -> Option<Differing> {
    let QueryScope::Databases(databases) = scope else {
        return None;
    };
    let ([only], Some(own)) = (databases.as_slice(), own) else {
        return None;
    };
    (only.database_id != own).then(|| Differing {
        scope: only.database_id.clone(),
        query: own.to_owned(),
    })
}

/// Makes the one database of `scope` and that of `query` the same, as `keep` says, or gives the
/// two when it does not say.
pub(crate) fn settle(
    scope: &mut QueryScope,
    query: &mut Query,
    keep: Option<KeepDatabase>,
) -> Option<Differing> {
    let differing = differing(scope, query.database.as_deref())?;
    match (keep, scope) {
        (Some(KeepDatabase::Scope), _) => query.database = Some(differing.scope),
        (Some(KeepDatabase::Query), QueryScope::Databases(databases)) => {
            for entry in databases {
                entry.database_id.clone_from(&differing.query);
            }
        }
        _ => return Some(differing),
    }
    None
}

/// The refusal of two databases that disagree, which names them for the screen first: an error
/// holds no name.
async fn database_differs(context: &Context, databases: Differing) -> Error {
    let refusal = TextRefusal {
        databases: Some(databases),
        ..TextRefusal::default()
    };
    match context
        .partial_result(&TextRefused { refusal: &refusal })
        .await
    {
        Ok(()) => Error::new(Category::InvalidInput, DATABASE_DIFFERS),
        Err(error) => error,
    }
}

/// The target a saved query is found by, from its query.
pub(crate) fn stored_target(query: &Query) -> QueryTarget {
    let view = target_view(query);
    if view.collection_group {
        QueryTarget::CollectionGroup(view.path)
    } else {
        QueryTarget::Pattern(view.path)
    }
}

/// The text `query` is kept as: a query JSON the format's schema admits, so never one of more
/// aggregations than it allows (FS-303).
pub(crate) fn kept_text(query: &Query) -> Result<String, Error> {
    if query.aggregations.len() > MAX_AGGREGATIONS {
        return Err(QueryTextError::Parts {
            parts: vec![Part {
                place: vec![Step::Member(String::from("aggregations"))],
                rule: PartRule::AggregationInvalid,
            }],
            more: 0,
        }
        .to_error());
    }
    let text = write_query(query, Style::Compact);
    if text.len() > MAX_QUERY_BYTES {
        return Err(QueryTextError::Read(ReadError::TooLarge).to_error());
    }
    Ok(text)
}

pub(crate) async fn saved(context: &Context, slot: &mut Slot) -> Result<Saved, Error> {
    let store = kept_in(context, slot)?.map(|store| &*store);
    context.local().queries.saved(store).await
}

pub(crate) async fn put(
    context: &Context,
    slot: &mut Slot,
    queries: Vec<SavedQuery>,
) -> Result<(), Error> {
    let store = kept_in(context, slot)?;
    context.local().queries.save(store, queries).await
}

async fn delete(context: &Context, slot: &mut Slot, gone: &[RecordId]) -> Result<(), Error> {
    let store = kept_in(context, slot)?;
    context.local().queries.delete(store, gone).await
}

/// The saved query `id`.
fn find(saved: &Saved, id: &str) -> Result<SavedQuery, Error> {
    let id = parse_id(id)?;
    saved
        .queries
        .iter()
        .find(|query| query.id == id)
        .cloned()
        .ok_or_else(|| Error::new(Category::NotFound, NOT_FOUND))
}

pub(crate) const fn meta(
    id: StaticText,
    title: firecraft_i18n::Key,
    summary: firecraft_i18n::Key,
) -> CommandMeta {
    CommandMeta {
        id,
        title,
        summary,
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    }
}

// ----- firestore.queries.list ------------------------------------------------------------------

/// `firestore.queries.list`: the saved queries by folder and name, a page at a time.
#[derive(Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// Only those that run on this connection: of its scope, of a set of databases that holds one
    /// of its own, or of every connection.
    #[serde(default)]
    pub connection: Option<String>,
    /// With `connection`, only those that run on this database of it: a query that names a
    /// database itself runs on no other, unless its scope is a set of databases.
    #[serde(default)]
    pub database: Option<String>,
    /// Only those in this folder, or in one within it.
    #[serde(default)]
    pub folder: Option<String>,
    /// Only those whose name, folder, target, fields or values hold this text, in any case; at
    /// most 256 characters.
    #[serde(default)]
    pub search: Option<String>,
    /// How many to list, from 1 to 200; 50 when not given.
    #[serde(default)]
    pub limit: Option<usize>,
    /// How many to pass over: the previous result's `next`.
    #[serde(default)]
    pub offset: usize,
}

impl fmt::Debug for ListParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListParams")
            .field("limit", &self.limit)
            .field("offset", &self.offset)
            .finish_non_exhaustive()
    }
}

/// One saved query, without its query text.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SavedQueryView {
    /// Its ID.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its folder, the names joined by `/`; empty when it is in none.
    pub folder: String,
    /// Where it may run.
    pub scope: ScopeView,
    /// The databases it runs on.
    pub databases: DatabaseUse,
    /// What it reads and asks for.
    pub query: QueryView,
}

impl fmt::Debug for SavedQueryView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedQueryView")
            .field("id", &self.id)
            .field("query", &self.query)
            .finish_non_exhaustive()
    }
}

/// The view of `saved`, whose text was read as `read`.
fn saved_view(book: &Book, saved: &SavedQuery, read: &Result<Query, Error>) -> SavedQueryView {
    let mut query = query_view(read);
    // A text this build cannot read still says what it is for.
    if query.target.is_none() {
        let (path, collection_group) = match &saved.target {
            QueryTarget::Pattern(path) => (path.clone(), false),
            QueryTarget::CollectionGroup(id) => (id.clone(), true),
        };
        query.target = Some(TargetView {
            path,
            collection_group,
            parent: None,
        });
    }
    SavedQueryView {
        id: saved.id.as_str().to_owned(),
        name: saved.name.clone(),
        folder: saved.folder.clone(),
        scope: scope_view(book, &saved.scope),
        databases: database_use(book, &saved.scope, query.database.as_deref(), None),
        query,
    }
}

/// A folder of saved queries.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FolderView {
    /// Its names, joined by `/`.
    pub folder: String,
    /// How many of the saved queries are in it, those of a folder within it not counted.
    pub queries: usize,
}

impl fmt::Debug for FolderView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FolderView")
            .field("queries", &self.queries)
            .finish_non_exhaustive()
    }
}

/// What `firestore.queries.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListOutput {
    /// This page of the saved queries, by folder and then by name.
    pub queries: Vec<SavedQueryView>,
    /// How many match in all.
    pub total: usize,
    /// Give it back as `offset` for the next page; none at the end.
    pub next: Option<usize>,
    /// The folders of the saved queries that run on the connection and database asked for,
    /// whatever `folder` and `search` keep.
    pub folders: Vec<FolderView>,
    /// How many saved queries cannot be read (LOC-015).
    pub unreadable: u64,
    /// They are kept for this session only (SEC-079).
    pub session_only: bool,
}

/// `firestore.queries.list` (FS-056).
#[derive(Clone, Copy, Debug, Default)]
pub struct List;

/// Whether `query` runs on `connection`, and on its `database` when one is given.
fn runs_on(query: &SavedQuery, connection: Option<&RecordId>, database: Option<&str>) -> bool {
    let Some(connection) = connection else {
        return true;
    };
    // The database its text names is the one it runs on, whatever the tab's is (FS-303).
    let named = || {
        database.is_none_or(|database| {
            read_kept(&query.query)
                .ok()
                .and_then(|query| query.database)
                .is_none_or(|own| own == database)
        })
    };
    match &query.scope {
        QueryScope::All => named(),
        QueryScope::Connection(id) => id == connection && named(),
        QueryScope::Databases(databases) => databases.iter().any(|entry| {
            entry.connection_id == *connection
                && database.is_none_or(|database| entry.database_id == database)
        }),
    }
}

impl Command for List {
    type Params = ListParams;
    type Output = ListOutput;

    const META: CommandMeta = meta(
        text!("firestore.queries.list"),
        key!("List saved queries"),
        key!(
            "Lists the saved queries by folder and name, a page at a time, or those a search finds."
        ),
    );

    fn run<'a>(
        &'a self,
        params: ListParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ListOutput, Error>> {
        Box::pin(async move {
            let limit = limit_of(params.limit)?;
            let search = search_of(params.search.as_deref())?;
            let folder = params.folder.as_deref().map(folder_name).transpose()?;
            let connection = params.connection.as_deref().map(parse_id).transpose()?;
            if params.database.is_some() && connection.is_none() {
                return Err(list_invalid(text!("database_without_connection")));
            }
            let mut slot = open(&context).await?;
            let Saved {
                mut queries,
                unreadable,
            } = saved(&context, &mut slot).await?;
            queries.retain(|query| runs_on(query, connection.as_ref(), params.database.as_deref()));
            let mut folders: BTreeMap<String, usize> = BTreeMap::new();
            for query in queries.iter().filter(|query| !query.folder.is_empty()) {
                let count = folders.entry(query.folder.clone()).or_default();
                *count = count.saturating_add(1);
            }
            queries.retain(|query| {
                folder
                    .as_deref()
                    .is_none_or(|folder| folder.is_empty() || is_within(&query.folder, folder))
                    && search.as_deref().is_none_or(|search| {
                        let holds = |text: &str| text.to_lowercase().contains(search);
                        let (QueryTarget::Pattern(target) | QueryTarget::CollectionGroup(target)) =
                            &query.target;
                        holds(&query.name)
                            || holds(&query.folder)
                            || holds(target)
                            || read_kept(&query.query).is_ok_and(|read| query_holds(&read, search))
                    })
            });
            queries.sort_by(|a, b| {
                (&a.folder, a.name.to_lowercase(), &a.name, &a.id).cmp(&(
                    &b.folder,
                    b.name.to_lowercase(),
                    &b.name,
                    &b.id,
                ))
            });
            let (_, _, book) = slot.connections()?;
            let (page, more) = page_of(
                queries
                    .iter()
                    .skip(params.offset)
                    .map(|query| saved_view(book, query, &read_kept(&query.query))),
                limit,
            );
            Ok(ListOutput {
                next: more.then(|| params.offset.saturating_add(page.len())),
                queries: page,
                total: queries.len(),
                folders: folders
                    .into_iter()
                    .map(|(folder, queries)| FolderView { folder, queries })
                    .collect(),
                unreadable,
                session_only: session_only(&context),
            })
        })
    }
}

// ----- firestore.queries.get -------------------------------------------------------------------

/// A command on one saved query: `{"id": "<ID>"}`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdParams {
    /// The saved query's ID.
    pub id: String,
}

/// What `firestore.queries.get` returns.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GetOutput {
    /// The saved query.
    pub saved: SavedQueryView,
    /// Its query JSON (FS-303), as its text: every number is exactly as it was saved.
    pub text: String,
    /// It is kept for this session only (SEC-079).
    pub session_only: bool,
}

impl fmt::Debug for GetOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GetOutput")
            .field("saved", &self.saved)
            .finish_non_exhaustive()
    }
}

/// `firestore.queries.get` (FS-056).
#[derive(Clone, Copy, Debug, Default)]
pub struct Get;

impl Command for Get {
    type Params = IdParams;
    type Output = GetOutput;

    const META: CommandMeta = meta(
        text!("firestore.queries.get"),
        key!("Show a saved query"),
        key!("Shows one saved query with its query JSON and what it asks for when it runs."),
    );

    fn run<'a>(
        &'a self,
        params: IdParams,
        context: Context,
    ) -> BoxFuture<'a, Result<GetOutput, Error>> {
        Box::pin(async move {
            let mut slot = open(&context).await?;
            let query = find(&saved(&context, &mut slot).await?, &params.id)?;
            let (_, _, book) = slot.connections()?;
            Ok(GetOutput {
                saved: saved_view(book, &query, &read_kept(&query.query)),
                text: query.query,
                session_only: session_only(&context),
            })
        })
    }
}

// ----- firestore.queries.save ------------------------------------------------------------------

/// `firestore.queries.save`: without `id`, saves a new query, from its query JSON or from an entry
/// of the history; with `id`, changes what is given of that saved query: its name, its folder,
/// its scope or its query.
#[derive(Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveParams {
    /// The saved query to change; none to save a new one.
    #[serde(default)]
    pub id: Option<String>,
    /// Its name, at most 120 characters, unique among the saved queries of its scope.
    #[serde(default)]
    pub name: Option<String>,
    /// The folder it is kept in, the names of at most 8 folders joined by `/`; empty for none.
    #[serde(default)]
    pub folder: Option<String>,
    /// Where it runs. A new query saved from the history runs on its entry's connection and
    /// database when this is not given.
    #[serde(default)]
    pub scope: Option<ScopeParams>,
    /// Which database is kept when the scope is one database and the query names another:
    /// `scope` or `query`. Such a save is refused when this is not given.
    #[serde(default)]
    pub keep_database: Option<KeepDatabase>,
    /// The query, in FireCraft's query JSON (FS-303), as a JSON object or as its text.
    #[serde(default)]
    pub query: Option<Value>,
    /// The number of an entry of the query history, whose query is saved, without the values given
    /// when it ran. It keeps the database it ran on, except for a scope of every connection, where
    /// it runs on the database of the call.
    #[serde(default)]
    pub history: Option<u64>,
    /// A new query replaces the one of its scope that has the name already, which keeps its ID.
    #[serde(default)]
    pub replace: bool,
}

impl fmt::Debug for SaveParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaveParams")
            .field("id", &self.id)
            .field("scope", &self.scope)
            .field("query", &self.query.is_some())
            .field("history", &self.history)
            .field("replace", &self.replace)
            .finish_non_exhaustive()
    }
}

/// What a save returns.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SaveOutput {
    /// The saved query's ID.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its folder; empty when it is in none.
    pub folder: String,
    /// The databases it runs on.
    pub databases: DatabaseUse,
    /// It took the place of the saved query that had its name.
    pub replaced: bool,
    /// It is kept for this session only (SEC-079).
    pub session_only: bool,
}

impl fmt::Debug for SaveOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaveOutput")
            .field("id", &self.id)
            .field("databases", &self.databases)
            .field("replaced", &self.replaced)
            .field("session_only", &self.session_only)
            .finish_non_exhaustive()
    }
}

fn name_exists() -> Error {
    Error::new(Category::Conflict, NAME_EXISTS)
}

/// A query to save as a new one.
struct New {
    name: String,
    /// The folder, when one is given; the replaced query's, or none, otherwise.
    folder: Option<String>,
    scope: QueryScope,
    target: QueryTarget,
    text: String,
    databases: DatabaseUse,
    replace: bool,
}

/// Saves `new` among `saved`: under an ID of its own, or in place of the query of its scope that
/// has its name.
async fn save_new(
    context: &Context,
    slot: &mut Slot,
    saved: &Saved,
    new: New,
) -> Result<SaveOutput, Error> {
    let old = saved
        .queries
        .iter()
        .find(|query| query.name == new.name && same_scope(&query.scope, &new.scope));
    if old.is_some() && !new.replace {
        return Err(name_exists());
    }
    let kept = saved
        .queries
        .len()
        .saturating_add(usize::try_from(saved.unreadable).unwrap_or(usize::MAX));
    if old.is_none() && kept >= MAX_QUERIES {
        return Err(
            Error::new(Category::InvalidInput, TOO_MANY).with_fact(text!("limit"), MAX_QUERIES)
        );
    }
    let id = match old {
        Some(old) => old.id.clone(),
        None => RecordId::new(&*context.local().random()?)?,
    };
    let query = SavedQuery {
        id,
        name: new.name,
        folder: new
            .folder
            .or_else(|| old.map(|old| old.folder.clone()))
            .unwrap_or_default(),
        scope: new.scope,
        target: new.target,
        query: new.text,
    };
    let output = SaveOutput {
        id: query.id.as_str().to_owned(),
        name: query.name.clone(),
        folder: query.folder.clone(),
        databases: new.databases,
        replaced: old.is_some(),
        session_only: session_only(context),
    };
    put(context, slot, vec![query]).await?;
    Ok(output)
}

/// The scope of a query saved from an entry of the history when none is given: the connection and
/// the database it ran on. An entry does not say the project, which is then the connection's now.
fn entry_scope(book: &Book, connection: &RecordId, database: &str) -> QueryScope {
    QueryScope::Databases(vec![DatabaseRef {
        connection_id: connection.clone(),
        project_id: book
            .get(connection)
            .map(|held| held.record.project_id.clone())
            .unwrap_or_default(),
        database_id: database.to_owned(),
    }])
}

/// Writes the database an entry of the history ran on into its query, so that no later scope
/// loses it. A query of every connection runs on the database of the tab instead (FS-056).
fn keep_ran_on(scope: &QueryScope, query: &mut Query, ran_on: Option<&str>) {
    if let Some(database) = ran_on
        && *scope != QueryScope::All
    {
        query.database = Some(database.to_owned());
    }
}

/// `firestore.queries.save` (FS-055, FS-056, FS-303).
#[derive(Clone, Copy, Debug, Default)]
pub struct Save;

impl Command for Save {
    type Params = SaveParams;
    type Output = SaveOutput;

    const META: CommandMeta = meta(
        text!("firestore.queries.save"),
        key!("Save a query"),
        key!(
            "Saves a query, or an entry of the query history, under a name, or renames, moves or \
             changes a saved query."
        ),
    );

    fn run<'a>(
        &'a self,
        params: SaveParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SaveOutput, Error>> {
        Box::pin(async move {
            let name = params.name.as_deref().map(query_name).transpose()?;
            let folder = params.folder.as_deref().map(new_folder).transpose()?;
            if params.query.is_some() && params.history.is_some() {
                return Err(save_invalid(text!("query_and_history")));
            }
            if params.id.is_some() && params.replace {
                return Err(save_invalid(text!("replace_with_id")));
            }
            let mut query = params.query.as_ref().map(read_query_param).transpose()?;
            let mut slot = open(&context).await?;
            // The connection and the database an entry of the history ran on.
            let mut ran_on = None;
            if let Some(number) = params.history {
                let store = kept_in(&context, &mut slot)?.map(|store| &*store);
                let entry = context
                    .local()
                    .queries
                    .entry(store, number)
                    .await?
                    .ok_or_else(|| {
                        Error::new(Category::NotFound, super::query_history::NOT_FOUND)
                    })?;
                query = Some(read_kept(&entry.query)?);
                ran_on = Some((entry.connection_id, entry.database_id));
            }
            let saved = saved(&context, &mut slot).await?;
            let (_, _, book) = slot.connections()?;
            let scope = params
                .scope
                .as_ref()
                .map(|scope| stored_scope(book, scope, context.given()))
                .transpose()?;
            let Some(id) = &params.id else {
                let mut query = query.ok_or_else(|| save_invalid(text!("query_missing")))?;
                let name = name.ok_or_else(|| save_invalid(text!("name_missing")))?;
                let mut scope = scope
                    .or_else(|| {
                        ran_on
                            .as_ref()
                            .map(|(id, database)| entry_scope(book, id, database))
                    })
                    .ok_or_else(|| save_invalid(text!("scope_missing")))?;
                let ran_on = ran_on.map(|(_, database)| database);
                keep_ran_on(&scope, &mut query, ran_on.as_deref());
                if let Some(databases) = settle(&mut scope, &mut query, params.keep_database) {
                    drop(slot);
                    return Err(database_differs(&context, databases).await);
                }
                let new = New {
                    name,
                    folder,
                    target: stored_target(&query),
                    text: kept_text(&query)?,
                    databases: database_use(
                        book,
                        &scope,
                        query.database.as_deref(),
                        ran_on.as_deref(),
                    ),
                    scope,
                    replace: params.replace,
                };
                return save_new(&context, &mut slot, &saved, new).await;
            };
            let mut changed = find(&saved, id)?;
            if name.is_none() && folder.is_none() && scope.is_none() && query.is_none() {
                return Err(save_invalid(text!("nothing_to_change")));
            }
            changed.name = name.unwrap_or(changed.name);
            changed.folder = folder.unwrap_or(changed.folder);
            let judged = scope.is_some() || query.is_some();
            changed.scope = scope.unwrap_or(changed.scope);
            let ran_on = ran_on.map(|(_, database)| database);
            let mut own = None;
            // A text this build cannot read is left as it is.
            if let Some(mut query) = query.or_else(|| read_kept(&changed.query).ok()) {
                if judged {
                    keep_ran_on(&changed.scope, &mut query, ran_on.as_deref());
                    if let Some(databases) =
                        settle(&mut changed.scope, &mut query, params.keep_database)
                    {
                        drop(slot);
                        return Err(database_differs(&context, databases).await);
                    }
                    changed.target = stored_target(&query);
                    changed.query = kept_text(&query)?;
                }
                own = query.database;
            }
            if saved.queries.iter().any(|other| {
                other.id != changed.id
                    && other.name == changed.name
                    && same_scope(&other.scope, &changed.scope)
            }) {
                return Err(name_exists());
            }
            let output = SaveOutput {
                id: changed.id.as_str().to_owned(),
                name: changed.name.clone(),
                folder: changed.folder.clone(),
                databases: database_use(book, &changed.scope, own.as_deref(), ran_on.as_deref()),
                replaced: false,
                session_only: session_only(&context),
            };
            put(&context, &mut slot, vec![changed]).await?;
            Ok(output)
        })
    }
}

// ----- firestore.queries.duplicate -------------------------------------------------------------

/// `firestore.queries.duplicate`: a copy of a saved query under another name, in the same folder
/// and scope.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateParams {
    /// The saved query's ID.
    pub id: String,
    /// The copy's name.
    pub name: String,
}

impl fmt::Debug for DuplicateParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DuplicateParams")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// `firestore.queries.duplicate` (FS-056).
#[derive(Clone, Copy, Debug, Default)]
pub struct Duplicate;

impl Command for Duplicate {
    type Params = DuplicateParams;
    type Output = SaveOutput;

    const META: CommandMeta = meta(
        text!("firestore.queries.duplicate"),
        key!("Duplicate a saved query"),
        key!("Saves a copy of a saved query under another name."),
    );

    fn run<'a>(
        &'a self,
        params: DuplicateParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SaveOutput, Error>> {
        Box::pin(async move {
            let name = query_name(&params.name)?;
            let mut slot = open(&context).await?;
            let saved = saved(&context, &mut slot).await?;
            let query = find(&saved, &params.id)?;
            let own = read_kept(&query.query)
                .ok()
                .and_then(|query| query.database);
            let (_, _, book) = slot.connections()?;
            let new = New {
                databases: database_use(book, &query.scope, own.as_deref(), None),
                name,
                folder: Some(query.folder),
                scope: query.scope,
                target: query.target,
                text: query.query,
                replace: false,
            };
            save_new(&context, &mut slot, &saved, new).await
        })
    }
}

// ----- firestore.queries.delete ----------------------------------------------------------------

/// What a deletion of saved queries returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DeleteOutput {
    /// How many saved queries were deleted.
    pub removed: usize,
}

/// `firestore.queries.delete` (SEC-124): the confirmation is the saved query's name.
#[derive(Clone, Copy, Debug, Default)]
pub struct Delete;

impl Command for Delete {
    type Params = IdParams;
    type Output = DeleteOutput;

    const META: CommandMeta = CommandMeta {
        confirm: Confirm::Required,
        // A local command that requires a confirmation (ARC-039).
        interactive_only: true,
        ..meta(
            text!("firestore.queries.delete"),
            key!("Delete a saved query"),
            key!("Deletes one saved query."),
        )
    };

    fn confirmation<'a>(
        &'a self,
        params: &'a IdParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let query = find(&saved(context, &mut slot).await?, &params.id)?;
            Ok(Some(Confirmation {
                text: ConfirmText::Typed {
                    kind: text!("query_name"),
                    text: query.name,
                },
                facts: deletion_facts(context, &mut slot).await?,
            }))
        })
    }

    fn run<'a>(
        &'a self,
        params: IdParams,
        context: Context,
    ) -> BoxFuture<'a, Result<DeleteOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let query = find(&saved(&context, &mut slot).await?, &params.id)?;
            delete(&context, &mut slot, &[query.id]).await?;
            Ok(DeleteOutput { removed: 1 })
        })
    }
}

// ----- firestore.query_folders.move ----------------------------------------------------------

/// `firestore.query_folders.move`: renames a folder, or moves it into another, with everything
/// in it.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveFolderParams {
    /// The folder.
    pub folder: String,
    /// What it is called from now on, with the folders it lies in; empty to take its queries out
    /// of it. A folder that exists already takes them in.
    pub to: String,
}

impl fmt::Debug for MoveFolderParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MoveFolderParams").finish_non_exhaustive()
    }
}

/// What `firestore.query_folders.move` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MoveFolderOutput {
    /// How many saved queries moved.
    pub moved: usize,
}

/// `firestore.query_folders.move` (FS-056).
#[derive(Clone, Copy, Debug, Default)]
pub struct MoveFolder;

/// The saved queries in `folder` and in the folders within it.
pub(crate) fn in_folder(saved: Saved, folder: &str) -> Result<Vec<SavedQuery>, Error> {
    let found: Vec<SavedQuery> = saved
        .queries
        .into_iter()
        .filter(|query| is_within(&query.folder, folder))
        .collect();
    if found.is_empty() {
        return Err(Error::new(Category::NotFound, FOLDER_NOT_FOUND));
    }
    Ok(found)
}

impl Command for MoveFolder {
    type Params = MoveFolderParams;
    type Output = MoveFolderOutput;

    const META: CommandMeta = meta(
        text!("firestore.query_folders.move"),
        key!("Move a folder of saved queries"),
        key!("Renames a folder of saved queries, or moves it, with everything in it."),
    );

    fn run<'a>(
        &'a self,
        params: MoveFolderParams,
        context: Context,
    ) -> BoxFuture<'a, Result<MoveFolderOutput, Error>> {
        Box::pin(async move {
            let folder = some_folder(&params.folder)?;
            let to = new_folder(&params.to)?;
            if to != folder && is_within(&to, &folder) {
                return Err(folder_invalid(text!("into_itself")));
            }
            let mut slot = context.hold(StoreNeed::Open).await?;
            let mut moving = in_folder(saved(&context, &mut slot).await?, &folder)?;
            for query in &mut moving {
                let rest = query.folder.strip_prefix(folder.as_str()).unwrap_or("");
                let moved = format!("{to}{rest}");
                query.folder = folder_name(moved.trim_start_matches('/'))?;
            }
            let moved = moving.len();
            put(&context, &mut slot, moving).await?;
            Ok(MoveFolderOutput { moved })
        })
    }
}

// ----- firestore.query_folders.delete --------------------------------------------------------

/// `firestore.query_folders.delete`: the confirmation is the folder, as the listing shows it.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteFolderParams {
    /// The folder.
    pub folder: String,
}

impl fmt::Debug for DeleteFolderParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeleteFolderParams").finish_non_exhaustive()
    }
}

/// `firestore.query_folders.delete` (SEC-124): deletes the saved queries of a folder and of the
/// folders within it.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeleteFolder;

/// What deleting `folder` removes, with `count` saved queries in it.
async fn folder_question(
    folder: String,
    count: usize,
    context: &Context,
    slot: &mut Slot,
) -> Result<Confirmation, Error> {
    let mut facts = vec![(text!("queries"), count.into())];
    facts.extend(deletion_facts(context, slot).await?);
    Ok(Confirmation {
        text: ConfirmText::Typed {
            kind: text!("folder_name"),
            text: folder,
        },
        facts,
    })
}

impl Command for DeleteFolder {
    type Params = DeleteFolderParams;
    type Output = DeleteOutput;

    const META: CommandMeta = CommandMeta {
        confirm: Confirm::Required,
        interactive_only: true,
        ..meta(
            text!("firestore.query_folders.delete"),
            key!("Delete a folder of saved queries"),
            key!("Deletes every saved query of a folder and of the folders in it."),
        )
    };

    fn confirmation<'a>(
        &'a self,
        params: &'a DeleteFolderParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let folder = some_folder(&params.folder)?;
            let mut slot = context.hold(StoreNeed::Open).await?;
            let found = in_folder(saved(context, &mut slot).await?, &folder)?.len();
            folder_question(folder, found, context, &mut slot)
                .await
                .map(Some)
        })
    }

    fn run<'a>(
        &'a self,
        params: DeleteFolderParams,
        context: Context,
    ) -> BoxFuture<'a, Result<DeleteOutput, Error>> {
        Box::pin(async move {
            let folder = some_folder(&params.folder)?;
            let mut slot = context.hold(StoreNeed::Open).await?;
            let gone: Vec<RecordId> = in_folder(saved(&context, &mut slot).await?, &folder)?
                .into_iter()
                .map(|query| query.id)
                .collect();
            // A query that came into the folder since the user was asked is not deleted unseen.
            if context.given().shown().is_some() {
                let question = folder_question(folder, gone.len(), &context, &mut slot).await?;
                still_as_shown(&context, question)?;
            }
            delete(&context, &mut slot, &gone).await?;
            Ok(DeleteOutput {
                removed: gone.len(),
            })
        })
    }
}

// ----- firestore.queries.export ----------------------------------------------------------------

/// What `firestore.queries.export` returns.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ExportOutput {
    /// The file's contents: the query JSON of FS-303, in UTF-8, indented. The caller writes it
    /// where the user chose.
    pub contents: String,
}

impl fmt::Debug for ExportOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportOutput").finish_non_exhaustive()
    }
}

/// `firestore.queries.export` (FS-214, FS-303).
#[derive(Clone, Copy, Debug, Default)]
pub struct Export;

impl Command for Export {
    type Params = IdParams;
    type Output = ExportOutput;

    const META: CommandMeta = meta(
        text!("firestore.queries.export"),
        key!("Export a saved query"),
        key!("Gives a saved query as the query JSON a file holds."),
    );

    fn run<'a>(
        &'a self,
        params: IdParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ExportOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let query = find(&saved(&context, &mut slot).await?, &params.id)?;
            drop(slot);
            let mut contents = write_query(&read_kept(&query.query)?, Style::Indented);
            contents.push('\n');
            // A file above the format's limit could not be opened again: such a query is given
            // without the white space (FS-214).
            if contents.len() > MAX_QUERY_BYTES {
                contents = query.query;
            }
            Ok(ExportOutput { contents })
        })
    }
}

// ----- firestore.queries.import ----------------------------------------------------------------

/// `firestore.queries.import`: saves the query a file or the clipboard holds.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    /// The text: FireCraft's query JSON (FS-303), or, for a scope of one connection or one
    /// database, a REST `structuredQuery` or `runQuery` body too (FS-210). Reading the file is the
    /// caller's.
    pub contents: String,
    /// The name it is saved under.
    pub name: String,
    /// The folder it is kept in.
    #[serde(default)]
    pub folder: Option<String>,
    /// Where it runs.
    pub scope: ScopeParams,
    /// Which database is kept when the scope is one database and the text names another: `scope`
    /// or `query`. Such an import is refused when this is not given.
    #[serde(default)]
    pub keep_database: Option<KeepDatabase>,
    /// Replaces the saved query of the scope that has the name already.
    #[serde(default)]
    pub replace: bool,
}

impl fmt::Debug for ImportParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportParams")
            .field("bytes", &self.contents.len())
            .field("scope", &self.scope)
            .field("replace", &self.replace)
            .finish_non_exhaustive()
    }
}

/// One part of a refused text (FS-210): where it is, and the rule it breaks; never a value.
#[derive(Clone, PartialEq, Eq, Serialize)]
struct PartView {
    place: String,
    rule: &'static str,
}

/// What a refused text or query is refused for, for the screen: delivered as one partial result
/// before the command fails, because an error holds no name.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
struct TextRefusal {
    parts: Vec<PartView>,
    /// How many more parts there are.
    parts_more: usize,
    /// The other project a `parent` names.
    project: Option<Shown>,
    /// The database of the scope and the other one the query names.
    databases: Option<Differing>,
}

#[derive(Serialize)]
struct TextRefused<'a> {
    refusal: &'a TextRefusal,
}

fn place_text(place: &[Step]) -> String {
    let mut text = String::new();
    for step in place {
        match step {
            Step::Member(name) => {
                if !text.is_empty() {
                    text.push('.');
                }
                text.push_str(name);
            }
            Step::Index(index) => text.push_str(&format!("[{index}]")),
        }
        if text.chars().count() > MAX_PLACE_CHARACTERS {
            break;
        }
    }
    Shown::of(&text).shown
}

/// The names a refusal has for the screen, if it has any.
fn text_refusal(error: &QueryTextError) -> Option<TextRefusal> {
    match error {
        QueryTextError::Parts { parts, more } => Some(TextRefusal {
            parts: parts
                .iter()
                .map(|part| PartView {
                    place: place_text(&part.place),
                    rule: part.rule.name().as_str(),
                })
                .collect(),
            parts_more: *more,
            ..TextRefusal::default()
        }),
        QueryTextError::OtherProject { project } => Some(TextRefusal {
            project: Some(Shown::of(project)),
            ..TextRefusal::default()
        }),
        QueryTextError::Read(_)
        | QueryTextError::NewerVersion { .. }
        | QueryTextError::ConsoleAddress => None,
    }
}

/// The one database a REST body's `parent` is read against: that of a scope of one connection or
/// one database.
fn only_database(book: &Book, scope: &QueryScope) -> Option<DatabaseName> {
    let (id, database) = match scope {
        QueryScope::Connection(id) => (id, None),
        QueryScope::Databases(databases) => match databases.as_slice() {
            [entry] => (&entry.connection_id, Some(entry.database_id.as_str())),
            _ => return None,
        },
        QueryScope::All => return None,
    };
    let record = &book.get(id)?.record;
    DatabaseName::new(
        &record.project_id,
        database.unwrap_or(&record.default_database),
    )
}

/// `firestore.queries.import` (FS-210, FS-214, FS-303).
#[derive(Clone, Copy, Debug, Default)]
pub struct Import;

impl Command for Import {
    type Params = ImportParams;
    type Output = SaveOutput;

    const META: CommandMeta = meta(
        text!("firestore.queries.import"),
        key!("Import a query"),
        key!("Saves the query that a file or a pasted text holds."),
    );

    fn run<'a>(
        &'a self,
        params: ImportParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SaveOutput, Error>> {
        Box::pin(async move {
            let name = query_name(&params.name)?;
            let folder = params.folder.as_deref().map(new_folder).transpose()?;
            let mut slot = open(&context).await?;
            let (_, _, book) = slot.connections()?;
            let mut scope = stored_scope(book, &params.scope, context.given())?;
            let bytes = params.contents.as_bytes();
            let read = match only_database(book, &scope) {
                Some(database) => read_pasted(bytes, &database),
                None => read_query(bytes),
            };
            let mut query = match read {
                Ok(query) => query,
                Err(error) => {
                    drop(slot);
                    if let Some(refusal) = text_refusal(&error) {
                        context
                            .partial_result(&TextRefused { refusal: &refusal })
                            .await?;
                    }
                    return Err(error.to_error());
                }
            };
            if let Some(databases) = settle(&mut scope, &mut query, params.keep_database) {
                drop(slot);
                return Err(database_differs(&context, databases).await);
            }
            let new = New {
                name,
                folder,
                target: stored_target(&query),
                text: kept_text(&query)?,
                databases: database_use(book, &scope, query.database.as_deref(), None),
                scope,
                replace: params.replace,
            };
            let saved = saved(&context, &mut slot).await?;
            save_new(&context, &mut slot, &saved, new).await
        })
    }
}

// ----- firestore.queries.run -------------------------------------------------------------------

/// `firestore.queries.run`: runs a saved query where its scope says, with the answers it asks for.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunParams {
    /// The saved query's ID.
    pub id: String,
    /// The connection to run it on: needed for a query of every connection, and one of the scope's
    /// for any other. A query of a set of databases runs on each of them when this is not given.
    #[serde(default)]
    pub connection: Option<String>,
    /// The database ID on `connection`; the query's own, or the connection's default database,
    /// when not given. Needed when the scope is one database and the query names another.
    #[serde(default)]
    pub database: Option<String>,
    /// The answers to its parameters and wildcards (FS-057).
    #[serde(default)]
    pub answers: AnswersParams,
    /// As `firestore.documents.query` takes it.
    #[serde(default)]
    pub page_size: Option<u32>,
    /// As `firestore.documents.query` takes it.
    #[serde(default)]
    pub loaded: u64,
    /// As `firestore.documents.query` takes it.
    #[serde(default)]
    pub after: Option<String>,
    /// As `firestore.documents.query` takes it.
    #[serde(default)]
    pub read_time: Option<String>,
    /// The call is a run of the query, which the query history records (FS-055).
    #[serde(default, rename = "recordHistory")]
    pub record_history: bool,
}

impl fmt::Debug for RunParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunParams")
            .field("id", &self.id)
            .field("page_size", &self.page_size)
            .field("loaded", &self.loaded)
            .field("after", &self.after.is_some())
            .field("record_history", &self.record_history)
            .finish_non_exhaustive()
    }
}

/// What `firestore.queries.run` returns: one of `page`, `aggregate` and `targets`.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct RunOutput {
    /// The connection it ran on, when it ran on one: give it back for the next page.
    pub connection: Option<String>,
    /// The database it ran on, when it ran on one: the one given, the scope's, the query's own or
    /// the connection's default.
    pub database: Option<String>,
    /// The database the query names, when it did not run there or ran elsewhere too.
    pub overridden: Option<String>,
    /// The page a query of documents read, as `firestore.documents.query` gives it.
    pub page: Option<PageOutput>,
    /// The results of an aggregation, as `firestore.documents.aggregate` gives them.
    pub aggregate: Option<AggregateOutput>,
    /// The targets of a run on several databases, as `firestore.queries.run_many` gives them.
    pub targets: Option<RunManyOutput>,
    /// The databases of the scope that were passed over, with the reason (FS-212).
    pub skipped: Vec<DatabaseView>,
}

/// `firestore.queries.run` (FS-056, FS-057, FS-212).
#[derive(Clone, Copy, Debug, Default)]
pub struct Run;

/// What a run of a saved query calls.
enum Call {
    Page(QueryParams),
    Aggregate(AggregateParams),
    Many(RunManyParams),
}

struct Plan {
    call: Call,
    /// The database the query names, when it does not run there or runs elsewhere too.
    overridden: Option<String>,
    skipped: Vec<DatabaseView>,
}

/// Where a saved query runs: a connection and, when known, a database.
type Target = (RecordId, Option<String>);

fn target_missing(rule: StaticText) -> Error {
    Error::new(Category::InvalidInput, TARGET_MISSING).with_fact(text!("rule"), rule)
}

/// The refusal of a run outside a scope, naming its kind and how many databases it holds
/// (FS-212). The listing names each of them; an error holds no name.
fn out_of_scope(scope: StaticText, databases: Option<usize>) -> Error {
    let error = Error::new(Category::InvalidInput, OUT_OF_SCOPE).with_fact(text!("scope"), scope);
    match databases {
        Some(count) => error.with_fact(text!("databases"), count),
        None => error,
    }
}

/// Where a saved query of `scope` runs when `connection` and `database` are given: the targets,
/// each a connection and, when known, a database, and what is passed over.
fn targets(
    book: &Book,
    scope: &QueryScope,
    query: &Query,
    connection: Option<&str>,
    database: Option<&str>,
) -> Result<(Vec<Target>, Vec<DatabaseView>), Error> {
    let connection = connection.map(parse_id).transpose()?;
    if database.is_some() && connection.is_none() {
        return Err(target_missing(text!("connection_missing")));
    }
    let given = database.map(str::to_owned);
    // Without a database: the query's own, or the connection's default one.
    let used = |id: &RecordId, given: Option<String>| {
        given
            .or_else(|| query.database.clone())
            .or_else(|| default_of(book, id))
    };
    match (scope, connection) {
        (QueryScope::All, None) => Err(target_missing(text!("connection_missing"))),
        (QueryScope::All, Some(id)) => {
            let database = used(&id, given);
            Ok((vec![(id, database)], Vec::new()))
        }
        (QueryScope::Connection(own), given_id) => {
            if given_id.is_some_and(|id| id != *own) {
                return Err(out_of_scope(text!("connection"), None));
            }
            if book.get(own).is_none() {
                return Err(target_missing(text!("connection_unknown")));
            }
            Ok((vec![(own.clone(), used(own, given))], Vec::new()))
        }
        (QueryScope::Databases(databases), Some(id)) => {
            let refused = || out_of_scope(text!("databases"), Some(databases.len()));
            let own: Vec<&DatabaseRef> = databases
                .iter()
                .filter(|entry| entry.connection_id == id)
                .collect();
            // Without a database: the only one of the scope on that connection, or the one the
            // query would run on.
            let entry = match (given.as_deref(), own.as_slice()) {
                (None, [only]) => *only,
                (given, _) => {
                    let default = book
                        .get(&id)
                        .map(|held| held.record.default_database.as_str());
                    let database = given.or(query.database.as_deref()).or(default);
                    own.iter()
                        .find(|entry| Some(entry.database_id.as_str()) == database)
                        .ok_or_else(refused)?
                }
            };
            match database_view(book, entry).unresolved {
                None => Ok((vec![(id, Some(entry.database_id.clone()))], Vec::new())),
                Some(PROJECT_CHANGED) => Err(target_missing(text!("project_changed"))),
                Some(_) => Err(target_missing(text!("connection_unknown"))),
            }
        }
        (QueryScope::Databases(databases), None) => {
            let (resolved, skipped): (Vec<_>, Vec<_>) = databases
                .iter()
                .map(|entry| (entry, database_view(book, entry)))
                .partition(|(_, view)| view.unresolved.is_none());
            if resolved.is_empty() {
                return Err(target_missing(text!("unresolved"))
                    .with_fact(text!("databases"), databases.len()));
            }
            Ok((
                resolved
                    .into_iter()
                    .map(|(entry, _)| {
                        (entry.connection_id.clone(), Some(entry.database_id.clone()))
                    })
                    .collect(),
                skipped.into_iter().map(|(_, view)| view).collect(),
            ))
        }
    }
}

/// What the call `params` runs, checked against the saved query's scope (FS-212).
async fn plan(context: &Context, params: &RunParams) -> Result<Plan, Error> {
    let mut slot = open(context).await?;
    let saved = find(&saved(context, &mut slot).await?, &params.id)?;
    let query = read_kept(&saved.query)?;
    let (_, _, book) = slot.connections()?;
    let (targets, skipped) = targets(
        book,
        &saved.scope,
        &query,
        params.connection.as_deref(),
        params.database.as_deref(),
    )?;
    // The scope and the query name two databases, and the caller chose neither.
    if params.database.is_none()
        && let Some(databases) = differing(&saved.scope, query.database.as_deref())
    {
        drop(slot);
        return Err(database_differs(context, databases).await);
    }
    let overridden = overridden(
        query.database.as_deref(),
        targets.iter().map(|(_, database)| database.as_deref()),
    );
    let text = Value::String(saved.query);
    let cursor = |rule| {
        Err(Error::new(Category::InvalidInput, CURSOR_INVALID).with_fact(text!("rule"), rule))
    };
    let paged = params.loaded > 0 || params.after.is_some();
    let call = match targets.as_slice() {
        [(connection, database)] => {
            let connection = connection.as_str().to_owned();
            let database = database.clone();
            if query.aggregations.is_empty() {
                Call::Page(QueryParams {
                    connection,
                    database,
                    query: text,
                    answers: params.answers.clone(),
                    place: PlaceParams::default(),
                    page_size: params.page_size,
                    loaded: params.loaded,
                    after: params.after.clone(),
                    read_time: params.read_time.clone(),
                    record_history: params.record_history,
                })
            } else {
                // An aggregation has no pages.
                if paged || params.page_size.is_some() {
                    return cursor(text!("aggregation"));
                }
                Call::Aggregate(AggregateParams {
                    connection,
                    database,
                    query: text,
                    answers: params.answers.clone(),
                    place: PlaceParams::default(),
                    read_time: params.read_time.clone(),
                    record_history: params.record_history,
                })
            }
        }
        several => {
            // Each target of a run on several is paged on its own (FS-211).
            if paged || params.read_time.is_some() {
                return cursor(text!("several_targets"));
            }
            Call::Many(RunManyParams {
                query: text,
                answers: params.answers.clone(),
                targets: several
                    .iter()
                    .map(|(connection, database)| TargetParams {
                        connection: connection.as_str().to_owned(),
                        database: database.clone(),
                        collection: None,
                        collection_group: None,
                        parent: None,
                        documents: None,
                        record_history: None,
                    })
                    .collect(),
                page_size: params.page_size,
                record_history: params.record_history,
            })
        }
    };
    Ok(Plan {
        call,
        overridden,
        skipped,
    })
}

impl Command for Run {
    type Params = RunParams;
    type Output = RunOutput;

    const META: CommandMeta = read_meta(
        text!("firestore.queries.run"),
        key!("Run a saved query"),
        key!("Runs a saved query where its scope says, with the values it asks for."),
        Scope::Resource,
    );

    fn connection(params: &RunParams) -> Option<&str> {
        params.connection.as_deref()
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a RunParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            match plan(context, params).await?.call {
                Call::Page(params) => RunQuery.confirmation(&params, context).await,
                Call::Aggregate(params) => Aggregate.confirmation(&params, context).await,
                Call::Many(params) => RunMany.confirmation(&params, context).await,
            }
        })
    }

    fn run<'a>(
        &'a self,
        params: RunParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RunOutput, Error>> {
        Box::pin(async move {
            let Plan {
                call,
                overridden,
                skipped,
            } = plan(&context, &params).await?;
            let mut output = RunOutput {
                connection: None,
                database: None,
                overridden,
                page: None,
                aggregate: None,
                targets: None,
                skipped,
            };
            match call {
                Call::Page(params) => {
                    output.connection = Some(params.connection.clone());
                    output.database = params.database.clone();
                    output.page = Some(RunQuery.run(params, context).await?);
                }
                Call::Aggregate(params) => {
                    output.connection = Some(params.connection.clone());
                    output.database = params.database.clone();
                    output.aggregate = Some(Aggregate.run(params, context).await?);
                }
                Call::Many(params) => {
                    output.targets = Some(RunMany.run(params, context).await?);
                }
            }
            Ok(output)
        })
    }
}
