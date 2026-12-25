//! The browser probe: test code only, never part of the app. The app's binary does not include it
//! and nothing in the app calls it.
//!
//! `cargo xtask wasm smoke` builds it for `wasm32-unknown-unknown` and binds it with
//! `wasm-bindgen --target web`; the browser tests of `crates/testkit/tests/web` serve the two
//! files beside the app's build, import the script into the app's page (same origin, so the
//! same IndexedDB, Web Locks and WebCrypto as the app) and call the functions below, each of
//! which answers with one line that starts with `pass:` or `fail:` and says what the browser
//! answered. It needs a browser: on other targets it is an empty program.
//!
//! What it runs:
//!
//! - [`conformance`]: the conformance suite of the `KvStore` port (ADR-0006) against
//!   `IndexedDbStore`, on a new database for each check;
//! - [`store_on_indexeddb`]: the store crate on `IndexedDbStore` with the test kit's key fake: a
//!   new store, records read back after the database was closed and opened again, a rewrite;
//! - [`epoch_fence`]: two connections, as two tabs: the second takes the store over, and the
//!   first can no longer write (ARC-045);
//! - [`instance_lock`]: the Web Lock of the store, refused to a second holder, released, taken
//!   over (ARC-045, LOC-031);
//! - [`copy_before_migration`]: the copy of LOC-022 holds every record, over several pages;
//! - [`key_order`]: the keys the store writes come back from IndexedDB in byte order (LOC-063);
//! - [`file_source`]: the `FileSource` over a `File` the page makes and over bytes, read in
//!   pieces;
//! - [`download_link`]: the `FileSink` of downloads, its link read and never clicked;
//! - [`clock`]: the conformance checks of the `Clock` port's `sleep` against `BrowserClock`, on
//!   `setTimeout`;
//! - [`placement`]: whether a request placed from a continuation of a Rust future, which runs as
//!   a microtask during a request's success event, is still admitted, whether one placed after
//!   awaiting a WebCrypto call is refused or admitted, which differs by engine (KC-089), and the
//!   durability the adapter's write transactions report (KC-335);
//! - [`late_request`]: a request the adapter awaits only after it has ended still gives its
//!   outcome, where a handler set after its event would wait for ever.
//!
//! The browser's vault through its adapters (`mod vault`), for `crates/testkit/tests/web/vault.rs`:
//!
//! - `vault_contract`: the key protector's contract, as the desktop one's tests show it;
//! - `vault_keep` and `vault_reopened`: keys and seals kept, then opened in a later document,
//!   and every record of the database read to show that only `keys` holds key objects;
//! - `vault_drops`: `forget`, `retain` and `erase`;
//! - `vault_extractable`: keys that script could read, put where the adapter keeps its own, are
//!   refused as damaged keys are (SEC-003);
//! - `signer_import` and `signer_after_reload`: the signer's key object, its JWT and refusals,
//!   and its handle after a reload;
//! - `opener_addresses`: the opener, with `window.open` replaced by a recorder;
//! - `storage_persistence`: what `navigator.storage.persisted()` answers, and whether the
//!   browser is one in which Settings → Data says that Safari deletes saved data after seven
//!   days (SEC-077).
//!
//! The app's store as the app opens it (`mod app`), through the engine and the adapters of
//! `src/store.rs`, for `crates/testkit/tests/web/app_store.rs`:
//!
//! - `app_store_keep` and `app_store_reopened`: a setting written, then read in a later document;
//!   before the engine, the second runs each step of opening an existing store alone (a keyed
//!   hash, a strict write, a conditional write, the key protector's conditional `retain`, the
//!   store's opening and the reading of a setting through it), and a failure carries the last
//!   lines the engine and the store logged as each phase began;
//! - `app_second_tab`: a second engine finds the store held and cannot change it, and the key
//!   protector deletes no key under an epoch that no longer holds;
//! - `app_erase`: **Erase all data** leaves no database, closes the store, and the next opening
//!   makes a new one, without a reload.
//!
//! A page left with a write in flight (`mod leaving`), for `crates/testkit/tests/web/leaving.rs`
//! (LOC-069):
//!
//! - `leave_in_flight` and `after_leave`: a strict write kept in flight through the adapters in
//!   one document, and a strict write to the same database in the next, which must finish;
//! - `leave_in_flight_unrecorded` and `after_leave_unrecorded`: the same with a write made with
//!   IndexedDB directly, which no listener ends; what the next document's write did is recorded,
//!   not judged, with whether an upgrade to a higher version frees it (KC-447, KC-448, KC-451);
//! - `reload_when_shown_again`: the probe's page loads again when it is shown again out of the
//!   back/forward cache, as the app's does.
//!
//! The passphrase of the web vault (`browser_probe/web_vault.rs`), for
//! `crates/testkit/tests/web/web_vault.rs` (SEC-078, SEC-129, SEC-130):
//!
//! - `web_vault_vector` and `web_vault_nfc`: the vector of the stored form, and the
//!   normalization of a passphrase;
//! - `web_vault_set`, `web_vault_reloaded` and `web_vault_changed`: the app's engine in three
//!   documents: a passphrase set and a credential saved, the store locked and unlocked with the
//!   saved key signing, then the passphrase changed and removed;
//! - `web_vault_costs`, `web_vault_moved_key`, `web_vault_interrupted` and `web_vault_copy`: a
//!   stored cost outside the bounds, a wrapped key under another name, a batch that does not
//!   commit, and the copy kept before a migration.
//!
//! What it leaves behind and what stays whole (`browser_probe/vault_guards.rs`), for the same
//! tests:
//!
//! - `web_vault_memory` and `web_vault_handles`: the module's memory after an unlock, and the key
//!   objects a session holds;
//! - `web_vault_large`: a set over a store of nearly 32 MiB;
//! - `web_vault_left_set`, `web_vault_left_change`, `web_vault_left_removal` and
//!   `web_vault_left_last`: four documents, the first three left while the batch of a set, a
//!   change and a removal is in flight;
//! - `web_vault_taken_over` and `web_vault_tabs`: a second tab that takes the store over, and one
//!   that changes or removes the passphrase;
//! - `web_vault_saved_keys`: the saved keys below the root, and after everything is erased.
//!
//! What a host of the interface needs of the page beside its canvas (`browser_probe/host.rs`), for
//! `crates/testkit/tests/web/host.rs`:
//!
//! - `host_unsaved`: the confirm-before-leave request, there only while an edit is unsaved;
//! - `host_shown_again`: that request taken back before a page shown again loads (LOC-069);
//! - `host_lock_given_up`: a lock whose request is given up while it waits stays with nobody;
//! - `host_drops`: files dropped on the page, each opened once and read in pieces;
//! - `host_online`: `navigator.onLine` and its events, with the answer replaced;
//! - `host_clipboard`: the clipboard's writer, against a stand-in of `navigator.clipboard`;
//! - `host_preferences`: a change of the media queries of motion and pointer;
//! - `host_take_over`: a second engine that takes the store over when it is asked to, and the
//!   first, which then lets go of it (ARC-045).
//!
//! The passphrase half of the browser key prototype of LOC-059 (`mod passphrase`), whose answers
//! are JSON that `crates/testkit/tests/web/passphrase.rs` judges, member by member:
//!
//! - `argon2id_in_the_browser`: Argon2id compiled to WebAssembly at the cost of SEC-078, its
//!   bytes compared with the desktop's, and the vector of RFC 9106;
//! - `passphrase_seal` and `passphrase_open`: family and index keys wrapped under a key derived
//!   from a passphrase, kept in IndexedDB as wrapped bytes, a salt and the cost, and unwrapped in
//!   a later document as keys script cannot read;
//! - `account_seal` and `account_open`: a service account key kept the same way and restored for
//!   signing only, which signs a JWT.

#[cfg(target_arch = "wasm32")]
mod probe {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;

    use firecraft_model::Error;
    use firecraft_platform_web::indexeddb::{
        COMPLETE, COPY_RECORDS, KEYS, LEGACY_COPY_SUFFIX, LEGACY_STATE, RECORDS,
        STORE_OBJECT_STORES,
    };
    use firecraft_platform_web::kv::{object_store_names, write_durability};
    use firecraft_platform_web::{
        BlobSource, BrowserClock, BrowserRandom, BrowserSpawner, DownloadSink, IndexedDbStore,
        WebInstanceLock,
    };
    use firecraft_ports::fakes::FakeKeyProtector;
    use firecraft_ports::{
        BoxFuture, FileSink, FileSource, InstanceGuard, KeyProtector, KeyRange, KvEntry, KvStore,
        Precondition, Random, Spawner, Table, WriteBatch,
    };
    use firecraft_store::{
        Change, Family, FamilySpec, Fencing, Found, Lookup, Ports, RecordKey, Store,
    };
    use firecraft_testkit::kv::{CHECKS, Options, run};
    use js_sys::futures::{JsFuture, future_to_promise};
    use js_sys::{Promise, Uint8Array};
    use wasm_bindgen::prelude::wasm_bindgen;
    use wasm_bindgen::{JsCast, JsValue};

    /// A family of the probe's own, found by natural key.
    struct Notes;

    impl Family for Notes {
        const SPEC: FamilySpec = FamilySpec::new("probe_notes", 1, Lookup::NaturalKey);
        type Record = String;
    }

    /// The error as the port carries it: its category and code, never a message (SEC-040).
    fn describe(error: &Error) -> String {
        format!("{:?} {}", error.category(), error.code().as_str())
    }

    /// The promise of a probe's report line.
    fn report(work: impl Future<Output = Result<String, String>> + 'static) -> Promise {
        future_to_promise(async move {
            let line = match work.await {
                Ok(line) => format!("pass: {line}"),
                Err(line) => format!("fail: {line}"),
            };
            Ok(JsValue::from_str(&line))
        })
    }

    async fn fresh(name: &str) -> Result<IndexedDbStore, String> {
        IndexedDbStore::delete_named(name)
            .await
            .map_err(|error| format!("{name} could not be deleted: {}", describe(&error)))?;
        IndexedDbStore::open_named(name)
            .await
            .map_err(|error| format!("{name} could not be opened: {}", describe(&error)))
    }

    async fn remove(name: &str) {
        // A database left behind is named by the next run's own deletion; nothing to report.
        let _ = IndexedDbStore::delete_named(name).await;
    }

    /// The conformance suite of ADR-0006 on IndexedDB, each check on a database of its own.
    #[wasm_bindgen]
    pub fn conformance(prefix: String) -> Promise {
        report(async move {
            let mut opened: Vec<String> = Vec::new();
            let names = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
            let counter = std::rc::Rc::new(std::cell::Cell::new(0_u32));
            let mut open = {
                let names = std::rc::Rc::clone(&names);
                let prefix = prefix.clone();
                move || -> BoxFuture<'static, Result<Box<dyn KvStore>, Error>> {
                    let number = counter.get().saturating_add(1);
                    counter.set(number);
                    let name = format!("{prefix}-{number}");
                    names.borrow_mut().push(name.clone());
                    Box::pin(async move {
                        IndexedDbStore::delete_named(&name).await?;
                        Ok(Box::new(IndexedDbStore::open_named(&name).await?) as Box<dyn KvStore>)
                    })
                }
            };
            let failures = run(&mut open, &Options::default()).await;
            opened.extend(names.borrow().iter().cloned());
            for name in &opened {
                remove(name).await;
            }
            if failures.is_empty() {
                Ok(format!("{} checks", CHECKS.len()))
            } else {
                Err(failures
                    .iter()
                    .map(|failure| format!("{failure:?}"))
                    .collect::<Vec<_>>()
                    .join("; "))
            }
        })
    }

    /// The conformance checks of `Clock::sleep` on the browser's clock. The prefix is unused:
    /// the checks keep nothing in the origin.
    #[wasm_bindgen]
    pub fn clock(_prefix: String) -> Promise {
        report(async move {
            let failures = firecraft_testkit::clock::run(&BrowserClock).await;
            if failures.is_empty() {
                Ok(format!("{} checks", firecraft_testkit::clock::CHECKS.len()))
            } else {
                Err(failures
                    .iter()
                    .map(|failure| format!("{failure:?}"))
                    .collect::<Vec<_>>()
                    .join("; "))
            }
        })
    }

    #[expect(
        clippy::arc_with_non_send_sync,
        reason = "the store's ports are shared through `Arc`; a browser page has one thread"
    )]
    fn ports(kv: IndexedDbStore, keys: &Arc<FakeKeyProtector>) -> Ports {
        Ports {
            kv: Arc::new(kv),
            keys: Arc::clone(keys) as Arc<dyn KeyProtector>,
            random: Arc::new(BrowserRandom) as Arc<dyn Random>,
            clock: Arc::new(BrowserClock),
        }
    }

    async fn open_store(name: &str, keys: &Arc<FakeKeyProtector>) -> Result<Store, String> {
        let kv = IndexedDbStore::open_named(name)
            .await
            .map_err(|error| format!("the database: {}", describe(&error)))?;
        Store::open(ports(kv, keys), &[Notes::SPEC], Fencing::Epoch)
            .await
            .map_err(|error| format!("the store: {}", describe(&error)))
    }

    fn key(text: &str) -> RecordKey {
        RecordKey::Natural(text.as_bytes().to_vec())
    }

    async fn read(store: &Store, name: &str) -> Result<Option<String>, String> {
        match store.get::<Notes>(&key(name)).await {
            Ok(Found::Present(record)) => Ok(Some(record)),
            Ok(Found::Missing) => Ok(None),
            Ok(Found::Unreadable(_)) => Err(format!("{name} is unreadable")),
            Err(error) => Err(format!("reading {name}: {}", describe(&error))),
        }
    }

    async fn expect(store: &Store, name: &str, wanted: &str, when: &str) -> Result<(), String> {
        let found = read(store, name).await?;
        if found.as_deref() == Some(wanted) {
            Ok(())
        } else {
            Err(format!("{when}: {name} holds {found:?}, not {wanted:?}"))
        }
    }

    /// The store crate on IndexedDB: a new store, two records, read back after the database was
    /// closed and opened again, a rewrite of the family, read back again.
    #[wasm_bindgen]
    pub fn store_on_indexeddb(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-store");
            drop(fresh(&name).await?);
            let outcome = async {
                // The key fake keeps its keys in memory, so the store is opened again in this
                // page, with the same fake; the web rule (only prepared keys exist) holds.
                let keys = Arc::new(FakeKeyProtector::new().generating());
                let mut store = open_store(&name, &keys).await?;
                for (record, text) in [("alpha", "first"), ("beta", "second")] {
                    store
                        .put::<Notes>(key(record), text.to_owned())
                        .await
                        .map_err(|error| format!("writing {record}: {}", describe(&error)))?;
                }
                drop(store);
                let mut store = open_store(&name, &keys).await?;
                expect(&store, "alpha", "first", "after reopening").await?;
                expect(&store, "beta", "second", "after reopening").await?;
                let before = store
                    .current(Notes::SPEC.id())
                    .map(|pointer| pointer.generation);
                store
                    .rewrite::<Notes>()
                    .await
                    .map_err(|error| format!("the rewrite: {}", describe(&error)))?;
                drop(store);
                let store = open_store(&name, &keys).await?;
                let after = store
                    .current(Notes::SPEC.id())
                    .map(|pointer| pointer.generation);
                expect(&store, "alpha", "first", "after the rewrite").await?;
                expect(&store, "beta", "second", "after the rewrite").await?;
                if before.is_none() || after <= before {
                    return Err(format!(
                        "the rewrite left the generation at {after:?} (was {before:?})"
                    ));
                }
                let listed = store
                    .list::<Notes>()
                    .await
                    .map_err(|error| format!("the listing: {}", describe(&error)))?;
                if listed.records.len() != 2 || !listed.unreadable.is_empty() {
                    return Err(format!(
                        "the listing holds {} records and {} unreadable",
                        listed.records.len(),
                        listed.unreadable.len()
                    ));
                }
                drop(store);
                let check = IndexedDbStore::open_named(&name)
                    .await
                    .map_err(|error| describe(&error))?;
                let mut stores = object_store_names(&check).map_err(|error| describe(&error))?;
                stores.sort();
                let mut declared = STORE_OBJECT_STORES.to_vec();
                declared.sort_unstable();
                if stores != declared {
                    return Err(format!(
                        "the database declares the object stores {stores:?}"
                    ));
                }
                Ok(format!(
                    "written, closed, opened, read; rewritten from generation {} to {}; \
                     object stores {stores:?}",
                    before.unwrap_or(0),
                    after.unwrap_or(0)
                ))
            }
            .await;
            remove(&name).await;
            outcome
        })
    }

    /// Two connections to one database, as two tabs: the second takes the store over by raising
    /// the epoch, and the first's next write changes nothing (ARC-045).
    #[wasm_bindgen]
    pub fn epoch_fence(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-epoch");
            drop(fresh(&name).await?);
            let outcome = async {
                let keys = Arc::new(FakeKeyProtector::new().generating());
                let mut first = open_store(&name, &keys).await?;
                first
                    .put::<Notes>(key("shared"), String::from("by the first tab"))
                    .await
                    .map_err(|error| format!("the first tab's write: {}", describe(&error)))?;
                let mut second = open_store(&name, &keys).await?;
                let refused = match first
                    .put::<Notes>(key("late"), String::from("after the takeover"))
                    .await
                {
                    Ok(()) => {
                        return Err(String::from("the first tab still wrote after the takeover"));
                    }
                    Err(error) => describe(&error),
                };
                second
                    .put::<Notes>(key("shared"), String::from("by the second tab"))
                    .await
                    .map_err(|error| format!("the second tab's write: {}", describe(&error)))?;
                if read(&second, "late").await?.is_some() {
                    return Err(String::from("the first tab's late write is in the store"));
                }
                expect(&second, "shared", "by the second tab", "after the takeover").await?;
                Ok(format!(
                    "the first tab's write after the takeover was refused with {refused}"
                ))
            }
            .await;
            remove(&name).await;
            outcome
        })
    }

    /// Yields to the browser until `done` holds, at most `rounds` times.
    async fn until(rounds: u32, done: impl Fn() -> bool) -> bool {
        for _ in 0..rounds {
            if done() {
                return true;
            }
            BrowserSpawner.yield_now().await;
        }
        done()
    }

    /// The store's Web Lock: one holder, refused to a second, released with its guard, and taken
    /// over (ARC-045, LOC-031).
    #[wasm_bindgen]
    pub fn instance_lock(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-lock");
            let first = WebInstanceLock::named(&name);
            let second = WebInstanceLock::named(&name);
            let held = first
                .acquire()
                .await
                .map_err(|error| format!("the first request: {}", describe(&error)))?
                .ok_or("the first request was not granted")?;
            let refused = second
                .acquire()
                .await
                .map_err(|error| format!("the second request: {}", describe(&error)))?;
            if refused.is_some() {
                return Err(String::from("a second holder was granted the lock"));
            }
            drop(held);
            let mut released = None;
            for _ in 0..50 {
                released = second
                    .acquire()
                    .await
                    .map_err(|error| format!("the request after release: {}", describe(&error)))?;
                if released.is_some() {
                    break;
                }
                BrowserSpawner.yield_now().await;
            }
            let taken = released.ok_or("the lock was not granted after its guard was dropped")?;
            let taker = first
                .take_over()
                .await
                .map_err(|error| format!("the takeover: {}", describe(&error)))?;
            if !until(200, || taken.is_lost()).await {
                return Err(String::from(
                    "the guard whose lock was taken over still holds it",
                ));
            }
            if taker.is_lost() {
                return Err(String::from(
                    "the guard that took the lock over reports it lost",
                ));
            }
            Ok(String::from(
                "granted once, refused to a second holder, granted after release, taken over \
                 with the loser told",
            ))
        })
    }

    /// The copy of LOC-022 holds every record, over more than one page of the copy.
    #[wasm_bindgen]
    pub fn copy_before_migration(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-copy");
            let kv = fresh(&name).await?;
            let outcome = async {
                let table = Table::new(RECORDS);
                let mut batch = WriteBatch::new();
                for index in 0..600_u32 {
                    batch = batch.put(
                        table,
                        format!("probe/g1/{index:016x}").into_bytes(),
                        index.to_be_bytes().to_vec(),
                    );
                }
                kv.write(batch).await.map_err(|error| describe(&error))?;
                kv.make_backup(unwritten_key())
                    .await
                    .map_err(|error| describe(&error))?;
                if !kv.has_backup().await.map_err(|error| describe(&error))? {
                    return Err(String::from("no copy after make_backup"));
                }
                let original = kv
                    .scan(table, KeyRange::all(), 1_000)
                    .await
                    .map_err(|error| describe(&error))?;
                let copied = copy_entries(&name).await?;
                if copied != original || copied.len() != 600 {
                    return Err(format!(
                        "the copy holds {} records, the store {}",
                        copied.len(),
                        original.len()
                    ));
                }
                kv.remove_backup(unwritten_key())
                    .await
                    .map_err(|error| describe(&error))?;
                if kv.has_backup().await.map_err(|error| describe(&error))? {
                    return Err(String::from("a copy after remove_backup"));
                }
                Ok(format!("{} records copied and removed", copied.len()))
            }
            .await;
            drop(kv);
            remove(&name).await;
            outcome
        })
    }

    /// The keys the store writes come back from IndexedDB in byte order (LOC-063).
    #[wasm_bindgen]
    pub fn key_order(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-order");
            let kv = fresh(&name).await?;
            let outcome = async {
                let mut keys: Vec<Vec<u8>> = [
                    "_meta/g1/count",
                    "_meta/g1/current/settings",
                    "_meta/g1/epoch",
                    "_meta/g10/count",
                    "_meta/g2/count",
                    "events/g1/0000000000000001",
                    "events/g1/00000000000000ff",
                    "events/g1/0000000000000100",
                    "events/g12/0000000000000001",
                    "events/g2/0000000000000001",
                    "settings/g1/00",
                    "settings/g1/ff",
                ]
                .iter()
                .rev()
                .map(|key| key.as_bytes().to_vec())
                .collect();
                let table = Table::new(RECORDS);
                for key in &keys {
                    kv.write(WriteBatch::new().put(table, key.clone(), Vec::new()))
                        .await
                        .map_err(|error| describe(&error))?;
                }
                let found: Vec<Vec<u8>> = kv
                    .scan(table, KeyRange::all(), 100)
                    .await
                    .map_err(|error| describe(&error))?
                    .into_iter()
                    .map(|(key, _)| key)
                    .collect();
                keys.sort();
                if found == keys {
                    Ok(format!("{} store keys in byte order", keys.len()))
                } else {
                    Err(format!(
                        "IndexedDB returned {:?}",
                        found
                            .iter()
                            .map(|key| String::from_utf8_lossy(key).into_owned())
                            .collect::<Vec<_>>()
                    ))
                }
            }
            .await;
            drop(kv);
            remove(&name).await;
            outcome
        })
    }

    /// Calls `method` of `target` with `arguments`.
    fn call(target: &JsValue, method: &str, arguments: &[JsValue]) -> Result<JsValue, JsValue> {
        let function: js_sys::Function =
            js_sys::Reflect::get(target, &method.into())?.dyn_into()?;
        let list = js_sys::Array::new();
        for argument in arguments {
            list.push(argument);
        }
        function.apply(target, &list)
    }

    /// The name of what `value` threw, or a description of it.
    fn name_of(value: &JsValue) -> String {
        js_sys::Reflect::get(value, &"name".into())
            .ok()
            .and_then(|name| name.as_string())
            .unwrap_or_else(|| String::from("a value without a name"))
    }

    /// A promise of the request's success or failure.
    fn request_done(request: &JsValue) -> Result<Promise, JsValue> {
        let request = request.clone();
        Ok(Promise::new(&mut |resolve, reject| {
            let _ = js_sys::Reflect::set(&request, &"onsuccess".into(), &resolve);
            let _ = js_sys::Reflect::set(&request, &"onerror".into(), &reject);
        }))
    }

    /// A promise of the transaction's end: `complete` resolves, `abort` rejects.
    fn transaction_done(transaction: &JsValue) -> Promise {
        let transaction = transaction.clone();
        Promise::new(&mut |resolve, reject| {
            let _ = js_sys::Reflect::set(&transaction, &"oncomplete".into(), &resolve);
            let _ = js_sys::Reflect::set(&transaction, &"onabort".into(), &reject);
        })
    }

    /// Places a `put` of `key` on the object store of `transaction` after `wait`, and says
    /// whether the browser admitted it and whether it was committed.
    async fn placed_after(
        database: &JsValue,
        key: &str,
        wait: impl AsyncFnOnce(&JsValue) -> Result<(), JsValue>,
    ) -> Result<String, JsValue> {
        let transaction = call(
            database,
            "transaction",
            &[JsValue::from_str(RECORDS), JsValue::from_str("readwrite")],
        )?;
        let ended = transaction_done(&transaction);
        let store = call(&transaction, "objectStore", &[JsValue::from_str(RECORDS)])?;
        wait(&store).await?;
        let placed = call(
            &store,
            "put",
            &[
                Uint8Array::new_from_slice(b"v").into(),
                JsValue::from_str(key),
            ],
        );
        let admitted = match &placed {
            Ok(_) => String::from("admitted"),
            Err(thrown) => format!("refused with {}", name_of(thrown)),
        };
        let committed = match JsFuture::from(ended).await {
            Ok(_) => "committed",
            Err(_) => "aborted",
        };
        Ok(format!("{admitted}, transaction {committed}"))
    }

    /// Where an engine admits a request (KC-089), and the durability of the adapter's writes
    /// (KC-335).
    #[wasm_bindgen]
    pub fn placement(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-placement");
            let kv = fresh(&name).await?;
            let durability = write_durability(&kv)
                .map_err(|error| describe(&error))?
                .unwrap_or_else(|| String::from("not reported"));
            drop(kv);
            let outcome = async {
                let window = web_sys::window().ok_or_else(|| JsValue::from_str("no window"))?;
                let factory = window
                    .indexed_db()?
                    .ok_or_else(|| JsValue::from_str("no IndexedDB"))?;
                let open: JsValue = factory.open(&name)?.into();
                JsFuture::from(request_done(&open)?).await?;
                let database = js_sys::Reflect::get(&open, &"result".into())?;
                // A continuation of a Rust future, run as a microtask during the read's success
                // event.
                let microtask = placed_after(&database, "after-a-request", async |store| {
                    let read = call(store, "get", &[JsValue::from_str("absent")])?;
                    JsFuture::from(request_done(&read)?).await.map(|_| ())
                })
                .await?;
                // After awaiting a WebCrypto call. Engines differ in whether the transaction
                // is still active then (KC-089).
                let crypto = placed_after(&database, "after-crypto", async |_store| {
                    let subtle = window.crypto()?.subtle();
                    let digest = subtle.digest_with_str_and_u8_array("SHA-256", &[1, 2, 3])?;
                    JsFuture::from(digest).await.map(|_| ())
                })
                .await?;
                let _ = call(&database, "close", &[]);
                Ok::<_, JsValue>(format!(
                    "a put from a future's continuation during a success event: {microtask}; \
                     a put after awaiting WebCrypto: {crypto}; write durability: {durability}"
                ))
            }
            .await
            .map_err(|thrown| format!("the probe itself failed: {}", name_of(&thrown)));
            remove(&name).await;
            let line = outcome?;
            // KC-089: the adapter places no request from a continuation and none after a wait,
            // so what an engine answers to either is recorded, not required. What fails is an
            // answer that is neither of the two an engine may give after the WebCrypto wait: the
            // put refused as placed on an inactive transaction, or admitted, and the transaction
            // committed in both.
            let whole = [
                "refused with TransactionInactiveError, transaction committed;",
                "admitted, transaction committed;",
            ]
            .iter()
            .any(|answer| line.contains(&format!("after awaiting WebCrypto: {answer}")));
            // LOC-030: every write transaction of the adapter asks for durability `strict`, and
            // the engine reads it back as such (KC-335); an engine that reports another value,
            // or none, fails.
            let strict = line.ends_with("write durability: strict");
            if whole && strict { Ok(line) } else { Err(line) }
        })
    }

    /// Two requests of one read-only transaction, awaited through the adapter's wait only after
    /// both have ended, as a scan awaits its second request after its first: each must still
    /// give its outcome (a record, and none), where a wait that set its handlers after the
    /// events had fired would never end (ARC-024).
    #[wasm_bindgen]
    pub fn late_request(prefix: String) -> Promise {
        use firecraft_platform_web::kv::finished;
        report(async move {
            let name = format!("{prefix}-late");
            let kv = fresh(&name).await?;
            kv.write(WriteBatch::new().put(
                Table::new(RECORDS),
                b"present".to_vec(),
                b"v".to_vec(),
            ))
            .await
            .map_err(|error| format!("the record was not written: {}", describe(&error)))?;
            kv.close();
            drop(kv);
            let outcome = async {
                let factory = web_sys::window()
                    .and_then(|window| window.indexed_db().ok().flatten())
                    .ok_or("no IndexedDB")?;
                let open = factory
                    .open(&name)
                    .map_err(|thrown| format!("open threw {}", name_of(&thrown)))?;
                let database: web_sys::IdbDatabase = finished(&open, false)
                    .await
                    .map_err(|error| format!("open: {}", describe(&error)))?
                    .dyn_into()
                    .map_err(|_| "open gave no database")?;
                let placed = database
                    .transaction_with_str(RECORDS)
                    .and_then(|transaction| transaction.object_store(RECORDS))
                    .and_then(|store| {
                        Ok((
                            store.get(&JsValue::from_str("present"))?,
                            store.get(&JsValue::from_str("absent"))?,
                        ))
                    });
                let result = match placed {
                    Ok((present, absent)) => {
                        // Nothing waits on either request while they run.
                        super::app::pause(300).await;
                        let state = |request: &web_sys::IdbRequest| {
                            js_sys::Reflect::get(request, &"readyState".into())
                                .ok()
                                .and_then(|value| value.as_string())
                                .unwrap_or_default()
                        };
                        if state(&present) != "done" || state(&absent) != "done" {
                            Err(String::from(
                                "the requests had not ended after 300 ms, so nothing was shown",
                            ))
                        } else {
                            let present = super::app::within("late-request", finished(&present, false))
                                .await?
                                .map_err(|error| format!("late-request: {}", describe(&error)))?;
                            let absent = super::app::within("late-absent", finished(&absent, false))
                                .await?
                                .map_err(|error| format!("late-absent: {}", describe(&error)))?;
                            let bytes = present.dyn_into::<Uint8Array>().map(|bytes| bytes.to_vec());
                            if bytes.as_deref() == Ok(b"v".as_slice()) && absent.is_undefined() {
                                Ok(String::from(
                                    "two requests awaited after they had ended gave the record and none",
                                ))
                            } else {
                                Err(String::from(
                                    "two requests awaited after they had ended gave other values",
                                ))
                            }
                        }
                    }
                    Err(thrown) => Err(format!("the reads threw {}", name_of(&thrown))),
                };
                database.close();
                result
            }
            .await;
            remove(&name).await;
            outcome
        })
    }

    /// Bytes with no short period, so that a piece out of place shows.
    fn pattern(len: usize) -> Vec<u8> {
        (0..len)
            .map(|index| u8::try_from((index.wrapping_mul(7) ^ (index >> 9)) & 0xff).unwrap_or(0))
            .collect()
    }

    /// Reads `source` to its end with the piece sizes of `sizes`, in turn, and checks every
    /// piece against its size.
    async fn read_in_pieces(
        source: &mut dyn FileSource,
        sizes: &[usize],
    ) -> Result<Vec<u8>, String> {
        let mut read = Vec::new();
        let mut turn = 0_usize;
        loop {
            let max = sizes
                .get(turn.checked_rem(sizes.len()).unwrap_or(0))
                .copied()
                .unwrap_or(1);
            turn = turn.wrapping_add(1);
            match source.read(max).await.map_err(|error| describe(&error))? {
                Some(piece) if piece.is_empty() || piece.len() > max => {
                    return Err(format!(
                        "a piece of {} bytes for a limit of {max}",
                        piece.len()
                    ));
                }
                Some(piece) => read.extend_from_slice(&piece),
                None => return Ok(read),
            }
        }
    }

    /// A source over a `File` the page makes, as a file input or a drop hands one over, and one
    /// over bytes, as a paste: read in pieces, each no longer than asked, together the file.
    #[wasm_bindgen]
    pub fn file_source(_prefix: String) -> Promise {
        report(async move {
            let bytes = pattern(3 * 1024 * 1024 + 17);
            let parts = js_sys::Array::of1(&Uint8Array::from(bytes.as_slice()));
            let file = web_sys::File::new_with_u8_array_sequence(&parts, "probe settings.json")
                .map_err(|thrown| {
                    format!("the page could not make a File: {}", name_of(&thrown))
                })?;
            let mut source = BlobSource::from_file(file);
            if source.name() != "probe settings.json" || source.size() != Some(3_145_745) {
                return Err(format!(
                    "name {:?}, size {:?}",
                    source.name(),
                    source.size()
                ));
            }
            let read = read_in_pieces(&mut source, &[65_536, 1, 1_000_003, 4_096]).await?;
            if read != bytes {
                return Err(format!(
                    "read back {} bytes that differ from the file",
                    read.len()
                ));
            }
            let pasted = pattern(70_000);
            let mut source =
                BlobSource::from_bytes("pasted", &pasted).map_err(|error| describe(&error))?;
            let read = read_in_pieces(&mut source, &[65_536]).await?;
            if read != pasted {
                return Err(String::from("the pasted bytes read back differ"));
            }
            Ok(String::from(
                "3 MiB read from a File in pieces of 1 byte to 1 MB, 70 kB from bytes",
            ))
        })
    }

    /// A download sink: its parts joined into the link's `Blob`, the link named safely. The link
    /// is read, never clicked, so nothing reaches the machine's download folder.
    #[wasm_bindgen]
    pub fn download_link(_prefix: String) -> Promise {
        report(async move {
            let mut sink = DownloadSink::new("../probe\\settings\u{202e}.json");
            let bytes = pattern(1_500_000);
            for part in bytes.chunks(400_000) {
                sink.write(part.to_vec())
                    .await
                    .map_err(|error| describe(&error))?;
            }
            let (link, url) = sink.into_link().map_err(|error| describe(&error))?;
            let outcome = async {
                let download = link.download();
                if download != "probesettings.json" {
                    return Err(format!("the link's download name is {download:?}"));
                }
                if link.href() != url || !url.starts_with("blob:") {
                    return Err(String::from("the link does not point at its object URL"));
                }
                let window = web_sys::window().ok_or("no window")?;
                let response: web_sys::Response = JsFuture::from(window.fetch_with_str(&url))
                    .await
                    .map_err(|thrown| format!("fetching the object URL: {}", name_of(&thrown)))?
                    .unchecked_into();
                let buffer = JsFuture::from(
                    response
                        .array_buffer()
                        .map_err(|thrown| format!("reading it: {}", name_of(&thrown)))?,
                )
                .await
                .map_err(|thrown| format!("reading it: {}", name_of(&thrown)))?;
                let read = Uint8Array::new(&buffer).to_vec();
                if read == bytes {
                    Ok(format!(
                        "name {download:?}, {} bytes behind a blob: URL",
                        read.len()
                    ))
                } else {
                    Err(format!(
                        "the link's Blob holds {} bytes that differ",
                        read.len()
                    ))
                }
            }
            .await;
            let _ = web_sys::Url::revoke_object_url(&url);
            outcome
        })
    }

    // ----- The copy in the store's own database, the bounded takeover and the lost lock -------
    //
    // What these functions run:
    //
    // - [`copy_under_condition`]: the adapter, two connections as two tabs: the copy is made and
    //   removed only while the condition the store passes (its epoch record) holds, in the
    //   transaction that writes it, and never without one (LOC-022, ARC-045);
    // - [`copy_cut_short`]: an unfinished copy is not taken for a whole one, the tab that lost
    //   the store leaves it untouched, and the holder's next copy replaces it;
    // - [`copy_fence`]: the store crate, two tabs, a migration: the tab that lost the store can
    //   neither make its own copy over the holder's nor remove the holder's copy (LOC-022,
    //   ARC-045);
    // - [`upgrade_from_version_1`]: a database written by the build before this one, alone and
    //   with the second database where that build kept its copy, is upgraded in place, and that
    //   second database is adopted and deleted only by a call under the condition; a database of
    //   a newer version is refused untouched (LOC-023);
    // - [`bounded_takeover`]: two connections open the store at the same moment, several rounds:
    //   each ends opened or with `store.epoch.takeover_failed`, and exactly one tab writes;
    // - [`lock_lost_future`]: the future of `InstanceGuard::lost` completes on a takeover and not
    //   before;
    // - [`copy_goes_with_deleted_data`]: the store crate: deleting a record and clearing a family
    //   each delete the copy kept before a migration, which then holds nothing of what was
    //   deleted, and a write that deletes nothing leaves it (LOC-073).

    /// A family of the probe's own at schema version 2, which reads the records of [`Notes`]:
    /// opening a store of [`Notes`] with it starts a migration, and so a copy (LOC-022).
    struct NotesV2;

    impl Family for NotesV2 {
        const SPEC: FamilySpec = FamilySpec::new("probe_notes", 2, Lookup::NaturalKey);
        type Record = String;

        fn decode(_schema_version: u32, plaintext: &[u8]) -> Option<String> {
            plain_json_string(plaintext)
        }
    }

    /// A record of [`Notes`] or [`NotesV2`], which the store wrote as a JSON string: `"` text
    /// `"` without escapes, which is all the probe writes.
    fn plain_json_string(plaintext: &[u8]) -> Option<String> {
        let text = std::str::from_utf8(plaintext).ok()?;
        let inner = text.strip_prefix('"')?.strip_suffix('"')?;
        (!inner.contains(['"', '\\'])).then(|| inner.to_owned())
    }

    /// The key whose bytes the condition of [`copy_under_condition`] names, as an epoch record.
    const FENCE_KEY: &[u8] = b"probe-fence";

    /// The condition that [`FENCE_KEY`] holds `value`.
    fn fence(value: &[u8]) -> Option<Precondition> {
        Some(Precondition {
            table: Table::new(RECORDS),
            key: FENCE_KEY.to_vec(),
            expected: Some(value.to_vec()),
        })
    }

    /// A condition that holds in any store: a key nothing writes is absent.
    fn unwritten_key() -> Option<Precondition> {
        Some(Precondition {
            table: Table::new(RECORDS),
            key: b"probe-never-written".to_vec(),
            expected: None,
        })
    }

    /// The browser's IndexedDB factory, as a value.
    fn indexeddb() -> Result<JsValue, String> {
        let window = web_sys::window().ok_or("no window")?;
        js_sys::Reflect::get(&window, &"indexedDB".into())
            .map_err(|thrown| format!("no IndexedDB: {}", name_of(&thrown)))
    }

    /// Opens the database `name` outside the adapter, at `version` (as it is when `None`),
    /// creating the object stores `create` in an upgrade.
    async fn raw_open(
        name: &str,
        version: Option<u32>,
        create: &[&str],
    ) -> Result<JsValue, String> {
        let factory = indexeddb()?;
        let mut arguments = vec![JsValue::from_str(name)];
        if let Some(version) = version {
            arguments.push(JsValue::from(version));
        }
        let request = call(&factory, "open", &arguments)
            .map_err(|thrown| format!("opening {name}: {}", name_of(&thrown)))?;
        let stores: Vec<String> = create.iter().map(|store| (*store).to_owned()).collect();
        let upgrading = request.clone();
        let upgrade =
            wasm_bindgen::closure::Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
                let Ok(database) = js_sys::Reflect::get(&upgrading, &"result".into()) else {
                    return;
                };
                for store in &stores {
                    let _ = call(&database, "createObjectStore", &[JsValue::from_str(store)]);
                }
            });
        let _ = js_sys::Reflect::set(&request, &"onupgradeneeded".into(), upgrade.as_ref());
        let done = request_done(&request)
            .map_err(|thrown| format!("opening {name}: {}", name_of(&thrown)))?;
        let opened = JsFuture::from(done).await;
        drop(upgrade);
        opened.map_err(|_| {
            let error = js_sys::Reflect::get(&request, &"error".into()).unwrap_or_default();
            format!("opening {name}: {}", name_of(&error))
        })?;
        js_sys::Reflect::get(&request, &"result".into())
            .map_err(|thrown| format!("opening {name}: {}", name_of(&thrown)))
    }

    /// Closes a database opened by [`raw_open`].
    fn raw_close(database: &JsValue) {
        let _ = call(database, "close", &[]);
    }

    /// Puts `entries` into the object store `store` of `database` in one transaction.
    async fn raw_put(
        database: &JsValue,
        store: &str,
        entries: &[(JsValue, JsValue)],
    ) -> Result<(), String> {
        let failed = |thrown: JsValue| format!("writing {store}: {}", name_of(&thrown));
        let transaction = call(
            database,
            "transaction",
            &[JsValue::from_str(store), JsValue::from_str("readwrite")],
        )
        .map_err(failed)?;
        let ended = transaction_done(&transaction);
        let target =
            call(&transaction, "objectStore", &[JsValue::from_str(store)]).map_err(failed)?;
        for (key, value) in entries {
            call(&target, "put", &[value.clone(), key.clone()]).map_err(failed)?;
        }
        JsFuture::from(ended).await.map(|_| ()).map_err(failed)
    }

    /// Every key and value of the object store `store` of `database`.
    async fn raw_entries(
        database: &JsValue,
        store: &str,
    ) -> Result<Vec<(JsValue, JsValue)>, String> {
        let failed = |thrown: JsValue| format!("reading {store}: {}", name_of(&thrown));
        let transaction =
            call(database, "transaction", &[JsValue::from_str(store)]).map_err(failed)?;
        let source =
            call(&transaction, "objectStore", &[JsValue::from_str(store)]).map_err(failed)?;
        let keys = call(&source, "getAllKeys", &[]).map_err(failed)?;
        let values = call(&source, "getAll", &[]).map_err(failed)?;
        JsFuture::from(request_done(&keys).map_err(failed)?)
            .await
            .map_err(failed)?;
        JsFuture::from(request_done(&values).map_err(failed)?)
            .await
            .map_err(failed)?;
        let keys: js_sys::Array = js_sys::Reflect::get(&keys, &"result".into())
            .map_err(failed)?
            .unchecked_into();
        let values: js_sys::Array = js_sys::Reflect::get(&values, &"result".into())
            .map_err(failed)?
            .unchecked_into();
        Ok(keys.iter().zip(values.iter()).collect())
    }

    /// The key bytes and value bytes of an entry of the object store `records` or its copy.
    fn as_entry((key, value): (JsValue, JsValue)) -> Result<KvEntry, String> {
        let key = key
            .as_string()
            .and_then(|text| firecraft_platform_web::indexeddb::bytes_of(&text))
            .ok_or("a key that is not a string of bytes")?;
        let value = value
            .dyn_ref::<Uint8Array>()
            .map(Uint8Array::to_vec)
            .ok_or("a value that is not bytes")?;
        Ok((key, value))
    }

    /// What the copy of the store `name` holds in its object store of the records.
    async fn copy_entries(name: &str) -> Result<Vec<KvEntry>, String> {
        let database = raw_open(name, None, &[]).await?;
        let entries = raw_entries(&database, COPY_RECORDS).await;
        raw_close(&database);
        entries?.into_iter().map(as_entry).collect()
    }

    /// Whether the database `name` exists, where the browser says (`indexedDB.databases()`).
    async fn database_exists(name: &str) -> Option<bool> {
        let factory = indexeddb().ok()?;
        let listed = call(&factory, "databases", &[]).ok()?;
        let found: js_sys::Array = JsFuture::from(listed.dyn_into::<Promise>().ok()?)
            .await
            .ok()?
            .dyn_into()
            .ok()?;
        Some(found.iter().any(|entry| {
            js_sys::Reflect::get(&entry, &"name".into())
                .ok()
                .and_then(|value| value.as_string())
                .is_some_and(|found| found == name)
        }))
    }

    /// The code `outcome` failed with, when it is one of `codes`; otherwise what it did instead.
    fn refused_with(
        outcome: Result<(), Error>,
        codes: &[&str],
        what: &str,
    ) -> Result<String, String> {
        match outcome {
            Err(error) if codes.contains(&error.code().as_str()) => {
                Ok(error.code().as_str().to_owned())
            }
            Err(error) => Err(format!("{what} failed with {}", describe(&error))),
            Ok(()) => Err(format!("{what} was not refused")),
        }
    }

    async fn has_copy(kv: &IndexedDbStore, who: &str) -> Result<bool, String> {
        kv.has_backup()
            .await
            .map_err(|error| format!("{who}'s has_backup: {}", describe(&error)))
    }

    /// The copy made and removed only under its condition, with two connections as two tabs.
    #[wasm_bindgen]
    pub fn copy_under_condition(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-condition");
            let first = fresh(&name).await?;
            let outcome = async {
                let table = Table::new(RECORDS);
                let mut batch = WriteBatch::new().put(table, FENCE_KEY.to_vec(), b"e1".to_vec());
                for index in 0..300_u32 {
                    batch = batch.put(
                        table,
                        format!("probe/g1/{index:016x}").into_bytes(),
                        index.to_be_bytes().to_vec(),
                    );
                }
                first.write(batch).await.map_err(|error| describe(&error))?;
                let second = IndexedDbStore::open_named(&name)
                    .await
                    .map_err(|error| format!("the second tab: {}", describe(&error)))?;
                // The second tab takes the store over: the condition the first holds is gone.
                second
                    .write(WriteBatch::new().put(table, FENCE_KEY.to_vec(), b"e2".to_vec()))
                    .await
                    .map_err(|error| format!("the takeover: {}", describe(&error)))?;
                let mut steps = Vec::new();
                let code = refused_with(
                    first.make_backup(fence(b"e1")).await,
                    &["kv.precondition.failed"],
                    "the first tab's make_backup",
                )?;
                if has_copy(&first, "the first tab").await?
                    || !copy_entries(&name).await?.is_empty()
                {
                    return Err(String::from("the first tab made a copy after the takeover"));
                }
                steps.push(format!(
                    "the first tab's copy after the takeover: refused with {code}, nothing copied"
                ));
                second.make_backup(fence(b"e2")).await.map_err(|error| {
                    format!("the second tab's make_backup: {}", describe(&error))
                })?;
                let stored = second
                    .scan(table, KeyRange::all(), 1_000)
                    .await
                    .map_err(|error| describe(&error))?;
                let copied = copy_entries(&name).await?;
                if !has_copy(&second, "the second tab").await? || copied != stored {
                    return Err(format!(
                        "the second tab's copy holds {} entries, the store {}",
                        copied.len(),
                        stored.len()
                    ));
                }
                steps.push(format!(
                    "the second tab's copy: {} entries, whole",
                    copied.len()
                ));
                let code = refused_with(
                    first.remove_backup(fence(b"e1")).await,
                    &["kv.precondition.failed"],
                    "the first tab's remove_backup",
                )?;
                if !has_copy(&second, "the second tab").await?
                    || copy_entries(&name).await? != copied
                {
                    return Err(String::from(
                        "the first tab removed or changed the second tab's copy",
                    ));
                }
                steps.push(format!(
                    "the first tab's removal: refused with {code}, the copy kept"
                ));
                let code = refused_with(
                    first.make_backup(None).await,
                    &["kv.backup.unfenced"],
                    "make_backup without a condition",
                )?;
                let removal = refused_with(
                    second.remove_backup(None).await,
                    &["kv.backup.unfenced"],
                    "remove_backup without a condition",
                )?;
                steps.push(format!(
                    "without a condition: refused with {code} and {removal}"
                ));
                second.remove_backup(fence(b"e2")).await.map_err(|error| {
                    format!("the second tab's remove_backup: {}", describe(&error))
                })?;
                if has_copy(&second, "the second tab").await?
                    || !copy_entries(&name).await?.is_empty()
                {
                    return Err(String::from("a copy after the second tab removed it"));
                }
                steps.push(String::from("the second tab's removal: done, nothing left"));
                drop(second);
                Ok(steps.join("; "))
            }
            .await;
            drop(first);
            remove(&name).await;
            outcome
        })
    }

    /// An unfinished copy: not reported, left alone by the tab that lost the store, replaced by
    /// the holder's next copy.
    #[wasm_bindgen]
    pub fn copy_cut_short(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-cut");
            let first = fresh(&name).await?;
            let outcome = async {
                let table = Table::new(RECORDS);
                let batch = WriteBatch::new()
                    .put(table, FENCE_KEY.to_vec(), b"e1".to_vec())
                    .put(table, b"probe/g1/1".to_vec(), b"one".to_vec());
                first.write(batch).await.map_err(|error| describe(&error))?;
                // A copy cut short: a page of it written, its mark never.
                let database = raw_open(&name, None, &[]).await?;
                let stray = (
                    JsValue::from_str("probe/g1/stray"),
                    JsValue::from(Uint8Array::new_from_slice(b"half")),
                );
                let written = raw_put(&database, COPY_RECORDS, &[stray]).await;
                raw_close(&database);
                written?;
                let mut steps = Vec::new();
                if has_copy(&first, "the first tab").await? {
                    return Err(String::from("an unfinished copy was reported as a copy"));
                }
                steps.push(String::from("an unfinished copy: not reported"));
                let second = IndexedDbStore::open_named(&name)
                    .await
                    .map_err(|error| format!("the second tab: {}", describe(&error)))?;
                second
                    .write(WriteBatch::new().put(table, FENCE_KEY.to_vec(), b"e2".to_vec()))
                    .await
                    .map_err(|error| format!("the takeover: {}", describe(&error)))?;
                let code = refused_with(
                    first.make_backup(fence(b"e1")).await,
                    &["kv.precondition.failed"],
                    "the first tab's make_backup",
                )?;
                let left = copy_entries(&name).await?;
                if left.len() != 1
                    || left.first().map(|entry| entry.0.as_slice())
                        != Some(b"probe/g1/stray".as_slice())
                {
                    return Err(format!(
                        "the first tab changed the unfinished copy: it holds {} entries",
                        left.len()
                    ));
                }
                steps.push(format!(
                    "the first tab after the takeover: refused with {code}, the unfinished copy \
                     untouched"
                ));
                second.make_backup(fence(b"e2")).await.map_err(|error| {
                    format!("the second tab's make_backup: {}", describe(&error))
                })?;
                let stored = second
                    .scan(table, KeyRange::all(), 100)
                    .await
                    .map_err(|error| describe(&error))?;
                let copied = copy_entries(&name).await?;
                if copied != stored || !has_copy(&second, "the second tab").await? {
                    return Err(format!(
                        "the second tab's copy holds {} entries, the store {}",
                        copied.len(),
                        stored.len()
                    ));
                }
                steps.push(format!(
                    "the second tab's copy: cleared and made again, {} entries, whole",
                    copied.len()
                ));
                drop(second);
                Ok(steps.join("; "))
            }
            .await;
            drop(first);
            remove(&name).await;
            outcome
        })
    }

    async fn open_v2(name: &str, keys: &Arc<FakeKeyProtector>) -> Result<Store, String> {
        let kv = IndexedDbStore::open_named(name)
            .await
            .map_err(|error| format!("the database: {}", describe(&error)))?;
        Store::open(ports(kv, keys), &[NotesV2::SPEC], Fencing::Epoch)
            .await
            .map_err(|error| format!("the store: {}", describe(&error)))
    }

    async fn expect_v2(store: &Store, name: &str) -> Result<(), String> {
        match store.get::<NotesV2>(&key(name)).await {
            Ok(Found::Present(record)) if record == name => Ok(()),
            Ok(_) => Err(format!("{name} is not there after the migration")),
            Err(error) => Err(format!("reading {name}: {}", describe(&error))),
        }
    }

    /// The store crate, two tabs, a migration: the tab that lost the store neither makes a copy
    /// nor removes the holder's (LOC-022, ARC-045).
    #[wasm_bindgen]
    pub fn copy_fence(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-fence");
            drop(fresh(&name).await?);
            let outcome = async {
                let keys = Arc::new(FakeKeyProtector::new().generating());
                let mut old = open_store(&name, &keys).await?;
                for record in ["alpha", "beta"] {
                    old.put::<Notes>(key(record), record.to_owned())
                        .await
                        .map_err(|error| format!("writing {record}: {}", describe(&error)))?;
                }
                drop(old);
                let mut first = open_v2(&name, &keys).await?;
                let mut second = open_v2(&name, &keys).await?;
                let mut steps = Vec::new();
                let check = IndexedDbStore::open_named(&name)
                    .await
                    .map_err(|error| describe(&error))?;
                // The second form: the first tab would make its own copy after the takeover.
                let made = match first.migrate::<NotesV2>().await {
                    Ok(()) => {
                        return Err(String::from("the first tab migrated after the takeover"));
                    }
                    Err(error) => describe(&error),
                };
                if has_copy(&check, "a third connection").await? {
                    return Err(String::from("the first tab made a copy after the takeover"));
                }
                steps.push(format!(
                    "the first tab's migration after the takeover: refused with {made}, no copy"
                ));
                second
                    .migrate::<NotesV2>()
                    .await
                    .map_err(|error| format!("the second tab's migration: {}", describe(&error)))?;
                let copy = copy_entries(&name).await?;
                if !has_copy(&check, "a third connection").await? || copy.is_empty() {
                    return Err(String::from("no copy after the second tab's migration"));
                }
                steps.push(format!(
                    "the second tab migrated with a copy of {} entries",
                    copy.len()
                ));
                // The first form: the first tab still sees the family to migrate and a copy it
                // did not make, which it would remove as stale.
                let removed = match first.migrate::<NotesV2>().await {
                    Ok(()) => {
                        return Err(String::from("the first tab migrated after the takeover"));
                    }
                    Err(error) => describe(&error),
                };
                if !has_copy(&check, "a third connection").await?
                    || copy_entries(&name).await? != copy
                {
                    return Err(String::from(
                        "the first tab removed or changed the second tab's copy",
                    ));
                }
                steps.push(format!(
                    "the first tab's second attempt: refused with {removed}, the copy kept"
                ));
                drop(check);
                drop(first);
                drop(second);
                // The holder's next start finds nothing to migrate and removes the copy.
                let reopened = open_v2(&name, &keys).await?;
                expect_v2(&reopened, "alpha").await?;
                drop(reopened);
                let check = IndexedDbStore::open_named(&name)
                    .await
                    .map_err(|error| describe(&error))?;
                if has_copy(&check, "a third connection").await? {
                    return Err(String::from(
                        "the copy is still there after the migrated store opened",
                    ));
                }
                steps.push(String::from(
                    "the next start: records read, the copy removed",
                ));
                Ok(steps.join("; "))
            }
            .await;
            remove(&name).await;
            outcome
        })
    }

    /// A store of [`Notes`] holding `alpha`, `beta` and `gamma`, migrated to [`NotesV2`], which
    /// leaves the copy kept before the migration (LOC-022).
    async fn migrated(name: &str, keys: &Arc<FakeKeyProtector>) -> Result<Store, String> {
        drop(fresh(name).await?);
        let mut old = open_store(name, keys).await?;
        for record in ["alpha", "beta", "gamma"] {
            old.put::<Notes>(key(record), record.to_owned())
                .await
                .map_err(|error| format!("writing {record}: {}", describe(&error)))?;
        }
        drop(old);
        let mut store = open_v2(name, keys).await?;
        store
            .migrate::<NotesV2>()
            .await
            .map_err(|error| format!("the migration: {}", describe(&error)))?;
        Ok(store)
    }

    /// Whether `store` holds `name`, which must read as itself when it does.
    async fn holds(store: &Store, name: &str) -> Result<bool, String> {
        match store.get::<NotesV2>(&key(name)).await {
            Ok(Found::Present(record)) if record == name => Ok(true),
            Ok(Found::Missing) => Ok(false),
            Ok(_) => Err(format!("{name} cannot be read")),
            Err(error) => Err(format!("reading {name}: {}", describe(&error))),
        }
    }

    /// The store crate on IndexedDB: a deletion of saved data deletes the copy kept before a
    /// migration (LOC-073), which then holds nothing of what was deleted, removing a record and
    /// clearing a family alike; a write that deletes nothing leaves the copy. In this build the
    /// copy is removed first and the batch committed after it, as on desktop: the `KvStore` port
    /// has no operation that clears the copy in the deletion's own transaction.
    #[wasm_bindgen]
    pub fn copy_goes_with_deleted_data(prefix: String) -> Promise {
        report(async move {
            let deleted = format!("{prefix}-deleted");
            let cleared = format!("{prefix}-cleared");
            let outcome = async {
                let keys = Arc::new(FakeKeyProtector::new().generating());
                let mut steps = Vec::new();

                let mut store = migrated(&deleted, &keys).await?;
                let check = IndexedDbStore::open_named(&deleted)
                    .await
                    .map_err(|error| describe(&error))?;
                let copy = copy_entries(&deleted).await?;
                if !has_copy(&check, "a third connection").await? || copy.is_empty() {
                    return Err(String::from("no copy after the migration"));
                }
                store
                    .put::<NotesV2>(key("delta"), String::from("delta"))
                    .await
                    .map_err(|error| format!("writing delta: {}", describe(&error)))?;
                if !has_copy(&check, "a third connection").await? {
                    return Err(String::from("a write that deletes nothing removed the copy"));
                }
                steps.push(format!(
                    "a migration left a copy of {} entries, and a write that deletes nothing left it",
                    copy.len()
                ));
                store
                    .write_deletion::<NotesV2>(vec![Change::Delete(key("alpha"))])
                    .await
                    .map_err(|error| format!("deleting alpha: {}", describe(&error)))?;
                if has_copy(&check, "a third connection").await?
                    || !copy_entries(&deleted).await?.is_empty()
                {
                    return Err(String::from("the copy is still there after alpha was deleted"));
                }
                if holds(&store, "alpha").await? || !holds(&store, "beta").await? {
                    return Err(String::from("the deletion did not delete alpha alone"));
                }
                steps.push(String::from(
                    "deleting a record deleted the copy, which holds no entry",
                ));
                drop(check);
                drop(store);

                let mut store = migrated(&cleared, &keys).await?;
                let check = IndexedDbStore::open_named(&cleared)
                    .await
                    .map_err(|error| describe(&error))?;
                if !has_copy(&check, "a third connection").await? {
                    return Err(String::from("no copy after the second migration"));
                }
                store
                    .clear::<NotesV2>()
                    .await
                    .map_err(|error| format!("clearing: {}", describe(&error)))?;
                if has_copy(&check, "a third connection").await?
                    || !copy_entries(&cleared).await?.is_empty()
                {
                    return Err(String::from("the copy is still there after the clearing"));
                }
                for name in ["alpha", "beta", "gamma"] {
                    if holds(&store, name).await? {
                        return Err(format!("{name} is still there after the clearing"));
                    }
                }
                steps.push(String::from(
                    "clearing the family deleted the copy, which holds no entry",
                ));
                drop(check);
                drop(store);
                Ok(steps.join("; "))
            }
            .await;
            remove(&deleted).await;
            remove(&cleared).await;
            outcome
        })
    }

    /// Writes a database as the build before this one did: version 1, `records` and `keys`, two
    /// records; and, when `with_copy`, its second database with a whole copy of another state.
    async fn write_version_1(name: &str, with_copy: bool) -> Result<(), String> {
        let bytes = |text: &[u8]| JsValue::from(Uint8Array::new_from_slice(text));
        let database = raw_open(name, Some(1), &[RECORDS, KEYS]).await?;
        let written = raw_put(
            &database,
            RECORDS,
            &[
                (JsValue::from_str("probe/g1/a"), bytes(b"now a")),
                (JsValue::from_str("probe/g1/b"), bytes(b"now b")),
            ],
        )
        .await;
        raw_close(&database);
        written?;
        if with_copy {
            let legacy = format!("{name}{LEGACY_COPY_SUFFIX}");
            let database = raw_open(&legacy, Some(1), &[RECORDS, KEYS, LEGACY_STATE]).await?;
            let mut written = raw_put(
                &database,
                RECORDS,
                &[(JsValue::from_str("probe/g1/a"), bytes(b"before a"))],
            )
            .await;
            if written.is_ok() {
                written = raw_put(
                    &database,
                    LEGACY_STATE,
                    &[(JsValue::from_str(COMPLETE), JsValue::TRUE)],
                )
                .await;
            }
            raw_close(&database);
            written?;
        }
        Ok(())
    }

    /// What the browser says of the database `name`: `present`, `absent` or `not reported`.
    async fn presence(name: &str) -> &'static str {
        match database_exists(name).await {
            Some(true) => "present",
            Some(false) => "absent",
            None => "not reported",
        }
    }

    /// The upgrade of a database of version 1, without and with its second database, and the
    /// refusal of a database of a newer version.
    #[wasm_bindgen]
    pub fn upgrade_from_version_1(prefix: String) -> Promise {
        report(async move {
            let plain = format!("{prefix}-v1");
            let copied = format!("{prefix}-v1copy");
            let newer = format!("{prefix}-v3");
            let legacy = format!("{copied}{LEGACY_COPY_SUFFIX}");
            for name in [&plain, &copied, &newer] {
                remove(name).await;
            }
            let outcome = async {
                let table = Table::new(RECORDS);
                let mut steps = Vec::new();
                // Version 1 alone.
                write_version_1(&plain, false).await?;
                let kv = IndexedDbStore::open_named(&plain)
                    .await
                    .map_err(|error| format!("opening version 1: {}", describe(&error)))?;
                let mut stores = object_store_names(&kv).map_err(|error| describe(&error))?;
                stores.sort();
                let read = kv
                    .get(table, b"probe/g1/a")
                    .await
                    .map_err(|error| describe(&error))?;
                if read.as_deref() != Some(b"now a".as_slice()) {
                    return Err(format!("version 1's record reads back as {read:?}"));
                }
                if has_copy(&kv, "the upgraded store").await? {
                    return Err(String::from(
                        "a copy in a database of version 1 without one",
                    ));
                }
                steps.push(format!(
                    "version 1 alone: upgraded, object stores {stores:?}, records kept, no copy"
                ));
                drop(kv);
                // Version 1 with its second database.
                write_version_1(&copied, true).await?;
                let kv = IndexedDbStore::open_named(&copied).await.map_err(|error| {
                    format!("opening version 1 with a copy: {}", describe(&error))
                })?;
                let held = has_copy(&kv, "the upgraded store").await?;
                let before = presence(&legacy).await;
                if !held || before == "absent" {
                    return Err(format!(
                        "after the upgrade the old copy is reported {held} and its database \
                         {before}"
                    ));
                }
                steps.push(format!(
                    "version 1 with its copy: upgraded, the old copy reported, its database \
                     {before} until the store is held"
                ));
                kv.write(WriteBatch::new().put(table, FENCE_KEY.to_vec(), b"e1".to_vec()))
                    .await
                    .map_err(|error| describe(&error))?;
                let code = refused_with(
                    kv.make_backup(fence(b"e0")).await,
                    &["kv.precondition.failed"],
                    "make_backup under a condition that does not hold",
                )?;
                let unchanged = presence(&legacy).await;
                if unchanged == "absent" {
                    return Err(String::from(
                        "the old copy's database was deleted under a condition that does not hold",
                    ));
                }
                steps.push(format!(
                    "under another epoch: refused with {code}, its database {unchanged}"
                ));
                kv.make_backup(fence(b"e1"))
                    .await
                    .map_err(|error| format!("adopting the old copy: {}", describe(&error)))?;
                let adopted = copy_entries(&copied).await?;
                if adopted != [(b"probe/g1/a".to_vec(), b"before a".to_vec())] {
                    return Err(format!(
                        "the adopted copy holds {} entries, not the old copy",
                        adopted.len()
                    ));
                }
                let after = presence(&legacy).await;
                if after == "present" {
                    return Err(String::from(
                        "the old copy's database is still there once adopted",
                    ));
                }
                steps.push(format!(
                    "under the epoch held: the old copy adopted whole, its database {after}"
                ));
                kv.remove_backup(fence(b"e1"))
                    .await
                    .map_err(|error| describe(&error))?;
                if has_copy(&kv, "the upgraded store").await? {
                    return Err(String::from("a copy after its removal"));
                }
                drop(kv);
                // A newer version, refused untouched.
                let database = raw_open(&newer, Some(3), &["future"]).await?;
                raw_close(&database);
                let refused = match IndexedDbStore::open_named(&newer).await {
                    Ok(_) => return Err(String::from("a database of version 3 was opened")),
                    Err(error) => describe(&error),
                };
                let database = raw_open(&newer, None, &[]).await?;
                let version = js_sys::Reflect::get(&database, &"version".into())
                    .ok()
                    .and_then(|value| value.as_f64());
                raw_close(&database);
                if version != Some(3.0) {
                    return Err(format!(
                        "the newer database is at version {version:?} after the refusal"
                    ));
                }
                steps.push(format!(
                    "version 3: refused with {refused}, left at version 3"
                ));
                Ok(steps.join("; "))
            }
            .await;
            for name in [&plain, &copied, &newer] {
                remove(name).await;
            }
            outcome
        })
    }

    /// The browser's clock, counting the sleeps asked of it.
    struct CountingClock(Rc<Cell<u32>>);

    impl firecraft_ports::Clock for CountingClock {
        fn now_utc(&self) -> firecraft_model::UtcTime {
            BrowserClock.now_utc()
        }

        fn monotonic(&self) -> firecraft_model::MonotonicTime {
            BrowserClock.monotonic()
        }

        fn sleep(&self, duration: std::time::Duration) -> BoxFuture<'static, ()> {
            self.0.set(self.0.get().saturating_add(1));
            BrowserClock.sleep(duration)
        }
    }

    /// How many rounds of two tabs opening at once [`bounded_takeover`] runs.
    const TAKEOVER_ROUNDS: u32 = 5;

    /// What one tab's opening gave: the store, or the code of why not, and its waits.
    type Opening = (Result<Store, String>, u32);

    /// Opens the store of `name` as a tab whose clock counts its waits.
    #[expect(
        clippy::arc_with_non_send_sync,
        reason = "the store's ports are shared through `Arc`; a browser page has one thread"
    )]
    async fn open_counting(name: String, keys: Arc<FakeKeyProtector>) -> Opening {
        let waits = Rc::new(Cell::new(0_u32));
        let opened = async {
            let kv = IndexedDbStore::open_named(&name)
                .await
                .map_err(|error| describe(&error))?;
            let ports = Ports {
                kv: Arc::new(kv),
                keys: Arc::clone(&keys) as Arc<dyn KeyProtector>,
                random: Arc::new(BrowserRandom) as Arc<dyn Random>,
                clock: Arc::new(CountingClock(Rc::clone(&waits))),
            };
            Store::open(ports, &[Notes::SPEC], Fencing::Epoch)
                .await
                .map_err(|error| error.code().as_str().to_owned())
        }
        .await;
        (opened, waits.get())
    }

    /// Two connections that take one store over at the same moment, several rounds: neither
    /// chases the other without end, and exactly one tab can write at the end of each round.
    #[wasm_bindgen]
    pub fn bounded_takeover(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-race");
            drop(fresh(&name).await?);
            let outcome = async {
                let keys = Arc::new(FakeKeyProtector::new().generating());
                let mut store = open_store(&name, &keys).await?;
                store
                    .put::<Notes>(key("seed"), String::from("seed"))
                    .await
                    .map_err(|error| format!("seeding: {}", describe(&error)))?;
                drop(store);
                let mut rounds = Vec::new();
                for round in 1..=TAKEOVER_ROUNDS {
                    let results: Rc<std::cell::RefCell<Vec<Opening>>> = Rc::default();
                    let started = js_sys::Date::now();
                    let promises = js_sys::Array::new();
                    for _ in 0..2 {
                        let results = Rc::clone(&results);
                        let name = name.clone();
                        let keys = Arc::clone(&keys);
                        promises.push(&future_to_promise(async move {
                            let outcome = open_counting(name, keys).await;
                            results.borrow_mut().push(outcome);
                            Ok(JsValue::UNDEFINED)
                        }));
                    }
                    JsFuture::from(Promise::all(&promises))
                        .await
                        .map_err(|thrown| format!("round {round}: {}", name_of(&thrown)))?;
                    let elapsed = js_sys::Date::now() - started;
                    let mut stores = Vec::new();
                    let mut answers = Vec::new();
                    for (opened, waits) in results.take() {
                        match opened {
                            Ok(store) => {
                                answers.push(format!("opened after {waits} waits"));
                                stores.push(store);
                            }
                            Err(code) if code == "store.epoch.takeover_failed" => {
                                answers.push(format!("{code} after {waits} waits"));
                            }
                            Err(code) => {
                                return Err(format!("round {round}: a tab failed with {code}"));
                            }
                        }
                    }
                    let mut wrote = 0_u32;
                    for (index, store) in stores.iter_mut().enumerate() {
                        let text = format!("round {round} tab {index}");
                        if store.put::<Notes>(key("race"), text).await.is_ok() {
                            wrote = wrote.saturating_add(1);
                        }
                    }
                    if wrote != 1 {
                        return Err(format!(
                            "round {round}: {wrote} tabs could write ({})",
                            answers.join(", ")
                        ));
                    }
                    rounds.push(format!(
                        "round {round}: {} in {elapsed:.0} ms, one tab writes",
                        answers.join(" and ")
                    ));
                }
                Ok(rounds.join("; "))
            }
            .await;
            remove(&name).await;
            outcome
        })
    }

    /// Marks `done` once `future` completes, run by the browser on its own.
    fn mark_when(future: BoxFuture<'static, ()>) -> Rc<Cell<bool>> {
        let done = Rc::new(Cell::new(false));
        let marking = Rc::clone(&done);
        let _ = future_to_promise(async move {
            future.await;
            marking.set(true);
            Ok(JsValue::UNDEFINED)
        });
        done
    }

    /// The future of `InstanceGuard::lost`: pending while the lock is held, complete once another
    /// tab takes it over, at once when asked again after; the taker's stays pending.
    #[wasm_bindgen]
    pub fn lock_lost_future(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-lost");
            let held = WebInstanceLock::named(&name)
                .acquire()
                .await
                .map_err(|error| format!("the first request: {}", describe(&error)))?
                .ok_or("the first request was not granted")?;
            let lost = mark_when(InstanceGuard::lost(&held));
            let mut steps = Vec::new();
            if until(50, || lost.get()).await {
                return Err(String::from("the future completed while the lock was held"));
            }
            steps.push(String::from("pending while held"));
            let taker = WebInstanceLock::named(&name)
                .take_over()
                .await
                .map_err(|error| format!("the takeover: {}", describe(&error)))?;
            if !until(200, || lost.get()).await {
                return Err(String::from(
                    "the future did not complete after the takeover",
                ));
            }
            steps.push(String::from("complete after the takeover"));
            let again = mark_when(InstanceGuard::lost(&held));
            if !until(10, || again.get()).await {
                return Err(String::from(
                    "a future asked after the loss did not complete",
                ));
            }
            steps.push(String::from("asked again after the loss, complete"));
            let kept = mark_when(InstanceGuard::lost(&taker));
            if until(50, || kept.get()).await {
                return Err(String::from(
                    "the taker's future completed though it holds the lock",
                ));
            }
            steps.push(String::from("the taker's pending"));
            drop(taker);
            drop(held);
            Ok(steps.join("; "))
        })
    }
}

/// The passphrase half of the browser key prototype of LOC-059 (ADR-0005, decision 4): test code
/// only. Each function answers `json: ` and an object whose members say what the browser did,
/// step by step; the test judges them. A step that fails names itself in `failed` with the name
/// of what was thrown, and the members found before it stay in the answer. A cycle runs in two
/// documents: the first half keeps what it made in IndexedDB, the test loads the app's page again
/// (a new document), and the second half, in yet another document, restores and checks it.
///
/// The derived key's bytes and the service account key's text are the two inputs that pass
/// through code (LOC-014): each is overwritten, in Rust and in the array handed to WebCrypto, as
/// soon as WebCrypto has it, and the answer says whether every byte was. No derived byte is ever
/// part of an answer.
#[cfg(target_arch = "wasm32")]
mod passphrase {
    use firecraft_model::Error;
    use firecraft_platform_web::IndexedDbStore;
    use firecraft_platform_web::indexeddb::{KEYS, RECORDS};
    use firecraft_ports::{KeyRange, KvStore, Table, WriteBatch};
    use firecraft_testkit::passphrase::{self as kit, Cost};
    use js_sys::futures::{JsFuture, future_to_promise};
    use js_sys::{Array, Object, Promise, Reflect, Uint8Array};
    use wasm_bindgen::prelude::wasm_bindgen;
    use wasm_bindgen::{JsCast, JsValue};

    /// What the family and index keys seal and sign before they are kept, to be opened and
    /// verified after the reload.
    const TEXT: &[u8] = b"firecraft prototype";

    /// The members of one answer, in the order they were found.
    struct Answer(Object);

    impl Answer {
        fn new() -> Self {
            Self(Object::new())
        }

        fn set(&self, field: &str, value: impl Into<JsValue>) {
            let _ = Reflect::set(&self.0, &JsValue::from_str(field), &value.into());
        }

        fn json(&self) -> String {
            js_sys::JSON::stringify(&self.0)
                .ok()
                .and_then(|text| text.as_string())
                .unwrap_or_else(|| String::from("{\"failed\":\"the answer is not JSON\"}"))
        }
    }

    /// The promise of the line of `work`: `json: ` and its answer. A step that failed has named
    /// itself in `failed`.
    fn answer(work: impl Future<Output = Answer> + 'static) -> Promise {
        future_to_promise(
            async move { Ok(JsValue::from_str(&format!("json: {}", work.await.json()))) },
        )
    }

    /// Runs `steps` and, when one fails, records which and why in `failed`.
    async fn record_failure(answer: &Answer, steps: impl Future<Output = Result<(), String>>) {
        if let Err(step) = steps.await {
            answer.set("failed", step);
        }
    }

    /// The name of what `value` threw, or a description of it.
    fn name_of(value: &JsValue) -> String {
        Reflect::get(value, &JsValue::from_str("name"))
            .ok()
            .and_then(|name| name.as_string())
            .or_else(|| value.as_string())
            .unwrap_or_else(|| String::from("a value without a name"))
    }

    /// The error as the port carries it: its category and code, never a message (SEC-040).
    fn describe(error: &Error) -> String {
        format!("{:?} {}", error.category(), error.code().as_str())
    }

    /// Names a failed step: `step: what was thrown`.
    fn at(step: &'static str) -> impl Fn(String) -> String {
        move |thrown| format!("{step}: {thrown}")
    }

    fn call(target: &JsValue, method: &str, arguments: &[JsValue]) -> Result<JsValue, String> {
        let function: js_sys::Function = Reflect::get(target, &JsValue::from_str(method))
            .map_err(|thrown| name_of(&thrown))?
            .dyn_into()
            .map_err(|_| format!("{method} is not a function"))?;
        let list = Array::new();
        for argument in arguments {
            list.push(argument);
        }
        function
            .apply(target, &list)
            .map_err(|thrown| name_of(&thrown))
    }

    async fn settled(promise: JsValue) -> Result<JsValue, String> {
        let promise: Promise = promise
            .dyn_into()
            .map_err(|_| String::from("not a promise"))?;
        JsFuture::from(promise)
            .await
            .map_err(|thrown| name_of(&thrown))
    }

    fn window() -> Result<web_sys::Window, String> {
        web_sys::window().ok_or_else(|| String::from("no window"))
    }

    /// Calls `method` of `crypto.subtle` and waits for its promise.
    async fn subtle(method: &str, arguments: &[JsValue]) -> Result<JsValue, String> {
        let subtle: JsValue = window()?
            .crypto()
            .map_err(|thrown| name_of(&thrown))?
            .subtle()
            .into();
        settled(call(&subtle, method, arguments)?).await
    }

    /// `accepted` when the call succeeds, otherwise the name of what it threw.
    async fn outcome(method: &str, arguments: &[JsValue]) -> String {
        match subtle(method, arguments).await {
            Ok(_) => String::from("accepted"),
            Err(name) => name,
        }
    }

    fn random(len: usize) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0_u8; len];
        window()?
            .crypto()
            .map_err(|thrown| name_of(&thrown))?
            .get_random_values_with_u8_array(&mut bytes)
            .map_err(|thrown| name_of(&thrown))?;
        Ok(bytes)
    }

    fn object(members: &[(&str, JsValue)]) -> JsValue {
        let object = Object::new();
        for (name, value) in members {
            let _ = Reflect::set(&object, &JsValue::from_str(name), value);
        }
        object.into()
    }

    fn list(items: &[JsValue]) -> JsValue {
        let array = Array::new();
        for item in items {
            array.push(item);
        }
        array.into()
    }

    fn strings(items: &[&str]) -> JsValue {
        list(
            &items
                .iter()
                .map(|item| JsValue::from_str(item))
                .collect::<Vec<_>>(),
        )
    }

    fn bytes(data: &[u8]) -> JsValue {
        Uint8Array::from(data).into()
    }

    fn to_vec(buffer: &JsValue) -> Vec<u8> {
        Uint8Array::new(buffer).to_vec()
    }

    fn length(len: usize) -> JsValue {
        JsValue::from(u32::try_from(len).unwrap_or(u32::MAX))
    }

    fn member(value: &JsValue, name: &str) -> JsValue {
        Reflect::get(value, &JsValue::from_str(name)).unwrap_or(JsValue::NULL)
    }

    /// AES-GCM with `iv` and the tag of the kept layout.
    fn gcm(iv: &[u8]) -> JsValue {
        object(&[
            ("name", JsValue::from_str("AES-GCM")),
            ("iv", bytes(iv)),
            ("tagLength", JsValue::from(kit::TAG_BITS)),
        ])
    }

    fn aes_256() -> JsValue {
        object(&[
            ("name", JsValue::from_str("AES-GCM")),
            ("length", JsValue::from(256_u32)),
        ])
    }

    fn hmac_256() -> JsValue {
        object(&[
            ("name", JsValue::from_str("HMAC")),
            ("hash", JsValue::from_str("SHA-256")),
            ("length", JsValue::from(256_u32)),
        ])
    }

    fn rsa() -> JsValue {
        object(&[
            ("name", JsValue::from_str("RSASSA-PKCS1-v1_5")),
            ("hash", JsValue::from_str("SHA-256")),
        ])
    }

    /// A key's `extractable` and `usages`, as the browser reports them.
    fn key_shape(key: &JsValue) -> JsValue {
        object(&[
            ("extractable", member(key, "extractable")),
            ("usages", member(key, "usages")),
        ])
    }

    /// The wrapping key, and whether every byte it was imported from was overwritten.
    struct Wrapping {
        key: JsValue,
        cleared: bool,
    }

    /// Derives the wrapping key from `passphrase` and `salt` at `cost` with Argon2id, imports it
    /// as AES-GCM for `usages` only, never extractable, and overwrites the derived bytes in Rust
    /// and in the array handed to WebCrypto.
    async fn wrapping_key(
        passphrase: &[u8],
        salt: &[u8],
        cost: Cost,
        usages: &[&str],
    ) -> Result<Wrapping, String> {
        let mut raw = kit::derive(passphrase, salt, cost).map_err(at("derive"))?;
        let array = Uint8Array::from(raw.as_slice());
        raw.fill(0);
        let imported = subtle(
            "importKey",
            &[
                JsValue::from_str("raw"),
                array.clone().into(),
                object(&[("name", JsValue::from_str("AES-GCM"))]),
                JsValue::FALSE,
                strings(usages),
            ],
        )
        .await;
        array.fill(0, 0, array.length());
        let cleared = raw.iter().all(|byte| *byte == 0) && array.to_vec().iter().all(|b| *b == 0);
        Ok(Wrapping {
            key: imported.map_err(at("import the wrapping key"))?,
            cleared,
        })
    }

    /// Records the wrapping key's shape and whether its bytes were overwritten.
    fn record_wrapping(answer: &Answer, wrapping: &Wrapping) {
        answer.set("derived", true);
        answer.set("raw_cleared", wrapping.cleared);
        answer.set("wrapping_key", key_shape(&wrapping.key));
    }

    /// A fresh salt of the kept length.
    fn salt() -> Result<[u8; kit::SALT_BYTES], String> {
        <[u8; kit::SALT_BYTES]>::try_from(random(kit::SALT_BYTES)?)
            .map_err(|_| String::from("the salt has another length"))
    }

    fn records() -> Table {
        Table::new(RECORDS)
    }

    async fn fresh(name: &str) -> Result<IndexedDbStore, String> {
        IndexedDbStore::delete_named(name)
            .await
            .map_err(|error| format!("delete {name}: {}", describe(&error)))?;
        IndexedDbStore::open_named(name)
            .await
            .map_err(|error| format!("open {name}: {}", describe(&error)))
    }

    async fn reopen(name: &str) -> Result<IndexedDbStore, String> {
        IndexedDbStore::open_named(name)
            .await
            .map_err(|error| format!("open {name}: {}", describe(&error)))
    }

    /// Everything the database holds, as `{ records: { key: length }, keys: { key: length } }`:
    /// both object stores of the adapter, the one for records and the one for key objects.
    async fn kept(kv: &IndexedDbStore) -> Result<JsValue, String> {
        let all = Object::new();
        for table in [RECORDS, KEYS] {
            let entries = kv
                .scan(Table::new(table), KeyRange::all(), 100)
                .await
                .map_err(|error| format!("list {table}: {}", describe(&error)))?;
            let listing = Object::new();
            for (key, value) in entries {
                let _ = Reflect::set(
                    &listing,
                    &JsValue::from_str(&String::from_utf8_lossy(&key)),
                    &length(value.len()),
                );
            }
            let _ = Reflect::set(&all, &JsValue::from_str(table), &listing);
        }
        Ok(all.into())
    }

    async fn read(kv: &IndexedDbStore, key: &str) -> Result<Vec<u8>, String> {
        kv.get(records(), key.as_bytes())
            .await
            .map_err(|error| format!("read {key}: {}", describe(&error)))?
            .ok_or_else(|| format!("read {key}: not kept"))
    }

    /// The salt and cost kept beside the wrapped keys.
    async fn read_cost(
        kv: &IndexedDbStore,
        answer: &Answer,
    ) -> Result<([u8; kit::SALT_BYTES], Cost), String> {
        let (salt, cost) = kit::read_kdf_record(&read(kv, "kdf").await?)
            .map_err(|why| format!("read kdf: {why}"))?;
        answer.set(
            "cost",
            list(&[
                JsValue::from(cost.memory_kib),
                JsValue::from(cost.passes),
                JsValue::from(cost.lanes),
            ]),
        );
        Ok((salt, cost))
    }

    async fn remove(name: &str, answer: &Answer) {
        answer.set(
            "removed",
            match IndexedDbStore::delete_named(name).await {
                Ok(()) => String::from("deleted"),
                Err(error) => describe(&error),
            },
        );
    }

    fn now() -> Option<f64> {
        let window: JsValue = web_sys::window()?.into();
        let performance = Reflect::get(&window, &JsValue::from_str("performance")).ok()?;
        call(&performance, "now", &[]).ok()?.as_f64()
    }

    /// Argon2id in WebAssembly, at the cost of SEC-078: the vector of RFC 9106, then the
    /// derivation the desktop computed, timed. The prefix is unused: nothing is kept.
    #[wasm_bindgen]
    pub fn argon2id_in_the_browser(_prefix: String) -> Promise {
        answer(async move {
            let answer = Answer::new();
            answer.set(
                "rfc_9106",
                match kit::known_answer() {
                    Ok(tag) => JsValue::from(tag == kit::RFC_9106_TAG),
                    Err(why) => JsValue::from_str(&why),
                },
            );
            let cost = Cost::SEC_078;
            answer.set(
                "cost",
                list(&[
                    JsValue::from(cost.memory_kib),
                    JsValue::from(cost.passes),
                    JsValue::from(cost.lanes),
                ]),
            );
            let before = now();
            let derived = kit::derive(kit::PASSPHRASE, &kit::SALT, cost);
            let after = now();
            match derived {
                Ok(mut key) => {
                    answer.set("memory", "allocated");
                    answer.set("equals_desktop", key == kit::EXPECTED);
                    key.fill(0);
                }
                Err(why) => {
                    answer.set("memory", why.clone());
                    answer.set("equals_desktop", format!("not derived: {why}"));
                }
            }
            answer.set(
                "milliseconds",
                match (before, after) {
                    (Some(before), Some(after)) => JsValue::from((after - before).round()),
                    _ => JsValue::from_str("not measured"),
                },
            );
            let module_bytes = member(&member(&wasm_bindgen::memory(), "buffer"), "byteLength");
            answer.set(
                "module_memory_mib",
                module_bytes.as_f64().map_or(JsValue::NULL, |bytes| {
                    JsValue::from((bytes / 1_048_576.0).round())
                }),
            );
            answer
        })
    }

    /// The first half of the passphrase cycle: derive the wrapping key, import it for wrapping
    /// only, generate the family and index keys extractable only to wrap them, seal and sign
    /// [`TEXT`] with them, wrap them, and keep the wrapped bytes, the salt, the cost and what
    /// was sealed and signed, in one write made after every WebCrypto call (KC-089).
    #[wasm_bindgen]
    pub fn passphrase_seal(prefix: String) -> Promise {
        answer(async move {
            let answer = Answer::new();
            record_failure(&answer, seal_keys(&format!("{prefix}-keys"), &answer)).await;
            answer
        })
    }

    async fn seal_keys(name: &str, answer: &Answer) -> Result<(), String> {
        let salt = salt()?;
        let wrapping = wrapping_key(kit::PASSPHRASE, &salt, Cost::SEC_078, &["wrapKey"]).await?;
        record_wrapping(answer, &wrapping);
        let family = subtle(
            "generateKey",
            &[aes_256(), JsValue::TRUE, strings(&["encrypt", "decrypt"])],
        )
        .await
        .map_err(at("generate the family key"))?;
        let index = subtle(
            "generateKey",
            &[hmac_256(), JsValue::TRUE, strings(&["sign", "verify"])],
        )
        .await
        .map_err(at("generate the index key"))?;
        let check_iv = random(kit::IV_BYTES)?;
        let sealed = subtle("encrypt", &[gcm(&check_iv), family.clone(), bytes(TEXT)])
            .await
            .map_err(at("encrypt with the family key"))?;
        let mac = subtle(
            "sign",
            &[JsValue::from_str("HMAC"), index.clone(), bytes(TEXT)],
        )
        .await
        .map_err(at("sign with the index key"))?;
        let family_iv = random(kit::IV_BYTES)?;
        let index_iv = random(kit::IV_BYTES)?;
        let wrapped_family = to_vec(
            &subtle(
                "wrapKey",
                &[
                    JsValue::from_str("raw"),
                    family,
                    wrapping.key.clone(),
                    gcm(&family_iv),
                ],
            )
            .await
            .map_err(at("wrap the family key"))?,
        );
        let wrapped_index = to_vec(
            &subtle(
                "wrapKey",
                &[
                    JsValue::from_str("raw"),
                    index,
                    wrapping.key.clone(),
                    gcm(&index_iv),
                ],
            )
            .await
            .map_err(at("wrap the index key"))?,
        );
        answer.set(
            "wrapped_bytes",
            list(&[length(wrapped_family.len()), length(wrapped_index.len())]),
        );
        let family_record = kit::seal_record(&family_iv, &wrapped_family)
            .map_err(|why| format!("lay out the family key: {why}"))?;
        let index_record = kit::seal_record(&index_iv, &wrapped_index)
            .map_err(|why| format!("lay out the index key: {why}"))?;
        // Every value is made; only now is the database written, in one batch.
        let kv = fresh(name).await?;
        let batch = WriteBatch::new()
            .put(
                records(),
                b"kdf".to_vec(),
                kit::kdf_record(&salt, Cost::SEC_078),
            )
            .put(records(), b"family".to_vec(), family_record)
            .put(records(), b"index".to_vec(), index_record)
            .put(records(), b"check/iv".to_vec(), check_iv)
            .put(records(), b"check/sealed".to_vec(), to_vec(&sealed))
            .put(records(), b"check/mac".to_vec(), to_vec(&mac));
        kv.write(batch)
            .await
            .map_err(|error| format!("store: {}", describe(&error)))?;
        answer.set("stored", "committed");
        answer.set("kept", kept(&kv).await?);
        Ok(())
    }

    /// The second half of the passphrase cycle, in a new document: read what was kept, try a
    /// wrong passphrase, derive again from the passphrase and the kept salt and cost, unwrap
    /// the family and index keys as keys script cannot read, and check that they open and
    /// verify what was made before, and refuse export. Then the database is deleted.
    #[wasm_bindgen]
    pub fn passphrase_open(prefix: String) -> Promise {
        answer(async move {
            let answer = Answer::new();
            let name = format!("{prefix}-keys");
            record_failure(&answer, open_keys(&name, &answer)).await;
            remove(&name, &answer).await;
            answer
        })
    }

    async fn open_keys(name: &str, answer: &Answer) -> Result<(), String> {
        let kv = reopen(name).await?;
        answer.set("kept", kept(&kv).await?);
        let (salt, cost) = read_cost(&kv, answer).await?;
        let family_record = read(&kv, "family").await?;
        let index_record = read(&kv, "index").await?;
        let check_iv = read(&kv, "check/iv").await?;
        let sealed = read(&kv, "check/sealed").await?;
        let mac = read(&kv, "check/mac").await?;
        drop(kv);
        let (family_iv, wrapped_family) =
            kit::open_record(&family_record).map_err(|why| format!("read family: {why}"))?;
        let (index_iv, wrapped_index) =
            kit::open_record(&index_record).map_err(|why| format!("read index: {why}"))?;
        let wrong = wrapping_key(kit::WRONG_PASSPHRASE, &salt, cost, &["unwrapKey"]).await?;
        answer.set(
            "wrong_passphrase",
            outcome(
                "unwrapKey",
                &[
                    JsValue::from_str("raw"),
                    bytes(wrapped_family),
                    wrong.key,
                    gcm(family_iv),
                    aes_256(),
                    JsValue::FALSE,
                    strings(&["encrypt", "decrypt"]),
                ],
            )
            .await,
        );
        let wrapping = wrapping_key(kit::PASSPHRASE, &salt, cost, &["unwrapKey"]).await?;
        record_wrapping(answer, &wrapping);
        let family = subtle(
            "unwrapKey",
            &[
                JsValue::from_str("raw"),
                bytes(wrapped_family),
                wrapping.key.clone(),
                gcm(family_iv),
                aes_256(),
                JsValue::FALSE,
                strings(&["encrypt", "decrypt"]),
            ],
        )
        .await
        .map_err(at("unwrap the family key"))?;
        let index = subtle(
            "unwrapKey",
            &[
                JsValue::from_str("raw"),
                bytes(wrapped_index),
                wrapping.key,
                gcm(index_iv),
                hmac_256(),
                JsValue::FALSE,
                strings(&["sign", "verify"]),
            ],
        )
        .await
        .map_err(at("unwrap the index key"))?;
        answer.set(
            "extractable",
            list(&[
                member(&family, "extractable"),
                member(&index, "extractable"),
            ]),
        );
        answer.set(
            "decrypts",
            match subtle("decrypt", &[gcm(&check_iv), family.clone(), bytes(&sealed)]).await {
                Ok(plain) => JsValue::from(to_vec(&plain) == TEXT),
                Err(name) => JsValue::from_str(&name),
            },
        );
        answer.set(
            "verifies",
            match subtle(
                "verify",
                &[
                    JsValue::from_str("HMAC"),
                    index.clone(),
                    bytes(&mac),
                    bytes(TEXT),
                ],
            )
            .await
            {
                Ok(verified) => verified,
                Err(name) => JsValue::from_str(&name),
            },
        );
        answer.set(
            "export",
            list(&[
                JsValue::from_str(&outcome("exportKey", &[JsValue::from_str("raw"), family]).await),
                JsValue::from_str(&outcome("exportKey", &[JsValue::from_str("jwk"), index]).await),
            ]),
        );
        Ok(())
    }

    /// The first half of the service account cycle: the key file's PKCS #8 bytes, fetched from
    /// the test's server as a file chosen by the user would be read, encrypted as they are under
    /// the wrapping key (KC-091), overwritten, and kept with the salt and cost.
    #[wasm_bindgen]
    pub fn account_seal(prefix: String) -> Promise {
        answer(async move {
            let answer = Answer::new();
            record_failure(&answer, seal_account(&format!("{prefix}-account"), &answer)).await;
            answer
        })
    }

    async fn seal_account(name: &str, answer: &Answer) -> Result<(), String> {
        let response: web_sys::Response = settled(
            window()?
                .fetch_with_str(&format!("/{}", kit::ACCOUNT_KEY_FILE))
                .into(),
        )
        .await
        .map_err(at("fetch the key file"))?
        .dyn_into()
        .map_err(|_| String::from("fetch the key file: not a response"))?;
        if !response.ok() {
            return Err(format!("fetch the key file: status {}", response.status()));
        }
        let buffer = settled(
            response
                .array_buffer()
                .map_err(|thrown| format!("read the key file: {}", name_of(&thrown)))?
                .into(),
        )
        .await
        .map_err(at("read the key file"))?;
        let text = Uint8Array::new(&buffer);
        let plain_len = usize::try_from(text.length()).unwrap_or(usize::MAX);
        answer.set("fetched_bytes", text.length());
        let salt = salt()?;
        let wrapping = wrapping_key(kit::PASSPHRASE, &salt, Cost::SEC_078, &["encrypt"]).await?;
        record_wrapping(answer, &wrapping);
        let iv = random(kit::IV_BYTES)?;
        let sealed = subtle("encrypt", &[gcm(&iv), wrapping.key, text.clone().into()]).await;
        text.fill(0, 0, text.length());
        answer.set(
            "key_text_cleared",
            text.to_vec().iter().all(|byte| *byte == 0),
        );
        let sealed = to_vec(&sealed.map_err(at("encrypt the key file's bytes"))?);
        answer.set(
            "sealed_as_format",
            kit::sealed_len(plain_len) == Some(sealed.len()),
        );
        let record = kit::seal_record(&iv, &sealed)
            .map_err(|why| format!("lay out the service account key: {why}"))?;
        let kv = fresh(name).await?;
        let batch = WriteBatch::new()
            .put(
                records(),
                b"kdf".to_vec(),
                kit::kdf_record(&salt, Cost::SEC_078),
            )
            .put(records(), b"account".to_vec(), record);
        kv.write(batch)
            .await
            .map_err(|error| format!("store: {}", describe(&error)))?;
        answer.set("stored", "committed");
        Ok(())
    }

    /// The second half of the service account cycle, in a new document: a wrong passphrase, then
    /// the key restored with `unwrapKey` as a key for signing only, its refusals, and the JWT it
    /// signs, which the test verifies outside the browser. Then the database is deleted.
    #[wasm_bindgen]
    pub fn account_open(prefix: String) -> Promise {
        answer(async move {
            let answer = Answer::new();
            let name = format!("{prefix}-account");
            record_failure(&answer, open_account(&name, &answer)).await;
            remove(&name, &answer).await;
            answer
        })
    }

    async fn open_account(name: &str, answer: &Answer) -> Result<(), String> {
        let kv = reopen(name).await?;
        answer.set("kept", kept(&kv).await?);
        let (salt, cost) = read_cost(&kv, answer).await?;
        let record = read(&kv, "account").await?;
        drop(kv);
        let (iv, sealed) =
            kit::open_record(&record).map_err(|why| format!("read account: {why}"))?;
        let unwrap = |key: JsValue| {
            [
                JsValue::from_str("pkcs8"),
                bytes(sealed),
                key,
                gcm(iv),
                rsa(),
                JsValue::FALSE,
                strings(&["sign"]),
            ]
        };
        let wrong = wrapping_key(kit::WRONG_PASSPHRASE, &salt, cost, &["unwrapKey"]).await?;
        answer.set(
            "wrong_passphrase",
            outcome("unwrapKey", &unwrap(wrong.key)).await,
        );
        let wrapping = wrapping_key(kit::PASSPHRASE, &salt, cost, &["unwrapKey"]).await?;
        record_wrapping(answer, &wrapping);
        let signer = subtle("unwrapKey", &unwrap(wrapping.key))
            .await
            .map_err(at("unwrap the service account key"))?;
        answer.set("extractable", member(&signer, "extractable"));
        answer.set("usages", member(&signer, "usages"));
        let input = kit::signing_input();
        answer.set(
            "jwt",
            match subtle(
                "sign",
                &[
                    JsValue::from_str("RSASSA-PKCS1-v1_5"),
                    signer.clone(),
                    bytes(input.as_bytes()),
                ],
            )
            .await
            {
                Ok(signature) => kit::jwt(&input, &to_vec(&signature)),
                Err(name) => format!("not signed: {name}"),
            },
        );
        answer.set(
            "export",
            list(&[
                JsValue::from_str(
                    &outcome("exportKey", &[JsValue::from_str("pkcs8"), signer.clone()]).await,
                ),
                JsValue::from_str(
                    &outcome("exportKey", &[JsValue::from_str("jwk"), signer.clone()]).await,
                ),
            ]),
        );
        let other = subtle(
            "generateKey",
            &[aes_256(), JsValue::FALSE, strings(&["wrapKey"])],
        )
        .await
        .map_err(at("generate a key to wrap with"))?;
        answer.set(
            "wrap",
            outcome(
                "wrapKey",
                &[
                    JsValue::from_str("pkcs8"),
                    signer,
                    other,
                    gcm(&[0_u8; kit::IV_BYTES]),
                ],
            )
            .await,
        );
        Ok(())
    }
}

/// The browser's vault through its adapters (`WebKeyProtector`, `WebSigner`, `WebOpener`) and
/// the persistent-storage call, for `crates/testkit/tests/web/vault.rs`. Each function drives the
/// adapter itself, not raw WebCrypto; raw IndexedDB and WebCrypto are used only to look at what
/// the adapters left behind. Every database it makes is named from its prefix and deleted again.
#[cfg(target_arch = "wasm32")]
mod vault {
    use std::cell::RefCell;
    use std::rc::Rc;

    use firecraft_model::{Error, SecretBytes};
    use firecraft_platform_web::indexeddb::{COPY_KEYS, KEYS, RECORDS, STORE_OBJECT_STORES};
    use firecraft_platform_web::storage::{
        deletes_after_seven_days, persisted, request_persistence, user_agent,
    };
    use firecraft_platform_web::vault::{INDEX_KEY, PEM_BEGIN, PEM_END, key_name};
    use firecraft_platform_web::{IndexedDbStore, WebKeyProtector, WebOpener, WebSigner};
    use firecraft_ports::keys::{AUTHENTICATION_FAILED, NO_SUCH_KEY};
    use firecraft_ports::{
        DeviceKeyState, KeyFamily, KeyId, KeyProtector, KeyUnavailable, KvStore, Opener,
        Precondition, SealedSigningKey, Signer, Table, Url, WriteBatch,
    };
    use firecraft_testkit::passphrase as kit;
    use js_sys::futures::{JsFuture, future_to_promise};
    use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::prelude::wasm_bindgen;
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::{IdbDatabase, IdbRequest};

    /// What the probe seals and opens.
    const TEXT: &[u8] = b"firecraft vault probe";
    /// The family of the probe's keys.
    const FAMILY: KeyFamily = KeyFamily::new("probe_vault");
    /// Another family.
    const OTHER: KeyFamily = KeyFamily::new("probe_other");
    /// The address of the key file the signer test serves beside the probe.
    const SIGNER_KEY_FILE: &str = "/probe/signer-key.pem";

    fn family(family: KeyFamily, generation: u32) -> KeyId {
        KeyId::Family { family, generation }
    }

    /// The error as the port carries it: its category and code, never a message (SEC-040).
    fn describe(error: &Error) -> String {
        format!("{:?} {}", error.category(), error.code().as_str())
    }

    /// The promise of a line, `pass: …` or `fail: …`.
    fn report(work: impl Future<Output = Result<String, String>> + 'static) -> Promise {
        future_to_promise(async move {
            let line = match work.await {
                Ok(line) => format!("pass: {line}"),
                Err(line) => format!("fail: {line}"),
            };
            Ok(JsValue::from_str(&line))
        })
    }

    /// The promise of a JSON answer, `json: {…}`, which the test judges member by member.
    fn answer(work: impl Future<Output = Object> + 'static) -> Promise {
        future_to_promise(async move {
            let answer = work.await;
            let text = js_sys::JSON::stringify(&answer)
                .ok()
                .and_then(|text| text.as_string())
                .unwrap_or_else(|| String::from("{\"failed\":\"the answer is not JSON\"}"));
            Ok(JsValue::from_str(&format!("json: {text}")))
        })
    }

    fn set(object: &Object, field: &str, value: impl Into<JsValue>) {
        let _ = Reflect::set(object, &JsValue::from_str(field), &value.into());
    }

    pub(super) fn name_of(value: &JsValue) -> String {
        Reflect::get(value, &JsValue::from_str("name"))
            .ok()
            .and_then(|name| name.as_string())
            .unwrap_or_else(|| String::from("a value without a name"))
    }

    /// Fails with `what` unless `outcome` is an error with `code`.
    fn expect_code<T>(what: &str, outcome: Result<T, Error>, code: &str) -> Result<(), String> {
        match outcome {
            Ok(_) => Err(format!("{what}: succeeded, not {code}")),
            Err(error) if error.code().as_str() == code => Ok(()),
            Err(error) => Err(format!("{what}: {}, not {code}", describe(&error))),
        }
    }

    async fn remove(name: &str) {
        // A database left behind is deleted by the next run's own deletion.
        let _ = IndexedDbStore::delete_named(name).await;
    }

    async fn fresh(name: &str) -> Result<(), String> {
        IndexedDbStore::delete_named(name)
            .await
            .map_err(|error| format!("{name} could not be deleted: {}", describe(&error)))
    }

    /// Waits for an IndexedDB request of the probe's own.
    pub(super) async fn done(request: &IdbRequest) -> Result<JsValue, String> {
        let promise = Promise::new(&mut |resolve, reject| {
            request.set_onsuccess(Some(&resolve));
            request.set_onerror(Some(&reject));
        });
        let outcome = JsFuture::from(promise).await;
        request.set_onsuccess(None);
        request.set_onerror(None);
        if outcome.is_err() {
            return Err(request
                .error()
                .ok()
                .flatten()
                .map_or_else(|| String::from("an error without a name"), |e| e.name()));
        }
        request.result().map_err(|thrown| name_of(&thrown))
    }

    /// The database `name` as it is, opened by the probe itself, not by an adapter.
    pub(super) async fn raw_open(name: &str) -> Result<IdbDatabase, String> {
        let factory = web_sys::window()
            .ok_or("no window")?
            .indexed_db()
            .map_err(|thrown| name_of(&thrown))?
            .ok_or("no IndexedDB")?;
        let request = factory.open(name).map_err(|thrown| name_of(&thrown))?;
        done(&request)
            .await
            .map_err(|why| format!("open {name}: {why}"))?
            .dyn_into::<IdbDatabase>()
            .map_err(|_| format!("open {name}: not a database"))
    }

    /// Every key and value of the object store `store` of `database`, read in one transaction.
    pub(super) async fn everything(
        database: &IdbDatabase,
        store: &str,
    ) -> Result<(Array, Array), String> {
        let failed = |thrown: JsValue| format!("read {store}: {}", name_of(&thrown));
        let transaction = database.transaction_with_str(store).map_err(failed)?;
        let object_store = transaction.object_store(store).map_err(failed)?;
        let keys = object_store.get_all_keys().map_err(failed)?;
        let values = object_store.get_all().map_err(failed)?;
        let keys: Array = done(&keys).await?.unchecked_into();
        let values: Array = done(&values).await?.unchecked_into();
        Ok((keys, values))
    }

    fn sorted(names: &[String]) -> Vec<String> {
        let mut names = names.to_vec();
        names.sort();
        names
    }

    /// The names the object store `store` of the database `name` holds, sorted.
    async fn names_in(name: &str, store: &str) -> Result<Vec<String>, String> {
        let database = raw_open(name).await?;
        let found = everything(&database, store).await;
        database.close();
        let (keys, _) = found?;
        let names: Vec<String> = keys
            .iter()
            .map(|key| key.as_string().unwrap_or_else(|| format!("{key:?}")))
            .collect();
        Ok(sorted(&names))
    }

    async fn expect_names(
        name: &str,
        store: &str,
        wanted: &[String],
        when: &str,
    ) -> Result<(), String> {
        let found = names_in(name, store).await?;
        if found == sorted(wanted) {
            Ok(())
        } else {
            Err(format!(
                "{when}: {store} holds {found:?}, not {:?}",
                sorted(wanted)
            ))
        }
    }

    pub(super) fn subtle() -> Result<JsValue, String> {
        let crypto: JsValue = web_sys::window()
            .ok_or("no window")?
            .crypto()
            .map_err(|thrown| name_of(&thrown))?
            .into();
        Reflect::get(&crypto, &JsValue::from_str("subtle")).map_err(|thrown| name_of(&thrown))
    }

    /// Calls `method` of `crypto.subtle` and waits for its answer, or the name of the refusal.
    pub(super) async fn call_subtle(
        method: &str,
        arguments: &[JsValue],
    ) -> Result<JsValue, String> {
        let subtle = subtle()?;
        let function: Function = Reflect::get(&subtle, &JsValue::from_str(method))
            .map_err(|thrown| name_of(&thrown))?
            .dyn_into()
            .map_err(|_| format!("{method} is not a function"))?;
        let list: Array = arguments.iter().collect();
        let promise: Promise = function
            .apply(&subtle, &list)
            .map_err(|thrown| name_of(&thrown))?
            .dyn_into()
            .map_err(|_| String::from("not a promise"))?;
        JsFuture::from(promise)
            .await
            .map_err(|thrown| name_of(&thrown))
    }

    /// `accepted`, or the name of what WebCrypto refused the call with.
    async fn subtle_outcome(method: &str, arguments: &[JsValue]) -> String {
        match call_subtle(method, arguments).await {
            Ok(_) => String::from("accepted"),
            Err(name) => name,
        }
    }

    pub(super) fn params(members: &[(&str, JsValue)]) -> JsValue {
        let object = Object::new();
        for (name, value) in members {
            set(&object, name, value.clone());
        }
        object.into()
    }

    pub(super) fn usages(items: &[&str]) -> JsValue {
        items
            .iter()
            .map(|item| JsValue::from_str(item))
            .collect::<Array>()
            .into()
    }

    pub(super) fn member(value: &JsValue, name: &str) -> JsValue {
        Reflect::get(value, &JsValue::from_str(name)).unwrap_or(JsValue::NULL)
    }

    /// `exportKey` of `key` in `format` and as `jwk`, each `accepted` or the name of the refusal.
    async fn exports(key: &JsValue, format: &str) -> [String; 2] {
        [
            subtle_outcome("exportKey", &[JsValue::from_str(format), key.clone()]).await,
            subtle_outcome("exportKey", &[JsValue::from_str("jwk"), key.clone()]).await,
        ]
    }

    async fn state(keys: &WebKeyProtector) -> Result<DeviceKeyState, String> {
        keys.state()
            .await
            .map_err(|error| format!("state: {}", describe(&error)))
    }

    async fn prepare(keys: &WebKeyProtector, key: KeyId) -> Result<(), String> {
        keys.prepare(key)
            .await
            .map_err(|error| format!("prepare {}: {}", key_name(key), describe(&error)))
    }

    /// The contract the desktop key protector's tests show, on the web adapter: a new database
    /// has no key; `create` makes the index key and refuses to run again; a seal opens; a
    /// changed byte of the ciphertext, the tag, the nonce or the associated data, a record
    /// shorter than a tag, and a key of another generation, of another family or the meta key
    /// each fail authentication; the keyed hash is stable and differs by family; a key never
    /// prepared is refused with the port's code and is not made; a key prepared again is kept.
    #[wasm_bindgen]
    pub fn vault_contract(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-contract");
            fresh(&name).await?;
            let keys = WebKeyProtector::named(&name);
            let outcome = contract(&name, &keys).await;
            drop(keys);
            remove(&name).await;
            outcome
        })
    }

    /// `bytes` with one bit of the byte at `at` changed.
    fn flip(bytes: &[u8], at: usize) -> Vec<u8> {
        let mut changed = bytes.to_vec();
        if let Some(byte) = changed.get_mut(at) {
            *byte ^= 1;
        }
        changed
    }

    /// One alteration of a sealed record: what was changed, the key, the nonce, the record and
    /// the associated data it is opened with.
    type Altered = (&'static str, KeyId, [u8; 12], Vec<u8>, Vec<u8>);

    async fn contract(name: &str, keys: &WebKeyProtector) -> Result<String, String> {
        let before = state(keys).await?;
        if before != DeviceKeyState::Absent {
            return Err(format!("a new database: state {before:?}, not Absent"));
        }
        keys.create()
            .await
            .map_err(|error| format!("create: {}", describe(&error)))?;
        let after = state(keys).await?;
        if after != DeviceKeyState::Ready {
            return Err(format!("after create: state {after:?}, not Ready"));
        }
        expect_code(
            "create a second time",
            keys.create().await,
            "keys.already_exists",
        )?;
        for key in [
            family(FAMILY, 1),
            family(FAMILY, 2),
            family(OTHER, 1),
            KeyId::Meta { generation: 1 },
        ] {
            prepare(keys, key).await?;
        }
        let nonce = [7_u8; 12];
        let associated = b"probe associated data".to_vec();
        let sealed = keys
            .seal(family(FAMILY, 1), nonce, TEXT, &associated)
            .await
            .map_err(|error| format!("seal: {}", describe(&error)))?;
        if sealed.len() != TEXT.len().saturating_add(16) {
            return Err(format!(
                "seal: {} bytes for {} of text",
                sealed.len(),
                TEXT.len()
            ));
        }
        let opened = keys
            .open(family(FAMILY, 1), nonce, &sealed, &associated)
            .await
            .map_err(|error| format!("open what was sealed: {}", describe(&error)))?;
        if opened.expose() != TEXT {
            return Err(String::from("open what was sealed: other bytes came back"));
        }
        let unauthentic = AUTHENTICATION_FAILED.as_str();
        let mut other_nonce = nonce;
        other_nonce[0] ^= 1;
        let last = sealed.len().saturating_sub(1);
        let short = sealed.get(..15).unwrap_or_default().to_vec();
        let altered: [Altered; 8] = [
            (
                "a changed byte of the ciphertext",
                family(FAMILY, 1),
                nonce,
                flip(&sealed, 0),
                associated.clone(),
            ),
            (
                "a changed byte of the tag",
                family(FAMILY, 1),
                nonce,
                flip(&sealed, last),
                associated.clone(),
            ),
            (
                "a changed byte of the nonce",
                family(FAMILY, 1),
                other_nonce,
                sealed.clone(),
                associated.clone(),
            ),
            (
                "a changed byte of the associated data",
                family(FAMILY, 1),
                nonce,
                sealed.clone(),
                flip(&associated, 3),
            ),
            (
                "a record shorter than a tag",
                family(FAMILY, 1),
                nonce,
                short,
                associated.clone(),
            ),
            (
                "the key of another generation",
                family(FAMILY, 2),
                nonce,
                sealed.clone(),
                associated.clone(),
            ),
            (
                "the key of another family",
                family(OTHER, 1),
                nonce,
                sealed.clone(),
                associated.clone(),
            ),
            (
                "the meta key",
                KeyId::Meta { generation: 1 },
                nonce,
                sealed.clone(),
                associated.clone(),
            ),
        ];
        for (what, key, nonce, record, data) in &altered {
            expect_code(
                what,
                keys.open(*key, *nonce, record, data).await,
                unauthentic,
            )?;
        }
        let first = hash(keys, FAMILY, b"alpha").await?;
        if first != hash(keys, FAMILY, b"alpha").await? {
            return Err(String::from("keyed hash: the same input gave two hashes"));
        }
        if first == hash(keys, OTHER, b"alpha").await?
            || first == hash(keys, FAMILY, b"beta").await?
        {
            return Err(String::from(
                "keyed hash: another family or key gave the same hash",
            ));
        }
        let missing = family(FAMILY, 3);
        let no_such_key = NO_SUCH_KEY.as_str();
        expect_code(
            "seal under a key never prepared",
            keys.seal(missing, nonce, TEXT, &associated).await,
            no_such_key,
        )?;
        expect_code(
            "open under a key never prepared",
            keys.open(missing, nonce, &sealed, &associated).await,
            no_such_key,
        )?;
        let kept = names_in(name, KEYS).await?;
        if kept.contains(&key_name(missing)) {
            return Err(String::from(
                "a key never prepared was made by a seal or an open",
            ));
        }
        prepare(keys, family(FAMILY, 1)).await?;
        let again = keys
            .open(family(FAMILY, 1), nonce, &sealed, &associated)
            .await
            .map_err(|error| format!("open after preparing the key again: {}", describe(&error)))?;
        if again.expose() != TEXT {
            return Err(String::from(
                "open after preparing the key again: other bytes",
            ));
        }
        Ok(format!(
            "state Absent then Ready; create refused again with keys.already_exists; sealed {} \
             bytes and opened; {} alterations refused with {unauthentic}; keyed hash stable and \
             apart by family and key; a key never prepared refused twice with {no_such_key} and \
             not made; a key prepared again kept; keys {kept:?}",
            sealed.len(),
            altered.len()
        ))
    }

    async fn hash(
        keys: &WebKeyProtector,
        family: KeyFamily,
        natural: &[u8],
    ) -> Result<[u8; 32], String> {
        keys.keyed_hash(family, natural)
            .await
            .map_err(|error| format!("keyed hash: {}", describe(&error)))
    }

    /// The records the probe keeps for after the reload: each the nonce and the seal of [`TEXT`]
    /// under a key, and the keyed hash behind a label, so that no value is as long as a key.
    const KEPT: [&str; 3] = ["probe/family", "probe/meta", "probe/hash"];
    /// The associated data of the kept seals.
    const ASSOCIATED: &[u8] = b"probe kept record";
    /// What precedes the keyed hash in its record.
    const HASH_LABEL: &[u8] = b"hash:";

    fn records() -> Table {
        Table::new(RECORDS)
    }

    /// The first half of the reload: the index key, a family key and a meta key, a seal under
    /// each of the two and a keyed hash, kept in the database's records.
    #[wasm_bindgen]
    pub fn vault_keep(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-kept");
            fresh(&name).await?;
            let keys = WebKeyProtector::named(&name);
            keys.create()
                .await
                .map_err(|error| format!("create: {}", describe(&error)))?;
            let mut batch = WriteBatch::new();
            for (record, key, nonce) in [
                (KEPT[0], family(FAMILY, 1), [1_u8; 12]),
                (KEPT[1], KeyId::Meta { generation: 1 }, [2_u8; 12]),
            ] {
                prepare(&keys, key).await?;
                let sealed = keys
                    .seal(key, nonce, TEXT, ASSOCIATED)
                    .await
                    .map_err(|error| format!("seal {record}: {}", describe(&error)))?;
                let mut value = nonce.to_vec();
                value.extend_from_slice(&sealed);
                batch = batch.put(records(), record.as_bytes().to_vec(), value);
            }
            let mut value = HASH_LABEL.to_vec();
            value.extend_from_slice(&hash(&keys, FAMILY, b"alpha").await?);
            batch = batch.put(records(), KEPT[2].as_bytes().to_vec(), value);
            let store = IndexedDbStore::open_named(&name)
                .await
                .map_err(|error| format!("open the store: {}", describe(&error)))?;
            store
                .write(batch)
                .await
                .map_err(|error| format!("keep the records: {}", describe(&error)))?;
            drop(store);
            drop(keys);
            let kept = names_in(&name, KEYS).await?;
            Ok(format!("keys {kept:?}; records {KEPT:?}"))
        })
    }

    /// The second half, in a new document: the keys are still there, still open what was
    /// sealed and give the same keyed hash; every record of every object store of the database
    /// is read, and only `keys` holds key objects, under the names of LOC-067, each not
    /// extractable and refusing `exportKey`, and no value anywhere is a key's bytes. Then the
    /// database is deleted.
    #[wasm_bindgen]
    pub fn vault_reopened(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-kept");
            let outcome = reopened(&name).await;
            remove(&name).await;
            outcome
        })
    }

    async fn reopened(name: &str) -> Result<String, String> {
        let keys = WebKeyProtector::named(name);
        let found = state(&keys).await?;
        if found != DeviceKeyState::Ready {
            return Err(format!("after the reload: state {found:?}, not Ready"));
        }
        let store = IndexedDbStore::open_named(name)
            .await
            .map_err(|error| format!("open the store: {}", describe(&error)))?;
        let mut kept = Vec::new();
        for record in KEPT {
            kept.push(
                store
                    .get(records(), record.as_bytes())
                    .await
                    .map_err(|error| format!("read {record}: {}", describe(&error)))?
                    .ok_or_else(|| format!("{record} is gone after the reload"))?,
            );
        }
        drop(store);
        for ((record, key), value) in KEPT
            .iter()
            .zip([family(FAMILY, 1), KeyId::Meta { generation: 1 }])
            .zip(&kept)
        {
            let (nonce, sealed) = value.split_at(12.min(value.len()));
            let nonce = <[u8; 12]>::try_from(nonce).map_err(|_| format!("{record}: no nonce"))?;
            let opened = keys
                .open(key, nonce, sealed, ASSOCIATED)
                .await
                .map_err(|error| format!("open {record} after the reload: {}", describe(&error)))?;
            if opened.expose() != TEXT {
                return Err(format!("open {record} after the reload: other bytes"));
            }
        }
        let again = hash(&keys, FAMILY, b"alpha").await?;
        let before = kept
            .get(2)
            .and_then(|record| record.get(HASH_LABEL.len()..));
        if before != Some(again.as_slice()) {
            return Err(String::from("keyed hash after the reload: another hash"));
        }
        drop(keys);
        let database = raw_open(name).await?;
        let inventory = judge(&database).await;
        database.close();
        Ok(format!(
            "after the reload the family and meta seals opened and the keyed hash was the same; \
             {}",
            inventory?
        ))
    }

    /// The bytes of `value` when it is a sequence of bytes: an `ArrayBuffer` or a view of one.
    pub(super) fn bytes_of(value: &JsValue) -> Option<Vec<u8>> {
        if value.is_instance_of::<js_sys::ArrayBuffer>() {
            return Some(Uint8Array::new(value).to_vec());
        }
        if js_sys::ArrayBuffer::is_view(value) {
            let view = Uint8Array::new(&member(value, "buffer"));
            let offset = u32::try_from(member(value, "byteOffset").as_f64()? as u64).ok()?;
            let length = u32::try_from(member(value, "byteLength").as_f64()? as u64).ok()?;
            return Some(
                view.subarray(offset, offset.saturating_add(length))
                    .to_vec(),
            );
        }
        None
    }

    /// Whether WebCrypto takes `bytes` as the raw bytes of a key: 16, 24 or 32 bytes that
    /// `importKey` accepts as AES-GCM, or 32 or 64 (a key as long as SHA-256 or as its block)
    /// that it accepts as HMAC-SHA-256.
    async fn importable(bytes: &[u8]) -> bool {
        let data: JsValue = Uint8Array::from(bytes).into();
        let raw = JsValue::from_str("raw");
        let aes = params(&[("name", JsValue::from_str("AES-GCM"))]);
        let hmac = params(&[
            ("name", JsValue::from_str("HMAC")),
            ("hash", JsValue::from_str("SHA-256")),
        ]);
        let as_aes = matches!(bytes.len(), 16 | 24 | 32)
            && subtle_outcome(
                "importKey",
                &[
                    raw.clone(),
                    data.clone(),
                    aes,
                    JsValue::FALSE,
                    usages(&["encrypt"]),
                ],
            )
            .await
                == "accepted";
        let as_hmac = matches!(bytes.len(), 32 | 64)
            && subtle_outcome(
                "importKey",
                &[raw, data, hmac, JsValue::FALSE, usages(&["sign"])],
            )
            .await
                == "accepted";
        as_aes || as_hmac
    }

    /// Reads every record of every object store of `database` and judges it: the object stores
    /// are those the store declares; only `keys` holds key objects, exactly the three of the
    /// first half, each not extractable, of its algorithm, and refusing `exportKey` as `raw` and
    /// as `jwk`; no value anywhere is a key's bytes ([`importable`]) or a JSON Web Key (an object
    /// with a `k` member).
    async fn judge(database: &IdbDatabase) -> Result<String, String> {
        let list = database.object_store_names();
        let stores: Vec<String> = (0..list.length()).filter_map(|at| list.get(at)).collect();
        let declared: Vec<String> = STORE_OBJECT_STORES
            .iter()
            .map(|store| (*store).to_owned())
            .collect();
        if sorted(&stores) != sorted(&declared) {
            return Err(format!(
                "the database declares {:?}, not {:?}",
                sorted(&stores),
                sorted(&declared)
            ));
        }
        let wanted = sorted(&[
            INDEX_KEY.to_owned(),
            key_name(family(FAMILY, 1)),
            key_name(KeyId::Meta { generation: 1 }),
        ]);
        let mut values = 0_usize;
        for store in &stores {
            let (keys, found) = everything(database, store).await?;
            for (key, value) in keys.iter().zip(found.iter()) {
                values = values.saturating_add(1);
                let label = key.as_string().unwrap_or_else(|| format!("{key:?}"));
                let at = format!("{store}/{label}");
                let is_key = value.is_instance_of::<web_sys::CryptoKey>();
                if store == KEYS {
                    if !is_key {
                        return Err(format!("{at} is not a key object"));
                    }
                    let algorithm = member(&member(&value, "algorithm"), "name")
                        .as_string()
                        .unwrap_or_default();
                    let expected = if label == INDEX_KEY {
                        "HMAC"
                    } else {
                        "AES-GCM"
                    };
                    if algorithm != expected {
                        return Err(format!("{at} is an {algorithm} key, not {expected}"));
                    }
                    if member(&value, "extractable") != JsValue::FALSE {
                        return Err(format!("{at} is extractable"));
                    }
                    let refused = exports(&value, "raw").await;
                    if refused != ["InvalidAccessError", "InvalidAccessError"] {
                        return Err(format!(
                            "{at}: exportKey as raw and jwk answered {refused:?}"
                        ));
                    }
                } else if is_key {
                    return Err(format!("{at} is a key object outside {KEYS}"));
                }
                if let Some(bytes) = bytes_of(&value)
                    && importable(&bytes).await
                {
                    return Err(format!(
                        "{at} is {} bytes that importKey takes as a key",
                        bytes.len()
                    ));
                }
                let jwk = member(&value, "k");
                if value.is_object() && !is_key && !jwk.is_undefined() && !jwk.is_null() {
                    return Err(format!("{at} is a JSON Web Key"));
                }
            }
            if store == KEYS {
                let names: Vec<String> = keys.iter().filter_map(|key| key.as_string()).collect();
                if sorted(&names) != wanted {
                    return Err(format!("{KEYS} holds {:?}, not {wanted:?}", sorted(&names)));
                }
            }
        }
        Ok(format!(
            "{values} values read in {} object stores; key objects only in {KEYS}: {wanted:?}, \
             none extractable, exportKey refused; no value a key's bytes or a JSON Web Key",
            stores.len()
        ))
    }

    /// `forget` and `retain` drop exactly the keys they name, a key dropped is not made again by
    /// a seal, and `erase` leaves no key in `keys` nor in the copy before a migration.
    #[wasm_bindgen]
    pub fn vault_drops(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-drops");
            fresh(&name).await?;
            let keys = WebKeyProtector::named(&name);
            let outcome = drops(&name, &keys).await;
            drop(keys);
            remove(&name).await;
            outcome
        })
    }

    /// The names of `kept` and of the index key.
    fn with_index(kept: &[KeyId]) -> Vec<String> {
        let mut names: Vec<String> = kept.iter().copied().map(key_name).collect();
        names.push(INDEX_KEY.to_owned());
        names
    }

    async fn drops(name: &str, keys: &WebKeyProtector) -> Result<String, String> {
        keys.create()
            .await
            .map_err(|error| format!("create: {}", describe(&error)))?;
        let [f1, f2, f3, o1, m1, m2] = [
            family(FAMILY, 1),
            family(FAMILY, 2),
            family(FAMILY, 3),
            family(OTHER, 1),
            KeyId::Meta { generation: 1 },
            KeyId::Meta { generation: 2 },
        ];
        for key in [f1, f2, f3, o1, m1, m2] {
            prepare(keys, key).await?;
        }
        keys.retain(Some(FAMILY), vec![1, 3], None)
            .await
            .map_err(|error| format!("retain {}: {}", FAMILY.name(), describe(&error)))?;
        expect_names(
            name,
            KEYS,
            &with_index(&[f1, f3, o1, m1, m2]),
            "after retain of generations 1 and 3",
        )
        .await?;
        keys.retain(None, vec![2], None)
            .await
            .map_err(|error| format!("retain the meta keys: {}", describe(&error)))?;
        expect_names(
            name,
            KEYS,
            &with_index(&[f1, f3, o1, m2]),
            "after retain of meta generation 2",
        )
        .await?;
        keys.forget(f3, None)
            .await
            .map_err(|error| format!("forget: {}", describe(&error)))?;
        let left = with_index(&[f1, o1, m2]);
        expect_names(name, KEYS, &left, "after forget of generation 3").await?;
        expect_code(
            "seal under a dropped key",
            keys.seal(f2, [3_u8; 12], TEXT, b"").await,
            NO_SUCH_KEY.as_str(),
        )?;
        expect_names(name, KEYS, &left, "after a seal under a dropped key").await?;
        // The copy before a migration copies the key objects too: erase must clear it as well.
        let store = IndexedDbStore::open_named(name)
            .await
            .map_err(|error| format!("open the store: {}", describe(&error)))?;
        store
            .make_backup(Some(Precondition {
                table: records(),
                key: b"probe-never-written".to_vec(),
                expected: None,
            }))
            .await
            .map_err(|error| format!("make the copy: {}", describe(&error)))?;
        drop(store);
        let copied = names_in(name, COPY_KEYS).await?;
        if copied != sorted(&left) {
            return Err(format!(
                "before erase the copy holds {copied:?}, not {:?}",
                sorted(&left)
            ));
        }
        keys.erase()
            .await
            .map_err(|error| format!("erase: {}", describe(&error)))?;
        expect_names(name, KEYS, &[], "after erase").await?;
        expect_names(name, COPY_KEYS, &[], "after erase, in the copy").await?;
        let after = state(keys).await?;
        if after != DeviceKeyState::Absent {
            return Err(format!("after erase: state {after:?}, not Absent"));
        }
        Ok(format!(
            "retain and forget dropped exactly the keys named, leaving {:?}; a dropped key was \
             not made again; erase left no key in {KEYS} nor in {COPY_KEYS} (which held {}); \
             state Absent",
            sorted(&left),
            copied.len()
        ))
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn from_hex(text: &str) -> Option<Vec<u8>> {
        if !text.len().is_multiple_of(2) {
            return None;
        }
        (0..text.len())
            .step_by(2)
            .map(|at| {
                text.get(at..at.saturating_add(2))
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            })
            .collect()
    }

    /// The error code of `outcome`, or `succeeded`.
    fn code_of<T>(outcome: Result<T, Error>) -> String {
        match outcome {
            Ok(_) => String::from("succeeded"),
            Err(error) => error.code().as_str().to_owned(),
        }
    }

    /// The text of the key file the test serves, as a file chosen by the user would be read; the
    /// browser's copy is overwritten once it is in Rust.
    async fn key_file() -> Result<SecretBytes, String> {
        let window = web_sys::window().ok_or("no window")?;
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str(SIGNER_KEY_FILE))
            .await
            .map_err(|thrown| format!("fetch the key file: {}", name_of(&thrown)))?
            .dyn_into()
            .map_err(|_| String::from("fetch the key file: not a response"))?;
        if !response.ok() {
            return Err(format!("fetch the key file: status {}", response.status()));
        }
        let buffer = JsFuture::from(
            response
                .array_buffer()
                .map_err(|thrown| format!("read the key file: {}", name_of(&thrown)))?,
        )
        .await
        .map_err(|thrown| format!("read the key file: {}", name_of(&thrown)))?;
        let view = Uint8Array::new(&buffer);
        let mut text = vec![0_u8; usize::try_from(view.length()).unwrap_or_default()];
        view.copy_to(&mut text);
        view.fill(0, 0, view.length());
        Ok(SecretBytes::new(text))
    }

    /// The signer, in the page that imports: the key file's key imported through `WebSigner`;
    /// the handle it returned; the key object it holds (not extractable, `sign` alone, refusing
    /// `exportKey` and `wrapKey`); a JWT it signs, which the test verifies outside the browser;
    /// and its refusals: text that is no key, a PEM block that is no PKCS #8 key, the desktop's
    /// form, a handle of no entry, a handle released. The handle is in the answer, for the page
    /// after the reload.
    #[wasm_bindgen]
    pub fn signer_import(_prefix: String) -> Promise {
        answer(async move {
            let answer = Object::new();
            if let Err(step) = import(&answer).await {
                set(&answer, "failed", step);
            }
            answer
        })
    }

    /// A non-extractable AES-GCM key for `wrapKey`, to try wrapping the signer's key with.
    async fn wrapping_key() -> Result<JsValue, String> {
        let parameters = params(&[
            ("name", JsValue::from_str("AES-GCM")),
            ("length", JsValue::from(256_u32)),
        ]);
        call_subtle(
            "generateKey",
            &[parameters, JsValue::FALSE, usages(&["wrapKey"])],
        )
        .await
        .map_err(|name| format!("generate a key to wrap with: {name}"))
    }

    async fn import(answer: &Object) -> Result<(), String> {
        let signer = WebSigner::new();
        let handle = signer
            .import(key_file().await?)
            .await
            .map_err(|error| format!("import: {}", describe(&error)))?;
        set(
            answer,
            "handle_bytes",
            u32::try_from(handle.as_bytes().len()).unwrap_or(u32::MAX),
        );
        set(answer, "handle", hex(handle.as_bytes()));
        let held = signer
            .held_key(&handle)
            .ok_or("the signer holds no key for its handle")?;
        set(
            answer,
            "is_crypto_key",
            held.is_instance_of::<web_sys::CryptoKey>(),
        );
        set(answer, "extractable", member(&held, "extractable"));
        set(answer, "usages", member(&held, "usages"));
        set(
            answer,
            "algorithm",
            member(&member(&held, "algorithm"), "name"),
        );
        let refused: Array = exports(&held, "pkcs8")
            .await
            .iter()
            .map(|name| JsValue::from_str(name))
            .collect();
        set(answer, "export", refused);
        let wrapper = wrapping_key().await?;
        let iv: JsValue = Uint8Array::from(&[0_u8; 12][..]).into();
        set(
            answer,
            "wrap",
            subtle_outcome(
                "wrapKey",
                &[
                    JsValue::from_str("pkcs8"),
                    held,
                    wrapper,
                    params(&[("name", JsValue::from_str("AES-GCM")), ("iv", iv)]),
                ],
            )
            .await,
        );
        let input = kit::signing_input();
        set(
            answer,
            "jwt",
            match signer.sign(&handle, input.as_bytes()).await {
                Ok(signature) => kit::jwt(&input, &signature),
                Err(error) => format!("not signed: {}", describe(&error)),
            },
        );
        let refusals = Object::new();
        set(
            &refusals,
            "not_a_key",
            code_of(signer.import(SecretBytes::new(b"not a key".to_vec())).await),
        );
        let not_pkcs8 = format!("{PEM_BEGIN}\nQUJDRA==\n{PEM_END}\n").into_bytes();
        set(
            &refusals,
            "not_pkcs8",
            code_of(signer.import(SecretBytes::new(not_pkcs8)).await),
        );
        let mut desktop_form = vec![0x01_u8];
        desktop_form.extend_from_slice(&[0x30; 64]);
        set(
            &refusals,
            "desktop_form",
            code_of(
                signer
                    .sign(&SealedSigningKey::from_bytes(desktop_form), b"x")
                    .await,
            ),
        );
        let mut other = handle.as_bytes().to_vec();
        if let Some(last) = other.last_mut() {
            *last ^= 1;
        }
        set(
            &refusals,
            "no_entry",
            code_of(
                signer
                    .sign(&SealedSigningKey::from_bytes(other), b"x")
                    .await,
            ),
        );
        let second = signer
            .import(key_file().await?)
            .await
            .map_err(|error| format!("import again: {}", describe(&error)))?;
        set(&refusals, "released", signer.release(&second));
        set(
            &refusals,
            "after_release",
            code_of(signer.sign(&second, b"x").await),
        );
        set(answer, "refusals", refusals);
        // The first handle still signs: releasing one entry touched no other.
        set(
            answer,
            "first_still_signs",
            signer.sign(&handle, b"x").await.is_ok(),
        );
        Ok(())
    }

    /// The signer in a new document: the handle of the page before the reload, given as hex in
    /// place of a prefix, names nothing any more.
    #[wasm_bindgen]
    pub fn signer_after_reload(handle: String) -> Promise {
        answer(async move {
            let answer = Object::new();
            match from_hex(&handle) {
                Some(bytes) => {
                    let signer = WebSigner::new();
                    let key = SealedSigningKey::from_bytes(bytes);
                    set(&answer, "sign", code_of(signer.sign(&key, b"x").await));
                }
                None => set(
                    &answer,
                    "failed",
                    format!("the handle {handle:?} is not hex"),
                ),
            }
            answer
        })
    }

    /// Calls the opener with `window.open` replaced by a function that records its arguments,
    /// and the page's activation reported as `active`; restores both. Answers the outcome and
    /// what was recorded.
    async fn open_with_stub(
        address: &str,
        active: bool,
    ) -> Result<(String, Vec<Vec<String>>), String> {
        let window: JsValue = web_sys::window().ok_or("no window")?.into();
        let navigator = member(&window, "navigator");
        let calls: Rc<RefCell<Vec<Vec<String>>>> = Rc::new(RefCell::new(Vec::new()));
        let recording = Rc::clone(&calls);
        let stub = Closure::<dyn FnMut(JsValue, JsValue, JsValue) -> JsValue>::new(
            move |url: JsValue, target: JsValue, features: JsValue| {
                recording.borrow_mut().push(
                    [url, target, features]
                        .iter()
                        .map(|value| value.as_string().unwrap_or_else(|| format!("{value:?}")))
                        .collect(),
                );
                JsValue::NULL
            },
        );
        let original = member(&window, "open");
        let activation = Object::new();
        set(&activation, "isActive", active);
        let descriptor = Object::new();
        set(&descriptor, "value", activation);
        set(&descriptor, "configurable", true);
        let user_activation = JsValue::from_str("userActivation");
        Reflect::define_property(
            navigator.unchecked_ref::<Object>(),
            &user_activation,
            &descriptor,
        )
        .map_err(|thrown| format!("stub the activation: {}", name_of(&thrown)))?;
        Reflect::set(&window, &JsValue::from_str("open"), stub.as_ref())
            .map_err(|thrown| format!("stub window.open: {}", name_of(&thrown)))?;
        let outcome = match Url::parse(address) {
            Ok(url) => code_of(WebOpener::new().open_url(&url).await),
            Err(_) => String::from("not an address"),
        };
        let _ = Reflect::set(&window, &JsValue::from_str("open"), &original);
        let _ = Reflect::delete_property(navigator.unchecked_ref::<Object>(), &user_activation);
        drop(stub);
        let recorded = calls.borrow().clone();
        Ok((outcome, recorded))
    }

    /// The opener refuses `http`, `javascript`, `data` and `file` addresses without calling
    /// `window.open`, opens an `https` address in a new browsing context with `noopener` and
    /// `noreferrer`, refuses without calling it when the page has no activation, and never
    /// changes the page's own address. `window.open` is replaced by a recorder: no window opens.
    #[wasm_bindgen]
    pub fn opener_addresses(_prefix: String) -> Promise {
        report(async move {
            let window = web_sys::window().ok_or("no window")?;
            let before = window
                .location()
                .href()
                .map_err(|thrown| name_of(&thrown))?;
            for address in [
                "http://example.com/",
                "javascript:void(0)",
                "data:text/html,probe",
                "file:///probe.txt",
            ] {
                let (outcome, calls) = open_with_stub(address, true).await?;
                if outcome != "opener.scheme_refused" || !calls.is_empty() {
                    return Err(format!(
                        "{address}: {outcome}, window.open called {} times",
                        calls.len()
                    ));
                }
            }
            let address = "https://example.com/firecraft?probe=1";
            let (outcome, calls) = open_with_stub(address, true).await?;
            let wanted = vec![vec![
                address.to_owned(),
                String::from("_blank"),
                String::from("noopener,noreferrer"),
            ]];
            if outcome != "succeeded" || calls != wanted {
                return Err(format!(
                    "{address}: {outcome}, window.open called with {calls:?}"
                ));
            }
            let (blocked, calls) = open_with_stub(address, false).await?;
            if blocked != "opener.popup_blocked" || !calls.is_empty() {
                return Err(format!(
                    "{address} without activation: {blocked}, window.open called {} times",
                    calls.len()
                ));
            }
            let after = window
                .location()
                .href()
                .map_err(|thrown| name_of(&thrown))?;
            if after != before {
                return Err(String::from("the page's own address changed"));
            }
            Ok(format!(
                "http, javascript, data and file refused with opener.scheme_refused before \
                 window.open; {address} opened as {wanted:?}; without activation \
                 opener.popup_blocked before window.open; the page's address unchanged"
            ))
        })
    }

    /// What the browser answers to `navigator.storage.persisted()`, which asks nothing of the
    /// user (`persist()` may prompt in Firefox, so the probe never calls it).
    #[wasm_bindgen]
    pub fn storage_persistence(_prefix: String) -> Promise {
        report(async move {
            let seven_days = if deletes_after_seven_days(&user_agent()) {
                "the seven-day sentence is said"
            } else {
                "the seven-day sentence is not said"
            };
            persisted()
                .await
                .map(|answer| format!("persisted() answered {}; {seven_days}", answer.as_str()))
                .map_err(|error| format!("persisted() failed: {}", describe(&error)))
        })
    }

    /// What the browser answers to `navigator.storage.persist()`, the request the app makes at
    /// the first save (SEC-077), and what `persisted()` says after it. Called only in browsers
    /// that answer it without asking the user (Chrome, Edge and Safari, KC-339): the test never
    /// runs it in Firefox, which prompts.
    #[wasm_bindgen]
    pub fn storage_request(_prefix: String) -> Promise {
        report(async move {
            let asked = request_persistence()
                .await
                .map_err(|error| format!("persist() failed: {}", describe(&error)))?;
            let after = persisted().await.map_err(|error| {
                format!("persisted() after persist() failed: {}", describe(&error))
            })?;
            Ok(format!(
                "persist() answered {} without a prompt; persisted() then answered {}",
                asked.as_str(),
                after.as_str()
            ))
        })
    }

    /// The fixed test vector of LOC-065, kept in the store crate.
    const VECTOR: &str = include_str!("../../../crates/store/tests/vectors/layout-v1.json");

    /// The bytes of the hexadecimal text `text`.
    fn unhex(text: &str) -> Result<Vec<u8>, String> {
        let digits = text.as_bytes();
        if !digits.len().is_multiple_of(2) {
            return Err(format!("{text} is not hexadecimal"));
        }
        let (pairs, _) = digits.as_chunks::<2>();
        pairs
            .iter()
            .map(|pair| {
                std::str::from_utf8(pair)
                    .ok()
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                    .ok_or_else(|| format!("{text} is not hexadecimal"))
            })
            .collect()
    }

    /// The nonces of the vector, handed out through the `Random` port in the order they are
    /// drawn, as the store draws its nonces (ARC-020).
    struct Nonces(RefCell<Vec<u8>>);

    impl firecraft_ports::Random for Nonces {
        fn fill(&self, buffer: &mut [u8]) -> Result<(), Error> {
            let mut left = self.0.borrow_mut();
            if left.len() < buffer.len() {
                return Err(Error::new(
                    firecraft_model::Category::Internal,
                    firecraft_model::error_code!("probe.nonces_used_up"),
                ));
            }
            let rest = left.split_off(buffer.len());
            buffer.copy_from_slice(&left);
            *left = rest;
            Ok(())
        }
    }

    /// `bytes` imported as a key that script cannot read, or can when `extractable`:
    /// HMAC-SHA-256 for the index key, AES-GCM otherwise, with the usages the adapter gives the
    /// keys it makes.
    async fn import_raw(bytes: &[u8], hmac: bool, extractable: bool) -> Result<JsValue, String> {
        let data: JsValue = Uint8Array::from(bytes).into();
        let (algorithm, uses) = if hmac {
            (
                params(&[
                    ("name", JsValue::from_str("HMAC")),
                    ("hash", JsValue::from_str("SHA-256")),
                ]),
                usages(&["sign", "verify"]),
            )
        } else {
            (
                params(&[("name", JsValue::from_str("AES-GCM"))]),
                usages(&["encrypt", "decrypt"]),
            )
        };
        call_subtle(
            "importKey",
            &[
                JsValue::from_str("raw"),
                data,
                algorithm,
                JsValue::from_bool(extractable),
                uses,
            ],
        )
        .await
    }

    /// Puts `key` into the object store `keys` of `database` under `name`, as the adapter keeps
    /// the keys it makes.
    pub(super) async fn put_key(
        database: &IdbDatabase,
        name: &str,
        key: &JsValue,
    ) -> Result<(), String> {
        let failed = |thrown: JsValue| format!("keep {name}: {}", name_of(&thrown));
        let transaction = database
            .transaction_with_str_and_mode(KEYS, web_sys::IdbTransactionMode::Readwrite)
            .map_err(failed)?;
        let request = transaction
            .object_store(KEYS)
            .and_then(|store| store.put_with_key(key, &JsValue::from_str(name)))
            .map_err(failed)?;
        done(&request).await.map(drop)
    }

    /// Deletes the keys `names` from the object store `keys` of `database`, as something other
    /// than the adapter would.
    async fn delete_keys(database: &IdbDatabase, names: &[String]) -> Result<(), String> {
        let failed = |thrown: JsValue| format!("delete keys: {}", name_of(&thrown));
        let transaction = database
            .transaction_with_str_and_mode(KEYS, web_sys::IdbTransactionMode::Readwrite)
            .map_err(failed)?;
        let store = transaction.object_store(KEYS).map_err(failed)?;
        for name in names {
            let request = store.delete(&JsValue::from_str(name)).map_err(failed)?;
            done(&request).await?;
        }
        Ok(())
    }

    /// SEC-003: an AES-GCM key under a family key's name and an HMAC key under the index key's
    /// name, both of which script can read, put where the adapter keeps its own keys, are
    /// refused as a damaged key is (`keys.damaged`), and stay where they are; the same bytes
    /// imported as keys that script cannot read then open, and so do keys the adapter makes
    /// itself once those are gone.
    #[wasm_bindgen]
    pub fn vault_extractable(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-extractable");
            let outcome = extractable_refused(&name).await;
            remove(&name).await;
            outcome
        })
    }

    /// The bytes of the AES-GCM key and of the HMAC key the probe puts in place of the
    /// adapter's own.
    const FOREIGN_AES: [u8; 32] = [0x5a; 32];
    const FOREIGN_HMAC: [u8; 32] = [0xa5; 32];

    /// Puts the probe's two keys under the names of `key` and of the index key, imported with
    /// `extractable` as given, after checking that the browser made them so.
    async fn put_pair(name: &str, key: KeyId, extractable: bool) -> Result<(), String> {
        let database = raw_open(name).await?;
        let kept = async {
            for (label, bytes, hmac) in [
                (key_name(key), FOREIGN_AES, false),
                (INDEX_KEY.to_owned(), FOREIGN_HMAC, true),
            ] {
                let made = import_raw(&bytes, hmac, extractable)
                    .await
                    .map_err(|why| format!("import {label}: {why}"))?;
                if member(&made, "extractable") != JsValue::from_bool(extractable) {
                    return Err(format!(
                        "{label}: the browser did not answer extractable {extractable}"
                    ));
                }
                put_key(&database, &label, &made).await?;
            }
            Ok::<(), String>(())
        }
        .await;
        database.close();
        kept
    }

    /// Fails with `what` unless `outcome` is the damaged key's error, its category included.
    fn expect_damaged<T>(what: &str, outcome: Result<T, Error>) -> Result<(), String> {
        let wanted = "Internal keys.damaged";
        match outcome {
            Ok(_) => Err(format!("{what}: succeeded, not {wanted}")),
            Err(error) if describe(&error) == wanted => Ok(()),
            Err(error) => Err(format!("{what}: {}, not {wanted}", describe(&error))),
        }
    }

    /// The protector is ready, and `key` seals, opens what it sealed, and the index key hashes.
    async fn opens(keys: &WebKeyProtector, key: KeyId, what: &str) -> Result<(), String> {
        let found = state(keys).await?;
        if found != DeviceKeyState::Ready {
            return Err(format!("{what}: state {found:?}, not Ready"));
        }
        let nonce = [4_u8; 12];
        let sealed = keys
            .seal(key, nonce, TEXT, b"")
            .await
            .map_err(|error| format!("{what}: seal: {}", describe(&error)))?;
        let opened = keys
            .open(key, nonce, &sealed, b"")
            .await
            .map_err(|error| format!("{what}: open: {}", describe(&error)))?;
        if opened.expose() != TEXT {
            return Err(format!("{what}: open gave other bytes"));
        }
        keys.keyed_hash(FAMILY, b"alpha")
            .await
            .map_err(|error| format!("{what}: keyed hash: {}", describe(&error)))?;
        Ok(())
    }

    async fn extractable_refused(name: &str) -> Result<String, String> {
        let key = family(FAMILY, 1);
        let names = vec![key_name(key), INDEX_KEY.to_owned()];
        fresh(name).await?;
        drop(
            IndexedDbStore::open_named(name)
                .await
                .map_err(|error| format!("open {name}: {}", describe(&error)))?,
        );
        put_pair(name, key, true).await?;
        let keys = WebKeyProtector::named(name);
        let found = state(&keys).await?;
        if found != DeviceKeyState::Unavailable(KeyUnavailable::Failed) {
            return Err(format!(
                "with keys script can read: state {found:?}, not Unavailable(Failed)"
            ));
        }
        let nonce = [4_u8; 12];
        expect_damaged(
            "seal under an extractable family key",
            keys.seal(key, nonce, TEXT, b"").await,
        )?;
        expect_damaged(
            "open under an extractable family key",
            keys.open(key, nonce, &[0_u8; 40], b"").await,
        )?;
        expect_damaged(
            "keyed hash under an extractable index key",
            keys.keyed_hash(FAMILY, b"alpha").await,
        )?;
        // Never replaced: `create` beside it writes nothing, as beside any index key.
        expect_code(
            "create beside an extractable index key",
            keys.create().await,
            "keys.already_exists",
        )?;
        drop(keys);
        expect_names(name, KEYS, &names, "after the refusals").await?;

        put_pair(name, key, false).await?;
        let keys = WebKeyProtector::named(name);
        opens(&keys, key, "the same bytes, not extractable").await?;
        drop(keys);

        let database = raw_open(name).await?;
        let deleted = delete_keys(&database, &names).await;
        database.close();
        deleted?;
        let keys = WebKeyProtector::named(name);
        keys.create()
            .await
            .map_err(|error| format!("create: {}", describe(&error)))?;
        prepare(&keys, key).await?;
        opens(&keys, key, "the adapter's own keys").await?;
        drop(keys);
        Ok(format!(
            "extractable AES-GCM and HMAC keys under {names:?}: state Unavailable(Failed); seal,              open and keyed hash refused with Internal keys.damaged; create refused with              keys.already_exists; both kept; the same bytes not extractable: Ready, sealed,              opened, hashed; the adapter's own keys: Ready, sealed, opened, hashed"
        ))
    }

    /// The first 16 hexadecimal digits of `bytes`, for a line that says what differed.
    fn short(bytes: &[u8]) -> String {
        bytes
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Fails unless `found` is the vector's `wanted` (hexadecimal).
    fn same(what: &str, found: &[u8], wanted: &str) -> Result<(), String> {
        let wanted = unhex(wanted)?;
        if found == wanted.as_slice() {
            Ok(())
        } else {
            Err(format!(
                "{what}: {} bytes beginning {}, not the vector's {} bytes beginning {}",
                found.len(),
                short(found),
                wanted.len(),
                short(&wanted)
            ))
        }
    }

    /// The vector of LOC-065 through the web key protector: the derived keys imported as keys
    /// that script cannot read and kept where the adapter keeps its own, then the keyed hash,
    /// the store key and associated data the store's layout builds from it, and the record and
    /// pointer sealed with the nonces drawn through the `Random` port, each compared byte for
    /// byte with the vector.
    #[wasm_bindgen]
    pub fn vault_vector(prefix: String) -> Promise {
        report(async move {
            let name = format!("{prefix}-vector");
            let outcome = vector(&name).await;
            remove(&name).await;
            outcome
        })
    }

    async fn vector(name: &str) -> Result<String, String> {
        use firecraft_store::layout::{associated_data, envelope, hashed_key};
        let vector: serde_json::Value =
            serde_json::from_str(VECTOR).map_err(|_| String::from("the vector is not JSON"))?;
        let text = |path: &str| -> Result<String, String> {
            vector
                .pointer(path)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("the vector has no {path}"))
        };
        let number = |path: &str| -> Result<u32, String> {
            vector
                .pointer(path)
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| format!("the vector has no {path}"))
        };
        let family = KeyFamily::new("connections");
        if text("/inputs/family")? != family.name() {
            return Err(String::from("the vector names another family"));
        }
        let generation = number("/inputs/generation")?;
        let meta = number("/inputs/meta_generation")?;
        let family_key = KeyId::Family { family, generation };
        let meta_key = KeyId::Meta { generation: meta };

        fresh(name).await?;
        drop(
            IndexedDbStore::open_named(name)
                .await
                .map_err(|error| format!("open {name}: {}", describe(&error)))?,
        );
        let database = raw_open(name).await?;
        let kept = async {
            for (label, path, hmac) in [
                (INDEX_KEY.to_owned(), "/adapter/index_key", true),
                (key_name(family_key), "/adapter/family_key", false),
                (key_name(meta_key), "/adapter/meta_key", false),
            ] {
                let key = import_raw(&unhex(&text(path)?)?, hmac, false)
                    .await
                    .map_err(|why| format!("import {label}: {why}"))?;
                if member(&key, "extractable") != JsValue::FALSE {
                    return Err(format!("{label} was imported extractable"));
                }
                put_key(&database, &label, &key).await?;
            }
            Ok::<(), String>(())
        }
        .await;
        database.close();
        kept?;

        let keys = WebKeyProtector::named(name);
        let found = state(&keys).await?;
        if found != DeviceKeyState::Ready {
            return Err(format!(
                "with the vector's keys: state {found:?}, not Ready"
            ));
        }
        let natural_key = text("/inputs/natural_key")?;
        let hash = keys
            .keyed_hash(family, natural_key.as_bytes())
            .await
            .map_err(|error| format!("keyed hash: {}", describe(&error)))?;
        same("the keyed hash", &hash, &text("/adapter/index_hash")?)?;
        let store_key = hashed_key(family.name(), generation, &hash);
        if store_key != text("/adapter/record_store_key")? {
            return Err(format!("the store key is {store_key}, not the vector's"));
        }
        let schema = number("/inputs/schema_version")?;
        let associated = associated_data(family.name(), &store_key, schema);
        same(
            "the record's associated data",
            &associated,
            &text("/adapter/record_associated_data")?,
        )?;

        let mut nonces = unhex(&text("/inputs/record_nonce")?)?;
        nonces.extend(unhex(&text("/inputs/pointer_nonce")?)?);
        let random = Nonces(RefCell::new(nonces));
        let mut seals = Vec::new();
        for (what, key, plaintext, associated, sealed, bytes) in [
            (
                "the record",
                family_key,
                text("/inputs/record_plaintext")?.into_bytes(),
                associated,
                "/adapter/record_sealed",
                "/adapter/record_bytes",
            ),
            (
                "the pointer",
                meta_key,
                unhex(&text("/layout/pointer_plaintext")?)?,
                unhex(&text("/layout/pointer_associated_data")?)?,
                "/adapter/pointer_sealed",
                "/adapter/pointer_bytes",
            ),
        ] {
            let mut nonce = [0_u8; 12];
            firecraft_ports::Random::fill(&random, &mut nonce)
                .map_err(|error| format!("{what}'s nonce: {}", describe(&error)))?;
            let sealed_now = keys
                .seal(key, nonce, &plaintext, &associated)
                .await
                .map_err(|error| format!("seal {what}: {}", describe(&error)))?;
            same(&format!("{what} sealed"), &sealed_now, &text(sealed)?)?;
            same(
                &format!("{what}'s bytes"),
                &envelope(&nonce, &sealed_now),
                &text(bytes)?,
            )?;
            let opened = keys
                .open(key, nonce, &sealed_now, &associated)
                .await
                .map_err(|error| format!("open {what}: {}", describe(&error)))?;
            if opened.expose() != plaintext.as_slice() {
                return Err(format!("{what} opened to other bytes"));
            }
            seals.push(sealed_now.len());
        }
        Ok(format!(
            "from the vector's derived keys, imported as keys script cannot read, the keyed hash \
             gave the store key {store_key}; the associated data and the bytes of the record \
             ({} sealed) and of the pointer ({} sealed) were the vector's, with the nonces drawn \
             through the Random port, and both opened again",
            seals.first().copied().unwrap_or(0),
            seals.get(1).copied().unwrap_or(0)
        ))
    }
}

/// The passphrase of the web vault (SEC-078), for `crates/testkit/tests/web/web_vault.rs`.
#[cfg(target_arch = "wasm32")]
#[path = "browser_probe/web_vault.rs"]
mod web_vault;

/// What a host needs of the page beside its canvas, for `crates/testkit/tests/web/host.rs`.
#[cfg(target_arch = "wasm32")]
#[path = "browser_probe/host.rs"]
mod host;

/// What the vault leaves behind and what an interruption leaves whole (SEC-078, SEC-130), for the
/// same tests.
#[cfg(target_arch = "wasm32")]
#[path = "browser_probe/vault_guards.rs"]
mod vault_guards;

#[cfg(target_arch = "wasm32")]
mod app {
    use std::sync::Arc;

    use firecraft_engine::settings::SettingsFamily;
    use firecraft_engine::{
        About, BuildInfo, Caller, CredentialHome, Engine, Fencing, Options, Place, Ports,
        StoreState, commands,
    };
    use firecraft_model::{Error, Level};
    use firecraft_platform_web::indexeddb::{DATABASE, RECORDS};
    use firecraft_platform_web::{
        BrowserClock, BrowserRandom, BrowserSpawner, IndexedDbStore, PLATFORM, TakeOver,
        WebInstanceLock, WebKeyProtector, capabilities_here,
    };
    use firecraft_ports::{
        KeyFamily, KeyProtector, KeyRange, KvStore, Logger, Precondition, RingBufferSink, Table,
        WriteBatch, shared,
    };
    use firecraft_store::Store;
    use firecraft_store::keeping::families_for;
    use js_sys::Promise;
    use js_sys::futures::{JsFuture, future_to_promise};
    use serde_json::{Value, json};
    use wasm_bindgen::prelude::wasm_bindgen;
    use wasm_bindgen::{JsCast, JsValue};

    /// The setting the probes write and read back.
    pub(super) const THEME: &str = "appearance.theme";

    pub(super) fn describe(error: &Error) -> String {
        format!("{:?} {}", error.category(), error.code().as_str())
    }

    /// The promise of a probe's report line.
    pub(super) fn report(work: impl Future<Output = Result<String, String>> + 'static) -> Promise {
        future_to_promise(async move {
            let line = match work.await {
                Ok(line) => format!("pass: {line}"),
                Err(line) => format!("fail: {line}"),
            };
            Ok(JsValue::from_str(&line))
        })
    }

    /// An engine as the app's start makes it: the page's capability report, the store's ports of
    /// `src/store.rs` and the network's. Nothing is opened yet.
    pub(super) fn engine() -> Result<Engine, String> {
        engine_taking_over(&TakeOver::new())
    }

    /// [`engine`], which takes the store from another tab when it opens it while `take_over` is
    /// asked for.
    pub(super) fn engine_taking_over(take_over: &TakeOver) -> Result<Engine, String> {
        let logger = Logger::new(Arc::new(RingBufferSink::default()), Arc::new(BrowserClock));
        engine_with(logger, take_over)
    }

    /// A logger that keeps every level in a buffer of its own, which the probe reads when a step
    /// fails: the phases the engine and the store tell as they open the store are at
    /// [`Level::Debug`], which the app's own logger does not keep.
    fn traced() -> (Logger, Arc<RingBufferSink>) {
        let sink = Arc::new(RingBufferSink::default());
        let logger = Logger::new(sink.clone(), Arc::new(BrowserClock)).with_max_level(Level::Debug);
        (logger, sink)
    }

    /// How many of the last lines logged a failure's text carries.
    const TRACE_LINES: usize = 20;

    /// The last [`TRACE_LINES`] lines `sink` kept, oldest first, each with its time.
    fn trace(sink: &RingBufferSink) -> String {
        let entries = sink.entries();
        let start = entries.len().saturating_sub(TRACE_LINES);
        let lines: Vec<String> = entries
            .get(start..)
            .unwrap_or_default()
            .iter()
            .map(ToString::to_string)
            .collect();
        if lines.is_empty() {
            String::from("nothing")
        } else {
            lines.join(" | ")
        }
    }

    /// [`after`], with the last lines the engine and the store logged.
    fn after_traced(steps: &[String], problem: String, sink: &RingBufferSink) -> String {
        format!("{} [last logged: {}]", after(steps, problem), trace(sink))
    }

    /// An engine as [`engine`] makes it, logging through `logger`. The probe's page lies below the
    /// root, so the probe says what the app's start says at the root, whose store this is: the
    /// product's own reading of the path ([`firecraft_platform_web::canonical::at_root`], SEC-079)
    /// is neither used nor changed here.
    fn engine_with(logger: Logger, take_over: &TakeOver) -> Result<Engine, String> {
        let clock = Arc::new(BrowserClock);
        let registry = commands::registry(About {
            build: BuildInfo::this_build(),
            platform: PLATFORM,
            capabilities: capabilities_here(),
        })
        .map_err(|error| format!("the registry: {}", describe(&error)))?;
        let signer = firecraft_web_host::store::signer();
        let network = firecraft_web_host::store::network(&logger, Arc::clone(&signer));
        let ports = Ports {
            spawner: Arc::new(BrowserSpawner),
            clock,
            logger,
        };
        let engine = Engine::with_network(
            registry,
            ports,
            Some(firecraft_web_host::store::ports(&signer, take_over)),
            Some(network),
            None,
        );
        engine.set_place(Place::Root);
        Ok(engine)
    }

    /// Runs the command `id` as the interface does, with the confirmation `confirm` when given.
    pub(super) async fn run(
        engine: &Engine,
        id: &str,
        params: &Value,
        confirm: Option<&str>,
    ) -> Result<Value, Error> {
        let options = match confirm {
            Some(word) => Options::default().confirmed(word),
            None => Options::default(),
        };
        engine
            .by(Caller::Interface)
            .invoke_with(id, params, options)
            .outcome()
            .await
    }

    pub(super) async fn set_theme(engine: &Engine, value: &str) -> Result<(), Error> {
        run(
            engine,
            "settings.set",
            &json!({"key": THEME, "value": value}),
            None,
        )
        .await
        .map(|_| ())
    }

    pub(super) async fn theme(engine: &Engine) -> Result<Value, String> {
        run(engine, "settings.get", &json!({"key": THEME}), None)
            .await
            .map(|shown| {
                shown
                    .pointer("/settings/0/value")
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .map_err(|error| format!("settings.get: {}", describe(&error)))
    }

    /// Waits `millis` milliseconds on the browser's clock.
    pub(super) async fn pause(millis: u64) {
        firecraft_ports::Clock::sleep(&BrowserClock, std::time::Duration::from_millis(millis))
            .await;
    }

    /// Opens the engine's store and fails unless it ends `Ready` with `created` as given.
    pub(super) async fn ready(engine: &Engine, created: bool, when: &str) -> Result<(), String> {
        match engine.open_store().await {
            StoreState::Ready { created: found } if found == created => Ok(()),
            other => Err(format!(
                "{when}: the store is {other:?}, not Ready {{ created: {created} }}"
            )),
        }
    }

    /// Whether the database `name` exists, where the browser says (`indexedDB.databases()`).
    pub(super) async fn database_exists(name: &str) -> Result<bool, String> {
        let window = web_sys::window().ok_or("no window")?;
        let factory = window.indexed_db().ok().flatten().ok_or("no IndexedDB")?;
        let databases = js_sys::Reflect::get(&factory, &"databases".into())
            .ok()
            .and_then(|function| function.dyn_into::<js_sys::Function>().ok())
            .ok_or("indexedDB.databases() is not offered")?;
        let listed = databases
            .call0(&factory)
            .ok()
            .and_then(|promise| promise.dyn_into::<Promise>().ok())
            .ok_or("indexedDB.databases() gave no promise")?;
        let found: js_sys::Array = JsFuture::from(listed)
            .await
            .ok()
            .and_then(|value| value.dyn_into().ok())
            .ok_or("indexedDB.databases() failed")?;
        Ok(found.iter().any(|entry| {
            js_sys::Reflect::get(&entry, &"name".into())
                .ok()
                .and_then(|value| value.as_string())
                .is_some_and(|found| found == name)
        }))
    }

    /// Whether this origin holds the app's database, for the canonical origin's tests (REL-034):
    /// the page of the app at an origin that is not canonical must have opened none.
    #[wasm_bindgen]
    pub fn app_database_here(_prefix: String) -> Promise {
        report(async move {
            let here = database_exists(DATABASE).await?;
            let origin = web_sys::window()
                .and_then(|window| window.location().origin().ok())
                .unwrap_or_default();
            Ok(format!("{origin} holds {DATABASE}: {here}"))
        })
    }

    /// How long one step of the reload's probes may take: well under the harness's 150 s for
    /// the whole line, so that a step that waits without end is named rather than the probe
    /// writing nothing.
    const STEP_LIMIT: u64 = 20;

    /// Marks the root element with `data-fc-step-<step>` when a step starts and with
    /// `data-fc-step-<step>-done` when it ends, so that the harness's diagnosis of a page that
    /// wrote no line (its `marks`) shows how far the probe got.
    fn mark_step(step: &str, done: bool) {
        let name = if done {
            format!("data-fc-step-{step}-done")
        } else {
            format!("data-fc-step-{step}")
        };
        if let Some(root) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.document_element())
        {
            let _ = root.set_attribute(&name, "");
        }
    }

    /// `work`, unless it takes longer than [`STEP_LIMIT`] seconds: then the step fails with its
    /// name, `<step> did not finish within N s`, and `work` is dropped where it waited.
    pub(super) async fn within<T>(step: &str, work: impl Future<Output = T>) -> Result<T, String> {
        use std::task::Poll;
        mark_step(step, false);
        let mut work = std::pin::pin!(work);
        let mut timer = std::pin::pin!(firecraft_ports::Clock::sleep(
            &BrowserClock,
            std::time::Duration::from_secs(STEP_LIMIT)
        ));
        let outcome = std::future::poll_fn(|context| {
            if let Poll::Ready(value) = work.as_mut().poll(context) {
                return Poll::Ready(Ok(value));
            }
            if timer.as_mut().poll(context).is_ready() {
                return Poll::Ready(Err(format!("{step} did not finish within {STEP_LIMIT} s")));
            }
            Poll::Pending
        })
        .await;
        if outcome.is_ok() {
            mark_step(step, true);
        }
        outcome
    }

    /// Whether the store's Web Lock can be had now (`ifAvailable`), taken and let go at once,
    /// with a short pause after, so that the engine asked next finds it as it was.
    pub(super) async fn lock_free(step: &str) -> Result<&'static str, String> {
        let guard = within(step, WebInstanceLock::new().acquire())
            .await?
            .map_err(|error| format!("{step}: {}", describe(&error)))?;
        let free = guard.is_some();
        drop(guard);
        pause(300).await;
        Ok(if free { "free" } else { "held elsewhere" })
    }

    /// The adapters the engine opens, each alone and each within its limit, before the engine:
    /// the Web Lock, the database with a read of the records, and the key protector's state.
    async fn adapters_alone(steps: &mut Vec<String>) -> Result<(), String> {
        steps.push(format!("the lock alone: {}", lock_free("lock").await?));
        let store = within("open-database", IndexedDbStore::open())
            .await?
            .map_err(|error| format!("open-database: {}", describe(&error)))?;
        let read = within(
            "read-records",
            firecraft_ports::KvStore::scan(
                &store,
                Table::new(RECORDS),
                firecraft_ports::KeyRange::all(),
                1,
            ),
        )
        .await?;
        store.close();
        let read = read.map_err(|error| format!("read-records: {}", describe(&error)))?;
        steps.push(format!(
            "the database alone opened and gave {} record",
            read.len()
        ));
        let keys = WebKeyProtector::new();
        let state = within("keys", keys.state())
            .await?
            .map_err(|error| format!("keys: {}", describe(&error)))?;
        drop(keys);
        steps.push(format!("the keys alone: {state:?}"));
        Ok(())
    }

    /// A table of the probe's own in the store's database. Its keys are arrays in the object store
    /// `records`, which sort after every key of the store's table, so the store never reads them
    /// (`firecraft_platform_web::indexeddb`); what is written there is deleted again.
    const SCRATCH: Table = Table::new("probe_scratch");

    /// The key and bytes of the store's own record `name` (`count`, `epoch`) of its meta
    /// generation, `None` when there is none.
    async fn own_record(
        kv: &IndexedDbStore,
        name: &str,
    ) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
        let ending = format!("/{name}");
        let own = kv
            .scan(Table::new(RECORDS), KeyRange::prefix(b"_meta/"), 64)
            .await
            .map_err(|error| format!("read-{name}: {}", describe(&error)))?;
        Ok(own
            .into_iter()
            .find(|(key, _)| key.ends_with(ending.as_bytes())))
    }

    /// Each write the engine's opening makes, alone and within its limit, on the adapters the
    /// engine uses: a keyed hash with the stored index key, a strict write, a write under the
    /// condition a takeover uses (the count record), and the key protector's `retain` under the
    /// epoch, for a family that has no key, so that it deletes nothing.
    async fn writes_alone(steps: &mut Vec<String>) -> Result<(), String> {
        let keys = WebKeyProtector::new();
        within(
            "keyed-hash",
            keys.keyed_hash(KeyFamily::new("settings"), b"probe"),
        )
        .await?
        .map_err(|error| format!("keyed-hash: {}", describe(&error)))?;
        steps.push(String::from("a keyed hash alone"));
        let kv = within("open-database-again", IndexedDbStore::open())
            .await?
            .map_err(|error| format!("open-database-again: {}", describe(&error)))?;
        let outcome = scratch_writes(&kv, &keys, steps).await;
        kv.close();
        drop(keys);
        outcome
    }

    /// Milliseconds since `start` (`Date.now()`), for the steps a failure's text lists: how long
    /// a strict write took while the key protector's own connection was open beside it.
    fn took(start: f64) -> String {
        format!("{:.0} ms", js_sys::Date::now() - start)
    }

    async fn scratch_writes(
        kv: &IndexedDbStore,
        keys: &WebKeyProtector,
        steps: &mut Vec<String>,
    ) -> Result<(), String> {
        let key = b"write".to_vec();
        let start = js_sys::Date::now();
        within(
            "strict-write",
            kv.write(WriteBatch::new().put(SCRATCH, key.clone(), vec![1])),
        )
        .await?
        .map_err(|error| format!("strict-write: {}", describe(&error)))?;
        steps.push(format!("a strict write alone in {}", took(start)));
        let (count_key, count) = within("read-count", own_record(kv, "count"))
            .await??
            .ok_or("read-count: the store has no count record")?;
        let start = js_sys::Date::now();
        within(
            "conditional-write",
            kv.write(
                WriteBatch::new()
                    .require(Table::new(RECORDS), count_key.clone(), Some(count.clone()))
                    .put(SCRATCH, key.clone(), vec![2]),
            ),
        )
        .await?
        .map_err(|error| format!("conditional-write: {}", describe(&error)))?;
        within(
            "scratch-delete",
            kv.write(WriteBatch::new().delete(SCRATCH, key)),
        )
        .await?
        .map_err(|error| format!("scratch-delete: {}", describe(&error)))?;
        steps.push(format!("a conditional write alone in {}", took(start)));
        // The fence of the key protector's deletions is the epoch record; a store that has
        // none yet is fenced by its count record instead, which the opening reads as well.
        let (fence_key, fence) = within("read-epoch", own_record(kv, "epoch"))
            .await??
            .unwrap_or((count_key, count));
        let require = Precondition {
            table: Table::new(RECORDS),
            key: fence_key,
            expected: Some(fence),
        };
        let start = js_sys::Date::now();
        within(
            "conditional-retain",
            keys.retain(Some(KeyFamily::new("probe")), Vec::new(), Some(require)),
        )
        .await?
        .map_err(|error| format!("conditional-retain: {}", describe(&error)))?;
        steps.push(format!("a conditional retain alone in {}", took(start)));
        Ok(())
    }

    /// The store's opening alone, on adapters of its own with the families and fencing of the
    /// web app's engine, telling its phases to `logger`, and the reading of the settings through
    /// it; then everything it opened is closed, as dropping the engine closes it.
    async fn store_alone(steps: &mut Vec<String>, logger: &Logger) -> Result<(), String> {
        let kv = shared(
            within("store-alone-database", IndexedDbStore::open())
                .await?
                .map_err(|error| format!("store-alone-database: {}", describe(&error)))?,
        );
        let ports = firecraft_store::Ports {
            kv: kv.clone(),
            keys: shared(WebKeyProtector::new()),
            random: Arc::new(BrowserRandom),
            clock: Arc::new(BrowserClock),
        };
        let start = js_sys::Date::now();
        let opened = within(
            "store-alone",
            Store::open_logged(
                ports,
                families_for(CredentialHome::Passphrase),
                Fencing::Epoch,
                logger,
            ),
        )
        .await
        .and_then(|opened| opened.map_err(|error| format!("store-alone: {}", describe(&error))));
        let read = match opened {
            Ok(store) => {
                steps.push(format!("the store alone opened in {}", took(start)));
                let read = within("read-setting", store.list::<SettingsFamily>())
                    .await
                    .and_then(|read| {
                        read.map_err(|error| format!("read-setting: {}", describe(&error)))
                    });
                drop(store);
                read
            }
            Err(problem) => Err(problem),
        };
        kv.close();
        let read = read?;
        steps.push(format!(
            "it read {} setting and {} unreadable",
            read.records.len(),
            read.unreadable.len()
        ));
        Ok(())
    }

    /// Fails with the steps that ended before `problem`, so that the line says how far it got.
    fn after(steps: &[String], problem: String) -> String {
        if steps.is_empty() {
            problem
        } else {
            format!("{problem} (after: {})", steps.join("; "))
        }
    }

    /// The first half of the reload: the app's store, new, with a setting written to it. Each
    /// step has its limit; once the engine is dropped, the line says whether the store's lock
    /// was let go before the test moves to the next document.
    #[wasm_bindgen]
    pub fn app_store_keep(_prefix: String) -> Promise {
        report(async move {
            let mut steps = Vec::new();
            within("delete", IndexedDbStore::delete_named(DATABASE))
                .await?
                .map_err(|error| format!("a store left before: {}", describe(&error)))?;
            let (logger, sink) = traced();
            let engine = engine_with(logger, &TakeOver::new())?;
            within("open-store", ready(&engine, true, "the first start"))
                .await
                .and_then(|ready| ready)
                .map_err(|problem| after_traced(&steps, problem, &sink))?;
            steps.push(String::from("the store opened"));
            within("set-theme", set_theme(&engine, "dark"))
                .await
                .and_then(|set| set.map_err(|error| format!("settings.set: {}", describe(&error))))
                .map_err(|problem| after_traced(&steps, problem, &sink))?;
            drop(engine);
            pause(300).await;
            let lock = lock_free("lock-after")
                .await
                .map_err(|problem| after(&steps, problem))?;
            Ok(format!(
                "a new store was made and the theme set to dark; once the engine was dropped \
                 the lock was {lock}"
            ))
        })
    }

    /// The engine of a document after a reload, with the store it found opened, and what the
    /// steps before it found: `shown` for a passing line (the adapters alone and the engine, as
    /// short as before), `alone` for a failure's text, with the buffer of the phases logged.
    pub(super) struct Reopened {
        pub(super) engine: Engine,
        pub(super) shown: Vec<String>,
        alone: Vec<String>,
        sink: Arc<RingBufferSink>,
    }

    impl Reopened {
        /// `problem`, with the steps that ended before it and the last lines logged.
        pub(super) fn failed(&self, problem: String) -> String {
            after_traced(&self.alone, problem, &self.sink)
        }

        /// `work` within its limit as [`within`] runs it, counted among the steps once it ends.
        pub(super) async fn within<T>(
            &mut self,
            step: &'static str,
            work: impl Future<Output = T>,
        ) -> Result<T, String> {
            let done = within(step, work).await?;
            self.alone.push(format!("{step} ended"));
            Ok(done)
        }
    }

    /// Opens the store that exists through a new engine, in a document after a reload, as every
    /// probe run of a second document does: the adapters alone, each write of the opening
    /// alone, the store's opening alone, the lock again, then the engine's opening, each within
    /// its limit, so that a step that waits without end fails with its own name and, from the
    /// store's opening on, the last lines the engine and the store logged as each phase began.
    pub(super) async fn reopen(when: &str) -> Result<Reopened, String> {
        let mut shown = Vec::new();
        adapters_alone(&mut shown)
            .await
            .map_err(|problem| after(&shown, problem))?;
        let (logger, sink) = traced();
        let mut alone = shown.clone();
        writes_alone(&mut alone)
            .await
            .map_err(|problem| after(&alone, problem))?;
        store_alone(&mut alone, &logger)
            .await
            .map_err(|problem| after_traced(&alone, problem, &sink))?;
        let lock = lock_free("lock-again")
            .await
            .map_err(|problem| after_traced(&alone, problem, &sink))?;
        alone.push(format!("the lock again: {lock}"));
        let engine = engine_with(logger, &TakeOver::new())?;
        within("open-store", ready(&engine, false, when))
            .await
            .and_then(|ready| ready)
            .map_err(|problem| after_traced(&alone, problem, &sink))?;
        shown.push(String::from("the engine opened the store"));
        alone.push(String::from("the engine opened the store"));
        Ok(Reopened {
            engine,
            shown,
            alone,
            sink,
        })
    }

    /// The second half, in a new document: the store opens as it was left, with the setting.
    /// The adapters are first opened alone, then each write of the opening and the store's
    /// opening itself are run alone, each within its limit, then the engine's opening and the
    /// reading of the setting are timed, so that a step that waits without end names itself:
    /// `fail: <step> did not finish within 20 s (after: …)`, with the last lines the engine and
    /// the store logged as each phase began, `[last logged: …]`. A passing line names only the
    /// adapters' steps, as short as before.
    #[wasm_bindgen]
    pub fn app_store_reopened(_prefix: String) -> Promise {
        report(async move {
            let mut reopened = reopen("after the reload").await?;
            let engine = reopened.engine.clone();
            let found = reopened
                .within("read-theme", theme(&engine))
                .await
                .and_then(|found| found)
                .map_err(|problem| reopened.failed(problem))?;
            if found == json!("dark") {
                Ok(format!(
                    "the store opened as it was left; the theme is still dark ({})",
                    reopened.shown.join("; ")
                ))
            } else {
                Err(format!(
                    "after the reload the theme is {found}, not \"dark\""
                ))
            }
        })
    }

    /// Two engines on the page, as two tabs: the second finds the store held and its change is
    /// refused; then the key protector's deletions are held to their condition on the store's
    /// records (ARC-045), so that a tab that lost the store deletes no key.
    #[wasm_bindgen]
    pub fn app_second_tab(prefix: String) -> Promise {
        report(async move {
            IndexedDbStore::delete_named(DATABASE)
                .await
                .map_err(|error| format!("a store left before: {}", describe(&error)))?;
            let first = engine()?;
            ready(&first, true, "the first tab").await?;
            let second = engine()?;
            let state = second.open_store().await;
            if state != StoreState::HeldElsewhere {
                return Err(format!(
                    "the second tab's store is {state:?}, not HeldElsewhere"
                ));
            }
            let refused = match set_theme(&second, "dark").await {
                Ok(()) => return Err(String::from("the second tab changed a setting")),
                Err(error) => describe(&error),
            };
            if theme(&first).await? == json!("dark") {
                return Err(String::from("the second tab's change reached the store"));
            }
            drop(second);
            drop(first);
            let _ = IndexedDbStore::delete_named(DATABASE).await;

            let name = format!("{prefix}-key-fence");
            let _ = IndexedDbStore::delete_named(&name).await;
            let outcome = async {
                let keys = WebKeyProtector::named(&name);
                keys.create()
                    .await
                    .map_err(|error| format!("create: {}", describe(&error)))?;
                let kv = IndexedDbStore::open_named(&name)
                    .await
                    .map_err(|error| format!("open: {}", describe(&error)))?;
                firecraft_testkit::keys::deletions_hold_to_their_condition(
                    &keys,
                    &kv,
                    Table::new(RECORDS),
                    true,
                )
                .await
            }
            .await;
            let _ = IndexedDbStore::delete_named(&name).await;
            let fenced = outcome?;
            Ok(format!(
                "the second tab found the store held and its change was refused with {refused}; \
                 {fenced}"
            ))
        })
    }

    /// **Erase all data**: afterwards the browser lists no database of the app, the store is
    /// closed, the settings are the defaults, and the next start makes a new store, without a
    /// reload (SEC-092).
    #[wasm_bindgen]
    pub fn app_erase(_prefix: String) -> Promise {
        report(async move {
            IndexedDbStore::delete_named(DATABASE)
                .await
                .map_err(|error| format!("a store left before: {}", describe(&error)))?;
            let engine = engine()?;
            ready(&engine, true, "the first start").await?;
            set_theme(&engine, "dark")
                .await
                .map_err(|error| format!("settings.set: {}", describe(&error)))?;
            run(&engine, "data.erase_all", &json!({}), Some("erase"))
                .await
                .map_err(|error| format!("data.erase_all: {}", describe(&error)))?;
            if database_exists(DATABASE).await? {
                return Err(format!(
                    "after the erasure the browser still lists {DATABASE}"
                ));
            }
            let state = engine.store_state();
            if state != StoreState::Closed {
                return Err(format!(
                    "after the erasure the store is {state:?}, not Closed"
                ));
            }
            ready(&engine, true, "after the erasure").await?;
            let found = theme(&engine).await?;
            if found == json!("dark") {
                return Err(String::from("after the erasure the theme is still dark"));
            }
            drop(engine);
            let _ = IndexedDbStore::delete_named(DATABASE).await;
            Ok(format!(
                "the browser lists no {DATABASE} database, the store was closed, and opening it \
                 again made a new one whose theme is {found}"
            ))
        })
    }
}

/// What the web app does with credentials across a reload, with emulators, and without a
/// network, through the engine as `mod app` makes it, for `crates/testkit/tests/web/session.rs`.
/// Every request the engine sends goes through `window.fetch`, which [`Fetch`] replaces for the
/// probe's document: nothing leaves the page for Google, and what was asked is recorded.
#[cfg(target_arch = "wasm32")]
mod session {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::rc::Rc;

    use firecraft_platform_web::IndexedDbStore;
    use firecraft_platform_web::indexeddb::DATABASE;
    use firecraft_testkit::leaks;
    use js_sys::futures::JsFuture;
    use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
    use serde_json::{Value, json};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::prelude::wasm_bindgen;
    use wasm_bindgen::{JsCast, JsValue};

    use super::app::{
        describe, engine, pause, ready, reopen, report, run, set_theme, theme, within,
    };
    use super::vault::{bytes_of, everything, member, name_of, raw_open, subtle};

    /// The file the session tests serve beside the probe: the key file, the token, and the key's
    /// private bytes in hexadecimal.
    const SECRETS: &str = "/probe/session-secrets.json";
    /// The project of every connection the probe adds.
    const PROJECT: &str = "demo-project";
    /// What the stand-in answers every Google API request with: enough for each probe of the
    /// connection test to count the service as reached.
    const API_ANSWER: &str = r#"{"projectNumber":"123456789012","projectId":"demo-project"}"#;
    /// The size of the pieces in which a secret is searched for (`firecraft_testkit::leaks`).
    const PIECE: usize = 16;

    /// How the replaced `fetch` answers.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Mode {
        /// As Google would: the token endpoint with an access token, every other Google API with
        /// [`API_ANSWER`]; any other host is refused as a network failure.
        Google,
        /// As a browser without a network: every request rejected with a `TypeError`.
        Offline,
        /// Loopback requests go to the browser's own `fetch`, and what it does is recorded; any
        /// other host is refused without being asked.
        Loopback,
    }

    /// One request the replaced `fetch` was asked for.
    struct Seen {
        method: String,
        url: String,
        /// Whether its `Authorization` header named the bearer given to [`Fetch::install`].
        bearer: bool,
        /// The `targetAddressSpace` the request or its `fetch` options carried, or `absent`
        /// (KC-303).
        space: String,
        /// What became of it.
        outcome: Rc<RefCell<String>>,
    }

    type FetchClosure = Closure<dyn FnMut(JsValue, JsValue) -> JsValue>;

    /// `window.fetch` replaced for this document, put back when dropped.
    pub(super) struct Fetch {
        original: JsValue,
        _closure: FetchClosure,
        seen: Rc<RefCell<Vec<Seen>>>,
    }

    fn text_member(value: &JsValue, name: &str) -> Option<String> {
        Reflect::get(value, &JsValue::from_str(name))
            .ok()
            .and_then(|found| found.as_string())
    }

    /// The value of the header `name` of the request `request`.
    fn header(request: &JsValue, name: &str) -> Option<String> {
        let headers = member(request, "headers");
        let get: Function = Reflect::get(&headers, &JsValue::from_str("get"))
            .ok()?
            .dyn_into()
            .ok()?;
        get.call1(&headers, &JsValue::from_str(name))
            .ok()?
            .as_string()
    }

    /// The host of `url`, as the URL parser of the ports reads it.
    fn host_of(url: &str) -> String {
        firecraft_ports::Url::parse(url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }

    fn loopback(host: &str) -> bool {
        firecraft_testkit::site::is_loopback(host)
    }

    /// A response of the stand-in: status 200, JSON.
    fn answer(body: &str) -> JsValue {
        let init = web_sys::ResponseInit::new();
        init.set_status(200);
        let headers = Object::new();
        let _ = Reflect::set(
            &headers,
            &JsValue::from_str("content-type"),
            &JsValue::from_str("application/json"),
        );
        let _ = Reflect::set(&init, &JsValue::from_str("headers"), &headers);
        match web_sys::Response::new_with_opt_str_and_init(Some(body), &init) {
            Ok(response) => Promise::resolve(&response).into(),
            Err(thrown) => Promise::reject(&thrown).into(),
        }
    }

    /// A rejection as a browser gives one for a request that found no network.
    fn refused() -> JsValue {
        Promise::reject(&js_sys::TypeError::new("Failed to fetch")).into()
    }

    /// What became of a request the browser itself answered.
    async fn settled(promise: Promise) -> String {
        match JsFuture::from(promise).await {
            Ok(response) => format!(
                "answered {}",
                member(&response, "status")
                    .as_f64()
                    .map_or_else(|| String::from("?"), |status| format!("{status}"))
            ),
            Err(thrown) => format!("rejected with {}", name_of(&thrown)),
        }
    }

    impl Fetch {
        /// Replaces `window.fetch`; `bearer` is the token Google requests must carry, and the one
        /// the stand-in of the token endpoint hands out.
        pub(super) fn install(mode: Mode, bearer: &str) -> Result<Self, String> {
            let window = web_sys::window().ok_or("no window")?;
            let original = Reflect::get(&window, &JsValue::from_str("fetch"))
                .map_err(|thrown| format!("read fetch: {}", name_of(&thrown)))?;
            let forward: Function = original
                .clone()
                .dyn_into()
                .map_err(|_| String::from("fetch is not a function"))?;
            let seen: Rc<RefCell<Vec<Seen>>> = Rc::new(RefCell::new(Vec::new()));
            let record = Rc::clone(&seen);
            let expected = format!("Bearer {bearer}");
            let token_answer = json!({
                "access_token": bearer,
                "expires_in": 3599,
                "token_type": "Bearer",
            })
            .to_string();
            let page = window.clone();
            let closure: FetchClosure =
                Closure::wrap(Box::new(move |input: JsValue, init: JsValue| -> JsValue {
                    let url = input
                        .as_string()
                        .or_else(|| text_member(&input, "url"))
                        .unwrap_or_default();
                    let method =
                        text_member(&input, "method").unwrap_or_else(|| String::from("GET"));
                    // The adapter gives the option beside the request; a browser that knows it
                    // may also show it on the request itself.
                    let space = text_member(&init, "targetAddressSpace")
                        .or_else(|| text_member(&input, "targetAddressSpace"))
                        .unwrap_or_else(|| String::from("absent"));
                    let bearer = header(&input, "authorization").is_some_and(|v| v == expected);
                    let outcome = Rc::new(RefCell::new(String::from("pending")));
                    record.borrow_mut().push(Seen {
                        method: method.clone(),
                        url: url.clone(),
                        bearer,
                        space,
                        outcome: Rc::clone(&outcome),
                    });
                    let host = host_of(&url);
                    let say = |text: &str| *outcome.borrow_mut() = text.to_owned();
                    match mode {
                        Mode::Offline => {
                            say("refused as without a network");
                            refused()
                        }
                        Mode::Google if host == "oauth2.googleapis.com" && method == "POST" => {
                            say("answered with a token");
                            answer(&token_answer)
                        }
                        Mode::Google if host.ends_with(".googleapis.com") => {
                            say("answered");
                            answer(API_ANSWER)
                        }
                        Mode::Loopback if loopback(&host) => {
                            match forward.call2(&page, &input, &init) {
                                Ok(promise) => {
                                    let promise: Promise = promise.unchecked_into();
                                    let waited = promise.clone();
                                    let outcome = Rc::clone(&outcome);
                                    js_sys::futures::spawn_local(async move {
                                        let found = settled(waited).await;
                                        *outcome.borrow_mut() = found;
                                    });
                                    promise.into()
                                }
                                Err(thrown) => {
                                    say(&format!("threw {}", name_of(&thrown)));
                                    Promise::reject(&thrown).into()
                                }
                            }
                        }
                        Mode::Google | Mode::Loopback => {
                            say("refused by the stand-in");
                            refused()
                        }
                    }
                }));
            Reflect::set(&window, &JsValue::from_str("fetch"), closure.as_ref())
                .map_err(|thrown| format!("replace fetch: {}", name_of(&thrown)))?;
            Ok(Self {
                original,
                _closure: closure,
                seen,
            })
        }

        /// Each request as `METHOD URL (outcome)`.
        fn lines(&self) -> Vec<String> {
            self.seen
                .borrow()
                .iter()
                .map(|seen| format!("{} {} ({})", seen.method, seen.url, seen.outcome.borrow()))
                .collect()
        }

        /// How many requests went to each `METHOD host/path`, the query left out.
        fn tally(&self) -> String {
            let mut counts: BTreeMap<String, u32> = BTreeMap::new();
            for seen in self.seen.borrow().iter() {
                let place = firecraft_ports::Url::parse(&seen.url).map_or_else(
                    |_| seen.url.clone(),
                    |url| format!("{}{}", url.host_str().unwrap_or_default(), url.path()),
                );
                let count = counts
                    .entry(format!("{} {place}", seen.method))
                    .or_insert(0);
                *count = count.saturating_add(1);
            }
            counts
                .iter()
                .map(|(place, count)| format!("{place} x{count}"))
                .collect::<Vec<_>>()
                .join(", ")
        }

        /// How many requests asked the token endpoint.
        pub(super) fn token_requests(&self) -> usize {
            self.urls()
                .iter()
                .filter(|url| host_of(url) == "oauth2.googleapis.com")
                .count()
        }

        fn urls(&self) -> Vec<String> {
            self.seen
                .borrow()
                .iter()
                .map(|seen| seen.url.clone())
                .collect()
        }
    }

    impl Drop for Fetch {
        fn drop(&mut self) {
            if let Some(window) = web_sys::window() {
                let _ = Reflect::set(&window, &JsValue::from_str("fetch"), &self.original);
            }
        }
    }

    type SubtleClosure =
        Closure<dyn FnMut(JsValue, JsValue, JsValue, JsValue, JsValue) -> Result<JsValue, JsValue>>;

    /// What the WebCrypto calls of the app's code were given (LOC-014).
    #[derive(Default)]
    struct Calls {
        /// Calls per method.
        counts: BTreeMap<&'static str, u32>,
        /// Calls of `encrypt`, `decrypt` or `sign` whose key was not a key object that script
        /// cannot read, each with what it was.
        readable_keys: Vec<String>,
        /// The `keyData` of each `importKey`, kept to see that it was cleared after the call.
        imported: Vec<Uint8Array>,
        /// `importKey` calls that asked for an extractable key.
        extractable_imports: u32,
    }

    /// `encrypt`, `decrypt`, `sign` and `importKey` of `crypto.subtle` replaced by recorders
    /// that call the browser's own, for this document; put back when dropped.
    pub(super) struct Spy {
        subtle: Object,
        _closures: Vec<SubtleClosure>,
        calls: Rc<RefCell<Calls>>,
    }

    const SPIED: [&str; 4] = ["encrypt", "decrypt", "sign", "importKey"];

    impl Spy {
        pub(super) fn install() -> Result<Self, String> {
            let subtle: Object = subtle()?.unchecked_into();
            let calls = Rc::new(RefCell::new(Calls::default()));
            let mut closures = Vec::new();
            for method in SPIED {
                let original: Function = Reflect::get(&subtle, &JsValue::from_str(method))
                    .ok()
                    .and_then(|value| value.dyn_into().ok())
                    .ok_or_else(|| format!("crypto.subtle has no {method}"))?;
                let record = Rc::clone(&calls);
                let target = subtle.clone();
                let closure: SubtleClosure = Closure::wrap(Box::new(
                    move |a: JsValue, b: JsValue, c: JsValue, d: JsValue, e: JsValue| {
                        {
                            let mut calls = record.borrow_mut();
                            let count = calls.counts.entry(method).or_insert(0);
                            *count = count.saturating_add(1);
                            if method == "importKey" {
                                if js_sys::ArrayBuffer::is_view(&b) {
                                    calls.imported.push(b.clone().unchecked_into());
                                }
                                if d != JsValue::FALSE {
                                    calls.extractable_imports =
                                        calls.extractable_imports.saturating_add(1);
                                }
                            } else if !b.is_instance_of::<web_sys::CryptoKey>() {
                                calls
                                    .readable_keys
                                    .push(format!("{method}: not a key object"));
                            } else if member(&b, "extractable") != JsValue::FALSE {
                                calls
                                    .readable_keys
                                    .push(format!("{method}: an extractable key"));
                            }
                        }
                        let arguments: Array = if method == "importKey" {
                            [a, b, c, d, e].iter().collect()
                        } else {
                            [a, b, c].iter().collect()
                        };
                        original.apply(&target, &arguments)
                    },
                ));
                Reflect::set(&subtle, &JsValue::from_str(method), closure.as_ref())
                    .map_err(|thrown| format!("replace {method}: {}", name_of(&thrown)))?;
                closures.push(closure);
            }
            Ok(Self {
                subtle,
                _closures: closures,
                calls,
            })
        }

        /// How many times a key signed, or the first call whose key script could read (SEC-003).
        pub(super) fn signatures(&self) -> Result<u32, String> {
            let calls = self.calls.borrow();
            match calls.readable_keys.first() {
                Some(first) => Err(format!("a WebCrypto call had {first}")),
                None => Ok(calls.counts.get("sign").copied().unwrap_or(0)),
            }
        }

        /// What the calls show, or the first thing in them that breaks LOC-014.
        fn judge(&self) -> Result<String, String> {
            let calls = self.calls.borrow();
            if let Some(first) = calls.readable_keys.first() {
                return Err(format!(
                    "{} WebCrypto calls had a key script can read, the first {first}",
                    calls.readable_keys.len()
                ));
            }
            if calls.extractable_imports > 0 {
                return Err(format!(
                    "{} importKey calls asked for an extractable key",
                    calls.extractable_imports
                ));
            }
            if calls.imported.is_empty() {
                return Err(String::from("the key was imported without importKey"));
            }
            let kept: Vec<usize> = calls
                .imported
                .iter()
                .map(|data| data.to_vec().iter().filter(|byte| **byte != 0).count())
                .collect();
            if kept.iter().any(|count| *count > 0) {
                return Err(format!(
                    "the bytes handed to importKey were not cleared after the call: {kept:?} \
                     bytes of {} arrays are not zero",
                    kept.len()
                ));
            }
            let counts: Vec<String> = calls
                .counts
                .iter()
                .map(|(method, count)| format!("{method} x{count}"))
                .collect();
            Ok(format!(
                "WebCrypto calls [{}], each with a key object script cannot read; the {} \
                 arrays handed to importKey were all zero after the call",
                counts.join(", "),
                calls.imported.len()
            ))
        }
    }

    impl Drop for Spy {
        fn drop(&mut self) {
            for method in SPIED {
                let _ = Reflect::delete_property(&self.subtle, &JsValue::from_str(method));
            }
        }
    }

    /// The secrets the test made: the key file's text, the token, and the key's private bytes in
    /// hexadecimal. Read with the browser's own `fetch`, before any stand-in.
    pub(super) struct Secrets {
        pub(super) key_file: String,
        pub(super) token: String,
        der_hex: String,
    }

    pub(super) async fn secrets() -> Result<Secrets, String> {
        let window = web_sys::window().ok_or("no window")?;
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str(SECRETS))
            .await
            .map_err(|thrown| format!("fetch {SECRETS}: {}", name_of(&thrown)))?
            .unchecked_into();
        if response.status() != 200 {
            return Err(format!("fetch {SECRETS}: status {}", response.status()));
        }
        let text = JsFuture::from(response.text().map_err(|thrown| name_of(&thrown))?)
            .await
            .map_err(|thrown| name_of(&thrown))?
            .as_string()
            .unwrap_or_default();
        let value: Value =
            serde_json::from_str(&text).map_err(|_| format!("{SECRETS} is not JSON"))?;
        let field = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("{SECRETS} has no {name}"))
        };
        Ok(Secrets {
            key_file: field("key_file")?,
            token: field("token")?,
            der_hex: field("der_hex")?,
        })
    }

    /// Whether the test adds a key (`key`, scenario 7 of spec 005) or a pasted token (`token`,
    /// CON-026).
    fn kind_of(argument: &str) -> Result<bool, String> {
        match argument {
            "key" => Ok(true),
            "token" => Ok(false),
            other => Err(format!("the probe knows no kind {other}")),
        }
    }

    /// The bytes of the hexadecimal text `hex`, for the search of saved bytes (never of memory).
    pub(super) fn unhex(hex: &str) -> Vec<u8> {
        let (pairs, _) = hex.as_bytes().as_chunks::<2>();
        pairs
            .iter()
            .filter_map(|pair| {
                std::str::from_utf8(pair)
                    .ok()
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            })
            .collect()
    }

    /// The member `name` of `value`, or null.
    pub(super) fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
        value.get(name).unwrap_or(&Value::Null)
    }

    /// Searches the memory of this WebAssembly module for pieces of the key's private bytes,
    /// given in hexadecimal, without decoding them into memory (`leaks::find_hex`). The memory is
    /// read 1 MiB at a time, each copied out before it is searched. Memory that grows detaches the
    /// buffer a view was made of, so the buffer is read again for each piece, and the piece is
    /// copied into room made before the loop: nothing is allocated between making a view and
    /// copying from it.
    fn memory_search(hex_pieces: &[&str]) -> Result<(usize, Vec<String>), String> {
        const CHUNK: u32 = 1 << 20;
        /// One piece less one byte, so that no piece is cut in two.
        const OVERLAP: u32 = 15;
        let memory = wasm_bindgen::memory();
        let mut at = 0_u32;
        let mut found = Vec::new();
        let mut searched = 0_usize;
        let room = usize::try_from(CHUNK.saturating_add(OVERLAP)).unwrap_or(usize::MAX);
        let mut copied = vec![0_u8; room];
        loop {
            let buffer = Reflect::get(&memory, &JsValue::from_str("buffer"))
                .map_err(|thrown| format!("the module's memory: {}", name_of(&thrown)))?;
            let view = Uint8Array::new(&buffer);
            let length = view.length();
            if at >= length {
                break;
            }
            let end = at.saturating_add(CHUNK).saturating_add(OVERLAP).min(length);
            let size = usize::try_from(end.saturating_sub(at)).unwrap_or(usize::MAX);
            let Some(chunk) = copied.get_mut(..size) else {
                return Err(String::from(
                    "the module's memory: a piece larger than its room",
                ));
            };
            view.subarray(at, end).copy_to(chunk);
            searched = searched.saturating_add(chunk.len());
            for (index, piece) in hex_pieces.iter().enumerate() {
                if let Some(offset) = leaks::find_hex(chunk, piece) {
                    let offset = u64::try_from(offset).unwrap_or(u64::MAX);
                    found.push(format!(
                        "piece {index} at {}",
                        u64::from(at).saturating_add(offset)
                    ));
                }
            }
            at = at.saturating_add(CHUNK);
        }
        Ok((searched, found))
    }

    /// Adds a connection of the kind `argument` names, through the engine, with `fetch` as a
    /// stand-in of Google: `key` imports the test's service account key, which the signer holds
    /// for the session only, and the connection test fetches a token for it; `token` pastes the
    /// test's access token, which no request may carry anywhere but to the APIs as their bearer
    /// (CON-028). For a key, every WebCrypto call of the app's code is recorded (LOC-014), and
    /// the module's memory is searched for the key's private bytes after the import.
    #[wasm_bindgen]
    pub fn session_keep(argument: String) -> Promise {
        report(async move {
            let key = kind_of(&argument)?;
            let secrets = secrets().await?;
            IndexedDbStore::delete_named(DATABASE)
                .await
                .map_err(|error| format!("a store left before: {}", describe(&error)))?;
            let engine = engine()?;
            ready(&engine, true, "the first start").await?;
            let fetch = Fetch::install(Mode::Google, &secrets.token)?;
            let spy = if key { Some(Spy::install()?) } else { None };
            let (id, params) = if key {
                (
                    "connections.add_service_account",
                    json!({ "key": secrets.key_file, "environment": "development" }),
                )
            } else {
                (
                    "connections.add_access_token",
                    json!({
                        "token": secrets.token,
                        "project_id": PROJECT,
                        "environment": "development",
                    }),
                )
            };
            let added = run(&engine, id, &params, None).await;
            drop(params);
            let calls = spy.as_ref().map(Spy::judge);
            drop(spy);
            let added = added.map_err(|error| format!("{id}: {}", describe(&error)))?;
            let state = added
                .pointer("/connection/state/state")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{id} saved nothing: {}", field(&added, "not_saved")))?
                .to_owned();
            let lines = fetch.lines();
            let (to_apis, unauthorized, token_requests, inspected) = {
                let seen = fetch.seen.borrow();
                let apis: Vec<&Seen> = seen
                    .iter()
                    .filter(|seen| {
                        let host = host_of(&seen.url);
                        host.ends_with(".googleapis.com") && host != "oauth2.googleapis.com"
                    })
                    .collect();
                (
                    apis.len(),
                    apis.iter().filter(|seen| !seen.bearer).count(),
                    seen.iter()
                        .filter(|seen| host_of(&seen.url) == "oauth2.googleapis.com")
                        .count(),
                    seen.iter()
                        .filter(|seen| seen.url.contains("tokeninfo"))
                        .count(),
                )
            };
            if to_apis == 0 {
                return Err(format!("no request reached a Google API: {lines:?}"));
            }
            if unauthorized > 0 {
                return Err(format!(
                    "{unauthorized} requests to the APIs did not carry the token as their \
                     bearer: {lines:?}"
                ));
            }
            if key && token_requests == 0 {
                return Err(format!(
                    "the key's token was never asked of the token endpoint: {lines:?}"
                ));
            }
            if !key && (token_requests > 0 || inspected > 0) {
                return Err(format!(
                    "the pasted token was sent to be inspected: {lines:?}"
                ));
            }
            let tally = fetch.tally();
            drop(fetch);
            let mut said = vec![format!(
                "{id} saved the connection ({state}); the stand-in of Google answered [{tally}], \
                 every API request with the token as its bearer"
            )];
            if key {
                said.push(calls.unwrap_or_else(|| Err(String::from("no record of WebCrypto")))?);
                let pieces: Vec<&str> = leaks::hex_pieces(&secrets.der_hex, PIECE)
                    .into_iter()
                    .skip(20)
                    .step_by(6)
                    .take(8)
                    .collect();
                if pieces.len() < 8 {
                    return Err(String::from(
                        "the key's private bytes are too short to search",
                    ));
                }
                let (searched, found) = memory_search(&pieces)?;
                if !found.is_empty() {
                    return Err(format!(
                        "after the import the module's memory still holds the key's private \
                         bytes: {} of {} pieces found ({}) in {searched} bytes",
                        found.len(),
                        pieces.len(),
                        found.join(", ")
                    ));
                }
                said.push(format!(
                    "none of {} pieces of {PIECE} bytes of the key's private bytes is in the \
                     module's {searched} bytes of memory after the import",
                    pieces.len()
                ));
            } else {
                said.push(String::from(
                    "nothing was sent to the token endpoint or to token information",
                ));
            }
            Ok(said.join("; "))
        })
    }

    /// Every sequence of bytes in `value`, walked through arrays and objects: an `ArrayBuffer`
    /// or a view as its bytes, a string as UTF-8. A key object gives none: script cannot read
    /// its bytes, which the vault's own probes show.
    fn collect(value: &JsValue, out: &mut Vec<Vec<u8>>, depth: u32) {
        if depth > 16 || value.is_instance_of::<web_sys::CryptoKey>() {
            return;
        }
        if let Some(bytes) = bytes_of(value) {
            out.push(bytes);
        } else if let Some(text) = value.as_string() {
            out.push(text.into_bytes());
        } else if Array::is_array(value) {
            for item in Array::from(value).iter() {
                collect(&item, out, depth.saturating_add(1));
            }
        } else if value.is_object() {
            for item in Object::values(value.unchecked_ref::<Object>()).iter() {
                collect(&item, out, depth.saturating_add(1));
            }
        }
    }

    /// Reads every key and value of every object store of the app's database and searches them
    /// for each secret, in pieces.
    pub(super) async fn search_database(secrets: &[(String, Vec<u8>)]) -> Result<String, String> {
        let database = raw_open(DATABASE).await?;
        let list = database.object_store_names();
        let stores: Vec<String> = (0..list.length()).filter_map(|at| list.get(at)).collect();
        let mut keys_read = 0_usize;
        let mut values_read = 0_usize;
        let mut bytes_read = 0_usize;
        let mut outcome = Ok(());
        'stores: for store in &stores {
            let (keys, values) = match everything(&database, store).await {
                Ok(read) => read,
                Err(why) => {
                    outcome = Err(why);
                    break;
                }
            };
            for (kind, list) in [("key", &keys), ("value", &values)] {
                for (index, item) in list.iter().enumerate() {
                    if kind == "key" {
                        keys_read = keys_read.saturating_add(1);
                    } else {
                        values_read = values_read.saturating_add(1);
                    }
                    let mut found = Vec::new();
                    collect(&item, &mut found, 0);
                    for bytes in found {
                        bytes_read = bytes_read.saturating_add(bytes.len());
                        if let Some((secret, offset)) = leaks::first_piece(&bytes, secrets, PIECE) {
                            outcome = Err(format!(
                                "{store}: {kind} {index} holds a piece of {secret} at byte \
                                 {offset}"
                            ));
                            break 'stores;
                        }
                    }
                }
            }
        }
        database.close();
        outcome?;
        let names: Vec<&str> = secrets.iter().map(|(name, _)| name.as_str()).collect();
        Ok(format!(
            "{keys_read} keys and {values_read} values ({bytes_read} bytes) read in {} object \
             stores {stores:?}: none holds a piece of {PIECE} bytes of {}",
            stores.len(),
            names.join(", ")
        ))
    }

    /// The forms of the test's secrets that no saved data may hold: the token, in clear and in
    /// Base64, and with `key` the key's private bytes, its PEM text, its Base64 and the key file.
    pub(super) fn saved_forms(
        secrets: &Secrets,
        key: bool,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        let token = secrets.token.as_bytes();
        let mut forms = vec![
            (String::from("the token"), token.to_vec()),
            (
                String::from("the token in Base64"),
                leaks::base64(token).into_bytes(),
            ),
            (
                String::from("the token in URL-safe Base64"),
                leaks::base64_url(token).into_bytes(),
            ),
        ];
        if key {
            let der = unhex(&secrets.der_hex);
            let pem = serde_json::from_str::<Value>(&secrets.key_file)
                .ok()
                .and_then(|file| field(&file, "private_key").as_str().map(str::to_owned))
                .ok_or("the key file has no private_key")?;
            forms.extend([
                (
                    String::from("the key in URL-safe Base64"),
                    leaks::base64_url(&der).into_bytes(),
                ),
                (
                    String::from("the key in Base64"),
                    leaks::base64(&der).into_bytes(),
                ),
                (String::from("the key's private bytes"), der),
                (String::from("the key's PEM text"), pem.into_bytes()),
                (
                    String::from("the key file"),
                    secrets.key_file.clone().into_bytes(),
                ),
            ]);
        }
        Ok(forms)
    }

    /// After a reload: the connection that [`session_keep`] added is listed and asks for its
    /// credential again (`session_ended` for a key, `paste_token` for a pasted token); listing
    /// sends nothing; and no object store of the app's database holds a piece of the key's
    /// private bytes, its PEM text, its Base64, the key file, the token, or the token in Base64.
    #[wasm_bindgen]
    pub fn session_reloaded(argument: String) -> Promise {
        report(async move {
            let key = kind_of(&argument)?;
            let secrets = within("secrets", secrets()).await??;
            let fetch = Fetch::install(Mode::Offline, &secrets.token)?;
            // The store is opened step by step, each within its limit (`app::reopen`), so that a
            // wait after the reload names its step rather than leaving the page without a line.
            let mut reopened = reopen("after the reload").await?;
            let engine = reopened.engine.clone();
            let listed = reopened
                .within(
                    "list-connections",
                    run(&engine, "connections.list", &json!({}), None),
                )
                .await?
                .map_err(|error| {
                    reopened.failed(format!("connections.list: {}", describe(&error)))
                })?;
            drop(reopened);
            let connections = field(&listed, "connections")
                .as_array()
                .cloned()
                .unwrap_or_default();
            let [connection] = connections.as_slice() else {
                return Err(format!(
                    "after the reload {} connections are listed, not 1",
                    connections.len()
                ));
            };
            let wanted = if key { "session_ended" } else { "paste_token" };
            let state = field(connection, "state");
            if field(state, "state") != "credential_needed" || field(state, "reason") != wanted {
                return Err(format!(
                    "after the reload the connection's state is {state}, not \
                     credential_needed ({wanted})"
                ));
            }
            let sent = fetch.lines();
            drop(fetch);
            drop(engine);
            if !sent.is_empty() {
                return Err(format!("listing after the reload sent requests: {sent:?}"));
            }
            let searched = saved_forms(&secrets, key)?;
            let found = within("search-database", search_database(&searched))
                .await
                .and_then(|found| found);
            let _ = IndexedDbStore::delete_named(DATABASE).await;
            Ok(format!(
                "after the reload the connection is listed as credential_needed ({wanted}) and \
                 listing sent nothing; {}",
                found?
            ))
        })
    }

    /// Emulator discovery from the page, with `fetch` passing loopback requests to the browser
    /// and refusing any other: every address discovery asks is on loopback, and what the
    /// browser did with each is recorded, not judged (KC-306); an emulator on another host is
    /// refused before `fetch` is asked (CON-035).
    #[wasm_bindgen]
    pub fn app_emulators(_prefix: String) -> Promise {
        report(async move {
            IndexedDbStore::delete_named(DATABASE)
                .await
                .map_err(|error| format!("a store left before: {}", describe(&error)))?;
            let engine = engine()?;
            ready(&engine, true, "the first start").await?;
            let fetch = Fetch::install(Mode::Loopback, "")?;
            let found = run(&engine, "connections.discover_emulators", &json!({}), None)
                .await
                .map_err(|error| format!("connections.discover_emulators: {}", describe(&error)))?;
            // Each outcome is recorded when the browser settles the request; a short wait lets
            // the last of them in.
            pause(500).await;
            let asked = fetch.urls();
            let lines = fetch.lines();
            let spaces: BTreeSet<String> = fetch
                .seen
                .borrow()
                .iter()
                .map(|seen| seen.space.clone())
                .collect();
            if asked.is_empty() {
                return Err(format!("discovery asked nothing: {found}"));
            }
            let elsewhere: Vec<&String> = asked
                .iter()
                .filter(|url| !loopback(&host_of(url)))
                .collect();
            if !elsewhere.is_empty() {
                return Err(format!("discovery asked beyond loopback: {elsewhere:?}"));
            }
            // KC-303: every loopback request names its address space.
            if spaces.iter().any(|space| space != "loopback") {
                return Err(format!(
                    "a loopback request did not name its address space: {spaces:?}"
                ));
            }
            let mut refusals = Vec::new();
            for address in ["https://emulators.example.test:8443", "192.0.2.10:8080"] {
                let before = fetch.urls().len();
                let outcome = run(
                    &engine,
                    "connections.add_emulator",
                    &json!({ "project_id": PROJECT, "firestore": address }),
                    None,
                )
                .await;
                let after = fetch.urls();
                if after.len() != before {
                    return Err(format!(
                        "adding {address} asked fetch for {:?}",
                        after.get(before..).unwrap_or_default()
                    ));
                }
                match outcome {
                    Ok(_) => return Err(format!("{address} was added as an emulator")),
                    Err(error) => refusals.push(format!("{address} with {}", describe(&error))),
                }
            }
            drop(fetch);
            drop(engine);
            let _ = IndexedDbStore::delete_named(DATABASE).await;
            Ok(format!(
                "discovery (ran {}, hubs {}, probed {}) asked {} addresses, all on loopback \
                 with targetAddressSpace {spaces:?}; what the browser did, not judged (KC-306): \
                 {lines:?}; refused before fetch: {}",
                field(&found, "ran"),
                field(&found, "hubs"),
                field(&found, "probed"),
                asked.len(),
                refusals.join(" and ")
            ))
        })
    }

    /// Once loaded, without a network (every request rejected as a browser rejects one that
    /// finds no network): local data is still listed and changed, and a remote operation fails
    /// with the network named as its cause (PRD-017).
    #[wasm_bindgen]
    pub fn app_offline(_prefix: String) -> Promise {
        report(async move {
            IndexedDbStore::delete_named(DATABASE)
                .await
                .map_err(|error| format!("a store left before: {}", describe(&error)))?;
            let engine = engine()?;
            ready(&engine, true, "the first start").await?;
            let fetch = Fetch::install(Mode::Offline, "")?;
            set_theme(&engine, "dark")
                .await
                .map_err(|error| format!("settings.set: {}", describe(&error)))?;
            if theme(&engine).await? != json!("dark") {
                return Err(String::from("the theme set without a network was not kept"));
            }
            let added = run(
                &engine,
                "connections.add_access_token",
                &json!({
                    "token": "probe-offline-token",
                    "project_id": PROJECT,
                    "environment": "development",
                }),
                None,
            )
            .await
            .map_err(|error| format!("connections.add_access_token: {}", describe(&error)))?;
            let id = added
                .pointer("/connection/id")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    format!(
                        "the connection was not saved: {}",
                        field(&added, "not_saved")
                    )
                })?
                .to_owned();
            run(
                &engine,
                "connections.update",
                &json!({ "connection": id, "name": "Renamed without a network" }),
                None,
            )
            .await
            .map_err(|error| format!("connections.update: {}", describe(&error)))?;
            let listed = run(&engine, "connections.list", &json!({}), None)
                .await
                .map_err(|error| format!("connections.list: {}", describe(&error)))?;
            let names: Vec<String> = field(&listed, "connections")
                .as_array()
                .map(|all| {
                    all.iter()
                        .filter_map(|one| one["name"].as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            if names != ["Renamed without a network"] {
                return Err(format!("listed without a network: {names:?}"));
            }
            let tested = run(
                &engine,
                "connections.test",
                &json!({ "connection": id }),
                None,
            )
            .await
            .map_err(|error| format!("connections.test: {}", describe(&error)))?;
            let services = tested
                .pointer("/test/services")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let causes: Vec<String> = services
                .iter()
                .map(|service| {
                    format!(
                        "{}: {} {} {}",
                        field(service, "service").as_str().unwrap_or("?"),
                        field(service, "outcome").as_str().unwrap_or("?"),
                        field(service, "category").as_str().unwrap_or("-"),
                        field(service, "code").as_str().unwrap_or("-")
                    )
                })
                .collect();
            let unnamed = services
                .iter()
                .filter(|service| {
                    field(service, "outcome") != "failed" || field(service, "category") != "network"
                })
                .count();
            if services.is_empty() || unnamed > 0 {
                return Err(format!(
                    "connections.test without a network did not name the network for every \
                     service: {causes:?}"
                ));
            }
            let refused = fetch.urls().len();
            drop(fetch);
            drop(engine);
            let _ = IndexedDbStore::delete_named(DATABASE).await;
            Ok(format!(
                "with every request refused ({refused} were asked): the theme was changed and \
                 read back; a pasted-token connection was added, renamed and listed; \
                 connections.test named the cause for each service: {causes:?}"
            ))
        })
    }
}

#[cfg(target_arch = "wasm32")]
mod leaving {
    //! A page left with a write in flight, for `crates/testkit/tests/web/leaving.rs` (LOC-069).
    //!
    //! Each pair runs in two documents of the probe's page: the first starts a strict write on
    //! `records` that never commits by itself (each put's success handler places the next) and
    //! answers once the document has loaded and painted, so that the browser may keep it in its
    //! back/forward cache (KC-439, KC-440); the test then navigates to the second, which writes to
    //! the same database under a limit.
    //!
    //! - `leave_in_flight` and `after_leave`: the write is started through the adapters, so the
    //!   page's record knows it and its `pagehide` listener aborts it; the second document's write
    //!   must finish.
    //! - `leave_in_flight_unrecorded` and `after_leave_unrecorded`: the write is the page's own,
    //!   made with IndexedDB directly, which no listener ends; what the second document's write
    //!   did is recorded, not judged, and when it waits, whether an upgrade to a higher version
    //!   frees it (KC-451).

    use std::any::Any;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::Duration;

    use firecraft_platform_web::indexeddb::{RECORDS, SCHEMA_VERSION, STORE_OBJECT_STORES};
    use firecraft_platform_web::kv::keep_writing;
    use firecraft_platform_web::{BrowserClock, IndexedDbStore};
    use firecraft_ports::{Clock, KvStore, Table, WriteBatch};
    use js_sys::futures::JsFuture;
    use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::prelude::wasm_bindgen;
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::{IdbDatabase, IdbObjectStore, IdbTransaction};

    use super::app::{describe, report};
    use super::vault::{done, name_of};

    /// How long each step of the second document may take, in seconds.
    const LIMIT: u64 = 10;
    /// How long the database's deletion at the end may take, in seconds: it never fails a line.
    const CLEANUP_LIMIT: u64 = 5;
    /// How long the first document keeps placing puts while it runs, in milliseconds: long past
    /// the test's two documents, and bounded, so that a page shown again stops by itself.
    const KEEP_FOR_MS: f64 = 60_000.0;
    /// How many puts must have succeeded before the first document answers: its transaction
    /// has then started and is in flight.
    const IN_FLIGHT: u32 = 3;
    /// Text that makes the first document visually non-empty, which WebKit requires of a page it
    /// caches (KC-439).
    const TEXT: &str = "This page of the browser probe keeps a write in flight in the browser's \
                        database, so that the test can leave it and see whether the next page of \
                        the origin waits behind it. It shows this text so that the browser counts \
                        it as a page with content, which it may keep when the page is left.";

    thread_local! {
        /// What the first document keeps alive for its life: the store, the connection, the
        /// write in flight and its handler.
        static KEPT: RefCell<Vec<Box<dyn Any>>> = RefCell::new(Vec::new());
    }

    fn keep(value: impl Any) {
        KEPT.with(|kept| kept.borrow_mut().push(Box::new(value)));
    }

    fn since(start: f64) -> String {
        format!("{:.0} ms", js_sys::Date::now() - start)
    }

    /// `work`, or `None` when it takes longer than `seconds`; it is then dropped where it waited.
    async fn limited<T>(seconds: u64, work: impl Future<Output = T>) -> Option<T> {
        use std::task::Poll;
        let mut work = std::pin::pin!(work);
        let mut timer = std::pin::pin!(Clock::sleep(&BrowserClock, Duration::from_secs(seconds)));
        std::future::poll_fn(|context| {
            if let Poll::Ready(value) = work.as_mut().poll(context) {
                return Poll::Ready(Some(value));
            }
            if timer.as_mut().poll(context).is_ready() {
                return Poll::Ready(None);
            }
            Poll::Pending
        })
        .await
    }

    /// How the document was loaded: `performance.getEntriesByType("navigation")[0].type`.
    fn navigation() -> String {
        web_sys::window()
            .and_then(|window| window.performance())
            .map(|performance| performance.get_entries_by_type("navigation").get(0))
            .and_then(|entry| Reflect::get(&entry, &JsValue::from_str("type")).ok())
            .and_then(|kind| kind.as_string())
            .unwrap_or_else(|| String::from("unknown"))
    }

    /// Shows text, waits for the document's `load` and for two frames, and says what it saw:
    /// a page left before its `load`, or still visually empty, is not cached but destroyed
    /// (KC-439, KC-440), and then the pair shows nothing about the cache.
    async fn shown() -> Result<String, String> {
        let window = web_sys::window().ok_or("no window")?;
        let document = window.document().ok_or("no document")?;
        let paragraph = document
            .create_element("p")
            .map_err(|thrown| name_of(&thrown))?;
        paragraph.set_text_content(Some(TEXT));
        document
            .body()
            .ok_or("the page has no body")?
            .append_child(&paragraph)
            .map_err(|thrown| name_of(&thrown))?;
        let load = if document.ready_state() == "complete" {
            String::from("loaded before")
        } else {
            let loaded = Promise::new(&mut |resolve, _| {
                let _ = window.add_event_listener_with_callback("load", &resolve);
            });
            match limited(LIMIT, JsFuture::from(loaded)).await {
                Some(_) => String::from("waited for load"),
                None => format!("no load within {LIMIT} s"),
            }
        };
        let mut frames = 0_u32;
        for _ in 0..2 {
            let frame = Promise::new(&mut |resolve, _| {
                let _ = window.request_animation_frame(&resolve);
            });
            if limited(CLEANUP_LIMIT, JsFuture::from(frame))
                .await
                .is_none()
            {
                break;
            }
            frames = frames.saturating_add(1);
        }
        Ok(format!(
            "readyState {}, {load}, {frames} frames painted, navigation {}",
            document.ready_state(),
            navigation()
        ))
    }

    /// Waits until `count` reaches [`IN_FLIGHT`], within [`LIMIT`].
    async fn in_flight(count: impl Fn() -> u32) -> Result<u32, String> {
        let waited = limited(LIMIT, async {
            while count() < IN_FLIGHT {
                Clock::sleep(&BrowserClock, Duration::from_millis(20)).await;
            }
        })
        .await;
        match waited {
            Some(()) => Ok(count()),
            None => Err(format!(
                "the write made {} puts, not {IN_FLIGHT}, within {LIMIT} s",
                count()
            )),
        }
    }

    /// Deletes the database `name` within [`CLEANUP_LIMIT`]; a kept page may still hold it, so
    /// this says what happened and never fails.
    async fn cleanup(name: &str) -> String {
        let start = js_sys::Date::now();
        match limited(CLEANUP_LIMIT, IndexedDbStore::delete_named(name)).await {
            Some(Ok(())) => format!("deleted in {}", since(start)),
            Some(Err(error)) => format!("the deletion failed: {}", describe(&error)),
            None => format!("the deletion did not finish within {CLEANUP_LIMIT} s"),
        }
    }

    /// One strict write on `records` through the adapters.
    fn one_write(
        store: &IndexedDbStore,
    ) -> impl Future<Output = Result<(), firecraft_model::Error>> {
        store.write(WriteBatch::new().put(Table::new(RECORDS), b"after-leave".to_vec(), vec![1]))
    }

    /// The database of the pair through the adapters.
    fn recorded_name(prefix: &str) -> String {
        format!("{prefix}-left")
    }

    /// The database of the pair the record does not know.
    fn unrecorded_name(prefix: &str) -> String {
        format!("{prefix}-unrecorded")
    }

    /// The first document of the pair through the adapters: a strict write on `records` kept in
    /// flight by `firecraft_platform_web::kv::keep_writing`, which the page's record knows.
    #[wasm_bindgen]
    pub fn leave_in_flight(prefix: String) -> Promise {
        report(async move {
            let name = recorded_name(&prefix);
            let _ = limited(CLEANUP_LIMIT, IndexedDbStore::delete_named(&name)).await;
            let store = match limited(LIMIT, IndexedDbStore::open_named(&name)).await {
                Some(Ok(store)) => store,
                Some(Err(error)) => {
                    return Err(format!("{name} could not be opened: {}", describe(&error)));
                }
                None => return Err(format!("opening {name} did not finish within {LIMIT} s")),
            };
            let shown = shown().await?;
            let writing = keep_writing(&store, js_sys::Date::now() + KEEP_FOR_MS)
                .map_err(|error| format!("the write did not start: {}", describe(&error)))?;
            let puts = in_flight(|| writing.done()).await?;
            keep(store);
            keep(writing);
            Ok(format!(
                "a strict write on {RECORDS} of {name} is in flight through the adapters \
                 ({puts} puts so far; {shown})"
            ))
        })
    }

    /// The second document of the pair through the adapters: the same database, one strict
    /// write on `records` within [`LIMIT`] seconds, which must finish.
    #[wasm_bindgen]
    pub fn after_leave(prefix: String) -> Promise {
        report(async move {
            let name = recorded_name(&prefix);
            let start = js_sys::Date::now();
            let store = match limited(LIMIT, IndexedDbStore::open_named(&name)).await {
                Some(Ok(store)) => store,
                Some(Err(error)) => {
                    return Err(format!("{name} could not be opened: {}", describe(&error)));
                }
                None => return Err(format!("opening {name} did not finish within {LIMIT} s")),
            };
            let opened = since(start);
            let start = js_sys::Date::now();
            let written = limited(LIMIT, one_write(&store)).await;
            let took = since(start);
            store.close();
            let removed = cleanup(&name).await;
            match written {
                Some(Ok(())) => Ok(format!(
                    "a strict write on {RECORDS} of {name} finished in {took} after the page that \
                     had one in flight there was left (opened in {opened}; {removed})"
                )),
                Some(Err(error)) => Err(format!(
                    "the strict write on {RECORDS} of {name} failed: {} (opened in {opened}; \
                     {removed})",
                    describe(&error)
                )),
                None => Err(format!(
                    "the strict write on {RECORDS} of {name} did not finish within {LIMIT} s \
                     after the page that had one in flight there was left (opened in {opened}; \
                     {removed})"
                )),
            }
        })
    }

    /// Opens `name` at [`SCHEMA_VERSION`] with IndexedDB directly, making the object stores the
    /// adapters expect, so that the second document can open it through them.
    async fn raw_create(name: &str) -> Result<IdbDatabase, String> {
        let factory = web_sys::window()
            .ok_or("no window")?
            .indexed_db()
            .map_err(|thrown| name_of(&thrown))?
            .ok_or("no IndexedDB")?;
        let request = factory
            .open_with_u32(name, SCHEMA_VERSION)
            .map_err(|thrown| name_of(&thrown))?;
        let upgrading = request.clone();
        let upgrade = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
            if let Ok(result) = upgrading.result() {
                let database: IdbDatabase = result.unchecked_into();
                for store in STORE_OBJECT_STORES {
                    let _ = database.create_object_store(store);
                }
            }
        });
        request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
        let outcome = done(&request).await;
        request.set_onupgradeneeded(None);
        drop(upgrade);
        outcome?
            .dyn_into::<IdbDatabase>()
            .map_err(|_| format!("open {name}: not a database"))
    }

    /// A strict `readwrite` transaction on `records`, started with IndexedDB directly.
    fn raw_write(database: &IdbDatabase) -> Result<(IdbTransaction, IdbObjectStore), String> {
        let options = Object::new();
        Reflect::set(&options, &"durability".into(), &"strict".into())
            .map_err(|thrown| name_of(&thrown))?;
        let open: Function = Reflect::get(database, &"transaction".into())
            .map_err(|thrown| name_of(&thrown))?
            .dyn_into()
            .map_err(|_| String::from("no transaction method"))?;
        let transaction: IdbTransaction = open
            .call3(
                database,
                &Array::of1(&JsValue::from_str(RECORDS)),
                &"readwrite".into(),
                &options,
            )
            .map_err(|thrown| name_of(&thrown))?
            .dyn_into()
            .map_err(|_| String::from("not a transaction"))?;
        let records = transaction
            .object_store(RECORDS)
            .map_err(|thrown| name_of(&thrown))?;
        Ok((transaction, records))
    }

    /// The count of puts that succeeded, and the success handler to keep alive.
    type Placing = (Rc<Cell<u32>>, Closure<dyn FnMut(JsValue)>);

    /// Places puts on `records` one after another, each from the last one's success handler,
    /// until `until` has passed.
    fn keep_placing(records: &IdbObjectStore, until: f64) -> Result<Placing, String> {
        let count = Rc::new(Cell::new(0_u32));
        let next: Rc<RefCell<Option<Function>>> = Rc::new(RefCell::new(None));
        let counting = Rc::clone(&count);
        let placing = Rc::clone(&next);
        let writing = records.clone();
        let handler = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
            counting.set(counting.get().saturating_add(1));
            if js_sys::Date::now() < until
                && let Ok(request) = writing.put_with_key(
                    &Uint8Array::new_from_slice(&counting.get().to_be_bytes()),
                    &JsValue::from_str("probe/leaving"),
                )
            {
                request.set_onsuccess(placing.borrow().as_ref());
            }
        });
        next.replace(Some(handler.as_ref().unchecked_ref::<Function>().clone()));
        let first = records
            .put_with_key(
                &Uint8Array::new_from_slice(&[0]),
                &JsValue::from_str("probe/leaving"),
            )
            .map_err(|thrown| name_of(&thrown))?;
        first.set_onsuccess(Some(handler.as_ref().unchecked_ref()));
        Ok((count, handler))
    }

    /// The first document of the pair the record does not know: the same write, made with
    /// IndexedDB directly, so that no listener ends it. The probe's page keeps what its
    /// `pagehide` saw in `window.fcPageHide`, which the test reads after going back. Shown again
    /// by going back and loaded anew, it starts nothing.
    #[wasm_bindgen]
    pub fn leave_in_flight_unrecorded(prefix: String) -> Promise {
        report(async move {
            if navigation() == "back_forward" {
                return Ok(String::from(
                    "shown again by going back and loaded anew: nothing was started",
                ));
            }
            let name = unrecorded_name(&prefix);
            let _ = limited(CLEANUP_LIMIT, IndexedDbStore::delete_named(&name)).await;
            let database = match limited(LIMIT, raw_create(&name)).await {
                Some(Ok(database)) => database,
                Some(Err(why)) => return Err(format!("{name} could not be opened: {why}")),
                None => return Err(format!("opening {name} did not finish within {LIMIT} s")),
            };
            let shown = shown().await?;
            let (_transaction, records) = raw_write(&database)?;
            let (count, handler) = keep_placing(&records, js_sys::Date::now() + KEEP_FOR_MS)?;
            let puts = in_flight(|| count.get()).await?;
            keep(database);
            keep(handler);
            Ok(format!(
                "a strict write on {RECORDS} of {name} is in flight, made with IndexedDB \
                 directly and unknown to the page's record ({puts} puts so far; {shown})"
            ))
        })
    }

    /// Opens `name` at `version` with IndexedDB directly, an upgrade that changes nothing;
    /// `blocked` is set if the browser fires `blocked`.
    async fn raw_upgrade(
        name: &str,
        version: u32,
        blocked: &Rc<Cell<bool>>,
    ) -> Result<IdbDatabase, String> {
        let factory = web_sys::window()
            .ok_or("no window")?
            .indexed_db()
            .map_err(|thrown| name_of(&thrown))?
            .ok_or("no IndexedDB")?;
        let request = factory
            .open_with_u32(name, version)
            .map_err(|thrown| name_of(&thrown))?;
        let flag = Rc::clone(blocked);
        let on_blocked = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| flag.set(true));
        request.set_onblocked(Some(on_blocked.as_ref().unchecked_ref()));
        let outcome = done(&request).await;
        request.set_onblocked(None);
        drop(on_blocked);
        outcome?
            .dyn_into::<IdbDatabase>()
            .map_err(|_| format!("open {name}: not a database"))
    }

    /// One strict write on `records` with IndexedDB directly, awaited until it commits.
    async fn raw_write_once(database: &IdbDatabase) -> Result<(), String> {
        let (transaction, records) = raw_write(database)?;
        let ended = Promise::new(&mut |resolve, reject| {
            transaction.set_oncomplete(Some(&resolve));
            transaction.set_onabort(Some(&reject));
        });
        records
            .put_with_key(
                &Uint8Array::new_from_slice(&[2]),
                &JsValue::from_str("after-leave"),
            )
            .map_err(|thrown| name_of(&thrown))?;
        let outcome = JsFuture::from(ended).await;
        transaction.set_oncomplete(None);
        transaction.set_onabort(None);
        outcome.map(|_| ()).map_err(|_| {
            transaction
                .error()
                .map_or_else(|| String::from("aborted without an error"), |e| e.name())
        })
    }

    fn yes_no(flag: &Cell<bool>) -> &'static str {
        if flag.get() { "yes" } else { "no" }
    }

    /// The second document of the pair the record does not know: one strict write through the
    /// adapters within [`LIMIT`] seconds, recorded, not judged. When it did not finish, an
    /// upgrade to the version after [`SCHEMA_VERSION`] within the same limit, and the write
    /// again on the upgraded connection (KC-451). The database is then deleted, within
    /// [`CLEANUP_LIMIT`].
    #[wasm_bindgen]
    pub fn after_leave_unrecorded(prefix: String) -> Promise {
        report(async move {
            let name = unrecorded_name(&prefix);
            let mut seen: Vec<String> = Vec::new();
            let start = js_sys::Date::now();
            let store = match limited(LIMIT, IndexedDbStore::open_named(&name)).await {
                Some(Ok(store)) => {
                    seen.push(format!("opened through the adapters in {}", since(start)));
                    Some(store)
                }
                Some(Err(error)) => {
                    seen.push(format!(
                        "the opening through the adapters failed: {}",
                        describe(&error)
                    ));
                    None
                }
                None => {
                    seen.push(format!(
                        "the opening through the adapters did not finish within {LIMIT} s"
                    ));
                    None
                }
            };
            let mut finished = false;
            if let Some(store) = &store {
                let start = js_sys::Date::now();
                match limited(LIMIT, one_write(store)).await {
                    Some(Ok(())) => {
                        finished = true;
                        seen.push(format!(
                            "the strict write on {RECORDS} finished in {}",
                            since(start)
                        ));
                    }
                    Some(Err(error)) => seen.push(format!(
                        "the strict write on {RECORDS} failed: {}",
                        describe(&error)
                    )),
                    None => seen.push(format!(
                        "the strict write on {RECORDS} did not finish within {LIMIT} s"
                    )),
                }
            }
            if let Some(store) = store {
                store.close();
            }
            if !finished {
                let version = SCHEMA_VERSION.saturating_add(1);
                let blocked = Rc::new(Cell::new(false));
                let start = js_sys::Date::now();
                match limited(LIMIT, raw_upgrade(&name, version, &blocked)).await {
                    Some(Ok(database)) => {
                        seen.push(format!(
                            "an upgrade to version {version} opened in {} (blocked event: {})",
                            since(start),
                            yes_no(&blocked)
                        ));
                        let start = js_sys::Date::now();
                        match limited(LIMIT, raw_write_once(&database)).await {
                            Some(Ok(())) => seen.push(format!(
                                "the strict write again finished in {}",
                                since(start)
                            )),
                            Some(Err(why)) => {
                                seen.push(format!("the strict write again failed: {why}"));
                            }
                            None => seen.push(format!(
                                "the strict write again did not finish within {LIMIT} s"
                            )),
                        }
                        database.close();
                    }
                    Some(Err(why)) => seen.push(format!(
                        "an upgrade to version {version} failed: {why} (blocked event: {})",
                        yes_no(&blocked)
                    )),
                    None => seen.push(format!(
                        "an upgrade to version {version} did not finish within {LIMIT} s \
                         (blocked event: {})",
                        yes_no(&blocked)
                    )),
                }
            }
            seen.push(cleanup(&name).await);
            Ok(format!(
                "what the browser did, not judged (KC-447, KC-448, KC-451): {}",
                seen.join("; ")
            ))
        })
    }

    /// The probe's page loads again when it is shown again out of the back/forward cache, as
    /// the app's does (LOC-069); the page calls this unless its address asks it not to, for
    /// the pair whose first document must stay as it was left.
    #[wasm_bindgen]
    pub fn reload_when_shown_again() {
        firecraft_platform_web::leaving::web::reload_when_shown_again();
    }
}

/// The probe runs only in a browser; elsewhere there is nothing to start.
fn main() {}
