//! The frame time of the shell while a command is slow (ARC-040): the interface thread never
//! waits for a command, so frames keep their usual time while one runs, and its result still
//! arrives through the event stream.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use common::{Rig, Shell, click, has, shows};
use egui::accesskit::Role;
use firecraft_model::Error;
use firecraft_ports::{BoxFuture, Spawner};
use firecraft_testkit::covers;

/// How many frames are timed, with the command running and without.
const FRAMES: usize = 120;

/// The shortest time the command takes: the test lets it finish no sooner, and later still
/// when frames are slow (see the bound below).
const COMMAND: Duration = Duration::from_secs(1);

/// A spawner that runs each task on a thread of its own, as the app's runtime runs it on a
/// worker thread, but only once the test opens the gate: until then the command is running, as
/// far as the interface can tell, and takes as long as the test wants. The shell's one command,
/// `app.info`, answers at once; the gate is what makes it slow.
struct HeldSpawner {
    gate: Arc<(Mutex<bool>, Condvar)>,
    finished: Arc<AtomicUsize>,
}

impl HeldSpawner {
    fn open(&self) {
        let (open, changed) = &*self.gate;
        *open.lock().unwrap() = true;
        changed.notify_all();
    }
}

impl Spawner for HeldSpawner {
    fn spawn(&self, task: BoxFuture<'static, ()>) -> Result<(), Error> {
        let gate = Arc::clone(&self.gate);
        let finished = Arc::clone(&self.finished);
        let _ = std::thread::Builder::new()
            .name(String::from("held-command"))
            .spawn(move || {
                let (open, changed) = &*gate;
                let mut is_open = open.lock().unwrap();
                while !*is_open {
                    is_open = changed.wait(is_open).unwrap();
                }
                drop(is_open);
                block_on(task);
                finished.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
        Ok(())
    }

    fn yield_now(&self) -> BoxFuture<'static, ()> {
        Box::pin(YieldOnce(false))
    }
}

/// Wakes the thread that polls a task.
struct Unpark(std::thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls `task` on this thread until it is done, parking while it waits.
fn block_on(mut task: BoxFuture<'static, ()>) {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    while task.as_mut().poll(&mut context).is_pending() {
        std::thread::park();
    }
}

/// Pending once, waking itself, then ready.
struct YieldOnce(bool);

impl Future for YieldOnce {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            return Poll::Ready(());
        }
        self.0 = true;
        context.waker().wake_by_ref();
        Poll::Pending
    }
}

/// Runs [`FRAMES`] frames one at a time and returns how long each took.
fn time_frames(harness: &mut Shell) -> Vec<Duration> {
    (0..FRAMES)
        .map(|_| {
            let start = Instant::now();
            harness.step();
            start.elapsed()
        })
        .collect()
}

/// The middle of `times`.
fn median(times: &[Duration]) -> Duration {
    let mut sorted = times.to_vec();
    sorted.sort_unstable();
    sorted.get(sorted.len() / 2).copied().unwrap_or_default()
}

/// Whether About shows that `app.info` is still being read.
fn loading(harness: &Shell) -> bool {
    has(harness, Role::Status, "Loading")
}

#[test]
fn frames_keep_their_time_while_a_command_runs_and_its_result_still_arrives() {
    covers!("ARC-040");
    // Without a command: Settings, with About, as it is once `app.info` has answered.
    let rig = Rig::new();
    let mut harness = rig.mount(1280.0);
    click(&mut harness, "Settings");
    harness.remove_cursor();
    harness.run_ok();
    assert!(shows(&harness, common::VERSION));
    let quiet = time_frames(&mut harness);

    // The same screen while `app.info` runs: the app invokes it when it starts, as it does in
    // every host, and follows it once per frame.
    let invoked = Instant::now();
    let spawner = Arc::new(HeldSpawner {
        gate: Arc::new((Mutex::new(false), Condvar::new())),
        finished: Arc::new(AtomicUsize::new(0)),
    });
    let rig = Rig::new();
    let app = rig.app_over(Arc::clone(&spawner) as Arc<dyn Spawner>);
    let mut harness = rig.mount_app(1280.0, 720.0, app);
    click(&mut harness, "Settings");
    harness.remove_cursor();
    harness.run_ok();
    assert!(loading(&harness), "the command had already answered");
    let busy = time_frames(&mut harness);
    // (a) Every frame completed while the command had not finished.
    assert_eq!(busy.len(), FRAMES);
    assert_eq!(spawner.finished.load(Ordering::SeqCst), 0);
    assert!(loading(&harness), "the command finished while timed");

    // (b) No frame took much longer than the slowest frame without the command. The bound is
    // relative, because a debug build on a loaded runner is far slower than the app and than
    // the 4 ms of ARC-040: on the Windows machine this was written on, the frames of this
    // screen took about 1.7 ms each (median) in a debug build and the slowest 3 to 4 ms, with
    // the command and without alike, with one busy frame of 12 ms in three runs. Three times
    // the slowest quiet frame, plus 50 ms for a runner that takes the thread away for a
    // moment, is about 60 ms here; the command takes at least ten times the bound, and at
    // least a second, so a frame that waited for it would take far longer than the bound.
    let slowest_quiet = quiet.iter().copied().max().unwrap();
    let bound = slowest_quiet * 3 + Duration::from_millis(50);
    let command = COMMAND.max(bound * 10);
    let slowest_busy = busy.iter().copied().max().unwrap();
    assert!(
        slowest_busy <= bound,
        "a frame took {slowest_busy:?} while the command ran (median {:?}); without it the \
         slowest took {slowest_quiet:?} (median {:?})",
        median(&busy),
        median(&quiet)
    );

    // (c) The command finishes, no sooner than `command` after it was invoked, and its result
    // arrives through the event stream: the engine asks for a frame, and that frame shows it.
    if let Some(left) = command.checked_sub(invoked.elapsed()) {
        std::thread::sleep(left);
    }
    assert!(!harness.ctx.has_requested_repaint());
    spawner.open();
    let deadline = Instant::now() + Duration::from_secs(30);
    while spawner.finished.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the command never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        invoked.elapsed() >= command,
        "the command took less than {command:?}"
    );
    assert!(
        harness.ctx.has_requested_repaint(),
        "the engine asked for no frame"
    );
    harness.run_ok();
    assert!(!loading(&harness), "the result did not arrive");
    assert!(shows(&harness, common::VERSION));
    assert!(shows(&harness, "0123456789ab"));
}
