//! The settings kept through the engine (LOC-046): read with `settings.get` when the store
//! opens and whenever the engine says they changed, written with `settings.set`, one setting at
//! a time, as the interface caller.
//!
//! Nothing here waits (ARC-040). A change is shown at once and sent; when the engine refuses
//! it, the setting goes back to what is saved and its row says why. While the store is not open
//! for writing, the settings last for the session and nothing is sent. Only the settings the
//! user changed are sent, so a setting this build does not know is the engine's to keep.

use firecraft_engine::commands::settings::{Get, GetParams, Set, SetParams, SettingsOutput};
use firecraft_engine::settings::{Settings, TABLE};
use firecraft_engine::{CANCELLED, Changes, Event, Invocation, Invoker, StoreState};
use firecraft_model::{Category, Error};
use std::collections::BTreeMap;

use super::preferences::{PreferenceStore, Preferences};
use super::settings::Setting;

/// A `settings.set` on its way.
struct Write {
    key: &'static str,
    invocation: Invocation<firecraft_engine::commands::settings::SettingValue>,
}

/// The settings as the engine keeps them, and as the screens show them meanwhile.
pub(crate) struct EngineStore {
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
    /// The stored settings could not be read (LOC-015): the defaults are shown.
    unreadable: bool,
}

impl EngineStore {
    /// The settings of `engine`, read at once unless the program has no store or it cannot be
    /// opened. Until the answer comes, the defaults are shown.
    pub(crate) fn new(engine: Invoker) -> Self {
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
            unreadable: false,
        };
        if readable(&store.state) {
            store.read();
        }
        store
    }

    /// The store's state as last followed.
    pub(crate) const fn state(&self) -> &StoreState {
        &self.state
    }

    /// Whether a change is sent to the engine: only while the store is open for writing.
    pub(crate) const fn keeps(&self) -> bool {
        matches!(self.state, StoreState::Ready { .. })
    }

    /// Whether the settings shown are the ones the engine keeps, or the session's while the
    /// store is not open: `false` only while the saved settings are still being read, when the
    /// defaults shown may not be the user's.
    pub(crate) const fn settled(&self) -> bool {
        self.kept.is_some() || !readable(&self.state)
    }

    /// Whether the stored settings could not be read, so that the defaults are shown.
    pub(crate) const fn unreadable(&self) -> bool {
        self.unreadable
    }

    /// Why the last change of `setting` was refused, if it was.
    pub(crate) fn refusal(&self, setting: Setting) -> Option<&Error> {
        key_of(setting).and_then(|key| self.refusals.get(key))
    }

    fn read(&mut self) {
        self.reading = Some(self.engine.call::<Get>(GetParams::default()));
        self.read_again = false;
    }

    /// Takes in what the engine reports for this frame: the store's `state` and what changed.
    /// Returns the preferences to show when what the engine said changed them.
    pub(crate) fn follow(&mut self, state: &StoreState, changes: &Changes) -> Option<Preferences> {
        let opened = state.is_open() && !self.state.is_open();
        if *state != self.state {
            self.state = state.clone();
            if !state.is_open() && !readable(state) {
                // Nothing saved can be read: the session's settings stay as they are.
                self.kept = None;
                self.sent = None;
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
                    let key = write.key;
                    let _ = self.writing.remove(index);
                    match result {
                        Ok(value) => {
                            if let Some(kept) = &mut self.kept {
                                let _ = kept.set(key, &value.value);
                            }
                        }
                        Err(error) => {
                            // Back to what is saved, and the row says why.
                            if let (Some(sent), Some(kept)) = (&mut self.sent, &self.kept)
                                && let Ok(value) = kept.get(key)
                            {
                                let _ = sent.set(key, &value);
                            }
                            let _ = self.refusals.insert(key, error);
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed && let Some(sent) = &self.sent {
            self.shown = Preferences::from_settings(sent);
            return Some(self.shown);
        }
        None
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
        Some(self.shown)
    }
}

impl PreferenceStore for EngineStore {
    fn load(&self) -> Preferences {
        self.shown
    }

    fn save(&mut self, preferences: &Preferences) {
        self.shown = *preferences;
        if !self.keeps() {
            return;
        }
        let Some(sent) = &self.sent else {
            return;
        };
        let wanted = preferences.to_settings(sent);
        for setting in TABLE {
            let (Ok(before), Ok(after)) = (sent.get(setting.key), wanted.get(setting.key)) else {
                continue;
            };
            if before == after {
                continue;
            }
            let _ = self.refusals.remove(setting.key);
            let invocation = self.engine.call::<Set>(SetParams {
                key: setting.key.to_owned(),
                value: after,
            });
            self.writing.push(Write {
                key: setting.key,
                invocation,
            });
        }
        self.sent = Some(wanted);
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

/// The end of `invocation`, if it has ended, without waiting.
pub(crate) fn ended<T>(invocation: &mut Invocation<T>) -> Option<Result<T, Error>> {
    while let Some(event) = invocation.try_next() {
        match event {
            Event::Finished(value) => return Some(Ok(value)),
            Event::Failed(error) => return Some(Err(error)),
            Event::Cancelled => return Some(Err(Error::new(Category::Cancelled, CANCELLED))),
            Event::Started | Event::Progress(_) | Event::PartialResult(_) => {}
        }
    }
    None
}

/// The engine's key of `setting`: the one key whose value changes when only that setting does.
/// The interface names no key itself, so a key the engine renames cannot drift from it.
pub(crate) fn key_of(setting: Setting) -> Option<&'static str> {
    let base = Preferences::default();
    let mut changed = base;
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
        Setting::FindEmulators => changed.find_emulators_at_start = !base.find_emulators_at_start,
        Setting::HubPort => changed.emulator_hub_port = base.emulator_hub_port.saturating_sub(1),
        Setting::UiPort => changed.emulator_ui_port = base.emulator_ui_port.saturating_sub(1),
    }
    let defaults = Settings::default();
    let (before, after) = (base.to_settings(&defaults), changed.to_settings(&defaults));
    TABLE
        .iter()
        .find(|row| before.get(row.key).ok() != after.get(row.key).ok())
        .map(|row| row.key)
}

/// The setting whose engine key is `key`, if the interface shows it.
pub(crate) fn setting_of(key: &str) -> Option<Setting> {
    Setting::ALL
        .into_iter()
        .find(|setting| key_of(*setting) == Some(key))
}
