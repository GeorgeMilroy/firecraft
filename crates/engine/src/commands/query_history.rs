//! The query history (spec 007, section 9; FS-055): `firestore.history.list`, `.get`, `.delete`
//! and `.clear`. The runs are recorded by [`crate::firestore::record_query_run`], and an entry is
//! saved as a query by `firestore.queries.save` with its number.
//!
//! An entry is named by the sequence number the store gave it, which is never given again
//! (LOC-072). The listing gives the newest first by that number: a run equal to the newest entry
//! of its connection and database updates the time of the entry in its place, so an entry's time
//! never passes that of a later entry of the same connection and database.
//!
//! The queries, the values given with them and the document IDs may be a project's data: they are
//! in the results only, never in an error, a fact or a `Debug` form (SEC-091).

use std::collections::BTreeMap;
use std::fmt;

use firecraft_i18n::key;
use firecraft_model::firestore::query::Query;
use firecraft_model::{
    Category, Confirm, Effect, Error, ErrorCode, RunsAs, Scope, StaticText, Undo, UtcTime,
    error_code, text,
};
use firecraft_ports::BoxFuture;
use firecraft_store::queries::{HistoryEntry, QueryHistory};
use firecraft_store::records::RecordId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::connections::{open, saved as saved_connection};
use super::saved_queries::{
    QueryView, deletion_facts, kept_in, limit_of, list_invalid, page_of, query_holds, query_view,
    read_kept, search_of, session_only, still_as_shown, value_text_holds,
};
use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::connections::Book;
use crate::connections::view::parse_id;
use crate::local::Slot;
use crate::local::queries::History;
use crate::spec::{CommandMeta, StoreNeed};

/// The code of a history entry that is not kept.
pub const NOT_FOUND: ErrorCode = error_code!("queries.history_not_found");
/// The longest query text the listing gives with its entry; `firestore.history.get` gives any.
pub const MAX_LISTED_TEXT: usize = 4_096;

const fn meta(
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

async fn history(context: &Context, slot: &mut Slot) -> Result<History, Error> {
    let store = kept_in(context, slot)?.map(|store| &*store);
    context.local().queries.history(store).await
}

/// The entry `number`, or the refusal of one that is not kept.
async fn entry(context: &Context, slot: &mut Slot, number: u64) -> Result<HistoryEntry, Error> {
    let store = kept_in(context, slot)?.map(|store| &*store);
    context
        .local()
        .queries
        .entry(store, number)
        .await?
        .ok_or_else(|| Error::new(Category::NotFound, NOT_FOUND))
}

// ----- firestore.history.list ------------------------------------------------------------------

/// `firestore.history.list`: the runs of queries, the newest first, a page at a time.
#[derive(Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// Only the runs on this connection.
    #[serde(default)]
    pub connection: Option<String>,
    /// With `connection`, only the runs on this database of it.
    #[serde(default)]
    pub database: Option<String>,
    /// Only the runs whose target, fields or values hold this text, in any case; at most 256
    /// characters.
    #[serde(default)]
    pub search: Option<String>,
    /// How many to list, from 1 to 200; 50 when not given.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Only the entries older than this one: the previous result's `next`.
    #[serde(default)]
    pub before: Option<u64>,
}

impl fmt::Debug for ListParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListParams")
            .field("limit", &self.limit)
            .field("before", &self.before)
            .finish_non_exhaustive()
    }
}

/// One run.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EntryView {
    /// The entry's number.
    pub entry: u64,
    /// The connection's ID.
    pub connection: String,
    /// The connection is still saved.
    pub connection_saved: bool,
    /// The database ID.
    pub database: String,
    /// When it was run, last when it was run again unchanged.
    pub time: String,
    /// What the query reads and asks for.
    pub query: QueryView,
    /// The query JSON (FS-303) as its text, when it is at most 4,096 bytes long.
    pub text: Option<String>,
}

impl fmt::Debug for EntryView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntryView")
            .field("entry", &self.entry)
            .field("query", &self.query)
            .finish_non_exhaustive()
    }
}

fn entry_view(
    book: &Book,
    number: u64,
    entry: &HistoryEntry,
    read: &Result<Query, Error>,
) -> EntryView {
    EntryView {
        entry: number,
        connection: entry.connection_id.as_str().to_owned(),
        connection_saved: book.get(&entry.connection_id).is_some(),
        database: entry.database_id.clone(),
        time: UtcTime::from_millis_since_epoch(entry.time).to_string(),
        query: query_view(read),
        text: (entry.query.len() <= MAX_LISTED_TEXT).then(|| entry.query.clone()),
    }
}

/// What `firestore.history.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListOutput {
    /// This page of the runs, the newest first.
    pub entries: Vec<EntryView>,
    /// How many match in all, from the first page on.
    pub total: usize,
    /// Give it back as `before` for the next page; none at the end.
    pub next: Option<u64>,
    /// How many entries cannot be read (LOC-015).
    pub unreadable: u64,
    /// The history is kept for this session only (SEC-079).
    pub session_only: bool,
}

/// `firestore.history.list` (FS-055).
#[derive(Clone, Copy, Debug, Default)]
pub struct List;

/// Whether `entry` holds `search`, in lower case.
fn holds(entry: &HistoryEntry, search: &str) -> bool {
    entry.database_id.to_lowercase().contains(search)
        || entry
            .wildcards
            .values()
            .any(|id| id.to_lowercase().contains(search))
        || entry
            .parameters
            .values()
            .any(|value| value_text_holds(value, search))
        || read_kept(&entry.query).is_ok_and(|query| query_holds(&query, search))
}

impl Command for List {
    type Params = ListParams;
    type Output = ListOutput;

    const META: CommandMeta = meta(
        text!("firestore.history.list"),
        key!("List the query history"),
        key!("Lists the queries that were run, the newest first, or those a search finds."),
    );

    fn run<'a>(
        &'a self,
        params: ListParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ListOutput, Error>> {
        Box::pin(async move {
            let limit = limit_of(params.limit)?;
            let search = search_of(params.search.as_deref())?;
            let connection = params.connection.as_deref().map(parse_id).transpose()?;
            if params.database.is_some() && connection.is_none() {
                return Err(list_invalid(text!("database_without_connection")));
            }
            let mut slot = open(&context).await?;
            let History {
                mut entries,
                unreadable,
            } = history(&context, &mut slot).await?;
            entries.retain(|(_, entry)| {
                connection
                    .as_ref()
                    .is_none_or(|id| entry.connection_id == *id)
                    && params
                        .database
                        .as_ref()
                        .is_none_or(|database| entry.database_id == *database)
                    && search.as_deref().is_none_or(|search| holds(entry, search))
            });
            let (_, _, book) = slot.connections()?;
            let (page, more) = page_of(
                entries
                    .iter()
                    .rev()
                    .filter(|(number, _)| params.before.is_none_or(|before| *number < before))
                    .map(|(number, entry)| {
                        entry_view(book, *number, entry, &read_kept(&entry.query))
                    }),
                limit,
            );
            Ok(ListOutput {
                next: page.last().filter(|_| more).map(|last| last.entry),
                entries: page,
                total: entries.len(),
                unreadable,
                session_only: session_only(&context),
            })
        })
    }
}

// ----- firestore.history.get -------------------------------------------------------------------

/// A command on one entry: `{"entry": 12}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntryParams {
    /// The entry's number.
    pub entry: u64,
}

/// The answers a run was given, as every command that runs a query takes them back.
#[derive(Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AnswersView {
    /// Each parameter's value by its name, as the text of its REST JSON.
    pub values: BTreeMap<String, String>,
    /// Each wildcard's document ID by its name.
    pub wildcards: BTreeMap<String, String>,
}

/// What `firestore.history.get` returns.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GetOutput {
    /// The run.
    pub run: EntryView,
    /// Its query JSON (FS-303), as its text.
    pub text: String,
    /// The values given when it ran.
    pub answers: AnswersView,
}

impl fmt::Debug for GetOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GetOutput")
            .field("run", &self.run)
            .finish_non_exhaustive()
    }
}

/// `firestore.history.get` (FS-055).
#[derive(Clone, Copy, Debug, Default)]
pub struct Get;

impl Command for Get {
    type Params = EntryParams;
    type Output = GetOutput;

    const META: CommandMeta = meta(
        text!("firestore.history.get"),
        key!("Show an entry of the query history"),
        key!("Shows one run of a query with its query JSON and the values it was given."),
    );

    fn run<'a>(
        &'a self,
        params: EntryParams,
        context: Context,
    ) -> BoxFuture<'a, Result<GetOutput, Error>> {
        Box::pin(async move {
            let mut slot = open(&context).await?;
            let entry = entry(&context, &mut slot, params.entry).await?;
            let (_, _, book) = slot.connections()?;
            Ok(GetOutput {
                run: entry_view(book, params.entry, &entry, &read_kept(&entry.query)),
                text: entry.query,
                answers: AnswersView {
                    values: entry.parameters,
                    wildcards: entry.wildcards,
                },
            })
        })
    }
}

// ----- firestore.history.delete ----------------------------------------------------------------

/// What a deletion from the history returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemovedOutput {
    /// How many entries were deleted.
    pub removed: u64,
}

/// `firestore.history.delete` (SEC-124): the confirmation is the entry's number.
#[derive(Clone, Copy, Debug, Default)]
pub struct Delete;

impl Command for Delete {
    type Params = EntryParams;
    type Output = RemovedOutput;

    const META: CommandMeta = CommandMeta {
        confirm: Confirm::Required,
        // A local command that requires a confirmation (ARC-039).
        interactive_only: true,
        ..meta(
            text!("firestore.history.delete"),
            key!("Delete an entry of the query history"),
            key!("Deletes one run from the query history."),
        )
    };

    fn confirmation<'a>(
        &'a self,
        params: &'a EntryParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            entry(context, &mut slot, params.entry).await?;
            Ok(Some(Confirmation {
                text: ConfirmText::Typed {
                    kind: text!("history_entry"),
                    text: params.entry.to_string(),
                },
                facts: deletion_facts(context, &mut slot).await?,
            }))
        })
    }

    fn run<'a>(
        &'a self,
        params: EntryParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RemovedOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            entry(&context, &mut slot, params.entry).await?;
            let store = kept_in(&context, &mut slot)?;
            context
                .local()
                .queries
                .delete_history(store, &[params.entry])
                .await?;
            Ok(RemovedOutput { removed: 1 })
        })
    }
}

// ----- firestore.history.clear -----------------------------------------------------------------

/// `firestore.history.clear`: of one connection, or in full (FS-055).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClearParams {
    /// Only the runs on this connection. The confirmation is then its name, and `query_history`
    /// otherwise.
    #[serde(default)]
    pub connection: Option<String>,
}

/// `firestore.history.clear` (FS-055, SEC-124). Below the root of a web origin it clears the
/// session's history only: the stored one is the app's at the root (SEC-079).
#[derive(Clone, Copy, Debug, Default)]
pub struct Clear;

/// The numbers of the entries of `connection`.
async fn of_connection(
    context: &Context,
    slot: &mut Slot,
    connection: &RecordId,
) -> Result<Vec<u64>, Error> {
    Ok(history(context, slot)
        .await?
        .entries
        .into_iter()
        .filter(|(_, entry)| entry.connection_id == *connection)
        .map(|(number, _)| number)
        .collect())
}

/// What clearing removes.
async fn clear_question(
    params: &ClearParams,
    context: &Context,
    slot: &mut Slot,
) -> Result<Confirmation, Error> {
    let (text, entries) = match &params.connection {
        Some(id) => {
            let id = parse_id(id)?;
            let name = saved_connection(slot, &id)?.record.name;
            let entries = of_connection(context, slot, &id).await?.len();
            (
                ConfirmText::ConnectionName(name),
                u64::try_from(entries).unwrap_or(u64::MAX),
            )
        }
        None => {
            let kept = history(context, slot).await?;
            (
                ConfirmText::Fixed(text!("query_history")),
                u64::try_from(kept.entries.len())
                    .unwrap_or(u64::MAX)
                    .saturating_add(kept.unreadable),
            )
        }
    };
    let mut facts = vec![(text!("entries"), entries.into())];
    facts.extend(deletion_facts(context, slot).await?);
    Ok(Confirmation { text, facts })
}

impl Command for Clear {
    type Params = ClearParams;
    type Output = RemovedOutput;

    const META: CommandMeta = CommandMeta {
        confirm: Confirm::Required,
        interactive_only: true,
        ..meta(
            text!("firestore.history.clear"),
            key!("Clear the query history"),
            key!("Deletes the query history of one connection, or all of it."),
        )
    };

    fn confirmation<'a>(
        &'a self,
        params: &'a ClearParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let mut slot = open(context).await?;
            clear_question(params, context, &mut slot).await.map(Some)
        })
    }

    fn run<'a>(
        &'a self,
        params: ClearParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RemovedOutput, Error>> {
        Box::pin(async move {
            let mut slot = open(&context).await?;
            // A run that was noted since the user was asked is not cleared unseen.
            if context.given().shown().is_some() {
                let question = clear_question(&params, &context, &mut slot).await?;
                still_as_shown(&context, question)?;
            }
            let queries = &context.local().queries;
            if let Some(id) = &params.connection {
                let id = parse_id(id)?;
                saved_connection(&mut slot, &id)?;
                let gone = of_connection(&context, &mut slot, &id).await?;
                let store = kept_in(&context, &mut slot)?;
                queries.delete_history(store, &gone).await?;
                return Ok(RemovedOutput {
                    removed: u64::try_from(gone.len()).unwrap_or(u64::MAX),
                });
            }
            let removed = match kept_in(&context, &mut slot)? {
                Some(store) => store.clear::<QueryHistory>().await?,
                None => queries.clear_history(),
            };
            drop(slot);
            context
                .local()
                .changed(|changes| _ = changes.cleared.insert("query_history"));
            Ok(RemovedOutput { removed })
        })
    }
}
