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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Wake as Woken, Waker};

    use firecraft_testkit::covers;

    use super::Wake;

    /// Counts how often what waits was woken.
    #[derive(Default)]
    struct Count(AtomicUsize);

    impl Woken for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Rings it on a thread of its own, as the engine does.
    fn ring(wake: &Wake) {
        let notify = wake.notify();
        std::thread::spawn(move || notify.notify())
            .join()
            .expect("the other thread ends");
    }

    #[test]
    fn it_wakes_who_waits_from_another_thread_and_is_once_until_it_is_looked_at() {
        covers!("ARC-040");
        let wake = Wake::new();
        let count = Arc::new(Count::default());
        let waker = Waker::from(Arc::clone(&count));
        let looks = || {
            let mut rung = std::pin::pin!(wake.rung());
            let mut context = Context::from_waker(&waker);
            rung.as_mut().poll(&mut context).is_ready()
        };
        let woken = || count.0.load(Ordering::SeqCst);
        // Nothing rang: it waits.
        assert!(!looks());
        assert_eq!(woken(), 0);
        ring(&wake);
        assert_eq!(woken(), 1);
        // Nobody waits now, and what rings meanwhile is kept, however often it does.
        ring(&wake);
        ring(&wake);
        assert_eq!(woken(), 1);
        assert!(looks());
        assert!(!looks());
        ring(&wake);
        assert_eq!(woken(), 2);
        assert!(looks());
    }
}
