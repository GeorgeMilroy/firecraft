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
//!   durability the adapter's write transactions report (KC-335).

#[cfg(target_arch = "wasm32")]
mod probe {
    use std::sync::Arc;

    use firecraft_model::Error;
    use firecraft_platform_web::indexeddb::{KEYS, RECORDS, backup_name};
    use firecraft_platform_web::kv::{object_store_names, write_durability};
    use firecraft_platform_web::{
        BlobSource, BrowserClock, BrowserRandom, BrowserSpawner, DownloadSink, IndexedDbStore,
        WebInstanceLock,
    };
    use firecraft_ports::fakes::FakeKeyProtector;
    use firecraft_ports::{
        BoxFuture, FileSink, FileSource, KeyProtector, KeyRange, KvStore, Random, Spawner, Table,
        WriteBatch,
    };
    use firecraft_store::{Family, FamilySpec, Fencing, Found, Lookup, Ports, RecordKey, Store};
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
                if stores != [KEYS, RECORDS] {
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
                kv.make_backup().await.map_err(|error| describe(&error))?;
                if !kv.has_backup().await.map_err(|error| describe(&error))? {
                    return Err(String::from("no copy after make_backup"));
                }
                let original = kv
                    .scan(table, KeyRange::all(), 1_000)
                    .await
                    .map_err(|error| describe(&error))?;
                let copy = IndexedDbStore::open_named(&backup_name(&name))
                    .await
                    .map_err(|error| describe(&error))?;
                let copied = copy
                    .scan(table, KeyRange::all(), 1_000)
                    .await
                    .map_err(|error| describe(&error))?;
                drop(copy);
                if copied != original || copied.len() != 600 {
                    return Err(format!(
                        "the copy holds {} records, the store {}",
                        copied.len(),
                        original.len()
                    ));
                }
                kv.remove_backup().await.map_err(|error| describe(&error))?;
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
            if whole { Ok(line) } else { Err(line) }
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
}

/// The probe runs only in a browser; elsewhere there is nothing to start.
fn main() {}
