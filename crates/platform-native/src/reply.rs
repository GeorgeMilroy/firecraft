//! The answer of a job run on a thread of its own, as a future: the store's thread and the log's
//! writer thread hand their answers back through it.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use firecraft_model::Error;

/// Where the answer to one job lands.
struct Slot<T> {
    answer: Option<Result<T, Error>>,
    waker: Option<Waker>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The sending side of a [`Reply`]. Dropped without an answer, because the job panicked or was
/// never run, it answers with its fallback error, so that no caller waits for ever.
pub(crate) struct Answer<T> {
    slot: Option<Arc<Mutex<Slot<T>>>>,
    fallback: fn() -> Error,
}

impl<T> Answer<T> {
    pub(crate) fn send(mut self, answer: Result<T, Error>) {
        if let Some(slot) = self.slot.take() {
            fill(&slot, answer);
        }
    }
}

impl<T> Drop for Answer<T> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            fill(&slot, Err((self.fallback)()));
        }
    }
}

fn fill<T>(slot: &Mutex<Slot<T>>, answer: Result<T, Error>) {
    let waker = {
        let mut slot = lock(slot);
        slot.answer = Some(answer);
        slot.waker.take()
    };
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// The future of one job's answer.
pub(crate) struct Reply<T>(Arc<Mutex<Slot<T>>>);

impl<T> Future for Reply<T> {
    type Output = Result<T, Error>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut slot = lock(&self.0);
        match slot.answer.take() {
            Some(answer) => Poll::Ready(answer),
            None => {
                slot.waker = Some(context.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// A new answer and its future; `fallback` is the error of an answer dropped unsent.
pub(crate) fn reply<T>(fallback: fn() -> Error) -> (Answer<T>, Reply<T>) {
    let slot = Arc::new(Mutex::new(Slot {
        answer: None,
        waker: None,
    }));
    (
        Answer {
            slot: Some(Arc::clone(&slot)),
            fallback,
        },
        Reply(slot),
    )
}
