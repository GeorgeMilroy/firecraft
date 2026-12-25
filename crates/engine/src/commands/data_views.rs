//! `data_views.*` (UX-213, UX-101, UX-201, UX-208, UX-209): the saved views of a resource
//! pattern, and the layout and preview remembered for it. A pattern's views are shared by every
//! connection and database, except the values of a view's local filter: those are kept with the
//! connection and database they were saved on, and given back on no other.

use std::fmt;

use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, ErrorCode, RunsAs, Scope, Undo};
use firecraft_model::{error_code, text};
use firecraft_ports::BoxFuture;
use firecraft_store::Found;
use firecraft_store::records::Connections;
use firecraft_store::retention::Place;
use firecraft_store::workspace::{
    FilterValues as StoredValues, SavedView, TITLE_CHARACTERS, ViewState as StoredState,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::usage_history::copy_facts;
use super::view_state::{Service, ViewState, bounded};
use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::connections::view::{UNKNOWN, parse_id};
use crate::firestore::writes::connection_changed;
use crate::local::views::Views;
use crate::local::{Held, Slot};
use crate::spec::{CommandMeta, StoreNeed};

/// The code of a name that is empty, or longer than [`MAX_NAME_CHARACTERS`]; the fact `limit` is
/// that bound.
pub const NAME_INVALID: ErrorCode = error_code!("data_views.name_invalid");
/// The code of an empty resource pattern.
pub const PATTERN_INVALID: ErrorCode = error_code!("data_views.pattern_invalid");
/// The code of a save or a renaming to a name the pattern already has, without `replace`
/// (UX-213).
pub const NAME_EXISTS: ErrorCode = error_code!("data_views.name_exists");
/// The code of a view that is not saved.
pub const NOT_FOUND: ErrorCode = error_code!("data_views.not_found");
/// The most characters of a saved view's name.
pub const MAX_NAME_CHARACTERS: usize = TITLE_CHARACTERS;

/// The values of a saved view's local filter, with where they were saved.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FilterValues {
    /// The connection's ID.
    pub connection: String,
    /// The database ID.
    pub database: String,
    /// The values, as JSON text in the interface's own form, given back exactly as given.
    pub values: String,
}

/// The values are remote data (SEC-091).
impl fmt::Debug for FilterValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilterValues")
            .field("connection", &self.connection)
            .finish_non_exhaustive()
    }
}

/// Refuses an empty pattern.
fn pattern(pattern: &str) -> Result<(), Error> {
    if pattern.trim().is_empty() {
        return Err(Error::new(Category::InvalidInput, PATTERN_INVALID));
    }
    Ok(())
}

/// `name` as a view is saved under it: trimmed, not empty.
fn view_name(name: &str) -> Result<String, Error> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARACTERS {
        return Err(Error::new(Category::InvalidInput, NAME_INVALID)
            .with_fact(text!("limit"), MAX_NAME_CHARACTERS));
    }
    Ok(name.to_owned())
}

/// Whether the views are kept for the session only (SEC-079).
fn session_only(context: &Context) -> bool {
    context.local().runner.retention.place() == Place::BelowRoot
}

async fn read(context: &Context, slot: &mut Slot) -> Result<Views, Error> {
    let store = if session_only(context) {
        None
    } else {
        Some(&*slot.store()?)
    };
    context.local().views.read(store).await
}

/// Writes through [`SessionViews::write`](crate::local::views::SessionViews::write).
async fn write(
    context: &Context,
    slot: &mut Slot,
    put: Vec<SavedView>,
    gone: Option<&SavedView>,
    deletion: bool,
) -> Result<(), Error> {
    let gone = gone.map(SavedView::record_key).transpose()?;
    let store = if session_only(context) {
        None
    } else {
        Some(slot.store()?)
    };
    context
        .local()
        .views
        .write(store, put, gone.into_iter().collect(), deletion)
        .await
}

/// The view of `service` and `pattern` named `name`.
fn find<'a>(
    views: &'a [SavedView],
    service: Service,
    pattern: &str,
    name: &str,
) -> Option<&'a SavedView> {
    views
        .iter()
        .find(|view| view.service == service.into() && view.pattern == pattern && view.name == name)
}

// ----- data_views.list -------------------------------------------------------------------------

/// `data_views.list`: the saved views of one pattern. With the connection and the database the
/// views are to be applied on, each comes with the filter values saved there.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// The service.
    pub service: Service,
    /// The resource pattern.
    pub pattern: String,
    /// The connection the views are read for.
    #[serde(default)]
    pub connection: Option<String>,
    /// The database the views are read for.
    #[serde(default)]
    pub database: Option<String>,
}

impl fmt::Debug for ListParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListParams")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

/// One saved view.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SavedViewShown {
    /// Its name.
    pub name: String,
    /// Whether it is the pattern's default, applied first (UX-101).
    pub default: bool,
    /// Its state, the filter without its values.
    pub view: ViewState,
    /// The filter's values, when they were saved on the connection and database asked for.
    pub filter_values: Option<String>,
    /// It has filter values, saved on another connection or database: it applies without them
    /// (UX-213).
    pub filter_values_withheld: bool,
}

impl fmt::Debug for SavedViewShown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedViewShown")
            .field("default", &self.default)
            .field("filter_values_withheld", &self.filter_values_withheld)
            .finish_non_exhaustive()
    }
}

/// `view` as it is shown on `connection` and `database`.
fn shown(view: SavedView, connection: Option<&str>, database: Option<&str>) -> SavedViewShown {
    let saved = view.filter_values.is_some();
    let filter_values = view
        .filter_values
        .filter(|values| {
            connection == Some(values.connection_id.as_str())
                && database == Some(values.database_id.as_str())
        })
        .map(|values| values.values);
    SavedViewShown {
        name: view.name,
        default: view.default,
        view: view.view.into(),
        filter_values_withheld: saved && filter_values.is_none(),
        filter_values,
    }
}

/// What `data_views.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListOutput {
    /// The pattern's saved views, by name.
    pub views: Vec<SavedViewShown>,
    /// How many saved views, of any pattern, cannot be read (LOC-015).
    pub unreadable: u64,
    /// The views are kept for this session only (SEC-079).
    pub session_only: bool,
}

/// `data_views.list` (UX-213).
#[derive(Clone, Copy, Debug, Default)]
pub struct List;

const fn meta(
    id: firecraft_model::StaticText,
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

impl Command for List {
    type Params = ListParams;
    type Output = ListOutput;

    const META: CommandMeta = meta(
        text!("data_views.list"),
        key!("List saved views"),
        key!("Lists the views saved for a resource pattern."),
    );

    fn run<'a>(
        &'a self,
        params: ListParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ListOutput, Error>> {
        Box::pin(async move {
            pattern(&params.pattern)?;
            let mut slot = context.hold(StoreNeed::Open).await?;
            let found = read(&context, &mut slot).await?;
            drop(slot);
            let mut views: Vec<SavedViewShown> = found
                .views
                .into_iter()
                .filter(|view| {
                    view.service == params.service.into()
                        && view.pattern == params.pattern
                        && !view.name.is_empty()
                })
                .map(|view| {
                    shown(
                        view,
                        params.connection.as_deref(),
                        params.database.as_deref(),
                    )
                })
                .collect();
            views.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(ListOutput {
                views,
                unreadable: found.unreadable,
                session_only: session_only(&context),
            })
        })
    }
}

// ----- data_views.save -------------------------------------------------------------------------

/// `data_views.save`: with `view`, saves that state under `name`; without it, changes the view
/// `name` that is saved. Either way `rename_to` renames it and `default` marks it.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveParams {
    /// The service.
    pub service: Service,
    /// The resource pattern.
    pub pattern: String,
    /// The view's name, at most 120 characters.
    pub name: String,
    /// The state to save.
    #[serde(default)]
    pub view: Option<ViewState>,
    /// The local filter's values, with the connection and database they belong to. Saving a
    /// state without them saves none.
    #[serde(default)]
    pub filter_values: Option<FilterValues>,
    /// A new name for a view that is saved.
    #[serde(default)]
    pub rename_to: Option<String>,
    /// Whether it is the pattern's default; the default it replaces is one no more. Left as it is
    /// when absent.
    #[serde(default)]
    pub default: Option<bool>,
    /// Replaces a view that has the name already.
    #[serde(default)]
    pub replace: bool,
}

impl fmt::Debug for SaveParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaveParams")
            .field("service", &self.service)
            .field("default", &self.default)
            .field("replace", &self.replace)
            .finish_non_exhaustive()
    }
}

/// What `data_views.save` returns.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SaveOutput {
    /// The view's name now.
    pub name: String,
    /// Whether it is the pattern's default.
    pub default: bool,
    /// It took the place of another view of that name.
    pub replaced: bool,
    /// It is kept for this session only (SEC-079).
    pub session_only: bool,
}

impl fmt::Debug for SaveOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaveOutput")
            .field("default", &self.default)
            .field("replaced", &self.replaced)
            .field("session_only", &self.session_only)
            .finish_non_exhaustive()
    }
}

/// `data_views.save` (UX-213).
#[derive(Clone, Copy, Debug, Default)]
pub struct Save;

/// The filter values as the store keeps them: on a connection that is saved.
async fn values_to_store(
    context: &Context,
    slot: &mut Slot,
    values: Option<FilterValues>,
) -> Result<Option<StoredValues>, Error> {
    let Some(values) = values else {
        return Ok(None);
    };
    bounded(values.values.len())?;
    let connection_id = parse_id(&values.connection)?;
    let store = slot.store()?;
    match store
        .get::<Connections>(&connection_id.record_key())
        .await?
    {
        Found::Missing => return Err(Error::new(Category::NotFound, UNKNOWN)),
        // They were typed for the project it led to then (LOC-041).
        Found::Present(record) if !context.given().fits(&record) => {
            return Err(connection_changed());
        }
        Found::Present(_) | Found::Unreadable(_) => {}
    }
    Ok(Some(StoredValues {
        connection_id,
        database_id: values.database,
        values: values.values,
    }))
}

impl Command for Save {
    type Params = SaveParams;
    type Output = SaveOutput;

    const META: CommandMeta = meta(
        text!("data_views.save"),
        key!("Save a view"),
        key!(
            "Saves the state of a data view under a name, renames a saved view, or makes it the \
             default of its resource pattern."
        ),
    );

    fn run<'a>(
        &'a self,
        params: SaveParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SaveOutput, Error>> {
        Box::pin(async move {
            pattern(&params.pattern)?;
            let name = view_name(&params.name)?;
            let new_name = params.rename_to.as_deref().map(view_name).transpose()?;
            let state = params.view.map(ViewState::into_stored).transpose()?;
            // Filter values belong to the state they are saved with, and a new name to a view
            // that is saved: neither is taken for the other.
            if state.is_none() && params.filter_values.is_some() {
                return Err(Error::new(
                    Category::InvalidInput,
                    error_code!("data_views.values_without_view"),
                ));
            }
            let mut slot: Held<Slot> = context.hold(StoreNeed::Open).await?;
            let values = values_to_store(&context, &mut slot, params.filter_values).await?;
            let views = read(&context, &mut slot).await?.views;
            let old = find(&views, params.service, &params.pattern, &name);
            let renamed = new_name.as_ref().is_some_and(|new| *new != name);
            if old.is_none() && (state.is_none() || new_name.is_some()) {
                return Err(Error::new(Category::NotFound, NOT_FOUND));
            }
            let target = new_name.unwrap_or_else(|| name.clone());
            // What the save takes the place of: the view it renames to, or the one of its own
            // name when a new state is saved under it.
            let taken = if renamed {
                find(&views, params.service, &params.pattern, &target).is_some()
            } else {
                old.is_some() && state.is_some()
            };
            if taken && !params.replace {
                return Err(Error::new(Category::Conflict, NAME_EXISTS));
            }
            let (view, filter_values) = match (state, old) {
                (Some(state), _) => (state, values),
                (None, Some(old)) => (old.view.clone(), old.filter_values.clone()),
                (None, None) => return Err(Error::new(Category::NotFound, NOT_FOUND)),
            };
            let default = params
                .default
                .unwrap_or_else(|| old.is_some_and(|old| old.default));
            // One default per pattern: any other is one no more, in the same batch.
            let mut put: Vec<SavedView> = views
                .iter()
                .filter(|other| {
                    default
                        && other.default
                        && other.service == params.service.into()
                        && other.pattern == params.pattern
                        && other.name != target
                        && other.name != name
                })
                .map(|other| SavedView {
                    default: false,
                    ..other.clone()
                })
                .collect();
            put.push(SavedView {
                service: params.service.into(),
                pattern: params.pattern,
                name: target.clone(),
                default,
                view,
                filter_values,
            });
            let gone = if renamed { old } else { None };
            write(&context, &mut slot, put, gone, false).await?;
            Ok(SaveOutput {
                name: target,
                default,
                replaced: taken,
                session_only: session_only(&context),
            })
        })
    }
}

// ----- data_views.delete -----------------------------------------------------------------------

/// `data_views.delete`: the confirmation is the view's name.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteParams {
    /// The service.
    pub service: Service,
    /// The resource pattern.
    pub pattern: String,
    /// The view's name.
    pub name: String,
}

impl fmt::Debug for DeleteParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeleteParams")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

/// What `data_views.delete` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DeleteOutput {
    /// It was the pattern's default, which now has none.
    pub was_default: bool,
}

/// `data_views.delete` (UX-213, SEC-124).
#[derive(Clone, Copy, Debug, Default)]
pub struct Delete;

/// The view to delete.
async fn named(
    context: &Context,
    slot: &mut Slot,
    params: &DeleteParams,
) -> Result<SavedView, Error> {
    let name = view_name(&params.name)?;
    let views = read(context, slot).await?.views;
    find(&views, params.service, &params.pattern, &name)
        .cloned()
        .ok_or_else(|| Error::new(Category::NotFound, NOT_FOUND))
}

impl Command for Delete {
    type Params = DeleteParams;
    type Output = DeleteOutput;

    const META: CommandMeta = CommandMeta {
        confirm: Confirm::Required,
        // A local command that requires a confirmation (ARC-039).
        interactive_only: true,
        ..meta(
            text!("data_views.delete"),
            key!("Delete a saved view"),
            key!("Deletes one saved view of a resource pattern."),
        )
    };

    fn confirmation<'a>(
        &'a self,
        params: &'a DeleteParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let view = named(context, &mut slot, params).await?;
            let copy = !session_only(context) && slot.store()?.has_copy().await?;
            let mut facts = vec![(text!("default"), view.default.into())];
            facts.extend(copy_facts(copy));
            Ok(Some(Confirmation {
                text: ConfirmText::Typed {
                    kind: text!("view_name"),
                    text: view.name,
                },
                facts,
            }))
        })
    }

    fn run<'a>(
        &'a self,
        params: DeleteParams,
        context: Context,
    ) -> BoxFuture<'a, Result<DeleteOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let view = named(&context, &mut slot, &params).await?;
            write(&context, &mut slot, Vec::new(), Some(&view), true).await?;
            Ok(DeleteOutput {
                was_default: view.default,
            })
        })
    }
}

// ----- data_views.layouts.get and data_views.layouts.save --------------------------------------

/// The layout and preview remembered for a resource pattern.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    /// The columns (UX-101, UX-201, UX-208), as JSON text in the interface's own form.
    pub columns: String,
    /// The preview mode of collapsed records (UX-209), as JSON text.
    pub preview: String,
}

/// The columns name fields of remote data (SEC-091).
impl fmt::Debug for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Layout").finish_non_exhaustive()
    }
}

/// `data_views.layouts.get`.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetLayoutParams {
    /// The service.
    pub service: Service,
    /// The resource pattern.
    pub pattern: String,
}

impl fmt::Debug for GetLayoutParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GetLayoutParams")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

/// What `data_views.layouts.get` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GetLayoutOutput {
    /// The layout remembered; `null` when the automatic one applies.
    pub layout: Option<Layout>,
}

/// `data_views.layouts.get` (UX-101).
#[derive(Clone, Copy, Debug, Default)]
pub struct GetLayout;

impl Command for GetLayout {
    type Params = GetLayoutParams;
    type Output = GetLayoutOutput;

    const META: CommandMeta = meta(
        text!("data_views.layouts.get"),
        key!("Read a remembered layout"),
        key!("Reads the columns and the preview remembered for a resource pattern."),
    );

    fn run<'a>(
        &'a self,
        params: GetLayoutParams,
        context: Context,
    ) -> BoxFuture<'a, Result<GetLayoutOutput, Error>> {
        Box::pin(async move {
            pattern(&params.pattern)?;
            let mut slot = context.hold(StoreNeed::Open).await?;
            let views = read(&context, &mut slot).await?.views;
            Ok(GetLayoutOutput {
                layout: find(&views, params.service, &params.pattern, "").map(|kept| Layout {
                    columns: kept.view.columns.clone(),
                    preview: kept.view.preview.clone(),
                }),
            })
        })
    }
}

/// `data_views.layouts.save`: replaces the layout remembered for the pattern.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveLayoutParams {
    /// The service.
    pub service: Service,
    /// The resource pattern.
    pub pattern: String,
    /// The layout.
    pub layout: Layout,
}

impl fmt::Debug for SaveLayoutParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaveLayoutParams")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

/// What `data_views.layouts.save` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SaveLayoutOutput {
    /// It is kept for this session only (SEC-079).
    pub session_only: bool,
}

/// `data_views.layouts.save` (UX-101, UX-201, UX-208, UX-209).
#[derive(Clone, Copy, Debug, Default)]
pub struct SaveLayout;

impl Command for SaveLayout {
    type Params = SaveLayoutParams;
    type Output = SaveLayoutOutput;

    const META: CommandMeta = meta(
        text!("data_views.layouts.save"),
        key!("Remember a layout"),
        key!("Remembers the columns and the preview for a resource pattern."),
    );

    fn run<'a>(
        &'a self,
        params: SaveLayoutParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SaveLayoutOutput, Error>> {
        Box::pin(async move {
            pattern(&params.pattern)?;
            let Layout { columns, preview } = params.layout;
            bounded(columns.len().saturating_add(preview.len()))?;
            let mut slot = context.hold(StoreNeed::Open).await?;
            // The record whose name is empty (spec 004, section 2) holds the layout and preview
            // alone: a view's kind, sort and filter are a saved view's.
            let layout = SavedView {
                service: params.service.into(),
                pattern: params.pattern,
                name: String::new(),
                default: false,
                view: StoredState {
                    view_kind: String::new(),
                    columns,
                    sort: String::new(),
                    filter: None,
                    preview,
                },
                filter_values: None,
            };
            write(&context, &mut slot, vec![layout], None, false).await?;
            Ok(SaveLayoutOutput {
                session_only: session_only(&context),
            })
        })
    }
}
