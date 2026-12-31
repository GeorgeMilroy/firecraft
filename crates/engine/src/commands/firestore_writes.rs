//! The Firestore write commands of M2 (spec 007, section 9): `firestore.documents.create`,
//! `.update`, `.duplicate`, `.delete`, `.delete_selected` and `.update_many`.
//!
//! Each reads its parameters, computes its effect from them, and hands what it changes to
//! [`crate::firestore::writes::send`], which confirms, logs, sends and settles every one of them in
//! the same way. Each can be undone by `activity.undo` with the entry its result names.
//!
//! **Numbers.** `fields` and `loaded` are Typed JSON, taken as an object or as its text.
//!
//! **What a refused change gives.** When a document is no longer in the version the change was made
//! on, or its new content breaks a rule, the versions or the rules come as one partial result
//! before the error ([`crate::firestore::writes::Differing`], [`crate::firestore::writes::Refused`]):
//! they are remote data, which no error holds (SEC-091).

use std::fmt;

use firecraft_clients::firestore::{
    Counts, FirestoreDatabase, FirestoreError, SUBCOLLECTION_CHECK_PAGE_SIZE, list_collection_ids,
};
use firecraft_i18n::key;
use firecraft_model::firestore::{Document, DocumentPath, FieldPath, Map, generate_document_id};
use firecraft_model::typed_json::encode_fields;
use firecraft_model::{
    Category, Confirm, Effect, Error, FactValue, RunsAs, Scope, StaticText, Undo, text,
};
use firecraft_ports::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::command::{Command, Context};
use crate::firestore::writes::{
    Change, DOCUMENT_CHANGED, DOCUMENT_DELETED, DOCUMENT_NOT_FOUND, Item, MISSING, Parameters,
    Plan, Reading, UPDATE_MASK, Wanted, WriteOutput, check, check_count, check_once, list_json,
    load, load_to_delete, may_read, named_database, reach_to_write, read, read_fields, read_one,
    send, text_json, unloaded,
};
use crate::firestore::{Reach, collection_path, document_path, masks, path_key};
use crate::safety::NamedResource;
use crate::spec::{CommandMeta, StoreNeed};

/// The meta of a command of this module: it is judged by the safety policy and confirmed as its
/// computed effect asks (SEC-052), so it declares no confirmation of its own.
const fn write_meta(
    id: StaticText,
    title: firecraft_i18n::Key,
    summary: firecraft_i18n::Key,
    effect: Effect,
) -> CommandMeta {
    CommandMeta {
        id,
        title,
        summary,
        effect,
        external: false,
        scope: Scope::Resource,
        runs_as: RunsAs::Call,
        undo: Undo::Snapshot,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    }
}

/// Where the values of a change come from (ARC-032, UX-206, FS-221).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValuesFrom {
    /// The user typed them.
    #[default]
    Typed,
    /// They were pasted.
    Pasted,
    /// They were loaded from a file.
    File,
}

impl ValuesFrom {
    const fn name(self) -> &'static str {
        match self {
            Self::Typed => "typed",
            Self::Pasted => "pasted",
            Self::File => "file",
        }
    }
}

/// The ID given, or a generated one (FS-080).
fn document_id(context: &Context, given: Option<&String>) -> Result<String, Error> {
    if let Some(id) = given {
        return Ok(id.clone());
    }
    let random = context.local().random()?;
    generate_document_id(|bytes| random.fill(bytes))
}

/// The document `id` of `collection`; an ID that no path can hold is refused by its rule (KC-517).
fn new_path(
    collection: &firecraft_model::firestore::CollectionPath,
    id: &str,
) -> Result<DocumentPath, Error> {
    let refused = |rule: StaticText| {
        crate::firestore::masks::invalid(rule).with_fact(text!("place"), text!("document"))
    };
    firecraft_model::firestore::check_id(id).map_err(|rule| refused(rule.name()))?;
    collection
        .document(id)
        .ok_or_else(|| refused(text!("document_id")))
}

/// Whether the document `path` has subcollections, by one request (FS-005, FS-091).
async fn has_subcollections(
    reach: &Reach,
    database: &FirestoreDatabase,
    path: &DocumentPath,
) -> Result<bool, Error> {
    let id = database.name().database();
    let under = path_key(path.segments());
    let page = list_collection_ids(
        &reach.retrier(),
        database,
        Some(path),
        SUBCOLLECTION_CHECK_PAGE_SIZE,
        None,
    )
    .await;
    match page {
        Ok(page) => {
            reach.report(id, under, &page.counts);
            Ok(!page.collections.is_empty())
        }
        Err(error) => {
            // As a listing counts it: answered, so billed (KC-502).
            if matches!(error, FirestoreError::Unreadable(_)) {
                let counts = Counts {
                    reads: 1,
                    ..Counts::default()
                };
                reach.report(id, under, &counts);
            }
            Err(Reach::failed(&error))
        }
    }
}

fn names_of(fields: &Map) -> Vec<String> {
    fields
        .names()
        .filter_map(|name| FieldPath::of(name))
        .map(|path| path.format())
        .collect()
}

// ----- firestore.documents.create --------------------------------------------------------------

/// `firestore.documents.create`: a new document of a collection.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateParams {
    /// The connection.
    pub connection: String,
    /// The database ID.
    pub database: String,
    /// The collection, as a path such as `users`.
    pub collection: String,
    /// The document's ID; one of 20 characters is generated when not given.
    #[serde(default)]
    pub id: Option<String>,
    /// The fields, as the `data` of Typed JSON: the object, or its text. None when not given.
    #[serde(default)]
    pub fields: Option<Value>,
}

impl fmt::Debug for CreateParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateParams").finish_non_exhaustive()
    }
}

/// `firestore.documents.create` (FS-080): never writes over a document.
#[derive(Clone, Copy, Debug, Default)]
pub struct CreateDocument;

impl Command for CreateDocument {
    type Params = CreateParams;
    type Output = WriteOutput;

    const META: CommandMeta = write_meta(
        text!("firestore.documents.create"),
        key!("Create a document"),
        key!("Creates a document under a generated or a given ID."),
        Effect::Write,
    );

    fn connection(params: &CreateParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn resource(params: &CreateParams) -> Option<NamedResource<'_>> {
        Some(named_database(&params.database))
    }

    fn run<'a>(
        &'a self,
        params: CreateParams,
        context: Context,
    ) -> BoxFuture<'a, Result<WriteOutput, Error>> {
        Box::pin(async move {
            let (reach, database) =
                reach_to_write(&context, &params.connection, &params.database).await?;
            let collection = collection_path(&params.collection)?;
            let id = document_id(&context, params.id.as_ref())?;
            let path = new_path(&collection, &id)?;
            let fields = match &params.fields {
                Some(fields) => read_fields(fields, database.name())?,
                None => Map::new(),
            };
            check(&context, &reach, &database, &path, &fields).await?;
            let parameters = Parameters::of(&params.connection, &params.database)
                .with("collection", text_json(&params.collection))
                .with("id", text_json(&id))
                .with_values("fields", encode_fields(&fields, database.name()))
                .for_fields(names_of(&fields));
            let plan = Plan {
                command: Self::META.id,
                effect: Effect::Write,
                items: vec![Item {
                    path,
                    change: Change::Create(fields),
                    before: None,
                    unread: None,
                }],
                skipped: 0,
                parameters,
                undoes: None,
                other_principal: false,
                large_read: None,
                statement: Vec::new(),
            };
            send(&context, &reach, &database, plan).await
        })
    }
}

// ----- firestore.documents.update --------------------------------------------------------------

/// `firestore.documents.update`: changes the fields `updateMask` names, or, without one, makes the
/// document what `fields` says.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateParams {
    /// The connection.
    pub connection: String,
    /// The database ID.
    pub database: String,
    /// The document, as a path such as `users/alice`.
    pub path: String,
    /// The update time of the version the edit was made on, as the document's `updateTime` gives
    /// it. The edit is refused when the document changed since (FS-088).
    pub update_time: String,
    /// That version, the whole document in Typed JSON, as `firestore.documents.get` gives it: the
    /// object, or its text. It is read again when not given.
    #[serde(default)]
    pub loaded: Option<Value>,
    /// The new values, nested as the document's fields are, as the `data` of Typed JSON: the
    /// object, or its text.
    pub fields: Value,
    /// The field paths to change, such as `address.city`, a name of other characters in backticks.
    /// One that `fields` does not hold is removed. Without this the whole document is replaced.
    #[serde(default, rename = "updateMask")]
    pub update_mask: Option<Vec<String>>,
    /// Where the values come from.
    #[serde(default, rename = "valuesFrom")]
    pub values_from: ValuesFrom,
}

impl fmt::Debug for UpdateParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpdateParams")
            .field("loaded", &self.loaded.is_some())
            .field("masked", &self.update_mask.is_some())
            .field("values_from", &self.values_from)
            .finish_non_exhaustive()
    }
}

/// The effect of an update, by its parameters (spec 007, section 9): `write` only when it has a
/// mask, removes no field and puts nothing pasted or loaded from a file over a value there is. A
/// document that is not given may have a value there.
fn update_effect(
    fields: &Map,
    mask: Option<&[FieldPath]>,
    from: ValuesFrom,
    loaded: Option<&Document>,
) -> Effect {
    let Some(mask) = mask else {
        return Effect::Destructive;
    };
    let removes = mask
        .iter()
        .any(|path| masks::value_at(fields, path).is_none());
    let over = from != ValuesFrom::Typed
        && loaded.is_none_or(|loaded| {
            mask.iter()
                .any(|path| masks::value_at(&loaded.fields, path).is_some())
        });
    if removes || over {
        Effect::Destructive
    } else {
        Effect::Write
    }
}

/// `firestore.documents.update` (FS-084, FS-087, FS-088, FS-094).
#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateDocument;

impl Command for UpdateDocument {
    type Params = UpdateParams;
    type Output = WriteOutput;

    const META: CommandMeta = write_meta(
        text!("firestore.documents.update"),
        key!("Edit a document"),
        key!("Changes fields of a document, unless it changed since it was read."),
        Effect::Destructive,
    );

    fn connection(params: &UpdateParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn resource(params: &UpdateParams) -> Option<NamedResource<'_>> {
        Some(named_database(&params.database))
    }

    fn run<'a>(
        &'a self,
        params: UpdateParams,
        context: Context,
    ) -> BoxFuture<'a, Result<WriteOutput, Error>> {
        Box::pin(async move {
            let (reach, database) =
                reach_to_write(&context, &params.connection, &params.database).await?;
            let wanted = Wanted::read(
                &params.path,
                &params.update_time,
                params.loaded.as_ref(),
                database.name(),
            )?;
            let path = wanted.path.clone();
            let fields = read_fields(&params.fields, database.name())?;
            let mask = params
                .update_mask
                .as_deref()
                .map(masks::read_mask)
                .transpose()?;
            if mask
                .as_deref()
                .is_some_and(|mask| masks::exceeds(&fields, mask))
            {
                return Err(masks::invalid(text!("field_outside_mask")));
            }
            let effect = update_effect(
                &fields,
                mask.as_deref(),
                params.values_from,
                wanted.loaded.as_ref(),
            );
            // One document, which is never a large read (PRD-015).
            let mut loaded = load(&context, &reach, &database, vec![wanted]).await?;
            let Some(before) = loaded.pop() else {
                return Err(Error::new(Category::Internal, DOCUMENT_CHANGED));
            };
            let paths = match &mask {
                Some(mask) => mask.iter().map(FieldPath::format).collect(),
                None => names_of(&fields),
            };
            let mut parameters = Parameters::of(&params.connection, &params.database)
                .with("path", text_json(&params.path))
                .with("update_time", text_json(&params.update_time))
                .with("valuesFrom", text_json(params.values_from.name()));
            if mask.is_some() {
                parameters = parameters.with(UPDATE_MASK, list_json(&paths));
            }
            let parameters = parameters
                .with_values("fields", encode_fields(&fields, database.name()))
                .for_fields(paths);
            let change = match mask {
                Some(mask) => edit(&before.fields, |after| {
                    for path in &mask {
                        masks::set(after, path, masks::value_at(&fields, path).cloned());
                    }
                    mask.clone()
                })?,
                None => {
                    if !masks::keeps_read_only(&before.fields, &fields) {
                        return Err(masks::invalid(text!("read_only_value")));
                    }
                    Change::overwrite(&before.fields, fields)
                }
            };
            let Some(change) = change else {
                return Err(masks::invalid(text!("nothing_changed")));
            };
            check_change(&context, &reach, &database, &path, &change).await?;
            let plan = Plan {
                command: Self::META.id,
                effect,
                items: vec![Item {
                    path,
                    change,
                    before: Some(before),
                    unread: None,
                }],
                skipped: 0,
                parameters,
                undoes: None,
                other_principal: false,
                large_read: None,
                statement: Vec::new(),
            };
            send(&context, &reach, &database, plan).await
        })
    }
}

/// The edit that `change` makes of a copy of `before`, naming the paths it touched: those alone
/// that differ are in its mask (FS-087), and `None` when none does.
///
/// # Errors
///
/// `firestore.write_invalid`, when a path leads through a value that is not a map, or a value that
/// FireCraft does not edit would be added, changed or renamed (FS-094).
fn edit(
    before: &Map,
    change: impl FnOnce(&mut Map) -> Vec<FieldPath>,
) -> Result<Option<Change>, Error> {
    let mut after = before.clone();
    let mask = change(&mut after);
    if !masks::fits(before, &mask) {
        return Err(masks::invalid(text!("parent_not_a_map")));
    }
    if !masks::keeps_read_only(before, &after) {
        return Err(masks::invalid(text!("read_only_value")));
    }
    let mask = masks::changed(before, &after, mask);
    Ok((!mask.is_empty()).then_some(Change::Edit { after, mask }))
}

/// Checks the document that `change` leaves (FS-093).
async fn check_change(
    context: &Context,
    reach: &Reach,
    database: &FirestoreDatabase,
    path: &DocumentPath,
    change: &Change,
) -> Result<(), Error> {
    match change {
        Change::Create(after) | Change::Overwrite { after, .. } | Change::Edit { after, .. } => {
            check(context, reach, database, path, after).await
        }
        Change::Delete => Ok(()),
    }
}

// ----- firestore.documents.duplicate -----------------------------------------------------------

/// `firestore.documents.duplicate`: a copy of a document in its collection.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateParams {
    /// The connection.
    pub connection: String,
    /// The database ID.
    pub database: String,
    /// The document to copy, as a path such as `users/alice`. It is read again now.
    pub path: String,
    /// The copy's ID; one of 20 characters is generated when not given.
    #[serde(default)]
    pub id: Option<String>,
}

impl fmt::Debug for DuplicateParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DuplicateParams").finish_non_exhaustive()
    }
}

/// What `firestore.documents.duplicate` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DuplicateOutput {
    /// The change: its one document is the copy.
    pub change: WriteOutput,
    /// The document copied has subcollections, which were not copied (FS-090); `None` when that
    /// could not be read.
    pub subcollections_not_copied: Option<bool>,
}

/// `firestore.documents.duplicate` (FS-090): never writes over a document.
#[derive(Clone, Copy, Debug, Default)]
pub struct DuplicateDocument;

impl Command for DuplicateDocument {
    type Params = DuplicateParams;
    type Output = DuplicateOutput;

    const META: CommandMeta = write_meta(
        text!("firestore.documents.duplicate"),
        key!("Duplicate a document"),
        key!("Copies a document's fields to a new document of its collection."),
        Effect::Write,
    );

    fn connection(params: &DuplicateParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn resource(params: &DuplicateParams) -> Option<NamedResource<'_>> {
        Some(named_database(&params.database))
    }

    fn run<'a>(
        &'a self,
        params: DuplicateParams,
        context: Context,
    ) -> BoxFuture<'a, Result<DuplicateOutput, Error>> {
        Box::pin(async move {
            let (reach, database) =
                reach_to_write(&context, &params.connection, &params.database).await?;
            let source = document_path(&params.path)?;
            let id = document_id(&context, params.id.as_ref())?;
            let path = new_path(&source.parent(), &id)?;
            // The document, and the listing that says whether it has subcollections.
            let large_read = may_read(
                &context,
                &reach,
                &Reading {
                    reads: 2,
                    effect: Effect::Write,
                    paths: vec![&path],
                    other_principal: false,
                    statement: &[],
                },
            )
            .await?;
            let found = read(&reach, &database, std::slice::from_ref(&source)).await?;
            let Some(document) = found.documents.into_iter().flatten().next() else {
                return Err(Error::new(Category::NotFound, DOCUMENT_NOT_FOUND));
            };
            check(&context, &reach, &database, &path, &document.fields).await?;
            // The copy does not need the answer; what it does not know it does not say.
            let subcollections = has_subcollections(&reach, &database, &source).await.ok();
            let plan = Plan {
                command: Self::META.id,
                effect: Effect::Write,
                items: vec![Item {
                    path,
                    change: Change::Create(document.fields),
                    before: None,
                    unread: None,
                }],
                skipped: 0,
                parameters: Parameters::of(&params.connection, &params.database)
                    .with("path", text_json(&params.path))
                    .with("id", text_json(&id)),
                undoes: None,
                other_principal: false,
                large_read,
                statement: Vec::new(),
            };
            Ok(DuplicateOutput {
                change: send(&context, &reach, &database, plan).await?,
                subcollections_not_copied: subcollections,
            })
        })
    }
}

// ----- firestore.documents.delete --------------------------------------------------------------

/// `firestore.documents.delete`: one document.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteParams {
    /// The connection.
    pub connection: String,
    /// The database ID.
    pub database: String,
    /// The document, as a path such as `users/alice`. This is also the confirmation.
    pub path: String,
    /// The update time of the version to delete, as the document's `updateTime` gives it. The
    /// deletion is refused when the document changed since (FS-091).
    pub update_time: String,
    /// That version, the whole document in Typed JSON: the object, or its text. It is read again
    /// when not given.
    #[serde(default)]
    pub loaded: Option<Value>,
}

impl fmt::Debug for DeleteParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeleteParams")
            .field("loaded", &self.loaded.is_some())
            .finish_non_exhaustive()
    }
}

/// What `firestore.documents.delete` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DeleteOutput {
    /// The change.
    pub change: WriteOutput,
    /// The document had subcollections: they stay, and are reachable by their paths alone
    /// (FS-091).
    pub subcollections_stay: bool,
}

/// `firestore.documents.delete` (FS-091).
#[derive(Clone, Copy, Debug, Default)]
pub struct DeleteDocument;

impl Command for DeleteDocument {
    type Params = DeleteParams;
    type Output = DeleteOutput;

    const META: CommandMeta = write_meta(
        text!("firestore.documents.delete"),
        key!("Delete a document"),
        key!("Deletes a document and leaves its subcollections in place."),
        Effect::Destructive,
    );

    fn connection(params: &DeleteParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn resource(params: &DeleteParams) -> Option<NamedResource<'_>> {
        Some(named_database(&params.database))
    }

    fn run<'a>(
        &'a self,
        params: DeleteParams,
        context: Context,
    ) -> BoxFuture<'a, Result<DeleteOutput, Error>> {
        Box::pin(async move {
            let (reach, database) =
                reach_to_write(&context, &params.connection, &params.database).await?;
            let wanted = Wanted::read(
                &params.path,
                &params.update_time,
                params.loaded.as_ref(),
                database.name(),
            )?;
            let path = wanted.path.clone();
            // Without the entry of the listing that says it, this is not known.
            let large_read = may_read(
                &context,
                &reach,
                &Reading {
                    reads: unloaded(std::slice::from_ref(&wanted)).saturating_add(1),
                    effect: Effect::Destructive,
                    paths: vec![&path],
                    other_principal: false,
                    statement: &[(text!("subcollections_stay"), text!("not_checked").into())],
                },
            )
            .await?;
            // The confirmation says whether subcollections stay, so they are looked for first.
            let stay = has_subcollections(&reach, &database, &path).await?;
            let mut statement: Vec<(StaticText, FactValue)> =
                vec![(text!("subcollections_stay"), stay.into())];
            let items = load_to_delete(&context, &reach, &database, vec![wanted], &mut statement)
                .await
                .map_err(error_of_deletion)?;
            let plan = Plan {
                command: Self::META.id,
                effect: Effect::Destructive,
                items,
                skipped: 0,
                parameters: Parameters::of(&params.connection, &params.database)
                    .with("path", text_json(&params.path))
                    .with("update_time", text_json(&params.update_time)),
                undoes: None,
                other_principal: false,
                large_read,
                statement,
            };
            Ok(DeleteOutput {
                change: send(&context, &reach, &database, plan).await?,
                subcollections_stay: stay,
            })
        })
    }
}

/// A deletion whose document is already gone when it is read ends as one refused for it does.
fn error_of_deletion(error: Error) -> Error {
    if error.code() == DOCUMENT_CHANGED && error.fact(MISSING.as_str()).is_some() {
        return Error::new(Category::NotFound, DOCUMENT_DELETED);
    }
    error
}

// ----- several documents -----------------------------------------------------------------------

/// A document that a call names, in the version the user loaded.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NamedDocument {
    /// The document, as a path such as `users/alice`.
    pub path: String,
    /// The update time of the version the user loaded.
    pub update_time: String,
    /// That version, the whole document in Typed JSON: the object, or its text. It is read again
    /// when not given, as for one shown with some of its fields only.
    #[serde(default)]
    pub loaded: Option<Value>,
}

impl fmt::Debug for NamedDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NamedDocument")
            .field("loaded", &self.loaded.is_some())
            .finish_non_exhaustive()
    }
}

/// Reads the documents a call names: their number is judged before any (JOB-261).
fn wanted_all<'a>(
    documents: impl ExactSizeIterator<Item = &'a NamedDocument>,
    database: &FirestoreDatabase,
) -> Result<Vec<Wanted>, Error> {
    check_count(documents.len())?;
    let wanted = documents
        .map(|one| {
            Wanted::read(
                &one.path,
                &one.update_time,
                one.loaded.as_ref(),
                database.name(),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    check_once(wanted.iter().map(|one| &one.path))?;
    Ok(wanted)
}

/// `firestore.documents.delete_selected`: at most 500 named documents, in one commit.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteSelectedParams {
    /// The connection.
    pub connection: String,
    /// The database ID.
    pub database: String,
    /// The documents.
    pub documents: Vec<NamedDocument>,
}

impl fmt::Debug for DeleteSelectedParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeleteSelectedParams")
            .field("documents", &self.documents.len())
            .finish_non_exhaustive()
    }
}

/// `firestore.documents.delete_selected` (FS-216).
#[derive(Clone, Copy, Debug, Default)]
pub struct DeleteSelected;

impl Command for DeleteSelected {
    type Params = DeleteSelectedParams;
    type Output = WriteOutput;

    const META: CommandMeta = write_meta(
        text!("firestore.documents.delete_selected"),
        key!("Delete selected documents"),
        key!("Deletes the documents named, all of them or none."),
        Effect::Destructive,
    );

    fn connection(params: &DeleteSelectedParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn resource(params: &DeleteSelectedParams) -> Option<NamedResource<'_>> {
        Some(named_database(&params.database))
    }

    fn run<'a>(
        &'a self,
        params: DeleteSelectedParams,
        context: Context,
    ) -> BoxFuture<'a, Result<WriteOutput, Error>> {
        Box::pin(async move {
            let (reach, database) =
                reach_to_write(&context, &params.connection, &params.database).await?;
            let wanted = wanted_all(params.documents.iter(), &database)?;
            // They are not looked for in each document (FS-216).
            let mut statement: Vec<(StaticText, FactValue)> =
                vec![(text!("subcollections_stay"), text!("not_checked").into())];
            let large_read = may_read(
                &context,
                &reach,
                &Reading {
                    reads: unloaded(&wanted),
                    effect: Effect::Destructive,
                    paths: wanted.iter().map(|one| &one.path).collect(),
                    other_principal: false,
                    statement: &statement,
                },
            )
            .await?;
            let names: Vec<String> = wanted.iter().map(|one| one.path.format()).collect();
            let items = load_to_delete(&context, &reach, &database, wanted, &mut statement).await?;
            let plan = Plan {
                command: Self::META.id,
                effect: Effect::Destructive,
                items,
                skipped: 0,
                parameters: Parameters::of(&params.connection, &params.database)
                    .with("documents", list_json(&names)),
                undoes: None,
                other_principal: false,
                large_read,
                statement,
            };
            send(&context, &reach, &database, plan).await
        })
    }
}

// ----- firestore.documents.update_many ---------------------------------------------------------

/// What happens to a field of a document (FS-218). A path is written as in `updateMask`.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FieldChange {
    /// Adds a field.
    Add {
        /// Its path.
        field: String,
        /// Its value, in Typed JSON.
        value: Value,
        /// Replaces the value of a document that has the field; it is left alone otherwise.
        #[serde(default)]
        overwrite: bool,
    },
    /// Gives a field another name. A document that lacks the field, or has one of the new name, is
    /// left alone.
    Rename {
        /// Its path.
        field: String,
        /// Its new path.
        to: String,
    },
    /// Removes a field. A document that lacks it is left alone.
    Remove {
        /// Its path.
        field: String,
    },
}

/// A document to change, with a change of its own, or several, where they differ from the others'.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangedDocument {
    /// The document, as a path such as `users/alice`.
    pub path: String,
    /// The update time of the version the user loaded.
    pub update_time: String,
    /// That version, the whole document in Typed JSON: the object, or its text. It is read again
    /// when not given.
    #[serde(default)]
    pub loaded: Option<Value>,
    /// What happens to this document, instead of the call's `change`.
    #[serde(default)]
    pub change: Option<FieldChange>,
    /// Several changes of this document, in one write, instead of one. No two of them may be of the
    /// same field, or of one inside the other. When one of them does not apply, the document is
    /// left alone as a whole.
    #[serde(default)]
    pub changes: Option<Vec<FieldChange>>,
}

/// `firestore.documents.update_many`: at most 500 named documents, in one commit.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateManyParams {
    /// The connection.
    pub connection: String,
    /// The database ID.
    pub database: String,
    /// The documents.
    pub documents: Vec<ChangedDocument>,
    /// What happens to each document that names no change of its own.
    #[serde(default)]
    pub change: Option<FieldChange>,
    /// Where the values come from.
    #[serde(default, rename = "valuesFrom")]
    pub values_from: ValuesFrom,
}

impl fmt::Debug for UpdateManyParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpdateManyParams")
            .field("documents", &self.documents.len())
            .field("values_from", &self.values_from)
            .finish_non_exhaustive()
    }
}

/// A change of a field, read.
enum Step {
    Add {
        field: FieldPath,
        value: firecraft_model::firestore::Value,
        overwrite: bool,
    },
    Rename {
        field: FieldPath,
        to: FieldPath,
    },
    Remove {
        field: FieldPath,
    },
}

impl Step {
    fn read(change: &FieldChange, database: &FirestoreDatabase) -> Result<Self, Error> {
        let one = |text: &String| {
            masks::read_mask(std::slice::from_ref(text))?
                .pop()
                .ok_or_else(|| masks::invalid(text!("mask_empty")))
        };
        Ok(match change {
            FieldChange::Add {
                field,
                value,
                overwrite,
            } => Self::Add {
                field: one(field)?,
                value: read_one(value, database.name())?,
                overwrite: *overwrite,
            },
            FieldChange::Rename { field, to } => {
                masks::read_mask(&[field.clone(), to.clone()])?;
                Self::Rename {
                    field: one(field)?,
                    to: one(to)?,
                }
            }
            FieldChange::Remove { field } => Self::Remove { field: one(field)? },
        })
    }

    fn paths(&self) -> Vec<FieldPath> {
        match self {
            Self::Add { field, .. } | Self::Remove { field } => vec![field.clone()],
            Self::Rename { field, to } => vec![field.clone(), to.clone()],
        }
    }

    /// The effect by the parameters: adding a field is a `write`, unless a value that was not typed
    /// may replace one.
    fn effect(&self, from: ValuesFrom) -> Effect {
        match self {
            Self::Add { overwrite, .. } if !*overwrite || from == ValuesFrom::Typed => {
                Effect::Write
            }
            _ => Effect::Destructive,
        }
    }

    /// The strongest effect it can have on a document not read yet: a typed value that replaces a
    /// map takes the map's fields away.
    fn strongest_effect(&self, from: ValuesFrom) -> Effect {
        match self {
            Self::Add {
                overwrite: true, ..
            } => Effect::Destructive,
            _ => self.effect(from),
        }
    }

    /// Whether it changes a document with the fields `before`; it leaves any other alone.
    fn applies(&self, before: &Map) -> bool {
        let has = |path: &FieldPath| masks::value_at(before, path).is_some();
        match self {
            Self::Add {
                field, overwrite, ..
            } => *overwrite || !has(field),
            Self::Rename { field, to } => has(field) && !has(to),
            Self::Remove { field } => has(field),
        }
    }

    /// Makes it in `after`, which was `before`.
    fn put(&self, before: &Map, after: &mut Map) {
        match self {
            Self::Add { field, value, .. } => masks::set(after, field, Some(value.clone())),
            Self::Rename { field, to } => {
                let value = masks::value_at(before, field).cloned();
                masks::set(after, field, None);
                masks::set(after, to, value);
            }
            Self::Remove { field } => masks::set(after, field, None),
        }
    }
}

/// What happens to one document: one change of a field, or several in one write.
struct Steps(Vec<Step>);

impl Steps {
    /// The changes that `one` names, or the one that the call names for all.
    fn read(
        one: &ChangedDocument,
        of_all: Option<&FieldChange>,
        database: &FirestoreDatabase,
    ) -> Result<Self, Error> {
        let changes = match (&one.change, &one.changes) {
            (Some(_), Some(_)) => return Err(masks::invalid(text!("change_and_changes"))),
            (None, Some(changes)) => changes.as_slice(),
            (Some(change), None) => std::slice::from_ref(change),
            (None, None) => of_all.map(std::slice::from_ref).unwrap_or_default(),
        };
        if changes.is_empty() {
            return Err(masks::invalid(text!("no_change")));
        }
        let steps = changes.iter().map(|change| Step::read(change, database));
        let steps = Self(steps.collect::<Result<_, _>>()?);
        // A field has one value after the write, whatever the order the changes are named in.
        if masks::overlaps(&steps.paths()) {
            return Err(masks::invalid(text!("mask_overlaps")));
        }
        Ok(steps)
    }

    fn paths(&self) -> Vec<FieldPath> {
        self.0.iter().flat_map(Step::paths).collect()
    }

    /// The strongest effect of any of them, each judged by `effect`.
    fn strongest(&self, effect: fn(&Step, ValuesFrom) -> Effect, from: ValuesFrom) -> Effect {
        let effects = self.0.iter().map(|step| effect(step, from));
        effects.fold(Effect::Write, Effect::max)
    }

    /// The change of `before`; `None` for a document to be left alone: one of them does not apply
    /// to it, or it holds what they would leave already.
    fn apply(&self, before: &Map) -> Result<Option<Change>, Error> {
        if !self.0.iter().all(|step| step.applies(before)) {
            return Ok(None);
        }
        edit(before, |after| {
            for step in &self.0 {
                step.put(before, after);
            }
            self.paths()
        })
    }
}

/// `firestore.documents.update_many` (FS-218).
#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateMany;

impl Command for UpdateMany {
    type Params = UpdateManyParams;
    type Output = WriteOutput;

    const META: CommandMeta = write_meta(
        text!("firestore.documents.update_many"),
        key!("Edit several documents"),
        key!("Adds, renames or removes fields in the documents named, in all of them or none."),
        Effect::Destructive,
    );

    fn connection(params: &UpdateManyParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn resource(params: &UpdateManyParams) -> Option<NamedResource<'_>> {
        Some(named_database(&params.database))
    }

    fn run<'a>(
        &'a self,
        params: UpdateManyParams,
        context: Context,
    ) -> BoxFuture<'a, Result<WriteOutput, Error>> {
        Box::pin(async move {
            let (reach, database) =
                reach_to_write(&context, &params.connection, &params.database).await?;
            check_count(params.documents.len())?;
            let mut steps = Vec::with_capacity(params.documents.len());
            let mut wanted = Vec::with_capacity(params.documents.len());
            for one in &params.documents {
                steps.push(Steps::read(one, params.change.as_ref(), &database)?);
                wanted.push(Wanted::read(
                    &one.path,
                    &one.update_time,
                    one.loaded.as_ref(),
                    database.name(),
                )?);
            }
            check_once(wanted.iter().map(|one| &one.path))?;
            let strongest = |effect: fn(&Step, ValuesFrom) -> Effect| {
                steps
                    .iter()
                    .map(|steps| steps.strongest(effect, params.values_from))
                    .fold(Effect::Write, Effect::max)
            };
            let effect = strongest(Step::effect);
            let names: Vec<String> = wanted.iter().map(|one| one.path.format()).collect();
            // The confirmation states how many documents change, which is known only once each was
            // judged for skipping: it is asked for before the commit, and not before the reads. Only
            // a large read is asked for with the number named, of which some may then be skipped, and
            // with the strongest effect the change may turn out to have.
            let large_read = may_read(
                &context,
                &reach,
                &Reading {
                    reads: unloaded(&wanted),
                    effect: strongest(Step::strongest_effect),
                    paths: wanted.iter().map(|one| &one.path).collect(),
                    other_principal: false,
                    statement: &[],
                },
            )
            .await?;
            let loaded = load(&context, &reach, &database, wanted).await?;
            let mut items = Vec::new();
            let mut skipped = 0_u64;
            for (steps, before) in steps.iter().zip(loaded) {
                let Some(change) = steps.apply(&before.fields)? else {
                    skipped = skipped.saturating_add(1);
                    continue;
                };
                check_change(&context, &reach, &database, &before.path, &change).await?;
                items.push(Item {
                    path: before.path.clone(),
                    change,
                    before: Some(before),
                    unread: None,
                });
            }
            if items.is_empty() {
                return Ok(WriteOutput::nothing(skipped));
            }
            let mut fields: Vec<String> = steps
                .iter()
                .flat_map(Steps::paths)
                .map(|path| path.format())
                .collect();
            fields.sort_unstable();
            fields.dedup();
            let values = steps
                .iter()
                .flat_map(|steps| &steps.0)
                .filter_map(|step| match step {
                    Step::Add { value, .. } => {
                        Some(firecraft_model::typed_json::encode(value, database.name()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let mut parameters = Parameters::of(&params.connection, &params.database)
                .with("documents", list_json(&names))
                .with("fields", list_json(&fields))
                .with("valuesFrom", text_json(params.values_from.name()));
            if !values.is_empty() {
                parameters = parameters
                    .with_values("values", firecraft_model::json::Value::Array(values))
                    .for_fields(fields);
            }
            let plan = Plan {
                command: Self::META.id,
                effect,
                items,
                skipped,
                parameters,
                undoes: None,
                other_principal: false,
                large_read,
                statement: vec![(text!("skipped"), skipped.into())],
            };
            send(&context, &reach, &database, plan).await
        })
    }
}
