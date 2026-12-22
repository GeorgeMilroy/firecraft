//! The settings kept through the engine: [`firecraft_ui_core::app::kept`]'s, with the test that a
//! change which weakens a protection is asked about in the interface as it is drawn.

pub(crate) use firecraft_ui_core::app::following::ended;
pub(crate) use firecraft_ui_core::app::kept::*;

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

    use firecraft_engine::Given;
    use firecraft_engine::commands::settings::{Set, SetParams};
    use firecraft_engine::settings::{Settings, TABLE};
    use firecraft_model::Error;

    use crate::app::{App, Host, System};

    /// A device's store, on fakes.
    struct Device {
        kv: FakeKvStore,
        keys: FakeKeyProtector,
        lock: FakeInstanceLock,
    }

    impl StoreSource for Device {
        fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
            self.lock.try_acquire()
        }

        fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
            let kv: Arc<dyn KvStore> = Arc::new(self.kv.clone());
            Box::pin(async move { Ok(kv) })
        }

        fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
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
        let kept: &Settings = harness.state().screens.store.kept()?;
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
                .engine
                .call_confirming::<Set>(elsewhere, vec![KEY.to_owned()]);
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
