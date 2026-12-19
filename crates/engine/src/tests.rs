//! Tests of the registry, invocation, events, cancellation, notification and logging, with the
//! fakes of `firecraft-ports` (QA-060): tasks run only when a test runs the fake spawner, and
//! time moves only when it advances the fake clock.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll, Wake, Waker};
use std::time::Duration;

use firecraft_model::{Category, Confirm, Effect, Error, FactValue, Level, RunsAs, Scope, Undo};
use firecraft_model::{UtcTime, error_code};
use firecraft_ports::fakes::{FakeClock, FakeLogSink, FakeSpawner, block_on};
use firecraft_ports::{BoxFuture, CapabilityReport, Logger, PlatformKind, PortKind, Support};
use firecraft_testkit::covers;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::commands::{self, AppInfo, AppInfoParams};
use crate::{
    About, BuildInfo, CANCELLED, Command, CommandMeta, Context, Engine, Event, Invocation,
    NOT_FOUND, Ports, Progress, Registry,
};

/// A future that stays pending until the test opens the gate. Clones share the gate.
#[derive(Clone, Default)]
struct Gate {
    state: Arc<Mutex<(bool, Option<Waker>)>>,
}

impl Gate {
    fn open(&self) {
        let waker = {
            let mut state = self.state.lock().unwrap();
            state.0 = true;
            state.1.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn wait(&self) -> GateWait {
        GateWait { gate: self.clone() }
    }
}

struct GateWait {
    gate: Gate,
}

impl Future for GateWait {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut TaskContext<'_>) -> Poll<()> {
        let mut state = self.gate.state.lock().unwrap();
        if state.0 {
            Poll::Ready(())
        } else {
            state.1 = Some(context.waker().clone());
            Poll::Pending
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CountParams {
    /// How many steps to take.
    to: u32,
}

/// Counts to `to`, reporting each step as progress and as a partial result, and waits at the gate
/// before each step.
#[derive(Clone, Default)]
struct Count {
    gate: Gate,
    steps_taken: Arc<AtomicUsize>,
}

impl Command for Count {
    type Params = CountParams;
    type Output = u32;

    const META: CommandMeta = CommandMeta {
        id: "test.numbers.count",
        title: "Count",
        summary: "Counts.",
        effect: Effect::Read,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Job,
        undo: Undo::None,
        confirm: Confirm::None,
    };

    fn run<'a>(
        &'a self,
        params: CountParams,
        context: Context,
    ) -> BoxFuture<'a, Result<u32, Error>> {
        Box::pin(async move {
            for step in 0..params.to {
                self.gate.wait().await;
                self.steps_taken.fetch_add(1, Ordering::SeqCst);
                context.progress(Progress {
                    done: u64::from(step),
                    total: Some(u64::from(params.to)),
                });
                context.partial_result(&step)?;
            }
            Ok(params.to)
        })
    }
}

/// Always fails.
struct Fail;

impl Command for Fail {
    type Params = ();
    type Output = ();

    const META: CommandMeta = CommandMeta {
        id: "test.things.fail",
        title: "Fail",
        summary: "Fails.",
        effect: Effect::Write,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
    };

    fn run<'a>(&'a self, (): (), _context: Context) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async {
            Err(
                Error::new(Category::NotFound, error_code!("test.thing_missing"))
                    .with_fact("thing", "widget"),
            )
        })
    }
}

/// Counts how often it is polled, and needs `yields` turns of the spawner to finish.
struct Slow {
    polls: Arc<AtomicUsize>,
    yields: usize,
}

impl Command for Slow {
    type Params = ();
    type Output = usize;

    const META: CommandMeta = CommandMeta {
        id: "test.things.slow",
        title: "Slow",
        summary: "Takes many turns.",
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
    };

    fn run<'a>(&'a self, (): (), context: Context) -> BoxFuture<'a, Result<usize, Error>> {
        Box::pin(async move {
            for _ in 0..self.yields {
                self.polls.fetch_add(1, Ordering::SeqCst);
                context.yield_now().await;
            }
            Ok(self.yields)
        })
    }
}

struct Harness {
    spawner: FakeSpawner,
    clock: FakeClock,
    log: FakeLogSink,
    notified: Arc<AtomicUsize>,
    count: Count,
    slow_polls: Arc<AtomicUsize>,
    engine: Engine,
}

fn about() -> About {
    About {
        build: BuildInfo {
            version: "1.2.3",
            commit: "0123456789abcdef0123456789abcdef01234567",
            date: "2026-12-19",
        },
        platform: PlatformKind::Desktop,
        capabilities: CapabilityReport::new()
            .with(PortKind::Clock, None, Support::Supported)
            .with(
                PortKind::Process,
                None,
                Support::Unsupported(error_code!("capability.not_built_yet")),
            ),
    }
}

fn harness() -> Harness {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let log = FakeLogSink::new();
    let notified = Arc::new(AtomicUsize::new(0));
    let count = Count::default();
    let slow_polls = Arc::new(AtomicUsize::new(0));
    let mut registry = commands::registry(about()).unwrap();
    registry.register(count.clone()).unwrap();
    registry.register(Fail).unwrap();
    registry
        .register(Slow {
            polls: Arc::clone(&slow_polls),
            yields: 1_000,
        })
        .unwrap();
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(log.clone()), Arc::new(clock.clone())),
    };
    let counter = Arc::clone(&notified);
    let notify: Arc<dyn crate::Notify> = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    Harness {
        engine: Engine::new(registry, ports, Some(notify)),
        spawner,
        clock,
        log,
        notified,
        count,
        slow_polls,
    }
}

fn drain<T>(invocation: &Invocation<T>) -> Vec<Event<T>> {
    std::iter::from_fn(|| invocation.try_next()).collect()
}

/// Checks the order of the module documentation of `invocation`:
/// `(Started (Progress | PartialResult)*)? (Finished | Failed | Cancelled)`.
fn assert_well_ordered<T: std::fmt::Debug>(events: &[Event<T>]) {
    let Some((last, before)) = events.split_last() else {
        panic!("no events");
    };
    assert!(last.is_terminal(), "{events:?}");
    match before.split_first() {
        None => assert!(!matches!(last, Event::Finished(_)), "{events:?}"),
        Some((first, middle)) => {
            assert!(matches!(first, Event::Started), "{events:?}");
            assert!(
                middle
                    .iter()
                    .all(|event| matches!(event, Event::Progress(_) | Event::PartialResult(_))),
                "{events:?}"
            );
        }
    }
}

#[test]
fn the_registry_lists_specs_in_order_with_schemas() {
    covers!("ARC-035", "ARC-031");
    let h = harness();
    let ids: Vec<&str> = h
        .engine
        .registry()
        .specs()
        .map(|s| s.id().as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "app.info",
            "test.numbers.count",
            "test.things.fail",
            "test.things.slow"
        ]
    );
    let spec = h.engine.registry().spec("test.numbers.count").unwrap();
    assert_eq!(spec.meta().effect, Effect::Read);
    let json = spec.to_json();
    assert_eq!(json["id"], "test.numbers.count");
    assert_eq!(json["effect"], "read");
    assert_eq!(json["external"], false);
    assert_eq!(json["scope"], "app");
    assert_eq!(json["runs_as"], "job");
    assert_eq!(json["undo"], "none");
    assert_eq!(json["confirm"], "none");
    assert_eq!(json["params"]["type"], "object");
    assert_eq!(json["params"]["properties"]["to"]["type"], "integer");
    assert_eq!(json["params"]["required"], json!(["to"]));
    assert_eq!(json["params"]["additionalProperties"], false);
    assert_eq!(json["result"]["type"], "integer");
    assert!(h.engine.registry().spec("nothing.here").is_none());
    assert_eq!(h.engine.registry().len(), 4);
    assert!(!h.engine.registry().is_empty());
}

#[test]
fn the_registry_refuses_a_duplicate_or_malformed_id() {
    covers!("ARC-031", "QA-022");
    let mut registry = Registry::new();
    registry.register(Fail).unwrap();
    let duplicate = registry.register(Fail).unwrap_err();
    assert_eq!(duplicate.code().as_str(), "registry.duplicate_id");
    assert_eq!(duplicate.category(), Category::Internal);

    struct Malformed;
    impl Command for Malformed {
        type Params = ();
        type Output = ();
        const META: CommandMeta = CommandMeta {
            id: "Not.An.Id",
            ..Fail::META
        };
        fn run<'a>(&'a self, (): (), _: Context) -> BoxFuture<'a, Result<(), Error>> {
            Box::pin(async { Ok(()) })
        }
    }
    let malformed = registry.register(Malformed).unwrap_err();
    assert_eq!(malformed.code().as_str(), "registry.malformed_id");
    assert_eq!(registry.len(), 1);
}

#[test]
fn every_registered_command_is_in_the_registry_file_and_the_reverse() {
    covers!("QA-022");
    let file = include_str!("../../../registries/commands.txt");
    let mut allocated: Vec<&str> = file
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    allocated.sort_unstable();
    let registry = commands::registry(about()).unwrap();
    let registered: Vec<&str> = registry.specs().map(|spec| spec.id().as_str()).collect();
    assert_eq!(
        registered, allocated,
        "the built-in commands and registries/commands.txt differ"
    );
}

#[test]
fn a_command_delivers_started_progress_partial_results_and_finished_in_order() {
    covers!("ARC-036");
    let h = harness();
    h.count.gate.open();
    let invocation = h.engine.invoke("test.numbers.count", &json!({"to": 2}));
    // Nothing has run yet: invoke only queued the task.
    assert!(invocation.try_next().is_none());
    h.spawner.run_until_stalled();
    let events = drain(&invocation);
    assert_eq!(
        events,
        [
            Event::Started,
            Event::Progress(Progress {
                done: 0,
                total: Some(2)
            }),
            Event::PartialResult(json!(0)),
            Event::Progress(Progress {
                done: 1,
                total: Some(2)
            }),
            Event::PartialResult(json!(1)),
            Event::Finished(json!(2)),
        ]
    );
    assert_well_ordered(&events);
    assert!(invocation.is_ended());
    // Nothing follows the terminal event.
    h.spawner.run_until_stalled();
    assert!(invocation.try_next().is_none());
    assert_eq!(block_on(invocation.next()), Some(None));
}

#[test]
fn a_failure_is_one_terminal_event_with_the_commands_error() {
    covers!("ARC-036");
    let h = harness();
    let invocation = h.engine.invoke("test.things.fail", &Value::Null);
    h.spawner.run_until_stalled();
    let events = drain(&invocation);
    assert_well_ordered(&events);
    let [Event::Started, Event::Failed(error)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(error.code().as_str(), "test.thing_missing");
    assert_eq!(error.category(), Category::NotFound);
}

#[test]
fn cancelling_a_running_command_drops_its_work_and_ends_with_cancelled() {
    covers!("ARC-036", "ARC-037");
    let h = harness();
    let invocation = h.engine.invoke("test.numbers.count", &json!({"to": 3}));
    h.spawner.run_until_stalled();
    // The command waits at the gate before its first step.
    assert_eq!(drain(&invocation), [Event::Started]);
    invocation.cancel();
    h.count.gate.open();
    h.spawner.run_until_stalled();
    assert_eq!(drain(&invocation), [Event::Cancelled]);
    assert_eq!(h.count.steps_taken.load(Ordering::SeqCst), 0, "no step ran");
    assert_eq!(h.spawner.pending(), 0, "the task ended");
    // Cancelling again, or later, changes nothing.
    invocation.cancel();
    h.spawner.run_until_stalled();
    assert!(invocation.try_next().is_none());
}

#[test]
fn cancelling_before_the_task_starts_gives_only_cancelled() {
    covers!("ARC-036", "ARC-037");
    let h = harness();
    h.count.gate.open();
    let invocation = h.engine.invoke("test.numbers.count", &json!({"to": 3}));
    // From a clone of the cancel handle, as a Ctrl+C handler would.
    let canceller = invocation.canceller();
    canceller.clone().cancel();
    h.spawner.run_until_stalled();
    let events = drain(&invocation);
    assert_eq!(events, [Event::Cancelled]);
    assert_well_ordered(&events);
    assert_eq!(h.count.steps_taken.load(Ordering::SeqCst), 0);
}

#[test]
fn a_cancelled_outcome_is_an_error_of_category_cancelled() {
    covers!("ARC-036");
    let h = harness();
    let invocation = h.engine.invoke("test.numbers.count", &json!({"to": 1}));
    invocation.cancel();
    h.spawner.run_until_stalled();
    let error = block_on(invocation.outcome()).unwrap().unwrap_err();
    assert_eq!(error.category(), Category::Cancelled);
    assert_eq!(error.code(), CANCELLED);
}

#[test]
fn the_engine_notifies_once_per_event_and_never_while_idle() {
    covers!("ARC-043");
    let h = harness();
    let invocation = h.engine.invoke("test.numbers.count", &json!({"to": 1}));
    assert_eq!(h.notified.load(Ordering::SeqCst), 0);
    h.spawner.run_until_stalled();
    // Started, then the command waits at the gate.
    assert_eq!(h.notified.load(Ordering::SeqCst), 1);
    // Idle: running the spawner and polling the handle again produce no notification.
    for _ in 0..10 {
        h.spawner.run_until_stalled();
        let _ = invocation.try_next();
    }
    assert_eq!(h.notified.load(Ordering::SeqCst), 1);
    h.count.gate.open();
    h.spawner.run_until_stalled();
    // Progress, partial result, finished.
    assert_eq!(h.notified.load(Ordering::SeqCst), 4);
    // A refusal notifies too, at once.
    let _refused = h.engine.invoke("no.such.command", &json!({}));
    assert_eq!(h.notified.load(Ordering::SeqCst), 5);
}

#[test]
fn awaiting_the_next_event_wakes_when_one_arrives() {
    covers!("ARC-036", "ARC-040");
    struct CountWakes(AtomicUsize);
    impl Wake for CountWakes {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let h = harness();
    h.count.gate.open();
    let invocation = h.engine.invoke("test.numbers.count", &json!({"to": 1}));
    let wakes = Arc::new(CountWakes(AtomicUsize::new(0)));
    let waker = Waker::from(Arc::clone(&wakes));
    let mut context = TaskContext::from_waker(&waker);
    let mut next = invocation.next();
    assert!(Pin::new(&mut next).poll(&mut context).is_pending());
    h.spawner.run_until_stalled();
    assert_eq!(wakes.0.load(Ordering::SeqCst), 1);
    assert_eq!(
        Pin::new(&mut next).poll(&mut context),
        Poll::Ready(Some(Event::Started))
    );
    assert_eq!(block_on(invocation.outcome()).unwrap(), Ok(json!(1)));
}

#[test]
fn parameters_that_do_not_fit_are_refused_with_the_path_before_anything_runs() {
    covers!("ARC-035", "ARC-036");
    let h = harness();
    let invocation = h
        .engine
        .invoke("test.numbers.count", &json!({"to": "three"}));
    let events = drain(&invocation);
    assert_well_ordered(&events);
    let [Event::Failed(error)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(error.category(), Category::InvalidInput);
    assert_eq!(error.code().as_str(), "command.params.invalid");
    assert_eq!(
        error.fact("problem"),
        Some(FactValue::Static("invalid_type"))
    );
    assert_eq!(error.fact("path"), Some(FactValue::Static("to")));
    assert_eq!(h.spawner.pending(), 0, "nothing was spawned");

    let missing = h.engine.invoke("test.numbers.count", &json!({}));
    let events = drain(&missing);
    let [Event::Failed(error)] = events.as_slice() else {
        panic!("expected a refusal");
    };
    assert_eq!(
        error.fact("problem"),
        Some(FactValue::Static("missing_field"))
    );
    assert_eq!(error.fact("path"), Some(FactValue::Static("to")));
}

#[test]
fn an_unknown_command_is_refused_as_not_found() {
    covers!("ARC-035", "ARC-036");
    let h = harness();
    for id in ["no.such.command", "Not A Command", ""] {
        let invocation = h.engine.invoke(id, &json!({}));
        let events = drain(&invocation);
        let [Event::Failed(error)] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(error.category(), Category::NotFound);
        assert_eq!(error.code(), NOT_FOUND);
    }
    // The ID the caller typed is not logged: it is run-time text.
    let records = h.log.records();
    assert_eq!(records.len(), 3);
    assert!(records.iter().all(|record| record.command().is_none()));
}

#[test]
fn a_slow_command_never_runs_on_the_polling_side() {
    // ARC-040, instrumented: the interface's side of an invocation is `invoke` and one
    // `try_next` per frame. However long the command takes, neither of them runs any of its
    // work, so a frame's cost does not depend on the command.
    covers!("ARC-040");
    let h = harness();
    let invocation = h.engine.invoke("test.things.slow", &Value::Null);
    assert_eq!(h.slow_polls.load(Ordering::SeqCst), 0, "invoke ran no work");
    for _frame in 0..100 {
        assert!(invocation.try_next().is_none());
    }
    assert_eq!(
        h.slow_polls.load(Ordering::SeqCst),
        0,
        "polling ran no work"
    );
    // The work happens on the spawner, in 1 000 turns.
    h.spawner.run_until_stalled();
    assert_eq!(h.slow_polls.load(Ordering::SeqCst), 1_000);
    let events = drain(&invocation);
    assert_eq!(events, [Event::Started, Event::Finished(json!(1_000))]);
}

#[test]
fn the_engine_logs_start_and_outcome_without_parameters_or_results() {
    covers!("ARC-081", "SEC-040");
    let h = harness();
    let invocation = h.engine.invoke("test.numbers.count", &json!({"to": 1}));
    h.spawner.run_until_stalled();
    h.clock.advance(Duration::from_millis(25));
    h.count.gate.open();
    h.spawner.run_until_stalled();
    assert!(drain(&invocation).last().is_some_and(Event::is_terminal));
    let failed = h.engine.invoke("test.things.fail", &json!(null));
    h.spawner.run_until_stalled();
    drop(failed);
    let lines: Vec<String> = h.log.records().iter().map(ToString::to_string).collect();
    assert_eq!(
        lines,
        [
            "INFO command started command=test.numbers.count effect=read",
            "INFO command finished command=test.numbers.count effect=read duration_ms=25",
            "INFO command started command=test.things.fail effect=write",
            "WARN command failed command=test.things.fail code=test.thing_missing effect=write \
             duration_ms=0 category=not_found",
        ]
    );
    // The error's own facts may describe the input, so they are left out.
    assert!(!lines.concat().contains("widget"));
    let entries = h.log.entries();
    assert_eq!(entries[1].time.to_string(), "2025-12-19T00:00:00.025Z");
    assert_eq!(entries[1].record.level(), Level::Info);
}

#[test]
fn a_task_the_spawner_refuses_ends_the_invocation_instead_of_hanging() {
    covers!("ARC-036", "ARC-004");
    let h = harness();
    h.spawner.faults().fail_next(
        FakeSpawner::SPAWN,
        Error::new(Category::Internal, error_code!("test.shutting_down")),
    );
    let invocation = h.engine.invoke("app.info", &json!({}));
    let events = drain(&invocation);
    let [Event::Failed(error)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(error.code().as_str(), "command.abandoned");
    assert!(
        h.log
            .records()
            .iter()
            .any(|record| record.code().map(|c| c.as_str()) == Some("test.shutting_down"))
    );
}

#[test]
fn app_info_reports_the_build_the_platform_and_the_capabilities() {
    covers!("ARC-083", "ARC-022");
    let h = harness();
    let typed = h.engine.call::<AppInfo>(AppInfoParams {});
    let json = h.engine.invoke("app.info", &json!({}));
    h.spawner.run_until_stalled();
    let output = block_on(typed.outcome()).unwrap().unwrap();
    assert_eq!(output.version, "1.2.3");
    assert_eq!(output.commit, "0123456789abcdef0123456789abcdef01234567");
    assert_eq!(output.build_date, "2026-12-19");
    assert_eq!(output.platform, "desktop");
    let value = block_on(json.outcome()).unwrap().unwrap();
    assert_eq!(
        value,
        json!({
            "version": "1.2.3",
            "commit": "0123456789abcdef0123456789abcdef01234567",
            "build_date": "2026-12-19",
            "platform": "desktop",
            "capabilities": [
                {"port": "clock", "operation": null, "supported": true, "reason": null},
                {
                    "port": "process",
                    "operation": null,
                    "supported": false,
                    "reason": "capability.not_built_yet"
                },
            ],
        })
    );
    // `app.info` takes `{}` and nothing else.
    let extra = h.engine.invoke("app.info", &json!({"verbose": true}));
    let events = drain(&extra);
    let [Event::Failed(error)] = events.as_slice() else {
        panic!("expected a refusal");
    };
    assert_eq!(
        error.fact("problem"),
        Some(FactValue::Static("unknown_field"))
    );
    let spec = h.engine.registry().spec("app.info").unwrap().meta();
    assert_eq!(
        (spec.effect, spec.external, spec.scope, spec.runs_as),
        (Effect::Local, false, Scope::App, RunsAs::Call)
    );
}

#[test]
fn a_typed_call_of_an_unregistered_command_is_not_found() {
    covers!("ARC-036");
    let h = harness();
    let engine = Engine::new(Registry::new(), h.engine_ports(), None);
    let invocation = engine.call::<AppInfo>(AppInfoParams {});
    let error = block_on(invocation.outcome()).unwrap().unwrap_err();
    assert_eq!(error.code(), NOT_FOUND);
}

#[test]
fn this_builds_information_is_well_formed() {
    covers!("ARC-083");
    let build = BuildInfo::this_build();
    assert_eq!(build.version, env!("CARGO_PKG_VERSION"));
    assert!(
        build.commit == BuildInfo::UNKNOWN
            || (build.commit.len() == 40 && build.commit.bytes().all(|b| b.is_ascii_hexdigit())),
        "{}",
        build.commit
    );
    let date = build.date.as_bytes();
    assert!(
        build.date == BuildInfo::UNKNOWN
            || (date.len() == 10
                && date[4] == b'-'
                && date[7] == b'-'
                && build
                    .date
                    .replace('-', "")
                    .bytes()
                    .all(|b| b.is_ascii_digit())),
        "{}",
        build.date
    );
}

impl Harness {
    fn engine_ports(&self) -> Ports {
        Ports {
            spawner: Arc::new(self.spawner.clone()),
            clock: Arc::new(self.clock.clone()),
            logger: Logger::new(Arc::new(self.log.clone()), Arc::new(self.clock.clone())),
        }
    }
}
