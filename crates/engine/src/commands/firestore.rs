//! The Firestore read commands of M2 (spec 007, section 9; FS-160): `firestore.databases.list`,
//! `firestore.collections.list`, `firestore.documents.list` and `firestore.documents.get`.
//!
//! Each reaches its connection through [`crate::firestore::reach`], sends its requests through
//! the runner it gives, reports what it read to the meter (FS-140, FS-142) and returns documents
//! as Typed JSON, written by the model's writer (spec 011, "Typed JSON"). What they return is
//! remote data: it goes into the answer only, never into an error, a log line or a fact
//! (SEC-091); the engine logs a command's ID, effect, duration and error code alone (ARC-081).

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use firecraft_clients::firestore::{
    COLLECTION_PAGE_SIZE, Counts, Entry, FirestoreError, Listing as Documents, ReadWatch,
    batch_get_watched, list_collection_ids, list_databases, list_watched,
};
use firecraft_i18n::key;
use firecraft_model::firestore::{CollectionPath, DatabaseName, Document, Timestamp};
use firecraft_model::json;
use firecraft_model::{Confirm, Effect, Error, RunsAs, Scope, StaticText, Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::records::DEFAULT_DATABASE;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::command::{Command, Confirmation, Context};
use crate::commands::firestore_queries::settings_of;
use crate::commands::projects::ListingRefused;
use crate::connections::view::{ReportFor, remedy_report};
use crate::firestore::databases::{DatabaseView, Unsupported, console_address, judge_listed};
use crate::firestore::queries::{ReadAsk, large_read_allowed, large_read_asked};
use crate::firestore::{
    CountOnDrop, Reach, collection_path, document_path, page_size, path_key, reach,
    remember_known_names, token,
};
use crate::meter::PathKey;
use crate::spec::{CommandMeta, StoreNeed};

/// The meta of a read of this module: a call that nothing undoes, needing the store for the
/// connection.
pub(crate) const fn read_meta(
    id: StaticText,
    title: firecraft_i18n::Key,
    summary: firecraft_i18n::Key,
    scope: Scope,
) -> CommandMeta {
    CommandMeta {
        id,
        title,
        summary,
        effect: Effect::Read,
        external: false,
        scope,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    }
}

// ----- Typed JSON ------------------------------------------------------------------------------

/// The model's JSON as a `serde_json` value, every number kept as its exact value: a whole number
/// as an integer, any other read as the nearest double, which writes back to a token of the same
/// value (the Typed JSON writer gives each double its shortest exact form).
pub(crate) fn to_serde(value: &json::Value) -> Value {
    match value {
        json::Value::Null => Value::Null,
        json::Value::Bool(flag) => Value::Bool(*flag),
        json::Value::String(text) => Value::String(text.clone()),
        json::Value::Number(number) => number
            .as_i64()
            .map(Value::from)
            .or_else(|| number.as_u64().map(Value::from))
            .or_else(|| {
                number
                    .as_f64()
                    .and_then(serde_json::Number::from_f64)
                    .map(Value::Number)
            })
            .unwrap_or(Value::Null),
        json::Value::Array(items) => Value::Array(items.iter().map(to_serde).collect()),
        json::Value::Object(members) => Value::Object(
            members
                .iter()
                .map(|(name, member)| (name.clone(), to_serde(member)))
                .collect(),
        ),
    }
}

/// `document` of `database` in Typed JSON, written by the model's writer: its path relative to the
/// database, its times and its data (spec 011).
pub(crate) fn typed(document: &Document, database: &DatabaseName) -> Value {
    to_serde(&firecraft_model::typed_json::encode_document(
        document, database,
    ))
}

// ----- firestore.databases.list ----------------------------------------------------------------

/// `firestore.databases.list`: `{"connection": "<ID>"}`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DatabasesParams {
    /// The connection.
    pub connection: String,
}

/// How the databases were found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Listing {
    /// Listed by the project (KC-011).
    Listed,
    /// An emulator connection: the emulator serves no listing (KC-526), so nothing was sent;
    /// `(default)` and the databases added by hand are offered (CON-040, FS-173).
    NotServedByEmulator,
    /// The listing was refused: see `refused`. `(default)` and the databases added by hand are
    /// offered, and the user may type an ID (FS-004).
    Refused,
}

/// What `firestore.databases.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DatabasesOutput {
    /// The databases: those listed, in the listing's order, each marked when it was also added
    /// by hand; then those added by hand that no listing of this session named; then those a
    /// listing of this session named that this one no longer names, marked gone, and added by
    /// hand too where they were (CON-111). Each is there once. On an emulator,
    /// or when the listing was refused, `(default)` first and then those added by hand.
    pub databases: Vec<DatabaseView>,
    /// How they were found.
    pub listing: Listing,
    /// The refusal of the listing (FS-004, CON-041): its category and code, the permission the
    /// answer named, and what to do. It changes nothing else.
    pub refused: Option<ListingRefused>,
    /// An emulator connection (FS-173): the emulator creates a database for any ID it is sent
    /// (KC-321), so a mistyped ID opens an empty database.
    pub emulator: bool,
    /// The project has no database listed: the interface says so (CON-115).
    pub none_listed: bool,
    /// The Firebase console's page of the project's Firestore databases (CON-115), for the
    /// interface to show or to open through the confirmation of SEC-032; never opened here.
    /// `None` on an emulator connection, and for a project ID SEC-011 refuses.
    pub console_address: Option<String>,
}

/// `firestore.databases.list` (FS-001, FS-003, FS-173, CON-040, CON-041, CON-111, CON-115).
#[derive(Clone, Copy, Debug, Default)]
pub struct ListDatabases;

/// The databases offered when nothing was listed: `(default)` first, then those added by hand.
fn offered(added: &[String]) -> Vec<DatabaseView> {
    let mut views = vec![DatabaseView::not_known(
        DEFAULT_DATABASE,
        added.iter().any(|id| id == DEFAULT_DATABASE),
        false,
    )];
    views.extend(
        added
            .iter()
            .filter(|id| *id != DEFAULT_DATABASE)
            .map(|id| DatabaseView::not_known(id, true, false)),
    );
    views
}

impl Command for ListDatabases {
    type Params = DatabasesParams;
    type Output = DatabasesOutput;

    const META: CommandMeta = read_meta(
        text!("firestore.databases.list"),
        key!("List databases"),
        key!("Lists the Firestore databases of a connection's project."),
        Scope::Connection,
    );

    fn connection(params: &DatabasesParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn run<'a>(
        &'a self,
        params: DatabasesParams,
        context: Context,
    ) -> BoxFuture<'a, Result<DatabasesOutput, Error>> {
        Box::pin(async move {
            let reach = reach(&context, &params.connection).await?;
            let added = reach.added_databases();
            if reach.is_emulator() {
                return Ok(DatabasesOutput {
                    databases: offered(&added),
                    listing: Listing::NotServedByEmulator,
                    refused: None,
                    emulator: true,
                    none_listed: false,
                    console_address: None,
                });
            }
            let console = console_address(reach.project().as_str());
            let listed = match list_databases(
                &reach.retrier(),
                reach.project(),
                reach.destination(),
            )
            .await
            {
                Ok(listed) => listed,
                Err(FirestoreError::Failed(failure)) if failure.refusal().is_some() => {
                    return Ok(DatabasesOutput {
                        databases: offered(&added),
                        listing: Listing::Refused,
                        refused: failure.refusal().map(|refusal| refused(&reach, refusal)),
                        emulator: false,
                        none_listed: false,
                        console_address: console,
                    });
                }
                Err(error) => return Err(error.error()),
            };
            // The listing reads no document: the meter counts nothing for it (FS-140).
            let mut judged: BTreeMap<String, Option<Unsupported>> = BTreeMap::new();
            let mut editions = BTreeMap::new();
            let mut databases = Vec::new();
            for database in &listed.databases {
                let id = database.name.database().to_owned();
                let judgement = judge_listed(database);
                databases.push(DatabaseView::listed(
                    database,
                    &judgement,
                    added.contains(&id),
                ));
                editions.insert(id.clone(), judgement.edition);
                judged.insert(id, judgement.unsupported);
            }
            let names: Vec<String> = judged.keys().cloned().collect();
            remember_known_names(&context, &reach, None, &names);
            let none_listed = judged.is_empty();
            let not_listed: Vec<&String> = added
                .iter()
                .filter(|id| !judged.contains_key(*id))
                .collect();
            let session = &context.local().net().firestore;
            // The query commands check a query with the edition the last listing told (FS-048).
            let gone = session.listed(reach.listings(), judged, editions);
            // One that has gone is shown once, with the gone, marked as added by hand too
            // (CON-104, CON-111).
            databases.extend(
                not_listed
                    .into_iter()
                    .filter(|id| !gone.contains(*id))
                    .map(|id| DatabaseView::not_known(id, true, false)),
            );
            databases.extend(
                gone.iter()
                    .map(|id| DatabaseView::not_known(id, added.contains(id), true)),
            );
            Ok(DatabasesOutput {
                databases,
                listing: Listing::Listed,
                refused: None,
                emulator: false,
                none_listed,
                console_address: console,
            })
        })
    }
}

/// The refusal of the database listing, as `projects.list` reports one (FS-004, CON-041).
fn refused(reach: &Reach, refusal: &firecraft_clients::Refusal) -> ListingRefused {
    let record = reach.record();
    let report = ReportFor {
        project: &record.project_id,
        quota_project: &record.project_id,
        principal: record.principal.as_deref(),
        google_sign_in: record.method == firecraft_store::records::Method::GoogleSignIn,
    };
    let error = refusal.error();
    ListingRefused {
        category: error.category().as_str(),
        code: error.code().as_str(),
        request: refusal.request().name().as_str(),
        permission: refusal.permission().map(|text| text.cleaned().into()),
        api: refusal.service().map(|text| text.cleaned().into()),
        project: refusal.project().map(|text| text.cleaned().into()),
        remedy: remedy_report(refusal, &report),
    }
}

// ----- firestore.collections.list --------------------------------------------------------------

/// `firestore.collections.list`: the collections at a database's root, or under a document.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CollectionsParams {
    /// The connection.
    pub connection: String,
    /// The database ID; the connection's default database when not given.
    #[serde(default)]
    pub database: Option<String>,
    /// The document whose subcollections are listed, as a path such as `users/alice`; the
    /// database's root when not given.
    #[serde(default)]
    pub parent: Option<String>,
    /// The token of the page to read, as the previous page returned it; the first page when not
    /// given.
    #[serde(default)]
    pub page_token: Option<String>,
}

/// What `firestore.collections.list` returns: one page of 100 IDs at most (FS-005).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CollectionsOutput {
    /// The collections' paths, in the order the server returned their IDs.
    pub collections: Vec<String>,
    /// The token of the next page; `None` on the last.
    pub next_page_token: Option<String>,
    /// More collections exist: exactly while a token is returned (**Load more**).
    pub more_exist: bool,
}

/// `firestore.collections.list` (FS-005).
#[derive(Clone, Copy, Debug, Default)]
pub struct ListCollections;

impl Command for ListCollections {
    type Params = CollectionsParams;
    type Output = CollectionsOutput;

    const META: CommandMeta = read_meta(
        text!("firestore.collections.list"),
        key!("List collections"),
        key!("Lists the collections at a database's root or under a document, one page at a time."),
        Scope::Resource,
    );

    fn connection(params: &CollectionsParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn run<'a>(
        &'a self,
        params: CollectionsParams,
        context: Context,
    ) -> BoxFuture<'a, Result<CollectionsOutput, Error>> {
        Box::pin(async move {
            let reach = reach(&context, &params.connection).await?;
            let database = reach.database(params.database.as_deref())?;
            let parent = params.parent.as_deref().map(document_path).transpose()?;
            let path = parent.as_ref().map_or_else(
                || PathKey::Path(String::new()),
                |parent| path_key(parent.segments()),
            );
            let page = list_collection_ids(
                &reach.retrier(),
                &database,
                parent.as_ref(),
                COLLECTION_PAGE_SIZE,
                token(params.page_token.as_ref()).as_ref(),
            )
            .await;
            let page = match page {
                Ok(page) => page,
                Err(error) => {
                    // A request answered with an answer that cannot be read was still a request,
                    // which Google bills as one read whatever it returned (KC-502).
                    if matches!(error, FirestoreError::Unreadable(_)) {
                        reach.report(
                            database.name().database(),
                            path,
                            &firecraft_clients::firestore::Counts {
                                reads: 1,
                                ..Default::default()
                            },
                        );
                    }
                    return Err(Reach::failed(&error));
                }
            };
            reach.report(database.name().database(), path, &page.counts);
            let collections: Vec<String> = page
                .collections
                .iter()
                .map(CollectionPath::format)
                .collect();
            remember_known_names(
                &context,
                &reach,
                Some(database.name().database()),
                &collections,
            );
            Ok(CollectionsOutput {
                collections,
                more_exist: page.next.is_some(),
                next_page_token: page.next.map(|next| next.as_received().to_owned()),
            })
        })
    }
}

// ----- firestore.documents.list ----------------------------------------------------------------

/// `firestore.documents.list`: one page of a collection's documents.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentsListParams {
    /// The connection.
    pub connection: String,
    /// The database ID; the connection's default database when not given.
    #[serde(default)]
    pub database: Option<String>,
    /// The collection, as a path such as `users` or `users/alice/orders`.
    pub collection: String,
    /// How many documents a page asks for, from 10 to 1,000; the setting
    /// `behavior.firestore_page_size` when not given (FS-009).
    #[serde(default)]
    pub page_size: Option<u32>,
    /// The token of the page to read, as the previous page returned it; the first page when not
    /// given.
    #[serde(default)]
    pub page_token: Option<String>,
    /// Also list the paths that have no document but have documents below them (FS-008).
    #[serde(default)]
    pub show_missing: bool,
    /// How many entries are loaded already: the previous page's `loaded`; 0 for the first page.
    /// The total is judged before a large read (PRD-015).
    #[serde(default)]
    pub loaded: u64,
}

/// One entry of a listing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ListedEntry {
    /// A document, in Typed JSON: `path`, `createTime`, `updateTime` and `data`.
    Found(Value),
    /// A path with no document but documents below it, listed with `show_missing` (FS-008): "No
    /// document", no create or update time.
    Missing(String),
}

impl ListedEntry {
    /// When the version of the document that was listed was written.
    #[must_use]
    pub fn update_time(&self) -> Option<Timestamp> {
        match self {
            Self::Found(document) => {
                let time = document.get("updateTime")?.as_str()?;
                Timestamp::parse_rfc3339(time).ok()
            }
            Self::Missing(_) => None,
        }
    }
}

/// What `firestore.documents.list` returns: one page, read at the time of its request ("loaded
/// page by page", FS-011).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DocumentsListOutput {
    /// The entries, in the listing's order (KC-465); a page may hold fewer than asked.
    pub entries: Vec<ListedEntry>,
    /// How many documents of the page this version cannot read (SEC-061): they are counted in
    /// `loaded` and are not among the entries. While it is not 0 the entries are not all of the
    /// page.
    pub unread: u64,
    /// The page size asked for: less than the call's when a confirmed large read had less left.
    pub page_size: u32,
    /// How many entries are loaded with this page, paths without a document and documents that
    /// cannot be read included: give it back as `loaded` for the next page.
    pub loaded: u64,
    /// The number of items a large read was confirmed for is loaded (PRD-015): more exist, and
    /// reading them needs a larger confirmation.
    pub confirmed_items_reached: bool,
    /// The token of the next page; `None` on the last.
    pub next_page_token: Option<String>,
    /// More exist: exactly while a token is returned (FS-009).
    pub more_exist: bool,
}

/// `firestore.documents.list` (FS-006, FS-008, FS-009, FS-011, PRD-015).
#[derive(Clone, Copy, Debug, Default)]
pub struct ListDocuments;

impl Command for ListDocuments {
    type Params = DocumentsListParams;
    type Output = DocumentsListOutput;

    const META: CommandMeta = read_meta(
        text!("firestore.documents.list"),
        key!("List documents"),
        key!("Lists one page of a collection's documents."),
        Scope::Resource,
    );

    fn connection(params: &DocumentsListParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a DocumentsListParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let settings = settings_of(context).await?;
            let size = page_size(params.page_size, settings.firestore_page_size)?;
            let ask = ReadAsk::of_listing(params.loaded, u64::from(size.get()));
            Ok(large_read_asked(&ask, settings.large_read_threshold()))
        })
    }

    fn run<'a>(
        &'a self,
        params: DocumentsListParams,
        context: Context,
    ) -> BoxFuture<'a, Result<DocumentsListOutput, Error>> {
        Box::pin(async move {
            let reach = reach(&context, &params.connection).await?;
            let size = page_size(params.page_size, reach.settings().firestore_page_size)?;
            let database = reach.database(params.database.as_deref())?;
            let collection = collection_path(&params.collection)?;
            let ask = ReadAsk::of_listing(params.loaded, u64::from(size.get()));
            let confirmed = large_read_allowed(
                &ask,
                reach.settings().large_read_threshold(),
                context.confirmed_items(),
            )?;
            let size = u32::try_from(ask.page_within(confirmed))
                .ok()
                .and_then(NonZeroU32::new)
                .unwrap_or(NonZeroU32::MIN);
            let page = token(params.page_token.as_ref());
            let id = database.name().database().to_owned();
            let path = path_key(collection.segments());
            let watch = ReadWatch::new();
            let mut cut_short = CountOnDrop::new(&reach, &id, path.clone(), &watch);
            let listed = list_watched(
                &reach.retrier(),
                &database,
                &collection,
                size,
                page.as_ref(),
                if params.show_missing {
                    Documents::WithMissing
                } else {
                    Documents::Documents
                },
                &watch,
            )
            .await;
            cut_short.ended();
            let listed = match listed {
                Ok(listed) => listed,
                Err(error) => {
                    // The documents of a page that is refused were read (FS-140).
                    let counts = error.counts();
                    if counts != firecraft_clients::firestore::Counts::default() {
                        reach.report(&id, path, &counts);
                    }
                    return Err(Reach::failed(&error));
                }
            };
            reach.report(&id, path, &listed.counts);
            let loaded = params
                .loaded
                .saturating_add(u64::try_from(listed.entries.len()).unwrap_or(u64::MAX))
                .saturating_add(listed.unread);
            let entries = listed
                .entries
                .iter()
                .map(|entry| match entry {
                    Entry::Found(document) => ListedEntry::Found(typed(document, database.name())),
                    Entry::Missing(path) => ListedEntry::Missing(path.format()),
                })
                .collect();
            let next = listed.next;
            Ok(DocumentsListOutput {
                entries,
                unread: listed.unread,
                page_size: size.get(),
                loaded,
                confirmed_items_reached: next.is_some()
                    && confirmed.is_some_and(|number| loaded >= number),
                more_exist: next.is_some(),
                next_page_token: next.map(|next| next.as_received().to_owned()),
            })
        })
    }
}

// ----- firestore.documents.get -----------------------------------------------------------------

/// `firestore.documents.get`: one document by its path.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetParams {
    /// The connection.
    pub connection: String,
    /// The database ID; the connection's default database when not given.
    #[serde(default)]
    pub database: Option<String>,
    /// The document, as a path such as `users/alice`.
    pub path: String,
}

/// What `firestore.documents.get` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GetOutput {
    /// The path asked for.
    pub path: String,
    /// The document in Typed JSON; `None` when no document exists at the path (FS-007).
    pub document: Option<Value>,
    /// No document exists at the path: "No document at this path" (FS-007). Its subcollections
    /// are listed with `firestore.collections.list`.
    pub missing: bool,
    /// When there was none, by the server's time: every version written until then is gone, and what
    /// is read of a later one is another document. None when there is one, or it did not say.
    pub gone_at: Option<String>,
}

/// `firestore.documents.get` (FS-007, FS-306): always by `batchGet`.
#[derive(Clone, Copy, Debug, Default)]
pub struct GetDocument;

impl Command for GetDocument {
    type Params = GetParams;
    type Output = GetOutput;

    const META: CommandMeta = read_meta(
        text!("firestore.documents.get"),
        key!("Get a document"),
        key!("Reads one document by its path."),
        Scope::Resource,
    );

    fn connection(params: &GetParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn run<'a>(
        &'a self,
        params: GetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<GetOutput, Error>> {
        Box::pin(async move {
            let reach = reach(&context, &params.connection).await?;
            let database = reach.database(params.database.as_deref())?;
            let path = document_path(&params.path)?;
            let watch = ReadWatch::new();
            let mut cut_short = CountOnDrop::new(
                &reach,
                database.name().database(),
                path_key(path.segments()),
                &watch,
            );
            let got = batch_get_watched(
                &reach.retrier(),
                &database,
                std::slice::from_ref(&path),
                None,
                &watch,
            )
            .await;
            cut_short.ended();
            // A read that failed is counted for what it had received (FS-140).
            let counts = match &got {
                Ok(got) => got.counts,
                Err(error) => error.counts(),
            };
            if got.is_ok() || counts != Counts::default() {
                reach.report(
                    database.name().database(),
                    path_key(path.segments()),
                    &counts,
                );
            }
            let got = got.map_err(|error| Reach::failed(&error))?;
            let document = got.entries.iter().find_map(|entry| match entry {
                Entry::Found(document) => Some(typed(document, database.name())),
                Entry::Missing(_) => None,
            });
            Ok(GetOutput {
                path: path.format(),
                missing: document.is_none(),
                gone_at: got.missed_at.map(Timestamp::format_rfc3339),
                document,
            })
        })
    }
}
