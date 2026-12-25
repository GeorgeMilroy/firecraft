//! Ctrl+C: while a command runs, the first asks it to cancel and the second ends the process at
//! once; before a command runs, the first ends the process at once. Either way the exit code is
//! the cancelled one, 130, on every platform.
//!
//! A command that has begun work a cancel does not drop, such as an erasure of all data, goes on
//! after the first Ctrl+C and ends with its own outcome and exit code. A line on standard error
//! then says so at once, since the work can take a while.
//!
//! The command runs on a current-thread runtime, which a command that never yields would keep
//! to itself. So Ctrl+C is watched on a thread of its own, with a small runtime of its own for
//! the signal: whatever the command does, the interrupt is seen.
//!
//! The watcher is started, and its handler installed, before the CLI reads anything that can
//! wait: [`start`] returns only once the handler is in place. Otherwise Ctrl+C while the
//! parameters are read from a terminal (`--params-file -`) would have its default effect, which
//! on Windows ends the process with a code of the system's own rather than 130.
//!
//! A test build (the test-only `testkit` feature) also takes an interrupt from outside without a
//! console: when the variable `FIRECRAFT_TEST_INTERRUPT_FILE` names a file, each time that file
//! appears the CLI deletes it and acts exactly as on Ctrl+C. On Windows no safe code can send a
//! console Ctrl+C to one other process without reaching the console's whole group, the test runner
//! included, so this is how the end-to-end tests cancel a running CLI there. A release build has
//! neither the variable nor the code that reads it (ARC-091, proven by `cargo xtask layers`).

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use firecraft_engine::{CANCELLED, Canceller};
use firecraft_model::{Category, Error};

use crate::{exit, output};

/// What the watcher does about one interrupt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Ask the running command to stop, or end the process if none runs yet.
    Cancel,
    /// End the process now.
    Exit,
}

/// A source of interrupts.
pub trait Interrupts {
    /// Waits for the next interrupt; `false` when no more can be received.
    fn next(&mut self) -> impl Future<Output = bool> + '_;
}

/// Waits for interrupts from `interrupts` and calls `act` for each: [`Action::Cancel`] for the
/// first, [`Action::Exit`] for the second.
pub async fn on_interrupts(interrupts: &mut impl Interrupts, mut act: impl FnMut(Action)) {
    for action in [Action::Cancel, Action::Exit] {
        if !interrupts.next().await {
            return;
        }
        act(action);
    }
}

/// The operating system's interrupt: SIGINT on Unix, Ctrl+C or Ctrl+Break on Windows. Its
/// handler is installed when it is made, so an interrupt that comes afterwards is never lost.
pub struct SystemInterrupts {
    #[cfg(unix)]
    signal: tokio::signal::unix::Signal,
    #[cfg(windows)]
    ctrl_c: tokio::signal::windows::CtrlC,
    #[cfg(windows)]
    ctrl_break: tokio::signal::windows::CtrlBreak,
}

impl SystemInterrupts {
    /// Installs the handler. Must be called inside a Tokio runtime.
    ///
    /// # Errors
    ///
    /// When the system refuses the handler; the interrupt then keeps its default effect.
    pub fn listen() -> std::io::Result<Self> {
        Ok(Self {
            #[cfg(unix)]
            signal: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?,
            #[cfg(windows)]
            ctrl_c: tokio::signal::windows::ctrl_c()?,
            #[cfg(windows)]
            ctrl_break: tokio::signal::windows::ctrl_break()?,
        })
    }
}

impl Interrupts for SystemInterrupts {
    async fn next(&mut self) -> bool {
        #[cfg(unix)]
        {
            self.signal.recv().await.is_some()
        }
        #[cfg(windows)]
        {
            let mut ctrl_c = std::pin::pin!(self.ctrl_c.recv());
            let mut ctrl_break = std::pin::pin!(self.ctrl_break.recv());
            std::future::poll_fn(|context| {
                use std::task::Poll;
                match (
                    ctrl_c.as_mut().poll(context),
                    ctrl_break.as_mut().poll(context),
                ) {
                    (Poll::Ready(got), _) | (_, Poll::Ready(got)) => Poll::Ready(got.is_some()),
                    _ => Poll::Pending,
                }
            })
            .await
        }
        #[cfg(not(any(unix, windows)))]
        {
            false
        }
    }
}

/// The interrupts the watcher waits for: the system's, and in a test build also those of the
/// test's trigger file.
struct Watched {
    system: SystemInterrupts,
    #[cfg(feature = "testkit")]
    trigger: Option<test_trigger::FileInterrupts>,
}

impl Watched {
    fn new(system: SystemInterrupts) -> Self {
        Self {
            system,
            #[cfg(feature = "testkit")]
            trigger: test_trigger::FileInterrupts::from_environment(),
        }
    }
}

impl Interrupts for Watched {
    async fn next(&mut self) -> bool {
        #[cfg(feature = "testkit")]
        if let Some(trigger) = &mut self.trigger {
            use std::task::Poll;
            let mut system = std::pin::pin!(self.system.next());
            let mut trigger = std::pin::pin!(trigger.next());
            return std::future::poll_fn(|context| {
                match (
                    system.as_mut().poll(context),
                    trigger.as_mut().poll(context),
                ) {
                    (Poll::Ready(got), _) | (_, Poll::Ready(got)) => Poll::Ready(got),
                    _ => Poll::Pending,
                }
            })
            .await;
        }
        self.system.next().await
    }
}

/// The test build's trigger: a file whose every appearance is one interrupt. Only with the
/// test-only `testkit` feature (ARC-091).
#[cfg(feature = "testkit")]
mod test_trigger {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::task::{Poll, Waker};
    use std::time::Duration;

    /// The variable that names the trigger file.
    const VARIABLE: &str = "FIRECRAFT_TEST_INTERRUPT_FILE";
    /// How often the file is looked for.
    const POLL: Duration = Duration::from_millis(20);

    /// How many times the file appeared, and who waits for the next.
    #[derive(Default)]
    struct Seen {
        appeared: u64,
        waiting: Option<Waker>,
    }

    fn lock(seen: &Mutex<Seen>) -> MutexGuard<'_, Seen> {
        seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The appearances of the trigger file, as interrupts.
    pub struct FileInterrupts {
        seen: Arc<Mutex<Seen>>,
        taken: u64,
    }

    impl FileInterrupts {
        /// Watches the file [`VARIABLE`] names, on a thread of its own; `None` when the variable
        /// is not set or the thread cannot start. The thread is detached: it ends with the
        /// process.
        pub fn from_environment() -> Option<Self> {
            let path = PathBuf::from(std::env::var_os(VARIABLE)?);
            let seen = Arc::new(Mutex::new(Seen::default()));
            let shared = Arc::clone(&seen);
            std::thread::Builder::new()
                .name(String::from("firecraft-test-interrupt"))
                .spawn(move || {
                    loop {
                        // Deleting it is what counts: an appearance is taken once, and a file
                        // the test is still writing cannot be deleted on Windows, so it is
                        // taken on a later look.
                        if std::fs::remove_file(&path).is_ok() {
                            let mut seen = lock(&shared);
                            seen.appeared = seen.appeared.saturating_add(1);
                            if let Some(waiting) = seen.waiting.take() {
                                waiting.wake();
                            }
                        }
                        std::thread::sleep(POLL);
                    }
                })
                .ok()?;
            Some(Self { seen, taken: 0 })
        }

        /// Waits for the next appearance of the file.
        pub async fn next(&mut self) -> bool {
            std::future::poll_fn(|context| {
                let mut seen = lock(&self.seen);
                if seen.appeared > self.taken {
                    self.taken = self.taken.saturating_add(1);
                    Poll::Ready(true)
                } else {
                    seen.waiting = Some(context.waker().clone());
                    Poll::Pending
                }
            })
            .await
        }
    }
}

/// The running watcher: give it the command's [`Canceller`] once there is one.
#[derive(Clone, Default)]
pub struct Watcher {
    canceller: Arc<Mutex<Option<Canceller>>>,
}

impl Watcher {
    /// From now on, the first interrupt cancels through `canceller` instead of ending the
    /// process.
    pub fn watch(&self, canceller: Canceller) {
        *self
            .canceller
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(canceller);
    }

    /// What one interrupt does: cancel the command if one runs, else end the process. `goes_on` is
    /// called when the command has begun what a cancel does not drop.
    pub fn act(&self, action: Action, exit: impl FnOnce(), goes_on: impl FnOnce()) {
        let canceller = self
            .canceller
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match (action, canceller) {
            (Action::Cancel, Some(canceller)) => {
                canceller.cancel();
                if canceller.goes_on() {
                    goes_on();
                }
            }
            (Action::Cancel, None) | (Action::Exit, _) => exit(),
        }
    }
}

/// Ends the process as an interrupt does: the cancellation error, then exit code 130.
fn exit_interrupted() {
    output::err_error(&Error::new(Category::Cancelled, CANCELLED));
    std::process::exit(i32::from(exit::CANCELLED));
}

/// Says that the command goes on after an interrupt.
fn say_it_goes_on() {
    output::err(&output::pretty(&output::goes_on_json()));
}

/// Starts the watcher thread and returns once its handler is installed. If the thread, its
/// runtime or the handler cannot be had, Ctrl+C keeps its default effect, which ends the
/// process.
pub fn start() -> Watcher {
    let watcher = Watcher::default();
    let (ready, installed) = std::sync::mpsc::sync_channel::<()>(1);
    let shared = watcher.clone();
    let started = std::thread::Builder::new()
        .name(String::from("firecraft-ctrl-c"))
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_io()
                .build()
            else {
                return;
            };
            runtime.block_on(async {
                let listening = SystemInterrupts::listen().map(Watched::new);
                // The handler is in place (or will not be): the CLI may go on.
                let _ = ready.send(());
                if let Ok(mut interrupts) = listening {
                    on_interrupts(&mut interrupts, |action| {
                        shared.act(action, exit_interrupted, say_it_goes_on);
                    })
                    .await;
                }
            });
        });
    if started.is_ok() {
        // Fails at once if the thread ended without sending, so this never waits for long.
        let _ = installed.recv();
    }
    // The thread is detached: it ends with the process.
    watcher
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use firecraft_engine::{
        About, BuildInfo, Caller, CredentialHome, Engine, Fencing, Ports, StorePorts, StoreSource,
        commands,
    };
    use firecraft_model::Error;
    use firecraft_platform_native::vault::{Fault, Keychain, Zeroizing};
    use firecraft_platform_native::{
        DesktopKeyProtector, FileInstanceLock, OsRandom, PLATFORM, RedbStore, SystemClock,
        TokioSpawner, capabilities,
    };
    use firecraft_ports::{
        BoxFuture, InstanceGuard, InstanceLock as _, KeyProtector, KvStore, Logger, RingBufferSink,
    };
    use firecraft_testkit::covers;

    use super::{Action, Interrupts, SystemInterrupts, on_interrupts};

    /// Interrupts from a list, then none.
    struct Listed(std::vec::IntoIter<bool>);

    impl Interrupts for Listed {
        fn next(&mut self) -> impl Future<Output = bool> + '_ {
            std::future::ready(self.0.next().unwrap_or(false))
        }
    }

    /// Interrupts sent through a channel, for the platform where no safe code can raise one.
    struct Sent(mpsc::Receiver<()>);

    impl Interrupts for Sent {
        fn next(&mut self) -> impl Future<Output = bool> + '_ {
            std::future::ready(self.0.recv().is_ok())
        }
    }

    /// Runs `future` to the end on this thread, sleeping until woken.
    fn park_on<F: Future>(future: F) -> F::Output {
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
        let mut actions = Vec::new();
        let mut three = Listed(vec![true, true, true].into_iter());
        park_on(on_interrupts(&mut three, |action| actions.push(action)));
        assert_eq!(actions, [Action::Cancel, Action::Exit]);
        // When signals cannot be received, nothing happens.
        let mut actions = Vec::new();
        park_on(on_interrupts(
            &mut Listed(Vec::new().into_iter()),
            |action| {
                actions.push(action);
            },
        ));
        assert!(actions.is_empty());
    }

    #[test]
    fn an_interrupt_before_any_command_ends_the_process_and_one_during_a_command_cancels_it() {
        covers!("ARC-035");
        let watcher = super::Watcher::default();
        let exits = AtomicUsize::new(0);
        let exit = || {
            exits.fetch_add(1, Ordering::SeqCst);
        };
        // While the parameters are read there is nothing to cancel: the process ends.
        let stops = || panic!("no command goes on");
        watcher.act(Action::Cancel, exit, stops);
        assert_eq!(exits.load(Ordering::SeqCst), 1);
        // Once a command runs, the first interrupt only cancels it.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut invocation = {
            let _inside = runtime.enter();
            let sink = Arc::new(firecraft_ports::RingBufferSink::default());
            let engine = crate::engine(sink).unwrap();
            engine
                .by(firecraft_engine::Caller::Cli)
                .invoke("app.info", &serde_json::json!({}))
        };
        watcher.watch(invocation.canceller());
        watcher.act(Action::Cancel, exit, stops);
        assert_eq!(exits.load(Ordering::SeqCst), 1, "no exit for the first");
        let outcome = runtime.block_on(invocation.outcome());
        assert_eq!(
            outcome.unwrap_err().code(),
            firecraft_engine::CANCELLED,
            "the command was asked to stop"
        );
        watcher.act(Action::Exit, exit, stops);
        assert_eq!(exits.load(Ordering::SeqCst), 2);
    }

    /// A keychain in memory that keeps the removal of its item waiting until it is let go.
    #[derive(Clone, Default)]
    struct Slow {
        item: Arc<Mutex<Option<Vec<u8>>>>,
        turn: Arc<Mutex<()>>,
        removing: Arc<AtomicBool>,
        let_go: Arc<AtomicBool>,
    }

    impl Keychain for Slow {
        fn read(&self) -> Result<Zeroizing<Vec<u8>>, Fault> {
            let item = self.item.lock().unwrap().clone();
            item.map(Zeroizing::new).ok_or(Fault::Absent)
        }

        fn write(&self, secret: &[u8]) -> Result<(), Fault> {
            *self.item.lock().unwrap() = Some(secret.to_vec());
            Ok(())
        }

        fn delete(&self) -> Result<(), Fault> {
            self.removing.store(true, Ordering::SeqCst);
            while !self.let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.item.lock().unwrap().take();
            Ok(())
        }

        fn turn(&self) -> &Mutex<()> {
            &self.turn
        }
    }

    /// The store in a folder of the test, over that keychain.
    struct Folder(Slow, PathBuf, Logger);

    impl StoreSource for Folder {
        fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
            let lock = FileInstanceLock::new(self.1.clone(), self.2.clone());
            Box::pin(async move { lock.try_acquire().await })
        }

        fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
            let open = RedbStore::open(self.1.clone(), self.2.clone());
            Box::pin(async move { Ok(Arc::new(open.await?) as Arc<dyn KvStore>) })
        }

        fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
            let random = Arc::new(OsRandom);
            Ok(Arc::new(DesktopKeyProtector::new(self.0.clone(), random)))
        }
    }

    /// An interrupt of an erasure that has begun says that it goes on, and the command ends with
    /// what it did: exit code 0 and not 130 (SEC-092).
    #[test]
    fn an_interrupt_of_an_erasure_that_has_begun_says_that_it_goes_on() {
        covers!("ARC-035", "SEC-092");
        let keychain = Slow::default();
        let folder = firecraft_testkit::TempDir::new("cli-interrupt").unwrap();
        let runtime = crate::task_runtime().unwrap();
        runtime.block_on(async {
            let clock = Arc::new(SystemClock::new());
            let about = About {
                build: BuildInfo::this_build(),
                platform: PLATFORM,
                capabilities: capabilities(),
            };
            let logger = Logger::new(Arc::new(RingBufferSink::default()), clock.clone());
            let source = Folder(
                keychain.clone(),
                folder.path().join("store"),
                logger.clone(),
            );
            let engine = Engine::with_store(
                commands::registry(about).unwrap(),
                Ports {
                    spawner: Arc::new(TokioSpawner::current().unwrap()),
                    clock: clock.clone(),
                    logger,
                },
                Some(StorePorts {
                    source: Arc::new(source),
                    random: Arc::new(OsRandom),
                    clock,
                    fencing: Fencing::Exclusive,
                    credentials: CredentialHome::Vault,
                }),
                None,
            );
            assert!(engine.open_store().await.is_open());
            let mut erasure = engine.by(Caller::Cli).invoke_confirming(
                "data.erase_all",
                &serde_json::json!({}),
                vec!["erase".to_owned()],
            );
            while !keychain.removing.load(Ordering::SeqCst) {
                assert!(!erasure.is_ended());
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            let watcher = super::Watcher::default();
            watcher.watch(erasure.canceller());
            let mut said = false;
            let exit = || panic!("the first interrupt does not end the process");
            watcher.act(Action::Cancel, exit, || said = true);
            assert!(said);
            keychain.let_go.store(true, Ordering::SeqCst);
            erasure.outcome().await.unwrap();
        });
        assert!(keychain.item.lock().unwrap().is_none());
    }

    #[test]
    fn the_second_interrupt_ends_the_process_while_the_command_never_yields() {
        // The command's thread spins without yielding, as a command that never awaits would
        // keep a current-thread runtime. The watcher, on its own thread, still sees both
        // interrupts; its "exit" is recorded here instead of ending the test process.
        //
        // On Unix the interrupts are real SIGINTs, sent to this process with `kill` and caught
        // by the same handler the CLI installs. On Windows no safe code can raise a console
        // Ctrl+C (that takes `GenerateConsoleCtrlEvent`, through `unsafe`), so they come
        // through a channel there.
        covers!("ARC-035");
        let exited = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (exit_flag, cancel_flag) = (Arc::clone(&exited), Arc::clone(&cancelled));
        let (ready, listening) = mpsc::channel::<bool>();
        let (send, receive) = mpsc::channel::<()>();
        let receive = Mutex::new(Some(receive));
        let watcher = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_io()
                .build()
                .unwrap();
            runtime.block_on(async {
                let act = |action| match action {
                    Action::Cancel => cancel_flag.store(true, Ordering::SeqCst),
                    Action::Exit => exit_flag.store(true, Ordering::SeqCst),
                };
                if cfg!(unix) {
                    let mut interrupts = SystemInterrupts::listen().unwrap();
                    ready.send(true).unwrap();
                    on_interrupts(&mut interrupts, act).await;
                } else {
                    ready.send(false).unwrap();
                    let channel = receive.lock().unwrap().take().unwrap();
                    on_interrupts(&mut Sent(channel), act).await;
                }
            });
        });
        let real = listening.recv().unwrap();
        let interrupt = || {
            if real {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "on Unix the test sends real interrupts to its own process with `kill`"
                )]
                let status = std::process::Command::new("kill")
                    .args(["-INT", &std::process::id().to_string()])
                    .status()
                    .unwrap();
                assert!(status.success());
            } else {
                send.send(()).unwrap();
            }
        };
        let deadline = Instant::now().checked_add(Duration::from_secs(10)).unwrap();
        interrupt();
        // The spinning "command": no await, no yield, only a check of the outcome.
        while !cancelled.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < deadline,
                "the first interrupt was not seen"
            );
            std::hint::spin_loop();
        }
        assert!(
            !exited.load(Ordering::SeqCst),
            "the first interrupt only cancels"
        );
        interrupt();
        while !exited.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < deadline,
                "the second interrupt was not seen"
            );
            std::hint::spin_loop();
        }
        watcher.join().unwrap();
    }
}
