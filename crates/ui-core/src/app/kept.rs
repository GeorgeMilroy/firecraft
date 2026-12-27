//! The settings kept through the engine (LOC-046): read with `settings.get` when the store
//! opens and whenever the engine says they changed, written with `settings.set`, one setting at
//! a time, as the interface caller.
//!
//! Nothing here waits (ARC-040). A change is shown at once and sent; when the engine refuses
//! it, the setting goes back to what is saved and its row says why. While the store is not open
//! for writing, the settings last for the session and nothing is sent. Only the settings the
//! user changed are sent, so a setting this build does not know is the engine's to keep.
//!
//! A change that the engine wants confirmed (SEC-131) goes back to what is saved too, and waits
//! for the user's answer ([`EngineStore::asked`]): it is sent again, with the texts the engine
//! asked for, only once the user confirmed it. The question is asked about what is saved: when that
//! changes while it waits, it is asked anew, and dropped once it weakens nothing any more.

use firecraft_engine::commands::settings::{Get, GetParams, Set, SetParams, SettingsOutput};
use firecraft_engine::settings::{Settings, TABLE};
use firecraft_engine::{Changes, Given, Invocation, Invoker, StoreState};
use firecraft_model::Error;
use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::confirming::{Question, Statement};
use super::following::ended;
use super::preferences::{PreferenceStore, Preferences};
use super::settings::Setting;
use crate::data_views::previews::RecordPreview;
use crate::wire;

/// A `settings.set` on its way.
struct Write {
    key: &'static str,
    /// What was sent, to send again once the user confirmed it.
    params: SetParams,
    invocation: Invocation<firecraft_engine::commands::settings::SettingValue>,
}

/// The settings as the engine keeps them, and as the screens show them meanwhile.
pub struct EngineStore {
    engine: Invoker,
    state: StoreState,
    /// What the screens show: the saved settings, with the changes not yet answered, or the
    /// session's settings while the store is not open.
    shown: Preferences,
    /// The settings the engine last said it keeps.
    kept: Option<Settings>,
    /// `kept` with every change sent and not yet answered.
    sent: Option<Settings>,
    reading: Option<Invocation<SettingsOutput>>,
    /// The settings must be read again once the changes on their way are answered.
    read_again: bool,
    writing: Vec<Write>,
    /// Why the last change of a setting was not kept, by setting.
    refusals: BTreeMap<&'static str, Error>,
    /// The changes the engine wants confirmed, which the user is asked about.
    asking: Vec<Asking>,
    /// What the dialog that asks about them last drew.
    question: Question,
    /// The stored settings could not be read (LOC-015): the defaults are shown.
    unreadable: bool,
}

/// A change of a setting that waits for the user's answer.
struct Asking {
    key: &'static str,
    params: SetParams,
    statement: Statement,
}

impl EngineStore {
    /// The settings of `engine`, read at once unless the program has no store or it cannot be
    /// opened. Until the answer comes, the defaults are shown.
    pub fn new(engine: Invoker) -> Self {
        let state = engine.engine().store_state();
        let mut store = Self {
            engine,
            state,
            shown: Preferences::default(),
            kept: None,
            sent: None,
            reading: None,
            read_again: false,
            writing: Vec::new(),
            refusals: BTreeMap::new(),
            asking: Vec::new(),
            question: Question::default(),
            unreadable: false,
        };
        if readable(&store.state) {
            store.read();
        }
        store
    }

    /// The store's state as last followed.
    pub const fn state(&self) -> &StoreState {
        &self.state
    }

    /// Whether a change is sent to the engine: only while the store is open for writing.
    pub const fn keeps(&self) -> bool {
        matches!(self.state, StoreState::Ready { .. })
    }

    /// Whether the settings shown are the ones the engine keeps, or the session's while the
    /// store is not open: `false` only while the saved settings are still being read, when the
    /// defaults shown may not be the user's.
    pub const fn settled(&self) -> bool {
        self.kept.is_some() || !readable(&self.state)
    }

    /// Whether the user turned off that earlier versions are kept, so that no change can be
    /// undone (JOB-136). False where that is not known: the engine says it then.
    #[must_use]
    pub fn keeps_no_versions(&self) -> bool {
        self.kept
            .as_ref()
            .is_some_and(|settings| !settings.data.capture())
    }

    /// Whether the change that waits for the user's answer turns that off, or is among them.
    #[must_use]
    pub fn asks_to_keep_none(&self) -> bool {
        let capture = key_of(Setting::Capture);
        self.asking.iter().any(|asking| {
            capture == Some(asking.key) && asking.params.value.as_bool() == Some(false)
        })
    }

    /// Whether a change of `setting` is on its way to the engine.
    #[must_use]
    pub fn is_changing(&self, setting: Setting) -> bool {
        let key = key_of(setting);
        self.writing.iter().any(|write| key == Some(write.key))
    }

    /// Whether the stored settings could not be read, so that the defaults are shown.
    pub const fn unreadable(&self) -> bool {
        self.unreadable
    }

    /// What is shown: what is saved, with the changes on their way, or the session's settings.
    #[must_use]
    pub const fn shown(&self) -> &Preferences {
        &self.shown
    }

    /// Why the last change of `setting` was refused, if it was.
    pub fn refusal(&self, setting: Setting) -> Option<&Error> {
        key_of(setting).and_then(|key| self.refusals.get(key))
    }

    /// What the engine wants confirmed before it changes the settings, if anything (SEC-131):
    /// every such change, in the order of the keys.
    pub fn asked(&self) -> Option<Statement> {
        let mut asking: Vec<&Asking> = self.asking.iter().collect();
        asking.sort_unstable_by_key(|asking| asking.key);
        Statement::joined(asking.into_iter().map(|asking| asking.statement.clone()))
    }

    /// The dialog drew `statement`, and `pressed` says whether its confirmation was pressed: each
    /// change is then sent again, with the texts the engine asked for, unless the press was on
    /// other changes than those now asked about.
    pub fn asked_with(&mut self, statement: &Statement, pressed: bool) {
        if !self.question.confirms(statement.stated(), pressed) {
            return;
        }
        self.question.close();
        for asking in std::mem::take(&mut self.asking) {
            self.send(asking.key, asking.params, asking.statement.into_given());
        }
    }

    /// Asks about what is saved now: the old values of what waits for an answer are those, and
    /// a change that would weaken nothing any more is not asked about. The engine is asked again
    /// what another change than the one that was shown deletes; as that is stated without its
    /// confirmation, nothing is changed by asking.
    fn ask_anew(&mut self) {
        let Some(kept) = self.kept.clone() else {
            return;
        };
        for asking in std::mem::take(&mut self.asking) {
            let mut after = kept.clone();
            if after.set(&asking.params.key, &asking.params.value).is_err() {
                continue;
            }
            let now = Statement::of_settings(&kept, &after);
            if now.is_empty() {
                continue;
            }
            if now.stated() == asking.statement.stated() {
                self.asking.push(asking);
            } else {
                let unconfirmed = Given::of(Vec::new(), now.stated());
                self.send(asking.key, asking.params, unconfirmed);
            }
        }
    }

    /// The user declined: nothing is sent, and the saved values stay.
    pub fn cancel_asked(&mut self) {
        self.question.close();
        self.asking.clear();
    }

    /// The changes that weaken a protection which resetting `sections`, or every setting, would
    /// make to the saved settings, as the engine judges them (SEC-131). Nothing while the
    /// settings are not the engine's to keep.
    pub fn reset_statement(
        &self,
        sections: Option<&[firecraft_engine::settings::Section]>,
    ) -> Statement {
        let Some(kept) = self.kept.as_ref().filter(|_| self.keeps()) else {
            return Statement::default();
        };
        let mut after = kept.clone();
        match sections {
            None => after.reset(None),
            Some(sections) => {
                for section in sections {
                    after.reset(Some(*section));
                }
            }
        }
        Statement::of_settings(kept, &after)
    }

    /// The settings the engine last said it keeps.
    #[must_use]
    pub const fn kept(&self) -> Option<&Settings> {
        self.kept.as_ref()
    }

    /// Sends the change `params` of the setting `key`, confirmed with `given`.
    pub fn send(&mut self, key: &'static str, params: SetParams, given: Given) {
        let _ = self.refusals.remove(key);
        // A newer change of the same setting takes the place of one that waits for an answer.
        self.asking.retain(|asking| asking.key != key);
        let invocation = self.engine.call_confirming::<Set>(params.clone(), given);
        self.writing.push(Write {
            key,
            params,
            invocation,
        });
    }

    fn read(&mut self) {
        self.reading = Some(self.engine.call::<Get>(GetParams::default()));
        self.read_again = false;
    }

    /// Takes in what the engine reports for this frame: the store's `state` and what changed.
    /// Returns the preferences to show when what the engine said changed them.
    pub fn follow(&mut self, state: &StoreState, changes: &Changes) -> Option<Preferences> {
        let opened = state.is_open() && !self.state.is_open();
        if *state != self.state {
            self.state = state.clone();
            if !state.is_open() && !readable(state) {
                // Nothing saved can be read: the session's settings stay as they are.
                self.kept = None;
                self.sent = None;
                self.asking.clear();
            }
        }
        if opened || changes.settings || changes.erased {
            self.read_again = true;
        }
        let mut shown = self.poll_writes();
        if self.read_again
            && self.reading.is_none()
            && self.writing.is_empty()
            && readable(&self.state)
        {
            self.read();
        }
        if let Some(read) = self.poll_read() {
            shown = Some(read);
        }
        shown
    }

    fn poll_writes(&mut self) -> Option<Preferences> {
        let mut changed = false;
        let mut index = 0;
        while let Some(write) = self.writing.get_mut(index) {
            match ended(&mut write.invocation) {
                None => index = index.saturating_add(1),
                Some(result) => {
                    let Write { key, params, .. } = self.writing.remove(index);
                    match result {
                        Ok(value) => {
                            if let Some(kept) = &mut self.kept {
                                let _ = kept.set(key, &value.value);
                            }
                        }
                        Err(error) => {
                            // Back to what is saved, and the row says why.
                            self.sent = self.kept.clone();
                            if let Some(sent) = &mut self.sent {
                                for write in &self.writing {
                                    let _ = sent.set(write.key, &write.params.value);
                                }
                            }
                            match self.asks(&error, &params) {
                                Some(statement) => self.asking.push(Asking {
                                    key,
                                    params,
                                    statement,
                                }),
                                None => {
                                    let _ = self.refusals.insert(key, error);
                                }
                            }
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed && let Some(sent) = &self.sent {
            self.shown = Preferences::from_settings(sent);
            return Some(self.shown.clone());
        }
        None
    }

    /// What the engine's refusal `error` of the change `params` asks the user to confirm, if
    /// that is why it was refused.
    fn asks(&self, error: &Error, params: &SetParams) -> Option<Statement> {
        let kept = self.kept.as_ref()?;
        let mut after = kept.clone();
        after.set(&params.key, &params.value).ok()?;
        Statement::of_refused_settings(error, kept, &after)
    }

    fn poll_read(&mut self) -> Option<Preferences> {
        let reading = self.reading.as_mut()?;
        let result = ended(reading)?;
        self.reading = None;
        let Ok(output) = result else {
            // The store is not open: its state says why, and the session's settings stay.
            return None;
        };
        if !self.writing.is_empty() {
            // A change answered after this was read would be lost: read once more after.
            self.read_again = true;
            return None;
        }
        let values = output
            .settings
            .iter()
            .map(|setting| (setting.key.to_owned(), setting.value.clone()))
            .collect();
        let kept = Settings::from_values(&values);
        self.unreadable = output.unreadable;
        self.shown = Preferences::from_settings(&kept);
        self.sent = Some(kept.clone());
        self.kept = Some(kept);
        self.ask_anew();
        Some(self.shown.clone())
    }
}

impl PreferenceStore for EngineStore {
    fn load(&self) -> Preferences {
        self.shown.clone()
    }

    fn save(&mut self, preferences: &Preferences) {
        self.shown = preferences.clone();
        if !self.keeps() {
            return;
        }
        let Some(sent) = &self.sent else {
            return;
        };
        let wanted = preferences.to_settings(sent);
        let mut changed = Vec::new();
        for setting in TABLE {
            let (Ok(before), Ok(after)) = (sent.get(setting.key), wanted.get(setting.key)) else {
                continue;
            };
            if before == after {
                continue;
            }
            changed.push((
                setting.key,
                SetParams {
                    key: setting.key.to_owned(),
                    value: after,
                },
            ));
        }
        self.sent = Some(wanted);
        for (key, params) in changed {
            self.send(key, params, Given::default());
        }
    }
}

/// Whether the settings can be read in `state`: opening the store, or already open.
const fn readable(state: &StoreState) -> bool {
    matches!(
        state,
        StoreState::Closed
            | StoreState::Opening
            | StoreState::Ready { .. }
            | StoreState::ReadOnly { .. }
    )
}

/// The engine's key of `setting`: the one key whose value changes when only that setting does.
/// The interface names no key itself, so a key the engine renames cannot drift from it. Each is
/// found once, since the screen asks for the keys of all it shows whenever it is drawn.
pub fn key_of(setting: Setting) -> Option<&'static str> {
    static KEYS: OnceLock<BTreeMap<Setting, &'static str>> = OnceLock::new();
    let keys = KEYS.get_or_init(|| {
        let known = |setting| Some((setting, find_key(setting)?));
        Setting::ALL.into_iter().filter_map(known).collect()
    });
    keys.get(&setting).copied()
}

fn find_key(setting: Setting) -> Option<&'static str> {
    let base = Preferences::default();
    let mut changed = base.clone();
    match setting {
        Setting::Theme => changed.theme = crate::appearance::ThemeChoice::Dark,
        Setting::Density => changed.density = crate::appearance::Density::Compact,
        Setting::Scale => changed.scale = crate::tokens::scale::MAX,
        Setting::Motion => changed.motion = super::preferences::MotionChoice::Full,
        Setting::TimeZone => {
            changed.time_zone = firecraft_engine::settings::TimeZone::Utc;
        }
        Setting::Clock => {
            changed.clock = firecraft_engine::settings::ClockFormat::TwentyFourHour;
        }
        Setting::RecordPreview => changed.record_preview = RecordPreview::Whole.into(),
        Setting::FindEmulators
        | Setting::Capture
        | Setting::SuccessToasts
        | Setting::CostMeter
        | Setting::GridLines
        | Setting::FixedColumnWidth
        | Setting::InlinePreviews
        | Setting::NumberGrouping
        | Setting::StringQuotes => {
            setting.turn(&mut changed, !setting.is_on(&base).unwrap_or_default());
        }
        Setting::HubPort => changed.emulator_hub_port = base.emulator_hub_port.saturating_sub(1),
        Setting::UiPort => changed.emulator_ui_port = base.emulator_ui_port.saturating_sub(1),
        Setting::SwitcherGrouping => {
            changed.switcher_grouping = firecraft_engine::settings::SwitcherGrouping::Credential;
        }
        Setting::ToastPosition => {
            changed.toast_position = firecraft_engine::settings::ToastPosition::TopLeft;
        }
        Setting::DataFont
        | Setting::DataTextSize
        | Setting::TimestampFormat
        | Setting::FractionDigits
        | Setting::GeopointFormat
        | Setting::DigitGrouping => {
            let first = setting.chosen(&base) == Some(0);
            setting.choose(&mut changed, usize::from(first));
        }
        Setting::TimestampPattern | Setting::EmptyStringLabel | Setting::IdLength => {
            // A text that each of them takes and none has by default.
            let _ = setting.set_text(&mut changed, wire!("9"));
        }
        Setting::ColumnWidth
        | Setting::PageSize
        | Setting::ExpandRequests
        | Setting::ToastSeconds
        | Setting::RetryAttempts
        | Setting::LargeRead
        | Setting::ProductionConfirm
        | Setting::QueryHistoryDays
        | Setting::QueryHistoryItems
        | Setting::KnownNamesDays
        | Setting::UsageHistoryDays
        | Setting::ActivityDays
        | Setting::ActivityMib
        | Setting::CaptureItems
        | Setting::CaptureMib
        | Setting::SizeLimit => {
            let before = setting.number(&base).unwrap_or_default();
            setting.set_number(&mut changed, before.saturating_sub(1));
        }
    }
    let defaults = Settings::default();
    let (before, after) = (base.to_settings(&defaults), changed.to_settings(&defaults));
    TABLE
        .iter()
        .find(|row| before.get(row.key).ok() != after.get(row.key).ok())
        .map(|row| row.key)
}

/// The setting whose engine key is `key`, if the interface shows it.
pub fn setting_of(key: &str) -> Option<Setting> {
    Setting::ALL
        .into_iter()
        .find(|setting| key_of(*setting) == Some(key))
}
