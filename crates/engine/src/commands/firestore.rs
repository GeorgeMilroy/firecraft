//! The Firestore read commands of M2 (spec 007, section 9; FS-160): `firestore.databases.list`,
//! `firestore.collections.list`, `firestore.documents.list` and `firestore.documents.get`.
//!
//! Each reaches its connection through [`crate::firestore::reach`], sends its requests through
//! the runner it gives, reports what it read to the meter (FS-140, FS-142) and returns documents
//! as Typed JSON, written by the model's writer (spec 011, "Typed JSON"). What they return is
//! remote data: it goes into the answer only, never into an error, a log line or a fact
//! (SEC-091); the engine logs a command's ID, effect, duration and error code alone (ARC-081).

use std::collections::BTreeMap;

use firecraft_clients::firestore::wire::read_document;
use firecraft_clients::firestore::{
    COLLECTION_PAGE_SIZE, DOCUMENTS_ANSWER_LIMIT, Entry, FirestoreDatabase, FirestoreError,
    MAX_VALUE_DEPTH, PageToken, batch_get, list_collection_ids, list_databases, list_with_missing,
    list_with_missing_request,
};
use firecraft_clients::request::Request;
use firecraft_i18n::key;
use firecraft_model::firestore::{CollectionPath, DatabaseName, Document};
use firecraft_model::json::{self, Limits};
use firecraft_model::{
    Category, Confirm, Effect, Error, ErrorCode, RunsAs, Scope, StaticText, Undo, error_code, text,
};
use firecraft_ports::{BoxFuture, HttpRequest};
use firecraft_store::records::DEFAULT_DATABASE;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::command::{Command, Context};
use crate::commands::projects::ListingRefused;
use crate::connections::view::{ReportFor, remedy_report};
use crate::firestore::databases::{DatabaseView, Unsupported, console_address, judge_listed};
use crate::firestore::{
    Reach, collection_path, document_path, page_size, path_key, reach, remember_known_names, token,
};
use crate::meter::PathKey;
use crate::spec::{CommandMeta, StoreNeed};

/// An answer that is not what the API documents: as the clients name it.
const ANSWER_UNEXPECTED: ErrorCode = error_code!("clients.answer_unexpected");

/// The deepest JSON a page of documents may be, as the client bounds it: three levels per level
/// of value, and a few for the answer's own shape.
const MAX_JSON_DEPTH: usize = 3 * MAX_VALUE_DEPTH + 8;

/// The meta of a read of this module: a call that nothing undoes, needing the store for the
/// connection.
const fn read_meta(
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
fn to_serde(value: &json::Value) -> Value {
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
fn typed(document: &Document, database: &DatabaseName) -> Value {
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
    /// by hand; then those added by hand that the listing did not name; then those a listing of
    /// this session named that this one no longer names, marked gone (CON-111). On an emulator,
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
            let mut databases = Vec::new();
            for database in &listed.databases {
                let id = database.name.database().to_owned();
                let judgement = judge_listed(database);
                databases.push(DatabaseView::listed(
                    database,
                    &judgement,
                    added.contains(&id),
                ));
                judged.insert(id, judgement.unsupported);
            }
            let names: Vec<String> = judged.keys().cloned().collect();
            remember_known_names(&context, reach.connection(), None, &names);
            databases.extend(
                added
                    .iter()
                    .filter(|id| !judged.contains_key(*id))
                    .map(|id| DatabaseView::not_known(id, true, false)),
            );
            let none_listed = judged.is_empty();
            let gone = context
                .local()
                .net()
                .firestore
                .listed(reach.connection(), judged);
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
                reach.connection(),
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

/// What `firestore.documents.list` returns: one page, read at the time of its request ("loaded
/// page by page", FS-011).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DocumentsListOutput {
    /// The entries, in the listing's order (KC-465); a page may hold fewer than asked.
    pub entries: Vec<ListedEntry>,
    /// The page size asked for.
    pub page_size: u32,
    /// The token of the next page; `None` on the last.
    pub next_page_token: Option<String>,
    /// More exist: exactly while a token is returned (FS-009).
    pub more_exist: bool,
}

/// `firestore.documents.list` (FS-006, FS-008, FS-009, FS-011).
#[derive(Clone, Copy, Debug, Default)]
pub struct ListDocuments;

/// The request of one page of `collection` without the paths that have no document: the client's
/// request of the listing with `showMissing`, less that one parameter, so that the address is built
/// and bounded by the client's one builder (FS-306) and nothing else differs.
fn list_request(
    database: &FirestoreDatabase,
    collection: &CollectionPath,
    size: std::num::NonZeroU32,
    page: Option<&PageToken>,
) -> Result<HttpRequest, Error> {
    let with_missing = list_with_missing_request(database, collection, size, page)?;
    let mut url = with_missing.url().clone();
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| name != "showMissing")
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    url.query_pairs_mut().clear().extend_pairs(kept);
    HttpRequest::new(with_missing.class(), with_missing.method(), url)
}

/// The failure of a page that is not what the API documents, naming the rule only.
fn unexpected(rule: StaticText) -> Error {
    Error::new(Category::Internal, ANSWER_UNEXPECTED)
        .with_fact(text!("request"), Request::FirestoreDocumentsList.name())
        .with_fact(text!("rule"), rule)
}

/// A page without `showMissing`: its documents, and the token of the next.
fn read_page(
    body: &[u8],
    database: &FirestoreDatabase,
) -> Result<(Vec<Document>, Option<PageToken>), Error> {
    let answer = json::read(
        body,
        Limits {
            max_bytes: DOCUMENTS_ANSWER_LIMIT,
            max_depth: MAX_JSON_DEPTH,
        },
    )
    .map_err(|_| unexpected(text!("not_json")))?;
    let Some(members) = answer.as_object() else {
        return Err(unexpected(text!("not_an_object")));
    };
    let mut documents = Vec::new();
    let mut next = None;
    for (name, value) in members {
        match (name.as_str(), value) {
            ("documents", json::Value::Array(items)) => {
                for item in items {
                    documents.push(
                        read_document(item, database.name())
                            .map_err(|error| unexpected(error.rule.name()))?,
                    );
                }
            }
            ("nextPageToken", json::Value::String(token)) => {
                next = (!token.is_empty()).then(|| PageToken::new(token.clone()));
            }
            ("nextPageToken", json::Value::Null) => {}
            ("nextPageToken", _) => return Err(unexpected(text!("page_token_invalid"))),
            _ => return Err(unexpected(text!("member_unknown"))),
        }
    }
    Ok((documents, next))
}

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
            let page = token(params.page_token.as_ref());
            let id = database.name().database().to_owned();
            let path = path_key(collection.segments());
            let (entries, next) = if params.show_missing {
                let listed = list_with_missing(
                    &reach.retrier(),
                    &database,
                    &collection,
                    size,
                    page.as_ref(),
                )
                .await
                .map_err(|error| Reach::failed(&error))?;
                reach.report(&id, path, &listed.counts);
                let entries = listed
                    .entries
                    .iter()
                    .map(|entry| match entry {
                        Entry::Found(document) => {
                            ListedEntry::Found(typed(document, database.name()))
                        }
                        Entry::Missing(path) => ListedEntry::Missing(path.format()),
                    })
                    .collect();
                (entries, listed.next)
            } else {
                let request = list_request(&database, &collection, size, page.as_ref())?;
                let answered = reach
                    .retrier()
                    .read(
                        Request::FirestoreDocumentsList,
                        request,
                        DOCUMENTS_ANSWER_LIMIT,
                    )
                    .await
                    .map_err(|failure| Reach::failed(&FirestoreError::Failed(failure)))?;
                let (documents, next) = read_page(&answered.body, &database)?;
                reach.report(
                    &id,
                    path,
                    &firecraft_clients::firestore::Counts {
                        reads: u64::try_from(documents.len()).unwrap_or(u64::MAX),
                        ..Default::default()
                    },
                );
                let entries = documents
                    .iter()
                    .map(|document| ListedEntry::Found(typed(document, database.name())))
                    .collect();
                (entries, next)
            };
            Ok(DocumentsListOutput {
                entries,
                page_size: size.get(),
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
            let got = batch_get(
                &reach.retrier(),
                &database,
                std::slice::from_ref(&path),
                None,
            )
            .await
            .map_err(|error| Reach::failed(&error))?;
            reach.report(
                database.name().database(),
                path_key(path.segments()),
                &got.counts,
            );
            let document = got.entries.iter().find_map(|entry| match entry {
                Entry::Found(document) => Some(typed(document, database.name())),
                Entry::Missing(_) => None,
            });
            Ok(GetOutput {
                path: path.format(),
                missing: document.is_none(),
                document,
            })
        })
    }
}
