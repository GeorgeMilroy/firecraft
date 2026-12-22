//! An asynchronous lock without a runtime: the store is used by one command at a time, across
//! the `await`s of its reads and writes (ARC-024), and a command that waits gives its task back.
//!
//! The lock is fair: whoever has waited longest is handed the value next, and a holder that gives
//! it back and asks again at once, as a pass that works in batches does, waits behind them.

use std::collections::VecDeque;
use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

struct Inner<T> {
    /// The value, while nobody holds it.
    value: Option<T>,
    /// Whoever waits, by waiter number, with the waker it was last polled with, first come first.
    waiters: VecDeque<(u64, Waker)>,
    /// The waiter the value was handed to and who has not taken it yet: nobody else takes it.
    handed_to: Option<u64>,
    next: u64,
}

/// A value that one holder at a time takes, and gives back when its guard is dropped, also when
/// the holder's future is dropped (a cancelled command) or unwinds.
pub(crate) struct AsyncLock<T> {
    inner: Mutex<Inner<T>>,
}

impl<T: Default> AsyncLock<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self {
            inner: Mutex::new(Inner {
                value: Some(value),
                waiters: VecDeque::new(),
                handed_to: None,
                next: 0,
            }),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner<T>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until the value is free and everybody who came before has had it, and takes it.
    pub(crate) fn lock(self: &Arc<Self>) -> Acquire<T> {
        Acquire {
            lock: Arc::clone(self),
            waiter: None,
        }
    }
}

impl<T> Inner<T> {
    /// Hands the free value to whoever has waited longest, and returns the waker to wake once the
    /// inner lock is released. With nobody waiting it is free for the next who asks.
    fn hand_over(&mut self) -> Option<Waker> {
        let (number, waker) = self.waiters.pop_front()?;
        self.handed_to = Some(number);
        Some(waker)
    }
}

/// The future of [`AsyncLock::lock`].
pub(crate) struct Acquire<T: Default> {
    lock: Arc<AsyncLock<T>>,
    waiter: Option<u64>,
}

impl<T: Default> Future for Acquire<T> {
    type Output = Held<T>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Held<T>> {
        let lock = Arc::clone(&self.lock);
        let mut inner = lock.inner();
        // The value is handed over as it is given back, so while it is free and handed to nobody,
        // nobody waits.
        if inner.handed_to == self.waiter
            && let Some(value) = inner.value.take()
        {
            inner.handed_to = None;
            self.waiter = None;
            drop(inner);
            return Poll::Ready(Held { lock, value });
        }
        match self.waiter {
            Some(waiter) => {
                if let Some(entry) = inner.waiters.iter_mut().find(|(n, _)| *n == waiter) {
                    entry.1 = context.waker().clone();
                }
            }
            None => {
                let number = inner.next;
                inner.next = inner.next.wrapping_add(1);
                inner.waiters.push_back((number, context.waker().clone()));
                drop(inner);
                self.waiter = Some(number);
            }
        }
        Poll::Pending
    }
}

impl<T: Default> Drop for Acquire<T> {
    fn drop(&mut self) {
        let Some(waiter) = self.waiter else { return };
        let next = {
            let mut inner = self.lock.inner();
            inner.waiters.retain(|(number, _)| *number != waiter);
            if inner.handed_to == Some(waiter) {
                // Handed the value and gone before taking it: the next in line has it.
                inner.handed_to = None;
                inner.hand_over()
            } else {
                None
            }
        };
        if let Some(next) = next {
            next.wake();
        }
    }
}

/// The value while it is held. Dropping it hands the value to whoever has waited longest.
pub(crate) struct Held<T: Default> {
    lock: Arc<AsyncLock<T>>,
    value: T,
}

impl<T: Default> Deref for Held<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: Default> DerefMut for Held<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

impl<T: Default> Drop for Held<T> {
    fn drop(&mut self) {
        let next = {
            let mut inner = self.lock.inner();
            inner.value = Some(std::mem::take(&mut self.value));
            inner.hand_over()
        };
        if let Some(next) = next {
            next.wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Waker};

    use firecraft_testkit::covers;

    use super::{Acquire, AsyncLock, Held};

    fn poll(waiting: &mut Acquire<u32>) -> Option<Held<u32>> {
        match Pin::new(waiting).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(held) => Some(held),
            Poll::Pending => None,
        }
    }

    /// The value goes to whoever has waited longest, never to a holder that asks again at once
    /// (ARC-024).
    #[test]
    fn the_value_is_handed_to_whoever_has_waited_longest() {
        covers!("ARC-024");
        let lock = Arc::new(AsyncLock::new(7_u32));
        let held = poll(&mut lock.lock()).unwrap();
        let (mut first, mut second) = (lock.lock(), lock.lock());
        assert!(poll(&mut first).is_none());
        assert!(poll(&mut second).is_none());
        drop(held);
        // The holder that asks again, and the second in line, wait for the first.
        let mut again = lock.lock();
        assert!(poll(&mut again).is_none());
        assert!(poll(&mut second).is_none());
        let held = poll(&mut first).unwrap();
        drop(held);
        assert!(poll(&mut again).is_none());
        let held = poll(&mut second).unwrap();
        drop(held);
        assert_eq!(*poll(&mut again).unwrap(), 7);
    }

    /// A waiter that goes, before or after the value was handed to it, holds nobody up: a
    /// cancelled command gives its place to the next.
    #[test]
    fn a_waiter_that_goes_gives_its_place_to_the_next() {
        covers!("ARC-024");
        let lock = Arc::new(AsyncLock::new(7_u32));
        let held = poll(&mut lock.lock()).unwrap();
        let (mut first, mut second, mut third) = (lock.lock(), lock.lock(), lock.lock());
        for waiting in [&mut first, &mut second, &mut third] {
            assert!(poll(waiting).is_none());
        }
        drop(first);
        drop(held);
        // Handed to the second, who goes without taking it.
        drop(second);
        let held = poll(&mut third).unwrap();
        drop(held);
        drop(third);
        // Nobody waits: free for the next who asks.
        assert!(poll(&mut lock.lock()).is_some());
    }
}
