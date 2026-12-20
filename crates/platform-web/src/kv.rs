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
//! **The copy before a migration** (LOC-022) is the database `<name>-premigration`, with the
//! object stores `records` and `keys` copied page by page and a mark in `state` written last, so
//! that a copy cut short is never taken for a whole one: `make_backup` clears it and starts
//! again. Its connection is closed after each call, so that another tab can delete it.
//!
//! **Another tab.** When another tab deletes or upgrades the database, the browser asks this
//! connection to close (`versionchange`); it closes, and every later call fails with
//! `store.closed`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use firecraft_model::Error;
use firecraft_ports::kv::precondition_failed;
use firecraft_ports::{BoxFuture, KeyRange, KvEntry, KvStore, Table, WriteBatch, WriteOp};
use js_sys::futures::JsFuture;
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    DomException, IdbDatabase, IdbFactory, IdbKeyRange, IdbObjectStore, IdbOpenDbRequest,
    IdbRequest, IdbTransaction,
};

use crate::indexeddb::{
    BACKUP_OBJECT_STORES, COMPLETE, COPY_PAGE, DATABASE, IdbBound, IdbKey, IdbRange, RECORDS,
    SCHEMA_VERSION, STATE, STORE_OBJECT_STORES, backup_name, bytes_of, closed, damaged,
    engine_failed, error_for, key_of, range_of, request_count, unavailable,
};

/// The browser's IndexedDB factory.
fn factory() -> Result<IdbFactory, Error> {
    web_sys::window()
        .ok_or_else(unavailable)?
        .indexed_db()
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)
}

/// The name of the `DOMException` a failed request or transaction holds, if any.
fn exception_name(exception: Option<DomException>) -> Option<String> {
    exception.map(|exception| exception.name())
}

/// The error of a call that threw: its name, when it threw a `DOMException`.
fn thrown(value: &JsValue, writing: bool) -> Error {
    let name = value.dyn_ref::<DomException>().map(DomException::name);
    error_for(name.as_deref(), writing)
}

/// Completes with the request's result once it succeeds, or with its error.
async fn finished(request: &IdbRequest, writing: bool) -> Result<JsValue, Error> {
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
    request.result().map_err(|value| thrown(&value, writing))
}

/// A promise that resolves when `transaction` commits and rejects when it aborts. Made before
/// any request is placed, so that no end is missed.
fn settled(transaction: &IdbTransaction) -> Promise {
    Promise::new(&mut |resolve, reject| {
        transaction.set_oncomplete(Some(&resolve));
        transaction.set_onabort(Some(&reject));
    })
}

/// Waits for `ended` (from [`settled`]) and says how `transaction` ended.
async fn end_of(transaction: &IdbTransaction, ended: Promise) -> Result<(), Error> {
    let outcome = JsFuture::from(ended).await;
    transaction.set_oncomplete(None);
    transaction.set_onabort(None);
    outcome.map(|_| ()).map_err(|_| {
        let name = exception_name(transaction.error());
        error_for(name.as_deref(), true)
    })
}

/// A read-only transaction over `store` of `database`.
fn read_transaction(
    database: &IdbDatabase,
    store: &str,
) -> Result<(IdbTransaction, IdbObjectStore), Error> {
    let transaction = database
        .transaction_with_str(store)
        .map_err(|value| thrown(&value, false))?;
    let object_store = transaction
        .object_store(store)
        .map_err(|value| thrown(&value, false))?;
    Ok((transaction, object_store))
}

/// A `readwrite` transaction over `stores` with durability `strict` (KC-335). The option object
/// is passed through `Reflect` because the bindings offer it only as an unstable interface.
fn write_transaction(database: &IdbDatabase, stores: &[&str]) -> Result<IdbTransaction, Error> {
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
    open.call3(database, &names, &"readwrite".into(), &options)
        .map_err(|value| thrown(&value, true))?
        .dyn_into::<IdbTransaction>()
        .map_err(|_| engine_failed())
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
fn value_bytes(value: &JsValue) -> Result<Option<Vec<u8>>, Error> {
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

/// Opens `name` at [`SCHEMA_VERSION`], creating the object stores `stores` when the database is
/// new.
async fn open_database(
    factory: &IdbFactory,
    name: &str,
    stores: &'static [&'static str],
) -> Result<IdbDatabase, Error> {
    let request: IdbOpenDbRequest = factory
        .open_with_u32(name, SCHEMA_VERSION)
        .map_err(|value| thrown(&value, false))?;
    let upgrading = request.clone();
    // Version 1 is the first: an upgrade only ever creates the stores of a new database.
    let upgrade = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
        let Ok(result) = upgrading.result() else {
            return;
        };
        let database: IdbDatabase = result.unchecked_into();
        let existing = database.object_store_names();
        for store in stores {
            if !existing.contains(store) {
                // A failure here aborts the upgrade, which the open request then reports.
                let _ = database.create_object_store(store);
            }
        }
    });
    request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let outcome = finished(&request, false).await;
    request.set_onupgradeneeded(None);
    drop(upgrade);
    outcome?
        .dyn_into::<IdbDatabase>()
        .map_err(|_| engine_failed())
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

/// Deletes the database `name`. It completes once every other connection to it has closed,
/// which each of this adapter's connections does when asked.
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

/// The connection and what tells it apart from a closed one.
struct Connection {
    database: IdbDatabase,
    name: String,
    closed: Rc<Cell<bool>>,
    /// Keeps the `versionchange` handler alive while the connection is.
    _on_version_change: Closure<dyn FnMut(JsValue)>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.database.set_onversionchange(None);
        self.database.close();
    }
}

/// The `KvStore` port on the browser's IndexedDB.
pub struct IndexedDbStore {
    connection: Connection,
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
        let database = open_database(&factory()?, name, &STORE_OBJECT_STORES).await?;
        let closed = Rc::new(Cell::new(false));
        let closing = Rc::clone(&closed);
        let connection = database.clone();
        let on_version_change = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
            closing.set(true);
            connection.close();
        });
        database.set_onversionchange(Some(on_version_change.as_ref().unchecked_ref()));
        Ok(Self {
            connection: Connection {
                database,
                name: name.to_owned(),
                closed,
                _on_version_change: on_version_change,
            },
        })
    }

    /// Deletes the database `name` and its copy: for tests, which start from nothing, and for
    /// the engine's **Erase all data** (LOC-022), once the store is closed.
    ///
    /// # Errors
    ///
    /// An error of the browser.
    pub async fn delete_named(name: &str) -> Result<(), Error> {
        let factory = factory()?;
        delete_database(&factory, name).await?;
        delete_database(&factory, &backup_name(name)).await
    }

    /// Closes the connection; every later call fails with `store.closed`.
    pub fn close(&self) {
        self.connection.closed.set(true);
        self.connection.database.close();
    }

    fn database(&self) -> Result<&IdbDatabase, Error> {
        if self.connection.closed.get() {
            Err(closed())
        } else {
            Ok(&self.connection.database)
        }
    }

    async fn read(&self, table: Table, key: Vec<u8>) -> Result<Option<Vec<u8>>, Error> {
        let (_transaction, store) = read_transaction(self.database()?, RECORDS)?;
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
        let (_transaction, store) = read_transaction(self.database()?, RECORDS)?;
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
        let precondition = batch.precondition().map(|wanted| {
            (
                js_key(&key_of(wanted.table, &wanted.key)),
                wanted.expected.clone(),
            )
        });
        let transaction = write_transaction(self.database()?, &[RECORDS])?;
        let ended = settled(&transaction);
        let store = transaction
            .object_store(RECORDS)
            .map_err(|value| thrown(&value, true))?;
        let refused = Rc::new(Cell::new(false));
        let failure: Rc<RefCell<Option<Error>>> = Rc::new(RefCell::new(None));
        // Kept until the transaction has ended, so that the browser can still call it.
        let mut handler: Option<Closure<dyn FnMut(JsValue)>> = None;
        match precondition {
            None => {
                if place(&store, &changes).is_err() {
                    failure.replace(Some(engine_failed()));
                    let _ = transaction.abort();
                }
            }
            Some((key, expected)) => {
                let request = store.get(&key).map_err(|value| thrown(&value, true))?;
                let reading = request.clone();
                let aborting = transaction.clone();
                let refusing = Rc::clone(&refused);
                let failing = Rc::clone(&failure);
                let mut changes = Some(changes);
                let check = Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
                    let Some(changes) = changes.take() else {
                        return;
                    };
                    let found = reading
                        .result()
                        .map_err(|_| engine_failed())
                        .and_then(|value| value_bytes(&value));
                    match found {
                        Ok(found) if found == expected => {
                            if place(&store, &changes).is_err() {
                                failing.replace(Some(engine_failed()));
                                let _ = aborting.abort();
                            }
                        }
                        Ok(_) => {
                            refusing.set(true);
                            let _ = aborting.abort();
                        }
                        Err(error) => {
                            failing.replace(Some(error));
                            let _ = aborting.abort();
                        }
                    }
                });
                request.set_onsuccess(Some(check.as_ref().unchecked_ref()));
                handler = Some(check);
            }
        }
        let outcome = end_of(&transaction, ended).await;
        drop(handler);
        if refused.get() {
            return Err(precondition_failed());
        }
        if let Some(error) = failure.take() {
            return Err(error);
        }
        outcome
    }

    /// Opens the copy's database, runs `work` on it, and closes it again whatever `work` gave.
    async fn with_backup<T>(
        &self,
        work: impl AsyncFnOnce(&IdbDatabase) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.database()?;
        let backup = open_database(
            &factory()?,
            &backup_name(&self.connection.name),
            &BACKUP_OBJECT_STORES,
        )
        .await?;
        let outcome = work(&backup).await;
        backup.close();
        outcome
    }

    async fn copy_complete(backup: &IdbDatabase) -> Result<bool, Error> {
        let (_transaction, state) = read_transaction(backup, STATE)?;
        let request = state
            .get(&JsValue::from_str(COMPLETE))
            .map_err(|value| thrown(&value, false))?;
        Ok(!finished(&request, false).await?.is_undefined())
    }

    /// Writes `work`'s requests in one strict transaction over `stores` of `database`.
    async fn write_all(
        database: &IdbDatabase,
        stores: &[&str],
        work: impl FnOnce(&IdbTransaction) -> Result<(), JsValue>,
    ) -> Result<(), Error> {
        let transaction = write_transaction(database, stores)?;
        let ended = settled(&transaction);
        if let Err(value) = work(&transaction) {
            let _ = transaction.abort();
            let _ = end_of(&transaction, ended).await;
            return Err(thrown(&value, true));
        }
        end_of(&transaction, ended).await
    }

    /// Copies the object store `name` of the store into the copy, page by page.
    async fn copy_store(&self, backup: &IdbDatabase, name: &str) -> Result<(), Error> {
        let mut after: Option<JsValue> = None;
        loop {
            let (_transaction, source) = read_transaction(self.database()?, name)?;
            let query = match &after {
                None => JsValue::UNDEFINED,
                Some(last) => IdbKeyRange::lower_bound_with_open(last, true)
                    .map(JsValue::from)
                    .map_err(|value| thrown(&value, false))?,
            };
            let keys = source
                .get_all_keys_with_key_and_limit(&query, COPY_PAGE)
                .map_err(|value| thrown(&value, false))?;
            let values = source
                .get_all_with_key_and_limit(&query, COPY_PAGE)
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
            if keys.length() == 0 {
                return Ok(());
            }
            Self::write_all(backup, &[name], |transaction| {
                let target = transaction.object_store(name)?;
                for (key, value) in keys.iter().zip(values.iter()) {
                    // The values are copied as the browser keeps them: bytes, or later the
                    // vault's key objects, which the copy must hold as well.
                    target.put_with_key(&value, &key)?;
                }
                Ok(())
            })
            .await?;
            if keys.length() < COPY_PAGE {
                return Ok(());
            }
            after = Some(keys.get(keys.length().saturating_sub(1)));
        }
    }

    async fn backup(&self) -> Result<(), Error> {
        self.with_backup(async |backup: &IdbDatabase| {
            if Self::copy_complete(backup).await? {
                return Ok(());
            }
            // A copy cut short is cleared and made again.
            Self::write_all(backup, &BACKUP_OBJECT_STORES, |transaction| {
                for store in BACKUP_OBJECT_STORES {
                    transaction.object_store(store)?.clear()?;
                }
                Ok(())
            })
            .await?;
            for store in STORE_OBJECT_STORES {
                self.copy_store(backup, store).await?;
            }
            Self::write_all(backup, &[STATE], |transaction| {
                transaction
                    .object_store(STATE)?
                    .put_with_key(&JsValue::TRUE, &JsValue::from_str(COMPLETE))?;
                Ok(())
            })
            .await
        })
        .await
    }

    async fn backup_exists(&self) -> Result<bool, Error> {
        self.database()?;
        let factory = factory()?;
        if exists(&factory, &backup_name(&self.connection.name)).await == Some(false) {
            return Ok(false);
        }
        self.with_backup(async |backup: &IdbDatabase| Self::copy_complete(backup).await)
            .await
    }

    async fn drop_backup(&self) -> Result<(), Error> {
        self.database()?;
        delete_database(&factory()?, &backup_name(&self.connection.name)).await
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

    fn make_backup(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.backup())
    }

    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>> {
        Box::pin(self.backup_exists())
    }

    fn remove_backup(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.drop_backup())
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
    let names = store.database()?.object_store_names();
    Ok((0..names.length())
        .filter_map(|index| names.get(index))
        .collect())
}
