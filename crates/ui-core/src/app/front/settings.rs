//! The user's settings as the engine keeps them, for the interface to show and change.
//!
//! Moved from `firecraft-ui`'s `app/kept.rs`, without the question a change that weakens a
//! protection asks (SEC-131): the settings that ask it are changed on the Settings screen alone.
//! A refused change is put back to what is kept.

use std::sync::Arc;

use firecraft_engine::commands::settings::{
    Get, GetParams, Set, SetParams, SettingValue, SettingsOutput,
};
use firecraft_engine::settings::{Settings, TABLE};
use firecraft_engine::{Changes, Invocation, Invoker, StoreState};
use firecraft_ports::LocalTimeFormat;

use crate::app::following::ended;
use crate::app::preferences::Preferences;

/// See the module documentation.
pub struct Kept {
    /// What is shown: the settings kept, with the changes on their way.
    shown: Preferences,
    /// The settings as last read, or `None` until then.
    kept: Option<Settings>,
    reading: Option<Invocation<SettingsOutput>>,
    stale: bool,
    writing: Vec<(&'static str, Invocation<SettingValue>)>,
}

impl Kept {
    /// Reads the settings, which the engine answers once its store is open.
    #[must_use]
    pub fn new(engine: &Invoker) -> Self {
        let mut kept = Self {
            shown: Preferences::default(),
            kept: None,
            reading: None,
            stale: false,
            writing: Vec::new(),
        };
        if readable(&engine.engine().store_state()) {
            kept.read(engine);
        }
        kept
    }

    #[must_use]
    pub const fn shown(&self) -> &Preferences {
        &self.shown
    }

    fn read(&mut self, engine: &Invoker) {
        self.stale = false;
        self.reading = Some(engine.call::<Get>(GetParams::default()));
    }

    /// Takes in what has ended, and reads again after a change made elsewhere.
    pub fn follow(
        &mut self,
        engine: &Invoker,
        state: &StoreState,
        changes: &Changes,
        previous: &StoreState,
    ) {
        if !readable(state) {
            self.kept = None;
        }
        if (state.is_open() && !previous.is_open()) || changes.settings || changes.erased {
            self.stale = true;
        }
        let mut refused = false;
        let kept = &mut self.kept;
        self.writing
            .retain_mut(|(key, writing)| match ended(writing) {
                None => true,
                Some(Ok(value)) => {
                    if let Some(kept) = kept {
                        let _ = kept.set(key, &value.value);
                    }
                    false
                }
                Some(Err(_)) => {
                    refused = true;
                    false
                }
            });
        if refused && let Some(kept) = &self.kept {
            self.shown = Preferences::from_settings(kept);
        }
        if self.stale && self.reading.is_none() && self.writing.is_empty() && readable(state) {
            self.read(engine);
        }
        if let Some(reading) = &mut self.reading
            && let Some(result) = ended(reading)
        {
            self.reading = None;
            if !self.writing.is_empty() {
                self.stale = true;
            } else if let Ok(output) = result {
                let values = output
                    .settings
                    .iter()
                    .map(|setting| (setting.key.to_owned(), setting.value.clone()))
                    .collect();
                let read = Settings::from_values(&values);
                self.shown = Preferences::from_settings(&read);
                self.kept = Some(read);
            }
        }
    }

    /// Shows `preferences` and saves what they change, where settings are kept.
    pub fn set(&mut self, engine: &Invoker, preferences: Preferences) {
        self.shown = preferences;
        let Some(kept) = &self.kept else {
            return;
        };
        if !matches!(engine.engine().store_state(), StoreState::Ready { .. }) {
            return;
        }
        let wanted = preferences.to_settings(kept);
        for row in TABLE {
            if let (Ok(before), Ok(after)) = (kept.get(row.key), wanted.get(row.key))
                && before != after
            {
                let params = SetParams {
                    key: row.key.to_owned(),
                    value: after,
                };
                self.writing.push((row.key, engine.call::<Set>(params)));
            }
        }
    }

    /// Gives the engine the time format of `port` again after the time zone changed.
    pub fn follow_time_zone(
        &self,
        engine: &Invoker,
        before: &Preferences,
        port: Arc<dyn LocalTimeFormat>,
    ) {
        if before.time_zone != self.shown.time_zone {
            engine.engine().set_time_format(port);
        }
    }
}

/// Whether the engine answers `settings.get` in this state, now or once the store has opened.
const fn readable(state: &StoreState) -> bool {
    matches!(
        state,
        StoreState::Closed
            | StoreState::Opening
            | StoreState::Ready { .. }
            | StoreState::ReadOnly { .. }
    )
}
