//! What is written as the window closes.

use std::sync::Arc;
use std::time::Duration;

use firecraft_model::{Level, Record, text};
use firecraft_ports::{BoxFuture, Logger, Spawner};

/// How long closing the window waits for the engine's last writes: far longer than they take,
/// and shorter than the time a system gives a program that is asked to end.
pub const FINISH_WAIT: Duration = Duration::from_secs(2);

/// What the app does as its window closes: the engine writes the names and counts still waiting
/// ([`firecraft_engine::Engine::finish`], PRD-051, UX-026).
pub struct Closing {
    /// The work, until it was done.
    work: Option<BoxFuture<'static, ()>>,
    /// Runs it, beside the interface thread.
    spawner: Arc<dyn Spawner>,
    logger: Logger,
}

impl std::fmt::Debug for Closing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Closing")
            .field("waits", &self.work.is_some())
            .finish_non_exhaustive()
    }
}

impl Closing {
    /// To do `work` on a task of `spawner`.
    #[must_use]
    pub fn new(work: BoxFuture<'static, ()>, spawner: Arc<dyn Spawner>, logger: Logger) -> Self {
        Self {
            work: Some(work),
            spawner,
            logger,
        }
    }

    /// Does the work, once, and waits for it at most `wait`. It runs as a task and this thread
    /// only waits for word of its end, so that nothing in it, not even a write that blocks,
    /// holds the window open for longer.
    pub fn run(&mut self, wait: Duration) {
        let Some(work) = self.work.take() else {
            return;
        };
        let (done, ended) = std::sync::mpsc::channel();
        let started = self.spawner.spawn(Box::pin(async move {
            work.await;
            let _ = done.send(());
        }));
        if started.is_err() || ended.recv_timeout(wait).is_err() {
            self.logger.log(Record::new(
                Level::Warn,
                text!("the last names and counts may not have been saved"),
            ));
        }
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects, reason = "test code: an index of two")]
mod tests {
    use super::{Closing, FINISH_WAIT};
    use crate::start::task_runtime;
    use firecraft_ports::Clock as _;
    use firecraft_testkit::covers;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    /// Closing does the engine's last writes once and waits for them, and stops waiting for work
    /// that does not end, whether it only waits or blocks its thread.
    #[test]
    fn closing_waits_for_the_last_writes_and_never_for_longer_than_its_bound() {
        covers!("PRD-051");
        let runtime = task_runtime().unwrap();
        let sink = Arc::new(firecraft_ports::RingBufferSink::default());
        let closing = |work: firecraft_ports::BoxFuture<'static, ()>| Closing {
            work: Some(work),
            spawner: Arc::new(firecraft_platform_native::TokioSpawner::new(
                runtime.handle().clone(),
            )),
            logger: firecraft_ports::Logger::new(
                sink.clone(),
                Arc::new(firecraft_platform_native::SystemClock::new()),
            ),
        };
        let written = Arc::new(AtomicBool::new(false));
        let writes = Arc::clone(&written);
        let mut done = closing(Box::pin(async move {
            firecraft_platform_native::SystemClock::new()
                .sleep(Duration::from_millis(20))
                .await;
            assert!(!writes.swap(true, Ordering::SeqCst), "done twice");
        }));
        done.run(Duration::from_secs(60));
        assert!(written.load(Ordering::SeqCst), "closed before the end");
        done.run(Duration::from_secs(60));
        assert!(sink.entries().is_empty());

        let bound = Duration::from_millis(50);
        let (release, blocked) = mpsc::channel::<()>();
        let stuck: [firecraft_ports::BoxFuture<'static, ()>; 2] = [
            Box::pin(std::future::pending()),
            Box::pin(async move {
                let _ = blocked.recv();
            }),
        ];
        for (index, work) in stuck.into_iter().enumerate() {
            let began = std::time::Instant::now();
            closing(work).run(bound);
            assert!(began.elapsed() >= bound);
            assert!(began.elapsed() < Duration::from_secs(30), "it hung");
            assert_eq!(sink.entries().len(), index + 1, "it says nothing");
        }
        drop(release);
        assert!(FINISH_WAIT <= Duration::from_secs(2));
        runtime.shutdown_background();
    }
}
