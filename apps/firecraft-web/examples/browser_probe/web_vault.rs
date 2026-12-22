//! The passphrase of the web vault in a browser (SEC-078, SEC-129, SEC-130, ADR-0018): the app's
//! engine and adapters through a set, a reload, an unlock, a change and a removal, and the
//! adapters and the store on databases of the probe's own for what the app never does, such as a
//! cost no build writes, a wrapped key under another key's name and a batch cut short.

use std::sync::Arc;

use firecraft_engine::{Engine, Fencing, StoreState};
use firecraft_model::{Error, SecretBytes};
use firecraft_platform_web::indexeddb::{COPY_KEYS, COPY_RECORDS, DATABASE, KEYS, RECORDS};
use firecraft_platform_web::vault_web::wrap_vector;
use firecraft_platform_web::{BrowserClock, BrowserRandom, IndexedDbStore, WebKeyProtector};
use firecraft_ports::vault::{self, Cost, PASSPHRASE_RECORD, PassphraseRecord, SIGNER_PREFIX};
use firecraft_ports::{KeyFamily, KvStore, Unlocking, Vault, VaultState, shared};
use firecraft_store::keeping::{CredentialHome, Keeper};
use firecraft_store::records::{ConnectionRecord, Connections, Environment, Method, RecordId};
use firecraft_store::{FAMILIES, Family, FamilySpec, Found, Lookup, Store, migrations};
use js_sys::{Promise, Reflect, Uint8Array};
use serde_json::{Value, json};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};

use super::app::{
    describe, engine, lock_free, pause, ready, report, run, set_theme, theme, within,
};
use super::session::{Fetch, Mode, Spy, field, saved_forms, search_database, secrets};
use super::vault::{bytes_of, everything, member, put_key, raw_open};

/// The vector of the stored form (ADR-0018, decision 6).
const VECTOR: &str = include_str!("../../../../crates/store/tests/vectors/vault-v1.json");
pub(super) const PASS: &str = "synthetic passphrase one";
pub(super) const OTHER: &str = "synthetic passphrase two";
const WRONG: &str = "synthetic passphrase zero";
/// The connection of the probe's own databases.
const CONNECTION: &str = "3c1d2e4f-0000-4000-8000-000000000001";

pub(super) fn secret(text: &str) -> SecretBytes {
    SecretBytes::new(text.as_bytes().to_vec())
}

/// `outcome` as a step's: its value, or a failure that names the step.
pub(super) fn step<T>(what: &str, outcome: Result<T, Error>) -> Result<T, String> {
    outcome.map_err(|error| format!("{what}: {}", describe(&error)))
}

/// Fails unless `outcome` is an error with the code `code`.
pub(super) fn refused<T>(what: &str, outcome: Result<T, Error>, code: &str) -> Result<(), String> {
    match outcome {
        Ok(_) => Err(format!("{what} succeeded, not {code}")),
        Err(error) if error.code().as_str() == code => Ok(()),
        Err(error) => Err(format!("{what}: {}, not {code}", describe(&error))),
    }
}

fn wants(what: &str, found: &Value, wanted: &Value) -> Result<(), String> {
    if found == wanted {
        Ok(())
    } else {
        Err(format!("{what} is {found}, not {wanted}"))
    }
}

// ----- the stored form -------------------------------------------------------------------------

/// The vector of the stored form: Argon2id compiled to WebAssembly and WebCrypto's `wrapKey` make
/// the bytes the desktop's test makes, and what is kept unwraps under its own name alone.
#[wasm_bindgen]
pub fn web_vault_vector(_prefix: String) -> Promise {
    report(async move {
        let vector: Value =
            serde_json::from_str(VECTOR).map_err(|_| String::from("the vector is not JSON"))?;
        let text = |path: &str| {
            vector
                .pointer(path)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("the vector has no {path}"))
        };
        let iv = super::session::unhex(&text("/inputs/iv")?)
            .try_into()
            .map_err(|_| String::from("the vector's IV is not 12 bytes"))?;
        let name = text("/inputs/family_key_name")?;
        let (kept, there, moved) = step(
            "the vector",
            wrap_vector(
                &text("/inputs/passphrase")?,
                text("/outputs/record")?.as_bytes(),
                (&name, "family/settings/g1"),
                &super::session::unhex(&text("/inputs/family_key")?),
                iv,
            )
            .await,
        )?;
        let kept = firecraft_testkit::leaks::hex(&kept);
        let wanted = text("/outputs/kept")?;
        if kept != wanted {
            return Err(format!("the wrapped key is {kept}, not {wanted}"));
        }
        if !there || moved {
            return Err(format!(
                "it unwraps under its own name: {there}, under another: {moved}"
            ));
        }
        Ok(format!(
            "the wrapped key is the vector's {} bytes; it unwraps under {name} and under no \
             other name",
            wanted.len() / 2
        ))
    })
}

/// Normalization form C: a passphrase typed as letters and combining marks is the one typed as
/// composed letters, and a compatibility character is not the letters it looks like.
#[wasm_bindgen]
pub fn web_vault_nfc(_prefix: String) -> Promise {
    report(async move {
        let record = PassphraseRecord::new([7; 16]).text();
        let mut kept = Vec::new();
        for passphrase in [
            "caf\u{e9} \u{1e69}ynthetic fine",
            "cafe\u{301} s\u{307}\u{323}ynthetic fine",
            "caf\u{e9} \u{1e69}ynthetic \u{fb01}ne",
        ] {
            let (bytes, _, _) = step(
                "a passphrase outside ASCII",
                wrap_vector(
                    passphrase,
                    record.as_bytes(),
                    ("index", "meta/g1"),
                    &[9; 32],
                    [3; 12],
                )
                .await,
            )?;
            kept.push(bytes);
        }
        let [composed, decomposed, compatibility] = kept.as_slice() else {
            return Err(String::from(
                "three passphrases gave another number of keys",
            ));
        };
        if composed != decomposed {
            return Err(String::from(
                "the same passphrase in two forms gave two keys",
            ));
        }
        if composed == compatibility {
            return Err(String::from(
                "a compatibility character was taken for the letters it stands for",
            ));
        }
        Ok(String::from(
            "the composed and the decomposed form give one key, and a compatibility character \
             another",
        ))
    })
}

// ----- the app's engine across reloads ---------------------------------------------------------

/// The names in the object store `keys` of the database `name`, each with what is kept: its
/// bytes, or `None` for a key object that script cannot read.
pub(super) async fn kept_in(
    name: &str,
    store: &str,
) -> Result<Vec<(String, Option<Vec<u8>>)>, String> {
    let database = raw_open(name).await?;
    let read = everything(&database, store).await;
    database.close();
    let (names, values) = read?;
    let mut kept = Vec::new();
    for (name, value) in names.iter().zip(values.iter()) {
        let name = name.as_string().ok_or("a key's name is not a text")?;
        let bytes = if value.is_instance_of::<web_sys::CryptoKey>() {
            if member(&value, "extractable") != JsValue::FALSE {
                return Err(format!("{store}: script can read {name}"));
            }
            None
        } else {
            Some(bytes_of(&value).ok_or_else(|| format!("{store}: {name} is no bytes"))?)
        };
        kept.push((name, bytes));
    }
    Ok(kept)
}

/// Judges that every key of the app's database is kept only wrapped (SEC-078), and returns how
/// many there are.
async fn all_wrapped() -> Result<usize, String> {
    let kept = kept_in(DATABASE, KEYS).await?;
    for (name, bytes) in &kept {
        let Some(bytes) = bytes else {
            return Err(format!("{name} is kept as a key object, not wrapped"));
        };
        let whole = name == PASSPHRASE_RECORD || name.starts_with(SIGNER_PREFIX);
        if !whole && bytes.len() != vault::WRAPPED_KEY_LEN {
            return Err(format!("{name} is {} bytes", bytes.len()));
        }
    }
    if !kept.iter().any(|(name, _)| name == PASSPHRASE_RECORD) {
        return Err(String::from("there is no passphrase record"));
    }
    Ok(kept.len())
}

/// The one connection listed and its state.
async fn the_connection(engine: &Engine) -> Result<(String, String), String> {
    let listed = step(
        "connections.list",
        run(engine, "connections.list", &json!({}), None).await,
    )?;
    let text = |path: &str| {
        listed
            .pointer(path)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("connections.list has no {path}"))
    };
    Ok((
        text("/connections/0/id")?,
        text("/connections/0/state/state")?,
    ))
}

async fn unlock(engine: &Engine, passphrase: &str) -> Result<Value, Error> {
    run(
        engine,
        "vault.unlock",
        &json!({ "passphrase": passphrase }),
        None,
    )
    .await
}

/// Opens the store of a page just loaded and fails unless it is locked.
async fn stays_locked(engine: &Engine, when: &str) -> Result<(), String> {
    match engine.open_store().await {
        StoreState::Failed { error } if error.code() == vault::LOCKED => {}
        other => return Err(format!("{when}: the store is {other:?}, not locked")),
    }
    if engine.vault_state() != Some(VaultState::Locked) {
        return Err(format!("{when}: the vault is {:?}", engine.vault_state()));
    }
    Ok(())
}

/// The first document: a new store with a setting and a service account connection, whose token
/// the stand-in of Google gives; then a passphrase is set and the connection's key saved. Every
/// key of the database is then kept wrapped.
#[wasm_bindgen]
pub fn web_vault_set(_prefix: String) -> Promise {
    report(async move {
        let secrets = secrets().await?;
        step(
            "a store left before",
            IndexedDbStore::delete_named(DATABASE).await,
        )?;
        let engine = engine()?;
        ready(&engine, true, "the first start").await?;
        step("settings.set", set_theme(&engine, "dark").await)?;
        let fetch = Fetch::install(Mode::Google, &secrets.token)?;
        let added = step(
            "connections.add_service_account",
            run(
                &engine,
                "connections.add_service_account",
                &json!({ "key": secrets.key_file, "environment": "development" }),
                None,
            )
            .await,
        )?;
        drop(fetch);
        let id = added
            .pointer("/connection/id")
            .and_then(Value::as_str)
            .ok_or("the connection was not saved")?
            .to_owned();
        let save = json!({ "connection": id, "key": secrets.key_file, "passphrase": PASS });
        refused(
            "saving a credential without a passphrase",
            run(&engine, "connections.save_credential", &save, None).await,
            vault::NOT_SET.as_str(),
        )?;
        let start = js_sys::Date::now();
        let status = within(
            "set",
            run(
                &engine,
                "vault.passphrase.set",
                &json!({ "passphrase": PASS }),
                None,
            ),
        )
        .await?;
        let status = step("vault.passphrase.set", status)?;
        let took = js_sys::Date::now() - start;
        wants(
            "the state after the set",
            field(&status, "state"),
            &json!("unlocked"),
        )?;
        let saved = within(
            "save",
            run(&engine, "connections.save_credential", &save, None),
        )
        .await?;
        step("connections.save_credential", saved)?;
        let status = step(
            "vault.status",
            run(&engine, "vault.status", &json!({}), None).await,
        )?;
        wants(
            "saved_credentials",
            status
                .pointer("/saved_credentials/0/connection")
                .unwrap_or(&Value::Null),
            &json!(id),
        )?;
        let read = theme(&engine).await?;
        wants("the theme after the set", &read, &json!("dark"))?;
        drop(engine);
        let kept = all_wrapped().await?;
        Ok(format!(
            "a passphrase was set in {took:.0} ms and a credential saved; the {kept} entries of \
             {KEYS} are bytes, none a key object, each key wrapped"
        ))
    })
}

/// The second document: the store is locked and holds no lock; a wrong passphrase leaves it so;
/// the passphrase opens it, and the saved key signs, as a key that script cannot read. Nothing of
/// the passphrase or the key is in the database.
#[wasm_bindgen]
pub fn web_vault_reloaded(_prefix: String) -> Promise {
    report(async move {
        let secrets = within("secrets", secrets()).await??;
        let engine = engine()?;
        stays_locked(&engine, "after the reload").await?;
        for (id, params) in [
            ("connections.list", json!({})),
            ("settings.get", json!({ "key": super::app::THEME })),
        ] {
            refused(
                id,
                run(&engine, id, &params, None).await,
                vault::LOCKED.as_str(),
            )?;
        }
        let lock = lock_free("lock").await?;
        if lock != "free" {
            return Err(format!("the store's lock of a locked tab is {lock}"));
        }
        let wrong = within("wrong", unlock(&engine, WRONG)).await?;
        refused("a wrong passphrase", wrong, vault::WRONG.as_str())?;
        stays_locked(&engine, "after a wrong passphrase").await?;
        let opened = within("unlock", unlock(&engine, PASS)).await?;
        let status = step("vault.unlock", opened)?;
        wants("the store", field(&status, "store"), &json!("ready"))?;
        let read = theme(&engine).await?;
        wants("the theme", &read, &json!("dark"))?;
        let (id, state) = the_connection(&engine).await?;
        if state != "ready" {
            return Err(format!("the connection with a saved key is {state}"));
        }
        let fetch = Fetch::install(Mode::Google, &secrets.token)?;
        let spy = Spy::install()?;
        let tested = run(
            &engine,
            "connections.test",
            &json!({ "connection": id }),
            None,
        )
        .await;
        let signed = spy.signatures();
        drop(spy);
        let asked = fetch.token_requests();
        drop(fetch);
        step("connections.test", tested)?;
        let signed = signed?;
        if signed == 0 || asked == 0 {
            return Err(format!(
                "the saved key signed {signed} times for {asked} token requests"
            ));
        }
        drop(engine);
        let mut searched = saved_forms(&secrets, true)?;
        searched.push((String::from("the passphrase"), PASS.as_bytes().to_vec()));
        let found = search_database(&searched).await?;
        Ok(format!(
            "locked after the reload, with the lock free, and after a wrong passphrase; the \
             passphrase opened it, and the saved key signed {signed} times as a key script \
             cannot read; {found}"
        ))
    })
}

/// The third document: after a change only the new passphrase opens the store, and after a
/// removal none is asked for, the saved key is gone and the keys are key objects again.
#[wasm_bindgen]
pub fn web_vault_changed(_prefix: String) -> Promise {
    report(async move {
        let first = engine()?;
        step(
            "vault.unlock",
            within("unlock", unlock(&first, PASS)).await?,
        )?;
        let changed = within(
            "change",
            run(
                &first,
                "vault.passphrase.change",
                &json!({ "current_passphrase": PASS, "new_passphrase": OTHER }),
                None,
            ),
        )
        .await?;
        step("vault.passphrase.change", changed)?;
        drop(first);
        pause(300).await;
        all_wrapped().await?;

        // An engine of its own holds no key, as a page just loaded.
        let second = engine()?;
        stays_locked(&second, "after the change").await?;
        let old = within("old", unlock(&second, PASS)).await?;
        refused("the old passphrase", old, vault::WRONG.as_str())?;
        step("vault.unlock", within("new", unlock(&second, OTHER)).await?)?;
        let (_, state) = the_connection(&second).await?;
        if state != "ready" {
            return Err(format!("after the change the connection is {state}"));
        }
        let removed = within(
            "remove",
            run(
                &second,
                "vault.passphrase.remove",
                &json!({ "current_passphrase": OTHER }),
                Some("remove"),
            ),
        )
        .await?;
        step("vault.passphrase.remove", removed)?;
        drop(second);
        pause(300).await;

        let third = engine()?;
        ready(&third, false, "after the removal").await?;
        let read = theme(&third).await?;
        wants("the theme after the removal", &read, &json!("dark"))?;
        let (_, state) = the_connection(&third).await?;
        if state != "credential_needed" {
            return Err(format!("after the removal the connection is {state}"));
        }
        drop(third);
        let kept = kept_in(DATABASE, KEYS).await?;
        if let Some((name, _)) = kept.iter().find(|(_, bytes)| bytes.is_some()) {
            return Err(format!("after the removal {name} is not a key object"));
        }
        let _ = IndexedDbStore::delete_named(DATABASE).await;
        Ok(format!(
            "after the change only the new passphrase opened the store and the saved key was \
             there; after the removal the {} keys are key objects script cannot read, and the \
             saved key is gone",
            kept.len()
        ))
    })
}

// ----- the adapters and the store on a database of the probe's own ------------------------------

/// The connections as the first version of the store declared them (LOC-070).
struct Earlier;

impl Family for Earlier {
    const SPEC: FamilySpec = FamilySpec::new("connections", 1, Lookup::NaturalKey);
    type Record = Value;
}

/// The members the second version of a connection's record added.
const ADDED_IN_2: [&str; 6] = [
    "projectNumber",
    "addedResources",
    "resourceSet",
    "readOnlyResources",
    "skipSingleConfirmation",
    "automaticCounts",
];

pub(super) fn id() -> Result<RecordId, String> {
    RecordId::parse(CONNECTION).ok_or_else(|| String::from("the connection's ID is refused"))
}

pub(super) fn connection() -> Result<ConnectionRecord, String> {
    Ok(ConnectionRecord::new(
        id()?,
        String::from("Probe"),
        String::from("demo-project"),
        Method::ServiceAccountKey,
        Environment::Staging,
        None,
        None,
    ))
}

/// The key protector of a page just loaded, on the database `name`.
pub(super) fn protector(name: &str) -> Arc<WebKeyProtector> {
    shared(WebKeyProtector::named(name))
}

pub(super) fn key_families() -> Vec<KeyFamily> {
    FAMILIES.iter().map(|spec| spec.key_family()).collect()
}

pub(super) async fn open(
    name: &str,
    keys: &Arc<WebKeyProtector>,
    families: &[FamilySpec],
) -> Result<Store, String> {
    let kv = step("the database", IndexedDbStore::open_named(name).await)?
        .with_held_keys(keys.held_keys());
    let ports = firecraft_store::Ports {
        kv: shared(kv),
        keys: keys.clone(),
        random: Arc::new(BrowserRandom),
        clock: Arc::new(BrowserClock),
    };
    step(
        "the store",
        Store::open(ports, families, Fencing::Epoch).await,
    )
}

/// A new database with one connection, and its store without a passphrase.
pub(super) async fn filled(name: &str) -> Result<Store, String> {
    step("a database left", IndexedDbStore::delete_named(name).await)?;
    let mut store = open(name, &protector(name), &FAMILIES).await?;
    step(
        "a connection",
        store
            .put::<Connections>(id()?.record_key(), connection()?)
            .await,
    )?;
    Ok(store)
}

/// Whether the connection is read: `None` when it is set aside as unreadable.
pub(super) async fn reads(store: &Store) -> Result<Option<()>, String> {
    let found = step(
        "reading the connection",
        store.get::<Connections>(&id()?.record_key()).await,
    )?;
    match found {
        Found::Present(record) if record.name == "Probe" => Ok(Some(())),
        Found::Unreadable(_) => Ok(None),
        Found::Present(_) | Found::Missing => Err(String::from("the connection is not there")),
    }
}

async fn put_bytes(name: &str, entries: &[(&str, &[u8])]) -> Result<(), String> {
    let database = raw_open(name).await?;
    let mut outcome = Ok(());
    for (key, bytes) in entries {
        let value: JsValue = Uint8Array::new_from_slice(bytes).into();
        outcome = put_key(&database, key, &value).await;
        if outcome.is_err() {
            break;
        }
    }
    database.close();
    outcome
}

pub(super) fn unlocking(renew: bool) -> Unlocking {
    Unlocking {
        families: key_families(),
        renew,
        below_root: false,
    }
}

pub(super) async fn unlock_keys(keys: &WebKeyProtector, passphrase: &str) -> Result<(), Error> {
    keys.unlock(secret(passphrase), unlocking(false)).await
}

/// Runs `work` on the database `<prefix>-<name>` and deletes it.
pub(super) async fn on_its_own<F: Future<Output = Result<String, String>>>(
    prefix: &str,
    name: &str,
    work: impl FnOnce(String) -> F,
) -> Result<String, String> {
    let name = format!("{prefix}-{name}");
    let outcome = work(name.clone()).await;
    let _ = IndexedDbStore::delete_named(&name).await;
    outcome
}

/// A stored cost outside the build's bounds, and a record of another form, are refused with their
/// codes; the record as it was opens the vault.
#[wasm_bindgen]
pub fn web_vault_costs(prefix: String) -> Promise {
    report(async move {
        on_its_own(&prefix, "costs", |name| async move {
            let mut store = filled(&name).await?;
            step("the set", store.set_passphrase(secret(PASS)).await)?;
            drop(store);
            let kept = kept_in(&name, KEYS).await?;
            let record = kept
                .iter()
                .find(|(key, _)| key == PASSPHRASE_RECORD)
                .and_then(|(_, bytes)| bytes.clone())
                .ok_or("there is no passphrase record")?;
            let build = step("the record", PassphraseRecord::read(&record))?;
            let with = |memory_kib: u32, passes: u32| {
                let cost = Cost {
                    memory_kib,
                    passes,
                    lanes: 1,
                };
                PassphraseRecord { cost, ..build }.text().into_bytes()
            };
            let cases = [
                (with(65_535, 3), vault::COST_TOO_LOW),
                (with(65_536, 2), vault::COST_TOO_LOW),
                (with(262_145, 3), vault::COST_TOO_HIGH),
                (with(65_536, 13), vault::COST_TOO_HIGH),
                (b"{}".to_vec(), vault::RECORD_UNREADABLE),
            ];
            let tried = cases.len();
            for (bytes, code) in cases {
                put_bytes(&name, &[(PASSPHRASE_RECORD, &bytes)]).await?;
                let keys = protector(&name);
                refused(
                    "a record no build writes",
                    unlock_keys(&keys, PASS).await,
                    code.as_str(),
                )?;
                let state = step("the state", Vault::state(&*keys).await)?;
                if state != VaultState::Locked {
                    return Err(format!("under such a record the vault is {state:?}"));
                }
            }
            put_bytes(&name, &[(PASSPHRASE_RECORD, &record)]).await?;
            step(
                "the record as it was",
                unlock_keys(&protector(&name), PASS).await,
            )?;
            Ok(format!(
                "{tried} records no build writes were refused with their codes and left the \
                 vault locked; the record as it was opened it"
            ))
        })
        .await
    })
}

/// A wrapped key put under another key's name opens nothing (ADR-0018, decision 3): a family's
/// leaves that family unreadable, and one under the index key's name is a wrong passphrase.
#[wasm_bindgen]
pub fn web_vault_moved_key(prefix: String) -> Promise {
    report(async move {
        on_its_own(&prefix, "moved", |name| async move {
            let mut store = filled(&name).await?;
            step("the set", store.set_passphrase(secret(PASS)).await)?;
            drop(store);
            let kept = kept_in(&name, KEYS).await?;
            let of = |start: &str| {
                kept.iter()
                    .find(|(key, _)| key.starts_with(start))
                    .and_then(|(key, bytes)| Some((key.clone(), bytes.clone()?)))
                    .ok_or_else(|| format!("no wrapped key begins with {start}"))
            };
            let (connections, own) = of("family/connections/")?;
            let (settings, others) = of("family/settings/")?;
            let (index, index_kept) = of("index")?;

            put_bytes(&name, &[(&connections, &others), (&settings, &own)]).await?;
            let keys = protector(&name);
            step("an unlock over moved keys", unlock_keys(&keys, PASS).await)?;
            let store = open(&name, &keys, &FAMILIES).await?;
            if reads(&store).await?.is_some() {
                return Err(String::from("a moved key opened the connection"));
            }
            drop(store);

            put_bytes(
                &name,
                &[
                    (&connections, &own),
                    (&settings, &others),
                    (&index, &others),
                ],
            )
            .await?;
            refused(
                "an unlock over a moved index key",
                unlock_keys(&protector(&name), PASS).await,
                vault::WRONG.as_str(),
            )?;

            put_bytes(&name, &[(&index, &index_kept)]).await?;
            let keys = protector(&name);
            step("the unlock", unlock_keys(&keys, PASS).await)?;
            let store = open(&name, &keys, &FAMILIES).await?;
            reads(&store)
                .await?
                .ok_or("the keys in their places do not open the connection")?;
            Ok(String::from(
                "a family key under another family's name left the record unreadable, one under \
                 the index key's name was a wrong passphrase, and each in its place opened the \
                 store",
            ))
        })
        .await
    })
}

type Broken = Closure<dyn FnMut(JsValue) -> Result<JsValue, JsValue>>;

/// A method of `IDBObjectStore` that throws, for this document; put back when dropped.
struct Breaks {
    prototype: JsValue,
    method: &'static str,
    original: JsValue,
    _closure: Broken,
}

impl Breaks {
    fn install(method: &'static str) -> Result<Self, String> {
        let window = web_sys::window().ok_or("no window")?;
        let prototype = member(&member(&window, "IDBObjectStore"), "prototype");
        let original = member(&prototype, method);
        let closure: Broken = Closure::wrap(Box::new(|_: JsValue| {
            Err(js_sys::Error::new("broken by the probe").into())
        }));
        Reflect::set(&prototype, &JsValue::from_str(method), closure.as_ref())
            .map_err(|_| format!("{method} could not be replaced"))?;
        Ok(Self {
            prototype,
            method,
            original,
            _closure: closure,
        })
    }
}

impl Drop for Breaks {
    fn drop(&mut self) {
        let _ = Reflect::set(
            &self.prototype,
            &JsValue::from_str(self.method),
            &self.original,
        );
    }
}

pub(super) type Entries = Vec<(Vec<u8>, Vec<u8>)>;

/// Everything a reload finds of the store: its records, and its keys by name.
pub(super) async fn all_of(
    name: &str,
) -> Result<(Entries, Vec<(String, Option<Vec<u8>>)>), String> {
    let kv = step("the database", IndexedDbStore::open_named(name).await)?;
    let records = kv
        .scan(
            firecraft_ports::Table::new(RECORDS),
            firecraft_ports::KeyRange::all(),
            10_000,
        )
        .await;
    kv.close();
    Ok((step("the records", records)?, kept_in(name, KEYS).await?))
}

/// A set, a change or a removal whose one batch does not commit leaves the store byte for byte as it was
/// (SEC-130, LOC-030): refused because another tab took the store, or cut short after requests
/// were placed.
#[wasm_bindgen]
pub fn web_vault_interrupted(prefix: String) -> Promise {
    report(async move {
        on_its_own(&prefix, "interrupted", |name| async move {
            let same = async |what: &str, before: &(Entries, Vec<_>)| {
                if all_of(&name).await? == *before {
                    Ok(())
                } else {
                    Err(format!("{what} changed what is stored"))
                }
            };
            let mut first = filled(&name).await?;
            let keys = protector(&name);
            let mut second = open(&name, &keys, &FAMILIES).await?;
            let before = all_of(&name).await?;
            let Err(lost) = first.set_passphrase(secret(PASS)).await else {
                return Err(String::from("a tab that lost the store set a passphrase"));
            };
            drop(first);
            same("a set by a tab that lost the store", &before).await?;

            let broken = Breaks::install("delete")?;
            let cut = second.set_passphrase(secret(PASS)).await;
            drop(broken);
            if cut.is_ok() {
                return Err(String::from("a set cut short succeeded"));
            }
            same("a set cut short", &before).await?;
            step("the set", second.set_passphrase(secret(PASS)).await)?;

            // Every key wrapped again is placed before the copy is cleared, the last request.
            let before = all_of(&name).await?;
            let broken = Breaks::install("clear")?;
            let cut = second.change_passphrase(secret(PASS), secret(OTHER)).await;
            drop(broken);
            if cut.is_ok() {
                return Err(String::from("a change cut short succeeded"));
            }
            same("a change cut short", &before).await?;
            drop(second);
            let keys = protector(&name);
            refused(
                "the passphrase of the change cut short",
                unlock_keys(&keys, OTHER).await,
                vault::WRONG.as_str(),
            )?;
            step("the passphrase as it was", unlock_keys(&keys, PASS).await)?;
            let mut store = open(&name, &keys, &FAMILIES).await?;
            reads(&store).await?.ok_or("the connection is unreadable")?;

            // A removal deletes the passphrase record, among others, before it is cut short.
            let before = all_of(&name).await?;
            let broken = Breaks::install("delete")?;
            let cut = store.remove_passphrase(secret(PASS)).await;
            drop(broken);
            if cut.is_ok() {
                return Err(String::from("a removal cut short succeeded"));
            }
            same("a removal cut short", &before).await?;
            reads(&store)
                .await?
                .ok_or("after a removal cut short the tab reads no more")?;
            step("the removal", store.remove_passphrase(secret(PASS)).await)?;
            drop(store);
            let store = open(&name, &protector(&name), &FAMILIES).await?;
            reads(&store)
                .await?
                .ok_or("after the removal the connection is unreadable")?;
            Ok(format!(
                "a set by a tab that lost the store ({}), and a set, a change and a removal cut \
                 short each left every record and key as it was",
                describe(&lost)
            ))
        })
        .await
    })
}

/// The copy kept before a migration (LOC-022, LOC-073): a change of the passphrase wraps its keys
/// again as well, and removing a connection deletes the copy with its keys.
#[wasm_bindgen]
pub fn web_vault_copy(prefix: String) -> Promise {
    report(async move {
        on_its_own(&prefix, "copy", |name| async move {
            step("a database left", IndexedDbStore::delete_named(&name).await)?;
            let earlier: Vec<FamilySpec> = FAMILIES
                .iter()
                .map(|spec| match spec.id() {
                    "connections" => Earlier::SPEC,
                    _ => *spec,
                })
                .collect();
            let mut store = open(&name, &protector(&name), &earlier).await?;
            let mut record = serde_json::to_value(connection()?)
                .map_err(|_| String::from("the connection is not JSON"))?;
            if let Some(members) = record.as_object_mut() {
                for added in ADDED_IN_2 {
                    members.remove(added);
                }
            }
            step(
                "a connection of version 1",
                store.put::<Earlier>(id()?.record_key(), record).await,
            )?;
            step("the set", store.set_passphrase(secret(PASS)).await)?;
            drop(store);

            let keys = protector(&name);
            step(
                "the unlock for a migration",
                keys.unlock(secret(PASS), unlocking(true)).await,
            )?;
            let mut store = open(&name, &keys, &FAMILIES).await?;
            step("the migration", migrations::migrate(&mut store).await)?;
            reads(&store).await?.ok_or("the connection is unreadable")?;
            let before = kept_in(&name, COPY_KEYS).await?;
            if before.is_empty() || before.iter().any(|(_, bytes)| bytes.is_none()) {
                return Err(format!(
                    "the copy holds {} keys, not all of them wrapped",
                    before.len()
                ));
            }
            step(
                "the change",
                store.change_passphrase(secret(PASS), secret(OTHER)).await,
            )?;
            let after = kept_in(&name, COPY_KEYS).await?;
            let names = |kept: &[(String, Option<Vec<u8>>)]| -> Vec<String> {
                kept.iter().map(|(name, _)| name.clone()).collect()
            };
            if names(&before) != names(&after) {
                return Err(String::from("the change altered which keys the copy holds"));
            }
            if let Some(((name, _), _)) = before.iter().zip(&after).find(|(old, new)| old == new) {
                return Err(format!(
                    "the copy's {name} is still under the old passphrase"
                ));
            }
            // As the app removes a connection: `Store::delete` alone is a deletion that LOC-073
            // does not name, and leaves the copy.
            let keeper = step(
                "the connections' keeper",
                Keeper::new(&store, CredentialHome::Passphrase),
            )?;
            step(
                "removing the connection",
                keeper.remove(&mut store, &id()?).await,
            )?;
            for kept in [COPY_KEYS, COPY_RECORDS] {
                let left = kept_in(&name, kept).await?;
                if !left.is_empty() {
                    return Err(format!("the copy still holds {} of {kept}", left.len()));
                }
            }
            Ok(format!(
                "a migration under the passphrase kept a copy with {} wrapped entries, the change \
                 wrapped each again, and removing the connection left none of them and no record",
                before.len()
            ))
        })
        .await
    })
}
