//! Tests of the registry, invocation, events, cancellation, notification and logging, with the
//! fakes of `firecraft-ports` (QA-060): tasks run only when a test runs the fake spawner, and
//! time moves only when it advances the fake clock.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll, Wake, Waker};
use std::time::Duration;

use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, Level, RunsAs, Scope, Undo};
use firecraft_model::{UtcTime, error_code, text};
use firecraft_ports::fakes::{FakeClock, FakeLogSink, FakeSpawner, block_on};
use firecraft_ports::{BoxFuture, CapabilityReport, Logger, PlatformKind, PortKind, Support};
use firecraft_testkit::covers;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::commands::{self, AppInfo, AppInfoParams};
use crate::{
    About, BuildInfo, CANCELLED, Command, CommandMeta, Context, Engine, Event, Invocation,
    NOT_FOUND, PANICKED, PARTIAL_RESULTS_CAPACITY, Ports, Progress, Registry,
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
        id: text!("test.numbers.count"),
        title: key!("Count"),
        summary: key!("Counts."),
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
                context.partial_result(&step).await?;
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
        id: text!("test.things.fail"),
        title: key!("Fail"),
        summary: key!("Fails."),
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
                    .with_fact(text!("thing"), text!("widget")),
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
        id: text!("test.things.slow"),
        title: key!("Slow"),
        summary: key!("Takes many turns."),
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

fn drain<T>(invocation: &mut Invocation<T>) -> Vec<Event<T>> {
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
    // The schema states the range of a `u32`, as the deserializer enforces it.
    assert_eq!(json["params"]["properties"]["to"]["minimum"], 0);
    assert_eq!(json["params"]["properties"]["to"]["maximum"], u32::MAX);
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
            id: text!("Not.An.Id"),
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

/// The allocation rule of QA-022 for an append-only file: every registered ID is allocated, and
/// every allocated ID is registered or withdrawn, never both.
fn allocation_problems(
    allocated: &[&str],
    registered: &[&str],
    withdrawn: &[commands::Withdrawn],
) -> Vec<String> {
    let is_withdrawn = |id: &str| withdrawn.iter().any(|entry| entry.id == id);
    let mut problems = Vec::new();
    for id in registered {
        if !allocated.contains(id) {
            problems.push(format!(
                "{id} is registered but not in registries/commands.txt"
            ));
        }
        if is_withdrawn(id) {
            problems.push(format!("{id} is registered and listed as withdrawn"));
        }
    }
    for id in allocated {
        if !registered.contains(id) && !is_withdrawn(id) {
            problems.push(format!(
                "{id} is allocated but neither registered nor withdrawn"
            ));
        }
    }
    for entry in withdrawn {
        if !allocated.contains(&entry.id) {
            problems.push(format!("{} is withdrawn but was never allocated", entry.id));
        }
        if entry.release.split('.').count() != 3 {
            problems.push(format!("{} names no release that withdrew it", entry.id));
        }
    }
    problems
}

#[test]
fn every_registered_command_is_allocated_and_every_allocated_one_registered_or_withdrawn() {
    covers!("QA-022");
    let file = include_str!("../../../registries/commands.txt");
    let allocated: Vec<&str> = file
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let registry = commands::registry(about()).unwrap();
    let registered: Vec<&str> = registry.specs().map(|spec| spec.id().as_str()).collect();
    let problems = allocation_problems(&allocated, &registered, commands::WITHDRAWN);
    assert!(problems.is_empty(), "{problems:#?}");

    // A withdrawn command keeps its line; one that vanished without a record does not pass.
    let withdrawn = [commands::Withdrawn {
        id: "app.old_thing",
        release: "0.4.0",
    }];
    let file = ["app.info", "app.old_thing"];
    assert!(allocation_problems(&file, &["app.info"], &withdrawn).is_empty());
    assert_eq!(
        allocation_problems(&file, &["app.info"], &[]),
        ["app.old_thing is allocated but neither registered nor withdrawn"]
    );
    assert_eq!(
        allocation_problems(&["app.info"], &["app.info", "app.new"], &[]),
        ["app.new is registered but not in registries/commands.txt"]
    );
    assert_eq!(
        allocation_problems(&file, &["app.info", "app.old_thing"], &withdrawn),
        ["app.old_thing is registered and listed as withdrawn"]
    );
}

#[test]
fn a_command_delivers_started_progress_partial_results_and_finished_in_order() {
    covers!("ARC-036");
    let h = harness();
    h.count.gate.open();
    let mut invocation = h.engine.invoke("test.numbers.count", &json!({"to": 2}));
    // Nothing has run yet: invoke only queued the task.
    assert!(invocation.try_next().is_none());
    h.spawner.run_until_stalled();
    let events = drain(&mut invocation);
    // Read only after the end: the first progress value was replaced by the second, which
    // moved behind the partial result reported before it.
    assert_eq!(
        events,
        [
            Event::Started,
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
    let mut invocation = h.engine.invoke("test.things.fail", &Value::Null);
    h.spawner.run_until_stalled();
    let events = drain(&mut invocation);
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
    let mut invocation = h.engine.invoke("test.numbers.count", &json!({"to": 3}));
    h.spawner.run_until_stalled();
    // The command waits at the gate before its first step.
    assert_eq!(drain(&mut invocation), [Event::Started]);
    invocation.cancel();
    h.count.gate.open();
    h.spawner.run_until_stalled();
    assert_eq!(drain(&mut invocation), [Event::Cancelled]);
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
    let mut invocation = h.engine.invoke("test.numbers.count", &json!({"to": 3}));
    // From a clone of the cancel handle, as a Ctrl+C handler would.
    let canceller = invocation.canceller();
    canceller.clone().cancel();
    h.spawner.run_until_stalled();
    let events = drain(&mut invocation);
    assert_eq!(events, [Event::Cancelled]);
    assert_well_ordered(&events);
    assert_eq!(h.count.steps_taken.load(Ordering::SeqCst), 0);
}

#[test]
fn a_cancelled_outcome_is_an_error_of_category_cancelled() {
    covers!("ARC-036");
    let h = harness();
    let mut invocation = h.engine.invoke("test.numbers.count", &json!({"to": 1}));
    invocation.cancel();
    h.spawner.run_until_stalled();
    let error = block_on(invocation.outcome()).unwrap().unwrap_err();
    assert_eq!(error.category(), Category::Cancelled);
    assert_eq!(error.code(), CANCELLED);
}

#[test]
fn the_engine_notifies_when_events_wait_after_none_did_and_at_the_end_only() {
    // The engine's half of ARC-043: it gives the interface a reason to repaint only when there
    // is something new to show. The repaint count itself is the interface's test.
    covers!("ARC-036");
    let h = harness();
    let mut invocation = h.engine.invoke("test.numbers.count", &json!({"to": 1}));
    assert_eq!(h.notified.load(Ordering::SeqCst), 0);
    h.spawner.run_until_stalled();
    // Started, then the command waits at the gate.
    assert_eq!(h.notified.load(Ordering::SeqCst), 1);
    assert_eq!(drain(&mut invocation), [Event::Started]);
    // Idle: running the spawner and polling the handle again produce no notification.
    for _ in 0..10 {
        h.spawner.run_until_stalled();
        let _ = invocation.try_next();
    }
    assert_eq!(h.notified.load(Ordering::SeqCst), 1);
    h.count.gate.open();
    h.spawner.run_until_stalled();
    // The progress found the queue empty; the partial result joined a queue that was not; the
    // end always notifies.
    assert_eq!(h.notified.load(Ordering::SeqCst), 3);
    assert_eq!(drain(&mut invocation).len(), 3);
    // A refusal notifies too, at once, inside `invoke`.
    let _refused = h.engine.invoke("no.such.command", &json!({}));
    assert_eq!(h.notified.load(Ordering::SeqCst), 4);
}

#[test]
fn awaiting_the_next_event_wakes_when_one_arrives() {
    covers!("ARC-036");
    struct CountWakes(AtomicUsize);
    impl Wake for CountWakes {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let h = harness();
    h.count.gate.open();
    let mut invocation = h.engine.invoke("test.numbers.count", &json!({"to": 1}));
    let wakes = Arc::new(CountWakes(AtomicUsize::new(0)));
    let waker = Waker::from(Arc::clone(&wakes));
    let mut context = TaskContext::from_waker(&waker);
    {
        let mut next = invocation.next();
        assert!(Pin::new(&mut next).poll(&mut context).is_pending());
        h.spawner.run_until_stalled();
        assert_eq!(wakes.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            Pin::new(&mut next).poll(&mut context),
            Poll::Ready(Some(Event::Started))
        );
    }
    assert_eq!(block_on(invocation.outcome()).unwrap(), Ok(json!(1)));
}

#[test]
fn parameters_that_do_not_fit_are_refused_with_the_path_before_anything_runs() {
    covers!("ARC-035", "ARC-036");
    let h = harness();
    let mut invocation = h
        .engine
        .invoke("test.numbers.count", &json!({"to": "three"}));
    let events = drain(&mut invocation);
    assert_well_ordered(&events);
    let [Event::Failed(error)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(error.category(), Category::InvalidInput);
    assert_eq!(error.code().as_str(), "command.params.invalid");
    assert_eq!(
        error.fact("problem").and_then(|value| value.as_text()),
        Some("invalid_type")
    );
    assert_eq!(
        error.fact("path").and_then(|value| value.as_text()),
        Some("to")
    );
    assert_eq!(h.spawner.pending(), 0, "nothing was spawned");

    let mut missing = h.engine.invoke("test.numbers.count", &json!({}));
    let events = drain(&mut missing);
    let [Event::Failed(error)] = events.as_slice() else {
        panic!("expected a refusal");
    };
    assert_eq!(
        error.fact("problem").and_then(|value| value.as_text()),
        Some("missing_field")
    );
    assert_eq!(
        error.fact("path").and_then(|value| value.as_text()),
        Some("to")
    );
}

#[test]
fn an_unknown_command_is_refused_as_not_found() {
    covers!("ARC-035", "ARC-036");
    let h = harness();
    for id in ["no.such.command", "Not A Command", ""] {
        let mut invocation = h.engine.invoke(id, &json!({}));
        let events = drain(&mut invocation);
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
    // The engine's half of ARC-040: the interface's side of an invocation is `invoke` and one
    // `try_next` per frame, and neither runs any of the command's work, however long it takes.
    // The frame-time measurement of ARC-040 itself is the interface's test.
    covers!("ARC-036");
    let h = harness();
    let mut invocation = h.engine.invoke("test.things.slow", &Value::Null);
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
    let events = drain(&mut invocation);
    assert_eq!(events, [Event::Started, Event::Finished(json!(1_000))]);
}

#[test]
fn the_engine_logs_start_and_outcome_without_parameters_or_results() {
    covers!("ARC-081", "SEC-040");
    let h = harness();
    let mut invocation = h.engine.invoke("test.numbers.count", &json!({"to": 1}));
    h.spawner.run_until_stalled();
    h.clock.advance(Duration::from_millis(25));
    h.count.gate.open();
    h.spawner.run_until_stalled();
    assert!(
        drain(&mut invocation)
            .last()
            .is_some_and(Event::is_terminal)
    );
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
    let mut invocation = h.engine.invoke("app.info", &json!({}));
    let events = drain(&mut invocation);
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
    let mut typed = h.engine.call::<AppInfo>(AppInfoParams {});
    let mut json = h.engine.invoke("app.info", &json!({}));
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
    let mut extra = h.engine.invoke("app.info", &json!({"verbose": true}));
    let events = drain(&mut extra);
    let [Event::Failed(error)] = events.as_slice() else {
        panic!("expected a refusal");
    };
    assert_eq!(
        error.fact("problem").and_then(|value| value.as_text()),
        Some("unknown_field")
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
    let mut invocation = engine.call::<AppInfo>(AppInfoParams {});
    let error = block_on(invocation.outcome()).unwrap().unwrap_err();
    assert_eq!(error.code(), NOT_FOUND);
}

#[test]
fn this_builds_information_is_well_formed_and_known_inside_a_git_checkout() {
    covers!("ARC-083");
    let build = BuildInfo::this_build();
    assert_eq!(build.version, env!("CARGO_PKG_VERSION"));
    let is_hash = |text: &str| {
        (text.len() == 40 || text.len() == 64)
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    let is_date = |text: &str| {
        let date = text.as_bytes();
        date.len() == 10
            && date.iter().enumerate().all(|(index, byte)| match index {
                4 | 7 => *byte == b'-',
                _ => byte.is_ascii_digit(),
            })
    };
    // Built from a Git checkout (a `.git` directory or worktree file above the crate), both are
    // known: `unknown` there means the build script failed to find them.
    let checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .any(|dir| dir.join(".git").exists());
    if checkout {
        assert!(is_hash(build.commit), "commit {:?}", build.commit);
        if std::env::var_os("SOURCE_DATE_EPOCH").is_none() {
            assert!(is_date(build.date), "date {:?}", build.date);
        }
    } else {
        assert!(build.commit == BuildInfo::UNKNOWN || is_hash(build.commit));
    }
    assert!(
        build.date == BuildInfo::UNKNOWN || is_date(build.date),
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

/// A slot in which a command leaves its [`Context`], so that a test can report through it at a
/// moment of its choosing.
type Kept = Arc<Mutex<Option<Context>>>;

/// Keeps its context, then waits at the gate, then finishes with `7`.
struct Keeper {
    kept: Kept,
    gate: Gate,
}

impl Command for Keeper {
    type Params = ();
    type Output = u32;

    const META: CommandMeta = CommandMeta {
        id: text!("test.things.keep"),
        title: key!("Keep"),
        summary: key!("Keeps its context."),
        ..Fail::META
    };

    fn run<'a>(&'a self, (): (), context: Context) -> BoxFuture<'a, Result<u32, Error>> {
        Box::pin(async move {
            *self.kept.lock().unwrap() = Some(context);
            self.gate.wait().await;
            Ok(7)
        })
    }
}

/// Reports `n` progress values without yielding, then finishes.
struct Flood;

impl Command for Flood {
    type Params = u64;
    type Output = u64;

    const META: CommandMeta = CommandMeta {
        id: text!("test.things.flood"),
        title: key!("Flood"),
        summary: key!("Reports progress many times."),
        ..Fail::META
    };

    fn run<'a>(&'a self, n: u64, context: Context) -> BoxFuture<'a, Result<u64, Error>> {
        Box::pin(async move {
            for done in 0..n {
                context.progress(Progress {
                    done,
                    total: Some(n),
                });
            }
            Ok(n)
        })
    }
}

/// Delivers the numbers `0..n` as partial results.
struct Pages;

impl Command for Pages {
    type Params = u64;
    type Output = u64;

    const META: CommandMeta = CommandMeta {
        id: text!("test.things.pages"),
        title: key!("Pages"),
        summary: key!("Delivers pages."),
        ..Fail::META
    };

    fn run<'a>(&'a self, n: u64, context: Context) -> BoxFuture<'a, Result<u64, Error>> {
        Box::pin(async move {
            for page in 0..n {
                context.partial_result(&page).await?;
            }
            Ok(n)
        })
    }
}

/// Waits for a future that never wakes it.
struct Forever;

impl Command for Forever {
    type Params = ();
    type Output = ();

    const META: CommandMeta = CommandMeta {
        id: text!("test.things.forever"),
        title: key!("Forever"),
        summary: key!("Never finishes."),
        ..Fail::META
    };

    fn run<'a>(&'a self, (): (), _context: Context) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(std::future::pending())
    }
}

/// Panics on its first step, with data in the message.
struct Crash;

impl Command for Crash {
    type Params = ();
    type Output = ();

    const META: CommandMeta = CommandMeta {
        id: text!("test.things.crash"),
        title: key!("Crash"),
        summary: key!("Panics."),
        ..Fail::META
    };

    fn run<'a>(&'a self, (): (), _context: Context) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async {
            let secret = String::from("ya29.secret");
            std::panic::panic_any(format!("broken by {secret}"))
        })
    }
}

/// An engine with the commands above, on the harness's spawner, clock and log.
fn engine_with(h: &Harness, kept: &Kept, gate: &Gate) -> Engine {
    let mut registry = Registry::new();
    registry
        .register(Keeper {
            kept: Arc::clone(kept),
            gate: gate.clone(),
        })
        .unwrap();
    registry.register(Flood).unwrap();
    registry.register(Pages).unwrap();
    registry.register(Forever).unwrap();
    registry.register(Crash).unwrap();
    let counter = Arc::clone(&h.notified);
    let notify: Arc<dyn crate::Notify> = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    Engine::new(registry, h.engine_ports(), Some(notify))
}

#[test]
fn nothing_follows_the_end_even_from_a_context_kept_after_it() {
    covers!("ARC-036");
    let h = harness();
    let (kept, gate) = (Kept::default(), Gate::default());
    let engine = engine_with(&h, &kept, &gate);
    let mut invocation = engine.invoke("test.things.keep", &json!(null));
    h.spawner.run_until_stalled();
    assert!(invocation.channel().holds_task_waker(), "the task waits");
    gate.open();
    h.spawner.run_until_stalled();
    // The task waker is released with the end, so nothing keeps the finished task alive.
    assert!(!invocation.channel().holds_task_waker());
    let context = kept.lock().unwrap().take().unwrap();
    context.progress(Progress {
        done: 1,
        total: None,
    });
    assert_eq!(block_on(context.partial_result(&1)), Some(Ok(())));
    let events = drain(&mut invocation);
    assert_eq!(events, [Event::Started, Event::Finished(json!(7))]);
    assert_well_ordered(&events);
}

#[test]
fn a_cancelled_invocation_takes_no_more_progress_or_partial_results() {
    covers!("ARC-036");
    let h = harness();
    let (kept, gate) = (Kept::default(), Gate::default());
    let engine = engine_with(&h, &kept, &gate);
    let mut invocation = engine.invoke("test.things.keep", &json!(null));
    h.spawner.run_until_stalled();
    invocation.cancel();
    // Reported after the cancellation but before the task has noticed it.
    let context = kept.lock().unwrap().take().unwrap();
    assert!(context.is_cancelled());
    context.progress(Progress {
        done: 1,
        total: None,
    });
    let refused = block_on(context.partial_result(&1)).unwrap().unwrap_err();
    assert_eq!(refused.code(), CANCELLED);
    h.spawner.run_until_stalled();
    assert_eq!(drain(&mut invocation), [Event::Started, Event::Cancelled]);
}

#[test]
fn cancelling_wakes_a_command_that_waits_for_something_that_never_comes() {
    // Its work stops: the waiting future is dropped and the task ends, with no help from
    // whatever it waited for (ARC-037).
    covers!("ARC-036", "ARC-037");
    let h = harness();
    let (kept, gate) = (Kept::default(), Gate::default());
    let engine = engine_with(&h, &kept, &gate);
    let mut invocation = engine.invoke("test.things.forever", &json!(null));
    h.spawner.run_until_stalled();
    assert_eq!(h.spawner.pending(), 1, "the command waits");
    assert_eq!(h.spawner.run_until_stalled(), 0, "and nothing wakes it");
    invocation.canceller().cancel();
    h.spawner.run_until_stalled();
    assert_eq!(h.spawner.pending(), 0, "the task ended");
    assert_eq!(drain(&mut invocation), [Event::Started, Event::Cancelled]);
}

#[test]
fn two_million_progress_values_with_nobody_reading_hold_one_event_and_notify_once() {
    covers!("ARC-036", "SEC-061");
    let h = harness();
    let (kept, gate) = (Kept::default(), Gate::default());
    let engine = engine_with(&h, &kept, &gate);
    let mut invocation = engine.invoke("test.things.flood", &json!(2_000_000));
    h.spawner.run_until_stalled();
    // Started, the latest progress and the end: the queue did not grow with the values.
    assert_eq!(invocation.channel().queued(), 3);
    // Once when the queue stopped being empty, once at the end.
    assert_eq!(h.notified.load(Ordering::SeqCst), 2);
    assert_eq!(
        drain(&mut invocation),
        [
            Event::Started,
            Event::Progress(Progress {
                done: 1_999_999,
                total: Some(2_000_000)
            }),
            Event::Finished(json!(2_000_000)),
        ]
    );
}

#[test]
fn a_slow_reader_gets_every_partial_result_in_order_from_a_bounded_queue() {
    covers!("ARC-036", "SEC-061");
    let h = harness();
    let (kept, gate) = (Kept::default(), Gate::default());
    let engine = engine_with(&h, &kept, &gate);
    let mut invocation = engine.invoke("test.things.pages", &json!(1_000));
    let mut pages = Vec::new();
    let mut end = None;
    while end.is_none() {
        h.spawner.run_until_stalled();
        // Never more than the bound, beside `Started` or the end.
        assert!(invocation.channel().queued() <= PARTIAL_RESULTS_CAPACITY + 1);
        // The reader takes a few events per turn, far fewer than the command offers.
        for _ in 0..7 {
            match invocation.try_next() {
                Some(Event::PartialResult(page)) => pages.push(page.as_u64().unwrap()),
                Some(Event::Started) | None => {}
                Some(terminal) => end = Some(terminal),
            }
        }
    }
    assert_eq!(end, Some(Event::Finished(json!(1_000))));
    assert_eq!(pages, (0..1_000).collect::<Vec<u64>>());
}

#[test]
fn dropping_the_handle_lets_a_waiting_command_go_on_without_keeping_its_results() {
    covers!("ARC-036", "SEC-061");
    let h = harness();
    let (kept, gate) = (Kept::default(), Gate::default());
    let engine = engine_with(&h, &kept, &gate);
    let invocation = engine.invoke("test.things.pages", &json!(500));
    h.spawner.run_until_stalled();
    assert_eq!(invocation.channel().queued(), PARTIAL_RESULTS_CAPACITY + 1);
    assert_eq!(h.spawner.pending(), 1, "the command waits for room");
    drop(invocation);
    h.spawner.run_until_stalled();
    assert_eq!(h.spawner.pending(), 0, "it went on to the end");
    let lines: Vec<String> = h.log.records().iter().map(ToString::to_string).collect();
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("INFO command finished command=test.things.pages")),
        "{lines:?}"
    );
}

#[test]
fn a_command_that_panics_fails_with_command_panicked_and_the_crash_note_is_written() {
    covers!("ARC-036", "SEC-043");
    let h = harness();
    let (kept, gate) = (Kept::default(), Gate::default());
    let engine = engine_with(&h, &kept, &gate);
    let previous = std::panic::take_hook();
    firecraft_ports::install_crash_hook(
        Arc::new(h.log.clone()),
        Arc::new(h.clock.clone()),
        text!("1.2.3"),
        firecraft_ports::PlatformKind::Desktop,
        Box::new(|_| {}),
    );
    let mut invocation = engine.invoke("test.things.crash", &json!(null));
    h.spawner.run_until_stalled();
    std::panic::set_hook(previous);
    let events = drain(&mut invocation);
    let [Event::Started, Event::Failed(error)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(error.code(), PANICKED);
    assert_eq!(error.category(), Category::Internal);
    let lines: Vec<String> = h.log.records().iter().map(ToString::to_string).collect();
    assert!(
        lines.iter().any(|line| line.starts_with(
            "ERROR the program crashed version=1.2.3 platform=desktop at=crates/engine/src/tests.rs:"
        )),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|line| line
            .starts_with("WARN command failed command=test.things.crash code=command.panicked")),
        "{lines:?}"
    );
    assert!(!lines.concat().contains("secret"), "{lines:?}");
    assert_eq!(h.spawner.pending(), 0);
}

/// Runs `future` to the end on this thread, sleeping until it is woken: an executor for the
/// test of a consumer on a thread other than the command's.
fn park_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = TaskContext::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::park();
    }
}

#[test]
fn the_one_consumer_is_always_woken_by_the_end_from_another_thread() {
    // The review's probe had two threads awaiting one invocation; that no longer compiles (see
    // the documentation of `Invocation`). The one consumer, on its own thread, always sees the
    // end while the command runs on another.
    covers!("ARC-036");
    for round in 0..50_u64 {
        let h = harness();
        let mut invocation = h.engine.invoke("test.numbers.count", &json!({"to": 3}));
        let consumer = std::thread::spawn(move || park_on(invocation.outcome()));
        if round % 2 == 0 {
            std::thread::yield_now();
        }
        h.count.gate.open();
        h.spawner.run_until_stalled();
        assert_eq!(consumer.join().unwrap(), Ok(json!(3)), "round {round}");
    }
}
