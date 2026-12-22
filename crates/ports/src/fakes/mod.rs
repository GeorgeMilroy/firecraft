//! In-memory fakes of every port (ARC-020), for deterministic tests (QA-060).
//!
//! Compiled only for this crate's own tests and behind the `fakes` feature, which other crates
//! enable in their `[dev-dependencies]` alone, so that no release build contains a fake (ARC-091).
//!
//! Every fake is deterministic: no real time, no sleeping, no threads, no network, no file
//! system. Clones of a fake share its state, so a test can keep one handle and give another to
//! the code under test. Each fake that can fail has a [`Faults`] handle: queue an error for a
//! named operation and the next call of that operation returns it.
//!
//! The fakes of `KeyProtector` and `Signer` imitate the contract, not the cryptography: their
//! output is reversible by anyone and must never protect anything real.

mod clock;
mod files;
mod http;
mod keys;
mod kv;
mod locators;
mod log;
mod spawner;
mod system;
mod vault;

use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Wake, Waker};

use firecraft_model::Error;

pub use clock::{FakeClock, FakeRandom};
pub use files::{FakeFilePicker, FakeFileSink, FakeFileSource, SinkContents};
pub use http::{FakeHttpClient, ScriptedResponse};
pub use keys::{FakeKeyProtector, FakeSigner};
pub use kv::FakeKvStore;
pub use locators::FakeHubLocators;
pub use log::FakeLogSink;
pub use spawner::FakeSpawner;
pub use system::{
    FakeConnection, FakeInstanceLock, FakeLocalListener, FakeOpener, FakeProcess, FakeTimeFormat,
};
pub use vault::FakeVault;

/// Errors queued for named operations of a fake.
#[derive(Clone, Debug, Default)]
pub struct Faults {
    queued: Arc<Mutex<Vec<(&'static str, Error)>>>,
}

impl Faults {
    /// Makes the next call of `operation` fail with `error`. Several errors for one operation are
    /// returned in the order queued.
    pub fn fail_next(&self, operation: &'static str, error: Error) {
        lock(&self.queued).push((operation, error));
    }

    /// The next queued error for `operation`, removing it.
    pub(crate) fn take(&self, operation: &str) -> Option<Error> {
        let mut queued = lock(&self.queued);
        let position = queued.iter().position(|(name, _)| *name == operation)?;
        Some(queued.remove(position).1)
    }

    /// How many errors are still queued.
    #[must_use]
    pub fn pending(&self) -> usize {
        lock(&self.queued).len()
    }
}

/// Locks a fake's state. A test that panicked while holding the lock has already failed, so the
/// poisoned state is used as it is rather than failing every later call too.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Records that a waker was used.
#[derive(Default)]
pub(crate) struct WakeFlag(AtomicBool);

impl WakeFlag {
    pub(crate) fn take(&self) -> bool {
        self.0.swap(false, Ordering::SeqCst)
    }

    pub(crate) fn set(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Wake for WakeFlag {
    fn wake(self: Arc<Self>) {
        self.set();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.set();
    }
}

/// How often [`block_on`] polls a future that keeps waking itself before giving up.
const MAX_POLLS: usize = 10_000;

/// Runs `future` on the current thread until it completes, without a runtime. Returns `None` if
/// it waits for something that only another task or the test could provide: a deterministic test
/// then fails instead of hanging. The fakes complete without waiting, so a future built on them
/// alone always finishes.
pub fn block_on<F: Future>(future: F) -> Option<F::Output> {
    let flag = Arc::new(WakeFlag::default());
    let waker = Waker::from(Arc::clone(&flag));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    for _ in 0..MAX_POLLS {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return Some(output),
            Poll::Pending => {
                if !flag.take() {
                    return None;
                }
            }
        }
    }
    None
}

/// 64-bit FNV-1a, the fakes' stand-in for a keyed function. Not cryptographic.
pub(crate) fn fnv1a(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.iter().chain(&[0xff]) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::{Faults, block_on, fnv1a};
    use firecraft_model::{Category, Error, error_code};
    use firecraft_testkit::covers;

    #[test]
    fn faults_are_returned_once_in_order_per_operation() {
        covers!("ARC-020");
        let faults = Faults::default();
        let first = Error::new(Category::Network, error_code!("test.first"));
        let second = Error::new(Category::Quota, error_code!("test.second"));
        faults.fail_next("send", first.clone());
        faults.fail_next("other", second.clone());
        faults.fail_next("send", second.clone());
        assert_eq!(faults.pending(), 3);
        assert_eq!(faults.take("send"), Some(first));
        assert_eq!(faults.take("send"), Some(second.clone()));
        assert_eq!(faults.take("send"), None);
        assert_eq!(faults.take("other"), Some(second));
        assert_eq!(faults.pending(), 0);
    }

    #[test]
    fn block_on_returns_none_for_a_future_that_never_wakes() {
        covers!("QA-060");
        assert_eq!(block_on(async { 7 }), Some(7));
        assert_eq!(block_on(std::future::pending::<()>()), None);
    }

    #[test]
    fn fnv_separates_parts() {
        covers!("ARC-020");
        assert_ne!(fnv1a(&[b"ab", b"c"]), fnv1a(&[b"a", b"bc"]));
        assert_eq!(fnv1a(&[b"x"]), fnv1a(&[b"x"]));
    }
}
