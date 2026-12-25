//! Work on the store that whoever waits for it may leave without ending it (ARC-037, ARC-045).
//!
//! A command that is cancelled is dropped at whatever `await` it has reached. The opening of the
//! store must not go with it: an adapter may have a call under way that nothing can take back, a
//! keychain write or an opening of the store's file on a thread of its own, and an opening begun
//! beside it would meet what that call does later. So the opening keeps the slot until it ends,
//! and the next use of the store waits for the same one.
//!
//! The one who waits runs the work itself, so that it needs no task of its own to go forward, and
//! hands it to the spawner only when it is dropped.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use firecraft_ports::{BoxFuture, MaybeSend, Spawner};

/// Work that goes on, on a task of `spawner`, when this is dropped before it ended. Where the
/// spawner takes no task, or drops it, as when the program ends, the work is dropped.
pub(super) struct Lasting<T: MaybeSend + 'static> {
    /// `None` once it ended, and while it is polled: work that panicked is not taken up again.
    work: Option<BoxFuture<'static, T>>,
    spawner: Arc<dyn Spawner>,
    alone: Arc<AtomicBool>,
}

impl<T: MaybeSend + 'static> Lasting<T> {
    /// `work`; `alone` is set while it goes on with nobody waiting for it.
    pub(super) fn new(
        work: BoxFuture<'static, T>,
        spawner: Arc<dyn Spawner>,
        alone: Arc<AtomicBool>,
    ) -> Self {
        Self {
            work: Some(work),
            spawner,
            alone,
        }
    }
}

impl<T: MaybeSend + 'static> Future for Lasting<T> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<T> {
        let Some(mut work) = self.work.take() else {
            return Poll::Pending;
        };
        let polled = work.as_mut().poll(context);
        if polled.is_pending() {
            self.work = Some(work);
        }
        polled
    }
}

impl<T: MaybeSend + 'static> Drop for Lasting<T> {
    fn drop(&mut self) {
        let Some(work) = self.work.take() else {
            return;
        };
        let alone = Alone::begins(&self.alone);
        let _ = self.spawner.spawn(Box::pin(async move {
            let _alone = alone;
            drop(work.await);
        }));
    }
}

/// Says that work goes on alone, until this is dropped.
struct Alone(Arc<AtomicBool>);

impl Alone {
    fn begins(flag: &Arc<AtomicBool>) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self(Arc::clone(flag))
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}
