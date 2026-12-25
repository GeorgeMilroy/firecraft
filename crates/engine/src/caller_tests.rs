//! Every invocation names its caller, and the caller decides whether an interactive-only command
//! may run (ARC-039). The commands come from the registry itself, so that a command added later
//! is held to the same rule without anyone listing it here.

use std::sync::Arc;

use firecraft_model::UtcTime;
use firecraft_ports::fakes::{FakeClock, FakeLogSink, FakeSpawner};
use firecraft_ports::{CapabilityReport, Logger, PlatformKind};
use firecraft_testkit::covers;
use serde_json::{Map, Value};

use crate::safety::INTERACTIVE_ONLY;
use crate::{
    About, BuildInfo, Caller, ConnectionMarks, Engine, Event, Given, Invocation, LeadsTo, Ports,
    commands,
};

/// Every caller the engine knows. The match stops compiling when a caller is added, so that the
/// list is brought up to date with it.
fn every_caller() -> [Caller; 5] {
    let every = [
        Caller::Interface,
        Caller::Cli,
        Caller::Script,
        Caller::Automation,
        Caller::Assistant,
    ];
    for caller in every {
        match caller {
            Caller::Interface
            | Caller::Cli
            | Caller::Script
            | Caller::Automation
            | Caller::Assistant => {}
        }
    }
    every
}

/// An engine with every built-in command and no store: a body that runs fails for want of the
/// store, which is enough to see that it ran.
fn engine() -> (Engine, FakeSpawner) {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let about = About {
        build: BuildInfo {
            version: "1.2.3",
            commit: "0123456789abcdef0123456789abcdef01234567",
            date: "2026-12-19",
        },
        platform: PlatformKind::Desktop,
        capabilities: CapabilityReport::new(),
    };
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock)),
    };
    let engine = Engine::new(commands::registry(about).unwrap(), ports, None);
    (engine, spawner)
}

/// The text the smallest parameters give a string.
const SMALLEST_TEXT: &str = "a";

/// The smallest value that `schema` accepts, built from what the schema requires: the first of
/// a choice, the required properties of an object, an empty array, the lowest number allowed.
/// The parameters of every command are read from this, so that a refusal seen in the tests
/// below is the caller's and not the parameters'.
fn smallest(schema: &Value, root: &Value) -> Value {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let name = reference.rsplit('/').next().unwrap();
        let defined = root
            .get("$defs")
            .and_then(|defs| defs.get(name))
            .unwrap_or_else(|| panic!("{reference} is defined"));
        return smallest(defined, root);
    }
    if let Some(value) = schema.get("const") {
        return value.clone();
    }
    if let Some(value) = schema.get("default") {
        return value.clone();
    }
    if let Some(first) = schema
        .get("enum")
        .and_then(Value::as_array)
        .and_then(|values| values.first())
    {
        return first.clone();
    }
    for choice in ["oneOf", "anyOf", "allOf"] {
        if let Some(first) = schema
            .get(choice)
            .and_then(Value::as_array)
            .and_then(|schemas| schemas.first())
        {
            return smallest(first, root);
        }
    }
    let kind = match schema.get("type") {
        Some(Value::String(kind)) => kind.as_str(),
        Some(Value::Array(kinds)) if kinds.iter().any(|kind| kind == "null") => "null",
        Some(Value::Array(kinds)) => kinds.first().and_then(Value::as_str).unwrap(),
        _ => "object",
    };
    match kind {
        "null" => Value::Null,
        "boolean" => Value::Bool(false),
        "integer" | "number" => schema
            .get("minimum")
            .cloned()
            .unwrap_or_else(|| Value::from(0)),
        "string" => {
            let length = schema
                .get("minLength")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .max(1);
            Value::from(SMALLEST_TEXT.repeat(usize::try_from(length).unwrap()))
        }
        "array" => Value::Array(Vec::new()),
        _ => {
            let properties = schema.get("properties");
            let mut object = Map::new();
            for name in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let property = properties
                    .and_then(|properties| properties.get(name))
                    .unwrap_or(&Value::Null);
                object.insert(name.to_owned(), smallest(property, root));
            }
            Value::Object(object)
        }
    }
}

/// Every command's ID, whether it is interactive-only, and parameters it accepts.
fn every_command(engine: &Engine) -> Vec<(String, bool, Value)> {
    engine
        .registry()
        .specs()
        .map(|spec| {
            let schema = spec.params_schema();
            (
                spec.id().as_str().to_owned(),
                spec.meta().interactive_only,
                smallest(schema, schema),
            )
        })
        .collect()
}

fn drain(invocation: &mut Invocation<Value>) -> Vec<Event<Value>> {
    std::iter::from_fn(|| invocation.try_next()).collect()
}

/// A script, an automation client and the assistant are refused every interactive-only command,
/// by ID and by type, before anything is spawned: the command's body never runs. The user at the
/// interface or the CLI is not refused it.
#[test]
fn every_interactive_only_command_is_refused_to_every_caller_that_is_not_the_user() {
    covers!("ARC-039");
    let (engine, spawner) = engine();
    let commands = every_command(&engine);
    let interactive_only: Vec<_> = commands.iter().filter(|(_, only, _)| *only).collect();
    assert!(
        !interactive_only.is_empty(),
        "the registry has interactive-only commands"
    );
    for caller in every_caller() {
        for (id, _, params) in &interactive_only {
            let mut invocation = engine.by(caller).invoke(id, params);
            let spawned = spawner.pending();
            if caller.is_interactive() {
                // Admitted: whatever the body then does, it was given a task to run on.
                assert_eq!(spawned, 1, "{id} for {caller:?}");
                spawner.run_until_stalled();
                let events = drain(&mut invocation);
                assert!(matches!(events.first(), Some(Event::Started)), "{id}");
            } else {
                assert_eq!(spawned, 0, "{id} for {caller:?} was spawned");
                let events = drain(&mut invocation);
                let [Event::Failed(error)] = events.as_slice() else {
                    panic!("{id} for {caller:?}: {events:?}");
                };
                assert_eq!(error.code(), INTERACTIVE_ONLY, "{id} for {caller:?}");
            }
        }
    }
    // The typed call goes the same way.
    for caller in every_caller() {
        let mut typed = engine.by(caller).call::<commands::settings::Set>(
            serde_json::from_value(serde_json::json!({"key": "appearance.theme", "value": "dark"}))
                .unwrap(),
        );
        if caller.is_interactive() {
            assert_eq!(spawner.pending(), 1, "{caller:?}");
            spawner.run_until_stalled();
        } else {
            assert_eq!(spawner.pending(), 0, "{caller:?}");
            let Some(Event::Failed(error)) = typed.try_next() else {
                panic!("{caller:?} was not refused");
            };
            assert_eq!(error.code(), INTERACTIVE_ONLY);
            assert!(typed.try_next().is_none());
        }
    }
}

/// Every caller runs every command that is not interactive-only: the caller's rule refuses
/// nothing else.
#[test]
fn every_caller_runs_every_command_that_is_not_interactive_only() {
    covers!("ARC-039");
    let (engine, spawner) = engine();
    // The connection the smallest parameters name is writable, so that the safety gate, which
    // is not under test here, lets every write through.
    engine.set_connection_marks(SMALLEST_TEXT, Some(ConnectionMarks { read_only: false }));
    let commands = every_command(&engine);
    let open: Vec<_> = commands.iter().filter(|(_, only, _)| !*only).collect();
    assert!(open.iter().any(|(id, _, _)| id == "app.info"));
    for caller in every_caller() {
        for (id, _, params) in &open {
            // The interface says where a change was prepared for (LOC-041).
            let given = Given::default().prepared_for(LeadsTo::real("demo-project"));
            let mut invocation = engine.by(caller).invoke_confirming(id, params, given);
            assert_eq!(spawner.pending(), 1, "{id} for {caller:?} was not spawned");
            spawner.run_until_stalled();
            let events = drain(&mut invocation);
            assert!(
                matches!(events.first(), Some(Event::Started)),
                "{id} for {caller:?}: {events:?}"
            );
        }
        let mut info = engine
            .by(caller)
            .call::<commands::AppInfo>(commands::AppInfoParams {});
        spawner.run_until_stalled();
        assert!(matches!(
            std::iter::from_fn(|| info.try_next()).last(),
            Some(Event::Finished(_))
        ));
    }
}

/// The handle says who calls, and clones keep it.
#[test]
fn a_handle_keeps_its_caller() {
    covers!("ARC-039");
    let (engine, _spawner) = engine();
    for caller in every_caller() {
        let handle = engine.by(caller);
        assert_eq!(handle.clone().caller(), caller);
        assert_eq!(handle.engine().registry().len(), engine.registry().len());
    }
}
