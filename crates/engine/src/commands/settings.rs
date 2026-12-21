//! `settings.get`, `settings.set`, `settings.reset`, `settings.export` and `settings.import`
//! (LOC-040, LOC-045, LOC-046, LOC-051, SEC-065).

use std::collections::BTreeMap;

use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, RunsAs, Scope, Undo, error_code, text};
use firecraft_ports::BoxFuture;
use firecraft_store::{Found, RecordKey, Store};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::command::{Command, Context};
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
const COMMIT_FAILED: &str = "store.commit_failed";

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
        Found::Unreadable(_) => (Settings::default(), true),
    })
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
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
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
#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetParams {
    /// The setting's key.
    pub key: String,
    /// Its new value.
    pub value: Value,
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
        summary: key!("Changes one setting."),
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

    fn run<'a>(
        &'a self,
        params: SetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SettingValue, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let (mut settings, _) = load(store).await?;
            settings.set(&params.key, &params.value)?;
            save(store, &settings).await?;
            drop(slot);
            context.local().changed(|changes| changes.settings = true);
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

    fn run<'a>(
        &'a self,
        params: ResetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SettingsOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let (mut settings, _) = load(store).await?;
            settings.reset(params.section);
            save(store, &settings).await?;
            drop(slot);
            context.local().changed(|changes| changes.settings = true);
            output(&settings, false)
        })
    }
}

// ----- settings.export -----------------------------------------------------------------------

/// `settings.export` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportParams {}

/// The settings file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ExportOutput {
    /// The file's contents, JSON text in UTF-8 (LOC-045). The caller writes it where the user
    /// chose.
    pub contents: String,
}

/// The `settings.export` command (LOC-040). No credential, token or key is in the file.
#[derive(Clone, Copy, Debug, Default)]
pub struct Export;

impl Command for Export {
    type Params = ExportParams;
    type Output = ExportOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("settings.export"),
        title: key!("Export settings"),
        summary: key!("Writes the settings to a settings file, without credentials."),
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
        _params: ExportParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ExportOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let (settings, _) = load(slot.store()?).await?;
            Ok(ExportOutput {
                contents: settings::export(&settings),
            })
        })
    }
}

// ----- settings.import -----------------------------------------------------------------------

/// A section of the settings file that this build can import.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ImportSection {
    /// `settings`.
    Settings,
}

/// `settings.import`: the file's contents, the sections the user chose, and whether to apply
/// the import or only show what it would change.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    /// The file's contents, JSON text (LOC-045). Reading the file is the caller's.
    pub contents: String,
    /// The sections to import; the others are skipped (LOC-045: the user chooses).
    pub sections: Vec<ImportSection>,
    /// Apply the import. Without it, nothing is changed and the preview is returned.
    #[serde(default)]
    pub apply: bool,
    /// The keys of the settings whose weakening change the user confirmed, one by one
    /// (SEC-065).
    #[serde(default)]
    pub confirmed: Vec<String>,
}

/// What an import changes, or would change.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ImportOutput {
    /// Whether the import was applied; `false` for a preview.
    pub applied: bool,
    /// The settings that change. Each with `weakens` set must be confirmed on its own.
    pub changes: Vec<SettingChange>,
    /// How many settings of the file this build does not know: they are left out, never stored
    /// (SEC-065).
    pub unknown_settings: usize,
    /// The sections of the file that were not imported: not chosen, or not read by this build.
    pub skipped_sections: Vec<&'static str>,
    /// How many members of the file are neither a header field nor a known section.
    pub unknown_sections: usize,
}

/// The `settings.import` command (LOC-040, LOC-045, SEC-061, SEC-065).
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
             each change that weakens a protection confirmed on its own."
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

    fn run<'a>(
        &'a self,
        params: ImportParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ImportOutput, Error>> {
        Box::pin(async move {
            let file = settings::read_file(&params.contents)?;
            let mut skipped = file.skipped.clone();
            let chosen = params.sections.contains(&ImportSection::Settings);
            let incoming = match file.settings {
                Some(values) if chosen => values,
                Some(_) => {
                    skipped.insert(0, "settings");
                    BTreeMap::new()
                }
                None => BTreeMap::new(),
            };
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let (current, _) = load(store).await?;
            let Plan {
                after,
                changes,
                unknown,
            } = settings::plan(&current, &incoming, TABLE)?;
            let output = ImportOutput {
                applied: false,
                changes,
                unknown_settings: unknown,
                skipped_sections: skipped,
                unknown_sections: file.unknown_sections,
            };
            if !params.apply {
                return Ok(output);
            }
            let unconfirmed = settings::unconfirmed(&output.changes, &params.confirmed);
            if unconfirmed > 0 {
                return Err(Error::new(Category::InvalidInput, IMPORT_UNCONFIRMED)
                    .with_fact(text!("unconfirmed"), unconfirmed));
            }
            if after != current {
                save(store, &after).await?;
                drop(slot);
                context.local().changed(|changes| changes.settings = true);
            }
            Ok(ImportOutput {
                applied: true,
                ..output
            })
        })
    }
}
