//! What the page has open in the browser's database and under the store's lock, and how the page
//! ends it when it is left (LOC-069).
//!
//! **Why.** A page that is navigated away from may be kept by the browser in its back/forward
//! cache, suspended. WebKit caches a page with open IndexedDB connections and unfinished
//! transactions (KC-432) and then neither commits nor aborts those transactions (KC-433, KC-434):
//! each holds its object stores until the page is evicted or destroyed (KC-437), and every later
//! transaction of another page of the origin whose scope overlaps it waits behind it (KC-436),
//! the next page that opens the store included. A suspended page runs no script, so nothing of
//! the adapters can end such a transaction once the page is cached.
//!
//! **What the page does.** Every connection the adapters open, every transaction they start that
//! has not ended, and every Web Lock the page holds or has asked for is recorded here (the
//! [`Page`]). The first time anything is recorded, the page's one `pagehide` listener is
//! installed, and it is kept for the page's life. `pagehide` fires before the page is cached or
//! destroyed, `persisted` or not (KC-440), and the listener, synchronously:
//!
//! 1. aborts every recorded transaction (an error of `abort()` means that it has already ended or
//!    is committing, and is ignored); WebKit sends the abort to its database server at once, or
//!    as soon as a transaction not yet started starts, even when the page is then suspended
//!    (KC-441);
//! 2. closes every recorded connection;
//! 3. lets every recorded lock go and marks its guard lost, as a takeover does, so that the
//!    engine sees a store it no longer holds;
//! 4. marks the page as left: from then on every call of the adapters fails with `store.closed`
//!    ([`crate::indexeddb::closed`]) without touching the browser, and anything recorded later is
//!    ended at once (a transaction aborted, a connection closed, a lock let go).
//!
//! A write that was in flight is then not made, exactly as when the tab is closed: a batch is
//! written whole or not at all (LOC-030), and nothing here can make a partly applied batch. The
//! listener does not try to finish any work: nothing asynchronous it started is promised to run.
//!
//! **What is the browser's part.** `pagehide` does not fire for a page left before its `load`
//! event (KC-440). WebKit does not cache such a page but destroys it (KC-439), and destroying a
//! document closes its connections on the database server, which aborts its transactions
//! (KC-445). Whether older Safari builds can leave a destroyed document's transaction open is not
//! known (KC-447, Open); nothing here can act for such a page.
//!
//! An opening that is still pending at `pagehide` (an `IDBOpenDBRequest`) cannot be cancelled.
//! When its connection comes, the page is marked left, so the connection is closed as soon as the
//! adapter sees it and the opening fails with `store.closed`. Until then that connection is open
//! in the browser with no transaction, which blocks nothing but a deletion or an upgrade of the
//! database.
//!
//! **A page shown again.** A page that comes back out of the back/forward cache (`pageshow` with
//! `persisted`) has its store closed and its lock gone; the browser app loads it again
//! ([`web::reload_when_shown_again`]), so that it opens the store anew as any start does.
//!
//! The bookkeeping is plain data, tested on desktop: the [`Page`] decides what to end and in what
//! order, and the browser calls are behind the [`Ending`] trait, which `web` implements for
//! IndexedDB and Web Locks.

use std::cell::{Cell, RefCell};

use firecraft_model::Error;

use crate::indexeddb::closed;

/// The browser calls that end what the page recorded. Each is synchronous, and none may report
/// a failure: what has already ended is left as it is.
pub trait Ending {
    /// An IndexedDB transaction.
    type Transaction: PartialEq;
    /// An IndexedDB connection.
    type Connection: PartialEq;
    /// A Web Lock held or asked for, with what lets it go and what tells its guard it is lost.
    type Lock: PartialEq;

    /// Installs the page's one `pagehide` listener, which calls [`Page::leave`].
    fn watch(&self);
    /// Starts following `transaction`, so that the page learns when it has ended
    /// ([`Page::transaction_ended`]).
    fn follow(&self, transaction: &Self::Transaction);
    /// Aborts `transaction`, ignoring an error: it has then already ended or is committing.
    fn abort(&self, transaction: &Self::Transaction);
    /// Closes `connection`.
    fn close(&self, connection: &Self::Connection);
    /// Lets `lock` go: the lock is released now if held, or at once when granted.
    fn release(&self, lock: &Self::Lock);
    /// Marks the guard of `lock` lost, as a takeover does.
    fn lose(&self, lock: &Self::Lock);
}

/// What the page has open, and whether it was left.
struct Record<T, C, L> {
    left: bool,
    transactions: Vec<T>,
    connections: Vec<C>,
    locks: Vec<L>,
}

/// What `pagehide` ends, in the order it is ended.
struct Departure<T, C, L> {
    transactions: Vec<T>,
    connections: Vec<C>,
    locks: Vec<L>,
}

/// What this page has open in the browser's database and under the store's lock (see the module
/// documentation), with the browser calls that end it.
pub struct Page<E: Ending> {
    ending: E,
    record: RefCell<Record<E::Transaction, E::Connection, E::Lock>>,
    watching: Cell<bool>,
}

impl<E: Ending> Page<E> {
    /// A page that has recorded nothing and has not been left; nothing is installed yet.
    pub const fn new(ending: E) -> Self {
        Self {
            ending,
            record: RefCell::new(Record {
                left: false,
                transactions: Vec::new(),
                connections: Vec::new(),
                locks: Vec::new(),
            }),
            watching: Cell::new(false),
        }
    }

    /// Whether the page was left.
    pub fn is_left(&self) -> bool {
        self.record.borrow().left
    }

    /// Fails with `store.closed` once the page was left; every call of the adapters asks this
    /// before it touches the browser.
    ///
    /// # Errors
    ///
    /// `store.closed` once the page was left.
    pub fn check(&self) -> Result<(), Error> {
        if self.is_left() {
            Err(closed())
        } else {
            Ok(())
        }
    }

    /// The listener is installed the first time anything is recorded, and only then.
    fn watched(&self) {
        if !self.watching.replace(true) {
            self.ending.watch();
        }
    }

    /// Records `transaction`, which the adapters have just started, until it ends. On a page
    /// that was left it is aborted at once instead.
    ///
    /// # Errors
    ///
    /// `store.closed` when the page was left.
    pub fn transaction(&self, transaction: E::Transaction) -> Result<(), Error> {
        if self.is_left() {
            self.ending.abort(&transaction);
            return Err(closed());
        }
        self.ending.follow(&transaction);
        self.record.borrow_mut().transactions.push(transaction);
        self.watched();
        Ok(())
    }

    /// `transaction` has completed or aborted: it is no longer the page's to end.
    pub fn transaction_ended(&self, transaction: &E::Transaction) {
        let mut record = self.record.borrow_mut();
        if let Some(index) = record.transactions.iter().position(|t| t == transaction) {
            record.transactions.remove(index);
        }
    }

    /// Records `connection`, which an opening has just given, until the adapters close it. On a
    /// page that was left it is closed at once instead, and the opening fails.
    ///
    /// # Errors
    ///
    /// `store.closed` when the page was left.
    pub fn connection(&self, connection: E::Connection) -> Result<(), Error> {
        if self.is_left() {
            self.ending.close(&connection);
            return Err(closed());
        }
        self.record.borrow_mut().connections.push(connection);
        self.watched();
        Ok(())
    }

    /// Closes `connection` and forgets it: the adapters close every connection through this.
    pub fn close(&self, connection: &E::Connection) {
        {
            let mut record = self.record.borrow_mut();
            if let Some(index) = record.connections.iter().position(|c| c == connection) {
                record.connections.remove(index);
            }
        }
        self.ending.close(connection);
    }

    /// Records `lock`, asked for or held, until its guard lets it go. On a page that was left it
    /// is let go at once instead.
    ///
    /// # Errors
    ///
    /// `store.closed` when the page was left.
    pub fn lock(&self, lock: E::Lock) -> Result<(), Error> {
        if self.is_left() {
            self.ending.release(&lock);
            return Err(closed());
        }
        self.record.borrow_mut().locks.push(lock);
        self.watched();
        Ok(())
    }

    /// Lets `lock` go and forgets it, without marking its guard lost: the guard is dropped, or
    /// the lock was not granted.
    pub fn let_go(&self, lock: &E::Lock) {
        {
            let mut record = self.record.borrow_mut();
            if let Some(index) = record.locks.iter().position(|l| l == lock) {
                record.locks.remove(index);
            }
        }
        self.ending.release(lock);
    }

    /// What `pagehide` does: marks the page left and ends everything recorded, transactions
    /// first, then connections, then locks. A second call finds nothing left to end.
    pub fn leave(&self) {
        // Taken out first, so that no browser call runs while the record is borrowed.
        let departure = {
            let mut record = self.record.borrow_mut();
            record.left = true;
            Departure {
                transactions: std::mem::take(&mut record.transactions),
                connections: std::mem::take(&mut record.connections),
                locks: std::mem::take(&mut record.locks),
            }
        };
        for transaction in &departure.transactions {
            self.ending.abort(transaction);
        }
        for connection in &departure.connections {
            self.ending.close(connection);
        }
        for lock in &departure.locks {
            self.ending.release(lock);
            self.ending.lose(lock);
        }
    }
}

/// A lock asked for and not granted yet. Dropped before it was granted, it lets the lock go: the
/// request is then the browser's alone, and what it grants would stay with nobody.
pub struct Asked<F: FnOnce()> {
    let_go: Option<F>,
}

impl<F: FnOnce()> Asked<F> {
    /// `let_go` lets the lock go, now if it is held, or at once when it is granted.
    pub const fn new(let_go: F) -> Self {
        Self {
            let_go: Some(let_go),
        }
    }

    /// The lock has its guard, which lets it go from now on.
    pub fn granted(mut self) {
        self.let_go = None;
    }
}

impl<F: FnOnce()> Drop for Asked<F> {
    fn drop(&mut self) {
        if let Some(let_go) = self.let_go.take() {
            let_go();
        }
    }
}

/// What a page shown (`pageshow`) does: one that must load again ([`reloads_when_shown`]) first
/// takes back its request to confirm leaving, which would let the user keep a page whose store is
/// closed, and then loads.
pub fn shown(persisted: bool, withdraw: impl FnOnce(), reload: impl FnOnce()) {
    if reloads_when_shown(persisted) {
        withdraw();
        reload();
    }
}

/// Whether a page shown again (`pageshow`) must load again: when it comes out of the
/// back/forward cache (`persisted`), its store was closed and its lock let go when it was left.
#[must_use]
pub const fn reloads_when_shown(persisted: bool) -> bool {
    persisted
}

#[cfg(target_arch = "wasm32")]
pub mod web {
    //! The page's record on IndexedDB and Web Locks, one for the page's one thread, and the
    //! listeners of `pagehide` and `pageshow`.

    use std::cell::Cell;
    use std::rc::Rc;

    use firecraft_model::Error;
    use js_sys::Function;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::{Event, IdbDatabase, IdbTransaction, PageTransitionEvent};

    use super::{Ending, Page, shown as shown_again};

    /// A Web Lock asked for or held: the function that resolves the promise the lock's callback
    /// returned (which lets the lock go), the one that resolves the guard's `lost` promise, and
    /// the guard's flag. Two are the same lock when they share the flag.
    #[derive(Clone)]
    pub(crate) struct HeldLock {
        pub(crate) release: Function,
        pub(crate) lose: Function,
        pub(crate) lost: Rc<Cell<bool>>,
    }

    impl PartialEq for HeldLock {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.lost, &other.lost)
        }
    }

    /// The browser's side of the record.
    struct Browser {
        /// Called with the `complete` or `abort` event of a recorded transaction.
        ended: Closure<dyn FnMut(Event)>,
        /// The page's one `pagehide` listener.
        left: Closure<dyn FnMut(Event)>,
    }

    impl Browser {
        fn new() -> Self {
            Self {
                ended: Closure::new(|event: Event| {
                    if let Some(target) = event.target() {
                        let transaction: IdbTransaction = target.unchecked_into();
                        PAGE.with(|page| page.transaction_ended(&transaction));
                    }
                }),
                left: Closure::new(|_event: Event| PAGE.with(Page::leave)),
            }
        }
    }

    impl Ending for Browser {
        type Transaction = IdbTransaction;
        type Connection = IdbDatabase;
        type Lock = HeldLock;

        fn watch(&self) {
            if let Some(window) = web_sys::window() {
                let _ = window.add_event_listener_with_callback(
                    "pagehide",
                    self.left.as_ref().unchecked_ref(),
                );
            }
        }

        fn follow(&self, transaction: &IdbTransaction) {
            // A listener of its own, so that the adapters' `oncomplete` and `onabort`, which they
            // set and clear, are not disturbed.
            let ended: &Function = self.ended.as_ref().unchecked_ref();
            let _ = transaction.add_event_listener_with_callback("complete", ended);
            let _ = transaction.add_event_listener_with_callback("abort", ended);
        }

        fn abort(&self, transaction: &IdbTransaction) {
            let _ = transaction.abort();
        }

        fn close(&self, connection: &IdbDatabase) {
            connection.close();
        }

        fn release(&self, lock: &HeldLock) {
            let _ = lock.release.call0(&JsValue::NULL);
        }

        fn lose(&self, lock: &HeldLock) {
            lock.lost.set(true);
            let _ = lock.lose.call0(&JsValue::NULL);
        }
    }

    thread_local! {
        /// The page's record: the page has one thread.
        static PAGE: Page<Browser> = Page::new(Browser::new());
        /// The `pageshow` listener, once installed.
        static SHOWN: Cell<bool> = const { Cell::new(false) };
    }

    /// Fails with `store.closed` once the page was left.
    pub(crate) fn check() -> Result<(), Error> {
        PAGE.with(Page::check)
    }

    /// Whether the page was left (`pagehide` came).
    #[must_use]
    pub fn is_left() -> bool {
        PAGE.with(Page::is_left)
    }

    /// Records a transaction the adapters have just started.
    pub(crate) fn transaction(transaction: &IdbTransaction) -> Result<(), Error> {
        PAGE.with(|page| page.transaction(transaction.clone()))
    }

    /// Records a connection an opening has just given; on a page that was left it is closed.
    pub(crate) fn connection(connection: &IdbDatabase) -> Result<(), Error> {
        PAGE.with(|page| page.connection(connection.clone()))
    }

    /// Closes a connection of the adapters and forgets it.
    pub(crate) fn close(connection: &IdbDatabase) {
        PAGE.with(|page| page.close(connection));
    }

    /// Records a lock asked for; on a page that was left it is let go.
    pub(crate) fn lock(lock: HeldLock) -> Result<(), Error> {
        PAGE.with(|page| page.lock(lock))
    }

    /// Lets a lock go and forgets it, without marking its guard lost.
    pub(crate) fn let_go(lock: &HeldLock) {
        PAGE.with(|page| page.let_go(lock));
    }

    /// Makes the page load again when it is shown again out of the back/forward cache (`pageshow`
    /// with `persisted`): its store was closed and its lock let go when it was left, and a new
    /// document opens the store as any start does. Nothing else runs between the event and the
    /// reload. Installed once; a later call does nothing.
    pub fn reload_when_shown_again() {
        if SHOWN.with(|shown| shown.replace(true)) {
            return;
        }
        let Some(window) = web_sys::window() else {
            return;
        };
        let shown = Closure::<dyn FnMut(Event)>::new(|event: Event| {
            let persisted = event
                .dyn_ref::<PageTransitionEvent>()
                .is_some_and(PageTransitionEvent::persisted);
            shown_again(persisted, crate::unsaved::web::withdraw_for_good, || {
                if let Some(window) = web_sys::window() {
                    let _ = window.location().reload();
                }
            });
        });
        let _ = window.add_event_listener_with_callback("pageshow", shown.as_ref().unchecked_ref());
        // The listener is kept for the page's life.
        shown.forget();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::{Asked, Ending, Page, reloads_when_shown, shown};
    use firecraft_testkit::covers;

    #[test]
    fn a_page_that_loads_again_takes_its_request_to_confirm_leaving_back_first() {
        covers!("LOC-069");
        let calls = Calls::default();
        let show = |persisted| {
            shown(
                persisted,
                || calls.push(String::from("withdraw")),
                || calls.push(String::from("reload")),
            );
        };
        show(false);
        assert!(calls.take().is_empty(), "a page just loaded stays");
        show(true);
        assert_eq!(calls.take(), ["withdraw", "reload"]);
    }

    #[test]
    fn a_lock_asked_for_is_let_go_unless_it_has_a_guard() {
        covers!("ARC-045");
        let calls = Calls::default();
        let page = Page::new(calls.clone());
        page.lock("dropped").unwrap();
        page.lock("granted").unwrap();
        calls.take();
        drop(Asked::new(|| page.let_go(&"dropped")));
        Asked::new(|| page.let_go(&"granted")).granted();
        assert_eq!(calls.take(), ["release dropped"]);
    }

    /// The browser calls, in the order they were made.
    #[derive(Clone, Default)]
    struct Calls(Rc<RefCell<Vec<String>>>);

    impl Calls {
        fn push(&self, call: String) {
            self.0.borrow_mut().push(call);
        }

        fn take(&self) -> Vec<String> {
            self.0.take()
        }
    }

    impl Ending for Calls {
        type Transaction = &'static str;
        type Connection = &'static str;
        type Lock = &'static str;

        fn watch(&self) {
            self.push(String::from("watch"));
        }

        fn follow(&self, transaction: &&'static str) {
            self.push(format!("follow {transaction}"));
        }

        fn abort(&self, transaction: &&'static str) {
            self.push(format!("abort {transaction}"));
        }

        fn close(&self, connection: &&'static str) {
            self.push(format!("close {connection}"));
        }

        fn release(&self, lock: &&'static str) {
            self.push(format!("release {lock}"));
        }

        fn lose(&self, lock: &&'static str) {
            self.push(format!("lose {lock}"));
        }
    }

    fn fresh() -> (Page<Calls>, Calls) {
        let calls = Calls::default();
        (Page::new(calls.clone()), calls)
    }

    #[test]
    fn leaving_aborts_every_transaction_then_closes_every_connection_then_lets_every_lock_go() {
        // The order of the listener: nothing may still hold an object store once the
        // connections close, and the lock goes last, so that a page that takes the store finds
        // no transaction of this one in its way.
        covers!("LOC-069");
        let (page, calls) = fresh();
        page.lock("store lock").unwrap();
        page.connection("records connection").unwrap();
        page.transaction("write").unwrap();
        page.connection("keys connection").unwrap();
        page.transaction("read").unwrap();
        calls.take();
        page.leave();
        assert_eq!(
            calls.take(),
            [
                "abort write",
                "abort read",
                "close records connection",
                "close keys connection",
                "release store lock",
                "lose store lock",
            ]
        );
        assert!(page.is_left());
    }

    #[test]
    fn the_listener_is_installed_the_first_time_anything_is_recorded_and_only_then() {
        covers!("LOC-069");
        let (page, calls) = fresh();
        page.check().unwrap();
        assert!(calls.take().is_empty(), "a check alone installs nothing");
        page.transaction("first").unwrap();
        assert_eq!(calls.take(), ["follow first", "watch"]);
        page.connection("connection").unwrap();
        page.lock("lock").unwrap();
        page.transaction("second").unwrap();
        assert_eq!(calls.take(), ["follow second"]);
        // A connection or a lock recorded first installs it as well.
        let (page, calls) = fresh();
        page.connection("connection").unwrap();
        assert_eq!(calls.take(), ["watch"]);
        let (page, calls) = page_with(|page| page.lock("lock"));
        assert_eq!(calls.take(), ["watch"]);
        assert!(!page.is_left());
    }

    fn page_with(
        record: impl FnOnce(&Page<Calls>) -> Result<(), firecraft_model::Error>,
    ) -> (Page<Calls>, Calls) {
        let (page, calls) = fresh();
        record(&page).unwrap();
        (page, calls)
    }

    #[test]
    fn a_transaction_that_ended_is_not_aborted_and_a_connection_closed_is_not_closed_again() {
        covers!("LOC-069");
        let (page, calls) = fresh();
        page.connection("connection").unwrap();
        page.transaction("committed").unwrap();
        page.transaction("aborted").unwrap();
        page.transaction("in flight").unwrap();
        page.transaction_ended(&"committed");
        page.transaction_ended(&"aborted");
        page.close(&"connection");
        calls.take();
        page.leave();
        assert_eq!(calls.take(), ["abort in flight"]);
    }

    #[test]
    fn a_lock_its_guard_let_go_is_not_let_go_again_nor_marked_lost() {
        covers!("LOC-069");
        let (page, calls) = fresh();
        page.lock("dropped").unwrap();
        page.lock("held").unwrap();
        page.let_go(&"dropped");
        assert_eq!(calls.take(), ["watch", "release dropped"]);
        page.leave();
        assert_eq!(calls.take(), ["release held", "lose held"]);
    }

    #[test]
    fn leaving_twice_ends_nothing_the_second_time() {
        covers!("LOC-069");
        let (page, calls) = fresh();
        page.transaction("write").unwrap();
        page.connection("connection").unwrap();
        page.lock("lock").unwrap();
        page.leave();
        calls.take();
        page.leave();
        assert!(calls.take().is_empty());
        assert!(page.is_left());
    }

    #[test]
    fn after_leaving_every_call_fails_with_store_closed_and_what_comes_late_is_ended_at_once() {
        // An opening still pending at `pagehide` cannot be cancelled: the connection it gives
        // later is closed as soon as the adapter sees it, and the opening fails. The same for a
        // transaction or a lock that reaches the record after the page was left.
        covers!("LOC-069");
        let (page, calls) = fresh();
        page.leave();
        assert_eq!(page.check().unwrap_err().code().as_str(), "store.closed");
        let late = page.connection("late connection").unwrap_err();
        assert_eq!(late.code().as_str(), "store.closed");
        let late = page.transaction("late transaction").unwrap_err();
        assert_eq!(late.code().as_str(), "store.closed");
        let late = page.lock("late lock").unwrap_err();
        assert_eq!(late.code().as_str(), "store.closed");
        assert_eq!(
            calls.take(),
            [
                "close late connection",
                "abort late transaction",
                "release late lock"
            ]
        );
        // Nothing late is kept: leaving again ends nothing.
        page.leave();
        assert!(calls.take().is_empty());
    }

    #[test]
    fn a_page_shown_again_out_of_the_cache_loads_again_and_a_first_showing_does_not() {
        covers!("LOC-069");
        assert!(reloads_when_shown(true));
        assert!(!reloads_when_shown(false));
    }
}
