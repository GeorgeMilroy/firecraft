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
//! | 2 | Usage error: the command line is not valid, or the parameters cannot be read: the `--params` text is not JSON, the `--params-file` (or standard input, for `-`) cannot be read, is longer than 16 MiB or is not UTF-8, or the `--params` text holds a parameter marked as secret (ARC-095), which is given with `--params-file` instead. A JSON error is printed for all but the first; a sentence for the first. |
//! | 70 | Internal error: the program crashed. One JSON error with code `app.crashed` and the facts `version`, `platform` and `location` is printed; never the crash's own message. |
//! | 74 | Output error: standard output or standard error could not be written: a full disk, a handle that refuses writes, or a stream the CLI was started without (see `output`). A closed pipe, as with `firecraft-cli commands list \| head -1`, is not an error. |
//! | 130 | Interrupted with Ctrl+C. While a command runs, the first Ctrl+C cancels it and the CLI ends when it has stopped; before a command runs (while the parameters are being read, say), and on a second Ctrl+C, the CLI ends at once. The cancellation error is printed as JSON in each case. |
//!
//! The JSON form of an error is `{"error": {"category", "code", "facts": [{"name", "value"}]}}`
//! (see `output::error_json`).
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

use firecraft_engine::{
    About, BuildInfo, Caller, Engine, Invoker, Options, Ports, Registry, commands,
};
use firecraft_i18n::{tr, translate};
use firecraft_model::{Category, Error, error_code, package_version};
use firecraft_platform_native::{PLATFORM, SystemClock, TokioSpawner, capabilities};
use firecraft_ports::{Clock, CrashNote, LogSink, Logger, RingBufferSink, install_crash_hook};
use serde_json::Value;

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
        } => {
            let options = Options { confirm };
            run_command(&engine.by(Caller::Cli), &id, &params, options, watcher).await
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
    Ok(match store::network(&logger) {
        Ok(network) => Engine::with_network(registry, ports, store, Some(network), None),
        // Logged by `network`; the connections say why they are unavailable.
        Err(_) => Engine::with_network_failure(registry, ports, store, None),
    })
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
    options: Options,
    watcher: &interrupt::Watcher,
) -> u8 {
    let params = match params::read(source) {
        Ok(params) => params,
        Err(error) => {
            output::err_error(&error);
            return exit::USAGE;
        }
    };
    // A private key, a token or a secret never on the command line (ARC-095).
    let spec = engine.engine().registry().spec(id);
    if let Err(error) = params::refuse_secrets_on_command_line(source, spec, &params) {
        output::err_error(&error);
        return exit::USAGE;
    }
    let mut invocation = engine.invoke_with(id, &params, options);
    // From now on the first Ctrl+C cancels the command, which then ends with `Cancelled`; the
    // second ends the process at once, from the watcher's own thread.
    watcher.watch(invocation.canceller());
    match invocation.outcome().await {
        Ok(result) => {
            output::out_json(&result);
            0
        }
        Err(error) => {
            output::err_error(&error);
            if error.category() == Category::Cancelled {
                exit::CANCELLED
            } else {
                exit::FAILED
            }
        }
    }
}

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

    use super::{table_lines, task_runtime};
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
