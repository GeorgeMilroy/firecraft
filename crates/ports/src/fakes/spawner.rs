//! A spawner whose tasks run only when the test says so.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use firecraft_model::Error;

use super::{Faults, WakeFlag, lock};
use crate::maybe_send::BoxFuture;
use crate::system::Spawner;

struct Task {
    future: BoxFuture<'static, ()>,
    woken: Arc<WakeFlag>,
}

/// A [`Spawner`] that queues tasks and runs them only inside [`FakeSpawner::run_until_stalled`],
/// on the test's own thread.
#[derive(Clone, Default)]
pub struct FakeSpawner {
    queue: Arc<Mutex<Vec<Task>>>,
    faults: Faults,
}

impl FakeSpawner {
    /// The operation name for [`Faults::fail_next`].
    pub const SPAWN: &'static str = "spawn";

    /// A spawner with no tasks.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// How many tasks have not finished.
    #[must_use]
    pub fn pending(&self) -> usize {
        lock(&self.queue).len()
    }

    /// Polls every task that is ready, again and again, until none is: each has either finished
    /// or waits for something outside the spawner. Tasks spawned meanwhile run too. Returns the
    /// number of tasks that finished.
    pub fn run_until_stalled(&self) -> usize {
        let mut finished = 0_usize;
        loop {
            let ready: Vec<Task> = {
                let mut queue = lock(&self.queue);
                let (ready, waiting): (Vec<Task>, Vec<Task>) =
                    queue.drain(..).partition(|task| task.woken.take());
                *queue = waiting;
                ready
            };
            if ready.is_empty() {
                return finished;
            }
            for mut task in ready {
                let waker = Waker::from(Arc::clone(&task.woken));
                let mut context = Context::from_waker(&waker);
                match task.future.as_mut().poll(&mut context) {
                    Poll::Ready(()) => finished = finished.saturating_add(1),
                    Poll::Pending => lock(&self.queue).push(task),
                }
            }
        }
    }
}

impl std::fmt::Debug for FakeSpawner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeSpawner")
            .field("pending", &self.pending())
            .finish_non_exhaustive()
    }
}

impl Spawner for FakeSpawner {
    fn spawn(&self, task: BoxFuture<'static, ()>) -> Result<(), Error> {
        if let Some(error) = self.faults.take(Self::SPAWN) {
            return Err(error);
        }
        let woken = Arc::new(WakeFlag::default());
        woken.set();
        lock(&self.queue).push(Task {
            future: task,
            woken,
        });
        Ok(())
    }

    fn yield_now(&self) -> BoxFuture<'static, ()> {
        Box::pin(YieldOnce { yielded: false })
    }
}

/// Pending once, waking itself, then ready: the other ready tasks run in between.
struct YieldOnce {
    yielded: bool,
}

impl Future for YieldOnce {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.yielded {
            Poll::Ready(())
        } else {
            self.yielded = true;
            context.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::FakeSpawner;
    use crate::system::Spawner;
    use firecraft_model::{Category, Error, error_code};
    use firecraft_testkit::covers;

    #[test]
    fn tasks_run_only_when_the_test_says_so_and_interleave_at_yields() {
        covers!("ARC-020", "ARC-041", "QA-060");
        let spawner = FakeSpawner::new();
        let log = Arc::new(Mutex::new(Vec::new()));
        for name in ["a", "b"] {
            let log = Arc::clone(&log);
            let yielder = spawner.clone();
            spawner
                .spawn(Box::pin(async move {
                    log.lock().unwrap().push(format!("{name}1"));
                    yielder.yield_now().await;
                    log.lock().unwrap().push(format!("{name}2"));
                }))
                .unwrap();
        }
        assert_eq!(spawner.pending(), 2);
        assert!(log.lock().unwrap().is_empty());
        assert_eq!(spawner.run_until_stalled(), 2);
        assert_eq!(*log.lock().unwrap(), ["a1", "b1", "a2", "b2"]);
        assert_eq!(spawner.pending(), 0);
    }

    #[test]
    fn a_task_waiting_on_nothing_stays_pending_and_spawned_children_run() {
        covers!("ARC-020");
        let spawner = FakeSpawner::new();
        spawner.spawn(Box::pin(std::future::pending())).unwrap();
        let child_ran = Arc::new(Mutex::new(false));
        let flag = Arc::clone(&child_ran);
        let inner = spawner.clone();
        spawner
            .spawn(Box::pin(async move {
                inner
                    .spawn(Box::pin(async move { *flag.lock().unwrap() = true }))
                    .unwrap();
            }))
            .unwrap();
        assert_eq!(spawner.run_until_stalled(), 2);
        assert!(*child_ran.lock().unwrap());
        assert_eq!(spawner.pending(), 1);
        assert_eq!(spawner.run_until_stalled(), 0);
    }

    #[test]
    fn spawn_can_fail() {
        covers!("ARC-020");
        let spawner = FakeSpawner::new();
        let error = Error::new(Category::Internal, error_code!("test.shutting_down"));
        spawner
            .faults()
            .fail_next(FakeSpawner::SPAWN, error.clone());
        assert_eq!(spawner.spawn(Box::pin(async {})), Err(error));
        assert_eq!(spawner.pending(), 0);
    }
}
