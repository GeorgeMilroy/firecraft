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
use firecraft_ui_core::app::confirming::Question;
use std::collections::BTreeMap;

use super::confirming::Statement;
use super::preferences::{PreferenceStore, Preferences};
use super::settings::Setting;

pub(crate) use firecraft_ui_core::app::following::ended;

/// A `settings.set` on its way.
struct Write {
    key: &'static str,
    /// What was sent, to send again once the user confirmed it.
    params: SetParams,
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

    /// What the engine wants confirmed before it changes the settings, if anything (SEC-131):
    /// every such change, in the order of the keys.
    pub(crate) fn asked(&self) -> Option<Statement> {
        let mut asking: Vec<&Asking> = self.asking.iter().collect();
        asking.sort_unstable_by_key(|asking| asking.key);
        Statement::joined(asking.into_iter().map(|asking| asking.statement.clone()))
    }

    /// The dialog drew `statement`, and `pressed` says whether its confirmation was pressed: each
    /// change is then sent again, with the texts the engine asked for, unless the press was on
    /// other changes than those now asked about.
    pub(crate) fn asked_with(&mut self, statement: &Statement, pressed: bool) {
        if !self.question.confirms(statement.stated(), pressed) {
            return;
        }
        self.question.close();
        for asking in std::mem::take(&mut self.asking) {
            self.send(asking.key, asking.params, asking.statement.into_given());
        }
    }

    /// Asks about what is saved now: the old values of what waits for an answer are those, and
    /// a change that would weaken nothing any more is not asked about.
    fn ask_anew(&mut self) {
        let Some(kept) = &self.kept else {
            return;
        };
        self.asking.retain_mut(|asking| {
            let mut after = kept.clone();
            if after.set(&asking.params.key, &asking.params.value).is_err() {
                return false;
            }
            asking.statement = Statement::of_settings(kept, &after);
            !asking.statement.is_empty()
        });
    }

    /// The user declined: nothing is sent, and the saved values stay.
    pub(crate) fn cancel_asked(&mut self) {
        self.question.close();
        self.asking.clear();
    }

    /// The changes that weaken a protection which resetting `section`, or every setting, would
    /// make to the saved settings, as the engine judges them (SEC-131). Nothing while the
    /// settings are not the engine's to keep.
    pub(crate) fn reset_statement(
        &self,
        section: Option<firecraft_engine::settings::Section>,
    ) -> Statement {
        let Some(kept) = self.kept.as_ref().filter(|_| self.keeps()) else {
            return Statement::default();
        };
        let mut after = kept.clone();
        after.reset(section);
        Statement::of_settings(kept, &after)
    }

    /// Sends the change `params` of the setting `key`, confirmed with `given`.
    fn send(&mut self, key: &'static str, params: SetParams, given: Given) {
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
    pub(crate) fn follow(&mut self, state: &StoreState, changes: &Changes) -> Option<Preferences> {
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
                            if let (Some(sent), Some(kept)) = (&mut self.sent, &self.kept)
                                && let Ok(value) = kept.get(key)
                            {
                                let _ = sent.set(key, &value);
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
            return Some(self.shown);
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

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "a test reports a failed unwrap as its failure"
)]
mod tests {
    use std::sync::Arc;

    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use firecraft_engine::{
        About, BuildInfo, CredentialHome, Engine, Fencing, Ports, StorePorts, StoreSource, commands,
    };
    use firecraft_ports::fakes::{
        FakeClock, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink, FakeRandom,
        FakeSpawner, FakeTimeFormat,
    };
    use firecraft_ports::{
        BoxFuture, CapabilityReport, InstanceGuard, InstanceLock as _, KeyProtector, KvStore,
        Logger, PlatformKind,
    };
    use firecraft_testkit::covers;

    use super::{Given, SetParams, Settings, TABLE};
    use crate::app::{App, Host, System};

    /// A device's store, on fakes.
    struct Device {
        kv: FakeKvStore,
        keys: FakeKeyProtector,
        lock: FakeInstanceLock,
    }

    impl StoreSource for Device {
        fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, super::Error>> {
            self.lock.try_acquire()
        }

        fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, super::Error>> {
            let kv: Arc<dyn KvStore> = Arc::new(self.kv.clone());
            Box::pin(async move { Ok(kv) })
        }

        fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, super::Error> {
            Ok(Arc::new(self.keys.clone()))
        }
    }

    type Shown = Harness<'static, App>;

    /// The app over an engine whose store is open, past first run.
    fn mounted() -> (FakeSpawner, Shown) {
        let spawner = FakeSpawner::new();
        let clock = Arc::new(FakeClock::default());
        let registry = commands::registry(About {
            build: BuildInfo {
                version: "9.8.7",
                commit: "0123456789abcdef0123456789abcdef01234567",
                date: "2026-12-19",
            },
            platform: PlatformKind::Desktop,
            capabilities: CapabilityReport::new(),
        })
        .unwrap();
        let engine = Engine::with_store(
            registry,
            Ports {
                spawner: Arc::new(spawner.clone()),
                clock: clock.clone(),
                logger: Logger::new(Arc::new(FakeLogSink::new()), clock.clone()),
            },
            Some(StorePorts {
                source: Arc::new(Device {
                    kv: FakeKvStore::new(),
                    keys: FakeKeyProtector::new().deriving(),
                    lock: FakeInstanceLock::new(),
                }),
                random: Arc::new(FakeRandom::with_seed(11)),
                clock: clock.clone(),
                fencing: Fencing::Exclusive,
                credentials: CredentialHome::Vault,
            }),
            None,
        );
        let app = App::new(Host {
            platform: PlatformKind::Desktop,
            capabilities: CapabilityReport::new(),
            engine,
            spawner: Arc::new(spawner.clone()),
            files: None,
            opener: None,
            storage: None,
            clock,
            time_format: Arc::new(FakeTimeFormat::default()),
        })
        .past_first_run();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 900.0))
            .build_ui_state(
                |ui, app: &mut App| {
                    app.frame(
                        ui,
                        System {
                            motion: Some(crate::appearance::Motion::Reduced),
                            ..System::default()
                        },
                    );
                },
                app,
            );
        settle(&spawner, &mut harness);
        assert!(harness.state().screens.store.keeps());
        (spawner, harness)
    }

    fn settle(spawner: &FakeSpawner, harness: &mut Shown) {
        for _ in 0..8 {
            spawner.run_until_stalled();
            harness.run_ok();
        }
    }

    /// Sends a change of `key` as a control of Settings would.
    fn change(harness: &mut Shown, key: &str, value: u32) {
        let key = TABLE.iter().find(|row| row.key == key).unwrap().key;
        let params = SetParams {
            key: key.to_owned(),
            value: value.into(),
        };
        harness
            .state_mut()
            .screens
            .store
            .send(key, params, Given::default());
    }

    fn kept(harness: &Shown, key: &str) -> Option<u64> {
        let kept: &Settings = harness.state().screens.store.kept.as_ref()?;
        kept.get(key).ok()?.as_u64()
    }

    fn focused(harness: &Shown) -> Option<String> {
        harness
            .root()
            .children_recursive()
            .find(|node| node.is_focused())
            .and_then(|node| node.accesskit_node().label())
    }

    /// No row of Settings shows a setting that weakens a protection yet, so the change is sent
    /// here as a row sends its own.
    #[test]
    fn a_weakening_change_of_a_setting_is_kept_only_once_the_user_confirmed_it() {
        covers!(UI: "SEC-131", "UX-162", "LOC-044");
        const KEY: &str = "retention.activity_days";
        const OTHER: &str = "undo.capture_items";
        let (spawner, mut harness) = mounted();
        change(&mut harness, KEY, 1);
        settle(&spawner, &mut harness);
        assert_eq!(kept(&harness, KEY), Some(30), "saved unconfirmed");
        assert!(
            harness
                .query_by_role_and_label(Role::Dialog, "Change this setting?")
                .is_some()
        );
        assert!(
            harness
                .query_by_label("Days the activity log is kept: 30 to 1")
                .is_some()
        );
        assert!(harness.query_by_label_contains("deleted at once").is_some());
        assert_eq!(focused(&harness).as_deref(), Some("Cancel"));
        // Enter on the safe choice: nothing changes, and nothing is asked any more.
        harness.key_press(egui::Key::Enter);
        settle(&spawner, &mut harness);
        assert!(harness.query_by_role(Role::Dialog).is_none());
        assert_eq!(kept(&harness, KEY), Some(30));
        // Two changes at once are asked about together, in the order of their keys, and both
        // are kept once confirmed.
        change(&mut harness, OTHER, 10);
        change(&mut harness, KEY, 1);
        settle(&spawner, &mut harness);
        assert!(
            harness
                .query_by_role_and_label(Role::Dialog, "Change these 2 settings?")
                .is_some()
        );
        harness
            .get_by_role_and_label(Role::Button, "Change 2 settings")
            .click();
        settle(&spawner, &mut harness);
        assert!(harness.query_by_role(Role::Dialog).is_none());
        assert_eq!(kept(&harness, KEY), Some(1));
        assert_eq!(kept(&harness, OTHER), Some(10));
        // What is saved changes while the user is asked, here to 5 days: the dialog asks about
        // that, and what it confirms is that. Were it saved as 1, nothing would be left to ask.
        for (meanwhile, line) in [
            (5_u32, Some("Days the activity log is kept: 5 to 2")),
            (2, None),
        ] {
            change(&mut harness, KEY, 2);
            settle(&spawner, &mut harness);
            assert!(harness.query_by_role(Role::Dialog).is_some());
            let elsewhere = SetParams {
                key: KEY.to_owned(),
                value: meanwhile.into(),
            };
            let mut elsewhere = harness
                .state()
                .screens
                .store
                .engine
                .call_confirming::<super::Set>(elsewhere, vec![KEY.to_owned()]);
            settle(&spawner, &mut harness);
            assert!(super::ended(&mut elsewhere).unwrap().is_ok());
            assert_eq!(kept(&harness, KEY), Some(meanwhile.into()));
            assert_eq!(
                harness.query_by_role(Role::Dialog).is_some(),
                line.is_some()
            );
            if let Some(line) = line {
                assert!(harness.query_by_label(line).is_some());
                harness.key_press(egui::Key::Enter);
                settle(&spawner, &mut harness);
                assert_eq!(kept(&harness, KEY), Some(meanwhile.into()));
            }
        }
        // A change that weakens nothing asks nothing.
        change(&mut harness, OTHER, 20);
        settle(&spawner, &mut harness);
        assert!(harness.query_by_role(Role::Dialog).is_none());
        assert_eq!(kept(&harness, OTHER), Some(20));
    }
}
