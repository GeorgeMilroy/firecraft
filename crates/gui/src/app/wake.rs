//! How the engine, on whatever thread its task runs, asks the interface to look again (ARC-040).

use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

use firecraft_engine::Notify;

#[derive(Debug, Default)]
struct State {
    asked: bool,
    waiting: Option<Waker>,
}

/// Given to the engine as what it notifies and to the [`AppView`](super::AppView) that waits
/// for it. Notifications that come before the view looks again are one.
#[derive(Clone, Debug, Default)]
pub struct Wake(Arc<Mutex<State>>);

impl Wake {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// What to give the engine.
    #[must_use]
    pub fn notify(&self) -> Arc<dyn Notify> {
        let wake = self.clone();
        Arc::new(move || wake.ring())
    }

    fn ring(&self) {
        let waiting = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            state.asked = true;
            state.waiting.take()
        };
        // Outside the lock: waking may run code that rings again.
        if let Some(waker) = waiting {
            waker.wake();
        }
    }

    /// Ends when the engine has asked since the last time this ended.
    pub const fn rung(&self) -> Rung<'_> {
        Rung(self)
    }
}

/// See [`Wake::rung`].
pub struct Rung<'a>(&'a Wake);

impl Future for Rung<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let mut state = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        if std::mem::take(&mut state.asked) {
            Poll::Ready(())
        } else {
            state.waiting = Some(context.waker().clone());
            Poll::Pending
        }
    }
}
