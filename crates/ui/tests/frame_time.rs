//! The frame time of the shell while a command is slow (ARC-040): the interface thread never
//! waits for a command, so frames keep their usual time while one runs, and its result still
//! arrives through the event stream. And the frame time of About's list of libraries while the
//! window is resized, when every frame has a width the list has not been laid out at before.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::print_stdout,
    reason = "a failed unwrap or assertion is how a test reports, and the figures are its record"
)]

mod common;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use common::{Rig, Shell, activate_label, click, has, shows};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use firecraft_model::Error;
use firecraft_ports::{BoxFuture, Spawner};
use firecraft_testkit::covers;

/// How many frames are timed, with the command running and without.
const FRAMES: usize = 120;

/// The shortest time the command takes: the test lets it finish no sooner, and never before
/// every frame is timed.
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

/// How long one frame of `harness` takes.
fn time_frame(harness: &mut Shell) -> Duration {
    let start = Instant::now();
    harness.step();
    start.elapsed()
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

/// How long the whole test may take. A frame that waits for the command without a bound never
/// returns, since the command runs only once the frames are timed; without a deadline of its own
/// the test would hang until the runner ends it, with no word of why. On the machine this was
/// written on, the test takes about three seconds.
const DEADLINE: Duration = Duration::from_secs(50);

/// Ends this test's process with a message saying why, unless the returned sender is dropped
/// within `limit`: as it is when the test returns or fails. The harness cannot move to another
/// thread, so the frames run on this one and the watch on another.
#[allow(
    clippy::print_stderr,
    reason = "the process ends here, and the message is how the test reports why"
)]
fn watchdog(limit: Duration) -> mpsc::Sender<()> {
    let (alive, watched) = mpsc::channel::<()>();
    let _ = std::thread::Builder::new()
        .name(String::from("frame-time-watchdog"))
        .spawn(move || {
            if watched.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout) {
                eprintln!(
                    "frames_keep_their_time_while_a_command_runs_and_its_result_still_arrives: \
                     not done after {limit:?}; a frame is waiting for the command (ARC-040)"
                );
                std::process::exit(1);
            }
        })
        .unwrap();
    alive
}

#[test]
fn frames_keep_their_time_while_a_command_runs_and_its_result_still_arrives() {
    covers!("ARC-040");
    let _alive = watchdog(DEADLINE);
    // Without a command: Settings, with About, as it is once `app.info` has answered.
    let rig = Rig::new();
    let mut quiet = rig.mount(1280.0);
    click(&mut quiet, "Settings");
    quiet.remove_cursor();
    quiet.run_ok();
    assert!(shows(&quiet, common::VERSION));

    // The same screen while `app.info` runs: the app invokes it when it starts, as it does in
    // every host, and follows it once per frame.
    let invoked = Instant::now();
    let spawner = Arc::new(HeldSpawner {
        gate: Arc::new((Mutex::new(false), Condvar::new())),
        finished: Arc::new(AtomicUsize::new(0)),
    });
    let rig = Rig::new();
    let app = rig.app_over(Arc::clone(&spawner) as Arc<dyn Spawner>);
    let mut busy = rig.mount_app(1280.0, 720.0, app);
    click(&mut busy, "Settings");
    busy.remove_cursor();
    busy.run_ok();
    assert!(loading(&busy), "the command had already answered");

    // The frames of the two alternate, each first in turn, so that both see the same load of
    // the machine: a runner that takes the thread away for a moment slows both alike.
    let mut quiet_times = Vec::with_capacity(FRAMES);
    let mut busy_times = Vec::with_capacity(FRAMES);
    for frame in 0..FRAMES {
        if frame % 2 == 0 {
            quiet_times.push(time_frame(&mut quiet));
            busy_times.push(time_frame(&mut busy));
        } else {
            busy_times.push(time_frame(&mut busy));
            quiet_times.push(time_frame(&mut quiet));
        }
    }
    // (a) Every frame completed while the command had not finished.
    assert_eq!(busy_times.len(), FRAMES);
    assert_eq!(spawner.finished.load(Ordering::SeqCst), 0);
    assert!(loading(&busy), "the command finished while timed");

    // (b) The frames keep their usual time. Medians, not the slowest frames: one frame stalled
    // by the machine says nothing of the app, while a frame that waits for the command, even
    // for a bounded time, makes every busy frame slower. On the Windows machine this was written
    // on, the frames of this screen took about 1.7 ms each (median) in a debug build, with the
    // command and without alike; a wait of 25 ms per frame, six times the 4 ms of ARC-040, is
    // past this bound ten times over.
    let (quiet_median, busy_median) = (median(&quiet_times), median(&busy_times));
    let bound = quiet_median * 3 / 2 + Duration::from_millis(2);
    println!("with a command: {busy_median:?}, {quiet_median:?} without, bound {bound:?}");
    assert!(
        busy_median <= bound,
        "the frames took {busy_median:?} each (median) while the command ran, {quiet_median:?} \
         without it: more than the bound of {bound:?}"
    );

    // (c) The command finishes, no sooner than `COMMAND` after it was invoked, and its result
    // arrives through the event stream: the engine asks for a frame, and that frame shows it.
    if let Some(left) = COMMAND.checked_sub(invoked.elapsed()) {
        std::thread::sleep(left);
    }
    assert!(!busy.ctx.has_requested_repaint());
    spawner.open();
    let deadline = Instant::now() + Duration::from_secs(10);
    while spawner.finished.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the command never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        invoked.elapsed() >= COMMAND,
        "the command took less than {COMMAND:?}"
    );
    assert!(
        busy.ctx.has_requested_repaint(),
        "the engine asked for no frame"
    );
    busy.run_ok();
    assert!(!loading(&busy), "the result did not arrive");
    assert!(shows(&busy, common::VERSION));
    assert!(shows(&busy, "0123456789ab"));
}

/// Settings at `width` by 720 points, scrolled to About's list of the libraries compiled into
/// the app, the list open when `open` and closed otherwise.
fn library_list_at(width: f32, open: bool) -> Shell {
    let rig = Rig::new();
    let mut harness = rig.mount(width);
    click(&mut harness, "Settings");
    if open {
        activate_label(&mut harness, "Show the libraries");
    }
    harness.get_by_label("Show the libraries").scroll_to_me();
    harness.run_ok();
    harness.remove_cursor();
    harness.run_ok();
    assert_eq!(has(&harness, Role::List, "Rust libraries"), open);
    harness
}

/// The width the resize starts from: narrow enough that Settings' column, and so the list, is
/// narrower than the window and follows it (at 1280 points it is held at its widest).
const RESIZE_FROM: f32 = 960.0;

/// The width of the frame `frame` of a resize: three points narrower each frame, as a window's
/// edge dragged at an ordinary speed moves, so that no two frames share a width; 120 frames end
/// at 600 points.
fn resized_width(frame: usize) -> f32 {
    RESIZE_FROM - 3.0 * frame as f32
}

#[test]
fn frames_keep_their_time_while_the_window_is_resized_over_the_library_list() {
    // The list's rows are measured at each width they are shown at (UX-166), and a resize gives
    // every frame a new one. The same resize is timed with the list closed: what a new width
    // costs the rest of Settings, every wrapped text of which is laid out again, is not the
    // list's, and is the same in both. The list open must keep those frames' time, by the bound
    // of the test above. Measuring every row at each new width, as the list did at first, made
    // the frames about 70 ms each (median) against about 21 ms closed, in a debug build on the
    // Windows machine this was written on; measuring only the texts too wide for the width
    // brings them to about 22 ms.
    covers!("ARC-040");
    let mut closed = library_list_at(RESIZE_FROM, false);
    let mut open = library_list_at(RESIZE_FROM, true);
    let scale = open.state().0.preferences().scale;

    let mut closed_times = Vec::with_capacity(FRAMES);
    let mut open_times = Vec::with_capacity(FRAMES);
    for frame in 0..FRAMES {
        let size = egui::Vec2::new(resized_width(frame + 1) / scale, 720.0 / scale);
        closed.set_size(size);
        open.set_size(size);
        // Each first in turn, so that both see the same load of the machine.
        if frame % 2 == 0 {
            closed_times.push(time_frame(&mut closed));
            open_times.push(time_frame(&mut open));
        } else {
            open_times.push(time_frame(&mut open));
            closed_times.push(time_frame(&mut closed));
        }
    }
    assert!(has(&open, Role::List, "Rust libraries"));

    let (closed_median, open_median) = (median(&closed_times), median(&open_times));
    let bound = closed_median * 3 / 2 + Duration::from_millis(2);
    println!("with the list open: {open_median:?}, {closed_median:?} closed, bound {bound:?}");
    assert!(
        open_median <= bound,
        "the frames took {open_median:?} each (median) while the window was resized over the \
         open library list, {closed_median:?} with the list closed: more than the bound of \
         {bound:?}"
    );
}
