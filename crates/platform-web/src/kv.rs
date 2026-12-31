//! The `KvStore` port on IndexedDB (ADR-0006). Compiled for `wasm32` only; the layout it follows
//! is plain data in [`crate::indexeddb`], tested on desktop.
//!
//! **How a transaction stays inside what IndexedDB allows (KC-089, ARC-024).** A transaction
//! ends as soon as control returns to the event loop with none of its requests pending, so
//! nothing is awaited inside one but its own requests:
//!
//! - every value and key of a batch is made into a JavaScript value before the transaction
//!   opens;
//! - a batch without a precondition places all its requests at once, right after the
//!   transaction opens, and the adapter then awaits only its end;
//! - a batch with a precondition places one read; the read's own success handler, which the
//!   browser calls while the transaction is active, compares the bytes and either places every
//!   change or aborts the transaction. No Rust future runs in between, so the placement does not
//!   depend on whether an engine still admits requests from a promise's continuation (the open
//!   point of KC-089, which the browser tests record);
//! - a scan places its two reads (the keys and the values of the same range) at once, in one
//!   read-only transaction, so both see the same records.
//!
//! Write transactions ask for durability `strict` (LOC-030, KC-335), passed as the option object
//! of `IDBDatabase.transaction`: a browser that does not know the option ignores it and commits
//! with its default, which the browser tests record.
//!
//! **The copy before a migration** (LOC-022) lives in object stores of the store's own database
//! ([`crate::indexeddb::COPY_OBJECT_STORES`]): `records` and `keys` are copied page by page and
//! a mark is written last, so that a copy cut short is never taken for a whole one; the next
//! `make_backup` clears it and starts again. Every transaction that writes the copy (clearing it,
//! each page, the mark, its removal) is a `readwrite` transaction that also reads the condition
//! the store passes, the epoch record, and places its requests only when it holds, from the
//! read's own success handler, as a batch with a precondition does. A tab that lost the store can
//! therefore neither remove the copy of the tab that holds it nor clear or refill it (ARC-045). A
//! call without a condition is refused (`kv.backup.unfenced`).
//!
//! **A database of version 1** is upgraded in place when opened: the object stores of the copy
//! are added, and nothing else changes. Where version 1 left a copy in its second database
//! `<name>-premigration`, that copy counts as the store's copy: `make_backup` adopts a whole one
//! into the new object stores, and `make_backup` and `remove_backup` delete the second database
//! once the condition holds, never before. A `deleteDatabase` joins no transaction, so for that
//! old database alone the condition is checked in a transaction just before the deletion; the
//! deletion waits while another tab still reads it.
//!
//! **Records, keys and the copy at once** (ARC-024, SEC-130, LOC-073) are written by
//! [`WholeStoreWrite::write_whole`]: one transaction over every object store of the database, whose
//! requests are all placed from the success handler of the read of the epoch record, which is all
//! it reads. A key object, which no byte stands for, is taken from the keys the key protector
//! holds out to it ([`HeldKeys`]). A `deleteDatabase` joins no transaction, so the second database
//! of version 1, where one still exists when the copy is to go, is deleted just before.
//!
//! **Another tab.** When another tab deletes or upgrades the database, the browser asks this
//! connection to close (`versionchange`); it closes, and every later call fails with
//! `store.closed`.
//!
//! **The browser itself.** When the browser closes the database, as when the user clears the
//! site's data or it evicts them, the connection gets a `close` event, which closing it here never
//! causes. From then on every call fails with `store.closed` too, and [`KvStore::is_closed`] says
//! so for both, so that the engine asks the user to load the page again (LOC-069).
//!
//! **The page left (LOC-069).** Every connection opened here, and every transaction started here
//! (by [`read_transaction`] and [`write_transaction`], and the upgrade of an opening), is
//! recorded by [`crate::leaving`] until it is closed or has ended, and every connection is closed
//! through it. When the page is left, its `pagehide` listener aborts those transactions and
//! closes those connections; from then on every call here fails with `store.closed` before it
//! reaches the browser.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use firecraft_model::Error;
use firecraft_ports::keys::no_such_key;
use firecraft_ports::kv::{backup_unfenced, precondition_failed};
use firecraft_ports::{
    BoxFuture, CopyChange, KeyChange, KeyRange, KvEntry, KvStore, Precondition, Table, WholeBatch,
    WholeStoreWrite, WriteBatch, WriteOp,
};
use js_sys::futures::JsFuture;
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    DomException, IdbDatabase, IdbFactory, IdbKeyRange, IdbObjectStore, IdbOpenDbRequest,
    IdbRequest, IdbTransaction,
};

use crate::indexeddb::{
    CLOSED, COMPLETE, COPIED, COPY_KEYS, COPY_OBJECT_STORES, COPY_PAGE, COPY_RECORDS, COPY_STATE,
    DATABASE, IdbBound, IdbKey, IdbRange, KEYS, LEGACY_COPIED, LEGACY_STATE, RECORDS,
    SCHEMA_VERSION, STORE_OBJECT_STORES, bytes_of, closed, damaged, engine_failed, error_for,
    key_of, legacy_copy_name, range_of, request_count, request_ended, stores_to_create,
    unavailable,
};
use crate::leaving::web as leaving;

/// The browser's IndexedDB factory; `store.closed` once the page was left (LOC-069).
pub(crate) fn factory() -> Result<IdbFactory, Error> {
    leaving::check()?;
    web_sys::window()
        .ok_or_else(unavailable)?
        .indexed_db()
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)
}

/// The name of the `DOMException` a failed request or transaction holds, if any.
pub(crate) fn exception_name(exception: Option<DomException>) -> Option<String> {
    exception.map(|exception| exception.name())
}

/// The error of a call that threw: its name, when it threw a `DOMException`.
pub(crate) fn thrown(value: &JsValue, writing: bool) -> Error {
    let name = value.dyn_ref::<DomException>().map(DomException::name);
    error_for(name.as_deref(), writing)
}

/// Completes with the request's result once it succeeds, or with its error.
///
/// A request that has already ended when this is called (its `readyState` is `done`) fires no
/// event again, so its outcome is read at once: a handler set after its event would wait for
/// ever. A scan awaits its second request after its first, and nothing in a browser's order of
/// events promises that the second has not ended by then ([`request_ended`]).
///
/// # Errors
///
/// The error the request failed with, as [`error_for`] names it.
pub async fn finished(request: &IdbRequest, writing: bool) -> Result<JsValue, Error> {
    let state = Reflect::get(request, &"readyState".into())
        .ok()
        .and_then(|value| value.as_string());
    if !request_ended(state.as_deref()) {
        let promise = Promise::new(&mut |resolve, reject| {
            request.set_onsuccess(Some(&resolve));
            request.set_onerror(Some(&reject));
        });
        let outcome = JsFuture::from(promise).await;
        request.set_onsuccess(None);
        request.set_onerror(None);
        if outcome.is_err() {
            let name = exception_name(request.error().ok().flatten());
            return Err(error_for(name.as_deref(), writing));
        }
    }
    match request.error() {
        Ok(Some(exception)) => Err(error_for(Some(&exception.name()), writing)),
        Ok(None) => request.result().map_err(|value| thrown(&value, writing)),
        Err(value) => Err(thrown(&value, writing)),
    }
}

/// A promise that resolves when `transaction` commits and rejects when it aborts. Made before
/// any request is placed, so that no end is missed.
pub(crate) fn settled(transaction: &IdbTransaction) -> Promise {
    Promise::new(&mut |resolve, reject| {
        transaction.set_oncomplete(Some(&resolve));
        transaction.set_onabort(Some(&reject));
    })
}

/// Waits for `ended` (from [`settled`]) and says how `transaction` ended.
pub(crate) async fn end_of(transaction: &IdbTransaction, ended: Promise) -> Result<(), Error> {
    let outcome = JsFuture::from(ended).await;
    transaction.set_oncomplete(None);
    transaction.set_onabort(None);
    outcome.map(|_| ()).map_err(|_| {
        let name = exception_name(transaction.error());
        error_for(name.as_deref(), true)
    })
}

/// A read-only transaction over `store` of `database`, recorded until it ends (LOC-069).
pub(crate) fn read_transaction(
    database: &IdbDatabase,
    store: &str,
) -> Result<(IdbTransaction, IdbObjectStore), Error> {
    leaving::check()?;
    let transaction = database
        .transaction_with_str(store)
        .map_err(|value| thrown(&value, false))?;
    leaving::transaction(&transaction)?;
    let object_store = transaction
        .object_store(store)
        .map_err(|value| thrown(&value, false))?;
    Ok((transaction, object_store))
}

/// A `readwrite` transaction over `stores` with durability `strict` (KC-335), recorded until it
/// ends (LOC-069). The option object is passed through `Reflect` because the bindings offer it
/// only as an unstable interface.
pub(crate) fn write_transaction(
    database: &IdbDatabase,
    stores: &[&str],
) -> Result<IdbTransaction, Error> {
    leaving::check()?;
    let names = Array::new();
    for store in stores {
        names.push(&JsValue::from_str(store));
    }
    let options = Object::new();
    Reflect::set(&options, &"durability".into(), &"strict".into()).map_err(|_| engine_failed())?;
    let open: Function = Reflect::get(database, &"transaction".into())
        .map_err(|_| engine_failed())?
        .dyn_into()
        .map_err(|_| engine_failed())?;
    let transaction = open
        .call3(database, &names, &"readwrite".into(), &options)
        .map_err(|value| thrown(&value, true))?
        .dyn_into::<IdbTransaction>()
        .map_err(|_| engine_failed())?;
    leaving::transaction(&transaction)?;
    Ok(transaction)
}

/// The JavaScript form of `key`.
fn js_key(key: &IdbKey) -> JsValue {
    match key {
        IdbKey::Text(text) => JsValue::from_str(text),
        IdbKey::Pair(table, text) => {
            Array::of2(&JsValue::from_str(table), &JsValue::from_str(text)).into()
        }
        IdbKey::TableStart(table) => Array::of1(&JsValue::from_str(table)).into(),
        IdbKey::TableEnd(table) => Array::of2(&JsValue::from_str(table), &Array::new()).into(),
        IdbKey::FirstArray => Array::new().into(),
    }
}

/// The `IDBKeyRange` of `range`, or `undefined` for every key.
fn js_range(range: &IdbRange) -> Result<JsValue, Error> {
    let end = |bound: &IdbBound| match bound {
        IdbBound::Unbounded => None,
        IdbBound::Included(key) => Some((js_key(key), false)),
        IdbBound::Excluded(key) => Some((js_key(key), true)),
    };
    let made = match (end(&range.lower), end(&range.upper)) {
        (None, None) => return Ok(JsValue::UNDEFINED),
        (Some((lower, open)), None) => IdbKeyRange::lower_bound_with_open(&lower, open),
        (None, Some((upper, open))) => IdbKeyRange::upper_bound_with_open(&upper, open),
        (Some((lower, lower_open)), Some((upper, upper_open))) => {
            IdbKeyRange::bound_with_lower_open_and_upper_open(
                &lower, &upper, lower_open, upper_open,
            )
        }
    };
    made.map(JsValue::from)
        .map_err(|value| thrown(&value, false))
}

/// The bytes of a stored value, `None` when there is none (`undefined`).
pub(crate) fn value_bytes(value: &JsValue) -> Result<Option<Vec<u8>>, Error> {
    if value.is_undefined() {
        return Ok(None);
    }
    if let Some(bytes) = value.dyn_ref::<Uint8Array>() {
        return Ok(Some(bytes.to_vec()));
    }
    if value.is_instance_of::<js_sys::ArrayBuffer>() {
        return Ok(Some(Uint8Array::new(value).to_vec()));
    }
    Err(damaged())
}

/// The bytes of a key that a scan of `table` returned.
fn key_bytes(table: Table, key: &JsValue) -> Result<Vec<u8>, Error> {
    let text = if table.name() == RECORDS {
        key.as_string()
    } else {
        key.dyn_ref::<Array>()
            .filter(|pair| pair.length() == 2)
            .and_then(|pair| pair.get(1).as_string())
    };
    text.as_deref().and_then(bytes_of).ok_or_else(damaged)
}

/// The names of the object stores of `database`.
pub(crate) fn store_names(database: &IdbDatabase) -> Vec<String> {
    let names = database.object_store_names();
    (0..names.length())
        .filter_map(|index| names.get(index))
        .collect()
}

/// A request that opens a database, with its upgrade. A request cannot be withdrawn, so where whoever
/// waits for it is dropped, its upgrade still runs as it was meant and its connection is closed as
/// it comes: nobody would close it when another tab asks.
struct Opening<'a> {
    request: &'a IdbOpenDbRequest,
    upgrade: Option<Closure<dyn FnMut(JsValue)>>,
}

impl<'a> Opening<'a> {
    fn of(request: &'a IdbOpenDbRequest, upgrade: Closure<dyn FnMut(JsValue)>) -> Self {
        request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
        Self {
            request,
            upgrade: Some(upgrade),
        }
    }

    /// Waits for the request's end.
    async fn end(mut self) -> Result<JsValue, Error> {
        let outcome = finished(self.request, false).await;
        self.request.set_onupgradeneeded(None);
        self.upgrade = None;
        outcome
    }
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        let Some(upgrade) = self.upgrade.take() else {
            return;
        };
        // The browser keeps the handler as long as the request needs it.
        let _ = upgrade.into_js_value();
        let opened = self.request.clone();
        // Until the request has a result, asking for it fails. A connection closed during its
        // upgrade closes when that has committed.
        let close = move || {
            let database = opened
                .result()
                .ok()
                .and_then(|value| value.dyn_into::<IdbDatabase>().ok());
            if let Some(database) = &database {
                database.close();
            }
            database.is_some()
        };
        if close() {
            return;
        }
        let close = move || {
            close();
        };
        let close = Closure::once_into_js(close);
        self.request.set_onsuccess(Some(close.unchecked_ref()));
        self.request.set_onerror(None);
    }
}

/// Opens the store's database `name` at [`SCHEMA_VERSION`]. A new database gets every object
/// store, one of version 1 the object stores of the copy ([`stores_to_create`]); what it already
/// holds is not touched. A database of a higher version is refused by the browser itself
/// (`VersionError`, LOC-023), unchanged. The upgrade's transaction and the connection are
/// recorded (LOC-069): a connection that comes after the page was left is closed at once, and
/// the opening fails with `store.closed`.
pub(crate) async fn open_database(factory: &IdbFactory, name: &str) -> Result<IdbDatabase, Error> {
    let request: IdbOpenDbRequest = factory
        .open_with_u32(name, SCHEMA_VERSION)
        .map_err(|value| thrown(&value, false))?;
    let upgrading = request.clone();
    let upgrade = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
        if let Some(transaction) = upgrading.transaction() {
            // On a page already left it is aborted, and the opening fails.
            let _ = leaving::transaction(&transaction);
        }
        let Ok(result) = upgrading.result() else {
            return;
        };
        let database: IdbDatabase = result.unchecked_into();
        for store in stores_to_create(&store_names(&database)) {
            // A failure here aborts the upgrade, which the open request then reports.
            let _ = database.create_object_store(store);
        }
    });
    let outcome = Opening::of(&request, upgrade).end().await;
    let database = outcome?
        .dyn_into::<IdbDatabase>()
        .map_err(|_| engine_failed())?;
    leaving::connection(&database)?;
    Ok(database)
}

/// Whether the database `name` exists, where the browser can say without opening it
/// (`indexedDB.databases()`); `None` where it cannot.
async fn exists(factory: &IdbFactory, name: &str) -> Option<bool> {
    let list: Function = Reflect::get(factory, &"databases".into())
        .ok()?
        .dyn_into()
        .ok()?;
    let promise: Promise = list.call0(factory).ok()?.dyn_into().ok()?;
    let found: Array = JsFuture::from(promise).await.ok()?.dyn_into().ok()?;
    Some(found.iter().any(|entry| {
        Reflect::get(&entry, &"name".into())
            .ok()
            .and_then(|value| value.as_string())
            .is_some_and(|found| found == name)
    }))
}

/// Opens the database `name` as it is, if it exists, without creating or upgrading it: an open
/// that would create it is aborted in its upgrade and answers `None`. The specification then
/// leaves an empty database of version 0 (KC-409), which has no object store and so is never
/// taken for a copy. Used for the second database where version 1 kept the copy. The
/// connection has no `versionchange` handler, so that a deletion by another tab waits until
/// this one has finished reading. The connection is recorded (LOC-069); the upgrade of an open
/// that would create the database is aborted in its own handler, so it is not.
async fn open_existing(factory: &IdbFactory, name: &str) -> Result<Option<IdbDatabase>, Error> {
    if exists(factory, name).await == Some(false) {
        return Ok(None);
    }
    let request: IdbOpenDbRequest = factory.open(name).map_err(|value| thrown(&value, false))?;
    let created = Rc::new(Cell::new(false));
    let creating = Rc::clone(&created);
    let upgrading = request.clone();
    let upgrade = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
        creating.set(true);
        if let Some(transaction) = upgrading.transaction() {
            let _ = transaction.abort();
        }
    });
    let outcome = Opening::of(&request, upgrade).end().await;
    match outcome {
        Err(_) if created.get() => Ok(None),
        Err(error) => Err(error),
        Ok(value) => {
            let database = value
                .dyn_into::<IdbDatabase>()
                .map_err(|_| engine_failed())?;
            leaving::connection(&database)?;
            Ok(Some(database))
        }
    }
}

/// Deletes the database `name`. It completes once every other connection to it has closed,
/// which each of this adapter's connections to the store does when asked.
async fn delete_database(factory: &IdbFactory, name: &str) -> Result<(), Error> {
    let request = factory
        .delete_database(name)
        .map_err(|value| thrown(&value, true))?;
    finished(&request, true).await.map(|_| ())
}

/// One change of a batch, made into JavaScript values before the transaction opens.
struct Prepared {
    key: JsValue,
    value: Option<Uint8Array>,
}

/// Places every change on `store`, in order, so that a later change to a key wins.
fn place(store: &IdbObjectStore, changes: &[Prepared]) -> Result<(), JsValue> {
    for change in changes {
        match &change.value {
            Some(value) => store.put_with_key(value, &change.key)?,
            None => store.delete(&change.key)?,
        };
    }
    Ok(())
}

/// A condition on one key of one object store: the bytes it must hold, or that it is absent. The
/// key is made into a JavaScript key before any transaction opens.
pub(crate) struct Condition {
    store: &'static str,
    key: JsValue,
    expected: Option<Vec<u8>>,
}

impl Condition {
    /// A precondition of the port, on the object store `records`.
    pub(crate) fn of(precondition: &Precondition) -> Self {
        Self {
            store: RECORDS,
            key: js_key(&key_of(precondition.table, &precondition.key)),
            expected: precondition.expected.clone(),
        }
    }

    /// That `name` in the object store `keys` holds the bytes `expected`, or is absent.
    pub(crate) fn on_key(name: &str, expected: Option<Vec<u8>>) -> Self {
        Self {
            store: KEYS,
            key: JsValue::from_str(name),
            expected,
        }
    }

    /// The condition of a call on the copy: one is required (ARC-045).
    fn required(require: Option<&Precondition>) -> Result<Self, Error> {
        require.map(Self::of).ok_or_else(backup_unfenced)
    }
}

/// What a transaction whose requests wait for a condition found, and the handler the browser
/// calls, kept until the transaction has ended.
pub(crate) struct Checked {
    refused: Rc<Cell<bool>>,
    failure: Rc<RefCell<Option<Error>>>,
    _handler: Option<Closure<dyn FnMut(JsValue)>>,
}

impl Checked {
    /// The outcome of the transaction, given how it ended.
    pub(crate) fn outcome(self, ended: Result<(), Error>) -> Result<(), Error> {
        if self.refused.get() {
            return Err(precondition_failed());
        }
        if let Some(error) = self.failure.take() {
            return Err(error);
        }
        ended
    }
}

/// Reads what every one of `conditions` names in `transaction`, whose object stores must hold
/// theirs, and in the success handler of the last read, which the browser calls after those of the
/// reads placed before it and while the transaction is active, either has `work` place its
/// requests, when each key holds the bytes expected, or aborts the transaction. No Rust future runs
/// in between (KC-089).
pub(crate) fn when_holds(
    transaction: &IdbTransaction,
    conditions: &[Condition],
    work: impl FnOnce(&IdbTransaction) -> Result<(), JsValue> + 'static,
) -> Result<Checked, Error> {
    let mut reads: Vec<(IdbRequest, Option<Vec<u8>>)> = Vec::with_capacity(conditions.len());
    for condition in conditions {
        let request = transaction
            .object_store(condition.store)
            .and_then(|store| store.get(&condition.key))
            .map_err(|value| thrown(&value, true))?;
        reads.push((request, condition.expected.clone()));
    }
    let refused = Rc::new(Cell::new(false));
    let failure: Rc<RefCell<Option<Error>>> = Rc::new(RefCell::new(None));
    let Some(last) = reads.last().map(|(request, _)| request.clone()) else {
        work(transaction).map_err(|value| thrown(&value, true))?;
        return Ok(Checked {
            refused,
            failure,
            _handler: None,
        });
    };
    let acting = transaction.clone();
    let refusing = Rc::clone(&refused);
    let failing = Rc::clone(&failure);
    let mut work = Some(work);
    let check = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
        let Some(work) = work.take() else {
            return;
        };
        let holds = reads.iter().try_fold(true, |holds, (request, expected)| {
            let value = request.result().map_err(|_| engine_failed())?;
            Ok::<bool, Error>(holds && value_bytes(&value)? == *expected)
        });
        match holds {
            Ok(true) => {
                if let Err(value) = work(&acting) {
                    failing.replace(Some(thrown(&value, true)));
                    let _ = acting.abort();
                }
            }
            Ok(false) => {
                refusing.set(true);
                let _ = acting.abort();
            }
            Err(error) => {
                failing.replace(Some(error));
                let _ = acting.abort();
            }
        }
    });
    last.set_onsuccess(Some(check.as_ref().unchecked_ref()));
    Ok(Checked {
        refused,
        failure,
        _handler: Some(check),
    })
}

/// One strict `readwrite` transaction over `stores` of `database` (which must hold `records`)
/// whose requests `work` places only while `condition` holds.
pub(crate) async fn write_when(
    database: &IdbDatabase,
    stores: &[&str],
    condition: &Condition,
    work: impl FnOnce(&IdbTransaction) -> Result<(), JsValue> + 'static,
) -> Result<(), Error> {
    let transaction = write_transaction(database, stores)?;
    let ended = settled(&transaction);
    let checked = match when_holds(&transaction, std::slice::from_ref(condition), work) {
        Ok(checked) => checked,
        Err(error) => {
            let _ = transaction.abort();
            let _ = end_of(&transaction, ended).await;
            return Err(error);
        }
    };
    let outcome = end_of(&transaction, ended).await;
    checked.outcome(outcome)
}

/// The stores of a transaction that writes `store` of the copy under its condition.
fn with_records(stores: &[&'static str]) -> Vec<&'static str> {
    std::iter::once(RECORDS)
        .chain(stores.iter().copied())
        .collect()
}

/// Whether `store` of `database` holds the mark [`COMPLETE`]; `false` when the database has no
/// such object store.
async fn marked_whole(database: &IdbDatabase, store: &str) -> Result<bool, Error> {
    if !store_names(database).iter().any(|name| name == store) {
        return Ok(false);
    }
    let (_transaction, state) = read_transaction(database, store)?;
    let request = state
        .get(&JsValue::from_str(COMPLETE))
        .map_err(|value| thrown(&value, false))?;
    Ok(!finished(&request, false).await?.is_undefined())
}

/// Sets `closed` once the browser itself closes `database` (`close`), and forgets the connection.
/// The handler returned must be kept as long as the connection, and cleared before it goes.
pub(crate) fn watch_close(
    database: &IdbDatabase,
    closed: &Rc<Cell<bool>>,
) -> Closure<dyn FnMut(JsValue)> {
    let closing = Rc::clone(closed);
    let connection = database.clone();
    let on_close = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
        closing.set(true);
        leaving::close(&connection);
    });
    database.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    on_close
}

/// The connection and what tells it apart from a closed one.
struct Connection {
    database: IdbDatabase,
    name: String,
    closed: Rc<Cell<bool>>,
    /// Keeps the `versionchange` handler alive while the connection is.
    _on_version_change: Closure<dyn FnMut(JsValue)>,
    /// Keeps the `close` handler alive while the connection is.
    _on_close: Closure<dyn FnMut(JsValue)>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.database.set_onversionchange(None);
        self.database.set_onclose(None);
        leaving::close(&self.database);
    }
}

/// The key objects the key protector holds out to the store by their names in `keys`, for a
/// [`KeyChange::PutHeld`]: filled while a removal of the passphrase is prepared (SEC-130), empty
/// otherwise. Script cannot read any of them.
#[derive(Clone, Default)]
pub struct HeldKeys(Rc<RefCell<BTreeMap<String, JsValue>>>);

impl std::fmt::Debug for HeldKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("HeldKeys")
            .field(&self.0.borrow().keys())
            .finish()
    }
}

impl HeldKeys {
    /// Holds out exactly `keys` from now on.
    pub(crate) fn hold(&self, keys: BTreeMap<String, JsValue>) {
        self.0.replace(keys);
    }

    fn get(&self, name: &str) -> Option<JsValue> {
        self.0.borrow().get(name).cloned()
    }
}

/// One request of a [`WholeBatch`], made into JavaScript values before the transaction opens.
enum Request {
    Put(JsValue, JsValue),
    Delete(JsValue),
    Clear,
}

/// Places `requests`, each in its object store, in order.
fn place_whole(
    transaction: &IdbTransaction,
    requests: &[(&'static str, Request)],
) -> Result<(), JsValue> {
    for (store, request) in requests {
        let store = transaction.object_store(store)?;
        match request {
            Request::Put(key, value) => store.put_with_key(value, key)?,
            Request::Delete(key) => store.delete(key)?,
            Request::Clear => store.clear()?,
        };
    }
    Ok(())
}

/// The keys and the values of the next page of the object store `store` of `source`, after the
/// key `after`, read in a transaction of their own.
async fn page_after(
    source: &IdbDatabase,
    store: &str,
    after: Option<&JsValue>,
) -> Result<(Array, Array), Error> {
    let (_transaction, reading) = read_transaction(source, store)?;
    let query = match after {
        None => JsValue::UNDEFINED,
        Some(last) => IdbKeyRange::lower_bound_with_open(last, true)
            .map(JsValue::from)
            .map_err(|value| thrown(&value, false))?,
    };
    let keys = reading
        .get_all_keys_with_key_and_limit(&query, COPY_PAGE)
        .map_err(|value| thrown(&value, false))?;
    let values = reading
        .get_all_with_key_and_limit(&query, COPY_PAGE)
        .map_err(|value| thrown(&value, false))?;
    let array = |value: JsValue| value.dyn_into::<Array>().map_err(|_| engine_failed());
    let keys = array(finished(&keys, false).await?)?;
    let values = array(finished(&values, false).await?)?;
    if keys.length() == values.length() {
        Ok((keys, values))
    } else {
        Err(engine_failed())
    }
}

/// The bytes of the keys and values of the records in the object store `store` of `database`.
async fn size_of(database: &IdbDatabase, store: &str) -> Result<u64, Error> {
    let mut total = 0_u64;
    let mut after: Option<JsValue> = None;
    loop {
        let (keys, values) = page_after(database, store, after.as_ref()).await?;
        for (key, value) in keys.iter().zip(values.iter()) {
            // A key of the store is a string of one code unit per byte.
            let key = key.as_string().map_or(0, |key| key.chars().count());
            let value = value_bytes(&value)?.map_or(0, |value| value.len());
            let size = u64::try_from(key.saturating_add(value)).unwrap_or(u64::MAX);
            total = total.saturating_add(size);
        }
        let count = keys.length();
        if count < COPY_PAGE {
            return Ok(total);
        }
        after = Some(keys.get(count.saturating_sub(1)));
    }
}

/// The `KvStore` port on the browser's IndexedDB.
pub struct IndexedDbStore {
    connection: Connection,
    held: HeldKeys,
}

impl std::fmt::Debug for IndexedDbStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexedDbStore")
            .field("closed", &self.connection.closed.get())
            .finish_non_exhaustive()
    }
}

impl IndexedDbStore {
    /// Opens the store's database, `firecraft` (spec 004, section 3), creating it when it does
    /// not exist.
    ///
    /// # Errors
    ///
    /// `store.unavailable` when the browser offers no IndexedDB, `store.format_unsupported`
    /// when a newer build wrote the database, or another error of the browser.
    pub async fn open() -> Result<Self, Error> {
        Self::open_named(DATABASE).await
    }

    /// Opens the database `name` as the store: for tests, which each need a database of their
    /// own. The copy before a migration is then `<name>-premigration`.
    ///
    /// # Errors
    ///
    /// As [`IndexedDbStore::open`].
    pub async fn open_named(name: &str) -> Result<Self, Error> {
        let database = open_database(&factory()?, name).await?;
        let closed = Rc::new(Cell::new(false));
        let closing = Rc::clone(&closed);
        let connection = database.clone();
        let on_version_change = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
            closing.set(true);
            leaving::close(&connection);
        });
        database.set_onversionchange(Some(on_version_change.as_ref().unchecked_ref()));
        let on_close = watch_close(&database, &closed);
        Ok(Self {
            connection: Connection {
                database,
                name: name.to_owned(),
                closed,
                _on_version_change: on_version_change,
                _on_close: on_close,
            },
            held: HeldKeys::default(),
        })
    }

    /// The store, which writes the key objects of `held`, the key protector's
    /// ([`crate::WebKeyProtector::held_keys`]), when a batch asks for them.
    #[must_use]
    pub fn with_held_keys(mut self, held: HeldKeys) -> Self {
        self.held = held;
        self
    }

    /// Deletes the database `name`, the copy before a migration with it, and the second database
    /// where version 1 kept that copy, if one is left: for tests, which start from nothing, and
    /// for the engine's **Erase all data** (SEC-092, LOC-022), once the store is closed.
    ///
    /// # Errors
    ///
    /// An error of the browser.
    pub async fn delete_named(name: &str) -> Result<(), Error> {
        let factory = factory()?;
        delete_database(&factory, name).await?;
        delete_database(&factory, &legacy_copy_name(name)).await
    }

    /// Closes the connection; every later call fails with `store.closed`.
    pub fn close(&self) {
        self.connection.closed.set(true);
        leaving::close(&self.connection.database);
    }

    fn database(&self) -> Result<&IdbDatabase, Error> {
        leaving::check()?;
        if self.connection.closed.get() {
            Err(closed())
        } else {
            Ok(&self.connection.database)
        }
    }

    /// What starting a transaction on the open connection gave. A browser refuses one with
    /// `InvalidStateError` once it closed the database, which may be before the `close` event
    /// comes: the store counts as closed from then on (LOC-069). On a page that was left the
    /// refusal is this app's own, and changes nothing.
    fn started<T>(&self, transaction: Result<T, Error>) -> Result<T, Error> {
        if let Err(error) = &transaction
            && error.code() == CLOSED
            && leaving::check().is_ok()
        {
            self.connection.closed.set(true);
        }
        transaction
    }

    async fn read(&self, table: Table, key: Vec<u8>) -> Result<Option<Vec<u8>>, Error> {
        let (_transaction, store) = self.started(read_transaction(self.database()?, RECORDS))?;
        let request = store
            .get(&js_key(&key_of(table, &key)))
            .map_err(|value| thrown(&value, false))?;
        value_bytes(&finished(&request, false).await?)
    }

    async fn range(
        &self,
        table: Table,
        range: KeyRange,
        limit: usize,
    ) -> Result<Vec<KvEntry>, Error> {
        let (Some(count), Some(stored)) = (request_count(limit), range_of(table, &range)) else {
            return Ok(Vec::new());
        };
        let query = js_range(&stored)?;
        let (_transaction, store) = self.started(read_transaction(self.database()?, RECORDS))?;
        // Both requests are placed before either is awaited, in one transaction.
        let keys = store
            .get_all_keys_with_key_and_limit(&query, count)
            .map_err(|value| thrown(&value, false))?;
        let values = store
            .get_all_with_key_and_limit(&query, count)
            .map_err(|value| thrown(&value, false))?;
        let keys: Array = finished(&keys, false)
            .await?
            .dyn_into()
            .map_err(|_| engine_failed())?;
        let values: Array = finished(&values, false)
            .await?
            .dyn_into()
            .map_err(|_| engine_failed())?;
        if keys.length() != values.length() {
            return Err(engine_failed());
        }
        keys.iter()
            .zip(values.iter())
            .map(|(key, value)| {
                Ok((
                    key_bytes(table, &key)?,
                    value_bytes(&value)?.ok_or_else(damaged)?,
                ))
            })
            .collect()
    }

    async fn apply(&self, batch: WriteBatch) -> Result<(), Error> {
        if batch.is_empty() && batch.precondition().is_none() {
            return Ok(());
        }
        let changes: Vec<Prepared> = batch
            .ops()
            .iter()
            .map(|op| match op {
                WriteOp::Put { table, key, value } => Prepared {
                    key: js_key(&key_of(*table, key)),
                    value: Some(Uint8Array::new_from_slice(value)),
                },
                WriteOp::Delete { table, key } => Prepared {
                    key: js_key(&key_of(*table, key)),
                    value: None,
                },
            })
            .collect();
        let condition = batch.precondition().map(Condition::of);
        let transaction = self.started(write_transaction(self.database()?, &[RECORDS]))?;
        let ended = settled(&transaction);
        match condition {
            None => {
                let placed = transaction
                    .object_store(RECORDS)
                    .map_err(|value| thrown(&value, true))
                    .and_then(|store| place(&store, &changes).map_err(|_| engine_failed()));
                if let Err(error) = placed {
                    let _ = transaction.abort();
                    let _ = end_of(&transaction, ended).await;
                    return Err(error);
                }
                end_of(&transaction, ended).await
            }
            Some(condition) => {
                let checked = when_holds(&transaction, &[condition], move |transaction| {
                    place(&transaction.object_store(RECORDS)?, &changes)
                });
                let checked = match checked {
                    Ok(checked) => checked,
                    Err(error) => {
                        let _ = transaction.abort();
                        let _ = end_of(&transaction, ended).await;
                        return Err(error);
                    }
                };
                let outcome = end_of(&transaction, ended).await;
                checked.outcome(outcome)
            }
        }
    }

    /// Copies the object store `from` of `source` into the object store `to` of the copy, page
    /// by page: each page read in a transaction of its own and written in one that applies only
    /// while `condition` holds.
    async fn copy_pages(
        &self,
        source: &IdbDatabase,
        from: &str,
        to: &'static str,
        condition: &Condition,
    ) -> Result<(), Error> {
        let mut after: Option<JsValue> = None;
        loop {
            let (keys, values) = page_after(source, from, after.as_ref()).await?;
            let count = keys.length();
            if count == 0 {
                return Ok(());
            }
            let last = keys.get(count.saturating_sub(1));
            write_when(
                self.database()?,
                &with_records(&[to]),
                condition,
                move |transaction| {
                    let target = transaction.object_store(to)?;
                    for (key, value) in keys.iter().zip(values.iter()) {
                        // The values are copied as the browser keeps them: bytes, or later the
                        // vault's key objects, which the copy must hold as well.
                        target.put_with_key(&value, &key)?;
                    }
                    Ok(())
                },
            )
            .await?;
            if count < COPY_PAGE {
                return Ok(());
            }
            after = Some(last);
        }
    }

    /// Clears every object store of the copy, under `condition`: an unfinished copy before it is
    /// made again, or the copy when it is removed.
    async fn clear_copy(&self, condition: &Condition) -> Result<(), Error> {
        write_when(
            self.database()?,
            &with_records(&COPY_OBJECT_STORES),
            condition,
            |transaction| {
                for store in COPY_OBJECT_STORES {
                    transaction.object_store(store)?.clear()?;
                }
                Ok(())
            },
        )
        .await
    }

    /// The second database where version 1 kept the copy, if it exists and holds a whole copy.
    /// A copy there that is not whole is never taken for one (it is deleted with the database).
    async fn legacy_whole(&self) -> Result<Option<IdbDatabase>, Error> {
        let name = legacy_copy_name(&self.connection.name);
        let Some(legacy) = open_existing(&factory()?, &name).await? else {
            return Ok(None);
        };
        match marked_whole(&legacy, LEGACY_STATE).await {
            Ok(true) => Ok(Some(legacy)),
            other => {
                leaving::close(&legacy);
                other.map(|_| None)
            }
        }
    }

    /// Deletes the second database of version 1, if it exists, once `condition` holds: checked
    /// in a transaction just before, since a deletion joins no transaction.
    async fn drop_legacy(&self, condition: &Condition) -> Result<(), Error> {
        let factory = factory()?;
        let name = legacy_copy_name(&self.connection.name);
        if exists(&factory, &name).await == Some(false) {
            return Ok(());
        }
        write_when(self.database()?, &[RECORDS], condition, |_| Ok(())).await?;
        delete_database(&factory, &name).await
    }

    async fn backup(&self, require: Option<Precondition>) -> Result<(), Error> {
        let condition = Condition::required(require.as_ref())?;
        let database = self.database()?;
        if marked_whole(database, COPY_STATE).await? {
            // A whole copy is kept as it is, by the tab that holds the store.
            write_when(database, &[RECORDS], &condition, |_| Ok(())).await?;
        } else {
            // Anything of a copy cut short goes first; then the copy is made again, from a whole
            // copy that version 1 left in its second database, or else from the store.
            self.clear_copy(&condition).await?;
            match self.legacy_whole().await? {
                Some(legacy) => {
                    let mut copied = Ok(());
                    for (from, to) in LEGACY_COPIED {
                        copied = self.copy_pages(&legacy, from, to, &condition).await;
                        if copied.is_err() {
                            break;
                        }
                    }
                    leaving::close(&legacy);
                    copied?;
                }
                None => {
                    for (from, to) in COPIED {
                        self.copy_pages(self.database()?, from, to, &condition)
                            .await?;
                    }
                }
            }
            write_when(
                self.database()?,
                &with_records(&[COPY_STATE]),
                &condition,
                |transaction| {
                    transaction
                        .object_store(COPY_STATE)?
                        .put_with_key(&JsValue::TRUE, &JsValue::from_str(COMPLETE))?;
                    Ok(())
                },
            )
            .await?;
        }
        self.drop_legacy(&condition).await
    }

    async fn backup_exists(&self) -> Result<bool, Error> {
        if marked_whole(self.database()?, COPY_STATE).await? {
            return Ok(true);
        }
        Ok(self
            .legacy_whole()
            .await?
            .map(|legacy| leaving::close(&legacy))
            .is_some())
    }

    async fn copied_size(&self) -> Result<Option<u64>, Error> {
        let database = self.database()?;
        if marked_whole(database, COPY_STATE).await? {
            return size_of(database, COPY_RECORDS).await.map(Some);
        }
        let Some(legacy) = self.legacy_whole().await? else {
            return Ok(None);
        };
        let size = size_of(&legacy, RECORDS).await;
        leaving::close(&legacy);
        size.map(Some)
    }

    /// The requests of a change to the keys kept in the object store `store`.
    fn key_request(
        &self,
        store: &'static str,
        change: KeyChange,
    ) -> Result<(&'static str, Request), Error> {
        let request = match change {
            KeyChange::PutBytes { name, value } => Request::Put(
                JsValue::from_str(&name),
                Uint8Array::new_from_slice(&value).into(),
            ),
            KeyChange::PutHeld { name } => Request::Put(
                JsValue::from_str(&name),
                self.held.get(&name).ok_or_else(no_such_key)?,
            ),
            KeyChange::Delete { name } => Request::Delete(JsValue::from_str(&name)),
        };
        Ok((store, request))
    }

    async fn apply_whole(&self, batch: WholeBatch) -> Result<(), Error> {
        let condition = Condition::required(batch.records.precondition())?;
        let record = |store: &'static str, op: &WriteOp| {
            let request = match op {
                WriteOp::Put { table, key, value } => Request::Put(
                    js_key(&key_of(*table, key)),
                    Uint8Array::new_from_slice(value).into(),
                ),
                WriteOp::Delete { table, key } => Request::Delete(js_key(&key_of(*table, key))),
            };
            (store, request)
        };
        let mut requests: Vec<(&'static str, Request)> = batch
            .records
            .ops()
            .iter()
            .map(|op| record(RECORDS, op))
            .collect();
        for change in batch.keys {
            requests.push(self.key_request(KEYS, change)?);
        }
        let mut cleared = false;
        for change in batch.copy {
            match change {
                CopyChange::Clear => {
                    cleared = true;
                    requests.extend(COPY_OBJECT_STORES.map(|store| (store, Request::Clear)));
                }
                CopyChange::Record(op) => requests.push(record(COPY_RECORDS, &op)),
                CopyChange::Key(change) => requests.push(self.key_request(COPY_KEYS, change)?),
            }
        }
        if cleared {
            self.drop_legacy(&condition).await?;
        }
        write_when(
            self.database()?,
            &STORE_OBJECT_STORES,
            &condition,
            move |transaction| place_whole(transaction, &requests),
        )
        .await
    }

    async fn drop_backup(&self, require: Option<Precondition>) -> Result<(), Error> {
        let condition = Condition::required(require.as_ref())?;
        self.clear_copy(&condition).await?;
        self.drop_legacy(&condition).await
    }
}

impl WholeStoreWrite for IndexedDbStore {
    fn write_whole(&self, batch: WholeBatch) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.apply_whole(batch))
    }
}

impl KvStore for IndexedDbStore {
    fn get(&self, table: Table, key: &[u8]) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(self.read(table, key.to_vec()))
    }

    fn scan(
        &self,
        table: Table,
        range: KeyRange,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<KvEntry>, Error>> {
        Box::pin(self.range(table, range, limit))
    }

    fn write(&self, batch: WriteBatch) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.apply(batch))
    }

    fn make_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.backup(require))
    }

    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>> {
        Box::pin(self.backup_exists())
    }

    fn remove_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.drop_backup(require))
    }

    fn backup_size(&self) -> BoxFuture<'_, Result<Option<u64>, Error>> {
        Box::pin(self.copied_size())
    }

    fn whole(&self) -> Option<&dyn WholeStoreWrite> {
        Some(self)
    }

    fn is_closed(&self) -> bool {
        self.connection.closed.get()
    }

    fn destroy(&self) -> BoxFuture<'_, Result<(), Error>> {
        // Closed first: the browser deletes a database only once no connection holds it open.
        self.close();
        let name = self.connection.name.clone();
        Box::pin(async move { Self::delete_named(&name).await })
    }
}

/// The durability a write transaction of this adapter reports, as the browser reads it back
/// (`"strict"`, or another value where the browser ignores the option, or `None` where it does
/// not report one): what the browser tests record for LOC-030 and KC-335.
///
/// # Errors
///
/// An error of the browser.
pub fn write_durability(store: &IndexedDbStore) -> Result<Option<String>, Error> {
    let transaction = write_transaction(store.database()?, &[RECORDS])?;
    let durability = Reflect::get(&transaction, &"durability".into())
        .ok()
        .and_then(|value| value.as_string());
    let _ = transaction.abort();
    Ok(durability)
}

/// The names of the object stores of the store's database, for the browser tests of LOC-067.
///
/// # Errors
///
/// `store.closed` when the connection is closed.
pub fn object_store_names(store: &IndexedDbStore) -> Result<Vec<String>, Error> {
    Ok(store_names(store.database()?))
}

/// A strict write on `records` of `store` that never ends by itself while its page runs: each
/// put's success handler places the next, until `until` (milliseconds since the epoch, as
/// `Date.now()` counts) has passed. For the browser tests of LOC-069 alone, which leave a page
/// with such a write in flight: it is started by [`write_transaction`], so the page's record
/// knows it and its `pagehide` listener aborts it.
///
/// # Errors
///
/// `store.closed` when the store or the page was closed, or another error of the browser.
pub fn keep_writing(store: &IndexedDbStore, until: f64) -> Result<KeptWriting, Error> {
    let transaction = write_transaction(store.database()?, &[RECORDS])?;
    let records = transaction
        .object_store(RECORDS)
        .map_err(|value| thrown(&value, true))?;
    let done = Rc::new(Cell::new(0_u32));
    let next: Rc<RefCell<Option<Function>>> = Rc::new(RefCell::new(None));
    let counting = Rc::clone(&done);
    let placing = Rc::clone(&next);
    let writing = records.clone();
    let handler = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
        counting.set(counting.get().saturating_add(1));
        if js_sys::Date::now() < until {
            let placed = writing.put_with_key(
                &Uint8Array::new_from_slice(&counting.get().to_be_bytes()),
                &JsValue::from_str("probe/leaving"),
            );
            if let Ok(request) = placed {
                request.set_onsuccess(placing.borrow().as_ref());
            }
        }
    });
    next.replace(Some(handler.as_ref().unchecked_ref::<Function>().clone()));
    let first = records
        .put_with_key(
            &Uint8Array::new_from_slice(&[0]),
            &JsValue::from_str("probe/leaving"),
        )
        .map_err(|value| thrown(&value, true))?;
    first.set_onsuccess(Some(handler.as_ref().unchecked_ref()));
    Ok(KeptWriting {
        transaction,
        done,
        _handler: handler,
    })
}

/// The write of [`keep_writing`], kept in flight while this is held.
pub struct KeptWriting {
    transaction: IdbTransaction,
    done: Rc<Cell<u32>>,
    _handler: Closure<dyn FnMut(JsValue)>,
}

impl KeptWriting {
    /// How many puts have succeeded so far.
    #[must_use]
    pub fn done(&self) -> u32 {
        self.done.get()
    }

    /// The transaction, for a test that wants to see how it ended.
    #[must_use]
    pub const fn transaction(&self) -> &IdbTransaction {
        &self.transaction
    }
}

impl std::fmt::Debug for KeptWriting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeptWriting")
            .field("done", &self.done.get())
            .finish_non_exhaustive()
    }
}
