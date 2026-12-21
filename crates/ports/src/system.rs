//! The small ports: `Clock`, `Random`, `Spawner`, `Opener`, `Process`, `LocalListener` and
//! `InstanceLock`.

use std::time::Duration;

use firecraft_model::{Error, MonotonicTime, SecretBytes, UtcTime};
use url::Url;

use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

pub mod process;

use process::{LocationFacts, ProgramLocation, Run, SearchInputs};

/// The current time (spec 002 section 5). `model` never reads a clock (ARC-014); this port is
/// where time enters.
///
/// An adapter **must** return a monotonic reading that never decreases. Waiting is a method of
/// this port too ([`Clock::sleep`]), so that the fake clock controls every wait as it controls
/// every reading.
pub trait Clock: MaybeSend + MaybeSync {
    /// The wall-clock time, for timestamps shown to the user or stored.
    fn now_utc(&self) -> UtcTime;

    /// A monotonic reading, for measuring intervals and deadlines.
    fn monotonic(&self) -> MonotonicTime;

    /// A future that completes once `duration` has passed since this call.
    ///
    /// An adapter **must**:
    ///
    /// - complete it no earlier than `duration` after the call, measured on the reading
    ///   [`Clock::monotonic`] gives: a caller that reads the clock once the future completes
    ///   finds at least the deadline;
    /// - be free to complete it later, by any amount: a browser slows the timers of a hidden tab,
    ///   and a loaded machine runs a woken task late. A caller that needs a limit measures it on
    ///   [`Clock::monotonic`] and treats a wake-up only as the moment to look again;
    /// - leave nothing behind when the future is dropped before it completes: no timer still set,
    ///   nothing woken later. Dropping it is how a wait is cancelled (ARC-037);
    /// - complete a zero `duration` on a later turn, never inside the first poll, so that a loop
    ///   that sleeps lets other tasks run.
    ///
    /// The deadline is fixed when `sleep` is called, not when the future is first polled.
    fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()>;
}

/// Cryptographically secure random bytes (spec 002 section 5): keys, nonces, PKCE verifiers.
///
/// An adapter **must** use the operating system's or the browser's secure generator and
/// **must not** fall back to anything weaker: if the generator fails, it fails.
pub trait Random: MaybeSend + MaybeSync {
    /// Fills `buffer` with random bytes.
    ///
    /// # Errors
    ///
    /// When the platform generator is unavailable.
    fn fill(&self, buffer: &mut [u8]) -> Result<(), Error>;
}

/// Starts background tasks and lets long work give way to input and rendering (ARC-040, ARC-042).
///
/// An adapter **must** start a task on a later turn of the event loop, not inside `spawn`, and
/// make [`Spawner::yield_now`] give other tasks and, on the web, the page's rendering a chance to
/// run: a browser *task*, not a microtask. Results travel back through the engine's events, so
/// `spawn` returns no handle; cancellation is cooperative (ARC-037).
pub trait Spawner: MaybeSend + MaybeSync {
    /// Starts `task`.
    ///
    /// # Errors
    ///
    /// When the runtime is shutting down.
    fn spawn(&self, task: BoxFuture<'static, ()>) -> Result<(), Error>;

    /// A future that completes after other ready work has had a turn.
    fn yield_now(&self) -> BoxFuture<'static, ()>;
}

/// Opens a URL in the system browser, or in a new tab on the web (spec 002 section 5).
///
/// An adapter **must** refuse every scheme other than `http` and `https` (SEC-032), and on
/// desktop **must** hand the URL, as one argument, to the system's own interface or program for
/// opening an address: never to a command interpreter, and never as part of a command line built
/// as text (SEC-011). Which addresses are opened without a confirmation, and the confirmation
/// that shows the full URL for every other, are the caller's job (SEC-011, SEC-032). Opening a
/// local file the user asked for (ST-057) is added to this port with the Storage work.
pub trait Opener: MaybeSend + MaybeSync {
    /// Opens `url`.
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>>;
}

/// What a finished program returned.
#[derive(Debug)]
pub struct ProcessOutput {
    /// The exit code, if the program exited normally.
    pub exit_code: Option<i32>,
    /// Standard output, treated as a secret (SEC-011).
    pub stdout: SecretBytes,
    /// Standard error, treated as a secret as well: tools print tokens there too (SEC-121).
    pub stderr: SecretBytes,
}

/// Finds, examines and runs the one external program FireCraft may run: the Google Cloud CLI
/// (SEC-011). The Firebase CLI is not one, because it prints no short-lived token (CON-124).
///
/// Every path reaches the port as a [`ProgramLocation`], which only a path that passed the rules
/// of SEC-117 and SEC-126 can become, so an adapter never asks the file system about, nor starts,
/// a path those rules refuse. Which location is used, and whether the user confirmed it, is the
/// caller's decision (`firecraft-auth`'s `gcloud` module); the port only does what it is told,
/// and checks again what it can check by itself ([`process::check_run`]).
///
/// An adapter **must**:
///
/// - look at a location without reading the file's contents ([`Process::is_file`],
///   [`Process::inspect`]); resolve it, on every system, to its real path, which must pass the
///   same rules as a location (on Windows the system's final path, refused unless it is on a
///   drive: [`process::windows_real_path`]); and on macOS and Linux read the facts of the real
///   path without following a link;
/// - start the program by the absolute path [`Run::location`] gives, which the caller sets to the
///   real path it judged and never to a location that may still lead elsewhere, with exactly the
///   arguments given,
///   no shell where the entry point is an executable, and on Windows through the standard
///   library's handling of batch files (KC-354), never through a command line it builds itself;
///   with standard input connected to the null device, no console window, and the folder that
///   holds the file as the working directory (SEC-126);
/// - pass FireCraft's environment on unchanged, adding and removing nothing (SEC-120);
/// - read each output stream only up to [`Run::output_limit`] and end the program when one
///   passes it, never reading the whole output and measuring it afterwards (SEC-061);
/// - end the program when [`Run::time_limit`] is reached, and when the future of
///   [`Process::run`] is dropped before it completes, which is how a run is cancelled
///   (ARC-037). Ending means the program this call started and every process it started in
///   turn, through what the call holds: on Windows a job object the program was in before it
///   could start anything, on macOS and Linux the program's new process group; never by name,
///   never by an id read from a listing (SEC-119, KC-224). `run` completes only after the program
///   it started has been waited for.
///
/// The browser adapter reports the port as unsupported (ARC-046).
pub trait Process: MaybeSend + MaybeSync {
    /// The system, and the values of `PATH` and the home folder, that the search for `gcloud`
    /// starts from (CON-125). Reading them reads no file and starts nothing.
    fn search_inputs(&self) -> BoxFuture<'_, Result<SearchInputs, Error>>;

    /// Whether a regular file is at `location` (CON-125, CON-126): by its path only, without
    /// reading its contents. A location that cannot be examined counts as no file.
    fn is_file(&self, location: &ProgramLocation) -> BoxFuture<'_, Result<bool, Error>>;

    /// The facts SEC-126 judges a location by: its real path, and on macOS and Linux who owns
    /// and can write it and the folders above it, and its fingerprint. Reads no contents.
    fn inspect(&self, location: &ProgramLocation) -> BoxFuture<'_, Result<LocationFacts, Error>>;

    /// The sign-in files CON-126 suggests: whether the Application Default Credentials file
    /// exists, and the file `GOOGLE_APPLICATION_CREDENTIALS` names. By path only: no file is
    /// opened, nothing is started and no host is contacted.
    fn sign_in_files(&self) -> BoxFuture<'_, Result<process::SignInFiles, Error>>;

    /// Starts the program `run` names and waits for it to finish, within its limits.
    fn run(&self, run: Run) -> BoxFuture<'_, Result<ProcessOutput, Error>>;
}

/// A loopback connection accepted by a [`LoopbackListener`].
pub trait LoopbackStream: MaybeSend {
    /// Up to `max` bytes, or `None` once the peer has closed its side.
    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>>;

    /// Writes all of `bytes`.
    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>>;
}

/// A listening socket on a loopback address.
pub trait LoopbackListener: MaybeSend {
    /// The port it listens on.
    fn port(&self) -> u16;

    /// Waits for the next connection.
    fn accept(&mut self) -> BoxFuture<'_, Result<Box<dyn LoopbackStream>, Error>>;
}

/// Accepts connections on loopback only: the OAuth redirect of a Google sign-in (SEC-127, M1)
/// and the automation server (SCR-124, M9). It is the only way in (ARC-021).
///
/// An adapter **must** bind to `127.0.0.1` on an ephemeral port chosen by the system, never to
/// another interface and never with an option that lets another socket share the address.
/// Dropping the listener closes it. The browser adapter reports this port as unsupported. Which
/// request ends a sign-in's wait, what every other request is answered, and the five-minute
/// limit are the caller's rules (SEC-127); the limits on connections and on what is read from
/// each are the adapter's.
pub trait LocalListener: MaybeSend + MaybeSync {
    /// Starts listening.
    fn bind(&self) -> BoxFuture<'_, Result<Box<dyn LoopbackListener>, Error>>;
}

/// Proof that this instance holds the store. Dropping it releases the lock.
pub trait InstanceGuard: MaybeSend {
    /// A future that completes once this instance has lost the lock to another (ARC-045: a
    /// browser tab whose store another tab took over), and never before. It does not complete
    /// when the guard is dropped, which releases the lock rather than losing it. Dropping the
    /// future cancels the wait and leaves nothing behind (ARC-037); each call gives a future of
    /// its own, and one asked for after the loss completes on its first poll.
    ///
    /// It is how the interface learns that it must say why the store is no longer this
    /// instance's (ARC-045), without polling. It fences nothing: the store's epoch refuses every
    /// write of an instance that lost the store, whatever the instance believes.
    ///
    /// The default never completes: a lock that is exclusive for the life of the process
    /// (desktop) cannot be taken from its holder.
    fn lost(&self) -> BoxFuture<'static, ()> {
        Box::pin(std::future::pending())
    }
}

/// Ensures one writer to the local store (ARC-045).
///
/// An adapter **must** release the lock when the guard is dropped and when the process ends,
/// even by a crash (a file lock on desktop, the Web Locks API on the web). The hand-over between
/// browser tabs that ARC-045 describes is added in M1.
pub trait InstanceLock: MaybeSend + MaybeSync {
    /// The lock, or `None` if another instance holds it.
    fn try_acquire(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>>;
}
