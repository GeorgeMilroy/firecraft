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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};

use firecraft_ports::{BoxFuture, MaybeSend, Spawner};

/// Work that goes on, on a task of `spawner`, when this is dropped before it ended. Where the
/// spawner takes no task, or drops it, as when the program ends, the work is dropped.
pub(super) struct Lasting<T: MaybeSend + 'static> {
    /// `None` once it ended, and while it is polled: work that panicked is not taken up again.
    work: Option<BoxFuture<'static, T>>,
    spawner: Arc<dyn Spawner>,
    alone: Arc<AtomicUsize>,
}

impl<T: MaybeSend + 'static> Lasting<T> {
    /// `work`; `alone` counts it while it goes on with nobody waiting for it.
    pub(super) fn new(
        work: BoxFuture<'static, T>,
        spawner: Arc<dyn Spawner>,
        alone: Arc<AtomicUsize>,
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
            let done = work.await;
            // What it gives back can hold the store: whoever takes the store next, or waits for
            // it as the program ends, finds this work ended.
            drop(alone);
            drop(done);
        }));
    }
}

/// Counts one work that goes on alone, until this is dropped. A count and not a mark: another may
/// begin before the first is through.
struct Alone(Arc<AtomicUsize>);

impl Alone {
    fn begins(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(count))
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use std::future::{pending, ready};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use firecraft_ports::BoxFuture;
    use firecraft_ports::fakes::FakeSpawner;
    use firecraft_testkit::covers;

    use super::Lasting;

    /// Tells, as it is dropped, how many works went on alone then.
    struct Tells(Arc<AtomicUsize>, Arc<AtomicUsize>);

    impl Drop for Tells {
        fn drop(&mut self) {
            self.1
                .store(self.0.load(Ordering::SeqCst), Ordering::SeqCst);
        }
    }

    /// The end of a program waits for no work that goes on alone, so one that ended must not hide
    /// another that hangs; and one that gives back what it held is counted no more (ARC-037).
    #[test]
    fn each_work_that_goes_on_alone_is_counted_until_it_gives_back_what_it_held() {
        covers!("ARC-037");
        let spawner = FakeSpawner::new();
        let alone = Arc::<AtomicUsize>::default();
        let seen = Arc::new(AtomicUsize::new(usize::MAX));
        let begin = |work: BoxFuture<'static, Tells>| {
            Lasting::new(work, Arc::new(spawner.clone()), Arc::clone(&alone))
        };
        let short = Tells(Arc::clone(&alone), Arc::clone(&seen));
        let (short, hangs) = (begin(Box::pin(ready(short))), begin(Box::pin(pending())));
        assert_eq!(alone.load(Ordering::SeqCst), 0);
        drop((short, hangs));
        assert_eq!(alone.load(Ordering::SeqCst), 2);
        spawner.run_until_stalled();
        assert_eq!(alone.load(Ordering::SeqCst), 1, "the other still hangs");
        assert_eq!(seen.load(Ordering::SeqCst), 1, "counted while it gave back");
    }
}
