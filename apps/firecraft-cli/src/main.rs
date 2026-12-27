//! # firecraft-cli (headless command-line interface)
//!
//! The composition root of the CLI: it wires the `platform-native` adapters into the engine, so
//! that every registered command can be listed and invoked by ID with JSON parameters (ARC-035).
//!
//! It must not depend on `ui`, on an interface library, on `platform-web` or on another app.
//! Behavior belongs in the library crates, not here.
//!
//! ## Exit codes
//!
//! | Code | Meaning |
//! | --- | --- |
//! | 0 | Success. |
//! | 1 | The command failed, or the engine refused it: an unknown command ID, parameters that do not fit the command, or the command's own failure. The error is printed to standard error as JSON. |
//! | 2 | Usage error: the command line is not valid, or the parameters cannot be read: the `--params` text is not JSON, the `--params-file` (or standard input, for `-`) cannot be read, is longer than 16 MiB or is not UTF-8, or the `--params` text holds a parameter marked as secret (ARC-095), which is given with `--params-file` instead. Also `--answer` given with a command that leaves no sign-in decision, or an answer the decision does not offer. A JSON error is printed for all but the first; a sentence for the first. |
//! | 70 | Internal error: the program crashed. One JSON error with code `app.crashed` and the facts `version`, `platform` and `location` is printed; never the crash's own message. |
//! | 74 | Output error: standard output or standard error could not be written: a full disk, a handle that refuses writes, or a stream the CLI was started without (see `output`). A closed pipe, as with `firecraft-cli commands list \| head -1`, is not an error. |
//! | 130 | Interrupted with Ctrl+C. While a command runs, the first Ctrl+C cancels it and the CLI ends when it has stopped; before a command runs (while the parameters are being read, say), and on a second Ctrl+C, the CLI ends at once. The cancellation error is printed as JSON in each case. A command that has begun what cannot be stopped goes on after the first Ctrl+C and ends with the code of its outcome (see below). |
//!
//! The JSON form of an error is `{"error": {"category", "code", "facts": [{"name", "value"}]}}`
//! (see `output::error_json`).
//!
//! ## A sign-in's decision answered in the same run
//!
//! A Google sign-in for an account FireCraft does not hold ends with `decision_needed`, and the
//! decision lives in the memory of the run that signed in (CON-132). With `--answer`, the CLI
//! answers it in the same run through `connections.answer_sign_in`, and standard output holds
//! one JSON document, `{"result": <the command's result>, "answer": <the answer's result or
//! null>}`: one document, so that a script reads it as it reads any other run, in a shape that
//! does not depend on whether a decision was needed. `answer` is null when the command needed no
//! decision, or when the answer failed or was not offered, whose error goes to standard error.
//!
//! ## Results that arrive in parts
//!
//! A command that delivers its items as they are read, a Firestore query and its kin of
//! [`STREAMED`], prints standard output as JSON Lines: one line of compact JSON for each partial
//! result as it arrives (a document, with the index of its target for a run on several targets),
//! then one line for the command's result. A script reads the items one line at a time and the
//! last line for the page's facts, such as the cursor of the next page. A command that fails after
//! some items keeps the lines already printed, and its error goes to standard error as for any
//! other command.
//!
//! A query prints the line `{"unread": 1}` in the place of a document that FireCraft cannot read.
//!
//! ## Documents that cannot be read
//!
//! A listing or a query leaves out a document that holds something FireCraft cannot read, and its
//! result counts them as `unread` (SEC-061). When that number is not 0, standard error says it as
//! well, as `{"warning": {"code": "firestore.documents_unread", "facts": [{"name": "unread",
//! "value"}]}}`, so that a script that reads only the documents is not led to think it has them
//! all. The command succeeded, and the exit code is 0.
//!
//! A command that changes documents prints its result as one such line, and, when it is refused
//! because a document changed or breaks a rule, one line before that error with both versions of
//! each document or with the rules: they are the project's data, which no error holds.
//!
//! ## An account that a connection is not given
//!
//! When `connections.set_credential` tests a Google account and reaches no service with it, the
//! account is not given. Standard output has the result all the same, since its `test` says for each
//! service what is missing and which `gcloud` command would grant it (CON-103); standard error has
//! `connections.project_not_reached` with the `reason`, and the exit code is 1.
//!
//! ## An interrupt of work that cannot be stopped
//!
//! A change of a project's data that was sent, and an erasure of all data, are not dropped by the
//! first Ctrl+C once they have begun (ARC-037, SEC-092). Standard error then says at once
//! `{"warning": {"code": "cli.interrupt.command_goes_on", "facts": []}}`, and the command ends with
//! its result or its own error.
//!
//! ## The store
//!
//! The CLI opens the encrypted store, in the app's data folder and with the device key in the
//! system keychain, only for a command that needs it: `commands list`, `--version`, `app.info`
//! and a refused command line open nothing (LOC-017). A command that deletes saved data runs
//! only with `--confirm <text>` (SEC-124). While the app holds the store, such a command fails
//! at once with `store.unavailable`, state `held_elsewhere` (ARC-045).
//!
//! ## No log file
//!
//! The CLI writes no log file: a command run from a script leaves nothing in the user's profile.
//! The engine logs to a ring buffer in memory, which ends with the process; what a user of the
//! CLI needs to know is in the JSON on standard error.

mod args;
mod interrupt;
mod output;
mod params;
mod store;

#[cfg(test)]
mod properties;

use std::process::ExitCode;
use std::sync::Arc;

use firecraft_engine::commands::connections::edit::NotGiven;
use firecraft_engine::{
    About, BuildInfo, Caller, Engine, Event, Invoker, Ports, Registry, commands,
};
use firecraft_i18n::{tr, translate};
use firecraft_model::{Category, Error, StaticText, error_code, package_version, text};
use firecraft_platform_native::{
    PLATFORM, SystemClock, SystemTimeFormat, TokioSpawner, capabilities,
};
use firecraft_ports::{Clock, CrashNote, LogSink, Logger, RingBufferSink, install_crash_hook};
use serde_json::{Value, json};

use crate::args::{NotARequest, Request};

/// The exit codes of the table above.
mod exit {
    pub const FAILED: u8 = 1;
    pub const USAGE: u8 = 2;
    /// `EX_SOFTWARE` of BSD's `sysexits.h`: an internal software error.
    pub const INTERNAL: u8 = 70;
    /// `EX_IOERR` of BSD's `sysexits.h`: an error writing output.
    pub const OUTPUT: u8 = 74;
    pub const CANCELLED: u8 = 130;
}

fn main() -> ExitCode {
    #[cfg(feature = "keychain-test")]
    if let Some(code) = hidden_keychain_command() {
        return ExitCode::from(code);
    }
    // First, before anything opens a file and could take the number of a closed stream.
    output::init();
    let sink = Arc::new(RingBufferSink::default());
    install_crash_hook(
        sink.clone(),
        Arc::new(SystemClock::new()),
        package_version!(),
        PLATFORM,
        Box::new(|note: &CrashNote| {
            output::err(&output::pretty(&output::crash_json(note)));
            std::process::exit(i32::from(exit::INTERNAL));
        }),
    );
    let code = run_main(sink);
    if output::failed() {
        ExitCode::from(exit::OUTPUT)
    } else {
        ExitCode::from(code)
    }
}

/// The hidden command of a build with the test-only `keychain-test` feature, before anything
/// else: it prints nothing and touches only the test item named on the command line (LOC-017,
/// see `firecraft_platform_native::vault::test_item`). `None` when the command line does not ask
/// for it. A release build has neither the argument nor this function (ARC-091).
#[cfg(feature = "keychain-test")]
fn hidden_keychain_command() -> Option<u8> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    firecraft_platform_native::vault::test_item::run(&args)
}

fn run_main(sink: Arc<RingBufferSink>) -> u8 {
    let request = match args::parse(std::env::args_os()) {
        Ok(request) => request,
        Err(NotARequest::Help(text)) => {
            output::out(text.trim_end());
            return 0;
        }
        Err(NotARequest::Invalid(text)) => {
            output::err(&text);
            return exit::USAGE;
        }
    };
    crash_if_asked();
    // Before anything that can wait, such as reading the parameters from a terminal, so that
    // Ctrl+C ends the CLI with its own code from here on (see `interrupt`).
    let watcher = interrupt::start();
    // One thread is enough: the engine's tasks are I/O-bound, and the CLI runs one command.
    // Ctrl+C is watched on a thread of its own.
    let runtime = match task_runtime() {
        Ok(runtime) => runtime,
        Err(_) => {
            output::err_error(&Error::new(
                Category::Internal,
                error_code!("cli.runtime_unavailable"),
            ));
            return exit::FAILED;
        }
    };
    runtime.block_on(run(request, sink, &watcher))
}

/// The runtime the command runs on: one thread, with the drivers the desktop adapters need. A
/// socket and a wait on the clock (`Clock::sleep`) each need theirs: `tokio` panics when one is
/// polled on a runtime built without it.
fn task_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    firecraft_platform_native::enable_drivers(&mut tokio::runtime::Builder::new_current_thread())
        .build()
}

/// The test-only way to make the CLI crash, for the end-to-end test of the crash note. It exists
/// only with the `crash-test` feature, which no default build and no release build turns on, so
/// the variable means nothing to a program a user runs (ARC-091).
#[cfg(feature = "crash-test")]
fn crash_if_asked() {
    if std::env::var_os("FIRECRAFT_CLI_CRASH_TEST").is_some() {
        let secret = String::from("ya29.crash-test-secret");
        #[expect(
            clippy::panic,
            reason = "the deliberate crash of the crash-test feature, with data in its message"
        )]
        {
            panic!("crash test with {secret}");
        }
    }
}

#[cfg(not(feature = "crash-test"))]
const fn crash_if_asked() {}

async fn run(request: Request, sink: Arc<RingBufferSink>, watcher: &interrupt::Watcher) -> u8 {
    let engine = match engine(sink) {
        Ok(engine) => engine,
        Err(error) => {
            output::err_error(&error);
            return exit::FAILED;
        }
    };
    match request {
        Request::List { json: true } => list_json(&engine),
        Request::List { json: false } => {
            for line in table_lines(engine.registry()) {
                output::out(&line);
            }
            0
        }
        Request::Run {
            id,
            params,
            confirm,
            answer,
        } => {
            let invoker = engine.by(Caller::Cli);
            let code = match answer {
                None => run_command(&invoker, &id, &params, confirm, watcher).await,
                Some(answer) => {
                    run_and_answer(&invoker, &id, &params, confirm, &answer, watcher).await
                }
            };
            // What the run counted and saw is written before it ends (PRD-051, UX-026).
            engine.finish().await;
            code
        }
        Request::Version => version(&engine.by(Caller::Cli)).await,
    }
}

pub(crate) fn engine(sink: Arc<dyn LogSink>) -> Result<Engine, Error> {
    let clock = clock()?;
    let registry = commands::registry(About {
        build: BuildInfo::this_build(),
        platform: PLATFORM,
        capabilities: capabilities(),
    })?;
    let logger = Logger::new(sink, clock.clone());
    let ports = Ports {
        spawner: Arc::new(TokioSpawner::current()?),
        clock,
        logger: logger.clone(),
    };
    // The store is opened by the engine only for a command that needs it (LOC-017); no request
    // is sent until a command asks for one.
    let store = Some(store::ports(logger.clone()));
    let engine = match store::network(&logger) {
        Ok(network) => Engine::with_network(registry, ports, store, Some(network), None),
        // Logged by `network`; the connections say why they are unavailable.
        Err(_) => Engine::with_network_failure(registry, ports, store, None),
    };
    // The days of the usage history follow the system's time zone (ARC-072).
    engine.set_time_format(Arc::new(SystemTimeFormat));
    Ok(engine)
}

/// The clock of the engine's commands: the system's.
#[cfg(not(feature = "testkit"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the same signature as the test build's, which can fail"
)]
fn clock() -> Result<Arc<dyn Clock>, Error> {
    Ok(Arc::new(SystemClock::new()))
}

/// In a test build, the system's clock, or the test kit's hurried clock when the test asks for
/// one, so that a test sees a five-minute wait end without waiting five minutes (QA-057,
/// ARC-091).
#[cfg(feature = "testkit")]
fn clock() -> Result<Arc<dyn Clock>, Error> {
    use firecraft_platform_native::test_clock::HurriedClock;
    Ok(match HurriedClock::from_environment()? {
        Some(hurried) => Arc::new(hurried),
        None => Arc::new(SystemClock::new()),
    })
}

fn list_json(engine: &Engine) -> u8 {
    let specs = engine
        .registry()
        .specs()
        .map(|spec| spec.to_json())
        .collect();
    let mut object = serde_json::Map::new();
    object.insert(String::from("commands"), Value::Array(specs));
    output::out_json(&Value::Object(object));
    0
}

/// The table of `commands list`: a header and one row per command, columns padded to line up,
/// with the title in the current language.
fn table_lines(registry: &Registry) -> Vec<String> {
    let header = [tr!("Command"), tr!("Effect"), tr!("Runs as"), tr!("Title")];
    let mut rows = vec![header];
    for spec in registry.specs() {
        let meta = spec.meta();
        let effect = if meta.external {
            tr!("{effect}, external", effect = meta.effect.as_str())
        } else {
            String::from(meta.effect.as_str())
        };
        rows.push([
            String::from(spec.id().as_str()),
            effect,
            String::from(meta.runs_as.as_str()),
            translate(meta.title),
        ]);
    }
    let mut widths = [0_usize; 4];
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    rows.iter()
        .map(|row| {
            let mut line = String::new();
            for (index, (cell, width)) in row.iter().zip(widths).enumerate() {
                if index > 0 {
                    line.push_str("  ");
                }
                line.push_str(cell);
                let padding = width.saturating_sub(cell.chars().count());
                line.extend(std::iter::repeat_n(' ', padding));
            }
            line.trim_end().to_owned()
        })
        .collect()
}

async fn run_command(
    engine: &Invoker,
    id: &str,
    source: &args::ParamsSource,
    confirm: Vec<String>,
    watcher: &interrupt::Watcher,
) -> u8 {
    match outcome(engine, id, source, confirm, watcher).await {
        Ok(result) => {
            if STREAMED.contains(&id) {
                output::out(&compact(&result));
            } else {
                output::out_json(&result);
            }
            let unread = unread_of(id, &result);
            if unread > 0 {
                output::err(&output::pretty(&output::unread_json(unread)));
            }
            not_given(id, &result).map_or(0, |error| failure(&error))
        }
        Err(code) => code,
    }
}

/// How many documents the result of `id` counts as not readable (SEC-061). Only the commands that
/// read documents by the page count them; the member `unread` of another command's result is not
/// about documents.
fn unread_of(id: &str, result: &Value) -> u64 {
    let places: &[&str] = match id {
        "firestore.documents.list" | "firestore.documents.query" | "firestore.queries.run_many" => {
            &["/unread"]
        }
        "firestore.queries.run" => &["/page/unread", "/targets/unread"],
        _ => &[],
    };
    places
        .iter()
        .filter_map(|place| result.pointer(place)?.as_u64())
        .fold(0, u64::saturating_add)
}

/// The refusal that the result of `connections.set_credential` tells, beside what the test of the
/// Google account found: nothing was changed (CON-101).
fn not_given(id: &str, result: &Value) -> Option<Error> {
    let reason = result.get("not_given").filter(|_| id == SET_CREDENTIAL)?;
    let reason = serde_json::from_value::<Option<NotGiven>>(reason.clone());
    reason.ok()?.map(NotGiven::to_error)
}

const SET_CREDENTIAL: &str = "connections.set_credential";

/// The commands whose partial results are printed as they arrive, one JSON line each, before
/// the line of their result (see the module documentation).
const STREAMED: [&str; 12] = [
    "firestore.documents.query",
    "firestore.queries.run_many",
    "firestore.documents.aggregate",
    "firestore.queries.run",
    "firestore.queries.import",
    "firestore.documents.create",
    "firestore.documents.update",
    "firestore.documents.duplicate",
    "firestore.documents.delete",
    "firestore.documents.delete_selected",
    "firestore.documents.update_many",
    "activity.undo",
];

/// `value` as one line of JSON.
fn compact(value: &Value) -> String {
    // As in `output::pretty`: serializing a `Value` to memory cannot fail.
    serde_json::to_string(value).unwrap_or_else(|_| value.to_string())
}

/// The commands whose result can be a sign-in's decision (`decision_needed`), which `--answer`
/// answers (CON-132).
const ANSWERED: [&str; 2] = ["connections.add_google", "connections.grant_scopes"];

/// `--answer` given with a command whose result is never a sign-in's decision.
const NO_DECISION_TO_ANSWER: firecraft_model::ErrorCode =
    error_code!("cli.answer.no_decision_to_answer");
/// `--answer` named an answer the decision does not offer: the fact `answer` names it, and one
/// fact `offered` each answer the decision takes.
const ANSWER_NOT_OFFERED: firecraft_model::ErrorCode = error_code!("cli.answer.not_offered");

/// An answer of [`args::ANSWERS`] as static text, for an error's fact.
fn answer_text(answer: &str) -> StaticText {
    match answer {
        "keep" => text!("keep"),
        "decline" => text!("decline"),
        "replace" => text!("replace"),
        "keep_held" => text!("keep_held"),
        _ => text!("unknown"),
    }
}

/// Runs `id`, then, when its result is a sign-in's decision, answers it with `answer` in the same
/// run (see the module documentation).
async fn run_and_answer(
    engine: &Invoker,
    id: &str,
    source: &args::ParamsSource,
    confirm: Vec<String>,
    answer: &str,
    watcher: &interrupt::Watcher,
) -> u8 {
    if !ANSWERED.contains(&id) {
        output::err_error(&Error::new(Category::InvalidInput, NO_DECISION_TO_ANSWER));
        return exit::USAGE;
    }
    let result = match outcome(engine, id, source, confirm, watcher).await {
        Ok(result) => result,
        Err(code) => return code,
    };
    let Some(decision) = decision_of(&result) else {
        output::out_json(&json!({ "result": result, "answer": null }));
        return 0;
    };
    if !decision.offered.iter().any(|offered| offered == answer) {
        output::out_json(&json!({ "result": result, "answer": null }));
        let mut error = Error::new(Category::InvalidInput, ANSWER_NOT_OFFERED)
            .with_fact(text!("answer"), answer_text(answer));
        for offered in &decision.offered {
            error = error.with_fact(text!("offered"), answer_text(offered));
        }
        output::err_error(&error);
        return exit::USAGE;
    }
    let params = json!({ "decision": decision.id, "answer": answer });
    let mut invocation = engine.invoke("connections.answer_sign_in", &params);
    watcher.watch(invocation.canceller());
    match invocation.outcome().await {
        Ok(answered) => {
            output::out_json(&json!({ "result": result, "answer": answered }));
            0
        }
        Err(error) => {
            output::out_json(&json!({ "result": result, "answer": null }));
            failure(&error)
        }
    }
}

/// The decision a result leaves: its ID and the answers it takes.
struct Decision {
    id: String,
    offered: Vec<String>,
}

/// The decision `result` leaves, if it is `decision_needed`.
fn decision_of(result: &Value) -> Option<Decision> {
    if result.get("outcome").and_then(Value::as_str) != Some("decision_needed") {
        return None;
    }
    let decision = result.get("decision")?;
    Some(Decision {
        id: decision.get("id")?.as_str()?.to_owned(),
        offered: decision
            .get("answers")?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    })
}

/// Prints `error` and gives the exit code of its category.
fn failure(error: &Error) -> u8 {
    output::err_error(error);
    if error.category() == Category::Cancelled {
        exit::CANCELLED
    } else {
        exit::FAILED
    }
}

/// Reads the parameters and runs `id`: its result, or the exit code once its error is printed.
async fn outcome(
    engine: &Invoker,
    id: &str,
    source: &args::ParamsSource,
    confirm: Vec<String>,
    watcher: &interrupt::Watcher,
) -> Result<Value, u8> {
    let mut params = match params::read(source) {
        Ok(params) => params,
        Err(error) => {
            output::err_error(&error);
            return Err(exit::USAGE);
        }
    };
    // A private key, a token or a secret never on the command line (ARC-095).
    let spec = engine.engine().registry().spec(id);
    if let Err(error) = params::refuse_secrets_on_command_line(source, spec, &params) {
        output::err_error(&error);
        return Err(exit::USAGE);
    }
    let mut invocation = engine.invoke_confirming(id, &params, confirm);
    // The command took its own copy of its parameters when it started: a key or a token in them
    // is overwritten now, not when the command ends (CON-012, SEC-005).
    params::erase_strings(&mut params);
    drop(params);
    // From now on the first Ctrl+C cancels the command, which then ends with `Cancelled`; the
    // second ends the process at once, from the watcher's own thread.
    watcher.watch(invocation.canceller());
    if !STREAMED.contains(&id) {
        return invocation.outcome().await.map_err(|error| failure(&error));
    }
    while let Some(event) = invocation.next().await {
        match event {
            Event::PartialResult(part) => output::out(&compact(&part)),
            Event::Finished(result) => return Ok(result),
            Event::Failed(error) => return Err(failure(&error)),
            Event::Cancelled => {
                return Err(failure(&Error::new(
                    Category::Cancelled,
                    firecraft_engine::CANCELLED,
                )));
            }
            Event::Started | Event::Progress(_) => {}
        }
    }
    // The end was taken already: what `outcome` answers in that case.
    invocation.outcome().await.map_err(|error| failure(&error))
}

/// Whether this build carries the test kit's routing: through its own feature, the adapter's or
/// the ports' (ARC-091). A release build has none of the three.
const TEST_ROUTING: bool = cfg!(feature = "testkit")
    || firecraft_platform_native::TEST_ROUTING
    || firecraft_ports::TEST_ROUTING;

async fn version(engine: &Invoker) -> u8 {
    match engine
        .call::<commands::AppInfo>(commands::AppInfoParams {})
        .outcome()
        .await
    {
        Ok(info) => {
            output::out(&tr!(
                "firecraft-cli {version}\nCommit: {commit}\nBuilt: {date}\nPlatform: {platform}",
                version = info.version,
                commit = info.commit,
                date = info.build_date,
                platform = info.platform
            ));
            // A build with test routing says so in a line of its own, and the check of a
            // packaged CLI refuses an answer that holds one (ARC-091; `cargo xtask package`).
            if TEST_ROUTING {
                output::out(&tr!("Test routing: compiled in (not a release build)"));
            }
            0
        }
        Err(error) => {
            output::err_error(&error);
            exit::FAILED
        }
    }
}

#[cfg(test)]
mod tests {
    use firecraft_engine::{About, BuildInfo, commands};
    use firecraft_i18n::{language, with_language};
    use firecraft_platform_native::{PLATFORM, capabilities};
    use firecraft_testkit::covers;

    use super::{ANSWERED, decision_of, table_lines, task_runtime};
    use firecraft_platform_native::SystemClock;
    use firecraft_ports::Clock as _;

    /// A wait on the clock works on the CLI's runtime: `tokio` panics when one is polled on a
    /// runtime built without its timer. The adapter's own test shows that the same call turns
    /// on the I/O driver.
    #[test]
    fn the_task_runtime_has_the_adapters_drivers() {
        covers!("ARC-004");
        let runtime = task_runtime().unwrap();
        let clock = SystemClock::new();
        runtime.block_on(async move {
            clock.sleep(std::time::Duration::from_millis(1)).await;
        });
    }

    /// CON-132: `--answer` is taken by exactly the commands whose result can be a sign-in's
    /// decision, as their result schemas say.
    #[test]
    fn the_answered_commands_are_those_whose_result_can_be_a_decision() {
        covers!("CON-132");
        let registry = commands::registry(About {
            build: BuildInfo::this_build(),
            platform: PLATFORM,
            capabilities: capabilities(),
        })
        .unwrap();
        let deciding: Vec<String> = registry
            .specs()
            .filter(|spec| {
                spec.to_json()["result"]
                    .to_string()
                    .contains("\"decision_needed\"")
            })
            .map(|spec| spec.id().as_str().to_owned())
            .collect();
        assert_eq!(deciding, ANSWERED, "{deciding:?}");
    }

    #[test]
    fn a_decision_is_read_from_its_result() {
        covers!("CON-132");
        let decision = decision_of(&serde_json::json!({
            "outcome": "decision_needed",
            "decision": { "id": "d", "answers": ["keep", "decline"] },
        }))
        .unwrap();
        assert_eq!(decision.id, "d");
        assert_eq!(decision.offered, ["keep", "decline"]);
        assert!(decision_of(&serde_json::json!({ "outcome": "replaced" })).is_none());
        assert!(decision_of(&serde_json::json!({ "decision": { "id": "d" } })).is_none());
    }

    #[test]
    fn the_table_shows_titles_in_the_current_language() {
        covers!("PRD-018", "ARC-070");
        let registry = commands::registry(About {
            build: BuildInfo::this_build(),
            platform: PLATFORM,
            capabilities: capabilities(),
        })
        .unwrap();
        let english = table_lines(&registry);
        let pseudo = language("en-XA").expect("the `pseudo` feature is on in tests");
        let translated = with_language(pseudo, || table_lines(&registry));
        let row = |lines: &[String]| {
            lines
                .iter()
                .find(|line| line.starts_with("app.info"))
                .cloned()
                .unwrap()
        };
        assert!(
            row(&english).ends_with("Show app information"),
            "{english:?}"
        );
        assert!(
            !row(&translated).contains("Show app information"),
            "{translated:?}"
        );
        assert!(row(&translated).ends_with(']'), "{translated:?}");
        assert_ne!(
            english.first(),
            translated.first(),
            "the header is translated too"
        );
    }
}
