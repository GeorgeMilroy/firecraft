//! What the web vault leaves behind and what an interruption leaves whole (SEC-078, SEC-130), for
//! `crates/testkit/tests/web/web_vault.rs`: the module's memory after an unlock, the key objects a
//! session holds, a set at the size limit, a page left while a batch is in flight, two tabs, and
//! the saved keys below the root of the origin and after everything is erased.

use std::cell::{Cell, RefCell};
use std::pin::pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::Poll;

use firecraft_model::{Error, SecretBytes};
use firecraft_platform_web::indexeddb::KEYS;
use firecraft_platform_web::vault_web::wrap_vector;
use firecraft_platform_web::{IndexedDbStore, WebKeyProtector, WebSigner};
use firecraft_ports::vault::{self, PassphraseRecord, SIGNER_PREFIX};
use firecraft_ports::{KeyProtector, SealedSigningKey, Unlocking, Vault, VaultState, shared};
use firecraft_store::errors::STORE_LOST;
use firecraft_store::records::{
    Connections, CredentialRecord, Credentials, RecordId, Secret, ServiceAccountKeyRecord,
};
use firecraft_store::{FAMILIES, Family, FamilySpec, Found, RecordKey, SETTINGS, Store};
use js_sys::{Array, Function, Object, Promise, Proxy, Reflect, Uint8Array};
use serde_json::{Value, json};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{IdbObjectStore, IdbTransactionMode};

use super::app::{pause, report, within};
use super::session::secrets;
use super::vault::{member, put_key, raw_open};
use super::web_vault::{
    OTHER, PASS, all_of, connection, filled, kept_in, key_families, on_its_own, open, protector,
    reads, refused, secret, step, unlock_keys, unlocking,
};

/// The credential of the probe's own databases.
const CREDENTIAL: &str = "3c1d2e4f-0000-4000-8000-000000000002";
/// A saved key's ID that no record names.
const ORPHAN: &str = "3c1d2e4f-0000-4000-8000-000000000003";

// ----- watching the page's calls -----------------------------------------------------------------

type Applied = Closure<dyn FnMut(Function, JsValue, Array) -> Result<JsValue, JsValue>>;

/// A method of a browser object that says how it is called before it runs, for this document; put
/// back when dropped.
struct Tap {
    target: JsValue,
    method: &'static str,
    original: JsValue,
    _applied: Applied,
}

impl Tap {
    fn install(
        target: JsValue,
        method: &'static str,
        mut called: impl FnMut(&JsValue, &Array) + 'static,
    ) -> Result<Self, String> {
        let original = member(&target, method);
        let applied: Applied = Closure::wrap(Box::new(
            move |original: Function, this: JsValue, arguments: Array| {
                called(&this, &arguments);
                original.apply(&this, &arguments)
            },
        ));
        let failed = |_| format!("{method} could not be watched");
        let handler = Object::new();
        Reflect::set(&handler, &JsValue::from_str("apply"), applied.as_ref()).map_err(failed)?;
        let watched = Proxy::new(&original, &handler);
        Reflect::set(&target, &JsValue::from_str(method), &watched).map_err(failed)?;
        Ok(Self {
            target,
            method,
            original,
            _applied: applied,
        })
    }

    /// A method of `crypto.subtle`.
    fn on_subtle(
        method: &'static str,
        called: impl FnMut(&JsValue, &Array) + 'static,
    ) -> Result<Self, String> {
        let window = web_sys::window().ok_or("no window")?;
        let subtle = member(&member(&window, "crypto"), "subtle");
        Self::install(subtle, method, called)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        let _ = Reflect::set(
            &self.target,
            &JsValue::from_str(self.method),
            &self.original,
        );
    }
}

/// Whether the arguments of an `importKey` are those of a key derived from a passphrase: raw bytes
/// for AES-GCM.
fn imports_derived(arguments: &Array) -> bool {
    arguments.get(0) == JsValue::from_str("raw") && arguments.get(2) == JsValue::from_str("AES-GCM")
}

// ----- the module's memory -----------------------------------------------------------------------

/// What the captured key is kept under, so that the search itself never puts it into memory.
const MASK: u8 = 0x5a;
/// Each byte of the key that the memory's first derivation wraps.
const WRAPPED: u8 = 9;
/// Half a block of Argon2: a block left anywhere holds one whole window at such an offset.
const WINDOW: usize = 512;
/// How much of the memory is looked at in one piece.
const PIECE: usize = 64 * 1024;

/// The module's memory, as a view of it.
fn memory() -> Uint8Array {
    Uint8Array::new(&member(&wasm_bindgen::memory(), "buffer"))
}

/// Whether either half of the key that `masked` stands for lies in the memory: a copy of which
/// something else overwrote a part is a leak too.
fn half_in_memory(masked: &[u8]) -> bool {
    masked
        .chunks(masked.len().div_ceil(2).max(1))
        .any(in_memory)
}

/// Whether the bytes that `masked` stands for lie in the memory. They are compared one by one and
/// never put together.
fn in_memory(masked: &[u8]) -> bool {
    let view = memory();
    let Some(first) = masked.first() else {
        return false;
    };
    let mut from = 0_i32;
    loop {
        let at = view.index_of(first ^ MASK, from);
        let Ok(start) = u32::try_from(at) else {
            return false;
        };
        let whole = (start..)
            .zip(masked)
            .all(|(index, byte)| index < view.length() && view.get_index(index) ^ MASK == *byte);
        if whole {
            return true;
        }
        from = at.saturating_add(1);
    }
}

/// Whether `window` looks like a part of a block of Argon2: random bytes, which text, code and
/// tables are not.
fn is_random(window: &[u8]) -> bool {
    let mut seen = [false; 256];
    for byte in window {
        if let Some(seen) = seen.get_mut(usize::from(*byte)) {
            *seen = true;
        }
    }
    // 512 random bytes have about 221 values, and hardly ever fewer than 190.
    window.len() == WINDOW && seen.iter().filter(|seen| **seen).count() >= 190
}

/// How many windows of the memory look random.
fn random_windows() -> usize {
    // The room first: memory that grows for it detaches the buffer of a view made before.
    let mut piece = vec![0_u8; PIECE];
    let view = memory();
    let mut found = 0_usize;
    let mut start = 0_u32;
    while start < view.length() {
        let end = start
            .saturating_add(u32::try_from(PIECE).unwrap_or(u32::MAX))
            .min(view.length());
        let part = view.subarray(start, end);
        // Emptied first, so that the piece looked at before is not found again in here.
        piece.fill(0);
        if let Some(piece) = piece.get_mut(..usize::try_from(part.length()).unwrap_or(0)) {
            part.copy_to(piece);
            let random = piece.chunks(WINDOW).filter(|window| is_random(window));
            found = found.saturating_add(random.count());
        }
        start = end;
    }
    // Nor does the next search find what this one looked at last.
    piece.fill(0);
    std::hint::black_box(&piece);
    found
}

/// After a set and an unlock the module's memory holds neither the derived key nor a block of the
/// derivation (SEC-078). The random windows are counted around the document's first derivation too,
/// so that a block every derivation leaves in the same place is not taken for what was there; no
/// record is sealed there, whose bytes look random as well. Both searches are shown to find what
/// they look for.
#[wasm_bindgen]
pub fn web_vault_memory(prefix: String) -> Promise {
    report(async move {
        on_its_own(&prefix, "memory", |name| async move {
            let mut store = filled(&name).await?;
            let derived: Rc<RefCell<Vec<Vec<u8>>>> = Rc::default();
            let captured = Rc::clone(&derived);
            let tap = Tap::on_subtle("importKey", move |_, arguments| {
                if imports_derived(arguments)
                    && let Ok(view) = arguments.get(1).dyn_into::<Uint8Array>()
                {
                    let masked: Vec<u8> = (0..view.length())
                        .map(|index| view.get_index(index) ^ MASK)
                        .collect();
                    // The key that the first derivation wraps is the probe's own.
                    if masked != [WRAPPED ^ MASK; 32] {
                        captured.borrow_mut().push(masked);
                    }
                }
            })?;
            let more_random = |what: &str, before: usize| {
                let after = random_windows();
                if after > before {
                    return Err(format!(
                        "after {what} the memory has {} more random windows than before it",
                        after.saturating_sub(before)
                    ));
                }
                Ok(after)
            };
            let fresh = random_windows();
            let record = PassphraseRecord::new([7; 16]).text();
            let names = ("index", "meta/g1");
            let first = wrap_vector(PASS, record.as_bytes(), names, &[WRAPPED; 32], [3; 12]).await;
            step("the first derivation", first)?;
            more_random("the first derivation", fresh)?;
            let first = derived.borrow().len();
            step("the set", store.set_passphrase(secret(PASS)).await)?;
            drop(store);
            let set = derived.borrow().len();
            // Each key once: a step imports one several times, and a search takes a while.
            let mut seen = derived.borrow().clone();
            seen.dedup();
            if seen.iter().any(|masked| half_in_memory(masked)) {
                return Err(String::from("after the set a derived key is in the memory"));
            }
            let before = random_windows();
            let keys = protector(&name);
            step("the unlock", unlock_keys(&keys, PASS).await)?;
            drop(tap);
            let after = more_random("the unlock", before)?;
            let mut derived = derived.take();
            if first == 0
                || set <= first
                || derived.len() <= set
                || derived.iter().any(|key| key.len() != 32)
            {
                return Err(String::from("no derived key was seen at its import"));
            }
            let imports = derived.len();
            derived.dedup();
            if derived.iter().any(|masked| half_in_memory(masked)) {
                return Err(String::from("the derived key is in the module's memory"));
            }

            // The two searches find what is there.
            let mut planted: Vec<u8> = derived
                .iter()
                .take(1)
                .flatten()
                .map(|byte| byte ^ MASK)
                .collect();
            std::hint::black_box(&planted);
            let found = derived.first().is_some_and(|masked| in_memory(masked));
            // One half alone is found as well.
            if let Some(half) = planted.get_mut(..16) {
                half.fill(0);
            }
            std::hint::black_box(&planted);
            let found_half = derived.first().is_some_and(|masked| half_in_memory(masked));
            planted.fill(0);
            std::hint::black_box(&planted);
            let mut state = 0x9e37_79b9_u32;
            let block: Vec<u8> = std::iter::repeat_with(|| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state.to_le_bytes()[1]
            })
            .take(2 * WINDOW)
            .collect();
            std::hint::black_box(&block);
            let with_block = random_windows();
            drop(block);
            if !found || !found_half || with_block <= after {
                return Err(format!(
                    "the searches do not find what is there: key {found}, half of it \
                     {found_half}, windows {after} then {with_block}"
                ));
            }
            Ok(format!(
                "of {} MiB of memory after a derivation, a set and an unlock none held a derived \
                 key or a half of one, imported {} times, and no more looked random than before \
                 ({fresh} windows at first, {before} before the unlock, {after} after it)",
                memory().length() / (1024 * 1024),
                imports
            ))
        })
        .await
    })
}

// ----- the key objects of a session --------------------------------------------------------------

/// The uses a derived key was imported for, and whether script could read it.
type Imported = (Vec<String>, bool);

/// The settings, whose record's type is the engine's.
struct Plain;

impl Family for Plain {
    const SPEC: FamilySpec = SETTINGS;
    type Record = Value;
}

/// The private key's text of the test's own service account key.
async fn private_key() -> Result<SecretBytes, String> {
    let secrets = secrets().await?;
    let file: Value =
        serde_json::from_str(&secrets.key_file).map_err(|_| "the key file is not JSON")?;
    let text = file
        .get("private_key")
        .and_then(Value::as_str)
        .ok_or("the key file has no private_key")?;
    Ok(secret(text))
}

/// Fails when script can read a key object that `keys` holds, and returns how many it holds.
fn all_unreadable(keys: &WebKeyProtector, when: &str) -> Result<usize, String> {
    let held = keys.held_objects();
    for (name, key) in &held {
        if !key.is_instance_of::<web_sys::CryptoKey>()
            || member(key, "extractable") != JsValue::FALSE
        {
            return Err(format!("{when}: script can read {name}"));
        }
    }
    if held.is_empty() {
        return Err(format!("{when}: the session holds no key"));
    }
    Ok(held.len())
}

fn usages_of(value: &JsValue) -> Vec<String> {
    Array::from(value)
        .iter()
        .filter_map(|usage| usage.as_string())
        .collect()
}

/// Every key object a session holds is one script cannot read, after a set, after the first write
/// of a family, after a saved credential and after an unlock; and the derived key is imported once
/// for each use, never for `decrypt` (SEC-078).
#[wasm_bindgen]
pub fn web_vault_handles(prefix: String) -> Promise {
    report(async move {
        let private_key_pem = private_key().await?;
        on_its_own(&prefix, "handles", |name| async move {
            drop(filled(&name).await?);
            let signer = shared(WebSigner::new());
            let keys = shared(WebKeyProtector::named(&name).with_signer(Arc::clone(&signer)));
            let mut store = open(&name, &keys, &FAMILIES).await?;
            let uses: Rc<RefCell<Vec<Imported>>> = Rc::default();
            let seen = Rc::clone(&uses);
            let tap = Tap::on_subtle("importKey", move |_, arguments| {
                if imports_derived(arguments) {
                    let readable = arguments.get(3) != JsValue::FALSE;
                    seen.borrow_mut()
                        .push((usages_of(&arguments.get(4)), readable));
                }
            })?;
            step("the set", store.set_passphrase(secret(PASS)).await)?;
            let mut counts = vec![all_unreadable(&keys, "after the set")?];
            let settings = json!({ "theme": "dark" });
            let natural = RecordKey::Natural(Vec::new());
            step(
                "the settings' first write",
                store.put::<Plain>(natural, settings).await,
            )?;
            counts.push(all_unreadable(&keys, "after a family's first write")?);
            let sealed = step(
                "saving a key",
                store
                    .save_signing_key(CREDENTIAL, private_key_pem, secret(PASS))
                    .await,
            )?;
            counts.push(all_unreadable(&keys, "after a saved credential")?);
            let held = signer
                .held_key(&sealed)
                .ok_or("the signer does not hold the saved key")?;
            if member(&held, "extractable") != JsValue::FALSE
                || usages_of(&member(&held, "usages")) != ["sign"]
            {
                return Err(String::from("the saved key is not one for signing alone"));
            }
            drop(store);
            let keys = protector(&name);
            step("the unlock", unlock_keys(&keys, PASS).await)?;
            counts.push(all_unreadable(&keys, "after the unlock")?);
            drop(tap);
            let uses = uses.take();
            let allowed = ["wrapKey", "unwrapKey", "encrypt"];
            for (usages, readable) in &uses {
                let one = matches!(usages.as_slice(), [one] if allowed.contains(&one.as_str()));
                if !one || *readable {
                    return Err(format!(
                        "the derived key was imported for {usages:?}, readable: {readable}"
                    ));
                }
            }
            for wanted in allowed {
                if !uses.iter().any(|(usages, _)| usages == &[wanted]) {
                    return Err(format!("the derived key was never imported for {wanted}"));
                }
            }
            Ok(format!(
                "the session held {counts:?} key objects, none readable by script; the derived \
                 key was imported {} times, each for one use",
                uses.len()
            ))
        })
        .await
    })
}

// ----- a set at the limit ------------------------------------------------------------------------

/// How many connections, each with notes of 64 KiB, bring a store just under 32 MiB.
const LARGE: u32 = 505;
const NOTES: usize = 64 * 1024;

/// A set over a store of just under 32 MiB, the most a set takes (SEC-130), loses no record.
#[wasm_bindgen]
pub fn web_vault_large(prefix: String) -> Promise {
    report(async move {
        on_its_own(&prefix, "large", |name| async move {
            let mut store = filled(&name).await?;
            let of = |number: u32| {
                RecordId::parse(&format!("3c1d2e4f-0000-4000-9000-{number:012}"))
                    .ok_or("an ID is refused")
            };
            for number in 0..LARGE {
                let mut record = connection()?;
                record.id = of(number)?;
                record.notes = format!("{number:08}").repeat(NOTES / 8);
                let key = record.id.record_key();
                step("a record", store.put::<Connections>(key, record).await)?;
            }
            let (records, _) = all_of(&name).await?;
            let bytes: usize = records
                .iter()
                .map(|(key, value)| key.len().saturating_add(value.len()))
                .sum();
            let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
            if !(vault::MAX_STORE_BYTES / 100 * 98..=vault::MAX_STORE_BYTES).contains(&bytes) {
                return Err(format!("the store has {bytes} bytes, not nearly 32 MiB"));
            }
            drop(records);
            let start = js_sys::Date::now();
            step("the set", store.set_passphrase(secret(PASS)).await)?;
            let took = js_sys::Date::now() - start;
            drop(store);
            let keys = protector(&name);
            step("the unlock", unlock_keys(&keys, PASS).await)?;
            let store = open(&name, &keys, &FAMILIES).await?;
            reads(&store).await?.ok_or("the connection is unreadable")?;
            for number in 0..LARGE {
                let key = of(number)?.record_key();
                match step("a record", store.get::<Connections>(&key).await)? {
                    Found::Present(record)
                        if record.notes.len() == NOTES
                            && record.notes.starts_with(&format!("{number:08}")) => {}
                    _ => return Err(format!("record {number} is lost")),
                }
            }
            Ok(format!(
                "a passphrase was set over {bytes} bytes in {took:.0} ms, and each of the \
                 {LARGE} large records and the first is read after an unlock"
            ))
        })
        .await
    })
}

// ----- a page left while a batch is in flight ----------------------------------------------------

/// Keeps the transaction of `store` from ever committing: each request places the next. `held`
/// counts them.
fn hold_open(store: &IdbObjectStore, held: Rc<Cell<u32>>) {
    type Handler = Closure<dyn FnMut(JsValue)>;
    fn place(store: &IdbObjectStore, handler: &RefCell<Option<Handler>>) {
        if let Ok(request) = store.get(&JsValue::from_str("held by the probe"))
            && let Some(handler) = handler.borrow().as_ref()
        {
            request.set_onsuccess(Some(handler.as_ref().unchecked_ref()));
        }
    }
    let handler: Rc<RefCell<Option<Handler>>> = Rc::default();
    let (next, again) = (store.clone(), Rc::clone(&handler));
    handler.replace(Some(Closure::new(move |_: JsValue| {
        held.set(held.get().saturating_add(1));
        place(&next, &again);
    })));
    place(store, &handler);
}

/// Starts `work`, whose batch over the whole store is held open from its first `method` on, and
/// returns once it is in flight. Everything is kept for the document's life, which ends it.
async fn leave_in_flight(
    what: &str,
    method: &'static str,
    work: impl Future<Output = Result<(), Error>> + 'static,
) -> Result<(), String> {
    let held = Rc::new(Cell::new(0_u32));
    let (count, started) = (Rc::clone(&held), Cell::new(false));
    let window = web_sys::window().ok_or("no window")?;
    let prototype = member(&member(&window, "IDBObjectStore"), "prototype");
    let tap = Tap::install(prototype, method, move |this, _| {
        let store: IdbObjectStore = this.clone().unchecked_into();
        let stores = member(
            &member(&member(this, "transaction"), "objectStoreNames"),
            "length",
        );
        // The one transaction over every object store, not one of another write.
        if stores.as_f64().unwrap_or(0.0) >= 4.0 && !started.replace(true) {
            hold_open(&store, Rc::clone(&count));
        }
    })?;
    std::mem::forget(tap);
    let ended = Rc::new(Cell::new(false));
    let end = Rc::clone(&ended);
    js_sys::futures::spawn_local(async move {
        let _ = work.await;
        end.set(true);
    });
    within(what, async {
        while held.get() < 3 && !ended.get() {
            pause(20).await;
        }
    })
    .await?;
    if ended.get() {
        return Err(format!("{what} ended before the page was left"));
    }
    Ok(())
}

fn left(prefix: &str) -> String {
    format!("{prefix}-left")
}

/// The store of a page just loaded under [`PASS`], which alone opens it, with its connection.
async fn under_pass(name: &str, when: &str) -> Result<Store, String> {
    let keys = protector(name);
    let state = step("the state", Vault::state(&*keys).await)?;
    if state != VaultState::Locked {
        return Err(format!("{when} the vault is {state:?}"));
    }
    refused(
        "the passphrase that was not set",
        unlock_keys(&keys, OTHER).await,
        vault::WRONG.as_str(),
    )?;
    step("the unlock", unlock_keys(&keys, PASS).await)?;
    let store = open(name, &keys, &FAMILIES).await?;
    reads(&store).await?.ok_or("the connection is unreadable")?;
    Ok(store)
}

fn credential_id() -> Result<RecordId, String> {
    RecordId::parse(CREDENTIAL).ok_or_else(|| String::from("the credential's ID is refused"))
}

async fn put_credential(store: &mut Store) -> Result<(), String> {
    let record = CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord {
        id: Some(credential_id()?),
        client_email: String::from("probe@demo-project.iam.gserviceaccount.com"),
        project_id: String::from("demo-project"),
        key_id: Some(String::from("probe")),
        sealed_key: Secret::new(SecretBytes::new(vec![1; 17])),
    });
    step(
        "a credential",
        store
            .put::<Credentials>(credential_id()?.record_key(), record)
            .await,
    )
    .map(drop)
}

async fn has_credential(store: &Store) -> Result<bool, String> {
    let key = credential_id()?.record_key();
    let found = step("the credential", store.get::<Credentials>(&key).await)?;
    Ok(matches!(found, Found::Present(_)))
}

/// The first of four documents: a set whose batch is in flight when the page is left.
#[wasm_bindgen]
pub fn web_vault_left_set(prefix: String) -> Promise {
    report(async move {
        let mut store = filled(&left(&prefix)).await?;
        leave_in_flight("a set", "delete", async move {
            store.set_passphrase(secret(PASS)).await
        })
        .await?;
        Ok(String::from("the batch of a set is in flight"))
    })
}

/// The second: the store opens without a passphrase, as before the set; one is set, and a change
/// of it is in flight when the page is left.
#[wasm_bindgen]
pub fn web_vault_left_change(prefix: String) -> Promise {
    report(async move {
        let name = left(&prefix);
        let keys = protector(&name);
        let state = step("the state", Vault::state(&*keys).await)?;
        if state != VaultState::NoPassphrase {
            return Err(format!("after a set that was left the vault is {state:?}"));
        }
        if kept_in(&name, KEYS)
            .await?
            .iter()
            .any(|(_, bytes)| bytes.is_some())
        {
            return Err(String::from("a wrapped key is left of the set"));
        }
        let mut store = open(&name, &keys, &FAMILIES).await?;
        reads(&store).await?.ok_or("the connection is unreadable")?;
        step("the set", store.set_passphrase(secret(PASS)).await)?;
        put_credential(&mut store).await?;
        leave_in_flight("a change", "put", async move {
            store.change_passphrase(secret(PASS), secret(OTHER)).await
        })
        .await?;
        Ok(String::from(
            "the store opened without a passphrase; the batch of a change is in flight",
        ))
    })
}

/// The third: only the passphrase before the change opens the store; a removal is in flight when
/// the page is left.
#[wasm_bindgen]
pub fn web_vault_left_removal(prefix: String) -> Promise {
    report(async move {
        let mut store = under_pass(&left(&prefix), "after a change that was left").await?;
        if !has_credential(&store).await? {
            return Err(String::from("the credential is lost"));
        }
        leave_in_flight("a removal", "delete", async move {
            store.remove_passphrase(secret(PASS)).await
        })
        .await?;
        Ok(String::from(
            "only the old passphrase opened the store; the batch of a removal is in flight",
        ))
    })
}

/// The last: the passphrase is still asked for and opens everything, the credential included.
#[wasm_bindgen]
pub fn web_vault_left_last(prefix: String) -> Promise {
    report(async move {
        let name = left(&prefix);
        let store = under_pass(&name, "after a removal that was left").await?;
        let kept = has_credential(&store).await?;
        drop(store);
        let _ = IndexedDbStore::delete_named(&name).await;
        if kept {
            Ok(String::from(
                "the passphrase opened the store, with its credential",
            ))
        } else {
            Err(String::from("the credential is lost"))
        }
    })
}

// ----- two tabs ----------------------------------------------------------------------------------

/// Runs both to their end in turns.
async fn both<A, B>(first: impl Future<Output = A>, second: impl Future<Output = B>) -> (A, B) {
    let (mut first, mut second) = (pin!(first), pin!(second));
    let (mut a, mut b) = (None, None);
    std::future::poll_fn(move |context| {
        if a.is_none()
            && let Poll::Ready(value) = first.as_mut().poll(context)
        {
            a = Some(value);
        }
        if b.is_none()
            && let Poll::Ready(value) = second.as_mut().poll(context)
        {
            b = Some(value);
        }
        match (a.take(), b.take()) {
            (Some(a), Some(b)) => Poll::Ready((a, b)),
            (left, right) => {
                (a, b) = (left, right);
                Poll::Pending
            }
        }
    })
    .await
}

/// Which passphrase a page just loaded opens the store with, `None` for none; the connection must
/// be there.
async fn opened_by(name: &str) -> Result<Option<&'static str>, String> {
    let keys = protector(name);
    let state = step("the state", Vault::state(&*keys).await)?;
    let mut by = None;
    if state == VaultState::Locked {
        for passphrase in [PASS, OTHER] {
            if unlock_keys(&protector(name), passphrase).await.is_ok() {
                if by.is_some() {
                    return Err(String::from("two passphrases open the store"));
                }
                by = Some(passphrase);
            }
        }
        let passphrase = by.ok_or("no passphrase opens the store")?;
        step("the unlock", unlock_keys(&keys, passphrase).await)?;
    }
    let store = open(name, &keys, &FAMILIES).await?;
    reads(&store).await?.ok_or("the connection is unreadable")?;
    Ok(by)
}

/// A second tab that takes the store over before, or during, a change or a removal: a tab that
/// lost the store changes nothing, and otherwise the store is in one state or the other (SEC-130,
/// ARC-045).
#[wasm_bindgen]
pub fn web_vault_taken_over(prefix: String) -> Promise {
    report(async move {
        on_its_own(&prefix, "taken", |name| async move {
            let mut store = filled(&name).await?;
            // During a set: whichever of the two commits first.
            let keys = protector(&name);
            let (set, _) = both(
                store.set_passphrase(secret(PASS)),
                open(&name, &keys, &FAMILIES),
            )
            .await;
            drop(store);
            let by = opened_by(&name).await?;
            if set.is_ok() != (by == Some(PASS)) {
                return Err(format!("the set was {}, yet {by:?} opens", set.is_ok()));
            }
            if set.is_err() {
                let mut store = open(&name, &protector(&name), &FAMILIES).await?;
                step("the set", store.set_passphrase(secret(PASS)).await)?;
            }
            // Before a change and a removal.
            let keys = protector(&name);
            step("the unlock", unlock_keys(&keys, PASS).await)?;
            let mut first = open(&name, &keys, &FAMILIES).await?;
            put_credential(&mut first).await?;
            let other = protector(&name);
            step("the unlock", unlock_keys(&other, PASS).await)?;
            let second = open(&name, &other, &FAMILIES).await?;
            let before = all_of(&name).await?;
            refused(
                "a change by a tab that lost the store",
                first.change_passphrase(secret(PASS), secret(OTHER)).await,
                STORE_LOST.as_str(),
            )?;
            refused(
                "a removal by a tab that lost the store",
                first.remove_passphrase(secret(PASS)).await,
                STORE_LOST.as_str(),
            )?;
            if all_of(&name).await? != before {
                return Err(String::from("a tab that lost the store changed it"));
            }
            if !has_credential(&second).await? {
                return Err(String::from("the credential is lost"));
            }
            drop((first, second));
            // During a change, then during a removal.
            let mut outcomes = Vec::new();
            for removal in [false, true] {
                let passphrase = opened_by(&name).await?.ok_or("no passphrase is set")?;
                let new = if passphrase == PASS { OTHER } else { PASS };
                let keys = protector(&name);
                step("the unlock", unlock_keys(&keys, passphrase).await)?;
                let mut store = open(&name, &keys, &FAMILIES).await?;
                let other = protector(&name);
                step("the unlock", unlock_keys(&other, passphrase).await)?;
                let work = async {
                    if removal {
                        store.remove_passphrase(secret(passphrase)).await
                    } else {
                        store
                            .change_passphrase(secret(passphrase), secret(new))
                            .await
                    }
                };
                let (done, _) = both(work, open(&name, &other, &FAMILIES)).await;
                let by = opened_by(&name).await?;
                let wanted = match (done.is_ok(), removal) {
                    (false, _) => Some(passphrase),
                    (true, true) => None,
                    (true, false) => Some(new),
                };
                if by != wanted {
                    return Err(format!(
                        "removal {removal}, committed {}: another passphrase opens the store",
                        done.is_ok()
                    ));
                }
                outcomes.push(done.is_ok());
            }
            Ok(format!(
                "a tab that lost the store changed and removed nothing; taken over during a set, \
                 a change and a removal (committed: {}, {outcomes:?}) the store opened in exactly \
                 one state each time",
                set.is_ok()
            ))
        })
        .await
    })
}

/// Another tab's change and removal of the passphrase (SEC-129, SEC-130): a change that commits
/// while this tab unlocks is seen whole or not at all, and after a removal this tab says that no
/// passphrase is set, goes on, and can set one.
#[wasm_bindgen]
pub fn web_vault_tabs(prefix: String) -> Promise {
    report(async move {
        on_its_own(&prefix, "tabs", |name| async move {
            let mut first = filled(&name).await?;
            step("the set", first.set_passphrase(secret(PASS)).await)?;
            // Everything a change writes, put back afterwards so that it can commit at a chosen
            // moment.
            let old = kept_in(&name, KEYS).await?;
            step(
                "the change",
                first.change_passphrase(secret(PASS), secret(OTHER)).await,
            )?;
            let new = kept_in(&name, KEYS).await?;
            let database = raw_open(&name).await?;
            let put_all = |kept: &[(String, Option<Vec<u8>>)]| -> Result<(), String> {
                let failed = |_| String::from("the keys could not be put");
                let transaction = database
                    .transaction_with_str_and_mode(KEYS, IdbTransactionMode::Readwrite)
                    .map_err(failed)?;
                let keys = transaction.object_store(KEYS).map_err(failed)?;
                for (name, bytes) in kept {
                    let bytes = bytes.as_deref().ok_or("a key is not wrapped")?;
                    keys.put_with_key(&Uint8Array::new_from_slice(bytes), &JsValue::from_str(name))
                        .map_err(failed)?;
                }
                Ok(())
            };
            put_all(&old)?;
            let second = protector(&name);
            // The connection is open from here on, so that the unlock's first poll reads.
            let state = step("the state", Vault::state(&*second).await)?;
            if state != VaultState::Locked {
                return Err(format!("the second tab is {state:?}, not locked"));
            }
            let mut unlock = pin!(unlock_keys(&second, PASS));
            let early =
                std::future::poll_fn(|context| Poll::Ready(unlock.as_mut().poll(context))).await;
            if early.is_ready() {
                return Err(String::from("the unlock did not wait for the database"));
            }
            // Placed after the unlock's first reading and before anything it might read later.
            put_all(&new)?;
            step("an unlock during a change", unlock.await)?;
            let mut store = open(&name, &second, &FAMILIES).await?;
            reads(&store).await?.ok_or("the change broke the keys")?;
            drop(first);

            // The passphrase goes in another tab.
            let third = protector(&name);
            step("the unlock", unlock_keys(&third, OTHER).await)?;
            let mut remover = open(&name, &third, &FAMILIES).await?;
            step(
                "the removal",
                remover.remove_passphrase(secret(OTHER)).await,
            )?;
            drop((remover, store));
            let state = step("the state", Vault::state(&*second).await)?;
            if state != VaultState::NoPassphrase {
                return Err(format!("after the removal the second tab says {state:?}"));
            }
            store = open(&name, &second, &FAMILIES).await?;
            reads(&store)
                .await?
                .ok_or("the second tab reads no more after the removal")?;
            step("a new set", store.set_passphrase(secret(PASS)).await)?;
            drop(store);
            database.close();
            if opened_by(&name).await? != Some(PASS) {
                return Err(String::from("the new passphrase does not open the store"));
            }
            Ok(String::from(
                "an unlock during another tab's change read the keys as one; after a removal the \
                 tab said that no passphrase is set, read on and set one",
            ))
        })
        .await
    })
}

// ----- the saved keys ----------------------------------------------------------------------------

/// The saved service account keys below the root of the origin and after everything is erased:
/// below it an unlock gives the signer none and drops none (SEC-079); an erasure leaves the signer
/// none (SEC-092).
#[wasm_bindgen]
pub fn web_vault_saved_keys(prefix: String) -> Promise {
    report(async move {
        let private_key_pem = private_key().await?;
        on_its_own(&prefix, "saved", |name| async move {
            let mut store = filled(&name).await?;
            step("the set", store.set_passphrase(secret(PASS)).await)?;
            put_credential(&mut store).await?;
            let saved: SealedSigningKey = step(
                "saving a key",
                store
                    .save_signing_key(CREDENTIAL, private_key_pem, secret(PASS))
                    .await,
            )?;
            drop(store);
            let database = raw_open(&name).await?;
            let orphan = format!("{SIGNER_PREFIX}{ORPHAN}");
            let value: JsValue = Uint8Array::new_from_slice(&[7; 60]).into();
            let put = put_key(&database, &orphan, &value).await;
            database.close();
            put?;
            let mut left = Vec::new();
            for below_root in [true, false] {
                let signer = shared(WebSigner::new());
                let keys = shared(WebKeyProtector::named(&name).with_signer(Arc::clone(&signer)));
                let unlocking = Unlocking {
                    families: key_families(),
                    below_root,
                    ..unlocking(false)
                };
                step("the unlock", keys.unlock(secret(PASS), unlocking).await)?;
                drop(open(&name, &keys, &FAMILIES).await?);
                if signer.held_key(&saved).is_some() == below_root {
                    return Err(format!(
                        "below the root {below_root}, the signer holds the saved key: {}",
                        !below_root
                    ));
                }
                let kept = kept_in(&name, KEYS).await?;
                left.push(
                    kept.iter()
                        .filter(|(name, _)| name.starts_with(SIGNER_PREFIX))
                        .count(),
                );
                if !below_root {
                    step("the erasure", keys.erase().await)?;
                    if signer.held_key(&saved).is_some() {
                        return Err(String::from("after the erasure the signer holds the key"));
                    }
                }
            }
            if left != [2, 1] {
                return Err(format!(
                    "{left:?} saved keys were left below the root and at it, not 2 and 1"
                ));
            }
            Ok(String::from(
                "below the root the signer was given no saved key and none was dropped; at the \
                 root it held the key until everything was erased",
            ))
        })
        .await
    })
}
