//! An opening of the store whose command is cancelled, and an erasure whose keychain answers late,
//! on the desktop's own adapters: the store's file in the test's own folder, and the device-bound
//! key in a file there, behind a keychain that a test can keep from answering (ARC-037, ARC-045,
//! LOC-062, SEC-092).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;

use std::future::Future as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use end_to_end::Machine;
use firecraft_engine::{
    About, BuildInfo, CANCELLED, Caller, CredentialHome, Engine, Fencing, Ports, StorePorts,
    StoreSource, StoreState, commands,
};
use firecraft_model::Error;
use firecraft_platform_native::store_setup::{FileKeychain, TEST_KEY_FILE};
use firecraft_platform_native::vault::{Fault, KEYCHAIN_TIME_LIMIT, Keychain, Zeroizing};
use firecraft_platform_native::{
    DesktopKeyProtector, FileInstanceLock, OsRandom, PLATFORM, RedbStore, SystemClock,
    TokioSpawner, capabilities, enable_drivers,
};
use firecraft_ports::{
    BoxFuture, InstanceGuard, InstanceLock, KeyProtector, KeyUnavailable, KvStore, Logger,
    RingBufferSink,
};
use firecraft_testkit::covers;
use serde_json::{Value, json};

/// How long a test waits for what must happen.
const LONG: Duration = Duration::from_secs(20);

/// A keychain whose writes and removals wait while it is shut.
#[derive(Clone)]
struct Gated {
    item: FileKeychain,
    shut: Arc<(Mutex<bool>, Condvar)>,
    writing: Arc<AtomicBool>,
    writes: Arc<AtomicUsize>,
    /// Whether it refuses a removal once it answers.
    refuses: Arc<AtomicBool>,
    /// How long a call may take.
    limit: Duration,
    /// Its own, so that tests that run at once in one process do not share it.
    turn: Arc<Mutex<()>>,
}

impl Gated {
    /// Waits while it is shut.
    fn pass(&self) {
        let shut = self.shut.0.lock().unwrap();
        drop(self.shut.1.wait_while(shut, |shut| *shut).unwrap());
    }

    /// Opens it, and waits until what it held has ended.
    fn settles(&self) {
        self.shut(false);
        let deadline = Instant::now() + LONG;
        while self.turn().try_lock().is_err() {
            assert!(Instant::now() < deadline, "the change never ended");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn shut(&self, shut: bool) {
        *self.shut.0.lock().unwrap() = shut;
        self.shut.1.notify_all();
    }
}

impl Keychain for Gated {
    fn read(&self) -> Result<Zeroizing<Vec<u8>>, Fault> {
        self.item.read()
    }

    fn write(&self, secret: &[u8]) -> Result<(), Fault> {
        self.writing.store(true, Ordering::SeqCst);
        self.pass();
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.item.write(secret)
    }

    fn delete(&self) -> Result<(), Fault> {
        self.pass();
        if self.refuses.load(Ordering::SeqCst) {
            return Err(Fault::Unavailable(KeyUnavailable::Failed));
        }
        self.item.delete()
    }

    fn turn(&self) -> &Mutex<()> {
        &self.turn
    }
}

/// The desktop store in `folder`.
struct Folder {
    folder: PathBuf,
    keychain: Gated,
    logger: Logger,
}

impl StoreSource for Folder {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        let lock = FileInstanceLock::new(self.folder.join("store"), self.logger.clone());
        Box::pin(async move { lock.try_acquire().await })
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        let open = RedbStore::open(self.folder.join("store"), self.logger.clone());
        Box::pin(async move { Ok(Arc::new(open.await?) as Arc<dyn KvStore>) })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        let keys = DesktopKeyProtector::new(self.keychain.clone(), Arc::new(OsRandom));
        Ok(Arc::new(keys.with_time_limit(self.keychain.limit)))
    }
}

/// A program on the store of a machine, from its start to its end.
struct Program {
    engine: Engine,
    runtime: tokio::runtime::Runtime,
}

impl Program {
    fn start(machine: &Machine, keychain: &Gated) -> Self {
        let runtime = enable_drivers(&mut tokio::runtime::Builder::new_current_thread())
            .build()
            .unwrap();
        let clock = Arc::new(SystemClock::new());
        let logger = Logger::new(Arc::new(RingBufferSink::default()), clock.clone());
        let ports = Ports {
            spawner: Arc::new(TokioSpawner::new(runtime.handle().clone())),
            clock: clock.clone(),
            logger: logger.clone(),
        };
        let store = StorePorts {
            source: Arc::new(Folder {
                folder: machine.data(),
                keychain: keychain.clone(),
                logger,
            }),
            random: Arc::new(OsRandom),
            clock,
            fencing: Fencing::Exclusive,
            credentials: CredentialHome::Vault,
        };
        let registry = commands::registry(About {
            build: BuildInfo::this_build(),
            platform: PLATFORM,
            capabilities: capabilities(),
        })
        .unwrap();
        Self {
            engine: Engine::with_store(registry, ports, Some(store), None),
            runtime,
        }
    }

    fn run(&self, id: &str, params: &Value) -> Result<Value, Error> {
        self.confirmed(id, params, Vec::new())
    }

    fn erase(&self) -> Result<Value, Error> {
        self.confirmed("data.erase_all", &json!({}), vec!["erase".to_owned()])
    }

    fn confirmed(&self, id: &str, params: &Value, given: Vec<String>) -> Result<Value, Error> {
        let invoker = self.engine.by(Caller::Interface);
        self.runtime.block_on(async {
            let mut invocation = invoker.invoke_confirming(id, params, given);
            tokio::time::timeout(LONG, invocation.outcome())
                .await
                .expect("the command ends")
        })
    }

    fn theme(&self) -> Value {
        let shown = self.run("settings.get", &json!({"key": "appearance.theme"}));
        shown.unwrap()["settings"][0]["value"].clone()
    }
}

fn gated(machine: &Machine) -> Gated {
    Gated {
        item: FileKeychain::new(machine.data().join(TEST_KEY_FILE)),
        shut: Arc::default(),
        writing: Arc::default(),
        writes: Arc::default(),
        refuses: Arc::default(),
        limit: KEYCHAIN_TIME_LIMIT,
        turn: Arc::default(),
    }
}

fn dark() -> Value {
    json!({"key": "appearance.theme", "value": "dark"})
}

/// The use of the store straight after a dropped opening finds the store: the dropped one's thread
/// does not hold the file against it as another program would (ARC-045).
#[test]
fn the_store_opens_straight_after_an_opening_that_was_dropped() {
    covers!(E: "ARC-045");
    let machine = Machine::new("cli-opening-dropped");
    let keychain = gated(&machine);
    for turn in 0..40 {
        let program = Program::start(&machine, &keychain);
        program.runtime.block_on(async {
            let mut opening = Box::pin(program.engine.open_store());
            std::future::poll_fn(|context| {
                assert!(opening.as_mut().poll(context).is_pending(), "turn {turn}");
                Poll::Ready(())
            })
            .await;
        });
        program
            .run("settings.set", &dark())
            .unwrap_or_else(|error| panic!("turn {turn}: {error:?}"));
    }
    assert_eq!(keychain.writes.load(Ordering::SeqCst), 1);
}

/// A command cancelled while the keychain keeps the making of the key ends at once, and so does the
/// program. The next command waits for the same opening, one key is made, and the next start reads
/// what was saved (LOC-062, ARC-037).
#[test]
fn a_cancel_ends_at_once_and_the_next_command_waits_for_the_same_key() {
    covers!("ARC-037", "LOC-062");
    let machine = Machine::new("cli-opening-key");
    let keychain = gated(&machine);
    keychain.shut(true);
    let program = Program::start(&machine, &keychain);
    let invoker = program.engine.by(Caller::Interface);
    program.runtime.block_on(async {
        let mut first = invoker.invoke("settings.set", &dark());
        tokio::time::timeout(LONG, async {
            while !keychain.writing.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("the key is being written");
        first.cancel();
        // The keychain is still shut: neither the cancel nor the end of the program waits for it.
        let ended = tokio::time::timeout(LONG, first.outcome()).await;
        assert_eq!(ended.unwrap().unwrap_err().code(), CANCELLED);
        tokio::time::timeout(LONG, program.engine.finish())
            .await
            .expect("the program ends");
        assert_eq!(program.engine.store_state(), StoreState::Opening);

        let params = dark();
        let mut next = invoker.invoke("settings.set", &params);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!next.is_ended());
        assert_eq!(keychain.writes.load(Ordering::SeqCst), 0);
        keychain.shut(false);
        let ended = tokio::time::timeout(LONG, next.outcome()).await;
        ended.unwrap().unwrap();
    });
    drop((invoker, program));
    assert_eq!(keychain.writes.load(Ordering::SeqCst), 1);
    let shown = Program::start(&machine, &keychain)
        .run("settings.get", &json!({"key": "appearance.theme"}))
        .unwrap();
    assert_eq!(shown["settings"][0]["value"], "dark");
}

/// An erasure whose keychain does not answer in time ends with that error, and the removal of the
/// key may still come to pass. Until it has ended the store stays closed, so nothing is reported
/// as saved that the removal makes unreadable. Then the key is gone and a second erasure finishes
/// the first, or it is still there and everything saved is as it was (LOC-062, SEC-092).
#[test]
fn nothing_is_saved_while_a_late_removal_of_the_key_may_come_to_pass() {
    covers!("LOC-062", "SEC-092", "LOC-016");
    for refused in [false, true] {
        let machine = Machine::new("cli-erasure-late");
        let mut keychain = gated(&machine);
        let program = Program::start(&machine, &keychain);
        program.run("settings.set", &dark()).unwrap();
        drop(program);

        keychain.limit = Duration::from_millis(200);
        keychain.refuses.store(refused, Ordering::SeqCst);
        let program = Program::start(&machine, &keychain);
        assert_eq!(program.theme(), "dark");
        keychain.shut(true);
        let error = program.erase().unwrap_err();
        assert_eq!(error.code().as_str(), "keys.keychain_unavailable");
        let light = json!({"key": "appearance.theme", "value": "light"});
        for _ in 0..2 {
            let error = program.run("settings.set", &light).unwrap_err();
            assert_eq!(error.code().as_str(), "store.unavailable", "{error:?}");
            let state = program.engine.store_state();
            let cause = state.error().and_then(|error| error.fact("cause"));
            let cause = cause.and_then(|cause| cause.as_text());
            assert_eq!(cause, Some("timed_out"), "{state:?}");
            program.run("store.open", &json!({})).unwrap();
        }

        keychain.settles();
        program.run("store.open", &json!({})).unwrap();
        if refused {
            assert_eq!(program.theme(), "dark");
        } else {
            let state = program.engine.store_state();
            let code = state.error().map(|error| error.code().as_str());
            assert_eq!(code, Some("store.key.not_found"), "{state:?}");
            program.erase().unwrap();
            assert_eq!(program.theme(), "system");
        }
        program.run("settings.set", &light).unwrap();
        drop(program);
        assert_eq!(Program::start(&machine, &keychain).theme(), "light");
    }
}
