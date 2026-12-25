//! The `InstanceLock` port on the Web Locks API (ARC-045, LOC-031, KC-342). Compiled for `wasm32`
//! only.
//!
//! The tab that writes to the store holds the exclusive Web Lock [`LOCK_NAME`]. A lock is held
//! for as long as the promise its callback returns is pending; the guard resolves that promise
//! when it is dropped, and the browser releases the lock of a tab that closes (KC-342; of a tab
//! whose process is killed, KC-343, Open).
//!
//! - [`WebInstanceLock::try_acquire`] (the port) asks with `ifAvailable`, so that a second tab is
//!   told at once that another holds the store.
//! - [`WebInstanceLock::take_over`] asks with `steal`, for the second tab that the user lets take
//!   the store over (ARC-045). The browser releases the first tab's lock and rejects its request
//!   with `AbortError`; that tab's guard then reports [`WebInstanceGuard::is_lost`], and the
//!   futures of its [`InstanceGuard::lost`] complete, on the same rejection. The lock alone
//!   cannot stop a write the first tab already has in flight: the epoch fence of the store does
//!   (ARC-045, `Fencing::Epoch` in the store crate), through the `KvStore` precondition.
//!
//! A browser without Web Locks (a page that is not a secure context, KC-344, or an old browser)
//! has no way to show that one tab alone writes, so both calls fail with
//! `store.locks_unavailable` and the tab writes nothing.
//!
//! **The page left (LOC-069).** Every lock asked for is recorded by [`crate::leaving`] from the
//! request on, until its guard is dropped or it is refused. When the page is left, its
//! `pagehide` listener lets the lock go and marks the guard lost, as a takeover does: a request
//! still waiting is then let go as soon as it is granted, and fails with `store.closed`. A held
//! lock does not keep a page out of WebKit's back/forward cache (KC-443), so the page lets its
//! locks go itself rather than leave that to the browser.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use firecraft_model::Error;
use firecraft_ports::{BoxFuture, InstanceGuard, InstanceLock};
use js_sys::futures::JsFuture;
use js_sys::{Function, Object, Promise, Reflect};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

use crate::indexeddb::{LOCK_NAME, closed, engine_failed, locks_unavailable};
use crate::leaving::Asked;
use crate::leaving::web::{self as leaving, HeldLock};

/// The browser's `navigator.locks`, read through `Reflect` because the bindings offer it only as
/// an unstable interface.
fn lock_manager() -> Result<JsValue, Error> {
    let navigator = web_sys::window().ok_or_else(locks_unavailable)?.navigator();
    let locks = Reflect::get(&navigator, &"locks".into()).map_err(|_| locks_unavailable())?;
    if locks.is_undefined() || locks.is_null() {
        Err(locks_unavailable())
    } else {
        Ok(locks)
    }
}

/// A promise, the function that resolves it and the one that rejects it.
fn pending() -> Result<(Promise, Function, Function), Error> {
    let resolver: Rc<RefCell<Option<(Function, Function)>>> = Rc::new(RefCell::new(None));
    let keep = Rc::clone(&resolver);
    let promise = Promise::new(&mut |resolve, reject| {
        keep.replace(Some((resolve, reject)));
    });
    // The executor runs before `Promise::new` returns, so the functions are there.
    let (resolve, reject) = resolver.take().ok_or_else(engine_failed)?;
    Ok((promise, resolve, reject))
}

/// The Web Lock of the one tab that writes to the store.
#[derive(Clone, Debug)]
pub struct WebInstanceLock {
    name: String,
}

impl Default for WebInstanceLock {
    fn default() -> Self {
        Self::new()
    }
}

impl WebInstanceLock {
    /// The lock of the store, [`LOCK_NAME`].
    #[must_use]
    pub fn new() -> Self {
        Self::named(LOCK_NAME)
    }

    /// A lock of another name: for tests, which each need one of their own.
    #[must_use]
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
        }
    }

    /// The lock if no other tab holds it, without waiting; `None` if another does.
    ///
    /// # Errors
    ///
    /// `store.locks_unavailable` when the browser offers no Web Locks.
    pub async fn acquire(&self) -> Result<Option<WebInstanceGuard>, Error> {
        self.request(false).await
    }

    /// The lock, taken from the tab that holds it, whose guard then reports that it is lost.
    ///
    /// # Errors
    ///
    /// `store.locks_unavailable` when the browser offers no Web Locks.
    pub async fn take_over(&self) -> Result<WebInstanceGuard, Error> {
        self.request(true).await?.ok_or_else(engine_failed)
    }

    async fn request(&self, steal: bool) -> Result<Option<WebInstanceGuard>, Error> {
        leaving::check()?;
        let locks = lock_manager()?;
        let request: Function = Reflect::get(&locks, &"request".into())
            .map_err(|_| locks_unavailable())?
            .dyn_into()
            .map_err(|_| locks_unavailable())?;
        let options = Object::new();
        // `ifAvailable` and `steal` together are refused (KC-342), so exactly one is set.
        let option = if steal { "steal" } else { "ifAvailable" };
        Reflect::set(&options, &option.into(), &JsValue::TRUE).map_err(|_| engine_failed())?;
        Reflect::set(&options, &"mode".into(), &"exclusive".into()).map_err(|_| engine_failed())?;
        let (granted, grant, refuse) = pending()?;
        let (held, release, _) = pending()?;
        let (lost_promise, lose, _) = pending()?;
        let lost = Rc::new(Cell::new(false));
        // Recorded before the request, so that a page left while it waits lets it go at once
        // when it is granted (the callback then returns a promise already resolved).
        let entry = HeldLock {
            release,
            lose,
            lost: Rc::clone(&lost),
        };
        leaving::lock(entry.clone())?;
        // Until the guard is made, every end of this lets the lock go, also when the opening that
        // waits here is dropped: a lock granted afterwards would be nobody's.
        let recorded = entry.clone();
        let asked = Asked::new(move || leaving::let_go(&recorded));
        let answered = grant.clone();
        // Called once by the browser with the lock, or with `null` when another tab holds it.
        let callback = Closure::once_into_js(move |lock: JsValue| -> JsValue {
            if lock.is_null() {
                let _ = answered.call1(&JsValue::NULL, &JsValue::FALSE);
                JsValue::UNDEFINED
            } else {
                let _ = answered.call1(&JsValue::NULL, &JsValue::TRUE);
                held.into()
            }
        });
        let outcome: Promise = request
            .call3(&locks, &JsValue::from_str(&self.name), &options, &callback)
            .map_err(|_| engine_failed())
            .and_then(|outcome| outcome.dyn_into().map_err(|_| engine_failed()))?;
        // A request the browser refuses, or a lock taken by another tab, rejects the request's
        // promise: before the lock was granted, the wait ends with an error; after, the guard
        // learns that the lock is lost, and every future of `lost` completes.
        let losing = Rc::clone(&lost);
        let lose = entry.lose.clone();
        let on_rejected = Closure::once_into_js(move |reason: JsValue| {
            losing.set(true);
            let _ = lose.call0(&JsValue::NULL);
            let _ = refuse.call1(&JsValue::NULL, &reason);
        });
        Reflect::get(&outcome, &"catch".into())
            .map_err(|_| engine_failed())
            .and_then(|catch| catch.dyn_into::<Function>().map_err(|_| engine_failed()))
            .and_then(|catch| {
                catch
                    .call1(&outcome, &on_rejected)
                    .map_err(|_| engine_failed())
            })?;
        match JsFuture::from(granted).await {
            Ok(granted) if granted.as_bool() == Some(true) => {}
            Ok(_) => return Ok(None),
            Err(_) => return Err(engine_failed()),
        }
        if leaving::is_left() {
            // The page was left while the request waited: the lock was let go already.
            return Err(closed());
        }
        asked.granted();
        Ok(Some(WebInstanceGuard {
            entry,
            lost,
            lost_promise,
        }))
    }
}

impl InstanceLock for WebInstanceLock {
    fn try_acquire(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        Box::pin(async move {
            Ok(self
                .acquire()
                .await?
                .map(|guard| Box::new(guard) as Box<dyn InstanceGuard>))
        })
    }
}

/// The held lock. Dropping it releases the lock.
pub struct WebInstanceGuard {
    /// What lets the lock go, as the page's record keeps it.
    entry: HeldLock,
    lost: Rc<Cell<bool>>,
    /// Resolved when the lock is taken over, never otherwise.
    lost_promise: Promise,
}

impl WebInstanceGuard {
    /// Whether another tab took the lock over: this tab no longer holds the store, and must stop
    /// writing (ARC-045).
    #[must_use]
    pub fn is_lost(&self) -> bool {
        self.lost.get()
    }
}

impl std::fmt::Debug for WebInstanceGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebInstanceGuard")
            .field("lost", &self.lost.get())
            .finish_non_exhaustive()
    }
}

impl Drop for WebInstanceGuard {
    fn drop(&mut self) {
        leaving::let_go(&self.entry);
    }
}

impl InstanceGuard for WebInstanceGuard {
    /// Completes once another tab took the lock over. Each call waits on the same promise, which
    /// a later call finds already resolved; dropping the future leaves the promise as it is. A
    /// promise answers a turn later at the earliest, so a loss already known is told by the flag.
    fn lost(&self) -> BoxFuture<'static, ()> {
        let known = Rc::clone(&self.lost);
        let lost = JsFuture::from(self.lost_promise.clone());
        Box::pin(async move {
            if known.get() {
                return;
            }
            // The promise is only ever resolved.
            let _ = lost.await;
        })
    }
}
