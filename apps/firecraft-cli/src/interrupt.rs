//! Ctrl+C: the first asks the running command to cancel; the second ends the process at once.
//!
//! The command runs on a current-thread runtime, which a command that never yields would keep
//! to itself. So Ctrl+C is watched on a thread of its own, with a small runtime of its own for
//! the signal: whatever the command does, the second Ctrl+C is seen and ends the process with
//! the cancelled exit code.

use std::future::Future;

use firecraft_engine::{CANCELLED, Canceller};
use firecraft_model::{Category, Error};

use crate::{exit, output};

/// What the watcher does about one interrupt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Ask the command to stop.
    Cancel,
    /// End the process now.
    Exit,
}

/// Waits for interrupts with `next`, which resolves to `false` when no more can be received,
/// and calls `act` for each: [`Action::Cancel`] for the first, [`Action::Exit`] for the second.
pub async fn on_interrupts<F: Future<Output = bool>>(
    mut next: impl FnMut() -> F,
    mut act: impl FnMut(Action),
) {
    for action in [Action::Cancel, Action::Exit] {
        if !next().await {
            return;
        }
        act(action);
    }
}

/// Starts the watcher thread for `canceller`. If the thread or its runtime cannot be started,
/// Ctrl+C keeps its default effect, which ends the process.
pub fn watch(canceller: Canceller) {
    let started = std::thread::Builder::new()
        .name(String::from("firecraft-ctrl-c"))
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_io()
                .build()
            else {
                return;
            };
            runtime.block_on(on_interrupts(
                || async { tokio::signal::ctrl_c().await.is_ok() },
                |action| match action {
                    Action::Cancel => canceller.cancel(),
                    Action::Exit => {
                        output::err_error(&Error::new(Category::Cancelled, CANCELLED));
                        std::process::exit(i32::from(exit::CANCELLED));
                    }
                },
            ));
        });
    // Detached: it ends with the process.
    drop(started);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use firecraft_testkit::covers;

    use super::{Action, on_interrupts};

    /// Runs `future` to the end on this thread, sleeping until woken.
    fn park_on<F: std::future::Future>(future: F) -> F::Output {
        struct Unpark(std::thread::Thread);
        impl std::task::Wake for Unpark {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = std::task::Waker::from(Arc::new(Unpark(std::thread::current())));
        let mut context = std::task::Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut context) {
                return output;
            }
            std::thread::park();
        }
    }

    #[test]
    fn the_first_interrupt_cancels_and_the_second_exits() {
        covers!("ARC-035");
        let mut interrupts = [true, true, true].into_iter();
        let mut actions = Vec::new();
        park_on(on_interrupts(
            || std::future::ready(interrupts.next().unwrap_or(false)),
            |action| actions.push(action),
        ));
        assert_eq!(actions, [Action::Cancel, Action::Exit]);
        // When signals cannot be received, nothing happens.
        let mut actions = Vec::new();
        park_on(on_interrupts(
            || std::future::ready(false),
            |action| actions.push(action),
        ));
        assert!(actions.is_empty());
    }

    #[test]
    fn the_second_interrupt_ends_the_process_while_the_command_never_yields() {
        // The command's thread spins without yielding, as a command that never awaits would
        // keep a current-thread runtime. The watcher, on its own thread, still sees both
        // interrupts; its "exit" is recorded here instead of ending the test process.
        covers!("ARC-035");
        let (send, receive) = mpsc::channel::<()>();
        let receive = Mutex::new(receive);
        let exited = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (exit_flag, cancel_flag) = (Arc::clone(&exited), Arc::clone(&cancelled));
        let watcher = std::thread::spawn(move || {
            park_on(on_interrupts(
                || std::future::ready(receive.lock().unwrap().recv().is_ok()),
                |action| match action {
                    Action::Cancel => cancel_flag.store(true, Ordering::SeqCst),
                    Action::Exit => exit_flag.store(true, Ordering::SeqCst),
                },
            ));
        });
        send.send(()).unwrap();
        send.send(()).unwrap();
        let deadline = Instant::now().checked_add(Duration::from_secs(10)).unwrap();
        // The spinning "command": no await, no yield, only a check of the outcome.
        while !exited.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the watcher never acted");
            std::hint::spin_loop();
        }
        assert!(cancelled.load(Ordering::SeqCst));
        watcher.join().unwrap();
    }
}
