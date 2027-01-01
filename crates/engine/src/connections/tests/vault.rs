//! The passphrase of the web vault through the commands (SEC-078, SEC-129, SEC-130): a tab that is
//! loaded again is locked until the passphrase is given, a wrong one changes nothing, a credential
//! is saved only under a passphrase, and neither a passphrase nor a key is in a log, an output or
//! an error.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use firecraft_model::{Error, UtcTime};
use firecraft_ports::fakes::{
    FakeClock, FakeInstanceLock, FakeKvStore, FakeLogSink, FakeRandom, FakeSigner, FakeSpawner,
    FakeVault, block_on,
};
use firecraft_ports::vault::{KEYS_CHANGED, LOCKED, REQUIRED};
use firecraft_ports::{
    BoxFuture, EgressPolicy, InstanceGuard, InstanceLock, KeyProtector, KvStore, Logger, VaultState,
};
use firecraft_store::layout::RECORDS;
use firecraft_store::records::{ConnectionRecord, Environment, Method, RecordId};
use firecraft_store::retention::Place;
use firecraft_store::{FAMILIES, Family, FamilySpec, Fencing, Lookup, SETTINGS, Store};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{
    ACCOUNT, Google, OTHER_ACCOUNT, PASTED, code, id_of, key_file, merge, rig, synthetic_pem,
};
use crate::connections::NetworkPorts;
use crate::connections::emulators::EmulatorReach;
use crate::store_tests::about;
use crate::{
    CONFIRMATION_REQUIRED, Caller, CredentialHome, Engine, Event, Options, Ports, StorePorts,
    StoreSource, StoreState, commands,
};

const PASS: &str = "synthetic passphrase one";
const OTHER: &str = "synthetic passphrase two";
const WRONG: &str = "synthetic passphrase zero";

/// A browser: what a page that is loaded again finds.
#[derive(Clone)]
struct Browser {
    kv: FakeKvStore,
    lock: FakeInstanceLock,
    google: Google,
}

/// The adapters of one tab. A new one holds no key, as a page just loaded.
#[derive(Clone)]
struct Adapters {
    browser: Browser,
    keys: FakeVault,
    opened: Arc<AtomicUsize>,
}

impl StoreSource for Adapters {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        self.browser.lock.try_acquire()
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        let kv: Arc<dyn KvStore> = Arc::new(self.browser.kv.clone());
        Box::pin(async move { Ok(kv) })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        Ok(Arc::new(self.keys.clone()))
    }

    fn has_vault(&self) -> bool {
        true
    }
}

/// One tab of the app.
struct Tab {
    browser: Browser,
    adapters: Adapters,
    engine: Engine,
    spawner: FakeSpawner,
    clock: FakeClock,
    logs: FakeLogSink,
    signer: FakeSigner,
}

impl Browser {
    fn new() -> Self {
        Self {
            kv: FakeKvStore::whole_store(),
            lock: FakeInstanceLock::new(),
            google: Google::knowing(&["demo-project", "demo-other"]),
        }
    }

    fn tab(&self) -> Tab {
        self.tab_at(Place::Root)
    }

    fn tab_at(&self, place: Place) -> Tab {
        let signer = FakeSigner::new();
        signer.forget_all();
        let adapters = Adapters {
            browser: self.clone(),
            keys: FakeVault::new(&self.kv, &signer),
            opened: Arc::new(AtomicUsize::new(0)),
        };
        let spawner = FakeSpawner::new();
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
        let logs = FakeLogSink::new();
        let ports = Ports {
            spawner: Arc::new(spawner.clone()),
            clock: Arc::new(clock.clone()),
            logger: Logger::new(Arc::new(logs.clone()), Arc::new(clock.clone())),
        };
        // Every tab draws other numbers, as the browser's generator does.
        let seed = u64::try_from(self.kv.committed()).unwrap() + 7;
        let store = StorePorts {
            source: Arc::new(adapters.clone()),
            random: Arc::new(FakeRandom::with_seed(seed)),
            clock: Arc::new(FakeClock::default()),
            fencing: Fencing::Epoch,
            credentials: CredentialHome::Passphrase,
        };
        let network = NetworkPorts {
            http: Arc::new(self.google.clone()),
            signer: Arc::new(signer.clone()),
            policy: EgressPolicy::fixed(),
            google: None,
            gcloud: None,
            emulators: EmulatorReach::without_locators(firecraft_ports::PlatformKind::Web),
        };
        let registry = commands::registry(about()).unwrap();
        let engine = Engine::with_network(registry, ports, Some(store), Some(network), None);
        engine.set_place(place);
        Tab {
            browser: self.clone(),
            adapters,
            engine,
            spawner,
            clock,
            logs,
            signer,
        }
    }

    /// The records of the store as they lie there.
    fn records(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        self.kv.entries(RECORDS)
    }

    fn stored(&self, family: &str) -> usize {
        let prefix = format!("{family}/");
        self.records()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix.as_bytes()))
            .count()
    }
}

impl Tab {
    fn events(
        &self,
        caller: Caller,
        id: &str,
        params: &Value,
        confirm: Option<&str>,
    ) -> Vec<Event<Value>> {
        let options = Options {
            confirm: confirm.map(str::to_owned),
        };
        let mut invocation = self.engine.by(caller).invoke_with(id, params, options);
        let mut events = Vec::new();
        for _ in 0..20 {
            self.spawner.run_until_stalled();
            while let Some(event) = invocation.try_next() {
                events.push(event);
            }
            if events.last().is_some_and(Event::is_terminal) {
                return events;
            }
            // A derivation waits until its progress is drawn.
            self.clock.advance(Duration::from_millis(50));
        }
        panic!("{id} does not end");
    }

    fn run_as(
        &self,
        caller: Caller,
        id: &str,
        params: &Value,
        confirm: Option<&str>,
    ) -> Result<Value, Error> {
        match self.events(caller, id, params, confirm).pop() {
            Some(Event::Finished(value)) => Ok(value),
            Some(Event::Failed(error)) => Err(error),
            other => panic!("{id} ended with {other:?}"),
        }
    }

    fn run(&self, id: &str, params: &Value) -> Result<Value, Error> {
        self.run_as(Caller::Interface, id, params, None)
    }

    fn confirmed(&self, id: &str, params: &Value, confirm: &str) -> Result<Value, Error> {
        self.run_as(Caller::Interface, id, params, Some(confirm))
    }

    /// The same browser with the page loaded again.
    fn reloaded(self) -> Self {
        let browser = self.browser.clone();
        drop(self);
        browser.tab()
    }

    fn set(&self, passphrase: &str) -> Result<Value, Error> {
        self.run("vault.passphrase.set", &json!({ "passphrase": passphrase }))
    }

    fn unlock(&self, passphrase: &str) -> Result<Value, Error> {
        self.run("vault.unlock", &json!({ "passphrase": passphrase }))
    }

    fn status(&self) -> Value {
        self.run("vault.status", &json!({})).unwrap()
    }

    fn add_key(&self) -> String {
        let params = json!({ "key": key_file(ACCOUNT, 11), "environment": "development" });
        id_of(
            &self
                .run("connections.add_service_account", &params)
                .unwrap(),
        )
    }

    fn save(&self, connection: &str, extra: &Value) -> Result<Value, Error> {
        let mut params = json!({
            "connection": connection,
            "key": key_file(ACCOUNT, 11),
            "passphrase": PASS,
        });
        merge(&mut params, extra);
        self.run("connections.save_credential", &params)
    }

    fn connection(&self, id: &str) -> Value {
        self.run("connections.list", &json!({})).unwrap()["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|connection| connection["id"] == id)
            .unwrap()
            .clone()
    }

    fn opened(&self) -> usize {
        self.adapters.opened.load(Ordering::SeqCst)
    }

    fn derivations(&self) -> usize {
        self.adapters.keys.derivations()
    }
}

/// A browser with one service account connection and a passphrase, its page loaded again.
fn locked() -> (Tab, String) {
    let tab = Browser::new().tab();
    let connection = tab.add_key();
    tab.set(PASS).unwrap();
    (tab.reloaded(), connection)
}

fn reason(error: &Error) -> Option<firecraft_model::FactValue> {
    error.fact("reason")
}

/// A change of remote data under way, which notes that it was stopped.
#[derive(Default)]
struct Change(AtomicBool);

impl crate::invocation::Stop for Change {
    fn store_lost(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Unlocking that comes to nothing still asks for a lock that was let go: a change under way is
/// stopped when the lock does not come back, and otherwise it and the session go on (ARC-045,
/// SEC-129).
#[test]
fn an_unlocking_that_fails_settles_a_lock_that_was_let_go() {
    covers!("ARC-045", "SEC-129");
    for (passphrase, comes_back) in [(false, false), (false, true), (true, false), (true, true)] {
        let tab = Browser::new().tab();
        let connection = tab.add_key();
        if passphrase {
            tab.set(PASS).unwrap();
        }
        let change = Arc::new(Change::default());
        let running: Arc<dyn crate::invocation::Stop> = change.clone();
        tab.engine.local().changes_remote_data(&running);
        let precondition = firecraft_ports::kv::PRECONDITION_FAILED;
        tab.browser.kv.faults().fail_next(
            FakeKvStore::WRITE,
            Error::new(firecraft_model::Category::Conflict, precondition),
        );
        let dark = json!({ "key": "appearance.theme", "value": "dark" });
        assert_eq!(code(tab.run("settings.set", &dark)), "store.epoch.lost");
        if !comes_back {
            let failure = firecraft_model::error_code!("fake.lock");
            tab.browser.lock.faults().fail_next(
                FakeInstanceLock::TRY_ACQUIRE,
                Error::new(firecraft_model::Category::Internal, failure),
            );
        }
        tab.unlock(WRONG).unwrap_err();
        let stopped = change.0.load(Ordering::SeqCst);
        assert_eq!(stopped, !comes_back, "passphrase: {passphrase}");
        assert_eq!(tab.engine.store_state().is_open(), comes_back);
        if comes_back {
            assert_eq!(tab.connection(&connection)["state"]["state"], "ready");
        }
    }
}

// ----- the three states ------------------------------------------------------------------------

#[test]
fn a_page_loaded_again_is_locked_and_touches_nothing_until_the_passphrase_is_given() {
    covers!("SEC-129", "SEC-078", "SEC-130");
    let (tab, connection) = locked();
    assert_eq!(tab.engine.vault_state(), None, "nothing was read yet");
    let before = tab.browser.records();
    for (id, params) in [
        ("connections.list", json!({})),
        ("settings.get", json!({ "key": "theme" })),
        ("data.summary", json!({})),
        ("vault.passphrase.set", json!({ "passphrase": OTHER })),
        (
            "vault.passphrase.change",
            json!({ "current_passphrase": PASS, "new_passphrase": OTHER }),
        ),
        (
            "connections.add_service_account",
            json!({ "key": key_file(ACCOUNT, 11), "environment": "development" }),
        ),
    ] {
        assert_eq!(code(tab.run(id, &params)), LOCKED.as_str(), "{id}");
    }
    let refused = tab.confirmed(
        "vault.passphrase.remove",
        &json!({ "current_passphrase": PASS }),
        "remove",
    );
    assert_eq!(code(refused), LOCKED.as_str());
    assert_eq!(tab.engine.vault_state(), Some(VaultState::Locked));
    let StoreState::Failed { error } = tab.engine.store_state() else {
        panic!("a locked store is not open");
    };
    assert_eq!(error.code(), LOCKED);
    let status = tab.status();
    assert_eq!(status["state"], "locked");
    assert_eq!(status["can_save_credentials"], false);
    // No lock, no store, no derivation, and no byte is another (ADR-0018).
    assert!(!tab.browser.lock.is_held());
    assert_eq!(tab.opened(), 0);
    assert_eq!(tab.derivations(), 0);
    assert_eq!(tab.browser.records(), before);

    let status = tab.unlock(PASS).unwrap();
    assert_eq!(status["state"], "unlocked");
    assert_eq!(status["store"], "ready");
    assert_eq!(status["can_save_credentials"], true);
    assert_eq!(status["waits_for_passphrase"], json!([]));
    assert_eq!(tab.derivations(), 1);
    assert!(tab.browser.lock.is_held());
    assert_eq!(tab.engine.vault_state(), Some(VaultState::Unlocked));
    // The key was not saved: the connection is there and asks for it (SEC-076).
    let shown = tab.connection(&connection);
    assert_eq!(shown["state"]["state"], "credential_needed");
}

#[test]
fn a_wrong_passphrase_leaves_the_tab_locked_and_may_be_tried_again() {
    covers!("SEC-129", "SEC-078");
    let (tab, _) = locked();
    for _ in 0..3 {
        assert_eq!(code(tab.unlock(WRONG)), "vault.passphrase.wrong");
        assert_eq!(tab.engine.vault_state(), Some(VaultState::Locked));
    }
    assert!(!tab.browser.lock.is_held());
    assert_eq!(tab.opened(), 0);
    assert_eq!(tab.unlock(PASS).unwrap()["state"], "unlocked");
}

#[test]
fn an_unlock_without_a_passphrase_is_refused() {
    covers!("SEC-129");
    let tab = Browser::new().tab();
    assert_eq!(code(tab.unlock(PASS)), "vault.passphrase.not_set");
    assert_eq!(tab.derivations(), 0);
    assert_eq!(tab.status()["state"], "no_passphrase");
}

#[test]
fn an_unlocked_tab_that_another_holds_the_store_of_is_not_locked_again() {
    covers!("SEC-129", "ARC-045");
    let (tab, _) = locked();
    let held = block_on(tab.browser.lock.try_acquire()).unwrap().unwrap();
    let status = tab.unlock(PASS).unwrap();
    assert_eq!(status["state"], "unlocked");
    assert_eq!(status["store"], "held_elsewhere");
    assert_eq!(status["can_save_credentials"], false);
    drop(held);
    // The store opens when it is free, without the passphrase again.
    tab.run("store.open", &json!({})).unwrap();
    assert_eq!(tab.status()["store"], "ready");
    assert_eq!(tab.derivations(), 1);
}

#[test]
fn a_tab_locked_under_a_passphrase_that_went_meanwhile_must_be_loaded_again() {
    covers!("SEC-130", "SEC-129");
    let (first, _) = locked();
    let second = first.browser.tab();
    assert_eq!(second.status()["state"], "locked");
    first.unlock(PASS).unwrap();
    first
        .confirmed(
            "vault.passphrase.remove",
            &json!({ "current_passphrase": PASS }),
            "remove",
        )
        .unwrap();
    let browser = first.browser.clone();
    drop(first);
    assert_eq!(code(second.unlock(PASS)), KEYS_CHANGED.as_str());
    assert_eq!(
        code(second.run("connections.list", &json!({}))),
        KEYS_CHANGED.as_str()
    );
    // Its store's state says why it is not open, so that the interface can.
    assert!(matches!(
        second.engine.store_state(),
        StoreState::Failed { error } if error.code() == KEYS_CHANGED
    ));
    assert_eq!(second.opened(), 0);
    // Opening it is the user's to ask for, and finds what a tab just loaded finds.
    second.run("store.open", &json!({})).unwrap();
    assert!(second.run("connections.list", &json!({})).is_ok());
    assert_eq!(second.status()["state"], "no_passphrase");
    drop(second);
    assert!(browser.tab().run("connections.list", &json!({})).is_ok());
}

#[test]
fn a_tab_goes_on_without_saved_data_until_it_is_loaded_again() {
    covers!("SEC-129", "SEC-125");
    let (tab, _) = locked();
    assert_eq!(tab.status()["state"], "locked");
    let before = tab.browser.records();
    let state = block_on(tab.engine.continue_without_saved_data()).unwrap();
    assert_eq!(state, StoreState::Absent);
    let refused = tab.run("connections.list", &json!({})).unwrap_err();
    assert_eq!(refused.code(), crate::STORE_UNAVAILABLE);
    assert_eq!(
        refused.fact("state"),
        Some(firecraft_model::text!("absent").into())
    );
    assert_eq!(tab.unlock(PASS).unwrap_err().code(), refused.code());
    assert!(!tab.browser.lock.is_held());
    assert_eq!(tab.opened(), 0);
    assert_eq!(tab.browser.records(), before);
    let tab = tab.reloaded();
    assert_eq!(tab.unlock(PASS).unwrap()["state"], "unlocked");
    // An unlocked tab goes on with its store.
    let state = block_on(tab.engine.continue_without_saved_data()).unwrap();
    assert!(matches!(state, StoreState::Ready { .. }));
}

// ----- erasing while locked --------------------------------------------------------------------

#[test]
fn everything_can_be_erased_without_the_passphrase() {
    covers!("SEC-092", "SEC-129");
    let (tab, _) = locked();
    tab.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert_eq!(tab.engine.vault_state(), Some(VaultState::NoPassphrase));
    assert!(tab.browser.records().is_empty());
    assert_eq!(
        tab.run("connections.list", &json!({})).unwrap()["connections"],
        json!([])
    );
    assert_eq!(tab.status()["state"], "no_passphrase");
}

#[test]
fn a_locked_tab_erases_nothing_while_another_holds_the_store() {
    covers!("SEC-092", "ARC-045", "SEC-129");
    let (tab, _) = locked();
    assert_eq!(tab.status()["state"], "locked");
    let held = block_on(tab.browser.lock.try_acquire()).unwrap().unwrap();
    let before = tab.browser.records();
    assert!(
        tab.confirmed("data.erase_all", &json!({}), "erase")
            .is_err()
    );
    assert_eq!(tab.browser.records(), before);
    assert_eq!(tab.engine.vault_state(), Some(VaultState::Locked));
    drop(held);
    assert_eq!(tab.unlock(PASS).unwrap()["state"], "unlocked");
}

/// A locked tab has only the database of its keys open. When the browser closes that, as when the
/// site's data is cleared, nothing opens another, empty one in its place, **Erase all data** among
/// it, also as the first thing asked of the tab (LOC-069).
#[test]
fn a_locked_tab_whose_database_the_browser_closed_opens_no_other() {
    covers!("LOC-069", "SEC-129");
    let closed = |error: &Error| {
        let code = firecraft_ports::kv::STORE_CLOSED;
        error.code() == code
            || error.fact("cause").and_then(|cause| cause.as_text()) == Some(code.as_str())
    };
    for first in ["vault.unlock", "data.erase_all", "open"] {
        for looked in [true, false] {
            let (tab, _) = locked();
            if looked {
                assert_eq!(tab.status()["state"], "locked");
            }
            let before = tab.browser.records();
            tab.adapters.keys.close();
            let mut asked = vec!["vault.unlock", "data.erase_all", "open"];
            asked.sort_by_key(|id| *id != first);
            for id in asked {
                let error = match id {
                    "vault.unlock" => tab.unlock(PASS).unwrap_err(),
                    "data.erase_all" => tab.confirmed(id, &json!({}), "erase").unwrap_err(),
                    _ => match block_on(tab.engine.open_store()).unwrap() {
                        StoreState::Failed { error } => error,
                        other => panic!("{other:?}"),
                    },
                };
                assert!(closed(&error), "{first}, {looked}, {id}: {error:?}");
                // A tab that had its keys' database open says so at once, and any other from the
                // second thing asked on.
                if looked || id != first {
                    let shown = tab.engine.store_state();
                    let told = shown.error().map(Error::code);
                    let code = firecraft_ports::kv::STORE_CLOSED;
                    assert_eq!(told, Some(code), "{first}, {looked}, {id}: {shown:?}");
                }
            }
            assert_eq!(tab.opened(), 0, "{first}, {looked}");
            assert_eq!(tab.browser.records(), before);
        }
    }
}

// ----- set, change, remove ---------------------------------------------------------------------

#[test]
fn a_passphrase_is_refused_when_it_is_short_or_set_already() {
    covers!("SEC-078", "SEC-130");
    let tab = Browser::new().tab();
    tab.add_key();
    let before = tab.browser.records();
    let short = tab.set("elevenchars").unwrap_err();
    assert_eq!(short.code().as_str(), "vault.passphrase.too_short");
    assert_eq!(tab.browser.records(), before);
    assert_eq!(tab.derivations(), 0);
    tab.set(PASS).unwrap();
    assert_eq!(code(tab.set(OTHER)), "vault.passphrase.already_set");
}

#[test]
fn a_passphrase_is_not_set_over_settings_that_cannot_be_read() {
    covers!("SEC-130", "LOC-015");
    /// The settings as another build may have left them.
    struct Raw;
    impl Family for Raw {
        const SPEC: FamilySpec = SETTINGS;
        type Record = Value;
    }
    let browser = Browser::new();
    {
        let mut store = browser.store(&FAMILIES);
        let odd = json!({ "theme": ["not", "a", "setting"], "unknown_member": 1 });
        block_on(store.put::<Raw>(firecraft_store::RecordKey::Natural(Vec::new()), odd))
            .unwrap()
            .unwrap();
    }
    let tab = browser.tab();
    let refused = tab.set(PASS).unwrap_err();
    assert_eq!(refused.code().as_str(), "vault.passphrase.store_not_clean");
    assert_eq!(
        reason(&refused),
        Some(firecraft_model::text!("unreadable").into())
    );
    assert_eq!(tab.status()["state"], "no_passphrase");
}

#[test]
fn only_the_new_passphrase_opens_after_a_change() {
    covers!("SEC-130", "SEC-129");
    let (tab, connection) = locked();
    tab.unlock(PASS).unwrap();
    let change = |current: &str, new: &str| {
        tab.run(
            "vault.passphrase.change",
            &json!({ "current_passphrase": current, "new_passphrase": new }),
        )
    };
    assert_eq!(code(change(WRONG, OTHER)), "vault.passphrase.wrong");
    assert_eq!(code(change(PASS, "short")), "vault.passphrase.too_short");
    assert_eq!(change(PASS, OTHER).unwrap()["state"], "unlocked");
    let tab = tab.reloaded();
    assert_eq!(code(tab.unlock(PASS)), "vault.passphrase.wrong");
    tab.unlock(OTHER).unwrap();
    tab.connection(&connection);
}

#[test]
fn removing_a_passphrase_is_confirmed_and_deletes_the_saved_credentials() {
    covers!("SEC-130", "SEC-076");
    let (tab, connection) = locked();
    tab.unlock(PASS).unwrap();
    tab.save(&connection, &json!({})).unwrap();
    let saved = tab.status()["saved_credentials"].clone();
    assert_eq!(saved.as_array().unwrap().len(), 1);
    assert_eq!(saved[0]["connection"], connection);
    assert_eq!(tab.browser.stored("credentials"), 1);
    let params = json!({ "current_passphrase": PASS });
    let refused = tab.run("vault.passphrase.remove", &params).unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(refused.fact("saved_credentials"), Some(1_u64.into()));
    let wrong = json!({ "current_passphrase": WRONG });
    assert_eq!(
        code(tab.confirmed("vault.passphrase.remove", &wrong, "remove")),
        "vault.passphrase.wrong"
    );
    assert_eq!(tab.browser.stored("credentials"), 1);
    let status = tab
        .confirmed("vault.passphrase.remove", &params, "remove")
        .unwrap();
    assert_eq!(status["state"], "no_passphrase");
    assert_eq!(status["saved_credentials"], json!([]));
    assert_eq!(tab.browser.stored("credentials"), 0);
    assert_eq!(
        tab.connection(&connection)["state"]["state"],
        "credential_needed"
    );
    let tab = tab.reloaded();
    tab.connection(&connection);
}

// ----- saving a credential ---------------------------------------------------------------------

#[test]
fn a_credential_is_saved_only_under_a_passphrase_and_signs_after_an_unlock() {
    covers!("SEC-076", "SEC-078", "SEC-007");
    let tab = Browser::new().tab();
    let connection = tab.add_key();
    assert_eq!(
        code(tab.save(&connection, &json!({}))),
        "vault.passphrase.not_set"
    );
    tab.set(PASS).unwrap();
    // Nothing is saved until the user asks for it (SEC-076).
    assert_eq!(tab.browser.stored("credentials"), 0);
    for (extra, expected) in [
        (json!({ "passphrase": WRONG }), "vault.passphrase.wrong"),
        (
            json!({ "key": key_file(OTHER_ACCOUNT, 12) }),
            "connections.save_credential.other_principal",
        ),
    ] {
        assert_eq!(code(tab.save(&connection, &extra)), expected);
        assert_eq!(tab.browser.stored("credentials"), 0);
    }
    let token = tab
        .run(
            "connections.add_access_token",
            &json!({ "token": PASTED, "project_id": "demo-project", "environment": "staging" }),
        )
        .unwrap();
    assert_eq!(
        code(tab.save(&id_of(&token), &json!({}))),
        crate::connections::view::WRONG_KIND.as_str()
    );

    tab.save(&connection, &json!({})).unwrap();
    assert_eq!(tab.browser.stored("credentials"), 1);
    let tab = tab.reloaded();
    tab.unlock(PASS).unwrap();
    assert_eq!(tab.connection(&connection)["state"]["state"], "ready");
    let before = tab.browser.google.token_requests().len();
    tab.run("connections.test", &json!({ "connection": connection }))
        .unwrap();
    assert!(tab.browser.google.token_requests().len() > before);
}

/// The interface offers to cancel until the key is being written, and says so from then on.
#[test]
fn a_cancel_keeps_a_credential_from_being_saved_until_it_is_written() {
    covers!("SEC-076", "ARC-037");
    let tab = Browser::new().tab();
    let connection = tab.add_key();
    tab.set(PASS).unwrap();
    let derivations = tab.derivations();
    let params = json!({
        "connection": connection,
        "key": key_file(ACCOUNT, 11),
        "passphrase": PASS,
    });
    let begin = || {
        let invocation = tab.engine.by(Caller::Interface).invoke_with(
            "connections.save_credential",
            &params,
            Options::default(),
        );
        tab.spawner.run_until_stalled();
        invocation
    };

    let mut stopped = begin();
    stopped.cancel();
    tab.clock.advance(Duration::from_millis(50));
    tab.spawner.run_until_stalled();
    let mut last = None;
    while let Some(event) = stopped.try_next() {
        last = Some(event);
    }
    assert!(matches!(last, Some(Event::Cancelled)), "{last:?}");
    assert_eq!(tab.derivations(), derivations);
    assert_eq!(tab.browser.stored("credentials"), 0);

    let mut written = begin();
    tab.clock.advance(Duration::from_millis(50));
    let mut told = false;
    let mut last = None;
    for _ in 0..20 {
        tab.spawner.run_until_stalled();
        while let Some(event) = written.try_next() {
            if let Event::Progress(progress) = &event {
                told |= progress.done > 0;
            }
            last = Some(event);
        }
        written.cancel();
    }
    assert!(told, "it is told that the key is being written");
    assert!(matches!(last, Some(Event::Finished(_))), "{last:?}");
    assert_eq!(tab.browser.stored("credentials"), 1);
}

#[test]
fn below_the_root_no_credential_is_saved_and_no_passphrase_set() {
    // SEC-079 is proven in the browser; what the engine refuses is the unit's.
    covers!("SEC-076", "SEC-130");
    let browser = Browser::new();
    let tab = browser.tab_at(Place::BelowRoot);
    let connection = tab.add_key();
    assert_eq!(code(tab.set(PASS)), "vault.not_at_root");
    assert_eq!(tab.derivations(), 0);
    drop(tab);
    let tab = browser.tab();
    tab.set(PASS).unwrap();
    tab.save(&connection, &json!({})).unwrap();
    drop(tab);

    let tab = browser.tab_at(Place::BelowRoot);
    let status = tab.unlock(PASS).unwrap();
    assert_eq!(status["below_root"], true);
    assert_eq!(status["can_save_credentials"], false);
    assert_eq!(code(tab.save(&connection, &json!({}))), "vault.not_at_root");
    // The saved credential is neither used nor deleted.
    assert_eq!(
        tab.connection(&connection)["state"]["state"],
        "credential_needed"
    );
    let refused = tab.confirmed(
        "vault.passphrase.remove",
        &json!({ "current_passphrase": PASS }),
        "remove",
    );
    assert_eq!(code(refused), "vault.not_at_root");
    assert_eq!(browser.stored("credentials"), 1);
}

// ----- secrets ---------------------------------------------------------------------------------

#[test]
fn neither_a_passphrase_nor_a_key_is_logged_or_shown() {
    covers!("SEC-078", "SEC-040", "SEC-005");
    let tab = Browser::new().tab();
    let connection = tab.add_key();
    let mut seen = String::new();
    let mut note = |tab: &Tab, id: &str, params: &Value, confirm: Option<&str>| {
        let events = tab.events(Caller::Interface, id, params, confirm);
        seen.push_str(&format!("{events:?}"));
        if let Some(Event::Failed(error)) = events.last() {
            seen.push_str(&format!("{error} {error:#?}"));
        }
        seen.push_str(&format!("{:?}", tab.logs.records()));
    };
    let key = key_file(ACCOUNT, 11);
    note(
        &tab,
        "vault.passphrase.set",
        &json!({ "passphrase": PASS }),
        None,
    );
    for passphrase in [WRONG, PASS] {
        note(
            &tab,
            "connections.save_credential",
            &json!({ "connection": connection, "key": key, "passphrase": passphrase }),
            None,
        );
        note(
            &tab,
            "vault.passphrase.change",
            &json!({ "current_passphrase": passphrase, "new_passphrase": OTHER }),
            None,
        );
    }
    let tab = tab.reloaded();
    for passphrase in [WRONG, OTHER] {
        note(
            &tab,
            "vault.unlock",
            &json!({ "passphrase": passphrase }),
            None,
        );
        note(
            &tab,
            "vault.passphrase.remove",
            &json!({ "current_passphrase": passphrase }),
            Some("remove"),
        );
    }
    // A misspelled member is refused, and its error repeats no value.
    note(&tab, "vault.unlock", &json!({ "pasphrase": PASS }), None);
    assert!(seen.contains("vault.passphrase.wrong"));
    let line = synthetic_pem(11).lines().nth(1).unwrap().to_owned();
    for secret in [PASS, WRONG, OTHER, line.as_str()] {
        assert!(!seen.contains(secret), "a secret was shown");
        let bytes = format!("{:?}", secret.as_bytes());
        assert!(!seen.contains(&bytes), "a secret was shown as bytes");
    }
    // Nor does any lie in the store.
    for (_, value) in tab.browser.records() {
        for secret in [PASS, WRONG, OTHER, line.as_str()] {
            let secret = secret.as_bytes();
            assert!(!value.windows(secret.len()).any(|part| part == secret));
        }
    }
}

// ----- progress, callers, the desktop ----------------------------------------------------------

#[test]
fn a_derivation_is_told_before_it_begins() {
    covers!("SEC-078");
    let (tab, _) = locked();
    let mut invocation = tab.engine.by(Caller::Interface).invoke_with(
        "vault.unlock",
        &json!({ "passphrase": PASS }),
        Options::default(),
    );
    tab.spawner.run_until_stalled();
    let mut told = false;
    while let Some(event) = invocation.try_next() {
        if let Event::Progress(progress) = event {
            assert_eq!((progress.done, progress.total), (0, None));
            told = true;
        }
    }
    assert!(told);
    assert_eq!(tab.derivations(), 0, "the interface draws first");
    tab.clock.advance(Duration::from_millis(50));
    tab.spawner.run_until_stalled();
    assert_eq!(tab.derivations(), 1);
}

#[test]
fn a_script_may_not_give_a_passphrase() {
    covers!("ARC-039", "SEC-129");
    let (tab, connection) = locked();
    for (id, params) in [
        ("vault.unlock", json!({ "passphrase": PASS })),
        ("vault.passphrase.set", json!({ "passphrase": PASS })),
        (
            "vault.passphrase.change",
            json!({ "current_passphrase": PASS, "new_passphrase": OTHER }),
        ),
        (
            "vault.passphrase.remove",
            json!({ "current_passphrase": PASS }),
        ),
        (
            "connections.save_credential",
            json!({ "connection": connection, "key": "{}", "passphrase": PASS }),
        ),
    ] {
        let refused = tab.run_as(Caller::Script, id, &params, Some("remove"));
        assert_eq!(code(refused), "command.interactive_only", "{id}");
    }
    assert_eq!(tab.derivations(), 0);
}

#[test]
fn a_platform_without_a_vault_refuses_before_anything_is_opened() {
    covers!("ARC-022", "SEC-129", "LOC-017");
    let rig = rig();
    for (id, params) in [
        ("vault.unlock", json!({ "passphrase": PASS })),
        ("vault.passphrase.set", json!({ "passphrase": PASS })),
        (
            "vault.passphrase.change",
            json!({ "current_passphrase": PASS, "new_passphrase": OTHER }),
        ),
        (
            "vault.passphrase.remove",
            json!({ "current_passphrase": PASS }),
        ),
        (
            "connections.save_credential",
            json!({
                "connection": "3c1d2e4f-0000-4000-8000-000000000001",
                "key": "{}",
                "passphrase": PASS,
            }),
        ),
    ] {
        assert_eq!(code(rig.run(id, &params)), "vault.unsupported", "{id}");
    }
    assert_eq!(
        rig.run("vault.status", &json!({})).unwrap()["state"],
        "unsupported"
    );
    assert_eq!(rig.engine.vault_state(), None);
    assert_eq!(rig.source.kv_opened.load(Ordering::SeqCst), 0);
    assert_eq!(rig.source.keys_made.load(Ordering::SeqCst), 0);
}

// ----- a migration that waits ------------------------------------------------------------------

/// The connections as the first version of the store declared them.
struct Earlier;

impl Family for Earlier {
    const SPEC: FamilySpec = FamilySpec::new("connections", 1, Lookup::NaturalKey);
    type Record = Value;
}

/// The members the second version of a connection's record added (LOC-070).
const ADDED_IN_2: [&str; 6] = [
    "projectNumber",
    "addedResources",
    "resourceSet",
    "readOnlyResources",
    "skipSingleConfirmation",
    "automaticCounts",
];

impl Browser {
    /// The store with `families`, opened beside the app in a page that holds no key yet.
    fn store(&self, families: &[FamilySpec]) -> Store {
        let ports = firecraft_store::Ports {
            kv: Arc::new(self.kv.clone()),
            keys: Arc::new(FakeVault::new(&self.kv, &FakeSigner::new())),
            random: Arc::new(FakeRandom::with_seed(3)),
            clock: Arc::new(FakeClock::default()),
        };
        block_on(Store::open(ports, families, Fencing::Epoch))
            .unwrap()
            .unwrap()
    }
}

#[test]
fn a_migration_that_needs_new_keys_waits_for_the_passphrase() {
    covers!("SEC-078", "LOC-021");
    let browser = Browser::new();
    let id = RecordId::parse("3c1d2e4f-0000-4000-8000-000000000001").unwrap();
    {
        let families: Vec<FamilySpec> = FAMILIES
            .iter()
            .map(|spec| match spec.id() {
                "connections" => Earlier::SPEC,
                _ => *spec,
            })
            .collect();
        let mut store = browser.store(&families);
        let record = ConnectionRecord::new(
            id.clone(),
            String::from("Earlier"),
            String::from("demo-project"),
            Method::ServiceAccountKey,
            Environment::Staging,
            Some(String::from(ACCOUNT)),
            None,
        );
        let mut record = serde_json::to_value(record).unwrap();
        for member in ADDED_IN_2 {
            record.as_object_mut().unwrap().remove(member);
        }
        block_on(store.put::<Earlier>(id.record_key(), record))
            .unwrap()
            .unwrap();
        let passphrase = firecraft_model::SecretBytes::new(PASS.as_bytes().to_vec());
        block_on(store.set_passphrase(passphrase)).unwrap().unwrap();
    }
    let tab = browser.tab();
    let status = tab.unlock(PASS).unwrap();
    assert_eq!(status["state"], "unlocked");
    assert_eq!(status["waits_for_passphrase"], json!(["connections"]));
    assert_eq!(REQUIRED.as_str(), "vault.passphrase.required");
    // Given again, it makes the keys the migration waits for, and the migration goes on.
    let status = tab.unlock(PASS).unwrap();
    assert_eq!(status["waits_for_passphrase"], json!([]));
    assert_eq!(tab.connection(id.as_str())["name"], "Earlier");
}

// ----- what a removal says, and what stands once it has committed ------------------------------

fn unavailable() -> Error {
    Error::new(
        firecraft_model::Category::Internal,
        firecraft_model::error_code!("test.read_failed"),
    )
}

impl Tab {
    /// Alters the first record of `family`, so that it no longer opens.
    fn damage(&self, family: &str) {
        let prefix = format!("{family}/");
        let (key, mut value) = self
            .browser
            .records()
            .into_iter()
            .find(|(key, _)| key.starts_with(prefix.as_bytes()))
            .unwrap();
        *value.last_mut().unwrap() ^= 1;
        self.browser.kv.tamper(RECORDS, key, value);
    }

    /// The names of the saved service account keys.
    fn signers(&self) -> Vec<String> {
        let mut names = self.adapters.keys.names(false);
        names.retain(|name| name.starts_with("signer/"));
        names
    }

    fn remove(&self) -> Result<Value, Error> {
        let params = json!({ "current_passphrase": PASS });
        self.confirmed("vault.passphrase.remove", &params, "remove")
    }

    /// How many credentials the refusal of an unconfirmed removal says go, and how many of them
    /// no readable connection names.
    fn told(&self) -> (u64, u64) {
        let params = json!({ "current_passphrase": PASS });
        let refused = self.run("vault.passphrase.remove", &params).unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
        let fact = |name| match refused.fact(name) {
            Some(firecraft_model::FactValue::Unsigned(number)) => number,
            other => panic!("{name} is {other:?}"),
        };
        (fact("saved_credentials"), fact("unnamed_credentials"))
    }
}

/// A browser whose one connection has its credential saved, unlocked.
fn with_saved() -> (Tab, String) {
    let (tab, connection) = locked();
    tab.unlock(PASS).unwrap();
    tab.save(&connection, &json!({})).unwrap();
    (tab, connection)
}

#[test]
fn a_removal_counts_and_names_a_credential_that_cannot_be_read() {
    covers!("SEC-130", "SEC-076");
    let (tab, connection) = with_saved();
    tab.damage("credentials");
    let tab = tab.reloaded();
    let status = tab.unlock(PASS).unwrap();
    assert_eq!(status["saved_credentials"][0]["connection"], connection);
    let name = tab.connection(&connection)["name"].clone();
    assert_eq!(status["saved_credentials"][0]["name"]["details"], name);
    assert_eq!(status["unnamed_credentials"], 0);
    assert_eq!(tab.told(), (1, 0));
    tab.remove().unwrap();
    assert_eq!(tab.browser.stored("credentials"), 0);
    assert!(tab.signers().is_empty());
}

#[test]
fn a_removal_counts_a_credential_no_readable_connection_names() {
    covers!("SEC-130", "SEC-076");
    let (tab, _) = with_saved();
    tab.damage("connections");
    let tab = tab.reloaded();
    let status = tab.unlock(PASS).unwrap();
    assert_eq!(status["saved_credentials"], json!([]));
    assert_eq!(status["unnamed_credentials"], 1);
    assert_eq!(tab.told(), (1, 1));
    // A saved key whose record is gone is deleted too, and counted.
    let saved = tab.signers().remove(0);
    let orphan = "signer/3c1d2e4f-0000-4000-8000-000000000009";
    tab.adapters
        .keys
        .tamper(orphan, tab.adapters.keys.value(&saved));
    assert_eq!(tab.told(), (2, 2));
    tab.remove().unwrap();
    assert_eq!(tab.browser.stored("credentials"), 0);
    assert!(tab.signers().is_empty());
}

#[test]
fn a_removal_confirmed_for_fewer_credentials_deletes_none() {
    covers!("SEC-130", "SEC-131");
    let (tab, connection) = with_saved();
    let remove = |shown: crate::StatedChange| {
        let params = json!({ "current_passphrase": PASS });
        let given = crate::Given::of(vec!["remove".to_owned()], vec![shown]);
        let mut invocation = tab.engine.by(Caller::Interface).invoke_confirming(
            "vault.passphrase.remove",
            &params,
            given,
        );
        for _ in 0..3 {
            tab.spawner.run_until_stalled();
            tab.clock.advance(Duration::from_millis(50));
        }
        block_on(invocation.outcome()).unwrap()
    };
    let refused = remove(crate::StatedChange::passphrase_removed(&[], 0)).unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(refused.fact("outdated"), Some(true.into()));
    assert_eq!(tab.browser.stored("credentials"), 1);
    assert_eq!(tab.status()["state"], "unlocked");
    remove(crate::StatedChange::passphrase_removed(&[connection], 0)).unwrap();
    assert_eq!(tab.browser.stored("credentials"), 0);
}

/// Every one of the four answers with the state it made when a read for its answer fails, and
/// says separately that the read failed.
#[test]
fn a_change_that_has_committed_is_never_reported_as_failed() {
    covers!("SEC-130", "SEC-129");
    let warned = |status: &Value, state: &str| {
        assert_eq!(status["state"], state);
        assert_eq!(status["warning"], "test.read_failed");
        assert_eq!(status["saved_credentials"], json!([]));
    };
    // The set, the change and the unlock read the saved keys' names after they have committed.
    let tab = Browser::new().tab();
    tab.add_key();
    let names = tab.adapters.keys.faults().clone();
    names.fail_next(FakeVault::SIGNING_KEYS, unavailable());
    warned(&tab.set(PASS).unwrap(), "unlocked");
    assert_eq!(tab.status()["warning"], json!(null));
    let change = json!({ "current_passphrase": PASS, "new_passphrase": OTHER });
    names.fail_next(FakeVault::SIGNING_KEYS, unavailable());
    warned(
        &tab.run("vault.passphrase.change", &change).unwrap(),
        "unlocked",
    );
    let tab = tab.reloaded();
    assert_eq!(code(tab.unlock(PASS)), "vault.passphrase.wrong");
    tab.unlock(OTHER).unwrap();
    // The passphrase given again to an unlocked tab.
    let faults = tab.adapters.keys.faults().clone();
    faults.fail_next(FakeVault::SIGNING_KEYS, unavailable());
    warned(&tab.unlock(OTHER).unwrap(), "unlocked");

    // The removal reads the connections again, whose credentials went.
    let (tab, _) = with_saved();
    tab.browser
        .kv
        .fail_after_whole(FakeKvStore::SCAN, unavailable());
    warned(&tab.remove().unwrap(), "no_passphrase");
    assert_eq!(tab.browser.stored("credentials"), 0);
    assert_eq!(tab.engine.vault_state(), Some(VaultState::NoPassphrase));
}

// ----- another tab's change, below the root, and erasing ---------------------------------------

#[test]
fn a_tab_takes_up_the_removal_of_the_passphrase_by_another_without_a_reload() {
    covers!("SEC-129", "SEC-130");
    let (first, connection) = locked();
    first.unlock(PASS).unwrap();
    let second = first.browser.tab();
    assert_eq!(second.unlock(PASS).unwrap()["store"], "held_elsewhere");
    first.remove().unwrap();
    drop(first);
    second.run("store.open", &json!({})).unwrap();
    assert_eq!(second.engine.vault_state(), Some(VaultState::NoPassphrase));
    let status = second.status();
    assert_eq!(status["state"], "no_passphrase");
    assert_eq!(status["store"], "ready");
    assert_eq!(status["can_save_credentials"], false);
    // It keeps working, and a passphrase can be set again.
    second.connection(&connection);
    let change = json!({ "current_passphrase": PASS, "new_passphrase": OTHER });
    assert_eq!(
        code(second.run("vault.passphrase.change", &change)),
        "vault.passphrase.not_set"
    );
    assert_eq!(second.set(OTHER).unwrap()["state"], "unlocked");
    let second = second.reloaded();
    assert_eq!(code(second.unlock(PASS)), "vault.passphrase.wrong");
    second.unlock(OTHER).unwrap();
    second.connection(&connection);
}

#[test]
fn below_the_root_an_unlock_leaves_the_saved_keys_alone() {
    // SEC-079 is not claimed: its test is a browser's, with the app served below the root.
    covers!("SEC-076", "SEC-078", "LOC-067");
    let (tab, _) = with_saved();
    // A key whose record is gone, which the app at the root drops at its next start.
    let saved = tab.signers().remove(0);
    let orphan = "signer/3c1d2e4f-0000-4000-8000-000000000009";
    tab.adapters
        .keys
        .tamper(orphan, tab.adapters.keys.value(&saved));
    let browser = tab.browser.clone();
    let kept = tab.signers();
    drop(tab);
    let below = browser.tab_at(Place::BelowRoot);
    assert_eq!(below.unlock(PASS).unwrap()["store"], "ready");
    assert_eq!(
        below.adapters.keys.signing(),
        0,
        "the signer was given none"
    );
    assert_eq!(below.signers(), kept);
    drop(below);
    let root = browser.tab();
    root.unlock(PASS).unwrap();
    assert_eq!(root.adapters.keys.signing(), 1);
    assert_eq!(root.signers(), [saved]);
}

#[test]
fn erasing_everything_leaves_no_saved_key_with_the_signer() {
    covers!("SEC-092", "SEC-078");
    let (tab, _) = with_saved();
    let tab = tab.reloaded();
    tab.unlock(PASS).unwrap();
    // The connection cannot be read, so no session credential would let go of the key.
    let released = tab.signer.releases();
    assert_eq!(tab.adapters.keys.signing(), 1);
    tab.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert_eq!(tab.signer.releases(), released + 1);
    assert_eq!(tab.adapters.keys.signing(), 0);
}
