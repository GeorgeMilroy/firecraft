//! The user's settings: the typed record, the table that names each setting by a stable key, and
//! the settings file (ARC-090, LOC-040, LOC-045, LOC-051, SEC-065).
//!
//! Only the settings that rows of M0, M1 and M2 name exist: the appearance of UX-060, UX-063,
//! UX-068 and UX-125, the date and time presentation of ARC-072, emulator discovery of CON-117
//! and CON-118, how the connection switcher groups connections (CON-108), where toasts appear and
//! for how long (UX-353), how many attempts a request gets (ARC-052), and from M2 the settings of saved data
//! (LOC-044, in [`DataSettings`]) and how values are shown (UX-212, UX-346, UX-201, UX-204 and
//! ARC-094, in [`Display`]).
//! Each is named by a stable key (`appearance.theme`) for `settings.get`,
//! `settings.set` and the settings file.
//!
//! Two settings are device-local: `behavior.first_run_completed`, which records that first run
//! (UX-165) was left on this device, and `appearance.panels`, how the side panels stand (UX-002).
//! They say something about this device, not a choice to carry to another one, so they are neither
//! exported nor imported, and resetting the settings leaves them (LOC-051 resets what the user
//! chose). Erasing all data removes it with the rest, which brings
//! first run back (SEC-092).
//!
//! A setting this build does not know, written to the store by a newer version, is kept as it
//! was: it is stored, exported again and never lost by this build (LOC-045). One found in an
//! imported file is left out and counted: this build cannot show whether its value makes
//! FireCraft less safe, so nobody could confirm it (SEC-065), and a later build that knows it
//! would apply it unasked.

use std::collections::BTreeMap;

use firecraft_clients::RetryAttempts;
use firecraft_model::{Category, Error, ErrorCode, StaticText, error_code, text};
use firecraft_store::{Family, FamilySpec, SETTINGS};
use schemars::{JsonSchema, SchemaGenerator};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::connections::transfer::{self, FileConnection, MAX_FILE_CONNECTIONS};
use crate::params;

mod data;
pub mod display;
pub mod panels;
mod preview;
pub mod saved_queries;
pub use data::DataSettings;
pub use display::Display;
pub use panels::Panels;
pub use preview::{MAX_PREVIEW_CHARS, MAX_PREVIEW_FIELDS, RecordPreview};

/// A section of the settings screen (UX-164). Only sections that hold a setting are listed; the
/// screen says of the others that they have none yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    /// How the interface looks, and how dates and times are shown.
    Appearance,
    /// What the app does by itself.
    Behavior,
    /// How the interface arranges what it lists.
    Interface,
    /// What FireCraft asks about before it goes on (PRD-015).
    Safety,
    /// How long saved data is kept, and how large it may grow (LOC-044).
    Data,
}

impl Section {
    /// Every section that holds a setting.
    pub const ALL: [Self; 5] = [
        Self::Appearance,
        Self::Behavior,
        Self::Interface,
        Self::Safety,
        Self::Data,
    ];
}

/// Light, Dark, or follow the system (UX-060).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Follow the operating system or browser.
    #[default]
    System,
    /// Light.
    Light,
    /// Dark.
    Dark,
}

/// Row and control heights (UX-063).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    /// Comfortable.
    #[default]
    Comfortable,
    /// Compact.
    Compact,
}

/// Whether transitions run (UX-125).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    /// As the system asks.
    #[default]
    System,
    /// Always.
    Full,
    /// Never.
    Reduced,
}

/// The time zone dates and times are shown in (ARC-072).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimeZone {
    /// The system's.
    #[default]
    System,
    /// Coordinated Universal Time.
    Utc,
}

/// The clock dates and times are shown with (ARC-072).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum ClockFormat {
    /// As the system shows it.
    #[default]
    #[serde(rename = "system")]
    System,
    /// 12-hour.
    #[serde(rename = "12h")]
    TwelveHour,
    /// 24-hour.
    #[serde(rename = "24h")]
    TwentyFourHour,
}

/// How the connection switcher groups the connections (CON-108).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitcherGrouping {
    /// By the groups the user made.
    #[default]
    Groups,
    /// By the credential the connections share.
    Credential,
}

/// The corner of the window toasts appear in (UX-353).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToastPosition {
    /// Bottom right.
    #[default]
    BottomRight,
    /// Bottom left.
    BottomLeft,
    /// Top right.
    TopRight,
    /// Top left.
    TopLeft,
}

/// How many seconds a toast that offers no action stays (UX-353).
pub const TOAST_SECONDS: std::ops::RangeInclusive<u8> = 4..=30;
/// The default of [`TOAST_SECONDS`].
pub const DEFAULT_TOAST_SECONDS: u8 = 6;

/// The interface scale in percent, from 80 to 200 (UX-068).
pub const SCALE_PERCENT: std::ops::RangeInclusive<u16> = 80..=200;

/// The Emulator Hub port of KC-017.
pub const DEFAULT_HUB_PORT: u16 = 4400;
/// The Emulator UI port of KC-017.
pub const DEFAULT_UI_PORT: u16 = 4000;

/// Every setting of this build, with its value. [`Default`] gives each setting's default.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// `appearance.theme` (UX-060).
    pub theme: Theme,
    /// `appearance.density` (UX-063).
    pub density: Density,
    /// `appearance.scale_percent` (UX-068).
    pub scale_percent: u16,
    /// `appearance.motion` (UX-125).
    pub motion: Motion,
    /// `appearance.time_zone` (ARC-072).
    pub time_zone: TimeZone,
    /// `appearance.clock` (ARC-072).
    pub clock: ClockFormat,
    /// `appearance.record_preview` (UX-209).
    pub record_preview: RecordPreview,
    /// How the data views show values, and the interface its numbers (UX-212, UX-346, UX-201,
    /// UX-204, ARC-094).
    pub display: Display,
    /// `appearance.panels` (UX-002): the side panels as the user left them. Device-local.
    pub panels: Panels,
    /// `behavior.find_emulators_at_start` (CON-117).
    pub find_emulators_at_start: bool,
    /// `behavior.emulator_hub_port` (CON-118).
    pub emulator_hub_port: u16,
    /// `behavior.emulator_ui_port` (CON-118).
    pub emulator_ui_port: u16,
    /// `behavior.first_run_completed` (UX-165): first run was left on this device. Device-local.
    pub first_run_completed: bool,
    /// `interface.switcher_grouping` (CON-108): how the connection switcher groups the
    /// connections.
    pub switcher_grouping: SwitcherGrouping,
    /// `interface.toast_position` (UX-353).
    pub toast_position: ToastPosition,
    /// `interface.toast_seconds` (UX-353), from 4 to 30.
    pub toast_seconds: u8,
    /// `interface.success_toasts` (UX-353): whether a toast says that an action succeeded when it
    /// offers nothing to do about it.
    pub success_toasts: bool,
    /// `interface.cost_meter` (PRD-055): whether the status bar shows what the session cost.
    pub cost_meter: bool,
    /// `network.retry_attempts` (ARC-052): how many attempts a request gets in all, from 1 (no
    /// retry) to 10.
    pub retry_attempts: RetryAttempts,
    /// `behavior.firestore_page_size` (FS-009): how many documents a page of a listing or a
    /// query asks for, from 10 to 1,000.
    pub firestore_page_size: u32,
    /// `behavior.expand_all_requests` (UX-208): how many requests expanding everything below a
    /// node of a tree sends before it asks, from 1 to 1,000.
    pub expand_all_requests: u32,
    /// The settings of saved data (LOC-044): `retention.*`, `undo.*` and
    /// `store.size_limit_mib`.
    pub data: DataSettings,
    /// `safety.large_read_items` (PRD-015): above how many items a read asks before it reads
    /// on, from 1 to 1,000,000.
    pub large_read_items: u32,
    /// `safety.production_confirm_items` (SEC-052): above how many items a write on a Production
    /// connection asks for their count, from 1 to 1,000.
    pub production_confirm_items: u32,
    /// Settings this build does not know, as a newer version stored them, by key. An import
    /// never adds one.
    other: BTreeMap<String, Value>,
    /// Stored values of this build's settings that do not fit them, by key, of the settings that
    /// protect something (those with a `weakens` column): another version's wider range, say.
    /// The setting shows its default, the value stays stored until the setting is changed, and
    /// no retention pass runs while one of saved data is among them ([`Settings::unfit_data`]).
    unfit: BTreeMap<&'static str, Value>,
    /// The stored settings could not be read: these are the defaults, not what the user chose.
    unread: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            density: Density::default(),
            scale_percent: 100,
            motion: Motion::default(),
            time_zone: TimeZone::default(),
            clock: ClockFormat::default(),
            record_preview: RecordPreview::default(),
            display: Display::default(),
            panels: Panels::default(),
            find_emulators_at_start: true,
            emulator_hub_port: DEFAULT_HUB_PORT,
            emulator_ui_port: DEFAULT_UI_PORT,
            first_run_completed: false,
            switcher_grouping: SwitcherGrouping::default(),
            toast_position: ToastPosition::default(),
            toast_seconds: DEFAULT_TOAST_SECONDS,
            success_toasts: true,
            cost_meter: true,
            retry_attempts: RetryAttempts::DEFAULT,
            firestore_page_size: crate::firestore::DEFAULT_PAGE_SIZE,
            expand_all_requests: crate::firestore::DEFAULT_EXPAND_ALL_REQUESTS,
            data: DataSettings::default(),
            large_read_items: crate::firestore::queries::DEFAULT_LARGE_READ_ITEMS,
            production_confirm_items: crate::safety::DEFAULT_PRODUCTION_CONFIRM_ITEMS,
            other: BTreeMap::new(),
            unfit: BTreeMap::new(),
            unread: false,
        }
    }
}

/// Whether changing a setting from one value to another makes FireCraft less safe or less
/// private (SEC-065): such a change in an imported file is confirmed on its own.
pub type Weakens = fn(from: &Value, to: &Value) -> bool;

/// One row of the table of settings.
#[derive(Clone, Copy, Debug)]
pub struct Setting {
    /// The stable key.
    pub key: &'static str,
    /// The section it is shown in.
    pub section: Section,
    /// Set when a change can weaken a protection (SEC-065): from M2, the settings of saved data.
    pub weakens: Option<Weakens>,
    /// A fact about this device rather than a choice: never written to a settings file, never
    /// taken from one, and left as it is by a reset.
    pub device_local: bool,
}

/// Every setting, in the order of the screen. A setting that weakens a protection when changed
/// says so in its `weakens` column; SEC-065 names the thresholds of PRD-015, SEC-052 and
/// SEC-053, the skip of SEC-113, the release check of SEC-025, retention periods, and the
/// capture and size limits of LOC-044, of which this build has the last two.
pub const TABLE: &[Setting] = &[
    setting("appearance.theme", Section::Appearance),
    setting("appearance.density", Section::Appearance),
    setting("appearance.scale_percent", Section::Appearance),
    setting("appearance.motion", Section::Appearance),
    setting("appearance.time_zone", Section::Appearance),
    setting("appearance.clock", Section::Appearance),
    setting("appearance.record_preview", Section::Appearance),
    // How values are shown (UX-212, UX-346, UX-201, UX-204, ARC-094).
    display::ROWS[0],
    display::ROWS[1],
    display::ROWS[2],
    display::ROWS[3],
    display::ROWS[4],
    display::ROWS[5],
    display::ROWS[6],
    display::ROWS[7],
    display::ROWS[8],
    display::ROWS[9],
    display::ROWS[10],
    display::ROWS[11],
    display::ROWS[12],
    display::ROWS[13],
    display::ROWS[14],
    setting("behavior.find_emulators_at_start", Section::Behavior),
    setting("behavior.emulator_hub_port", Section::Behavior),
    setting("behavior.emulator_ui_port", Section::Behavior),
    device_local("behavior.first_run_completed", Section::Behavior),
    device_local("appearance.panels", Section::Appearance),
    setting("interface.switcher_grouping", Section::Interface),
    setting("interface.toast_position", Section::Interface),
    setting("interface.toast_seconds", Section::Interface),
    setting("interface.success_toasts", Section::Interface),
    setting("interface.cost_meter", Section::Interface),
    // Shown in Behavior with the proxy settings of SEC-123, whatever its key's first part.
    setting("network.retry_attempts", Section::Behavior),
    setting("behavior.firestore_page_size", Section::Behavior),
    setting("behavior.expand_all_requests", Section::Behavior),
    // The settings of saved data (LOC-044), each of which weakens a protection when changed as
    // SEC-065 says.
    data::ROWS[0],
    data::ROWS[1],
    data::ROWS[2],
    data::ROWS[3],
    data::ROWS[4],
    data::ROWS[5],
    data::ROWS[6],
    data::ROWS[7],
    data::ROWS[8],
    data::ROWS[9],
    // A threshold of PRD-015: raising it makes FireCraft ask less often (SEC-065).
    weakening("safety.large_read_items", Section::Safety, raised_threshold),
    // The threshold of SEC-052: raising it makes FireCraft ask less often (SEC-065).
    weakening(
        "safety.production_confirm_items",
        Section::Safety,
        raised_threshold,
    ),
];

/// A threshold raised: the user is asked less often (SEC-065).
fn raised_threshold(from: &Value, to: &Value) -> bool {
    match (from.as_u64(), to.as_u64()) {
        (Some(from), Some(to)) => to > from,
        _ => true,
    }
}

const fn weakening(key: &'static str, section: Section, weakens: Weakens) -> Setting {
    Setting {
        weakens: Some(weakens),
        ..setting(key, section)
    }
}

const fn setting(key: &'static str, section: Section) -> Setting {
    Setting {
        key,
        section,
        weakens: None,
        device_local: false,
    }
}

const fn device_local(key: &'static str, section: Section) -> Setting {
    Setting {
        device_local: true,
        ..setting(key, section)
    }
}

/// The code of a setting key this build does not know.
pub const UNKNOWN_SETTING: ErrorCode = error_code!("settings.unknown_key");
/// The code of a value that does not fit its setting; the fact `setting` names it.
pub const INVALID_VALUE: ErrorCode = error_code!("settings.invalid_value");

/// Whether `key` is a setting of saved data (LOC-044).
pub(crate) fn of_saved_data(key: &str) -> bool {
    data::owns(key)
}

/// The row of `key`, if this build has that setting.
#[must_use]
pub fn find(key: &str) -> Option<&'static Setting> {
    TABLE.iter().find(|setting| setting.key == key)
}

fn read<T: DeserializeOwned>(key: &'static str, value: &Value) -> Result<T, Error> {
    params::from_value(value).map_err(|_| invalid(key))
}

fn invalid(key: &'static str) -> Error {
    Error::new(Category::InvalidInput, INVALID_VALUE).with_fact(text!("setting"), key_text(key))
}

fn to_value<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// The key as static text, for the fact of an error: the key of a row of [`TABLE`].
pub(crate) fn key_text(key: &'static str) -> StaticText {
    match key {
        "appearance.theme" => text!("appearance.theme"),
        "appearance.density" => text!("appearance.density"),
        "appearance.scale_percent" => text!("appearance.scale_percent"),
        "appearance.motion" => text!("appearance.motion"),
        "appearance.time_zone" => text!("appearance.time_zone"),
        "appearance.clock" => text!("appearance.clock"),
        "appearance.record_preview" => text!("appearance.record_preview"),
        "behavior.find_emulators_at_start" => text!("behavior.find_emulators_at_start"),
        "behavior.emulator_hub_port" => text!("behavior.emulator_hub_port"),
        "behavior.emulator_ui_port" => text!("behavior.emulator_ui_port"),
        "behavior.first_run_completed" => text!("behavior.first_run_completed"),
        "appearance.panels" => text!("appearance.panels"),
        "interface.switcher_grouping" => text!("interface.switcher_grouping"),
        "interface.toast_position" => text!("interface.toast_position"),
        "interface.toast_seconds" => text!("interface.toast_seconds"),
        "interface.success_toasts" => text!("interface.success_toasts"),
        "interface.cost_meter" => text!("interface.cost_meter"),
        "network.retry_attempts" => text!("network.retry_attempts"),
        "behavior.firestore_page_size" => text!("behavior.firestore_page_size"),
        "behavior.expand_all_requests" => text!("behavior.expand_all_requests"),
        "safety.large_read_items" => text!("safety.large_read_items"),
        "safety.production_confirm_items" => text!("safety.production_confirm_items"),
        _ => data::key_text(key)
            .or_else(|| display::key_text(key))
            .unwrap_or(text!("unknown")),
    }
}

/// A port a discovery probe can use: not 0.
fn port(key: &'static str, value: &Value) -> Result<u16, Error> {
    let port: u16 = read(key, value)?;
    if port == 0 {
        Err(invalid(key))
    } else {
        Ok(port)
    }
}

impl Settings {
    /// The settings shown while the stored ones cannot be read: the defaults, marked as not being
    /// what the user chose (LOC-015).
    #[must_use]
    pub(crate) fn unread() -> Self {
        Self {
            unread: true,
            ..Self::default()
        }
    }

    /// The threshold a large read is judged against (PRD-015): `safety.large_read_items`, or the
    /// lowest value of its range while what the user chose is not known, because the settings
    /// cannot be read or the stored value does not fit. The user may have chosen less than the
    /// default, so more is asked then, and nothing is blocked (LOC-015).
    #[must_use]
    pub fn large_read_threshold(&self) -> u64 {
        let known = !self.unread
            && !self
                .unfit
                .contains_key(crate::firestore::queries::LARGE_READ_SETTING);
        u64::from(if known {
            self.large_read_items
        } else {
            *crate::firestore::queries::LARGE_READ_ITEMS.start()
        })
    }

    /// The threshold of SEC-052, `safety.production_confirm_items`; the lowest value of its range
    /// while what the user chose is not known, as for a large read.
    #[must_use]
    pub fn production_confirm_threshold(&self) -> u64 {
        let known = !self.unread && !self.unfit.contains_key(crate::safety::PRODUCTION_CONFIRM);
        u64::from(if known {
            self.production_confirm_items
        } else {
            *crate::safety::PRODUCTION_CONFIRM_ITEMS.start()
        })
    }

    /// Whether a stored value of a setting that protects something does not fit it.
    pub(crate) fn has_unfit(&self) -> bool {
        !self.unfit.is_empty()
    }

    /// The value of the setting `key`.
    ///
    /// # Errors
    ///
    /// [`UNKNOWN_SETTING`] for a key this build does not have.
    pub fn get(&self, key: &str) -> Result<Value, Error> {
        let value = match key {
            "appearance.theme" => to_value(&self.theme),
            "appearance.density" => to_value(&self.density),
            "appearance.scale_percent" => Value::from(self.scale_percent),
            "appearance.motion" => to_value(&self.motion),
            "appearance.time_zone" => to_value(&self.time_zone),
            "appearance.clock" => to_value(&self.clock),
            "appearance.record_preview" => to_value(&self.record_preview),
            "behavior.find_emulators_at_start" => Value::from(self.find_emulators_at_start),
            "behavior.emulator_hub_port" => Value::from(self.emulator_hub_port),
            "behavior.emulator_ui_port" => Value::from(self.emulator_ui_port),
            "behavior.first_run_completed" => Value::from(self.first_run_completed),
            "appearance.panels" => to_value(&self.panels),
            "interface.switcher_grouping" => to_value(&self.switcher_grouping),
            "interface.toast_position" => to_value(&self.toast_position),
            "interface.toast_seconds" => Value::from(self.toast_seconds),
            "interface.success_toasts" => Value::from(self.success_toasts),
            "interface.cost_meter" => Value::from(self.cost_meter),
            "network.retry_attempts" => Value::from(self.retry_attempts.get()),
            "behavior.firestore_page_size" => Value::from(self.firestore_page_size),
            "behavior.expand_all_requests" => Value::from(self.expand_all_requests),
            "safety.large_read_items" => Value::from(self.large_read_items),
            "safety.production_confirm_items" => Value::from(self.production_confirm_items),
            _ => match self.data.get(key).or_else(|| self.display.get(key)) {
                Some(value) => value,
                None => return Err(Error::new(Category::InvalidInput, UNKNOWN_SETTING)),
            },
        };
        Ok(value)
    }

    /// Sets the setting `key` to `value`.
    ///
    /// # Errors
    ///
    /// [`UNKNOWN_SETTING`] for a key this build does not have, [`INVALID_VALUE`] for a value
    /// that does not fit it, or that breaks the rule joining `undo.capture_mib` to
    /// `store.size_limit_mib` (LOC-044); nothing is changed then.
    pub fn set(&mut self, key: &str, value: &Value) -> Result<(), Error> {
        let before = self.data.clone();
        self.set_one(key, value)?;
        if let Err(error) = self.data.together(key) {
            self.data = before;
            return Err(error);
        }
        self.unfit.remove(key);
        Ok(())
    }

    /// Sets the setting `key` to `value` within its own range, without the rule that joins two
    /// settings of saved data, which an import checks once every setting is set.
    fn set_one(&mut self, key: &str, value: &Value) -> Result<(), Error> {
        match key {
            "appearance.theme" => self.theme = read("appearance.theme", value)?,
            "appearance.density" => self.density = read("appearance.density", value)?,
            "appearance.scale_percent" => {
                let percent: u16 = read("appearance.scale_percent", value)?;
                if !SCALE_PERCENT.contains(&percent) {
                    return Err(invalid("appearance.scale_percent"));
                }
                self.scale_percent = percent;
            }
            "appearance.motion" => self.motion = read("appearance.motion", value)?,
            "appearance.time_zone" => self.time_zone = read("appearance.time_zone", value)?,
            "appearance.clock" => self.clock = read("appearance.clock", value)?,
            "appearance.record_preview" => {
                let preview: RecordPreview = read("appearance.record_preview", value)?;
                if !preview.fits() {
                    return Err(invalid("appearance.record_preview"));
                }
                self.record_preview = preview;
            }
            "behavior.find_emulators_at_start" => {
                self.find_emulators_at_start = read("behavior.find_emulators_at_start", value)?;
            }
            "behavior.emulator_hub_port" => {
                self.emulator_hub_port = port("behavior.emulator_hub_port", value)?;
            }
            "behavior.emulator_ui_port" => {
                self.emulator_ui_port = port("behavior.emulator_ui_port", value)?;
            }
            "behavior.first_run_completed" => {
                self.first_run_completed = read("behavior.first_run_completed", value)?;
            }
            "appearance.panels" => {
                let panels: Panels = read("appearance.panels", value)?;
                if !panels.fits() {
                    return Err(invalid("appearance.panels"));
                }
                self.panels = panels;
            }
            "interface.switcher_grouping" => {
                self.switcher_grouping = read("interface.switcher_grouping", value)?;
            }
            "interface.toast_position" => {
                self.toast_position = read("interface.toast_position", value)?;
            }
            "interface.toast_seconds" => {
                let seconds: u8 = read("interface.toast_seconds", value)?;
                if !TOAST_SECONDS.contains(&seconds) {
                    return Err(invalid("interface.toast_seconds"));
                }
                self.toast_seconds = seconds;
            }
            "interface.success_toasts" => {
                self.success_toasts = read("interface.success_toasts", value)?;
            }
            "interface.cost_meter" => self.cost_meter = read("interface.cost_meter", value)?,
            "network.retry_attempts" => {
                let attempts: u8 = read("network.retry_attempts", value)?;
                self.retry_attempts = RetryAttempts::new(attempts)
                    .ok_or_else(|| invalid("network.retry_attempts"))?;
            }
            "behavior.firestore_page_size" => {
                let size: u32 = read("behavior.firestore_page_size", value)?;
                if !crate::firestore::PAGE_SIZES.contains(&size) {
                    return Err(invalid("behavior.firestore_page_size"));
                }
                self.firestore_page_size = size;
            }
            "behavior.expand_all_requests" => {
                let requests: u32 = read("behavior.expand_all_requests", value)?;
                if !crate::firestore::EXPAND_ALL_REQUESTS.contains(&requests) {
                    return Err(invalid("behavior.expand_all_requests"));
                }
                self.expand_all_requests = requests;
            }
            "safety.large_read_items" => {
                let items: u32 = read("safety.large_read_items", value)?;
                if !crate::firestore::queries::LARGE_READ_ITEMS.contains(&items) {
                    return Err(invalid("safety.large_read_items"));
                }
                self.large_read_items = items;
            }
            "safety.production_confirm_items" => {
                let items: u32 = read("safety.production_confirm_items", value)?;
                if !crate::safety::PRODUCTION_CONFIRM_ITEMS.contains(&items) {
                    return Err(invalid("safety.production_confirm_items"));
                }
                self.production_confirm_items = items;
            }
            _ if data::owns(key) => self.data.set(key, value)?,
            _ => match display::key(key) {
                Some(key) => self.display.set(key, value)?,
                None => return Err(Error::new(Category::InvalidInput, UNKNOWN_SETTING)),
            },
        }
        Ok(())
    }

    /// Sets every setting of `section`, or every setting when `None`, to its default (LOC-051).
    /// Settings this build does not know are kept, and so are the device-local ones.
    pub fn reset(&mut self, section: Option<Section>) {
        let defaults = Self::default();
        for setting in TABLE {
            if !setting.device_local
                && section.is_none_or(|section| section == setting.section)
                && let Ok(value) = defaults.get(setting.key)
            {
                // A default always fits its own setting.
                let _ = self.set(setting.key, &value);
            }
        }
    }

    /// Every setting as a map from key to value: those of this build, then those it keeps
    /// without knowing them.
    #[must_use]
    pub fn to_values(&self) -> BTreeMap<String, Value> {
        let mut values = self.other.clone();
        for setting in TABLE {
            if let Ok(value) = self.as_stored(setting.key) {
                values.insert(setting.key.to_owned(), value);
            }
        }
        values
    }

    /// The value of the setting `key` as it is stored: the one that does not fit it, when that
    /// is what the store holds, and its value otherwise.
    fn as_stored(&self, key: &str) -> Result<Value, Error> {
        match self.unfit.get(key) {
            Some(value) => Ok(value.clone()),
            None => self.get(key),
        }
    }

    /// A setting of saved data whose stored value does not fit it, if there is one. What the
    /// user chose is then not known, and nothing is deleted by the default shown in its place
    /// (LOC-015, LOC-032).
    #[must_use]
    pub fn unfit_data(&self) -> Option<&'static str> {
        self.unfit.keys().copied().find(|key| data::owns(key))
    }

    /// Whether what the user chose about undo snapshots is known: the settings could be read, and
    /// each of saved data fits. If not, no before-image is kept unasked (JOB-130, JOB-136).
    pub(crate) fn capture_known(&self) -> bool {
        !self.unread && self.unfit_data().is_none()
    }

    /// The settings that the stored record's `values` hold over the defaults. A key this build
    /// does not know is kept, since only this user's own newer build can have stored it; a value
    /// that does not fit its setting leaves the default, so that one setting stored by another
    /// version never makes the others unreadable. Such a value of a setting that protects
    /// something is kept as stored until that setting is changed.
    #[must_use]
    pub fn from_values(values: &BTreeMap<String, Value>) -> Self {
        let mut settings = Self::default();
        for (key, value) in values {
            if let Some(setting) = find(key) {
                if settings.set(key, value).is_err() && setting.weakens.is_some() {
                    settings.unfit.insert(setting.key, value.clone());
                }
            } else {
                settings.other.insert(key.clone(), value.clone());
            }
        }
        settings
    }

    /// How many settings are kept without being known to this build.
    #[must_use]
    pub fn unknown(&self) -> usize {
        self.other.len()
    }
}

/// The stored settings record: one record whose natural key is empty (spec 004, section 2),
/// holding every setting by its stable key.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsRecord {
    /// The values, by key.
    pub values: BTreeMap<String, Value>,
}

/// The `settings` family as the store reads and writes it.
#[derive(Clone, Copy, Debug)]
pub struct SettingsFamily;

impl Family for SettingsFamily {
    const SPEC: FamilySpec = SETTINGS;
    type Record = SettingsRecord;
}

// ---------------------------------------------------------------------------------------------
// The settings file (LOC-040, LOC-045, SEC-061, SEC-065)
// ---------------------------------------------------------------------------------------------

/// The value of the header field `firecraft`.
pub const FILE_KIND: &str = "settings";
/// The format version this build writes, and the newest it reads (LOC-071): version 2, whose
/// connections hold the members version 1 lacks. A file of version 1 is read with their defaults.
pub const FORMAT_VERSION: u64 = 2;
/// The largest settings file read, in bytes (SEC-061).
pub const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;
/// The deepest nesting of a settings file read (SEC-061).
pub const MAX_FILE_DEPTH: usize = 64;

/// The sections of LOC-045, by their name in the file. This build reads and writes `settings`,
/// `connections` and `savedQueries`; the others are named in the summary of an import as skipped.
pub const FILE_SECTIONS: &[&str] = &[
    "settings",
    "connections",
    "savedQueries",
    "savedJobs",
    "bookmarks",
    "workspaces",
    "dashboards",
    "scripts",
    "maskingRules",
    "assistantEndpoints",
];

/// The header fields of the file.
const HEADER: &[&str] = &["firecraft", "formatVersion"];

/// The code of a settings file larger than [`MAX_FILE_BYTES`].
pub const FILE_TOO_LARGE: ErrorCode = error_code!("settings.file.too_large");
/// The code of a settings file nested deeper than [`MAX_FILE_DEPTH`].
pub const FILE_TOO_DEEP: ErrorCode = error_code!("settings.file.too_deep");
/// The code of a file that is not JSON; the facts `line` and `column` locate the problem.
pub const FILE_NOT_JSON: ErrorCode = error_code!("settings.file.not_json");
/// The code of a JSON file that is not a FireCraft settings file: not an object, or a
/// `firecraft` member other than `"settings"`.
pub const FILE_OTHER_KIND: ErrorCode = error_code!("settings.file.other_kind");
/// The code of a settings file whose `formatVersion` is missing or not a version.
pub const FILE_NO_VERSION: ErrorCode = error_code!("settings.file.no_version");
/// The code of a settings file of a newer format; the fact `found` gives its version.
pub const FILE_NEWER: ErrorCode = error_code!("settings.file.newer");
/// The code of a settings file with a `manifest` member, which no reader accepts until UX-340.
pub const FILE_MANIFEST: ErrorCode = error_code!("settings.file.manifest");
/// The code of a section of the file that does not have its shape; the fact `section` names it.
pub const FILE_INVALID_SECTION: ErrorCode = error_code!("settings.file.invalid_section");

/// The settings file of `settings` and `connections`: the header, the `settings` section and the
/// `connections` section, in the order given. Nothing that is never exported is in it: no
/// credential, token or key, no device-local value such as the confirmed location of `gcloud`
/// (LOC-045), none of which is a setting or a member of [`FileConnection`], and no device-local
/// setting.
#[must_use]
pub fn export(settings: &Settings, connections: &[FileConnection]) -> String {
    file_of(Some(settings), Some(connections), None)
}

/// The settings file with the sections that are given and no other. Settings that cannot be read
/// are not given, so that the file does not have the defaults as what the user chose (LOC-015).
#[must_use]
pub(crate) fn file_of(
    settings: Option<&Settings>,
    connections: Option<&[FileConnection]>,
    queries: Option<&[saved_queries::FileQuery]>,
) -> String {
    let mut file = Map::new();
    file.insert(String::from("firecraft"), Value::from(FILE_KIND));
    file.insert(String::from("formatVersion"), Value::from(FORMAT_VERSION));
    if let Some(settings) = settings {
        let values = settings.to_values().into_iter().filter(|(key, _)| {
            // A value that does not fit its setting is one no reader of the file would take.
            find(key).is_none_or(|setting| !setting.device_local)
                && !settings.unfit.contains_key(key.as_str())
        });
        file.insert(String::from("settings"), Value::Object(values.collect()));
    }
    // Neither has a member that could fail to write.
    let list = |list: Result<Value, _>| list.unwrap_or_else(|_| Value::Array(Vec::new()));
    if let Some(connections) = connections {
        let connections = list(serde_json::to_value(connections));
        file.insert(String::from("connections"), connections);
    }
    if let Some(queries) = queries {
        let queries = list(serde_json::to_value(queries));
        file.insert(String::from(saved_queries::SECTION), queries);
    }
    // Sorted here, since another crate of the build may make `serde_json` keep insertion order.
    let mut file = Value::Object(file);
    file.sort_all_objects();
    // Pretty, so that a person can read the file; a map of strings and values always writes.
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// Where the JSON Schema of the settings file is kept, from the repository's root (LOC-045).
pub const FILE_SCHEMA_PATH: &str = "docs/formats/settings-v2.schema.json";

/// The JSON Schema of one setting's value, from its type and the limits [`Settings::set`] checks.
fn value_schema(key: &str) -> Value {
    fn of<T: JsonSchema>() -> Value {
        let mut schema = SchemaGenerator::default()
            .into_root_schema_for::<T>()
            .to_value();
        if let Value::Object(object) = &mut schema {
            // The file's own schema names the draft; a setting's needs no title of its type.
            object.remove("$schema");
            object.remove("title");
        }
        schema
    }
    let integer = |minimum: u16, maximum: u16| serde_json::json!({ "type": "integer", "minimum": minimum, "maximum": maximum });
    match key {
        "appearance.theme" => of::<Theme>(),
        "appearance.density" => of::<Density>(),
        "appearance.scale_percent" => integer(*SCALE_PERCENT.start(), *SCALE_PERCENT.end()),
        "appearance.motion" => of::<Motion>(),
        "appearance.time_zone" => of::<TimeZone>(),
        "appearance.clock" => of::<ClockFormat>(),
        "appearance.record_preview" => {
            let mut schema = of::<RecordPreview>();
            // The limits of `RecordPreview::fits`, in each of its forms that has any.
            let forms = schema.get_mut("oneOf").and_then(Value::as_array_mut);
            for form in forms.into_iter().flatten() {
                if let Some(Value::Object(fields)) = form.pointer_mut("/properties/fields") {
                    fields.insert(String::from("minItems"), Value::from(1));
                    fields.insert(String::from("maxItems"), Value::from(MAX_PREVIEW_FIELDS));
                    if let Some(Value::Object(path)) = fields.get_mut("items") {
                        path.insert(String::from("maxLength"), Value::from(MAX_PREVIEW_CHARS));
                    }
                }
                if let Some(Value::Object(text)) = form.pointer_mut("/properties/template") {
                    text.insert(String::from("minLength"), Value::from(1));
                    text.insert(String::from("maxLength"), Value::from(MAX_PREVIEW_CHARS));
                }
            }
            schema
        }
        "behavior.emulator_hub_port" | "behavior.emulator_ui_port" => integer(1, u16::MAX),
        "interface.switcher_grouping" => of::<SwitcherGrouping>(),
        "interface.toast_position" => of::<ToastPosition>(),
        "interface.toast_seconds" => integer(
            u16::from(*TOAST_SECONDS.start()),
            u16::from(*TOAST_SECONDS.end()),
        ),
        "network.retry_attempts" => {
            integer(u16::from(RetryAttempts::MIN), u16::from(RetryAttempts::MAX))
        }
        "behavior.firestore_page_size" => serde_json::json!({
            "type": "integer",
            "minimum": crate::firestore::PAGE_SIZES.start(),
            "maximum": crate::firestore::PAGE_SIZES.end(),
        }),
        "behavior.expand_all_requests" => serde_json::json!({
            "type": "integer",
            "minimum": crate::firestore::EXPAND_ALL_REQUESTS.start(),
            "maximum": crate::firestore::EXPAND_ALL_REQUESTS.end(),
        }),
        "safety.large_read_items" => serde_json::json!({
            "type": "integer",
            "minimum": crate::firestore::queries::LARGE_READ_ITEMS.start(),
            "maximum": crate::firestore::queries::LARGE_READ_ITEMS.end(),
        }),
        "safety.production_confirm_items" => serde_json::json!({
            "type": "integer",
            "minimum": crate::safety::PRODUCTION_CONFIRM_ITEMS.start(),
            "maximum": crate::safety::PRODUCTION_CONFIRM_ITEMS.end(),
        }),
        _ if data::owns(key) => data::value_schema(key),
        _ if display::key(key).is_some() => display::value_schema(key),
        // `behavior.find_emulators_at_start`, and the device-local flag no file holds.
        _ => serde_json::json!({ "type": "boolean" }),
    }
}

/// The JSON Schema of the settings file this build writes and reads (LOC-045), generated from
/// [`TABLE`] and the types of the settings, and kept at [`FILE_SCHEMA_PATH`], where a test holds
/// it equal to what this function gives.
///
/// It states the header, a file without a `manifest` member (until UX-340), the `settings`
/// section with every setting a file may hold (device-local settings are never written to a
/// file), and the `connections` and `savedQueries` sections, whose items take no member they do
/// not declare. A setting this build does not know may be in the section, and a section this build
/// does not read may be in the file: a reader skips both and says so (LOC-045, SEC-065).
#[must_use]
pub fn file_schema() -> Value {
    let mut settings = Map::new();
    for setting in TABLE.iter().filter(|setting| !setting.device_local) {
        settings.insert(setting.key.to_owned(), value_schema(setting.key));
    }
    let mut sections = Map::new();
    sections.insert(
        String::from("firecraft"),
        serde_json::json!({ "const": FILE_KIND }),
    );
    sections.insert(
        String::from("formatVersion"),
        serde_json::json!({ "const": FORMAT_VERSION }),
    );
    sections.insert(String::from("connections"), connections_schema());
    sections.insert(
        String::from(saved_queries::SECTION),
        saved_queries::schema(),
    );
    sections.insert(
        String::from("settings"),
        serde_json::json!({
            "description": "The settings, each by its stable key. A key this build does not know \
                            is skipped on import.",
            "type": "object",
            "properties": settings,
            "additionalProperties": true,
        }),
    );
    let mut schema = serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "FireCraft settings file, format version 2",
        "description": "A file of FireCraft's settings (LOC-040, LOC-045, LOC-071). Generated \
                        from the code; a test fails when this file differs from what the code \
                        generates.",
        "type": "object",
        "required": HEADER,
        "properties": sections,
        "not": { "required": ["manifest"] },
        "additionalProperties": true,
    });
    // The same text whether or not the build makes `serde_json` keep insertion order.
    schema.sort_all_objects();
    schema
}

/// The JSON Schema of the `connections` section: a list of [`FileConnection`], generated from
/// the type with every part written in place, so that the file's schema needs no definitions of
/// its own.
fn connections_schema() -> Value {
    let mut generator = schemars::generate::SchemaSettings::draft2020_12()
        .with(|settings| settings.inline_subschemas = true)
        .into_generator();
    let mut schema = generator.root_schema_for::<FileConnection>().to_value();
    if let Value::Object(object) = &mut schema {
        object.remove("$schema");
        object.remove("title");
    }
    serde_json::json!({
        "description": format!(
            "The saved connections, in the user's order, without credentials. At most \
             {MAX_FILE_CONNECTIONS}."
        ),
        "type": "array",
        "maxItems": MAX_FILE_CONNECTIONS,
        "items": schema,
    })
}

/// What a settings file holds, once read.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsFile {
    /// The `settings` section, if the file has one.
    pub settings: Option<BTreeMap<String, Value>>,
    /// The `connections` section, if the file has one: each connection checked, none twice.
    pub connections: Option<Vec<FileConnection>>,
    /// The `savedQueries` section, if the file has one: each query checked, none twice.
    pub(crate) queries: Option<Vec<saved_queries::ReadQuery>>,
    /// The sections of LOC-045 that the file holds and this build does not read.
    pub skipped: Vec<&'static str>,
    /// How many members the file holds that are neither a header field nor a section of
    /// LOC-045. They are skipped and counted, never quoted.
    pub unknown_sections: usize,
}

/// Reads a settings file of version 1 or 2 (LOC-045, LOC-071, SEC-061): a connection of a file
/// of version 1 takes the defaults of the members version 2 adds. Nothing of the file's content is quoted in an
/// error (SEC-128).
///
/// # Errors
///
/// [`FILE_TOO_LARGE`], [`FILE_NOT_JSON`] (also for an object that names a member twice),
/// [`FILE_TOO_DEEP`], [`FILE_OTHER_KIND`], [`FILE_NO_VERSION`], [`FILE_NEWER`],
/// [`FILE_MANIFEST`], [`FILE_INVALID_SECTION`] (also for a connection or a saved query
/// that fails its checks, located as [`transfer::read_section`] says); all `InvalidInput` except `FILE_NEWER`, which is
/// `Unsupported`.
pub fn read_file(contents: &str) -> Result<SettingsFile, Error> {
    let (members, version) = read_members(contents)?;
    let mut read = SettingsFile {
        settings: None,
        connections: None,
        queries: None,
        skipped: Vec::new(),
        unknown_sections: 0,
    };
    for (name, value) in &members {
        if HEADER.contains(&name.as_str()) {
            continue;
        }
        match FILE_SECTIONS
            .iter()
            .find(|section| **section == name.as_str())
        {
            Some(&"settings") => {
                let Value::Object(values) = value else {
                    return Err(Error::new(Category::InvalidInput, FILE_INVALID_SECTION)
                        .with_fact(text!("section"), text!("settings")));
                };
                read.settings = Some(values.clone().into_iter().collect());
            }
            Some(&"connections") => {
                read.connections = Some(transfer::read_section(value, version)?);
            }
            Some(&saved_queries::SECTION) => {
                read.queries = Some(saved_queries::read_section(value)?);
            }
            Some(section) => read.skipped.push(section),
            None => read.unknown_sections = read.unknown_sections.saturating_add(1),
        }
    }
    Ok(read)
}

/// The members of a settings file whose header says a version that this build reads, and that
/// version.
fn read_members(contents: &str) -> Result<(Map<String, Value>, u64), Error> {
    if contents.len() > MAX_FILE_BYTES {
        return Err(Error::new(Category::InvalidInput, FILE_TOO_LARGE)
            .with_fact(text!("limit"), MAX_FILE_BYTES));
    }
    let file = params::parse_json(contents).map_err(|error| {
        let mut refusal = Error::new(Category::InvalidInput, FILE_NOT_JSON);
        for fact in error.facts() {
            if fact.name.as_str() == "line" || fact.name.as_str() == "column" {
                refusal = refusal.with_fact(fact.name, fact.value.clone());
            }
        }
        refusal
    })?;
    if depth(&file) > MAX_FILE_DEPTH {
        return Err(Error::new(Category::InvalidInput, FILE_TOO_DEEP)
            .with_fact(text!("limit"), MAX_FILE_DEPTH));
    }
    let Value::Object(members) = file else {
        return Err(Error::new(Category::InvalidInput, FILE_OTHER_KIND));
    };
    if members.get("firecraft").and_then(Value::as_str) != Some(FILE_KIND) {
        return Err(Error::new(Category::InvalidInput, FILE_OTHER_KIND));
    }
    let version = members
        .get("formatVersion")
        .and_then(Value::as_u64)
        .filter(|version| *version >= 1)
        .ok_or_else(|| Error::new(Category::InvalidInput, FILE_NO_VERSION))?;
    if version > FORMAT_VERSION {
        return Err(Error::new(Category::Unsupported, FILE_NEWER)
            .with_fact(text!("found"), version)
            .with_fact(text!("newest"), FORMAT_VERSION));
    }
    if members.contains_key("manifest") {
        return Err(Error::new(Category::InvalidInput, FILE_MANIFEST));
    }
    Ok((members, version))
}

/// What a settings file holds of the saved queries, once read.
pub(crate) struct QueriesFile {
    /// The `savedQueries` section, if the file has one: each query checked, none twice.
    pub(crate) queries: Option<Vec<saved_queries::ReadQuery>>,
    /// The other sections of LOC-045 that the file holds.
    pub(crate) skipped: Vec<&'static str>,
    /// How many members of the file this build does not know.
    pub(crate) unknown_sections: usize,
}

/// Reads the saved queries of a settings file (FS-058): the header and the bounds are those of
/// [`read_file`], and the other sections are named and not read.
///
/// # Errors
///
/// As [`read_file`], and [`FILE_INVALID_SECTION`] for a saved query that fails its checks.
pub(crate) fn read_saved_queries(contents: &str) -> Result<QueriesFile, Error> {
    let (members, _) = read_members(contents)?;
    let mut read = QueriesFile {
        queries: None,
        skipped: Vec::new(),
        unknown_sections: 0,
    };
    for (name, value) in &members {
        if name == saved_queries::SECTION {
            read.queries = Some(saved_queries::read_section(value)?);
        } else if let Some(section) = FILE_SECTIONS.iter().find(|it| **it == name.as_str()) {
            read.skipped.push(section);
        } else if !HEADER.contains(&name.as_str()) {
            read.unknown_sections = read.unknown_sections.saturating_add(1);
        }
    }
    Ok(read)
}

/// How deeply `value` nests: a scalar is 0, `[]` and `{}` are 1. Walked without recursion.
fn depth(value: &Value) -> usize {
    let mut deepest = 0;
    let mut pending = vec![(value, 1_usize)];
    while let Some((value, level)) = pending.pop() {
        match value {
            Value::Array(items) => {
                deepest = deepest.max(level);
                pending.extend(items.iter().map(|item| (item, level.saturating_add(1))));
            }
            Value::Object(members) => {
                deepest = deepest.max(level);
                pending.extend(
                    members
                        .values()
                        .map(|member| (member, level.saturating_add(1))),
                );
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    deepest
}

/// One setting an import would change.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SettingChange {
    /// The setting's key.
    pub key: &'static str,
    /// Its value now.
    pub from: Value,
    /// Its value after the import.
    pub to: Value,
    /// Whether the change makes FireCraft less safe or less private (SEC-065), so that it is
    /// applied only when confirmed on its own.
    pub weakens: bool,
}

/// What importing a settings section would change.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The settings after the import.
    pub after: Settings,
    /// The settings of this build that change, in the order of [`TABLE`].
    pub changes: Vec<SettingChange>,
    /// How many settings the section holds that this build does not know: they are left out.
    pub unknown: usize,
}

/// What importing `incoming` over `current` would do, with `table` saying which changes weaken
/// a protection: imported settings replace the current values; settings the file does not name
/// keep theirs (LOC-045). A setting `table` does not know is counted and left out: it never
/// reaches the store unconfirmed (SEC-065). A device-local setting is left out without being
/// counted: no export writes it, and another device's value says nothing about this one. The
/// settings `current` keeps without knowing them stay as they are.
///
/// # Errors
///
/// [`INVALID_VALUE`] when a setting of this build has a value that does not fit it: the file
/// is refused, with the setting named, and nothing is imported; also when the settings after
/// the import would break the rule joining `undo.capture_mib` to `store.size_limit_mib`
/// (LOC-044).
pub fn plan(
    current: &Settings,
    incoming: &BTreeMap<String, Value>,
    table: &[Setting],
) -> Result<Plan, Error> {
    let mut after = current.clone();
    let mut unknown = 0_usize;
    for (key, value) in incoming {
        match table.iter().find(|setting| setting.key == key.as_str()) {
            Some(setting) if setting.device_local => {}
            Some(setting) => {
                after.set_one(setting.key, value)?;
                after.unfit.remove(setting.key);
            }
            None => unknown = unknown.saturating_add(1),
        }
    }
    // Checked once every setting is set, so that a file may change both (LOC-044).
    after.data.together("")?;
    Ok(Plan {
        changes: changes_between(current, &after, table),
        after,
        unknown,
    })
}

/// The settings that differ between `current` and `after`, in the order of `table`, which says
/// of each change whether it weakens a protection (SEC-065, SEC-131). A setting whose stored
/// value does not fit it changes when it is given one that does, its default included, and
/// that change counts as weakening: how much was protected is not known.
#[must_use]
pub fn changes_between(
    current: &Settings,
    after: &Settings,
    table: &[Setting],
) -> Vec<SettingChange> {
    let mut changes = Vec::new();
    for setting in table {
        let (Ok(from), Ok(to)) = (current.as_stored(setting.key), after.as_stored(setting.key))
        else {
            continue;
        };
        if from != to {
            let weakens = setting.weakens.is_some_and(|weakens| {
                current.unfit.contains_key(setting.key) || weakens(&from, &to)
            });
            changes.push(SettingChange {
                key: setting.key,
                from,
                to,
                weakens,
            });
        }
    }
    changes
}

/// How many of `changes` weaken a protection without their key being among `confirmed`: an
/// import applies only when there is none (SEC-065).
#[must_use]
pub fn unconfirmed(changes: &[SettingChange], confirmed: &[String]) -> usize {
    changes
        .iter()
        .filter(|change| change.weakens && !confirmed.iter().any(|key| key == change.key))
        .count()
}

#[cfg(test)]
mod tests;
