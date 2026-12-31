//! `settings.get`, `settings.set`, `settings.reset`, `settings.export` and `settings.import`
//! (LOC-040, LOC-041, LOC-045, LOC-046, LOC-051, SEC-065).
//!
//! An import is one change of the store: the settings, every connection chosen and the saved
//! queries are written in one batch, so that when one cannot be saved none of the import is kept (LOC-045).

use std::collections::BTreeMap;
use std::fmt;

use firecraft_i18n::key;
use firecraft_model::{
    Category, Confirm, Effect, Error, FactValue, RunsAs, Scope, StaticText, Undo, error_code, text,
};
use firecraft_ports::{BoxFuture, PlatformKind};
use firecraft_store::errors::{FAMILY_NEEDS_MIGRATION, FAMILY_REFUSED};
use firecraft_store::queries::{KnownNames, SavedQueries};
use firecraft_store::records::{ConnectionRecord, Connections, RecordId};
use firecraft_store::{Change, Deletion, Found, RecordKey, Store};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::commands::connections::open;
use crate::commands::data::DataFamily;
use crate::commands::query_files::{self, QueriesImport, QueryChoices};
use crate::commands::saved_queries;
use crate::commands::usage_history::copy_facts;
use crate::connections::texts::kept;
use crate::connections::transfer::{self, Confirmed, Difference, FileConnection, confirmation_key};
use crate::connections::view::{MethodName, Shown, Tag};
use crate::connections::{Held, Holding, emulators, removal};
use crate::firestore::ListingsOf;
use crate::given::StatedChange;
use crate::local::retention::{self, RetentionReport};
use crate::settings::{
    self, Plan, Section, SettingChange, Settings, SettingsFamily, SettingsRecord, TABLE,
};
use crate::spec::{CommandMeta, StoreNeed};

/// The code of an import that would apply a change that weakens a protection without that
/// change having been confirmed on its own (SEC-065); the fact `unconfirmed` counts them.
pub const IMPORT_UNCONFIRMED: firecraft_model::ErrorCode =
    error_code!("settings.import.unconfirmed");

/// The code of a commit whose outcome is not known (the desktop adapter's
/// `store.commit_failed`): the settings are read again before anything is reported.
pub(crate) const COMMIT_FAILED: &str = "store.commit_failed";

/// The settings record's key: the family holds one record, whose natural key is empty.
fn record_key() -> RecordKey {
    RecordKey::Natural(Vec::new())
}

/// The stored settings, and whether the stored record could not be read (LOC-015): the
/// defaults are used then, and the record is left as it is.
pub(crate) async fn load(store: &Store) -> Result<(Settings, bool), Error> {
    Ok(match store.get::<SettingsFamily>(&record_key()).await? {
        Found::Missing => (Settings::default(), false),
        Found::Present(record) => (Settings::from_values(&record.values), false),
        Found::Unreadable(_) => (Settings::unread(), true),
    })
}

/// [`load`], where settings of a version this build does not read are settings that cannot be
/// read, like a record that cannot be opened (LOC-015): for a caller that goes on without them.
pub(crate) async fn load_or_unread(store: &Store) -> Result<(Settings, bool), Error> {
    match load(store).await {
        Err(error) if [FAMILY_REFUSED, FAMILY_NEEDS_MIGRATION].contains(&error.code()) => {
            Ok((Settings::unread(), true))
        }
        loaded => loaded,
    }
}

/// The error of a change of settings that cannot be read, as the store gives it when they are
/// written over: they are set aside until the user clears them (LOC-015).
fn unreadable_settings() -> Error {
    Error::new(
        Category::Conflict,
        firecraft_store::errors::RECORD_UNREADABLE,
    )
}

/// Stores `settings`. A commit whose outcome is not known is read back: it counts as done only
/// when the stored settings are the ones written.
async fn save(store: &mut Store, settings: &Settings) -> Result<(), Error> {
    let record = SettingsRecord {
        values: settings.to_values(),
    };
    match store.put::<SettingsFamily>(record_key(), record).await {
        Err(error) if error.code().as_str() == COMMIT_FAILED => match load(store).await {
            Ok((stored, false)) if stored == *settings => Ok(()),
            _ => Err(error),
        },
        other => other,
    }
}

/// One setting with its value.
#[derive(Clone, PartialEq, Serialize, JsonSchema)]
pub struct SettingValue {
    /// The stable key, such as `appearance.theme`.
    pub key: &'static str,
    /// The section it is shown in.
    pub section: Section,
    /// The value.
    pub value: Value,
    /// The default.
    pub default: Value,
    /// Whether changing it can make FireCraft less safe or less private (SEC-065).
    pub weakens: bool,
}

/// A value may name fields of the user's data, as that of UX-209 does (SEC-091).
impl fmt::Debug for SettingValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingValue")
            .field("key", &self.key)
            .field("section", &self.section)
            .finish_non_exhaustive()
    }
}

/// Every setting, or one.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SettingsOutput {
    /// The settings, in the order of the settings screen.
    pub settings: Vec<SettingValue>,
    /// How many settings are kept that this build does not know.
    pub unknown: usize,
    /// Whether the stored settings could not be read (LOC-015): the defaults are shown, and the
    /// record is left in the store until the user clears it.
    pub unreadable: bool,
}

fn values(settings: &Settings, only: Option<&str>) -> Result<Vec<SettingValue>, Error> {
    let defaults = Settings::default();
    if let Some(key) = only
        && settings::find(key).is_none()
    {
        return Err(Error::new(
            Category::InvalidInput,
            settings::UNKNOWN_SETTING,
        ));
    }
    let mut shown = Vec::new();
    for setting in TABLE {
        if only.is_some_and(|key| key != setting.key) {
            continue;
        }
        shown.push(SettingValue {
            key: setting.key,
            section: setting.section,
            value: settings.get(setting.key)?,
            default: defaults.get(setting.key)?,
            weakens: setting.weakens.is_some(),
        });
    }
    Ok(shown)
}

fn output(settings: &Settings, unreadable: bool) -> Result<SettingsOutput, Error> {
    Ok(SettingsOutput {
        settings: values(settings, None)?,
        unknown: settings.unknown(),
        unreadable,
    })
}

/// After a change of the settings of saved data, what it deletes follows at once (LOC-044): a
/// retention pass runs on its own task.
fn data_changed(context: &Context, before: &Settings, after: &Settings) {
    if data_differs(before, after) {
        context.local().runner.now();
    }
}

/// What the retention pass that follows a change to `after` will delete at once, when the change
/// from `before` is one of the settings of saved data (LOC-044); planned as the pass plans it.
async fn will_delete(
    store: &Store,
    context: &Context,
    before: &Settings,
    after: &Settings,
) -> Result<Option<RetentionReport>, Error> {
    if !data_differs(before, after) {
        return Ok(None);
    }
    let place = context.local().runner.retention.place();
    retention::preview(store, after, place, &*context.ports().clock)
        .await
        .map(Some)
}

/// Whether the settings of saved data differ, a stored value that does not fit its setting
/// included.
fn data_differs(before: &Settings, after: &Settings) -> bool {
    before.data != after.data || before.unfit_data() != after.unfit_data()
}

/// The facts of a confirmation that say what `report`, of the pass that follows, deletes: the
/// records of each family, and the copy kept before a migration (LOC-044, LOC-073); and the
/// families of which it deletes nothing because they cannot be used (LOC-023).
fn deletion_facts(report: &RetentionReport) -> Vec<(StaticText, FactValue)> {
    let mut facts = report.facts();
    facts.extend(copy_facts(report.copy_removed));
    facts.extend(report.left_facts());
    facts
}

/// Each change from `before` to `after` that weakens a protection, in the order of the keys, and a
/// confirmation for each with the setting's key as its text (SEC-131). Those of the settings of
/// saved data say everything the pass that follows deletes, undo snapshots included (LOC-044).
async fn weakening(
    store: &Store,
    context: &Context,
    before: &Settings,
    after: &Settings,
) -> Result<(Vec<Confirmation>, Vec<StatedChange>), Error> {
    let mut changes: Vec<SettingChange> = settings::changes_between(before, after, TABLE)
        .into_iter()
        .filter(|change| change.weakens)
        .collect();
    changes.sort_unstable_by_key(|change| change.key);
    if changes.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let deletes = will_delete(store, context, before, after)
        .await?
        .map(|report| deletion_facts(&report))
        .unwrap_or_default();
    let stated = changes.iter().map(StatedChange::setting).collect();
    let wanted = changes
        .into_iter()
        .map(|change| Confirmation {
            text: ConfirmText::Fixed(settings::key_text(change.key)),
            facts: if settings::of_saved_data(change.key) {
                deletes.clone()
            } else {
                Vec::new()
            },
        })
        .collect();
    Ok((wanted, stated))
}

// ----- settings.get --------------------------------------------------------------------------

/// `settings.get`: `{}` for every setting, `{"key": "appearance.theme"}` for one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetParams {
    /// The key of one setting.
    #[serde(default)]
    pub key: Option<String>,
}

/// The `settings.get` command.
#[derive(Clone, Copy, Debug, Default)]
pub struct Get;

impl Command for Get {
    type Params = GetParams;
    type Output = SettingsOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("settings.get"),
        title: key!("Show settings"),
        summary: key!("Shows every setting, or one, with its value and its default."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: GetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SettingsOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let (settings, unreadable) = load(slot.store()?).await?;
            Ok(SettingsOutput {
                settings: values(&settings, params.key.as_deref())?,
                unknown: settings.unknown(),
                unreadable,
            })
        })
    }
}

// ----- settings.set --------------------------------------------------------------------------

/// `settings.set`: `{"key": "appearance.theme", "value": "dark"}`.
#[derive(Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetParams {
    /// The setting's key.
    pub key: String,
    /// Its new value.
    pub value: Value,
}

/// What a caller sent, neither of which has to be a setting's (SEC-091).
impl fmt::Debug for SetParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetParams").finish_non_exhaustive()
    }
}

/// The `settings.set` command.
#[derive(Clone, Copy, Debug, Default)]
pub struct Set;

impl Command for Set {
    type Params = SetParams;
    type Output = SettingValue;

    const META: CommandMeta = CommandMeta {
        id: text!("settings.set"),
        title: key!("Change a setting"),
        summary: key!(
            "Changes one setting. A change that weakens a protection is confirmed with its key."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        // It changes settings (ARC-039).
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn confirmations<'a>(
        &'a self,
        params: &'a SetParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Vec<Confirmation>, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let (before, unreadable) = load(store).await?;
            let mut after = before.clone();
            after.set(&params.key, &params.value)?;
            if unreadable {
                return Err(unreadable_settings());
            }
            Ok(weakening(store, context, &before, &after).await?.0)
        })
    }

    fn run<'a>(
        &'a self,
        params: SetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SettingValue, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let (mut settings, unreadable) = load(store).await?;
            if unreadable {
                return Err(unreadable_settings());
            }
            let before = settings.clone();
            settings.set(&params.key, &params.value)?;
            // Another command may have changed the settings since the confirmation was judged.
            let (wanted, changes) = weakening(store, &context, &before, &settings).await?;
            context.still_confirmed(wanted, &changes)?;
            save(store, &settings).await?;
            drop(slot);
            context.local().changed(|changes| changes.settings = true);
            data_changed(&context, &before, &settings);
            let mut shown = values(&settings, Some(&params.key))?;
            shown
                .pop()
                .ok_or_else(|| Error::new(Category::Internal, error_code!("settings.not_listed")))
        })
    }
}

// ----- settings.reset ------------------------------------------------------------------------

/// `settings.reset`: `{}` for every setting, `{"section": "appearance"}` for one section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResetParams {
    /// The section to reset; every setting when absent.
    #[serde(default)]
    pub section: Option<Section>,
}

/// The `settings.reset` command (LOC-051): connections, credentials and other saved data are
/// left as they are.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reset;

impl Command for Reset {
    type Params = ResetParams;
    type Output = SettingsOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("settings.reset"),
        title: key!("Reset settings"),
        summary: key!("Sets every setting, or those of one section, to its default."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn confirmations<'a>(
        &'a self,
        params: &'a ResetParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Vec<Confirmation>, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let (before, unreadable) = load(store).await?;
            if unreadable {
                return Err(unreadable_settings());
            }
            let mut after = before.clone();
            after.reset(params.section);
            Ok(weakening(store, context, &before, &after).await?.0)
        })
    }

    fn run<'a>(
        &'a self,
        params: ResetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SettingsOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let (mut settings, unreadable) = load(store).await?;
            if unreadable {
                return Err(unreadable_settings());
            }
            let before = settings.clone();
            settings.reset(params.section);
            let (wanted, changes) = weakening(store, &context, &before, &settings).await?;
            context.still_confirmed(wanted, &changes)?;
            save(store, &settings).await?;
            drop(slot);
            context.local().changed(|changes| changes.settings = true);
            data_changed(&context, &before, &settings);
            output(&settings, false)
        })
    }
}

// ----- settings.export -----------------------------------------------------------------------

/// `settings.export`: which sections the file holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportParams {
    /// The sections to write. Without it the settings and the connections: saved queries may
    /// hold values from the data, so they are written only when they are named (LOC-040).
    #[serde(default)]
    pub sections: Option<Vec<FileSection>>,
}

/// The settings file.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ExportOutput {
    /// The file's contents, JSON text in UTF-8 (LOC-045). The caller writes it where the user
    /// chose.
    pub contents: String,
    /// How many connections the file holds, without their credentials.
    pub connections: usize,
    /// How many read-only marks of those connections are not in it, because no resource can have
    /// the name they were set with in an earlier version (SEC-110): they stay in force here.
    pub marks_left_out: usize,
    /// How many saved queries it holds.
    pub queries: usize,
    /// How many saved queries are not in it because this build cannot read them.
    pub queries_left_out: usize,
    /// The sections this build could write that were not asked for.
    pub not_chosen: Vec<&'static str>,
    /// The stored settings could not be read (LOC-015): the file holds no settings, so that the
    /// defaults shown in their place are not taken for what the user chose.
    pub settings_left_out: bool,
}

/// The file may hold values of a project (SEC-091).
impl fmt::Debug for ExportOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportOutput")
            .field("bytes", &self.contents.len())
            .field("connections", &self.connections)
            .field("queries", &self.queries)
            .finish_non_exhaustive()
    }
}

/// The saved connections in the user's order (CON-061): by position, then by name.
fn in_order(book: &crate::connections::Book) -> Vec<&Held> {
    let mut held: Vec<&Held> = book.entries.values().collect();
    held.sort_by(|a, b| {
        (a.record.position, &a.record.name, &a.record.id).cmp(&(
            b.record.position,
            &b.record.name,
            &b.record.id,
        ))
    });
    held
}

/// The `settings.export` command (LOC-040): the settings, the saved connections and the saved
/// queries, as they are chosen. No credential, token or key is in the file, and nothing this device keeps for itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Export;

impl Command for Export {
    type Params = ExportParams;
    type Output = ExportOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("settings.export"),
        title: key!("Export settings"),
        summary: key!(
            "Writes the settings, the connections and the saved queries to a settings file, \
             without credentials."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: ExportParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ExportOutput, Error>> {
        Box::pin(async move {
            let chosen = params
                .sections
                .unwrap_or_else(|| vec![FileSection::Settings, FileSection::Connections]);
            let has = |section: FileSection| chosen.contains(&section);
            let mut slot = open(&context).await?;
            let (settings, unreadable) = load_or_unread(slot.store()?).await?;
            // A stored value that does not fit its setting is not in the file, and the default
            // shown in its place is not what the user chose: the section is left out whole.
            let settings_left_out =
                has(FileSection::Settings) && (unreadable || settings.has_unfit());
            let saved = if has(FileSection::SavedQueries) {
                Some(saved_queries::saved(&context, &mut slot).await?)
            } else {
                None
            };
            let (_, _, book) = slot.connections()?;
            let mut marks_left_out: usize = 0;
            let connections: Option<Vec<FileConnection>> =
                has(FileSection::Connections).then(|| {
                    let held = in_order(book).into_iter();
                    held.map(|held| {
                        let unwritten = transfer::unwritten_marks(&held.record).count();
                        marks_left_out = marks_left_out.saturating_add(unwritten);
                        FileConnection::of(&held.record)
                    })
                    .collect()
                });
            let mut queries_left_out = 0;
            let queries = saved.map(|saved| {
                let unreadable = usize::try_from(saved.unreadable).unwrap_or(usize::MAX);
                let (queries, left_out) = query_files::for_file(book, saved.queries);
                queries_left_out = left_out.saturating_add(unreadable);
                queries
            });
            let settings = (has(FileSection::Settings) && !settings_left_out).then_some(&settings);
            let contents = settings::file_of(settings, connections.as_deref(), queries.as_deref());
            Ok(ExportOutput {
                contents: query_files::within_bound(contents)?,
                connections: connections.map_or(0, |all| all.len()),
                marks_left_out,
                queries: queries.map_or(0, |all| all.len()),
                queries_left_out,
                not_chosen: FileSection::ALL
                    .into_iter()
                    .filter(|section| !has(*section))
                    .map(FileSection::name)
                    .collect(),
                settings_left_out,
            })
        })
    }
}

// ----- settings.import -----------------------------------------------------------------------

/// A section of the settings file that this build writes and reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FileSection {
    /// `settings`.
    Settings,
    /// `connections`.
    Connections,
    /// `savedQueries`.
    SavedQueries,
}

impl FileSection {
    const ALL: [Self; 3] = [Self::Settings, Self::Connections, Self::SavedQueries];

    /// Its name in the file.
    const fn name(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Connections => "connections",
            Self::SavedQueries => settings::saved_queries::SECTION,
        }
    }
}

/// What to do with one connection of the file (LOC-045, SEC-065): there is no default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Save it with its ID and no credential: for an ID that is not saved here.
    Add,
    /// Leave it out.
    Skip,
    /// Give the saved connection of the same ID the file's values: for an ID that is saved.
    Replace,
    /// Save it with a new ID and no credential: for an ID that is saved.
    Copy,
}

/// The user's choice for one connection of the file.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectionChoice {
    /// The connection's ID, as the file gives it.
    pub id: String,
    /// What to do with it.
    pub choice: Choice,
    /// For `copy`, the copy's name; the file's name when not given, as `connections.duplicate`
    /// keeps the original's. The interface gives a name that says it is a copy.
    #[serde(default)]
    pub name: Option<String>,
}

/// `settings.import`: the file's contents, the sections the user chose, a choice for each
/// connection to bring in, and whether to apply the import or only show what it would change.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    /// The file's contents, JSON text (LOC-045). Reading the file is the caller's.
    pub contents: String,
    /// The sections to import; the others are skipped (LOC-045: the user chooses).
    pub sections: Vec<FileSection>,
    /// Apply the import. Without it, nothing is changed and the preview is returned.
    #[serde(default)]
    pub apply: bool,
    /// The changes the user confirmed one by one (SEC-065): the keys of the settings whose
    /// weakening change is confirmed, and the keys a connection's [`ConnectionImport`] names
    /// (`connection:<id>:hosts`, `…:environment`, `…:read_only`, `…:credential`,
    /// `…:resource_set`, `…:read_only_marks`, `…:skip_single_confirmation`,
    /// `…:automatic_counts`).
    #[serde(default)]
    pub confirmed: Vec<String>,
    /// One choice per connection of the file to bring in, by ID; a connection with none is left
    /// out (LOC-045: there is no default).
    #[serde(default)]
    pub connections: Vec<ConnectionChoice>,
    /// What the user chose for the saved queries of the file (FS-058).
    #[serde(default)]
    pub queries: QueryChoices,
}

/// The file may hold values of a project (SEC-091).
impl fmt::Debug for ImportParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportParams")
            .field("bytes", &self.contents.len())
            .field("sections", &self.sections)
            .field("apply", &self.apply)
            .field("connections", &self.connections.len())
            .field("queries", &self.queries)
            .finish_non_exhaustive()
    }
}

/// One connection of the file, and what an import would do with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ConnectionImport {
    /// Its ID.
    pub id: String,
    /// Its name in the file, cleaned (SEC-128).
    pub name: Shown,
    /// Its project ID.
    pub project_id: String,
    /// How it signs in.
    pub method: MethodName,
    /// The tag it would be saved with (SEC-051).
    pub environment: Tag,
    /// The name of the saved connection of the same ID, cleaned; `None` when none is saved.
    pub saved_name: Option<Shown>,
    /// The choices it takes: `add` or `skip` for a new one, `skip`, `replace` or `copy` for one
    /// already saved, and `skip` alone for one this platform cannot use. `replace` is missing
    /// where `names_not_used` is set.
    pub offered: Vec<Choice>,
    /// The kind of saved data that keeps the saved connection from being replaced: the file's
    /// leads to another project, or to an emulator in place of the real project or the other way
    /// round, so its known names have to go (LOC-041), and this version does not use them as they
    /// are stored (LOC-021, LOC-023).
    pub names_not_used: Option<DataFamily>,
    /// The choice given for it, if any.
    pub chosen: Option<Choice>,
    /// For one already saved, each difference between the saved connection and the file's.
    pub differences: Vec<Difference>,
    /// For one already saved, the key that confirms that a replace drops the link to its
    /// credential: the method, the project or the principal changes. The connection then needs
    /// its credential again; the credential itself is not removed.
    pub drops_credential: Option<String>,
    /// The keys that confirm, item by item, the settings of it that are less safe once it is
    /// added, copied or changed: `connection:<id>:skip_single_confirmation` while the skip of
    /// SEC-113 is on and `…:automatic_counts` while the automatic counts of FS-202 are (LOC-071).
    /// A replace that changes nothing needs neither.
    pub weakening: Vec<String>,
    /// Why this platform cannot use it, as the code of the check it fails here: in the web app
    /// `clients.emulator_address_remote_desktop_only` for an emulator on another computer
    /// (CON-035), on desktop `egress.emulator_hosts_fixed` where the policy takes no such host.
    /// Such a connection takes `skip` alone and needs no choice: it is left out (LOC-040).
    pub unusable: Option<String>,
    /// For an emulator connection, each emulator the file names and where it would be reached,
    /// so that the preview of a connection to be added shows every host it would add (CON-035,
    /// SEC-065); empty for any other connection.
    pub emulators: Vec<emulators::NamedEmulator>,
}

/// What an import changes, or would change.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ImportOutput {
    /// Whether the import was applied; `false` for a preview.
    pub applied: bool,
    /// Whether the file holds a `settings` section, chosen or not, so that what the file can
    /// bring in can be named before anything is chosen (LOC-040).
    pub settings_in_file: bool,
    /// The settings that change. Each with `weakens` set must be confirmed on its own.
    pub changes: Vec<SettingChange>,
    /// When settings of saved data change: everything the retention pass that follows the import
    /// deletes, undo snapshots included (LOC-044, SEC-065).
    pub deletes: Option<RetentionReport>,
    /// How many settings of the file this build does not know: they are left out, never stored
    /// (SEC-065).
    pub unknown_settings: usize,
    /// The sections of the file that were not imported: not chosen, or not read by this build.
    pub skipped_sections: Vec<&'static str>,
    /// How many members of the file are neither a header field nor a known section.
    pub unknown_sections: usize,
    /// Every connection of the file, in its order.
    pub connections: Vec<ConnectionImport>,
    /// How many connections are added with their own ID, or would be.
    pub added: usize,
    /// How many are added as copies with a new ID, or would be.
    pub copied: usize,
    /// How many saved connections take the file's values, or would.
    pub replaced: usize,
    /// How many connections of the chosen `connections` section are left out: skipped, or given
    /// no choice.
    pub left_out: usize,
    /// What becomes of the saved queries of the file, when it has that section and it is chosen
    /// (FS-058). Their connections are looked for among those saved here and those that this
    /// import adds or replaces.
    pub queries: Option<QueriesImport>,
}

impl ImportOutput {
    /// The changes that `confirmed`, the keys an import confirms, stand for, each with its value
    /// before and after, and what the changes of settings among them delete, by family (LOC-044):
    /// what the user is shown, given with the import so that it applies only while these are
    /// still the changes it makes (SEC-131).
    #[must_use]
    pub fn stated(&self, confirmed: &[String]) -> Vec<StatedChange> {
        let mut stated: Vec<StatedChange> = self
            .changes
            .iter()
            .filter(|change| change.weakens && confirmed.iter().any(|key| key == change.key))
            .map(StatedChange::setting)
            .collect();
        if !stated.is_empty() {
            stated.extend(self.deletes.as_ref().map(StatedChange::deleted));
        }
        let connections = self
            .connections
            .iter()
            .flat_map(|connection| &connection.differences)
            .filter_map(|difference| {
                let key = difference
                    .confirm
                    .as_ref()
                    .filter(|key| confirmed.contains(key))?;
                Some(StatedChange::imported(
                    key,
                    &difference.saved,
                    &difference.file,
                ))
            });
        stated.extend(connections);
        stated
    }
}

/// The code of a choice for a connection the file does not hold, or a second choice for one;
/// the fact `problem` says which (`not_in_file`, `twice`).
pub const IMPORT_CHOICE_UNKNOWN: firecraft_model::ErrorCode =
    error_code!("settings.import.choice_unknown");
/// The code of a choice a connection does not take: `add` for an ID that is saved, `replace` or
/// `copy` for one that is not, or a name given other than for a copy, empty, or not one that the
/// user could give a connection (SEC-128). The facts `item` (its place in the file, from 1) and
/// `choice` locate it.
pub const IMPORT_CHOICE_REFUSED: firecraft_model::ErrorCode =
    error_code!("settings.import.choice_refused");

const fn choice_text(choice: Choice) -> firecraft_model::StaticText {
    match choice {
        Choice::Add => text!("add"),
        Choice::Skip => text!("skip"),
        Choice::Replace => text!("replace"),
        Choice::Copy => text!("copy"),
    }
}

/// Whether `held` uses a credential: a credential record, or a pasted token given in this run.
const fn has_credential(held: &Held) -> bool {
    held.record.credential.is_some() || matches!(held.holding, Holding::Pasted { token: Some(_) })
}

/// One connection of an applied import, as it is saved.
struct Saving {
    record: ConnectionRecord,
    /// For a replace, the saved connection as held, and whether its credential link is kept.
    replacing: Option<(Held, bool)>,
}

/// The `settings.import` command (LOC-040, LOC-041, LOC-045, SEC-061, SEC-065).
#[derive(Clone, Copy, Debug, Default)]
pub struct Import;

impl Command for Import {
    type Params = ImportParams;
    type Output = ImportOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("settings.import"),
        title: key!("Import settings"),
        summary: key!(
            "Reads a settings file and shows what it would change; applies it when asked, with \
             each connection chosen and each change that weakens a protection confirmed on its \
             own."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    #[expect(
        clippy::too_many_lines,
        reason = "one import, read, previewed and applied in the order the user sees it"
    )]
    fn run<'a>(
        &'a self,
        params: ImportParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ImportOutput, Error>> {
        Box::pin(async move {
            let file = settings::read_file(&params.contents)?;
            let net = context.local().net();
            // An emulator's address is read as one the user types here (SEC-054, CON-035): a
            // connection whose address every platform takes but this one refuses is not a reason
            // to refuse the file (LOC-040); it is shown with why, and can only be left out.
            let (platform, accepts_hosts) =
                net.network
                    .as_ref()
                    .map_or((PlatformKind::Web, false), |network| {
                        (
                            network.emulators.platform,
                            network.policy.accepts_emulator_hosts(),
                        )
                    });
            let mut incoming = Vec::new();
            for (index, connection) in file.connections.iter().flatten().enumerate() {
                let place = index.saturating_add(1);
                let record = connection.record(place)?;
                let unusable = connection.unusable_here(platform, accepts_hosts);
                incoming.push((connection, record, unusable));
            }
            let settings_chosen = params.sections.contains(&FileSection::Settings);
            let connections_chosen = params.sections.contains(&FileSection::Connections);
            let queries_chosen = params.sections.contains(&FileSection::SavedQueries);
            let settings_in_file = file.settings.is_some();
            let mut skipped = Vec::new();
            if settings_in_file && !settings_chosen {
                skipped.push("settings");
            }
            if file.connections.is_some() && !connections_chosen {
                skipped.push("connections");
            }
            if file.queries.is_some() && !queries_chosen {
                skipped.push(settings::saved_queries::SECTION);
            }
            let incoming_queries = file.queries.filter(|_| queries_chosen);
            skipped.extend(file.skipped.iter().copied());
            let incoming_settings = match file.settings {
                Some(values) if settings_chosen => values,
                _ => BTreeMap::new(),
            };
            let mut choices: BTreeMap<&str, &ConnectionChoice> = BTreeMap::new();
            for choice in &params.connections {
                if !incoming.iter().any(|(file, ..)| file.id == choice.id) {
                    return Err(Error::new(Category::InvalidInput, IMPORT_CHOICE_UNKNOWN)
                        .with_fact(text!("problem"), text!("not_in_file")));
                }
                if choices.insert(choice.id.as_str(), choice).is_some() {
                    return Err(Error::new(Category::InvalidInput, IMPORT_CHOICE_UNKNOWN)
                        .with_fact(text!("problem"), text!("twice")));
                }
            }

            let mut slot = open(&context).await?;
            let (current, unreadable) = load(slot.store()?).await?;
            let Plan {
                after,
                changes,
                unknown,
            } = settings::plan(&current, &incoming_settings, TABLE)?;
            // Settings that cannot be read are not changed by an import, and nothing is deleted
            // (LOC-015).
            let deletes = if unreadable {
                None
            } else {
                will_delete(slot.store()?, &context, &current, &after).await?
            };
            let saved_queries = match &incoming_queries {
                Some(_) => Some(saved_queries::saved(&context, &mut slot).await?),
                None => None,
            };
            let (store, _, book) = slot.connections()?;
            let mut shown = Vec::with_capacity(incoming.len());
            let mut chosen_list = Vec::new();
            let mut unconfirmed = settings::unconfirmed(&changes, &params.confirmed);
            // Why the names of a project that a connection no longer reaches cannot go.
            let names_stay = removal::names_searchable(store).err();
            for (index, (file_connection, record, unusable)) in incoming.iter().enumerate() {
                let place = index.saturating_add(1);
                let saved = book.get(&record.id).cloned();
                let names_stay = names_stay.as_ref().filter(|_| {
                    saved
                        .as_ref()
                        .is_some_and(|held| leaves(&held.record, record))
                });
                let offered = if unusable.is_some() {
                    vec![Choice::Skip]
                } else if names_stay.is_some() {
                    vec![Choice::Skip, Choice::Copy]
                } else if saved.is_some() {
                    vec![Choice::Skip, Choice::Replace, Choice::Copy]
                } else {
                    vec![Choice::Add, Choice::Skip]
                };
                let given = choices
                    .get(file_connection.id.as_str())
                    .filter(|_| connections_chosen);
                if let Some(given) = given {
                    if let Some(error) = names_stay
                        && given.choice == Choice::Replace
                    {
                        return Err(error.clone());
                    }
                    let refused = !offered.contains(&given.choice)
                        || (given.name.is_some() && given.choice != Choice::Copy)
                        || given
                            .name
                            .as_ref()
                            .is_some_and(|name| name.trim().is_empty() || kept(name) != *name);
                    if refused {
                        return Err(Error::new(Category::InvalidInput, IMPORT_CHOICE_REFUSED)
                            .with_fact(text!("item"), place)
                            .with_fact(text!("choice"), choice_text(given.choice)));
                    }
                }
                let differences = saved
                    .as_ref()
                    .map(|held| transfer::differences(&held.record, record))
                    .unwrap_or_default();
                let keeps = saved
                    .as_ref()
                    .is_none_or(|held| transfer::keeps_credential(&held.record, record));
                let drops_credential = saved
                    .as_ref()
                    .filter(|held| has_credential(held) && !keeps)
                    .map(|_| confirmation_key(&file_connection.id, Confirmed::Credential));
                let weakening = transfer::weakening_keys(record);
                if let Some(given) = given {
                    let keys: Vec<&String> = match given.choice {
                        Choice::Replace => differences
                            .iter()
                            .filter_map(|difference| difference.confirm.as_ref())
                            .chain(drops_credential.as_ref())
                            .chain(weakening.iter().filter(|_| !differences.is_empty()))
                            .collect(),
                        Choice::Add | Choice::Copy => weakening.iter().collect(),
                        Choice::Skip => Vec::new(),
                    };
                    for key in keys {
                        if !params.confirmed.contains(key) {
                            unconfirmed = unconfirmed.saturating_add(1);
                        }
                    }
                    chosen_list.push((given.choice, given.name.clone(), record, saved.clone()));
                }
                shown.push(ConnectionImport {
                    id: file_connection.id.clone(),
                    name: Shown::of(&record.name),
                    project_id: file_connection.project_id.clone(),
                    method: file_connection.method_name(),
                    environment: file_connection.tag(),
                    saved_name: saved.as_ref().map(|held| Shown::of(&held.record.name)),
                    offered,
                    names_not_used: names_stay.map(|_| DataFamily::KnownNames),
                    chosen: given.map(|given| given.choice),
                    differences,
                    drops_credential,
                    weakening,
                    unusable: unusable.clone(),
                    emulators: emulators::named(record),
                });
            }
            let count = |which: Choice| {
                chosen_list
                    .iter()
                    .filter(|(choice, ..)| *choice == which)
                    .count()
            };
            let (added, copied, replaced) = (
                count(Choice::Add),
                count(Choice::Copy),
                count(Choice::Replace),
            );
            let left_out = if connections_chosen {
                incoming
                    .len()
                    .saturating_sub(added.saturating_add(copied).saturating_add(replaced))
            } else {
                0
            };
            let mut query_puts = Vec::new();
            let queries = match (&incoming_queries, &saved_queries) {
                (Some(queries), Some(held)) => {
                    // As the connections are once the import is applied; a copy is beside the
                    // saved one of its ID, which stays the one that is meant.
                    let mut known = query_files::known(book);
                    for (choice, _, record, _) in &chosen_list {
                        if matches!(choice, Choice::Add | Choice::Replace) {
                            known.insert(&record.id, *record);
                        }
                    }
                    let (output, puts) = query_files::plan(
                        &context,
                        &known,
                        held,
                        queries,
                        &params.queries,
                        params.apply,
                    )?;
                    query_puts = puts;
                    Some(output)
                }
                _ => None,
            };
            let output = ImportOutput {
                applied: false,
                settings_in_file,
                changes,
                deletes,
                unknown_settings: unknown,
                skipped_sections: skipped,
                unknown_sections: file.unknown_sections,
                connections: shown,
                added,
                copied,
                replaced,
                left_out,
                queries,
            };
            if !params.apply {
                return Ok(output);
            }
            // This one hold of the store reads, judges and writes. A confirmation of changes that
            // are no longer the ones the import makes confirms nothing (SEC-131).
            let outdated = context
                .given()
                .shown()
                .is_some_and(|shown| shown != output.stated(&params.confirmed));
            if unconfirmed > 0 || outdated {
                let mut refusal = Error::new(Category::InvalidInput, IMPORT_UNCONFIRMED)
                    .with_fact(text!("unconfirmed"), unconfirmed);
                if outdated {
                    refusal = refusal.with_fact(text!("outdated"), true);
                }
                for (name, value) in output.deletes.iter().flat_map(deletion_facts) {
                    refusal = refusal.with_fact(name, value);
                }
                return Err(refusal);
            }

            // Every connection and every saved query is saved in one batch with the settings: all
            // of it, or none (LOC-045).
            let now = context.ports().clock.now_utc().millis_since_epoch();
            let mut next = book.next_position();
            let mut saving = Vec::new();
            for (choice, name, record, saved) in chosen_list {
                let mut record = record.clone();
                match (choice, saved) {
                    (Choice::Add, _) => {}
                    (Choice::Copy, copied) => {
                        // A new ID that no saved connection, no connection of the file and no
                        // copy made here already has: a copy never takes another's place.
                        let random = context.local().random()?;
                        let mut id = RecordId::new(&*random)?;
                        while book.get(&id).is_some()
                            || incoming.iter().any(|(_, other, _)| other.id == id)
                            || saving.iter().any(|saving: &Saving| saving.record.id == id)
                        {
                            id = RecordId::new(&*random)?;
                        }
                        record.id = id;
                        if let Some(name) = name {
                            record.name = name;
                        }
                        if let Some(held) = copied {
                            transfer::keep_unwritten_marks(&held.record, &mut record);
                        }
                    }
                    (Choice::Replace, Some(held)) => {
                        let keeps = transfer::keeps_credential(&held.record, &record);
                        record.position = held.record.position;
                        record.added = held.record.added;
                        transfer::keep_unwritten_marks(&held.record, &mut record);
                        // The number this device read stays while the project is the same; a
                        // file gives none (CON-040, SEC-027).
                        if held.record.project_id == record.project_id {
                            record
                                .project_number
                                .clone_from(&held.record.project_number);
                        }
                        if keeps {
                            record.credential.clone_from(&held.record.credential);
                            record.principal.clone_from(&held.record.principal);
                            record.last_used = held.record.last_used;
                        }
                        saving.push(Saving {
                            record,
                            replacing: Some((held, keeps)),
                        });
                        continue;
                    }
                    (Choice::Skip | Choice::Replace, _) => continue,
                }
                // A new connection, after the saved ones in the file's order (CON-061).
                record.position = next;
                next = next.saturating_add(1);
                record.added = Some(now);
                saving.push(Saving {
                    record,
                    replacing: None,
                });
            }
            let puts: Vec<Change<ConnectionRecord>> = saving
                .iter()
                .map(|saving| Change::Put(saving.record.id.record_key(), saving.record.clone()))
                .collect();
            // The names seen in the listings of a project that a connection no longer reaches go
            // with it, in the same batch: Go to path would complete them in the new project
            // (UX-026, LOC-041).
            let elsewhere: Vec<RecordId> = saving
                .iter()
                .filter_map(|saving| {
                    let (held, _) = saving.replacing.as_ref()?;
                    leaves(&held.record, &saving.record).then(|| saving.record.id.clone())
                })
                .collect();
            let names = if elsewhere.is_empty() {
                Vec::new()
            } else {
                removal::known_names_of(store, &elsewhere).await?
            };
            let settings_change = after != current;
            // Below the root of an origin the saved queries are the session's, not the store's
            // (SEC-079): they are kept once the store holds the rest.
            let (stored, session) = if saved_queries::session_only(&context) {
                (Vec::new(), query_puts)
            } else {
                (query_puts, Vec::new())
            };
            if settings_change && puts.is_empty() && stored.is_empty() {
                save(store, &after).await?;
            } else if settings_change || !puts.is_empty() || !stored.is_empty() {
                let mut batch = Deletion::new();
                if settings_change {
                    let record = SettingsRecord {
                        values: after.to_values(),
                    };
                    batch = batch.with::<SettingsFamily>(vec![Change::Put(record_key(), record)]);
                }
                if !puts.is_empty() {
                    batch = batch.with::<Connections>(puts).with::<KnownNames>(names);
                }
                if !stored.is_empty() {
                    let stored = stored.into_iter();
                    let stored = stored.map(|query| Change::Put(query.id.record_key(), query));
                    batch = batch.with::<SavedQueries>(stored.collect());
                }
                store.write_several(batch).await?;
            }
            if !session.is_empty() {
                context.local().queries.save(None, session).await?;
            }
            let mut appeared = Vec::new();
            let mut replaced_ids = Vec::new();
            for Saving { record, replacing } in saving {
                let id = record.id.clone();
                match replacing {
                    // The same credential: the safety policy reads the new mark, and the
                    // requests not yet started the new limit (SEC-050, ARC-044).
                    Some((held, true)) => {
                        net.mark(&record);
                        net.gates.set_limit(&id, record.request_concurrency);
                        book.entries.insert(id.clone(), Held { record, ..held });
                        replaced_ids.push(id);
                    }
                    // The credential link is dropped: the connection's tokens go at once and it
                    // asks for its credential (LOC-041).
                    Some((_, false)) => {
                        net.detach(&id);
                        let holding = net.attach(&record, None);
                        book.entries.insert(id.clone(), fresh(record, holding));
                        replaced_ids.push(id);
                    }
                    None => {
                        let holding = net.attach(&record, None);
                        book.entries.insert(id.clone(), fresh(record, holding));
                        appeared.push(id);
                    }
                }
            }
            emulators::sync_hosts(net, Some(book));
            drop(slot);
            context.local().changed(|told| {
                told.settings |= settings_change;
                for id in &appeared {
                    told.connections.appeared.insert(id.as_str().to_owned());
                }
                for id in &replaced_ids {
                    told.connections.changed.insert(id.as_str().to_owned());
                }
            });
            data_changed(&context, &current, &after);
            Ok(ImportOutput {
                applied: true,
                ..output
            })
        })
    }
}

/// Whether `held`, replaced by `record`, no longer reaches what it was listed for, so that its known
/// names go (UX-026, LOC-041).
fn leaves(held: &ConnectionRecord, record: &ConnectionRecord) -> bool {
    ListingsOf::of(held) != ListingsOf::of(record)
}

/// A connection just saved by an import: not tested, not used, its project not yet listed.
const fn fresh(record: ConnectionRecord, holding: Holding) -> Held {
    Held {
        record,
        holding,
        project_gone: false,
        last_test: None,
        last_used: None,
    }
}
