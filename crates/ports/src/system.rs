//! The small ports: `Clock`, `Random`, `Spawner`, `Opener`, `Process`, `LocalListener` and
//! `InstanceLock`.

use firecraft_model::{Error, MonotonicTime, SecretBytes, UtcTime};
use url::Url;

use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

/// The current time (spec 002 section 5). `model` never reads a clock (ARC-014); this port is
/// where time enters.
///
/// An adapter **must** return a monotonic reading that never decreases. Timers (sleeping until a
/// deadline) arrive with the retry backoff of ARC-052 in M2, as a method of this port, so that
/// the fake clock controls them too.
pub trait Clock: MaybeSend + MaybeSync {
    /// The wall-clock time, for timestamps shown to the user or stored.
    fn now_utc(&self) -> UtcTime;

    /// A monotonic reading, for measuring intervals and deadlines.
    fn monotonic(&self) -> MonotonicTime;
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
/// An adapter **must** refuse every scheme other than `http` and `https` (SEC-032); the
/// confirmation that shows the full URL is the interface's job. Opening a local file the user
/// asked for (ST-057) is added to this port with the Storage work.
pub trait Opener: MaybeSend + MaybeSync {
    /// Opens `url`.
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>>;
}

/// The external programs FireCraft may run (SEC-011).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Program {
    /// The Google Cloud CLI. It is the only program a command may run: the Firebase CLI is not
    /// one, because it prints no short-lived token (CON-124).
    Gcloud,
}

/// What a finished program returned.
#[derive(Debug)]
pub struct ProcessOutput {
    /// The exit code, if the program exited normally.
    pub exit_code: Option<i32>,
    /// Standard output, treated as a secret (SEC-011).
    pub stdout: SecretBytes,
    /// Standard error, treated as a secret as well: tools print tokens there too.
    pub stderr: SecretBytes,
}

/// Runs an allow-listed program with constant arguments and captures its output (SEC-011).
///
/// The arguments are `&'static` so that no text from the user or from remote data can reach a
/// command line. An adapter **must** run the program from the location the user confirmed, without
/// a shell where the entry point is an executable (on Windows `gcloud` is a batch file, KC-088),
/// and with a timeout. The browser adapter reports this port as unsupported. Where the confirmed
/// location comes from is decided in M1 with the `gcloud` sign-in.
pub trait Process: MaybeSend + MaybeSync {
    /// Runs `program` with `args` and waits for it to finish.
    fn run(
        &self,
        program: Program,
        args: &'static [&'static str],
    ) -> BoxFuture<'_, Result<ProcessOutput, Error>>;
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

/// Accepts connections on loopback only: the OAuth redirect (SEC-012, M11) and the automation
/// server (SCR-124, M9). It is the only way in (ARC-021).
///
/// An adapter **must** bind to `127.0.0.1` on an ephemeral port chosen by the system and never
/// to another interface. Dropping the listener closes it. The browser adapter reports this port as
/// unsupported. The single-request and timeout rules of SEC-012 belong to the caller.
pub trait LocalListener: MaybeSend + MaybeSync {
    /// Starts listening.
    fn bind(&self) -> BoxFuture<'_, Result<Box<dyn LoopbackListener>, Error>>;
}

/// Proof that this instance holds the store. Dropping it releases the lock.
pub trait InstanceGuard: MaybeSend {}

/// Ensures one writer to the local store (ARC-045).
///
/// An adapter **must** release the lock when the guard is dropped and when the process ends,
/// even by a crash (a file lock on desktop, the Web Locks API on the web). The hand-over between
/// browser tabs that ARC-045 describes is added in M1.
pub trait InstanceLock: MaybeSend + MaybeSync {
    /// The lock, or `None` if another instance holds it.
    fn try_acquire(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>>;
}
