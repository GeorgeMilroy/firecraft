//! The emulator harness of QA-050: starts the Firebase Local Emulator Suite for one test, tells
//! the test where each emulator listens, resets their data, and stops every process it started.
//!
//! ```no_run
//! use firecraft_testkit::emulators::{EmulatorSuite, Service};
//!
//! let suite = EmulatorSuite::start()?;
//! let firestore = suite.endpoint(Service::Firestore); // http://127.0.0.1:<port>
//! // ... requests with `Authorization: Bearer owner` (KC-020) ...
//! suite.reset_all()?;
//! suite.stop()?; // or let it drop: dropping stops it too, also when the test panics
//! # Ok::<(), firecraft_testkit::emulators::HarnessError>(())
//! ```
//!
//! What a suite is:
//!
//! - **The pinned CLI**: [`FIREBASE_CLI_VERSION`], found through the environment variable
//!   [`CLI_ENV`] or on `PATH`. A missing or different CLI is an error that says how to install the
//!   right one; the harness never skips.
//! - **Four emulators**: Firestore, Authentication, Realtime Database and Cloud Storage, for a
//!   fresh `demo-` project ID, which the CLI runs without any credential and without contacting
//!   Google.
//! - **An environment built from nothing** (the `environment` module): the CLI gets `PATH`, what
//!   Windows and Java need, and home, configuration, cache and temporary directories inside the
//!   suite's own directory, and no other variable. So no token, proxy, endpoint override or
//!   stored credential of the person running the tests can reach it.
//! - **Free ports** on `127.0.0.1`, chosen when the suite starts, so that the default ports may be
//!   busy and several suites may run at once (QA-055). If another process takes one before the
//!   CLI binds it, the CLI exits, and the harness starts again on new ports, a few times at most.
//! - **One temporary directory** holds the configuration, the rules, the logs and the CLI's home
//!   and temporary files, and is removed when the suite stops.
//! - **Ready** means that the hub lists every emulator on the port the harness gave it, that the
//!   CLI has printed its "All emulators ready" line, and that the CLI is still running.
//! - **Stopping** ends every process the CLI started and nothing else, on request, on drop and
//!   when the test panics; see the `process` module for how on each platform. A test process
//!   killed from outside, as by nextest's `slow-timeout`, cannot run the harness's stop. On
//!   Windows the job object still ends the whole tree when the killed process's handles close,
//!   but the suite's directory stays in the temporary directory. On macOS and Linux the CLI runs
//!   in a process group of its own and the emulators in sessions of their own, so neither the
//!   test's death nor the terminal's Ctrl-C reaches them: an interrupted `cargo test` leaves the
//!   CLI and its Java processes running there until they are killed by hand.
//!
//! The harness never downloads anything (SEC-081). The pinned CLI starts an emulator from its
//! cache when the file is there and downloads it otherwise, so before starting the CLI the
//! harness checks that every file of [`EMULATOR_FILES`] is in the cache, with its expected size,
//! and fails with instructions if not; and it fails if the CLI's output still shows a download.
//! The cache is `FIREBASE_EMULATORS_PATH` when set, otherwise `~/.cache/firebase/emulators` of the
//! person running the tests. Continuous integration places the files there in advance, checked
//! against SHA-256 (`.github/actions/install-emulators`).
//!
//! # Running the end-to-end tests
//!
//! These tests need Java 21 and the pinned CLI, so they are marked `#[ignore]`: the ordinary test
//! run (`cargo xtask ci`, and `cargo test`) lists them as skipped, never as passed. The `e2e`
//! nextest profile selects them:
//!
//! ```text
//! cargo nextest run --locked --package firecraft-testkit --features emulators --profile e2e --run-ignored only
//! ```

mod cli;
mod config;
mod environment;
mod http;
mod process;

use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub use cli::{
    CLI_ENV, EMULATOR_FILES, EmulatorFile, FIREBASE_CLI_VERSION, check_emulator_files,
    check_version, locate,
};

use config::{Dirs, Ports};
use process::Tree;

/// The admin token the emulators accept in `Authorization: Bearer owner`: it bypasses Security
/// Rules in Firestore and the Realtime Database (KC-020), makes the Authentication emulator treat
/// the caller as an administrator, and does the same in the Storage emulator (KC-020a, confirmed
/// in firebase-tools `lib/emulator/storage/rules/utils.js`).
pub const ADMIN_TOKEN: &str = "owner";

/// How many times the harness tries to start a suite whose CLI exits before it is ready, each
/// time on new ports: another process may have taken a port between its choice and its use.
const START_ATTEMPTS: u32 = 3;

/// How often the harness looks at the hub and the CLI's output while the suite starts.
const POLL: Duration = Duration::from_millis(250);

/// How long `firebase --version` may take.
const VERSION_TIMEOUT: Duration = Duration::from_secs(60);

/// How much of each log an error message quotes, from its end.
const LOG_TAIL: usize = 6 * 1024;

/// The line the CLI prints once every emulator it started is ready (firebase-tools
/// `lib/commands/emulators-start.js`).
const READY_LINE: &str = "All emulators ready";

/// What the CLI prints before it downloads an emulator (firebase-tools `lib/emulator/download.js`).
const DOWNLOAD_LINE: &str = "downloading ";

/// One of the emulators the harness starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    /// Cloud Firestore.
    Firestore,
    /// Firebase Authentication.
    Auth,
    /// Realtime Database.
    Database,
    /// Cloud Storage for Firebase.
    Storage,
}

impl Service {
    /// Every emulator the harness starts.
    pub const ALL: [Self; 4] = [Self::Firestore, Self::Auth, Self::Database, Self::Storage];

    /// The emulator's name in the CLI's `--only` list and in the hub's answer (KC-018).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Firestore => "firestore",
            Self::Auth => "auth",
            Self::Database => "database",
            Self::Storage => "storage",
        }
    }
}

impl fmt::Display for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Where an emulator listens: always `127.0.0.1`, over plain HTTP.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Endpoint {
    port: u16,
}

impl Endpoint {
    /// The host every emulator of the harness listens on.
    pub const HOST: &'static str = "127.0.0.1";

    /// The host, `127.0.0.1`.
    #[must_use]
    pub const fn host(self) -> &'static str {
        Self::HOST
    }

    /// The port.
    #[must_use]
    pub const fn port(self) -> u16 {
        self.port
    }

    /// The origin, `http://127.0.0.1:<port>`, without a trailing slash.
    #[must_use]
    pub fn origin(self) -> String {
        format!("http://{}:{}", Self::HOST, self.port)
    }

    /// The socket address.
    #[must_use]
    pub fn socket_addr(self) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, self.port))
    }
}

/// Settings of a suite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// How long to wait until every emulator answers. The first start on a machine downloads
    /// about 225 MB of emulator JARs, so the default is generous.
    pub startup_timeout: Duration,
    /// How long the CLI has to stop the emulators cleanly before they are killed (macOS and
    /// Linux; Windows kills at once).
    pub stop_grace: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            startup_timeout: Duration::from_secs(180),
            stop_grace: Duration::from_secs(10),
        }
    }
}

/// Why the harness could not do what it was asked.
///
/// Its `Debug` form is its message, because a test meets it through `unwrap()`, which prints
/// `Debug`, and the message is what says how to fix the problem.
pub enum HarnessError {
    /// The Firebase CLI was not found.
    CliMissing {
        /// Where the harness looked.
        looked_in: String,
    },
    /// The Firebase CLI has another version than [`FIREBASE_CLI_VERSION`].
    CliVersion {
        /// The CLI that was found.
        cli: PathBuf,
        /// The version it reported.
        found: String,
        /// The version the harness requires.
        required: String,
    },
    /// A file, directory or process operation failed.
    Io {
        /// What the harness was doing.
        context: String,
        /// The operating system's error.
        error: std::io::Error,
    },
    /// The harness could not prepare a suite.
    Setup(String),
    /// Emulator files the pinned CLI needs are not in its cache.
    EmulatorsMissing {
        /// The cache.
        cache: PathBuf,
        /// The files missing or of the wrong size.
        missing: Vec<String>,
    },
    /// The CLI started a download, which the harness never allows (SEC-081).
    Downloaded {
        /// The end of the CLI's output.
        output: String,
    },
    /// The CLI exited before every emulator answered.
    CliExited {
        /// Its exit status.
        status: String,
        /// The end of its output and of the emulators' logs.
        output: String,
    },
    /// Not every emulator answered in time.
    StartTimeout {
        /// How long the harness waited.
        waited: Duration,
        /// The end of the CLI's output and of the emulators' logs.
        output: String,
    },
    /// The process table could not be read.
    ProcessTable(String),
    /// Processes the harness started were still running after it stopped them.
    StopFailed {
        /// The processes, as `name (pid N)`.
        survivors: Vec<String>,
    },
    /// A reset call was refused.
    Reset {
        /// The emulator.
        service: Service,
        /// The status and body of the answer, or the connection error.
        detail: String,
    },
}

impl HarnessError {
    fn io(context: &str, error: std::io::Error) -> Self {
        Self::Io {
            context: context.to_owned(),
            error,
        }
    }
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CliMissing { looked_in } => write!(
                f,
                "the Firebase CLI was not found (looked in {looked_in}). {}",
                cli::install_hint()
            ),
            Self::CliVersion {
                cli,
                found,
                required,
            } => write!(
                f,
                "the Firebase CLI at {} reports version {found}, but the emulator harness \
                 requires {required}. {}",
                cli.display(),
                cli::install_hint()
            ),
            Self::Io { context, error } => write!(f, "{context}: {error}"),
            Self::EmulatorsMissing { cache, missing } => write!(
                f,
                "these emulator files of Firebase CLI {FIREBASE_CLI_VERSION} are missing from {} \
                 or have the wrong size: {}. {}",
                cache.display(),
                missing.join(", "),
                cli::emulators_hint()
            ),
            Self::Downloaded { output } => write!(
                f,
                "the Firebase CLI started to download an emulator, which the harness never \
                 allows. {} Its output ends with:\n{output}",
                cli::emulators_hint()
            ),
            Self::Setup(message) | Self::ProcessTable(message) => f.write_str(message),
            Self::CliExited { status, output } => write!(
                f,
                "the Firebase CLI exited ({status}) before every emulator was ready. Its output \
                 and the emulators' logs end with:\n{output}"
            ),
            Self::StartTimeout { waited, output } => write!(
                f,
                "the suite was not ready within {} s. The CLI's output and the emulators' logs \
                 end with:\n{output}",
                waited.as_secs()
            ),
            Self::StopFailed { survivors } => write!(
                f,
                "these processes started by the emulator harness were still running after it \
                 stopped them: {}",
                survivors.join(", ")
            ),
            Self::Reset { service, detail } => {
                write!(f, "resetting the {service} emulator failed: {detail}")
            }
        }
    }
}

impl fmt::Debug for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for HarnessError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// A running Emulator Suite. Dropping it stops every process it started and removes its
/// directory.
#[derive(Debug)]
pub struct EmulatorSuite {
    project_id: String,
    ports: Ports,
    dirs: Dirs,
    options: Options,
    /// Where the CLI finds the emulator files.
    emulators: PathBuf,
    /// The CLI and every process it started, until they are stopped.
    tree: Option<Tree>,
}

impl EmulatorSuite {
    /// Starts a suite with the default [`Options`].
    ///
    /// # Errors
    ///
    /// When the CLI is missing or has another version, when an emulator file is missing, when
    /// the emulators do not come up in time (the error quotes their output), or when a file or
    /// process operation fails.
    pub fn start() -> Result<Self, HarnessError> {
        Self::start_with(Options::default())
    }

    /// Starts a suite.
    ///
    /// # Errors
    ///
    /// As [`EmulatorSuite::start`].
    pub fn start_with(options: Options) -> Result<Self, HarnessError> {
        let cli = cli::locate_from_env()?;
        let emulators = environment::emulators_path(&environment::from_process)?;
        cli::check_emulator_files(&emulators)?;
        let mut attempt = 1;
        loop {
            match Self::start_once(&cli, &emulators, options) {
                // The CLI exits before it is ready when a port the harness chose was taken in
                // the meantime; new ports are chosen on every attempt.
                Err(HarnessError::CliExited { .. }) if attempt < START_ATTEMPTS => {
                    attempt = attempt.saturating_add(1);
                }
                result => return result,
            }
        }
    }

    fn start_once(cli: &Path, emulators: &Path, options: Options) -> Result<Self, HarnessError> {
        let project_id = config::project_id();
        let dirs = Dirs::create(&project_id)?;
        let mut suite = Self {
            project_id,
            ports: Ports::free()?,
            dirs,
            options,
            emulators: emulators.to_path_buf(),
            tree: None,
        };
        // From here on, dropping `suite` removes the directory and stops whatever was started.
        suite.dirs.write_files(suite.ports)?;
        let version = suite.run_version(cli)?;
        cli::check_version(cli, &version, FIREBASE_CLI_VERSION)?;

        let only = Service::ALL.map(Service::name).join(",");
        let mut command = suite.command(cli)?;
        command.args([
            "emulators:start",
            "--only",
            &only,
            "--project",
            &suite.project_id,
        ]);
        suite.tree = Some(process::spawn(command)?);
        if let Err(error) = suite.wait_until_ready() {
            // Stop first, so that the logs are complete, then quote them; dropping `suite`
            // afterwards only removes the directory.
            let stopped = suite.shutdown(false);
            let error = match error {
                HarnessError::CliExited { status, .. } => HarnessError::CliExited {
                    status,
                    output: suite.output_tail(),
                },
                HarnessError::StartTimeout { waited, .. } => HarnessError::StartTimeout {
                    waited,
                    output: suite.output_tail(),
                },
                HarnessError::Downloaded { .. } => HarnessError::Downloaded {
                    output: suite.output_tail(),
                },
                other => other,
            };
            stopped?;
            return Err(error);
        }
        if let Some(tree) = suite.tree.as_mut() {
            tree.record()?;
        }
        Ok(suite)
    }

    /// A command for the CLI: working directory, environment and output set up.
    fn command(&self, cli: &Path) -> Result<Command, HarnessError> {
        let output = File::options()
            .create(true)
            .append(true)
            .open(&self.dirs.output)
            .map_err(|error| HarnessError::io("cannot create the CLI's log", error))?;
        let errors = output
            .try_clone()
            .map_err(|error| HarnessError::io("cannot share the CLI's log", error))?;
        let mut command = Command::new(cli);
        command
            .current_dir(&self.dirs.root)
            .stdin(Stdio::null())
            .stdout(output)
            .stderr(errors);
        environment::apply(
            &mut command,
            &self.dirs,
            &self.emulators,
            &environment::from_process,
        );
        Ok(command)
    }

    /// Runs `firebase --version` and returns its output.
    fn run_version(&self, cli: &Path) -> Result<String, HarnessError> {
        let mut command = self.command(cli)?;
        command.arg("--version");
        let mut tree = process::spawn(command)?;
        let started = Instant::now();
        let finished = loop {
            if tree.root_exit().is_some() {
                break true;
            }
            if started.elapsed() >= VERSION_TIMEOUT {
                break false;
            }
            std::thread::sleep(POLL);
        };
        // Whatever it started ends with it.
        tree.stop(Duration::ZERO)?;
        if !finished {
            return Err(HarnessError::Setup(format!(
                "`{} --version` did not finish within {} s",
                cli.display(),
                VERSION_TIMEOUT.as_secs()
            )));
        }
        let text = std::fs::read(&self.dirs.output)
            .map_err(|error| HarnessError::io("cannot read the CLI's output", error))?;
        // Start the log afresh for the emulators.
        std::fs::write(&self.dirs.output, b"")
            .map_err(|error| HarnessError::io("cannot clear the CLI's log", error))?;
        Ok(String::from_utf8_lossy(&text).into_owned())
    }

    /// Waits until the suite is ready: the hub (KC-018) lists every emulator on the port the
    /// harness gave it, the CLI has printed its ready line, and the CLI still runs.
    fn wait_until_ready(&mut self) -> Result<(), HarnessError> {
        let started = Instant::now();
        loop {
            self.check_no_download()?;
            self.check_cli_runs()?;
            if self.cli_says_ready() && self.hub_lists_every_emulator() {
                // The CLI may have died in the moment between the two checks.
                self.check_no_download()?;
                return self.check_cli_runs();
            }
            if started.elapsed() >= self.options.startup_timeout {
                return Err(HarnessError::StartTimeout {
                    waited: self.options.startup_timeout,
                    output: String::new(),
                });
            }
            std::thread::sleep(POLL);
        }
    }

    fn check_cli_runs(&mut self) -> Result<(), HarnessError> {
        match self.tree.as_mut().and_then(Tree::root_exit) {
            Some(status) => Err(HarnessError::CliExited {
                status,
                output: String::new(),
            }),
            None => Ok(()),
        }
    }

    fn cli_output(&self) -> String {
        std::fs::read(&self.dirs.output)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    }

    fn cli_says_ready(&self) -> bool {
        self.cli_output().contains(READY_LINE)
    }

    fn check_no_download(&self) -> Result<(), HarnessError> {
        if self
            .cli_output()
            .to_ascii_lowercase()
            .contains(DOWNLOAD_LINE)
        {
            Err(HarnessError::Downloaded {
                output: String::new(),
            })
        } else {
            Ok(())
        }
    }

    fn hub_lists_every_emulator(&self) -> bool {
        let Ok(response) = http::request(self.ports.hub, "GET", "/emulators", &[], &[]) else {
            return false;
        };
        if response.status != 200 {
            return false;
        }
        let Ok(listed) = serde_json::from_slice::<serde_json::Value>(&response.body) else {
            return false;
        };
        Service::ALL.iter().all(|service| {
            listed
                .get(service.name())
                .and_then(|entry| entry.get("port"))
                .and_then(serde_json::Value::as_u64)
                == Some(u64::from(self.ports.of(*service)))
        })
    }

    /// The end of the CLI's output and of every emulator log in the suite's directory.
    fn output_tail(&self) -> String {
        let mut logs = vec![self.dirs.output.clone()];
        if let Ok(entries) = std::fs::read_dir(&self.dirs.root) {
            let mut debug_logs: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.ends_with("-debug.log"))
                })
                .collect();
            debug_logs.sort();
            logs.extend(debug_logs);
        }
        let mut text = String::new();
        for log in logs {
            let mut bytes = Vec::new();
            if File::open(&log)
                .and_then(|mut file| file.read_to_end(&mut bytes))
                .is_err()
            {
                continue;
            }
            let tail = bytes
                .get(bytes.len().saturating_sub(LOG_TAIL)..)
                .unwrap_or_default();
            let name = log
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("log");
            text.push_str(&format!(
                "--- {name} ---\n{}\n",
                String::from_utf8_lossy(tail)
            ));
        }
        text
    }

    /// The suite's project ID, `demo-` followed by a random part.
    #[must_use]
    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    /// The suite's own directory: its configuration, logs, and the CLI's home and temporary
    /// directories. No other suite uses it.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.dirs.root
    }

    /// Where `service` listens.
    #[must_use]
    pub const fn endpoint(&self, service: Service) -> Endpoint {
        Endpoint {
            port: self.ports.of(service),
        }
    }

    /// Where the Emulator Hub listens (KC-018).
    #[must_use]
    pub const fn hub(&self) -> Endpoint {
        Endpoint {
            port: self.ports.hub,
        }
    }

    /// Every port the suite's configuration gives the CLI: the hub, the four emulators, the
    /// Firestore emulator's WebSocket and the logging emulator.
    #[must_use]
    pub const fn configured_ports(&self) -> [u16; 7] {
        [
            self.ports.hub,
            self.ports.firestore,
            self.ports.firestore_websocket,
            self.ports.auth,
            self.ports.database,
            self.ports.storage,
            self.ports.logging,
        ]
    }

    /// The Realtime Database namespace of the project's default instance, for the `ns` query
    /// parameter (KC-066).
    #[must_use]
    pub fn database_namespace(&self) -> String {
        format!("{}-default-rtdb", self.project_id)
    }

    /// The name of the project's default Storage bucket.
    #[must_use]
    pub fn storage_bucket(&self) -> String {
        format!("{}.appspot.com", self.project_id)
    }

    /// Clears the data of `service`: the emulator-only endpoints of KC-021 for Firestore and
    /// Authentication, `POST /internal/reset` for Storage (firebase-tools
    /// `lib/emulator/storage/server.js`), and writing `null` at the root of the default instance
    /// for the Realtime Database, which has no reset endpoint.
    ///
    /// # Errors
    ///
    /// [`HarnessError::Reset`] when the emulator does not answer with status 200.
    pub fn reset(&self, service: Service) -> Result<(), HarnessError> {
        let port = self.ports.of(service);
        let bearer = format!("Bearer {ADMIN_TOKEN}");
        let project = &self.project_id;
        let response = match service {
            Service::Firestore => http::request(
                port,
                "DELETE",
                &format!("/emulator/v1/projects/{project}/databases/(default)/documents"),
                &[],
                &[],
            ),
            Service::Auth => http::request(
                port,
                "DELETE",
                &format!("/emulator/v1/projects/{project}/accounts"),
                &[("Authorization", &bearer)],
                &[],
            ),
            Service::Database => http::request(
                port,
                "PUT",
                &format!("/.json?ns={}", self.database_namespace()),
                &[
                    ("Authorization", &bearer),
                    ("Content-Type", "application/json"),
                ],
                b"null",
            ),
            Service::Storage => http::request(port, "POST", "/internal/reset", &[], &[]),
        };
        match response {
            Ok(response) if response.status == 200 => Ok(()),
            Ok(response) => Err(HarnessError::Reset {
                service,
                detail: format!(
                    "status {}: {}",
                    response.status,
                    String::from_utf8_lossy(&response.body)
                ),
            }),
            Err(error) => Err(HarnessError::Reset {
                service,
                detail: error.to_string(),
            }),
        }
    }

    /// Clears the data of every emulator.
    ///
    /// # Errors
    ///
    /// The first reset that fails.
    pub fn reset_all(&self) -> Result<(), HarnessError> {
        Service::ALL
            .iter()
            .try_for_each(|service| self.reset(*service))
    }

    /// Stops every process the suite started, checks that none is left, and removes the suite's
    /// directory.
    ///
    /// # Errors
    ///
    /// [`HarnessError::StopFailed`] when a process survives being stopped, an error naming the
    /// processes whose state cannot be confirmed, or an I/O error when the directory cannot be
    /// removed.
    pub fn stop(mut self) -> Result<(), HarnessError> {
        self.shutdown(true)
    }

    /// Stops the processes and, when `remove` holds, removes the directory. Safe to call twice.
    fn shutdown(&mut self, remove: bool) -> Result<(), HarnessError> {
        let stopped = match self.tree.take() {
            Some(mut tree) => tree.stop(self.options.stop_grace),
            None => Ok(()),
        };
        if remove && self.dirs.root.exists() {
            remove_dir(&self.dirs.root)?;
        }
        stopped
    }
}

impl Drop for EmulatorSuite {
    #[allow(
        clippy::print_stderr,
        reason = "a drop cannot return an error, and a process left running or the logs of a \
                  failed test must not go unnoticed"
    )]
    fn drop(&mut self) {
        // When the test failed, its output shows the emulators' logs, which the directory's
        // removal would otherwise destroy.
        let panicking = std::thread::panicking();
        let stopped = self.shutdown(false);
        if panicking && self.dirs.root.exists() {
            eprintln!(
                "emulator harness: the test failed; the CLI's output and the emulators' logs \
                 end with:\n{}",
                self.output_tail()
            );
        }
        let removed = if self.dirs.root.exists() {
            remove_dir(&self.dirs.root)
        } else {
            Ok(())
        };
        for error in [stopped.err(), removed.err()].into_iter().flatten() {
            eprintln!("emulator harness: {error}");
        }
    }
}

/// Removes a directory, retrying for a while: on Windows a terminated process's files stay open
/// for a moment after it has exited.
fn remove_dir(dir: &Path) -> Result<(), HarnessError> {
    let started = Instant::now();
    loop {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) if started.elapsed() >= process::KILL_TIMEOUT => {
                return Err(HarnessError::io(
                    &format!("cannot remove {}", dir.display()),
                    error,
                ));
            }
            Err(_) => std::thread::sleep(POLL),
        }
    }
}
