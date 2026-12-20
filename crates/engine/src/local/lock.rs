//! An asynchronous lock without a runtime: the store is used by one command at a time, across
//! the `await`s of its reads and writes (ARC-024), and a command that waits gives its task back.

use std::collections::VecDeque;
use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

struct Inner<T> {
    /// The value, while nobody holds it.
    value: Option<T>,
    /// Whoever waits, by waiter number, with the waker it was last polled with.
    waiters: VecDeque<(u64, Waker)>,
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
                next: 0,
            }),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner<T>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until the value is free and takes it.
    pub(crate) fn lock(self: &Arc<Self>) -> Acquire<T> {
        Acquire {
            lock: Arc::clone(self),
            waiter: None,
        }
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
        if let Some(value) = inner.value.take() {
            if let Some(waiter) = self.waiter.take() {
                inner.waiters.retain(|(number, _)| *number != waiter);
            }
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
        if let Some(waiter) = self.waiter {
            self.lock
                .inner()
                .waiters
                .retain(|(number, _)| *number != waiter);
        }
    }
}

/// The value while it is held. Dropping it gives the value back and wakes whoever waits.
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
        let wakers: Vec<Waker> = {
            let mut inner = self.lock.inner();
            inner.value = Some(std::mem::take(&mut self.value));
            inner
                .waiters
                .iter()
                .map(|(_, waker)| waker.clone())
                .collect()
        };
        for waker in wakers {
            waker.wake();
        }
    }
}
