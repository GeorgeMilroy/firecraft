//! A keychain call run on a thread of its own, under a time limit (SEC-122).
//!
//! A keychain call can block on a prompt (macOS) and can hang. The caller's future must neither
//! block the interface thread nor wait for ever, so the call runs on a new thread, and a second
//! thread waits for its answer for at most the limit. When the limit passes first, the future ends
//! with "timed out" and the call is **abandoned**: whatever it answers later is dropped, and a step
//! that would write ([`Gate::begin`]) is refused once the call is abandoned, so a read that comes
//! back after the time-out never leads to a new or overwritten item. A call whose future is
//! dropped, as when its command is cancelled, is abandoned in the same way.
//!
//! What cannot be prevented is a write or a removal that had already started when the limit passed
//! and completes later. Until it does, nothing else changes the item, since each change takes its
//! turn ([`Keychain::turn`](super::keychain::Keychain::turn)), and nothing in this process reads or
//! uses it; then its outcome is read (LOC-062). The time-out never waits for such a change, so the
//! future still ends at the limit. A process that ends meanwhile leaves the change to the system,
//! which may still complete it; no later process can tell.

use std::future::Future;
use std::pin::Pin;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

/// How long a keychain call may take before the port's future ends without it (SEC-122).
pub const KEYCHAIN_TIME_LIMIT: Duration = Duration::from_secs(30);

/// The answer of a call run off the caller's thread.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer<T> {
    /// The call answered within the limit.
    Answered(T),
    /// The limit passed first; the call is abandoned.
    TimedOut,
    /// The call's thread ended without an answer (it panicked), or no thread could be started.
    Lost,
}

/// Lets a call ask, just before it writes, whether it may still do so.
#[derive(Clone, Debug, Default)]
pub struct Gate(Arc<Mutex<bool>>);

impl Gate {
    fn lock(&self) -> MutexGuard<'_, bool> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Marks the call abandoned: from now on [`Gate::begin`] refuses.
    fn abandon(&self) {
        *self.lock() = true;
    }

    /// Runs `mark` unless the call is abandoned; `None` when it is. The call cannot be abandoned
    /// while `mark` runs, so whoever finds it abandoned also finds the mark of a write that it can
    /// no longer refuse. `mark` must not wait.
    pub fn begin<T>(&self, mark: impl FnOnce() -> T) -> Option<T> {
        let abandoned = self.lock();
        (!*abandoned).then(mark)
    }
}

struct Slot<T> {
    answer: Option<Answer<T>>,
    waker: Option<Waker>,
}

/// The future of [`run`]. Dropped, it abandons the call.
pub struct OffThread<T> {
    gate: Gate,
    slot: Arc<Mutex<Slot<T>>>,
}

impl<T> Future for OffThread<T> {
    type Output = Answer<T>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.answer.take() {
            Some(answer) => Poll::Ready(answer),
            None => {
                slot.waker = Some(context.waker().clone());
                Poll::Pending
            }
        }
    }
}

impl<T> Drop for OffThread<T> {
    fn drop(&mut self) {
        self.gate.abandon();
    }
}

fn settle<T>(slot: &Mutex<Slot<T>>, answer: Answer<T>) {
    let waker = {
        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
        slot.answer = Some(answer);
        slot.waker.take()
    };
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// Starts a named thread running `work`.
type Spawn = fn(&str, Box<dyn FnOnce() + Send>) -> std::io::Result<()>;

/// Starts a thread of the standard library.
fn spawn_thread(name: &str, work: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
        .map(drop)
}

/// Runs `call` on a new thread and answers with its result, or with [`Answer::TimedOut`] once
/// `limit` has passed. `call` receives the [`Gate`] through which it must make every write.
pub fn run<T, F>(limit: Duration, call: F) -> OffThread<T>
where
    T: Send + 'static,
    F: FnOnce(&Gate) -> T + Send + 'static,
{
    run_with(limit, call, spawn_thread)
}

/// [`run`], starting its threads with `spawn`, which a test replaces to make a start fail.
fn run_with<T, F>(limit: Duration, call: F, spawn: Spawn) -> OffThread<T>
where
    T: Send + 'static,
    F: FnOnce(&Gate) -> T + Send + 'static,
{
    let slot = Arc::new(Mutex::new(Slot {
        answer: None,
        waker: None,
    }));
    let gate = Gate::default();
    let future = OffThread {
        gate: gate.clone(),
        slot: Arc::clone(&slot),
    };
    let (sender, receiver) = mpsc::sync_channel::<T>(1);
    let caller_gate = gate.clone();
    let started = spawn(
        "keychain-call",
        Box::new(move || {
            let result = call(&caller_gate);
            // The watcher may have stopped listening after the time-out; the answer is dropped.
            let _ = sender.send(result);
        }),
    );
    if started.is_err() {
        settle(&slot, Answer::Lost);
        return future;
    }
    let watcher_gate = gate.clone();
    let watcher = spawn(
        "keychain-watch",
        Box::new({
            let slot = Arc::clone(&slot);
            move || {
                let answer = match receiver.recv_timeout(limit) {
                    Ok(result) => Answer::Answered(result),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        watcher_gate.abandon();
                        Answer::TimedOut
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => Answer::Lost,
                };
                settle(&slot, answer);
            }
        }),
    );
    if watcher.is_err() {
        // Nobody can time the call: it is abandoned, so that a write it has not yet started is
        // refused, and reported lost. A write already under way when this runs completes, as
        // after a time-out.
        gate.abandon();
        settle(&slot, Answer::Lost);
    }
    future
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use firecraft_testkit::covers;

    use super::{Answer, Gate, run, run_with, spawn_thread};

    /// Nobody can find a call abandoned that is past its gate and has not marked its write yet.
    #[test]
    fn a_call_is_not_abandoned_between_its_gate_and_its_mark() {
        covers!("SEC-122", "LOC-062");
        let gate = Gate::default();
        assert_eq!(gate.begin(|| gate.0.try_lock().is_err()), Some(true));
        gate.abandon();
        assert_eq!(gate.begin(|| ()), None);
    }

    fn wait<T>(future: super::OffThread<T>) -> Answer<T> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn a_call_that_answers_in_time_gives_its_answer() {
        covers!("SEC-122");
        assert_eq!(
            wait(run(Duration::from_secs(10), |_| 7)),
            Answer::Answered(7)
        );
    }

    #[test]
    fn a_call_that_hangs_times_out_and_cannot_write_afterwards() {
        covers!("SEC-122", "LOC-062");
        let (release, held) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel::<Option<()>>();
        let wrote = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&wrote);
        let answer = wait(run(Duration::from_millis(50), move |gate| {
            // The "read" hangs until the test lets it go, long after the limit.
            let _ = held.recv();
            let written = gate.begin(|| flag.store(true, Ordering::SeqCst));
            let _ = done.send(written);
        }));
        assert_eq!(answer, Answer::TimedOut);
        release.send(()).unwrap();
        assert_eq!(
            finished.recv_timeout(Duration::from_secs(10)).unwrap(),
            None
        );
        assert!(!wrote.load(Ordering::SeqCst));
    }

    /// A call whose future is dropped is abandoned at once, not at the limit.
    #[test]
    fn a_dropped_call_cannot_write_afterwards() {
        covers!("SEC-122", "LOC-062");
        let (release, held) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel::<Option<()>>();
        drop(run(Duration::from_secs(60), move |gate| {
            let _ = held.recv();
            let _ = done.send(gate.begin(|| ()));
        }));
        release.send(()).unwrap();
        assert_eq!(
            finished.recv_timeout(Duration::from_secs(10)).unwrap(),
            None
        );
    }

    #[test]
    fn a_call_whose_thread_panics_is_lost() {
        covers!("SEC-122");
        let answer: Answer<()> = wait(run(Duration::from_secs(10), |_| {
            panic!("the keychain call failed in a way it should not")
        }));
        assert_eq!(answer, Answer::Lost);
    }

    /// Starts every thread but the watcher.
    fn no_watcher(name: &str, work: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
        if name == "keychain-watch" {
            return Err(std::io::Error::other("no thread for the watcher"));
        }
        spawn_thread(name, work)
    }

    /// A call nobody can time is abandoned at once: it is reported lost, and a write it reaches
    /// afterwards is refused, so a `create` never writes an item it reported lost (SEC-122,
    /// LOC-062).
    #[test]
    fn a_call_whose_watcher_cannot_start_is_lost_and_cannot_write() {
        covers!("SEC-122", "LOC-062");
        let (release, held) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel::<Option<()>>();
        let wrote = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&wrote);
        let answer = wait(run_with(
            Duration::from_secs(10),
            move |gate| {
                let _ = held.recv();
                let written = gate.begin(|| flag.store(true, Ordering::SeqCst));
                let _ = done.send(written);
            },
            no_watcher,
        ));
        assert_eq!(answer, Answer::Lost);
        release.send(()).unwrap();
        assert_eq!(
            finished.recv_timeout(Duration::from_secs(10)).unwrap(),
            None
        );
        assert!(!wrote.load(Ordering::SeqCst));
    }
}
