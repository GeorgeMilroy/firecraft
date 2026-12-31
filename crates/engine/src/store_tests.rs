//! Tests of the store in the engine, the settings and data commands, the confirmation, the
//! caller rule and the safety gate, on the fakes of `firecraft-ports` (QA-060).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;

use firecraft_model::{Category, Confirm, Effect, Error, FactValue, SecretBytes, UtcTime};
use firecraft_ports::fakes::{
    FakeClock, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink, FakeRandom,
    FakeSpawner, block_on,
};
use firecraft_ports::{
    BoxFuture, CapabilityReport, InstanceGuard, InstanceLock, KeyProtector, KeyRange,
    KeyUnavailable, KvEntry, KvStore, Logger, PlatformKind, Precondition, Table, WriteBatch,
};
use firecraft_store::layout::RECORDS;
use firecraft_store::records::{
    CredentialRecord, Credentials, GoogleSignInRecord, OAuthClientRecord, RecordId, Secret,
};
use firecraft_store::{
    CONNECTIONS, CREDENTIALS, FAMILIES, Family, FamilySpec, Fencing, M1_FAMILIES, RecordKey,
    SETTINGS, Store,
};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use crate::commands;
use crate::{
    About, BuildInfo, CONFIRMATION_REQUIRED, Caller, Changes, ConnectionMarks, CredentialHome,
    Engine, Event, Options, Ports, STORE_UNAVAILABLE, StoreNeed, StorePorts, StoreSource,
    StoreState,
};

/// The store's adapters, counting what was made.
#[derive(Clone)]
pub(crate) struct Source {
    pub(crate) kv: FakeKvStore,
    pub(crate) keys: FakeKeyProtector,
    pub(crate) lock: FakeInstanceLock,
    pub(crate) kv_opened: Arc<AtomicUsize>,
    pub(crate) keys_made: Arc<AtomicUsize>,
}

impl StoreSource for Source {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        self.lock.try_acquire()
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        self.kv_opened.fetch_add(1, Ordering::SeqCst);
        let kv: Arc<dyn KvStore> = Arc::new(self.kv.clone());
        Box::pin(async move { Ok(kv) })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        self.keys_made.fetch_add(1, Ordering::SeqCst);
        Ok(Arc::new(self.keys.clone()))
    }
}

/// A family of the store read as JSON, whatever its records are.
pub(crate) struct AsJson<const FAMILY: usize>;

impl<const FAMILY: usize> Family for AsJson<FAMILY> {
    const SPEC: FamilySpec = M1_FAMILIES[FAMILY];
    type Record = Value;
}

/// The plaintext of every record the store in `source` holds, one text per record: the store is
/// opened a second time over the same records and keys, and each family listed. Every record
/// must be readable, so that nothing stored escapes the search (SEC-010, CON-027).
pub(crate) fn plaintexts(source: &Source) -> Vec<String> {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(11)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(async {
        let store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        let mut texts = Vec::new();
        for listing in [
            store.list::<AsJson<0>>().await.unwrap(),
            store.list::<AsJson<1>>().await.unwrap(),
            store.list::<AsJson<2>>().await.unwrap(),
        ] {
            assert!(listing.unreadable.is_empty(), "every record is read");
            texts.extend(
                listing
                    .records
                    .iter()
                    .map(|listed| listed.record.to_string()),
            );
        }
        // Every record of the table, the store's own `_meta` records apart, was read.
        let records = source
            .kv
            .entries(RECORDS)
            .iter()
            .filter(|(key, _)| !key.starts_with(firecraft_store::layout::META_FAMILY.as_bytes()))
            .count();
        assert_eq!(texts.len(), records);
        texts
    })
    .expect("the store's fakes answer at once")
}

struct Rig {
    spawner: FakeSpawner,
    source: Source,
    engine: Engine,
    notified: Arc<AtomicUsize>,
}

pub(crate) fn about() -> About {
    About {
        build: BuildInfo {
            version: "1.2.3",
            commit: "unknown",
            date: "unknown",
        },
        platform: PlatformKind::Desktop,
        capabilities: CapabilityReport::new(),
    }
}

pub(crate) fn new_source() -> Source {
    Source {
        kv: FakeKvStore::new(),
        keys: FakeKeyProtector::new().deriving(),
        lock: FakeInstanceLock::new(),
        kv_opened: Arc::new(AtomicUsize::new(0)),
        keys_made: Arc::new(AtomicUsize::new(0)),
    }
}

/// An engine over `source`, as a new process would make it.
fn rig_on(source: &Source) -> Rig {
    rig_fenced(source, Fencing::Exclusive)
}

/// An engine over `source` whose store keeps a second instance out by `fencing`.
fn rig_fenced(source: &Source, fencing: Fencing) -> Rig {
    rig_logged(source, fencing, &FakeLogSink::new())
}

/// An engine over `source` whose store keeps a second instance out by `fencing`, logging to
/// `log`.
fn rig_logged(source: &Source, fencing: Fencing, log: &FakeLogSink) -> Rig {
    rig_through(source, Arc::new(source.clone()), fencing, log)
}

/// An engine that reaches `source` through `adapters`.
fn rig_through(
    source: &Source,
    adapters: Arc<dyn StoreSource>,
    fencing: Fencing,
    log: &FakeLogSink,
) -> Rig {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(log.clone()), Arc::new(clock)),
    };
    let store = StorePorts {
        source: adapters,
        random: Arc::new(FakeRandom::with_seed(7)),
        clock: Arc::new(FakeClock::default()),
        fencing,
        credentials: CredentialHome::Vault,
    };
    let notified = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&notified);
    let notify: Arc<dyn crate::Notify> = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    Rig {
        engine: Engine::with_store(
            commands::registry(about()).unwrap(),
            ports,
            Some(store),
            Some(notify),
        ),
        spawner,
        source: source.clone(),
        notified,
    }
}

fn rig() -> Rig {
    rig_on(&new_source())
}

impl Rig {
    /// Runs the command `id` as the CLI would, with `confirm`, to its end.
    fn run_as(
        &self,
        caller: Caller,
        id: &str,
        params: &Value,
        confirm: Option<&str>,
    ) -> Result<Value, Error> {
        let options = Options {
            confirm: confirm.map(str::to_owned),
        };
        let mut invocation = self.engine.by(caller).invoke_with(id, params, options);
        self.spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    }

    fn run(&self, id: &str, params: &Value) -> Result<Value, Error> {
        self.run_as(Caller::Cli, id, params, None)
    }

    fn confirmed(&self, id: &str, params: &Value, confirm: &str) -> Result<Value, Error> {
        self.run_as(Caller::Cli, id, params, Some(confirm))
    }

    fn setting(&self, key: &str) -> Value {
        let shown = self.run("settings.get", &json!({ "key": key })).unwrap();
        shown["settings"][0]["value"].clone()
    }

    fn entries(&self) -> usize {
        self.source.kv.len(RECORDS)
    }
}

fn fact(error: &Error, name: &str) -> Option<FactValue> {
    error.fact(name)
}

/// The store in `source`, opened a second time with `families`, to write what a test needs before
/// the engine opens it.
fn store_with(source: &Source, families: &[FamilySpec]) -> Store {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(17)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(Store::open(ports, families, Fencing::Exclusive))
        .unwrap()
        .unwrap()
}

fn settings_record(values: &[(&str, Value)]) -> crate::settings::SettingsRecord {
    crate::settings::SettingsRecord {
        values: values
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
    }
}

/// Stores `values` as the settings, whether each fits its setting or not.
pub(crate) fn put_settings(source: &Source, values: &[(&str, Value)]) {
    let mut store = store_with(source, &FAMILIES);
    block_on(store.put::<crate::settings::SettingsFamily>(
        RecordKey::Natural(Vec::new()),
        settings_record(values),
    ))
    .unwrap()
    .unwrap();
}

/// Stores `values` as the settings of a later version, which this build refuses to read.
pub(crate) fn put_newer_settings(source: &Source, values: &[(&str, Value)]) {
    struct Newer;
    impl Family for Newer {
        const SPEC: FamilySpec =
            FamilySpec::new("settings", 2, firecraft_store::Lookup::NaturalKey);
        type Record = crate::settings::SettingsRecord;
    }
    let families: Vec<FamilySpec> = FAMILIES
        .iter()
        .map(|spec| {
            if spec.id() == "settings" {
                Newer::SPEC
            } else {
                *spec
            }
        })
        .collect();
    let mut store = store_with(source, &families);
    block_on(store.put::<Newer>(RecordKey::Natural(Vec::new()), settings_record(values)))
        .unwrap()
        .unwrap();
}

/// Changes a byte of the stored settings record, so that it cannot be read.
pub(crate) fn spoil_settings(source: &Source) {
    use firecraft_ports::KvStore as _;
    let range = firecraft_ports::KeyRange::prefix(b"settings/");
    let records = firecraft_store::layout::RECORDS;
    let page = block_on(source.kv.scan(records, range, 10))
        .unwrap()
        .unwrap();
    let (key, mut value) = page.into_iter().next().unwrap();
    *value.last_mut().unwrap() ^= 1;
    source.kv.tamper(records, key, value);
}

fn text_fact(error: &Error, name: &str) -> Option<&'static str> {
    error.fact(name).and_then(|value| value.as_text())
}

/// A connection record, as JSON: the connection packages own the record type.
struct AnyConnection;

impl Family for AnyConnection {
    const SPEC: FamilySpec = CONNECTIONS;
    type Record = Value;
}

/// A settings record, as JSON.
struct AnySettings;

impl Family for AnySettings {
    const SPEC: FamilySpec = SETTINGS;
    type Record = Value;
}

/// A credentials record, as JSON.
struct AnyCredential;

impl Family for AnyCredential {
    const SPEC: FamilySpec = CREDENTIALS;
    type Record = Value;
}

/// A credentials record that is not a Google sign-in, as the store writes it: an OAuth client
/// with made-up values.
fn other_credential() -> Value {
    as_stored(&CredentialRecord::OAuthClient(OAuthClientRecord {
        id: RecordId::parse("22222222-0000-4000-8000-000000000002").unwrap(),
        name: String::from("demo"),
        client_id: String::from("demo-client"),
        client_secret: Secret::new(SecretBytes::new(b"synthetic".to_vec())),
    }))
}

/// A Google sign-in as the store writes it, with made-up values.
fn google_sign_in() -> Value {
    as_stored(&CredentialRecord::GoogleSignIn(GoogleSignInRecord {
        id: RecordId::parse("22222222-0000-4000-8000-000000000003").unwrap(),
        client: RecordId::parse("22222222-0000-4000-8000-000000000001").unwrap(),
        client_id: String::new(),
        sub: String::from("1"),
        email: String::from("someone@example.com"),
        scopes: Vec::new(),
        refresh_token: Secret::new(SecretBytes::new(b"synthetic".to_vec())),
    }))
}

/// `record` as the JSON of the plaintext the store seals: the one way a record's secret is
/// written (SEC-001).
fn as_stored(record: &CredentialRecord) -> Value {
    serde_json::from_slice(&Credentials::encode(record).unwrap()).unwrap()
}

/// Stores records of the connections and credentials families in `source`'s store, as an
/// earlier run of the program would have.
fn seed(source: &Source, connections: usize, credentials: &[Value]) {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(3)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(async {
        let mut store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        for index in 0..connections {
            let key = format!("00000000-0000-4000-8000-{index:012}");
            store
                .put::<AnyConnection>(
                    firecraft_store::RecordKey::Natural(key.into_bytes()),
                    json!({"name": "demo-project"}),
                )
                .await
                .unwrap();
        }
        for (index, record) in credentials.iter().enumerate() {
            let key = format!("11111111-0000-4000-8000-{index:012}");
            store
                .put::<AnyCredential>(
                    firecraft_store::RecordKey::Natural(key.into_bytes()),
                    record.clone(),
                )
                .await
                .unwrap();
        }
    })
    .unwrap();
}

// ----- opening -------------------------------------------------------------------------------

/// `app.info` and the command list open nothing: no data folder, no keychain (LOC-017).
#[test]
fn nothing_is_opened_until_a_command_needs_the_store() {
    covers!("LOC-017");
    let rig = rig();
    rig.run("app.info", &json!({})).unwrap();
    assert_eq!(rig.engine.store_state(), StoreState::Closed);
    assert_eq!(rig.source.kv_opened.load(Ordering::SeqCst), 0);
    assert_eq!(rig.source.keys_made.load(Ordering::SeqCst), 0);
    assert!(!rig.source.lock.is_held());
    assert_eq!(rig.source.keys.created(), 0);

    rig.run("settings.get", &json!({})).unwrap();
    assert_eq!(
        rig.engine.store_state(),
        StoreState::Ready { created: true }
    );
    assert_eq!(rig.source.kv_opened.load(Ordering::SeqCst), 1);
    assert_eq!(rig.source.keys_made.load(Ordering::SeqCst), 1);
    assert!(rig.source.lock.is_held());
    // A second command uses the store as it is.
    rig.run("data.summary", &json!({})).unwrap();
    assert_eq!(rig.source.kv_opened.load(Ordering::SeqCst), 1);
    let again = rig_on(&rig.source);
    drop(rig);
    block_on(again.engine.open_store()).unwrap();
    assert_eq!(
        again.engine.store_state(),
        StoreState::Ready { created: false }
    );
}

/// A program without a store runs the commands that need none and refuses the others with
/// one error that names the state.
#[test]
fn without_store_ports_the_store_commands_fail_with_one_error() {
    covers!("LOC-017");
    let rig = rig();
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(0));
    let engine = Engine::new(
        commands::registry(about()).unwrap(),
        Ports {
            spawner: Arc::new(spawner.clone()),
            clock: Arc::new(clock.clone()),
            logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock)),
        },
        None,
    );
    assert_eq!(engine.store_state(), StoreState::Absent);
    assert_eq!(block_on(engine.open_store()), Some(StoreState::Absent));
    for (id, params) in [
        ("settings.get", json!({})),
        ("data.summary", json!({})),
        ("data.erase_all", json!({})),
    ] {
        let mut invocation =
            engine
                .by(Caller::Cli)
                .invoke_with(id, &params, Options::default().confirmed("erase"));
        spawner.run_until_stalled();
        let error = block_on(invocation.outcome()).unwrap().unwrap_err();
        assert_eq!(error.code(), STORE_UNAVAILABLE, "{id}");
        assert_eq!(text_fact(&error, "state"), Some("absent"), "{id}");
    }
    let mut info = engine.by(Caller::Interface).invoke("app.info", &json!({}));
    spawner.run_until_stalled();
    assert!(block_on(info.outcome()).unwrap().is_ok());
    drop(rig);
}

/// While another instance holds the store, nothing is opened and the state says so (ARC-045).
#[test]
fn a_store_held_by_another_instance_is_not_opened() {
    covers!("ARC-045");
    let rig = rig();
    let other = block_on(rig.source.lock.try_acquire()).unwrap().unwrap();
    let error = rig.run("settings.get", &json!({})).unwrap_err();
    assert_eq!(error.code(), STORE_UNAVAILABLE);
    assert_eq!(text_fact(&error, "state"), Some("held_elsewhere"));
    assert_eq!(rig.engine.store_state(), StoreState::HeldElsewhere);
    assert_eq!(rig.source.kv_opened.load(Ordering::SeqCst), 0);
    assert_eq!(rig.source.keys_made.load(Ordering::SeqCst), 0);
    // Erasing is refused too: it would remove what the other instance writes.
    let erase = rig.confirmed("data.erase_all", &json!({}), "erase");
    assert_eq!(erase.unwrap_err().code(), STORE_UNAVAILABLE);
    drop(other);
    // Once it lets go, trying again opens the store.
    assert_eq!(
        block_on(rig.engine.open_store()),
        Some(StoreState::Ready { created: true })
    );
}

/// A store whose key is gone is reported with the cause and left untouched; erasing still runs,
/// and afterwards a new store is made (LOC-016, SEC-092).
#[test]
fn a_store_whose_key_is_gone_is_reported_and_can_still_be_erased() {
    covers!("LOC-016", "SEC-092");
    let first = rig();
    first
        .run(
            "settings.set",
            &json!({"key": "appearance.theme", "value": "dark"}),
        )
        .unwrap();
    let mut source = first.source.clone();
    drop(first);
    source.keys = FakeKeyProtector::new().deriving();
    source.lock = FakeInstanceLock::new();
    let rig = rig_on(&source);
    let before = source.kv.entries(RECORDS);
    let state = block_on(rig.engine.open_store()).unwrap();
    let StoreState::KeyUnreadable { error } = &state else {
        panic!("{state:?}");
    };
    assert_eq!(error.code(), firecraft_store::errors::KEY_NOT_FOUND);
    assert_eq!(text_fact(error, "cause"), Some("not_found"));
    assert_eq!(source.kv.entries(RECORDS), before, "nothing changed");
    assert_eq!(source.keys.created(), 0, "no key made in its place");
    let refused = rig.run("settings.get", &json!({})).unwrap_err();
    assert_eq!(text_fact(&refused, "state"), Some("key_unreadable"));
    assert_eq!(
        text_fact(&refused, "cause"),
        Some(firecraft_store::errors::KEY_NOT_FOUND.as_str())
    );
    // Retrying is offered and changes nothing.
    assert_eq!(block_on(rig.engine.open_store()), Some(state.clone()));
    assert_eq!(source.kv.entries(RECORDS), before);

    let erased = rig
        .confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert_eq!(erased["removed"], json!(before.len()));
    assert_eq!(rig.entries(), 0);
    assert_eq!(rig.engine.store_state(), StoreState::Closed);
    // The first-run state, without a restart.
    assert_eq!(rig.setting("appearance.theme"), json!("system"));
    assert_eq!(
        rig.engine.store_state(),
        StoreState::Ready { created: true }
    );
}

/// A keychain that refuses or does not answer is named by its cause (LOC-016, SEC-122).
#[test]
fn a_keychain_that_refuses_is_named_by_its_cause() {
    covers!("LOC-016");
    for (cause, name) in [
        (KeyUnavailable::Denied, "denied"),
        (KeyUnavailable::Locked, "locked"),
        (KeyUnavailable::Failed, "failed"),
        (KeyUnavailable::TimedOut, "timed_out"),
    ] {
        let rig = rig();
        rig.source.keys.set_unavailable(Some(cause));
        let state = block_on(rig.engine.open_store()).unwrap();
        let StoreState::KeyUnreadable { error } = &state else {
            panic!("{state:?}");
        };
        assert_eq!(text_fact(error, "cause"), Some(name));
        assert_eq!(rig.entries(), 0, "nothing was created");
    }
}

/// A store that holds records but no format record is refused and left as it is (LOC-023).
#[test]
fn a_damaged_store_is_refused_and_left_untouched() {
    covers!("LOC-023");
    // A device whose key exists, so that the store itself is what is refused.
    let mut source = new_source();
    source.keys = FakeKeyProtector::with_device_key(1).deriving();
    let rig = rig_on(&source);
    rig.source
        .kv
        .tamper(RECORDS, b"settings/g1/00".to_vec(), vec![1, 2, 3]);
    let before = rig.source.kv.entries(RECORDS);
    let state = block_on(rig.engine.open_store()).unwrap();
    assert!(matches!(state, StoreState::Refused { .. }), "{state:?}");
    assert_eq!(rig.source.kv.entries(RECORDS), before);
    let error = rig.run("data.summary", &json!({})).unwrap_err();
    assert_eq!(text_fact(&error, "state"), Some("refused"));
}

// ----- settings ------------------------------------------------------------------------------

/// The settings commands read, change and reset settings, which last across runs.
#[test]
fn settings_are_read_changed_and_reset_and_last_across_runs() {
    covers!("LOC-046");
    let rig = rig();
    let all = rig.run("settings.get", &json!({})).unwrap();
    assert_eq!(
        all["settings"].as_array().unwrap().len(),
        crate::settings::TABLE.len()
    );
    assert_eq!(all["unreadable"], false);
    let set = rig
        .run(
            "settings.set",
            &json!({"key": "behavior.emulator_hub_port", "value": 9400}),
        )
        .unwrap();
    assert_eq!(set["value"], 9400);
    assert_eq!(set["default"], 4400);
    assert_eq!(set["section"], "behavior");
    rig.run(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    )
    .unwrap();
    let source = rig.source.clone();
    drop(rig);
    let rig = rig_on(&source);
    assert_eq!(rig.setting("behavior.emulator_hub_port"), json!(9400));
    rig.run("settings.reset", &json!({"section": "behavior"}))
        .unwrap();
    assert_eq!(rig.setting("behavior.emulator_hub_port"), json!(4400));
    assert_eq!(rig.setting("appearance.theme"), json!("dark"));
    rig.run("settings.reset", &json!({})).unwrap();
    assert_eq!(rig.setting("appearance.theme"), json!("system"));

    let unknown = rig
        .run("settings.set", &json!({"key": "nope", "value": 1}))
        .unwrap_err();
    assert_eq!(unknown.code(), crate::settings::UNKNOWN_SETTING);
    let invalid = rig
        .run(
            "settings.set",
            &json!({"key": "appearance.theme", "value": "neon"}),
        )
        .unwrap_err();
    assert_eq!(invalid.code(), crate::settings::INVALID_VALUE);
    assert_eq!(rig.setting("appearance.theme"), json!("system"));
}

/// That first run was left lasts across runs, stays out of an export, and goes with an
/// erasure, which brings first run back (UX-165, SEC-092).
#[test]
fn first_run_completed_lasts_until_all_data_is_erased() {
    covers!("SEC-092", "LOC-046", "UX-165");
    let rig = rig();
    assert_eq!(rig.setting("behavior.first_run_completed"), json!(false));
    rig.run(
        "settings.set",
        &json!({"key": "behavior.first_run_completed", "value": true}),
    )
    .unwrap();
    let source = rig.source.clone();
    drop(rig);
    let rig = rig_on(&source);
    assert_eq!(rig.setting("behavior.first_run_completed"), json!(true));
    let exported = rig.run("settings.export", &json!({})).unwrap();
    assert!(
        !exported["contents"]
            .as_str()
            .unwrap()
            .contains("first_run_completed")
    );
    rig.run("settings.reset", &json!({})).unwrap();
    assert_eq!(rig.setting("behavior.first_run_completed"), json!(true));
    rig.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert_eq!(rig.setting("behavior.first_run_completed"), json!(false));
}

/// A settings record that cannot be read is reported, not used and not replaced (LOC-015).
#[test]
fn an_unreadable_settings_record_is_reported_and_kept() {
    covers!("LOC-015");
    let rig = rig();
    rig.run(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    )
    .unwrap();
    let (key, mut value) = rig
        .source
        .kv
        .entries(RECORDS)
        .into_iter()
        .find(|(key, _)| key.starts_with(b"settings/g"))
        .unwrap();
    if let Some(last) = value.last_mut() {
        *last ^= 0xff;
    }
    rig.source.kv.tamper(RECORDS, key.clone(), value.clone());
    let shown = rig.run("settings.get", &json!({})).unwrap();
    assert_eq!(shown["unreadable"], true);
    assert_eq!(shown["settings"][0]["value"], "system");
    let refused = rig.run(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "light"}),
    );
    assert!(refused.is_err());
    let summary = rig.run("data.summary", &json!({})).unwrap();
    assert_eq!(summary["families"][0]["family"], "settings");
    assert_eq!(summary["families"][0]["unreadable"], 1);
    let kept = rig.source.kv.entries(RECORDS);
    assert!(kept.contains(&(key, value)));
}

/// A stored record and an imported settings file that hold a member this build does not know
/// are refused, and the member's name, a marker, reaches no error fact, no error message and no
/// log record: derived `Deserialize` code hands that name only to `unknown_field`, whose text
/// the store and the parameter reader drop (ARC-081).
#[test]
fn an_unknown_member_of_a_stored_record_or_an_imported_file_is_refused_without_its_name() {
    covers!("ARC-081", "SEC-040", "SEC-041");
    const MARKER: &str = "zq_marker_member_7f3c";
    let source = new_source();
    // The settings record with one member more than the record type declares.
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(3)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(async {
        let mut store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        store
            .put::<AnySettings>(
                firecraft_store::RecordKey::Natural(Vec::new()),
                json!({ "values": {}, MARKER: 1 }),
            )
            .await
            .unwrap();
    })
    .unwrap();
    let log = FakeLogSink::new();
    let rig = rig_logged(&source, Fencing::Exclusive, &log);
    let shown = rig.run("settings.get", &json!({})).unwrap();
    assert_eq!(shown["unreadable"], true, "the record is set aside");
    let mut errors = vec![
        rig.run(
            "settings.set",
            &json!({"key": "appearance.theme", "value": "dark"}),
        )
        .unwrap_err(),
    ];
    // A settings file whose connection has the same member more than the file's type declares.
    let file = |extra: Option<&str>| {
        let mut connection = json!({
            "id": "6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e14", "name": "Here",
            "projectId": "demo-project", "method": "emulator", "environment": "local",
            "quotaProject": { "kind": "connectionProject" },
            "emulators": [{ "service": "firestore", "address": "http://127.0.0.1:8080" }],
            "defaultDatabase": "(default)", "requestConcurrency": 8,
        });
        if let Some(member) = extra {
            connection[member] = json!(1);
        }
        json!({ "firecraft": "settings", "formatVersion": 1, "connections": [connection] })
            .to_string()
    };
    let import = |contents: String| {
        rig.run(
            "settings.import",
            &json!({"contents": contents, "sections": ["connections"]}),
        )
    };
    import(file(None)).expect("the file without the member is read");
    errors.push(import(file(Some(MARKER))).unwrap_err());
    for error in &errors {
        assert_ne!(error.category(), Category::Internal, "{error:?}");
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(MARKER), "{shown}");
        for fact in error.facts() {
            let shown = format!("{} {:?}", fact.name, fact.value);
            assert!(!shown.contains(MARKER), "{shown}");
        }
    }
    let records = log.records();
    assert!(!records.is_empty(), "the failed commands are logged");
    for record in &records {
        let shown = format!("{record} {record:?}");
        assert!(!shown.contains(MARKER), "{shown}");
    }
}

/// Export, then import into an empty store, gives the same settings; a preview changes
/// nothing; settings of the file this build does not know are counted and left out (LOC-045).
#[test]
fn an_export_imported_into_an_empty_store_gives_the_same_settings() {
    covers!("LOC-045");
    let rig = rig();
    rig.run(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    )
    .unwrap();
    rig.run(
        "settings.set",
        &json!({"key": "appearance.clock", "value": "12h"}),
    )
    .unwrap();
    let exported = rig.run("settings.export", &json!({})).unwrap();
    let contents = exported["contents"].as_str().unwrap().to_owned();
    assert!(contents.contains("\"formatVersion\": 2"));

    let empty = rig_on(&new_source());
    let preview = empty
        .run(
            "settings.import",
            &json!({"contents": contents, "sections": ["settings"]}),
        )
        .unwrap();
    assert_eq!(preview["applied"], false);
    let changed: Vec<&str> = preview["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["key"].as_str().unwrap())
        .collect();
    assert_eq!(changed, ["appearance.theme", "appearance.clock"]);
    assert_eq!(empty.setting("appearance.theme"), json!("system"));
    let applied = empty
        .run(
            "settings.import",
            &json!({"contents": contents, "sections": ["settings"], "apply": true}),
        )
        .unwrap();
    assert_eq!(applied["applied"], true);
    assert_eq!(
        empty.run("settings.get", &json!({})).unwrap(),
        rig.run("settings.get", &json!({})).unwrap()
    );

    // A newer version's setting and a section this build does not read.
    let newer = r#"{"firecraft":"settings","formatVersion":1,
        "settings":{"later.setting":{"x":1},"appearance.density":"compact"},
        "connections":[],"fromTheFuture":1}"#;
    let imported = empty
        .run(
            "settings.import",
            &json!({"contents": newer, "sections": ["settings"], "apply": true}),
        )
        .unwrap();
    assert_eq!(imported["unknown_settings"], 1);
    assert_eq!(imported["skipped_sections"], json!(["connections"]));
    assert_eq!(imported["unknown_sections"], 1);
    let again = empty.run("settings.export", &json!({})).unwrap();
    let file: Value = serde_json::from_str(again["contents"].as_str().unwrap()).unwrap();
    assert!(file["settings"].get("later.setting").is_none());
    assert_eq!(file["settings"]["appearance.density"], "compact");

    // A section that was not chosen is skipped and changes nothing.
    let skipped = empty
        .run(
            "settings.import",
            &json!({"contents": contents, "sections": [], "apply": true}),
        )
        .unwrap();
    assert_eq!(
        skipped["skipped_sections"],
        json!(["settings", "connections"])
    );
    assert!(skipped["changes"].as_array().unwrap().is_empty());
}

/// Settings this build does not know, read from an imported file, are left out and counted: the
/// import applies without them, the stored record holds neither, and an export after it holds
/// neither, so that a later build that knows them never applies a value nobody confirmed
/// (SEC-065, LOC-045).
#[test]
fn an_imported_setting_this_build_does_not_know_is_left_out_and_never_stored() {
    covers!("SEC-065", "LOC-045");
    let rig = rig();
    let file = json!({
        "firecraft": "settings",
        "formatVersion": 1,
        "settings": {
            "safety.production_confirmation_threshold": 0,
            "safety.skip_release_check": true,
            "appearance.theme": "dark"
        }
    })
    .to_string();
    let preview = rig
        .run(
            "settings.import",
            &json!({"contents": file, "sections": ["settings"]}),
        )
        .unwrap();
    assert_eq!(preview["unknown_settings"], 2);
    let applied = rig
        .run(
            "settings.import",
            &json!({"contents": file, "sections": ["settings"], "apply": true}),
        )
        .unwrap();
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["unknown_settings"], 2, "counted as left out");
    assert_eq!(rig.setting("appearance.theme"), json!("dark"));
    // The stored record, read again by the next run on the same store.
    let source = rig.source.clone();
    drop(rig);
    let next = rig_on(&source);
    assert_eq!(next.run("settings.get", &json!({})).unwrap()["unknown"], 0);
    let exported = next.run("settings.export", &json!({})).unwrap();
    let contents = exported["contents"].as_str().unwrap();
    assert!(!contents.contains("safety.production_confirmation_threshold"));
    assert!(!contents.contains("safety.skip_release_check"));
}

/// A setting this build does not know, in the stored record (a newer build wrote it), survives
/// a load, a change of another setting and the save that follows (LOC-045).
#[test]
fn a_stored_setting_this_build_does_not_know_survives_a_change_of_another() {
    covers!("LOC-045");
    // What a newer build would have written: the record with one more key.
    let source = new_source();
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(3)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(async {
        let mut store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        let record = crate::settings::SettingsRecord {
            values: [
                (String::from("appearance.theme"), json!("dark")),
                (String::from("later.feature"), json!({"on": true})),
            ]
            .into_iter()
            .collect(),
        };
        store
            .put::<crate::settings::SettingsFamily>(
                firecraft_store::RecordKey::Natural(Vec::new()),
                record,
            )
            .await
            .unwrap();
    })
    .unwrap();
    let rig = rig_on(&source);
    rig.run(
        "settings.set",
        &json!({"key": "appearance.density", "value": "compact"}),
    )
    .unwrap();
    drop(rig);
    let next = rig_on(&source);
    assert_eq!(next.run("settings.get", &json!({})).unwrap()["unknown"], 1);
    let exported = next.run("settings.export", &json!({})).unwrap();
    let file: Value = serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap();
    assert_eq!(file["settings"]["later.feature"], json!({"on": true}));
    assert_eq!(file["settings"]["appearance.density"], "compact");
    assert_eq!(file["settings"]["appearance.theme"], "dark");
}

/// An import of a file that is refused changes nothing (SEC-061).
#[test]
fn a_refused_import_changes_nothing() {
    covers!("SEC-061");
    let rig = rig();
    rig.run(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    )
    .unwrap();
    let before = rig.source.kv.entries(RECORDS);
    for contents in [
        r#"{"firecraft":"settings","formatVersion":3,"settings":{}}"#,
        r#"{"firecraft":"other","formatVersion":1}"#,
        r#"{"firecraft":"settings","formatVersion":1,"settings":{"appearance.theme":7}}"#,
    ] {
        let error = rig
            .run(
                "settings.import",
                &json!({"contents": contents, "sections": ["settings"], "apply": true}),
            )
            .unwrap_err();
        assert_ne!(error.category(), Category::Internal);
    }
    assert_eq!(rig.source.kv.entries(RECORDS), before);
}

// ----- data ----------------------------------------------------------------------------------

/// The summary lists only the families this build writes, with counts and sizes (LOC-001).
#[test]
fn the_summary_lists_each_family_with_its_records_and_size() {
    covers!("LOC-001");
    let source = new_source();
    seed(&source, 3, &[other_credential()]);
    let rig = rig_on(&source);
    let summary = rig.run("data.summary", &json!({})).unwrap();
    let families = summary["families"].as_array().unwrap();
    let names: Vec<&str> = families
        .iter()
        .map(|family| family["family"].as_str().unwrap())
        .collect();
    let every: Vec<&str> = commands::data::DataFamily::ALL
        .iter()
        .map(|family| family.id().as_str())
        .collect();
    assert_eq!(names, every);
    assert_eq!(&names[..3], ["settings", "connections", "credentials"]);
    assert_eq!(families[0]["records"], 0);
    assert_eq!(families[0]["status"], "empty");
    assert_eq!(families[1]["records"], 3);
    assert_eq!(families[2]["records"], 1);
    assert_eq!(families[1]["status"], "ready");
    let written: usize = source
        .kv
        .entries(RECORDS)
        .iter()
        .filter(|(key, _)| key.starts_with(b"connections/"))
        .map(|(key, value)| key.len().saturating_add(value.len()))
        .sum();
    assert_eq!(families[1]["bytes"], json!(written));
    assert_eq!(families[1]["retention"], "until_removed");
    assert_eq!(summary["store"], "ready");
}

/// An M1 store as its build wrote it: connections and credentials at version 1, of format 1.
const M1_STORE: &str = include_str!("../../store/tests/fixtures/connections-credentials-v1.json");

/// A source holding [`M1_STORE`], on the device whose key wrote it.
fn m1_source() -> Source {
    let mut source = new_source();
    source.keys = FakeKeyProtector::with_device_key(1).deriving();
    let hex = |text: &str| -> Vec<u8> {
        text.as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    };
    let entries: Vec<(String, String)> = serde_json::from_str(M1_STORE).unwrap();
    for (key, value) in entries {
        source.kv.tamper(RECORDS, hex(&key), hex(&value));
    }
    source
}

/// A migration that stops leaves its family unused, and the summary says why beside it: a
/// connection that cannot be read stops the connections, and the credentials wait for them. Once
/// the store migrates, no reason is given (LOC-021).
#[test]
fn the_summary_says_why_a_migration_stopped() {
    covers!("LOC-021");
    let source = m1_source();
    let (key, mut value) = source
        .kv
        .entries(RECORDS)
        .into_iter()
        .find(|(key, _)| key.starts_with(b"connections/g1/"))
        .unwrap();
    value[20] ^= 1;
    source.kv.tamper(RECORDS, key, value);
    let rig = rig_on(&source);
    let summary = rig.run("data.summary", &json!({})).unwrap();
    let families = summary["families"].as_array().unwrap();
    assert_eq!(families[0]["stopped"], Value::Null);
    assert_eq!(families[1]["status"], "needs_migration");
    assert_eq!(
        families[1]["stopped"],
        json!({
            "code": "store.family.migration_stopped",
            "category": "conflict",
            "waits_for": null,
        })
    );
    assert_eq!(families[1]["unreadable"], 1);
    assert_eq!(families[2]["status"], "needs_migration");
    assert_eq!(families[2]["stopped"]["waits_for"], "connections");
    // Nothing of a record is in the reason.
    let text = summary.to_string();
    assert!(!text.contains("demo-project") && !text.contains("example.com"));

    let rig = rig_on(&m1_source());
    let summary = rig.run("data.summary", &json!({})).unwrap();
    for (index, family) in summary["families"].as_array().unwrap().iter().enumerate() {
        // The families of M2 hold nothing in a store of M1.
        let status = if index < 3 { "ready" } else { "empty" };
        assert_eq!(family["status"], status, "{family}");
        assert_eq!(family["stopped"], Value::Null, "{family}");
    }
}

/// A command that requires a confirmation does not run without exactly that text, whoever
/// calls it, and its statement says what would be lost (SEC-124).
#[test]
fn clearing_runs_only_with_the_family_name_as_confirmation() {
    covers!("SEC-124");
    let source = new_source();
    seed(&source, 2, &[other_credential()]);
    let rig = rig_on(&source);
    let before = rig.entries();
    for confirm in [None, Some("Connections"), Some("settings"), Some("")] {
        let error = rig
            .run_as(
                Caller::Cli,
                "data.clear",
                &json!({"family": "connections"}),
                confirm,
            )
            .unwrap_err();
        assert_eq!(error.code(), CONFIRMATION_REQUIRED, "{confirm:?}");
        assert_eq!(error.fact("confirm").unwrap().to_string(), "[connections]");
        assert_eq!(rig.entries(), before, "nothing was deleted");
    }
    // The typed call is refused the same way.
    let mut typed = rig
        .engine
        .by(Caller::Interface)
        .call::<commands::data::Clear>(commands::data::ClearParams {
            family: commands::data::DataFamily::Connections,
        });
    rig.spawner.run_until_stalled();
    let refused = block_on(typed.outcome()).unwrap().unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(rig.entries(), before);

    let cleared = rig
        .confirmed(
            "data.clear",
            &json!({"family": "connections"}),
            "connections",
        )
        .unwrap();
    assert_eq!(cleared["removed"], 2);
    let summary = rig.run("data.summary", &json!({})).unwrap();
    assert_eq!(summary["families"][1]["records"], 0);
    assert_eq!(summary["families"][2]["records"], 1, "the others are left");
    let changes = rig.engine.take_changes();
    assert!(changes.cleared.contains("connections"), "{changes:?}");
}

/// The connections family at a schema version newer than this build's, as a later build would
/// have written it.
struct NewerConnections;

impl Family for NewerConnections {
    const SPEC: FamilySpec = FamilySpec::new(
        CONNECTIONS.id(),
        CONNECTIONS.schema_version() + 1,
        CONNECTIONS.lookup(),
    );
    type Record = Value;
}

/// What a test lets happen in the middle of an opening.
type Happening = Box<dyn FnOnce() + Send>;

/// A browser tab over a [`Source`]: it can take the lock from another tab, and another tab can
/// take it while this one lists the whole store.
#[derive(Clone)]
pub(crate) struct Tab {
    source: Source,
    /// Whether this tab takes the lock over instead of asking for it.
    taking: Arc<AtomicBool>,
    /// At which of the coming listings of the whole store another tab takes the lock; 0: none.
    taken_at: Arc<AtomicUsize>,
    /// Whether another tab takes the lock as this one next reads its connections.
    taken_at_connections: Arc<AtomicBool>,
    /// Whether the next guard of this tab never learns that its lock was taken.
    pub(crate) unaware: Arc<AtomicBool>,
    /// What happens at that listing instead, when it is set.
    meanwhile: Arc<Mutex<Option<Happening>>>,
    /// Whether each answer of the browser takes a turn, and does not say when it is there.
    slow: Arc<AtomicBool>,
    /// Who waits for an answer.
    waiting: Arc<Mutex<Vec<std::task::Waker>>>,
    /// Whether the browser closed the database behind this tab.
    pub(crate) shut: Arc<AtomicBool>,
    /// The guard of the tab that took it.
    other: Arc<Mutex<Option<Box<dyn InstanceGuard>>>>,
}

/// A guard that is told nothing.
struct Unaware;

impl InstanceGuard for Unaware {}

impl Tab {
    pub(crate) fn new(source: &Source) -> Self {
        Self {
            source: source.clone(),
            taking: Arc::new(AtomicBool::new(false)),
            taken_at: Arc::new(AtomicUsize::new(0)),
            taken_at_connections: Arc::new(AtomicBool::new(false)),
            unaware: Arc::new(AtomicBool::new(false)),
            meanwhile: Arc::new(Mutex::new(None)),
            slow: Arc::new(AtomicBool::new(false)),
            waiting: Arc::default(),
            shut: Arc::default(),
            other: Arc::new(Mutex::new(None)),
        }
    }

    fn rig(&self) -> Rig {
        rig_through(
            &self.source,
            Arc::new(self.clone()),
            Fencing::Epoch,
            &FakeLogSink::new(),
        )
    }

    /// `answer`, what it stands for being done already, after a turn when this tab is slow.
    fn paced<'a, T: Send + 'a>(&self, answer: BoxFuture<'a, T>) -> BoxFuture<'a, T> {
        let mut waits = self.slow.load(Ordering::SeqCst);
        let waiting = Arc::clone(&self.waiting);
        Box::pin(async move {
            std::future::poll_fn(|context| {
                if std::mem::take(&mut waits) {
                    waiting.lock().unwrap().push(context.waker().clone());
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            })
            .await;
            answer.await
        })
    }

    /// The browser answers what it was asked, and from now on at once.
    fn answers(&self) {
        self.slow.store(false, Ordering::SeqCst);
        self.answers_once();
    }

    /// The browser answers what it was asked so far.
    fn answers_once(&self) {
        for waiting in self.waiting.lock().unwrap().drain(..) {
            waiting.wake();
        }
    }

    /// Another tab takes the lock.
    pub(crate) fn is_taken(&self) {
        *self.other.lock().unwrap() = Some(self.source.lock.take_over());
    }

    /// The browser closes the database behind this tab and deletes it with its keys, as when the
    /// user clears the site's data. A database opened anew would be a new, empty one.
    fn is_cleared(&self) {
        self.shut.store(true, Ordering::SeqCst);
        block_on(self.source.kv.destroy()).unwrap().unwrap();
        block_on(self.source.keys.erase()).unwrap().unwrap();
    }

    /// `answer`, or the error of a database that the browser closed.
    fn unless_shut<'a, T: Send + 'a>(
        &self,
        answer: impl FnOnce() -> BoxFuture<'a, Result<T, Error>>,
    ) -> BoxFuture<'a, Result<T, Error>> {
        if self.is_closed() {
            Box::pin(async { Err(firecraft_ports::kv::store_closed()) })
        } else {
            answer()
        }
    }

    /// The other tab is closed.
    pub(crate) fn is_free(&self) {
        *self.other.lock().unwrap() = None;
    }
}

impl StoreSource for Tab {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        if self.unaware.swap(false, Ordering::SeqCst) {
            Box::pin(async { Ok(Some(Box::new(Unaware) as Box<dyn InstanceGuard>)) })
        } else if self.taking.load(Ordering::SeqCst) {
            let guard = self.source.lock.take_over();
            Box::pin(async move { Ok(Some(guard)) })
        } else {
            self.paced(self.source.lock.try_acquire())
        }
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        self.source.kv_opened.fetch_add(1, Ordering::SeqCst);
        self.shut.store(false, Ordering::SeqCst);
        let kv: Arc<dyn KvStore> = Arc::new(self.clone());
        self.paced(Box::pin(async move { Ok(kv) }))
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        self.source.key_protector()
    }
}

impl KvStore for Tab {
    fn get(&self, table: Table, key: &[u8]) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        self.unless_shut(|| self.paced(self.source.kv.get(table, key)))
    }

    fn scan(
        &self,
        table: Table,
        range: KeyRange,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<KvEntry>, Error>> {
        if self.is_closed() {
            return self.unless_shut(|| self.source.kv.scan(table, range, limit));
        }
        let whole = range == KeyRange::all();
        let connections = matches!(
            &range.start,
            std::ops::Bound::Included(start) if start.starts_with(b"connections/")
        );
        if connections && self.taken_at_connections.swap(false, Ordering::SeqCst) {
            self.is_taken();
        }
        let page = self.source.kv.scan(table, range, limit);
        if whole && self.taken_at.load(Ordering::SeqCst) > 0 {
            let before = self.taken_at.fetch_sub(1, Ordering::SeqCst);
            if before == 1 {
                let meanwhile = self.meanwhile.lock().unwrap().take();
                match meanwhile {
                    Some(happens) => happens(),
                    None => self.is_taken(),
                }
            }
        }
        self.paced(page)
    }

    fn write(&self, batch: WriteBatch) -> BoxFuture<'_, Result<(), Error>> {
        self.unless_shut(|| self.paced(self.source.kv.write(batch)))
    }

    fn is_closed(&self) -> bool {
        self.shut.load(Ordering::SeqCst)
    }

    fn make_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        self.paced(self.source.kv.make_backup(require))
    }

    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>> {
        self.paced(self.source.kv.has_backup())
    }

    fn remove_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        self.paced(self.source.kv.remove_backup(require))
    }

    fn destroy(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.paced(self.source.kv.destroy())
    }
}

/// A tab whose lock another tab took lets go of the store and tells the interface so without
/// being asked; opening it asks for the lock again, and a takeover takes it back (ARC-045).
#[test]
fn a_tab_that_lost_the_store_says_so_and_asks_for_the_lock_again() {
    covers!("ARC-045");
    let tab = Tab::new(&new_source());
    let rig = tab.rig();
    let ready = block_on(rig.engine.open_store());
    assert_eq!(ready, Some(StoreState::Ready { created: true }));
    rig.spawner.run_until_stalled();
    let _ = rig.engine.take_changes();
    let notified = rig.notified.load(Ordering::SeqCst);

    tab.is_taken();
    rig.spawner.run_until_stalled();
    assert_eq!(rig.engine.store_state(), StoreState::HeldElsewhere);
    assert!(rig.engine.take_changes().store, "the interface is told");
    assert!(rig.notified.load(Ordering::SeqCst) > notified);

    let held = block_on(rig.engine.open_store());
    assert_eq!(held, Some(StoreState::HeldElsewhere));
    let error = rig.run("settings.get", &json!({})).unwrap_err();
    assert_eq!(error.code(), STORE_UNAVAILABLE);
    assert_eq!(text_fact(&error, "state"), Some("held_elsewhere"));

    // Taking over takes the lock from the other tab, and this one is watched as before.
    tab.taking.store(true, Ordering::SeqCst);
    let back = block_on(rig.engine.open_store());
    assert_eq!(back, Some(StoreState::Ready { created: false }));
    let theirs = tab.other.lock().unwrap().as_ref().unwrap().lost();
    assert!(block_on(theirs).is_some(), "the other tab lost the lock");
    rig.run("settings.get", &json!({})).unwrap();
    tab.is_taken();
    rig.spawner.run_until_stalled();
    assert_eq!(rig.engine.store_state(), StoreState::HeldElsewhere);
}

/// A tab whose database the browser closed, as when the site's data is cleared, says so at the next
/// use of the store and opens no other in its place, whatever is asked of it: nothing it still
/// holds reaches a new, empty store. A tab loaded again opens a new one (LOC-069).
#[test]
fn a_store_the_browser_closed_stays_closed_until_the_page_is_loaded_again() {
    covers!("LOC-069");
    let source = new_source();
    seed(&source, 1, &[other_credential()]);
    let tab = Tab::new(&source);
    let rig = tab.rig();
    let dark = json!({"key": "appearance.theme", "value": "dark"});
    rig.run("settings.set", &dark).unwrap();
    let opened = source.kv_opened.load(Ordering::SeqCst);
    rig.spawner.run_until_stalled();
    let _ = rig.engine.take_changes();

    tab.is_cleared();
    let shut = |state: &StoreState| {
        matches!(state, StoreState::Failed { error }
            if error.code() == firecraft_ports::kv::STORE_CLOSED)
    };
    for (id, params, confirm) in [
        ("settings.set", dark.clone(), None),
        ("settings.get", json!({}), None),
        ("data.erase_all", json!({}), Some("erase")),
    ] {
        let error = rig.run_as(Caller::Cli, id, &params, confirm).unwrap_err();
        assert_eq!(error.code(), STORE_UNAVAILABLE, "{id}");
        assert_eq!(text_fact(&error, "cause"), Some("store.closed"), "{id}");
        assert!(shut(&rig.engine.store_state()), "{id}");
        assert!(shut(&block_on(rig.engine.open_store()).unwrap()), "{id}");
    }
    let changes = rig.engine.take_changes();
    assert!(changes.store && changes.connections.reloaded, "it is told");
    rig.spawner.run_until_stalled();
    assert_eq!(source.kv_opened.load(Ordering::SeqCst), opened);
    assert_eq!(rig.entries(), 0, "nothing was written");
    assert!(source.lock.is_held());

    drop(rig);
    let loaded = Tab::new(&source).rig();
    let state = block_on(loaded.engine.open_store());
    assert_eq!(state, Some(StoreState::Ready { created: true }));
    assert_ne!(loaded.setting("appearance.theme"), json!("dark"));
}

/// Opening looks at the lock itself: it does not need the task that waits for its loss to have
/// run (ARC-045).
#[test]
fn opening_never_takes_a_lost_lock_for_a_held_one() {
    covers!("ARC-045");
    let tab = Tab::new(&new_source());
    let rig = tab.rig();
    block_on(rig.engine.open_store()).unwrap();
    tab.is_taken();
    let held = block_on(rig.engine.open_store());
    assert_eq!(held, Some(StoreState::HeldElsewhere));
    tab.is_free();
    let ready = block_on(rig.engine.open_store());
    assert_eq!(ready, Some(StoreState::Ready { created: false }));
}

/// A tab that loses the lock while it is opening takes the epoch from nobody: where it can still
/// tell, it does not open the store, and where it raised the epoch already, the tab that holds the
/// lock opens the store anew at its next use. Neither goes on to disturb the other (ARC-045).
#[test]
fn a_tab_robbed_while_it_opens_leaves_the_store_to_the_tab_that_holds_it() {
    covers!("ARC-045");
    let set = |rig: &Rig, theme: &str| {
        let theme = json!({"key": "appearance.theme", "value": theme});
        rig.run("settings.set", &theme)
    };
    // The first tab lists the store once itself, then the store does as it opens, before it reads
    // the epoch.
    for (taken_at, refused) in [(1, false), (2, true)] {
        let source = new_source();
        seed(&source, 1, &[other_credential()]);
        let (first_tab, second_tab) = (Tab::new(&source), Tab::new(&source));
        second_tab.taking.store(true, Ordering::SeqCst);
        let (first, second) = (first_tab.rig(), second_tab.rig());
        let opened = Arc::new(Mutex::new(None));
        let (engine, seen) = (second.engine.clone(), Arc::clone(&opened));
        *first_tab.meanwhile.lock().unwrap() = Some(Box::new(move || {
            *seen.lock().unwrap() = block_on(engine.open_store());
        }));
        first_tab.taken_at.store(taken_at, Ordering::SeqCst);
        let state = block_on(first.engine.open_store());
        assert_eq!(state, Some(StoreState::HeldElsewhere), "at {taken_at}");
        assert_eq!(first.engine.store_state(), StoreState::HeldElsewhere);
        let ready = StoreState::Ready { created: false };
        assert_eq!(*opened.lock().unwrap(), Some(ready.clone()));

        // From here the second tab asks for the lock as any tab does.
        second_tab.taking.store(false, Ordering::SeqCst);
        let written = set(&second, "dark");
        if refused {
            let error = written.unwrap_err();
            assert_eq!(error.code(), firecraft_store::errors::STORE_LOST);
            assert_eq!(block_on(second.engine.open_store()), Some(ready.clone()));
        } else {
            written.unwrap();
        }
        // The first tab, used again and again, asks for the lock and gets it not.
        for theme in ["light", "dark", "light"] {
            let error = set(&first, theme).unwrap_err();
            assert_eq!(text_fact(&error, "state"), Some("held_elsewhere"));
            let state = block_on(first.engine.open_store());
            assert_eq!(state, Some(StoreState::HeldElsewhere));
            set(&second, theme).unwrap();
        }
        assert_eq!(second.engine.store_state(), ready);
    }
}

/// A tab robbed at the very end of its opening does not say that it is ready (ARC-045).
#[test]
fn a_tab_robbed_as_it_reads_its_connections_is_not_ready() {
    covers!("ARC-045");
    let source = new_source();
    seed(&source, 1, &[other_credential()]);
    let tab = Tab::new(&source);
    let rig = tab.rig();
    tab.taken_at_connections.store(true, Ordering::SeqCst);
    let state = block_on(rig.engine.open_store());
    assert!(tab.other.lock().unwrap().is_some(), "the lock was taken");
    assert_eq!(state, Some(StoreState::HeldElsewhere));
}

/// A command that needs the store opens it anew too, without the interface asking for it; and a
/// tab whose epoch another tab holds, and which does not know that it lost the lock, does not take
/// the epoch back but learns that the lock is not its own (ARC-045).
#[test]
fn a_refused_change_closes_the_store_and_the_lock_is_asked_for_anew() {
    covers!("ARC-045");
    let source = new_source();
    let tab = Tab::new(&source);
    let rig = tab.rig();
    block_on(rig.engine.open_store()).unwrap();
    let raise = || {
        let ports = firecraft_store::Ports {
            kv: Arc::new(source.kv.clone()),
            keys: Arc::new(source.keys.clone()),
            random: Arc::new(FakeRandom::with_seed(23)),
            clock: Arc::new(FakeClock::default()),
        };
        block_on(Store::open(ports, &FAMILIES, Fencing::Epoch))
            .unwrap()
            .unwrap()
    };
    let dark = json!({"key": "appearance.theme", "value": "dark"});
    for _ in 0..3 {
        drop(raise());
        let lost = rig.run("settings.set", &dark).unwrap_err();
        assert_eq!(lost.code(), firecraft_store::errors::STORE_LOST);
        rig.run("settings.set", &dark).unwrap();
    }
    assert!(source.lock.is_held());

    // Another tab took the lock and the epoch, and this one has not been told.
    drop(rig);
    let tab = Tab::new(&source);
    tab.unaware.store(true, Ordering::SeqCst);
    let rig = tab.rig();
    block_on(rig.engine.open_store()).unwrap();
    tab.is_taken();
    let mut holder = raise();
    let lost = rig.run("settings.set", &dark).unwrap_err();
    assert_eq!(lost.code(), firecraft_store::errors::STORE_LOST);
    let refused = rig.run("settings.set", &dark).unwrap_err();
    assert_eq!(text_fact(&refused, "state"), Some("held_elsewhere"));
    assert_eq!(rig.engine.store_state(), StoreState::HeldElsewhere);
    let written = block_on(holder.put::<crate::settings::SettingsFamily>(
        RecordKey::Natural(Vec::new()),
        settings_record(&[("appearance.theme", json!("light"))]),
    ));
    written.unwrap().unwrap();
}

/// Another tab raises the epoch of `source`.
fn raise_epoch(source: &Source) {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(23)),
        clock: Arc::new(FakeClock::default()),
    };
    let opened = block_on(Store::open(ports, &FAMILIES, Fencing::Epoch));
    drop(opened.unwrap().unwrap());
}

/// An opening whose caller is dropped at any point goes on, and the next use waits for it. Where no
/// task takes it, as in a program that ends, the store is left closed and the next use opens it.
/// So it is for the first opening, one that migrates a store of an earlier build, and one after a
/// refused change (ARC-045, LOC-021).
#[test]
fn an_opening_dropped_at_any_point_goes_on_or_is_begun_anew_by_the_next_use() {
    covers!("ARC-045", "LOC-021");
    let dark = json!({"key": "appearance.theme", "value": "dark"});
    let families = |rig: &Rig| rig.run("data.summary", &json!({})).unwrap()["families"].clone();
    let cases = ["first", "migrating", "again"];
    for (case, goes_on) in cases
        .into_iter()
        .flat_map(|case| [(case, true), (case, false)])
    {
        let prepared = || {
            let source = if case == "migrating" {
                m1_source()
            } else {
                new_source()
            };
            let tab = Tab::new(&source);
            let rig = tab.rig();
            if case == "again" {
                block_on(rig.engine.open_store()).unwrap();
                raise_epoch(&source);
                rig.run("settings.set", &dark).unwrap_err();
            }
            (tab, rig)
        };
        let (_, whole) = prepared();
        whole.run("settings.set", &dark).unwrap();
        let expected = families(&whole);

        let mut turns = 0;
        for turn in 0.. {
            turns = turn;
            let (tab, rig) = prepared();
            tab.slow.store(true, Ordering::SeqCst);
            let mut opening = Box::pin(rig.engine.open_store());
            let mut task = std::task::Context::from_waker(std::task::Waker::noop());
            let ended = (0..=turn).any(|_| opening.as_mut().poll(&mut task).is_ready());
            if ended {
                break;
            }
            assert_eq!(rig.engine.store_state(), StoreState::Opening);
            if !goes_on {
                let refused = firecraft_model::error_code!("test.shutting_down");
                let refused = Error::new(Category::Internal, refused);
                rig.spawner.faults().fail_next(FakeSpawner::SPAWN, refused);
            }
            drop(opening);
            tab.slow.store(false, Ordering::SeqCst);
            let at = format!("{case}, dropped at turn {turn}, goes on: {goes_on}");
            let left = rig.engine.store_state();
            if goes_on {
                assert_eq!(left, StoreState::Opening, "{at}");
                rig.spawner.run_until_stalled();
                assert!(rig.engine.store_state().is_open(), "{at}");
            } else {
                assert_eq!(left, StoreState::Closed, "{at}");
            }
            rig.run("settings.set", &dark).expect(&at);
            assert!(rig.engine.store_state().is_open(), "{at}");
            assert!(tab.source.lock.is_held(), "{at}");
            assert_eq!(rig.setting("appearance.theme"), "dark", "{at}");
            assert_eq!(families(&rig), expected, "{at}");
        }
        assert!(turns > 5, "{case}: {turns} turns");
    }
}

/// Cancelling the command that opens the store ends it at once although the opening hangs, and so
/// does ending the program; the next command waits for that opening. One during which another tab
/// took the lock says where the store is (ARC-037, ARC-045).
#[test]
fn a_cancelled_command_leaves_its_opening_to_the_next() {
    covers!("ARC-045", "ARC-037");
    let dark = json!({"key": "appearance.theme", "value": "dark"});
    for taken in [false, true] {
        let tab = Tab::new(&new_source());
        let rig = tab.rig();
        tab.slow.store(true, Ordering::SeqCst);
        let mut opening = Box::pin(rig.engine.open_store());
        let mut task = std::task::Context::from_waker(std::task::Waker::noop());
        for _ in 0..4 {
            assert!(opening.as_mut().poll(&mut task).is_pending());
        }
        assert!(tab.source.lock.is_held(), "the lock was granted");
        if taken {
            tab.is_taken();
            drop(opening);
            tab.answers();
            rig.spawner.run_until_stalled();
            assert_eq!(rig.engine.store_state(), StoreState::HeldElsewhere);
            continue;
        }
        drop(opening);
        tab.answers();
        rig.spawner.run_until_stalled();
        assert!(rig.engine.store_state().is_open());

        let tab = Tab::new(&new_source());
        let rig = tab.rig();
        tab.slow.store(true, Ordering::SeqCst);
        let interface = rig.engine.by(Caller::Interface);
        let mut setting = interface.invoke("settings.set", &dark);
        rig.spawner.run_until_stalled();
        assert_eq!(rig.engine.store_state(), StoreState::Opening);
        setting.cancel();
        assert!(!setting.canceller().goes_on(), "nothing is saved yet");
        rig.spawner.run_until_stalled();
        let ended = block_on(setting.outcome()).unwrap().unwrap_err();
        assert_eq!(ended.code(), crate::CANCELLED);
        assert_eq!(rig.engine.store_state(), StoreState::Opening);
        block_on(rig.engine.finish()).expect("the end of the program waits for no opening");
        let mut next = interface.invoke("settings.set", &dark);
        rig.spawner.run_until_stalled();
        assert!(!next.is_ended());
        tab.answers();
        rig.spawner.run_until_stalled();
        block_on(next.outcome()).unwrap().unwrap();
        assert!(rig.engine.store_state().is_open());
    }
}

/// An erasure that has begun ends although it is cancelled, and says what it did: the removal of
/// the key may be under way and would otherwise meet a store that is used again (SEC-092).
#[test]
fn an_erasure_that_has_begun_is_not_dropped_by_a_cancel() {
    covers!("SEC-092");
    let source = new_source();
    seed(&source, 3, &[other_credential()]);
    let tab = Tab::new(&source);
    let rig = tab.rig();
    block_on(rig.engine.open_store()).unwrap();
    tab.slow.store(true, Ordering::SeqCst);
    let confirmed = Options {
        confirm: Some("erase".to_owned()),
    };
    let interface = rig.engine.by(Caller::Interface);
    let mut erasure = interface.invoke_with("data.erase_all", &json!({}), confirmed);
    // The confirmation reads the store before the erasure begins with the key.
    let ready = firecraft_ports::DeviceKeyState::Ready;
    while block_on(source.keys.state()).unwrap().unwrap() == ready {
        assert!(!erasure.is_ended());
        rig.spawner.run_until_stalled();
        tab.answers_once();
    }
    rig.spawner.run_until_stalled();
    let canceller = erasure.canceller();
    canceller.cancel();
    rig.spawner.run_until_stalled();
    assert!(!erasure.is_ended());
    assert!(canceller.goes_on(), "whoever cancelled can say so");
    tab.answers();
    rig.spawner.run_until_stalled();
    assert!(!canceller.goes_on());
    block_on(erasure.outcome()).unwrap().unwrap();
    assert_eq!(source.kv.len(RECORDS), 0);
    assert_eq!(rig.engine.store_state(), StoreState::Closed);
}

/// No epoch fences an erasure, so a tab that lost the store is refused it before it deletes a
/// key or a record of the tab that holds the lock (ARC-045, SEC-092).
#[test]
fn a_tab_that_lost_the_store_erases_nothing() {
    covers!("ARC-045", "SEC-092");
    let source = new_source();
    seed(&source, 3, &[other_credential()]);
    let tab = Tab::new(&source);
    let rig = tab.rig();
    block_on(rig.engine.open_store()).unwrap();
    let before = source.kv.entries(RECORDS);
    tab.is_taken();
    let error = rig
        .confirmed("data.erase_all", &json!({}), "erase")
        .unwrap_err();
    assert_eq!(error.code(), STORE_UNAVAILABLE);
    assert_eq!(text_fact(&error, "state"), Some("held_elsewhere"));
    assert_eq!(source.kv.entries(RECORDS), before);
    assert_eq!(source.kv.destroyed(), 0);
    let keys = block_on(source.keys.state()).unwrap().unwrap();
    assert_eq!(keys, firecraft_ports::DeviceKeyState::Ready);
}

/// An erasure asks for the lock again before each deletion: from the moment another tab took it,
/// nothing more goes, neither a batch of records nor the store's files (ARC-045, SEC-092).
#[test]
fn an_erasure_ends_when_another_tab_takes_the_store() {
    covers!("ARC-045", "SEC-092");
    // The records go in two batches: taken before the first, the second, and the files.
    for (taken_at, batches) in [(1, 0), (2, 1), (3, 2)] {
        let source = new_source();
        seed(&source, 300, &[other_credential()]);
        assert_eq!(source.kv.len(RECORDS).div_ceil(256), 2);
        let tab = Tab::new(&source);
        let rig = tab.rig();
        block_on(rig.engine.open_store()).unwrap();
        let committed = source.kv.committed();
        tab.taken_at.store(taken_at, Ordering::SeqCst);
        let error = rig
            .confirmed("data.erase_all", &json!({}), "erase")
            .unwrap_err();
        assert_eq!(error.code(), STORE_UNAVAILABLE, "taken at {taken_at}");
        assert_eq!(text_fact(&error, "state"), Some("held_elsewhere"));
        assert_eq!(
            source.kv.committed().checked_sub(committed),
            Some(batches),
            "taken at {taken_at}"
        );
        assert_eq!(source.kv.destroyed(), 0, "taken at {taken_at}");
        assert_eq!(rig.engine.store_state(), StoreState::HeldElsewhere);
    }
}

/// Clearing a family is the store's own clearing: where the store keeps a second instance out by
/// its epoch (the web), a tab that lost the store deletes nothing, and the tab that holds it
/// clears the family in one batch and keeps the family's pointer record, with its count
/// (LOC-042, ARC-045, LOC-012).
#[test]
fn clearing_is_fenced_by_the_epoch_and_keeps_the_family_s_pointer() {
    covers!("LOC-042", "ARC-045", "LOC-012");
    let source = new_source();
    seed(&source, 2, &[other_credential()]);
    let first = rig_fenced(&source, Fencing::Epoch);
    block_on(first.engine.open_store()).unwrap();
    // A second tab, with a lock of its own, takes the store over.
    let other_tab = Source {
        lock: FakeInstanceLock::new(),
        ..source.clone()
    };
    let second = rig_fenced(&other_tab, Fencing::Epoch);
    block_on(second.engine.open_store()).unwrap();
    let before = source.kv.entries(RECORDS);
    let lost = first
        .confirmed(
            "data.clear",
            &json!({"family": "connections"}),
            "connections",
        )
        .unwrap_err();
    assert_eq!(lost.code(), firecraft_store::errors::STORE_LOST);
    assert_eq!(source.kv.entries(RECORDS), before, "nothing was deleted");
    let committed = source.kv.committed();
    let cleared = second
        .confirmed(
            "data.clear",
            &json!({"family": "connections"}),
            "connections",
        )
        .unwrap();
    assert_eq!(cleared["removed"], 2);
    assert_eq!(
        Some(source.kv.committed()),
        committed.checked_add(1),
        "one batch"
    );
    let keys: Vec<String> = source
        .kv
        .entries(RECORDS)
        .into_iter()
        .map(|(key, _)| String::from_utf8(key).unwrap())
        .collect();
    assert!(!keys.iter().any(|key| key.starts_with("connections/")));
    assert!(
        keys.iter()
            .any(|key| key.starts_with("_meta/g") && key.ends_with("/current/connections")),
        "{keys:?}"
    );
    assert!(keys.iter().any(|key| key.starts_with("credentials/")));
}

/// A family the store refuses, here one written by a newer build, is left untouched by
/// `data.clear` (LOC-023, LOC-042).
#[test]
fn clearing_leaves_a_refused_family_untouched() {
    covers!("LOC-023", "LOC-042");
    let source = new_source();
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(3)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(async {
        let families = [SETTINGS, NewerConnections::SPEC, CREDENTIALS];
        let mut store = firecraft_store::Store::open(ports, &families, Fencing::Exclusive)
            .await
            .unwrap();
        store
            .put::<NewerConnections>(
                firecraft_store::RecordKey::Natural(
                    b"00000000-0000-4000-8000-000000000001".to_vec(),
                ),
                json!({"name": "demo-project"}),
            )
            .await
            .unwrap();
    });
    let rig = rig_on(&source);
    let before = source.kv.entries(RECORDS);
    let refused = rig
        .confirmed(
            "data.clear",
            &json!({"family": "connections"}),
            "connections",
        )
        .unwrap_err();
    assert_eq!(refused.code(), firecraft_store::errors::FAMILY_REFUSED);
    assert_eq!(source.kv.entries(RECORDS), before, "nothing was deleted");
}

/// Clearing the credentials, or erasing everything, while a Google sign-in is stored says that
/// it is not revoked at Google and names the page where the user removes the access (LOC-002,
/// SEC-092, KC-387).
#[test]
fn deleting_a_google_sign_in_says_it_is_not_revoked_and_where_to_revoke_it() {
    covers!("SEC-092");
    let source = new_source();
    seed(&source, 0, &[google_sign_in(), other_credential()]);
    let rig = rig_on(&source);
    block_on(rig.engine.open_store()).unwrap();
    for (id, params) in [
        ("data.clear", json!({"family": "credentials"})),
        ("data.erase_all", json!({})),
    ] {
        let error = rig.run(id, &params).unwrap_err();
        assert_eq!(error.code(), CONFIRMATION_REQUIRED);
        assert_eq!(
            fact(&error, "google_sign_ins"),
            Some(FactValue::Unsigned(1))
        );
        assert_eq!(
            text_fact(&error, "revoke_at"),
            Some("https://myaccount.google.com/permissions")
        );
        assert_eq!(
            fact(&error, "revoked_at_google"),
            Some(FactValue::Flag(false))
        );
    }
    // Without a Google sign-in, the statement names none and no page.
    let plain = rig_on(&new_source());
    let error = plain
        .run("data.clear", &json!({"family": "credentials"}))
        .unwrap_err();
    assert_eq!(
        fact(&error, "google_sign_ins"),
        Some(FactValue::Unsigned(0))
    );
    assert_eq!(fact(&error, "revoke_at"), None);
    // While the store is not open, nobody can tell: the page is named.
    let closed = rig_on(&source);
    let error = closed.run("data.erase_all", &json!({})).unwrap_err();
    assert_eq!(
        fact(&error, "google_sign_ins_unknown"),
        Some(FactValue::Flag(true))
    );
    assert!(text_fact(&error, "revoke_at").is_some());
}

/// Erasing removes the keys first and the store after them: interrupted after any batch, what
/// is left cannot be read, the next start says so, and erasing again finishes (SEC-092).
#[test]
fn an_erasure_interrupted_after_any_step_leaves_nothing_readable_and_can_be_finished() {
    covers!("SEC-092");
    // More records than one batch deletes, so that the store goes in several steps.
    let connections = 300;
    // Two batches delete the store: cut before the first and before the second.
    for cut in 0..2 {
        let source = new_source();
        seed(&source, connections, &[other_credential()]);
        assert_eq!(source.kv.len(RECORDS).div_ceil(256), 2);
        let rig = rig_on(&source);
        block_on(rig.engine.open_store()).unwrap();
        let created = source.keys.created();
        source.kv.cut_after(cut);
        let error = rig.confirmed("data.erase_all", &json!({}), "erase");
        assert!(error.is_err(), "cut after {cut} batches");
        assert!(
            !block_on(source.keys.state())
                .unwrap()
                .unwrap()
                .eq(&firecraft_ports::DeviceKeyState::Ready)
        );
        assert_eq!(source.keys.created(), created, "no key made");
        source.kv.restore();
        drop(rig);
        // The next start: the saved data cannot be read, and nothing was changed by opening.
        let next = rig_on(&source);
        let left = source.kv.entries(RECORDS);
        assert!(!left.is_empty());
        let state = block_on(next.engine.open_store()).unwrap();
        assert!(
            matches!(state, StoreState::KeyUnreadable { .. }),
            "{state:?}"
        );
        assert_eq!(source.kv.entries(RECORDS), left);
        next.confirmed("data.erase_all", &json!({}), "erase")
            .unwrap();
        assert_eq!(next.entries(), 0);
        assert!(!block_on(source.kv.has_backup()).unwrap().unwrap());
    }
}

// ----- callers and the safety gate -----------------------------------------------------------

/// Commands that change settings or require a confirmation are interactive-only, and a script,
/// an automation client or the assistant is refused them (ARC-039).
#[test]
fn interactive_only_commands_are_refused_to_other_callers() {
    covers!("ARC-039");
    let rig = rig();
    let registry = rig.engine.registry();
    let changes_settings = ["settings.set", "settings.reset", "settings.import"];
    for spec in registry.specs() {
        let meta = spec.meta();
        if meta.confirm == Confirm::Required && meta.effect == Effect::Local {
            assert!(meta.interactive_only, "{} requires a confirmation", meta.id);
        }
        if changes_settings.contains(&meta.id.as_str()) {
            assert!(meta.interactive_only, "{} changes settings", meta.id);
        }
    }
    for caller in [Caller::Script, Caller::Automation, Caller::Assistant] {
        // The daily retention pass waits on its task once the store is open (LOC-032).
        let waiting = rig.spawner.pending();
        let mut invocation = rig.engine.by(caller).invoke(
            "settings.set",
            &json!({"key": "appearance.theme", "value": "dark"}),
        );
        // Refused before anything is spawned: the refusal is the only event.
        assert_eq!(rig.spawner.pending(), waiting);
        let Some(Event::Failed(error)) = invocation.try_next() else {
            panic!("refused at once");
        };
        assert_eq!(error.code(), crate::safety::INTERACTIVE_ONLY);
        assert!(invocation.try_next().is_none());
        // Reading is open to every caller.
        assert!(rig.run_as(caller, "settings.get", &json!({}), None).is_ok());
    }
    assert_eq!(rig.setting("appearance.theme"), json!("system"));
    for caller in [Caller::Interface, Caller::Cli] {
        rig.run_as(
            caller,
            "settings.set",
            &json!({"key": "appearance.theme", "value": "dark"}),
            None,
        )
        .unwrap();
    }
}

/// The test-only write command proves the gate: on a read-only connection its body never runs
/// and nothing is spawned; on a connection the engine does not know it is refused as well, once
/// on its task while the saved connections are still to be read and before anything is spawned
/// from then on; on a writable one it runs (ARC-033, SEC-050, QA-057).
#[test]
fn the_safety_gate_refuses_writes_to_a_read_only_connection_before_the_body_runs() {
    covers!("ARC-033", "SEC-050", "QA-057");
    let rig = rig();
    let probe = |caller| {
        let mut invocation = rig
            .engine
            .by(caller)
            .invoke("testkit.probes.write", &json!({"connection": "demo"}));
        // Less the daily retention pass, the usage history's writer and the watch over the
        // instance lock, which wait on their tasks once the store is open (LOC-032, PRD-051,
        // ARC-045).
        let waiting = if rig.engine.store_state().is_open() {
            3
        } else {
            0
        };
        let spawned = rig.spawner.pending().saturating_sub(waiting);
        rig.spawner.run_until_stalled();
        (spawned, block_on(invocation.outcome()).unwrap())
    };
    // The saved connections are not read yet, and the ID may be one of them: the invocation's
    // task reads them and passes the gate there, before the body.
    let (spawned, unknown) = probe(Caller::Cli);
    assert_eq!(spawned, 1, "judged on its task, after the store is read");
    assert_eq!(
        unknown.unwrap_err().code(),
        crate::safety::UNKNOWN_CONNECTION
    );
    let (spawned, unknown) = probe(Caller::Cli);
    assert_eq!(spawned, 0, "refused before anything is spawned");
    assert_eq!(
        unknown.unwrap_err().code(),
        crate::safety::UNKNOWN_CONNECTION
    );
    rig.engine
        .set_connection_marks("demo", Some(ConnectionMarks { read_only: true }));
    for caller in [Caller::Interface, Caller::Cli, Caller::Script] {
        let (spawned, refused) = probe(caller);
        assert_eq!(spawned, 0);
        let refused = refused.unwrap_err();
        assert_eq!(refused.code(), crate::safety::READ_ONLY);
        assert_eq!(refused.category(), Category::Permission);
        assert_eq!(text_fact(&refused, "rule"), Some("read_only"));
    }
    // The typed call passes the same gate.
    let mut typed = rig
        .engine
        .by(Caller::Interface)
        .call::<commands::probe::WriteProbe>(commands::probe::WriteProbeParams {
            connection: String::from("demo"),
            resource: None,
        });
    // Only the daily retention pass, the usage history's writer and the watch over the instance
    // lock wait on their tasks (LOC-032, PRD-051, ARC-045).
    assert_eq!(rig.spawner.pending(), 3);
    assert_eq!(
        block_on(typed.outcome()).unwrap().unwrap_err().code(),
        crate::safety::READ_ONLY
    );
    rig.engine
        .set_connection_marks("demo", Some(ConnectionMarks { read_only: false }));
    let (_, ran) = probe(Caller::Cli);
    // The first run of its body: none of the refused ones reached it.
    assert_eq!(ran.unwrap(), json!({"runs": 1}));
    // Local commands are outside the policy (spec 002, section 6).
    rig.engine
        .set_connection_marks("demo", Some(ConnectionMarks { read_only: true }));
    assert!(rig.run("settings.get", &json!({})).is_ok());
}

/// A write that comes before the saved connections are read is refused when the store cannot be
/// opened, with the store's own code and state, and its body never runs: nothing can then be told
/// of the connection, and no entry can be written (SEC-050, ARC-033, ARC-045). So it is, at once,
/// in a program that saves nothing (SEC-125).
#[test]
fn a_write_before_the_store_is_read_fails_with_the_stores_error_when_it_cannot_open() {
    covers!("SEC-050", "ARC-033", "SEC-125");
    let rig = rig();
    let other = block_on(rig.source.lock.try_acquire()).unwrap().unwrap();
    let write = json!({"connection": "demo"});
    let refused = rig.run("testkit.probes.write", &write).unwrap_err();
    assert_eq!(refused.code(), crate::safety::LOG_UNAVAILABLE);
    assert_eq!(text_fact(&refused, "cause"), Some("store.unavailable"));
    assert_eq!(text_fact(&refused, "state"), Some("held_elsewhere"));
    drop(other);
    // Once the other instance lets go and the store is tried again, it opens and holds no such
    // connection.
    assert!(block_on(rig.engine.open_store()).is_some_and(|state| state.is_open()));
    let unknown = rig.run("testkit.probes.write", &write).unwrap_err();
    assert_eq!(unknown.code(), crate::safety::UNKNOWN_CONNECTION);
    rig.engine
        .set_connection_marks("demo", Some(ConnectionMarks { read_only: false }));
    // The first run of the body: neither refusal reached it.
    assert_eq!(
        rig.run("testkit.probes.write", &write).unwrap(),
        json!({"runs": 1})
    );

    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(0));
    let engine = Engine::new(
        commands::registry(about()).unwrap(),
        Ports {
            spawner: Arc::new(spawner.clone()),
            clock: Arc::new(clock.clone()),
            logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock)),
        },
        None,
    );
    let mut invocation = engine
        .by(Caller::Cli)
        .invoke("testkit.probes.write", &write);
    assert_eq!(spawner.pending(), 0, "no store: refused at once");
    assert_eq!(
        block_on(invocation.outcome()).unwrap().unwrap_err().code(),
        crate::safety::LOG_UNAVAILABLE
    );
}

/// The interface is told what changed: a setting, the store's state, a cleared family.
#[test]
fn changes_are_recorded_for_the_interface_and_notify_it() {
    covers!("LOC-046");
    let rig = rig();
    assert!(rig.engine.take_changes().is_empty());
    let before = rig.notified.load(Ordering::SeqCst);
    rig.run(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    )
    .unwrap();
    let changes = rig.engine.take_changes();
    assert!(changes.settings && changes.store, "{changes:?}");
    assert!(rig.notified.load(Ordering::SeqCst) > before);
    assert_eq!(rig.engine.take_changes(), Changes::default());
    rig.confirmed("data.clear", &json!({"family": "settings"}), "settings")
        .unwrap();
    let changes = rig.engine.take_changes();
    assert!(changes.settings && changes.cleared.contains("settings"));
    assert_eq!(rig.setting("appearance.theme"), json!("system"));
}

/// Every new command needs the store as it says, so the CLI opens it only for those.
#[test]
fn each_command_says_what_it_needs_of_the_store() {
    covers!("LOC-017");
    let rig = rig();
    for spec in rig.engine.registry().specs() {
        let meta = spec.meta();
        let expected = match meta.id.as_str() {
            "app.info"
            | "testkit.probes.write"
            | "store.open"
            | "connections.google_client.check"
            | "connections.check_emulator_addresses"
            | "usage.session.get"
            | "usage.session.reset"
            // Answers from the session's counts where the store cannot be opened (PRD-051).
            | "usage.history.get"
            | "utilities.ids.generate"
            | "vault.status"
            | "vault.unlock" => StoreNeed::None,
            "data.erase_all" => StoreNeed::Ports,
            _ => StoreNeed::Open,
        };
        assert_eq!(meta.store, expected, "{}", meta.id);
    }
}

// ----- the erasure, step by step -----------------------------------------------------------------

/// What the erasure's adapters were asked, in order; and whether the keys refuse to go.
#[derive(Clone, Default)]
struct Steps(
    Arc<std::sync::Mutex<Vec<&'static str>>>,
    Arc<std::sync::atomic::AtomicBool>,
);

impl Steps {
    fn push(&self, step: &'static str) {
        let mut steps = self.0.lock().unwrap();
        // Several batches of deletions are one step.
        if steps.last() != Some(&step) {
            steps.push(step);
        }
    }

    fn taken(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }
}

/// The fake key protector, noting its erasure.
struct NotedKeys(FakeKeyProtector, Steps);

impl KeyProtector for NotedKeys {
    fn state(&self) -> BoxFuture<'_, Result<firecraft_ports::DeviceKeyState, Error>> {
        self.0.state()
    }
    fn create(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.0.create()
    }
    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.1.push("keys");
        if self.1.1.load(Ordering::SeqCst) {
            return Box::pin(async {
                Err(Error::new(
                    Category::Permission,
                    firecraft_model::error_code!("fake.keys.held"),
                ))
            });
        }
        self.0.erase()
    }
    fn prepare(&self, key: firecraft_ports::KeyId) -> BoxFuture<'_, Result<(), Error>> {
        self.0.prepare(key)
    }
    fn forget(
        &self,
        key: firecraft_ports::KeyId,
        require: Option<firecraft_ports::Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        self.0.forget(key, require)
    }
    fn retain(
        &self,
        family: Option<firecraft_ports::KeyFamily>,
        live: Vec<u32>,
        require: Option<firecraft_ports::Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        self.0.retain(family, live, require)
    }
    fn seal(
        &self,
        key: firecraft_ports::KeyId,
        nonce: [u8; firecraft_ports::keys::NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        self.0.seal(key, nonce, plaintext, associated_data)
    }
    fn open(
        &self,
        key: firecraft_ports::KeyId,
        nonce: [u8; firecraft_ports::keys::NONCE_LEN],
        sealed: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<SecretBytes, Error>> {
        self.0.open(key, nonce, sealed, associated_data)
    }
    fn keyed_hash(
        &self,
        family: firecraft_ports::KeyFamily,
        natural_key: &[u8],
    ) -> BoxFuture<'_, Result<[u8; 32], Error>> {
        self.0.keyed_hash(family, natural_key)
    }
}

/// The fake store, noting the batches that delete records and its removal.
struct NotedKv(FakeKvStore, Steps);

impl KvStore for NotedKv {
    fn get(
        &self,
        table: firecraft_ports::Table,
        key: &[u8],
    ) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        self.0.get(table, key)
    }
    fn scan(
        &self,
        table: firecraft_ports::Table,
        range: firecraft_ports::KeyRange,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<firecraft_ports::KvEntry>, Error>> {
        self.0.scan(table, range, limit)
    }
    fn write(&self, batch: firecraft_ports::WriteBatch) -> BoxFuture<'_, Result<(), Error>> {
        if batch
            .ops()
            .iter()
            .all(|op| matches!(op, firecraft_ports::WriteOp::Delete { .. }))
        {
            self.1.push("records");
        }
        self.0.write(batch)
    }
    fn make_backup(
        &self,
        require: Option<firecraft_ports::Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        self.0.make_backup(require)
    }
    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>> {
        self.0.has_backup()
    }
    fn remove_backup(
        &self,
        require: Option<firecraft_ports::Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        self.1.push("copy");
        self.0.remove_backup(require)
    }
    fn destroy(&self) -> BoxFuture<'_, Result<(), Error>> {
        // The adapter removes the database, then the copy (the port's contract).
        self.1.push("store");
        self.1.push("copy");
        self.0.destroy()
    }
}

/// The fake log, noting its erasure.
struct NotedLog(FakeLogSink, Steps);

impl firecraft_ports::LogSink for NotedLog {
    fn write(&self, entry: firecraft_ports::LogEntry) {
        self.0.write(entry);
    }
    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.1.push("logs");
        self.0.erase()
    }
}

/// The source of a store whose adapters note what the erasure asks of them.
#[derive(Clone)]
struct NotedSource(Source, Steps);

impl StoreSource for NotedSource {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        self.0.lock()
    }
    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        self.0.kv_opened.fetch_add(1, Ordering::SeqCst);
        let kv: Arc<dyn KvStore> = Arc::new(NotedKv(self.0.kv.clone(), self.1.clone()));
        Box::pin(async move { Ok(kv) })
    }
    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        self.0.keys_made.fetch_add(1, Ordering::SeqCst);
        Ok(Arc::new(NotedKeys(self.0.keys.clone(), self.1.clone())))
    }
}

/// An engine over `source` whose adapters and log note the erasure's steps in `steps`.
fn noted_rig(source: &Source, log: &FakeLogSink, steps: &Steps) -> Rig {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(
            Arc::new(NotedLog(log.clone(), steps.clone())),
            Arc::new(clock),
        ),
    };
    let store = StorePorts {
        source: Arc::new(NotedSource(source.clone(), steps.clone())),
        random: Arc::new(FakeRandom::with_seed(7)),
        clock: Arc::new(FakeClock::default()),
        fencing: Fencing::Exclusive,
        credentials: CredentialHome::Vault,
    };
    Rig {
        engine: Engine::with_store(
            commands::registry(about()).unwrap(),
            ports,
            Some(store),
            None,
        ),
        spawner,
        source: source.clone(),
        notified: Arc::new(AtomicUsize::new(0)),
    }
}

/// A store with settings, a connection and a copy kept from a migration, opened, with a line in
/// the log.
fn erasable() -> (Rig, FakeLogSink, Steps) {
    let source = new_source();
    seed(&source, 1, &[other_credential()]);
    let log = FakeLogSink::new();
    let steps = Steps::default();
    let rig = noted_rig(&source, &log, &steps);
    rig.run(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    )
    .unwrap();
    // A copy left as a migration that stopped would leave it; then only the erasure is noted.
    block_on(source.kv.make_backup(None)).unwrap().unwrap();
    steps.0.lock().unwrap().clear();
    firecraft_ports::LogSink::write(
        &log,
        firecraft_ports::LogEntry {
            time: UtcTime::EPOCH,
            record: firecraft_model::Record::new(
                firecraft_model::Level::Info,
                firecraft_model::text!("a line before the erasure"),
            ),
        },
    );
    assert!(!log.entries().is_empty());
    (rig, log, steps)
}

/// Whether the line logged before the erasure is still in the log.
fn logged_before(log: &FakeLogSink) -> bool {
    log.records()
        .iter()
        .any(|record| record.message() == "a line before the erasure")
}

/// The erasure removes, in this order, the keys, the records, the store itself, the copy kept
/// from a migration and the logs with the crash notes; it leaves the first-run state, without a
/// restart, and the instance lock held (SEC-092, LOC-042, SEC-043).
#[test]
fn erasing_removes_the_keys_the_records_the_store_the_copy_and_the_logs_in_that_order() {
    covers!("SEC-092", "SEC-043");
    let (rig, log, steps) = erasable();
    let _ = rig.engine.take_changes();
    rig.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert_eq!(
        steps.taken(),
        ["keys", "records", "store", "copy", "logs"],
        "the order of SEC-092"
    );
    assert_eq!(rig.source.kv.destroyed(), 1);
    assert_eq!(rig.entries(), 0);
    assert!(!block_on(rig.source.kv.has_backup()).unwrap().unwrap());
    // The log goes on: it starts with the note of the erasure, which has no fact.
    let records = log.records();
    assert!(!logged_before(&log), "{records:?}");
    assert_eq!(records[0].message(), "all data erased");
    assert!(records[0].facts().is_empty());
    // The first-run state: closed, nothing held, the lock still held.
    assert_eq!(rig.engine.store_state(), StoreState::Closed);
    assert!(rig.engine.take_changes().erased);
    assert!(rig.source.lock.is_held(), "the instance lock stays");
    let opened = rig.source.kv_opened.load(Ordering::SeqCst);
    assert_eq!(rig.setting("appearance.theme"), json!("system"));
    assert_eq!(
        rig.source.kv_opened.load(Ordering::SeqCst),
        opened.saturating_add(1),
        "a new store is opened"
    );
}

/// A store whose removal fails after its keys and records are gone fails the command with its
/// own error: nothing readable is left, the logs are still erased, and erasing again finishes
/// (SEC-092, LOC-016).
#[test]
fn a_store_that_cannot_be_removed_fails_the_erasure_with_its_own_error() {
    covers!("SEC-092", "LOC-016");
    let (rig, log, steps) = erasable();
    rig.source.kv.faults().fail_next(
        FakeKvStore::DESTROY,
        Error::new(
            Category::Permission,
            firecraft_model::error_code!("fake.kv.held"),
        ),
    );
    let error = rig
        .confirmed("data.erase_all", &json!({}), "erase")
        .unwrap_err();
    assert_eq!(error.code(), commands::data::STORE_NOT_REMOVED);
    assert_eq!(error.category(), Category::Permission);
    assert_eq!(steps.taken(), ["keys", "records", "store", "copy", "logs"]);
    assert_eq!(rig.entries(), 0, "nothing readable is left");
    assert_eq!(rig.source.kv.destroyed(), 0);
    assert!(!logged_before(&log), "the logs are erased all the same");
    rig.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert_eq!(rig.source.kv.destroyed(), 1);
}

/// A log that cannot be emptied fails the command with its own error, after the store is gone
/// (SEC-092, SEC-043).
#[test]
fn a_log_that_cannot_be_emptied_fails_the_erasure_with_its_own_error() {
    covers!("SEC-092", "SEC-043");
    let (rig, log, steps) = erasable();
    log.refuse_next_erase(Error::new(
        Category::Permission,
        firecraft_model::error_code!("fake.log.held"),
    ));
    let error = rig
        .confirmed("data.erase_all", &json!({}), "erase")
        .unwrap_err();
    assert_eq!(error.code(), commands::data::LOGS_NOT_REMOVED);
    assert_eq!(steps.taken(), ["keys", "records", "store", "copy", "logs"]);
    assert_eq!(rig.source.kv.destroyed(), 1, "the store is gone");
    assert!(logged_before(&log), "the log is as it was");
    rig.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert!(!logged_before(&log));
}

/// When the keys cannot be erased, nothing else is touched (SEC-092).
#[test]
fn keys_that_cannot_be_erased_stop_the_erasure_before_anything_else() {
    covers!("SEC-092");
    let (rig, log, steps) = erasable();
    let before = rig.entries();
    steps.1.store(true, Ordering::SeqCst);
    rig.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap_err();
    assert_eq!(steps.taken(), ["keys"]);
    assert_eq!(rig.entries(), before);
    assert_eq!(rig.source.kv.destroyed(), 0);
    assert!(logged_before(&log));
}
