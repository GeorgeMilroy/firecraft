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
//! | 2 | Usage error: the command line is not valid, the `--params` text is not JSON, or the `--params-file` cannot be read. A JSON error is printed for the last two; a sentence for the first. |
//! | 130 | Cancelled with Ctrl+C. The cancellation error is printed as JSON. |
//!
//! The JSON form of an error is `{"error": {"category", "code", "facts": [{"name", "value"}]}}`
//! (see `output::error_json`).

mod args;
mod output;

use std::process::ExitCode;
use std::sync::Arc;

use firecraft_engine::{About, BuildInfo, Engine, Ports, commands, params};
use firecraft_i18n::tr;
use firecraft_model::{Category, Error, error_code};
use firecraft_platform_native::{
    PLATFORM, RotatingFileSink, RotationPolicy, SystemClock, TokioSpawner, capabilities,
    log_directory,
};
use firecraft_ports::{LogSink, Logger, RingBufferSink};
use serde_json::Value;

use crate::args::{NotARequest, ParamsSource, Request};

/// The exit codes of the table above.
mod exit {
    pub const FAILED: u8 = 1;
    pub const USAGE: u8 = 2;
    pub const CANCELLED: u8 = 130;
}

fn main() -> ExitCode {
    let request = match args::parse(std::env::args_os()) {
        Ok(request) => request,
        Err(NotARequest::Help(text)) => {
            output::out(text.trim_end());
            return ExitCode::SUCCESS;
        }
        Err(NotARequest::Invalid(text)) => {
            output::err(&text);
            return ExitCode::from(exit::USAGE);
        }
    };
    // One thread is enough: the engine's tasks are I/O-bound, and the CLI runs one command.
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => {
            output::err_error(&Error::new(
                Category::Internal,
                error_code!("cli.runtime_unavailable"),
            ));
            return ExitCode::from(exit::FAILED);
        }
    };
    let (sink, file) = open_log();
    let code = runtime.block_on(run(request, sink));
    if let Some(file) = file {
        // The last entries reach the disk before the process ends.
        file.close();
    }
    code
}

/// The rotating log in the location of LOC-005, or, if it cannot be opened, a ring buffer: the
/// CLI works without a log rather than failing.
fn open_log() -> (Arc<dyn LogSink>, Option<Arc<RotatingFileSink>>) {
    match log_directory().and_then(|dir| RotatingFileSink::open(&dir, RotationPolicy::default())) {
        Ok(file) => {
            let file = Arc::new(file);
            (file.clone(), Some(file))
        }
        Err(_) => (Arc::new(RingBufferSink::default()), None),
    }
}

async fn run(request: Request, sink: Arc<dyn LogSink>) -> ExitCode {
    let engine = match engine(sink) {
        Ok(engine) => engine,
        Err(error) => {
            output::err_error(&error);
            return ExitCode::from(exit::FAILED);
        }
    };
    match request {
        Request::List { json: true } => list_json(&engine),
        Request::List { json: false } => list_table(&engine),
        Request::Run { id, params } => run_command(&engine, &id, &params).await,
        Request::Version => version(&engine).await,
    }
}

fn engine(sink: Arc<dyn LogSink>) -> Result<Engine, Error> {
    let clock = Arc::new(SystemClock::new());
    let registry = commands::registry(About {
        build: BuildInfo::this_build(),
        platform: PLATFORM,
        capabilities: capabilities(),
    })?;
    let ports = Ports {
        spawner: Arc::new(TokioSpawner::current()?),
        clock: clock.clone(),
        logger: Logger::new(sink, clock),
    };
    Ok(Engine::new(registry, ports, None))
}

fn list_json(engine: &Engine) -> ExitCode {
    let specs = engine
        .registry()
        .specs()
        .map(|spec| spec.to_json())
        .collect();
    let mut object = serde_json::Map::new();
    object.insert(String::from("commands"), Value::Array(specs));
    output::out_json(&Value::Object(object));
    ExitCode::SUCCESS
}

fn list_table(engine: &Engine) -> ExitCode {
    let header = [tr!("Command"), tr!("Effect"), tr!("Runs as"), tr!("Title")];
    let mut rows = vec![header];
    for spec in engine.registry().specs() {
        let meta = spec.meta();
        let effect = if meta.external {
            tr!("{effect}, external", effect = meta.effect.as_str())
        } else {
            String::from(meta.effect.as_str())
        };
        // The title is the English translation key. The translation layer offers lookup for
        // literal keys only, so it is shown in English until it offers one for keys known at
        // run time.
        rows.push([
            String::from(spec.id().as_str()),
            effect,
            String::from(meta.runs_as.as_str()),
            String::from(meta.title),
        ]);
    }
    let mut widths = [0_usize; 4];
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    for row in &rows {
        let mut line = String::new();
        for (index, (cell, width)) in row.iter().zip(widths).enumerate() {
            if index > 0 {
                line.push_str("  ");
            }
            line.push_str(cell);
            let padding = width.saturating_sub(cell.chars().count());
            line.extend(std::iter::repeat_n(' ', padding));
        }
        output::out(line.trim_end());
    }
    ExitCode::SUCCESS
}

async fn run_command(engine: &Engine, id: &str, source: &ParamsSource) -> ExitCode {
    let params = match read_params(source) {
        Ok(params) => params,
        Err(error) => {
            output::err_error(&error);
            return ExitCode::from(exit::USAGE);
        }
    };
    let invocation = engine.invoke(id, &params);
    // Ctrl+C cancels the command; the invocation then ends with `Cancelled`.
    let canceller = invocation.canceller();
    drop(tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            canceller.cancel();
        }
    }));
    match invocation.outcome().await {
        Ok(result) => {
            output::out_json(&result);
            ExitCode::SUCCESS
        }
        Err(error) => {
            output::err_error(&error);
            if error.category() == Category::Cancelled {
                ExitCode::from(exit::CANCELLED)
            } else {
                ExitCode::from(exit::FAILED)
            }
        }
    }
}

fn read_params(source: &ParamsSource) -> Result<Value, Error> {
    match source {
        ParamsSource::Empty => Ok(Value::Object(serde_json::Map::new())),
        ParamsSource::Text(text) => params::parse_json(text),
        ParamsSource::File(path) => {
            let text = std::fs::read_to_string(path).map_err(|_| {
                Error::new(
                    Category::InvalidInput,
                    error_code!("cli.params_file.unreadable"),
                )
            })?;
            params::parse_json(&text)
        }
    }
}

async fn version(engine: &Engine) -> ExitCode {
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
            ExitCode::SUCCESS
        }
        Err(error) => {
            output::err_error(&error);
            ExitCode::from(exit::FAILED)
        }
    }
}
