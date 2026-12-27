//! The desktop `Process` adapter (SEC-011, SEC-061, SEC-119, SEC-120, SEC-126, CON-125).
//!
//! It looks at a location by its metadata only, after resolving it to its real path on every
//! system, and starts the program with the standard library's `Command`: by the absolute path it
//! is given, which its caller sets to the real path it judged, with the fixed arguments, standard
//! input from the null device, the folder that holds the file as the working directory, no
//! console window on Windows, and FireCraft's environment passed on unchanged (SEC-120). On
//! Windows the location is `gcloud.cmd`, which the standard library starts through the command
//! interpreter with the quoting of KC-354; this adapter never builds a command line itself.
//!
//! A run is watched by a thread of its own. Two more threads read standard output and standard
//! error, each into a buffer sized for the limit, and stop at the limit (SEC-061). The program is
//! ended, together with every process it started (SEC-119), when a stream passes its limit, when
//! the time limit is reached, and when the future of the run is dropped (ARC-037); the run
//! completes only once the program has been waited for.
//!
//! The tree is held by the operating system, never found in the process table: on Windows the
//! program is created suspended in a job object of its own and resumed only once it is in the
//! job, so nothing it starts can escape it, and ending the program terminates the job, which is
//! also set to end its processes when its handle closes (when the run completes, and when
//! FireCraft exits while a run is in flight); on macOS and Linux the program leads a new process
//! group, and ending it kills the group. `process-wrap` makes those calls, since the workspace
//! forbids `unsafe` code. What remains on macOS and Linux: a descendant that leaves the group
//! (by starting a session of its own) is not reached, a descendant still running when the
//! program completes normally is left alone, and nothing ends the group when FireCraft itself is
//! killed; the standard library offers no safe call for any of these.

use std::fs::Metadata;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant, UNIX_EPOCH};

use firecraft_model::{Category, Error, SecretBytes};
#[cfg(windows)]
use firecraft_ports::system::process::windows_real_path;
use firecraft_ports::system::process::{
    Fingerprint, HostSystem, LocationFacts, NamedFile, ProgramLocation, Run, SearchInputs,
    SignInFiles, check_location, check_run, codes,
};
use firecraft_ports::{BoxFuture, Process, ProcessOutput};

/// How often the watching thread looks at the child while it waits for an event.
const POLL: Duration = Duration::from_millis(20);

/// The most bytes one read asks for.
const CHUNK: usize = 8 * 1024;

/// The system this adapter runs on, whose rules every location it is given must have passed.
#[must_use]
pub const fn host_system() -> HostSystem {
    if cfg!(windows) {
        HostSystem::Windows
    } else if cfg!(target_os = "macos") {
        HostSystem::MacOs
    } else {
        HostSystem::Linux
    }
}

/// Where the search inputs come from.
#[derive(Clone, Debug)]
enum Inputs {
    /// The process's own environment, read at each search.
    Environment,
    /// Values a test made, so that no variable of the machine is read or shown.
    Given(SearchInputs),
}

/// Where the paths of the sign-in files CON-126 suggests come from.
#[derive(Clone, Debug, Default)]
enum SignInPaths {
    /// The process's own environment, read at each look.
    #[default]
    Environment,
    /// Paths a test made: the Application Default Credentials file and the value of
    /// `GOOGLE_APPLICATION_CREDENTIALS`, each `None` for none. No variable of the machine is read.
    Given {
        application_default_credentials: Option<String>,
        credentials_file: Option<String>,
    },
}

/// What the time limit of a run is measured by: the system's monotonic clock.
type Now = Arc<dyn Fn() -> Instant + Send + Sync>;

/// The `Process` port on desktop.
#[derive(Clone)]
pub struct NativeProcess {
    inputs: Inputs,
    sign_in_paths: SignInPaths,
    starter: Arc<dyn Starter>,
    now: Now,
}

impl std::fmt::Debug for NativeProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeProcess").finish_non_exhaustive()
    }
}

impl Default for NativeProcess {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeProcess {
    /// The adapter over this machine: the search reads `PATH` and, on macOS and Linux, `HOME`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inputs: Inputs::Environment,
            sign_in_paths: SignInPaths::Environment,
            starter: Arc::new(SystemStarter),
            now: Arc::new(Instant::now),
        }
    }

    /// The adapter with the search inputs given, as a test gives the `PATH` and home folder of a
    /// directory tree it made. It finds no sign-in file until
    /// [`NativeProcess::with_sign_in_paths`] gives their paths: no variable of the machine is
    /// read. Everything else is as [`NativeProcess::new`].
    #[must_use]
    pub fn with_inputs(inputs: SearchInputs) -> Self {
        Self {
            inputs: Inputs::Given(inputs),
            sign_in_paths: SignInPaths::Given {
                application_default_credentials: None,
                credentials_file: None,
            },
            starter: Arc::new(SystemStarter),
            now: Arc::new(Instant::now),
        }
    }

    /// The same adapter, looking for the sign-in files of CON-126 at the paths a test made: where
    /// the Application Default Credentials file would be, and the value of
    /// `GOOGLE_APPLICATION_CREDENTIALS`, each `None` for none.
    #[must_use]
    pub fn with_sign_in_paths(
        mut self,
        application_default_credentials: Option<String>,
        credentials_file: Option<String>,
    ) -> Self {
        self.sign_in_paths = SignInPaths::Given {
            application_default_credentials,
            credentials_file,
        };
        self
    }

    /// The same adapter, measuring the time limit of its runs by `now`, so that a contract test lets
    /// a limit pass once the program it is about runs, however long the machine took to start it.
    /// Only in a build with the test-only `testkit` feature (ARC-091).
    #[cfg(feature = "testkit")]
    #[must_use]
    pub fn measuring_time_by(mut self, now: impl Fn() -> Instant + Send + Sync + 'static) -> Self {
        self.now = Arc::new(now);
        self
    }

    #[cfg(test)]
    fn with_starter(starter: Arc<dyn Starter>) -> Self {
        Self {
            inputs: Inputs::Environment,
            sign_in_paths: SignInPaths::Environment,
            starter,
            now: Arc::new(Instant::now),
        }
    }
}

/// Where the Google Cloud CLI writes the Application Default Credentials file on `system`
/// (KC-007), from the folder the system gives: `APPDATA` on Windows, `HOME` elsewhere.
fn application_default_credentials(system: HostSystem, folder: &str) -> String {
    match system {
        HostSystem::Windows => format!("{folder}\\gcloud\\application_default_credentials.json"),
        HostSystem::MacOs | HostSystem::Linux => {
            format!("{folder}/.config/gcloud/application_default_credentials.json")
        }
    }
}

/// The paths of the sign-in files of this machine (KC-007).
fn environment_sign_in_paths() -> (Option<String>, Option<String>) {
    let system = host_system();
    let folder = match system {
        HostSystem::Windows => std::env::var("APPDATA").ok(),
        HostSystem::MacOs | HostSystem::Linux => std::env::var("HOME").ok(),
    };
    (
        folder
            .filter(|folder| !folder.is_empty())
            .map(|folder| application_default_credentials(system, &folder)),
        std::env::var("GOOGLE_APPLICATION_CREDENTIALS")
            .ok()
            .filter(|path| !path.is_empty()),
    )
}

/// Whether a regular file is at `path`: by its metadata only, the file is never opened
/// (CON-126). A path that may name a place on the network is not looked at, since asking for it
/// would contact that host: it is reported as no file ([`may_name_the_network`]).
fn is_regular_file(path: &str) -> bool {
    !may_name_the_network(host_system(), path)
        && std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
}

/// Whether `path` may name a place the system reaches over the network on `system`, judged from
/// its text alone, with no call that resolves it (CON-126: looking for the sign-in files contacts
/// no host).
///
/// On Windows that is every path that begins with two separators, each `\\` or `/`: a UNC path
/// `\\server\share\…`, and the device and verbatim forms the standard library knows, `\\.\…`
/// and `\\?\…`, which reach the network redirector as `\\?\UNC\…`, `\\.\UNC\…` or through a
/// device such as `GLOBALROOT\Device\Mup`. So is the object-manager form `\??\…`. The only
/// exceptions are the verbatim forms of a drive path, `\\?\C:\…` and `\??\C:\…`, which the
/// system takes as they are written; a device path on a drive, `\\.\C:\…`, is not one, since the
/// system resolves its `..` and it can then name `\\.\UNC\…`. Elsewhere it is a path that begins
/// with `//`, which POSIX leaves to the system.
///
/// A drive letter mapped to a network share, and a folder mounted from one, cannot be told from
/// the text: such a path is looked at, and the system then asks the share. Finding out would take
/// a call to the system, which this check does not make.
pub(crate) fn may_name_the_network(system: HostSystem, path: &str) -> bool {
    match system {
        HostSystem::Windows => {
            let separator = |c: char| c == '\\' || c == '/';
            let mut chars = path.chars();
            let twice = chars.next().is_some_and(separator) && chars.next().is_some_and(separator);
            if !twice && !path.starts_with(r"\??\") {
                return false;
            }
            let drive = [r"\\?\", r"\??\"]
                .iter()
                .find_map(|prefix| path.strip_prefix(prefix))
                .is_some_and(|rest| {
                    let mut chars = rest.chars();
                    matches!(
                        (chars.next(), chars.next(), chars.next()),
                        (Some(letter), Some(':'), Some('\\')) if letter.is_ascii_alphabetic()
                    )
                });
            !drive
        }
        HostSystem::MacOs | HostSystem::Linux => path.starts_with("//"),
    }
}

fn error(category: Category, code: firecraft_model::ErrorCode) -> Error {
    Error::new(category, code)
}

/// The search inputs of this machine.
fn environment_inputs() -> SearchInputs {
    let system = host_system();
    let home = match system {
        HostSystem::Windows => None,
        HostSystem::MacOs | HostSystem::Linux => std::env::var("HOME").ok(),
    };
    SearchInputs {
        system,
        path: std::env::var("PATH").ok(),
        home,
    }
}

impl Process for NativeProcess {
    fn search_inputs(&self) -> BoxFuture<'_, Result<SearchInputs, Error>> {
        let inputs = match &self.inputs {
            Inputs::Environment => environment_inputs(),
            Inputs::Given(inputs) => inputs.clone(),
        };
        Box::pin(async move { Ok(inputs) })
    }

    fn is_file(&self, location: &ProgramLocation) -> BoxFuture<'_, Result<bool, Error>> {
        // Metadata only: the file is not opened (CON-126). A location of another system's rules
        // is not looked at.
        let found = location.system() == host_system()
            && std::fs::metadata(location.as_str()).is_ok_and(|metadata| metadata.is_file());
        Box::pin(async move { Ok(found) })
    }

    fn inspect(&self, location: &ProgramLocation) -> BoxFuture<'_, Result<LocationFacts, Error>> {
        let facts = if location.system() == host_system() {
            inspect(location)
        } else {
            Err(error(Category::InvalidInput, codes::WRONG_SYSTEM))
        };
        Box::pin(async move { facts })
    }

    fn sign_in_files(&self) -> BoxFuture<'_, Result<SignInFiles, Error>> {
        let (application_default_credentials, credentials_file) = match &self.sign_in_paths {
            SignInPaths::Environment => environment_sign_in_paths(),
            SignInPaths::Given {
                application_default_credentials,
                credentials_file,
            } => (
                application_default_credentials.clone(),
                credentials_file.clone(),
            ),
        };
        let files = SignInFiles {
            application_default_credentials: application_default_credentials
                .as_deref()
                .is_some_and(is_regular_file),
            credentials_file: credentials_file.map(|path| NamedFile {
                exists: is_regular_file(&path),
                path,
            }),
        };
        Box::pin(async move { Ok(files) })
    }

    fn run(&self, run: Run) -> BoxFuture<'_, Result<ProcessOutput, Error>> {
        match prepare(&run) {
            Ok(start) => Box::pin(start_run(
                Arc::clone(&self.starter),
                start,
                run.output_limit,
                run.time_limit,
                Arc::clone(&self.now),
            )),
            Err(refused) => Box::pin(async move { Err(refused) }),
        }
    }
}

/// The error for a failed look at the file system: a missing file is not found.
fn io_error(error: &io::Error) -> Error {
    if error.kind() == io::ErrorKind::NotFound {
        Error::new(Category::NotFound, codes::NOT_FOUND)
    } else {
        Error::new(Category::Internal, codes::UNREADABLE)
    }
}

/// When a file was last modified, in nanoseconds since 1970.
fn modified(metadata: &Metadata) -> Option<i128> {
    let time = metadata.modified().ok()?;
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i128::try_from(after.as_nanos()).ok(),
        Err(before) => i128::try_from(before.duration().as_nanos())
            .ok()
            .map(i128::saturating_neg),
    }
}

#[cfg(windows)]
fn inspect(location: &ProgramLocation) -> Result<LocationFacts, Error> {
    use std::os::windows::fs::MetadataExt as _;
    // The real path first (SEC-126): the system's final path, links and junctions followed, a
    // mapped network drive given as the share it is and a `subst` drive as the drive it stands
    // for. Only a final path on a drive is local; the real path then passes the same rules as a
    // location, and is what is started. Who may write to its folder is not examined on Windows
    // (a deliberate limit of M1); the fingerprint lets a change be seen.
    let resolved = std::fs::canonicalize(location.as_str()).map_err(|e| io_error(&e))?;
    let final_text = resolved
        .to_str()
        .ok_or_else(|| error(Category::InvalidInput, codes::UNREADABLE))?;
    let real_text = windows_real_path(final_text).map_err(|refusal| refusal.to_error())?;
    let real_path =
        ProgramLocation::new(location.system(), real_text).map_err(|refusal| refusal.to_error())?;
    let metadata = std::fs::metadata(real_text).map_err(|e| io_error(&e))?;
    if !metadata.is_file() {
        return Err(error(Category::NotFound, codes::NOT_FOUND));
    }
    Ok(LocationFacts {
        real_path,
        ownership: None,
        fingerprint: Fingerprint {
            owner: None,
            mode: metadata.file_attributes(),
            size: metadata.len(),
            modified: modified(&metadata),
        },
    })
}

#[cfg(unix)]
fn inspect(location: &ProgramLocation) -> Result<LocationFacts, Error> {
    use std::os::unix::fs::MetadataExt as _;
    // The real path first (SEC-126); every entry on it is then read without following a link,
    // and none is one, since the path is already resolved.
    let real = std::fs::canonicalize(location.as_str()).map_err(|e| io_error(&e))?;
    let real_text = real
        .to_str()
        .ok_or_else(|| error(Category::InvalidInput, codes::UNREADABLE))?;
    let real_path =
        ProgramLocation::new(location.system(), real_text).map_err(|refusal| refusal.to_error())?;
    let metadata = std::fs::symlink_metadata(&real).map_err(|e| io_error(&e))?;
    if !metadata.is_file() {
        return Err(error(Category::NotFound, codes::NOT_FOUND));
    }
    let user = unix::current_user().map_err(|e| io_error(&e))?;
    let file = unix::entry(&metadata, user);
    let mut folders = Vec::new();
    for folder in real.ancestors().skip(1) {
        let folder_metadata = std::fs::symlink_metadata(folder).map_err(|e| io_error(&e))?;
        folders.push(unix::entry(&folder_metadata, user));
    }
    Ok(LocationFacts {
        real_path,
        ownership: Some((file, folders)),
        fingerprint: Fingerprint {
            owner: Some(metadata.uid()),
            mode: metadata.mode(),
            size: metadata.len(),
            modified: modified(&metadata),
        },
    })
}

#[cfg(unix)]
mod unix {
    use std::fs::Metadata;
    use std::io;
    use std::os::unix::fs::MetadataExt as _;

    use firecraft_ports::system::process::{EntryFacts, Owner};

    /// The account this process runs as. The standard library has no call for it; a pipe this
    /// process creates belongs to that account, and its metadata says so (Linux sets a pipe's
    /// owner to the creator's file-system user, macOS to the creator's user). Proven on the CI
    /// runners by `the_owner_of_a_new_pipe_is_the_owner_of_a_new_file`.
    pub(crate) fn current_user() -> io::Result<u32> {
        let (reader, _writer) = io::pipe()?;
        let file = std::fs::File::from(std::os::fd::OwnedFd::from(reader));
        Ok(file.metadata()?.uid())
    }

    /// The facts SEC-126 judges, of one entry.
    pub(super) fn entry(metadata: &Metadata, user: u32) -> EntryFacts {
        let owner = match metadata.uid() {
            uid if uid == user => Owner::User,
            0 => Owner::Root,
            _ => Owner::Other,
        };
        EntryFacts {
            owner,
            writable_by_everyone: metadata.mode() & 0o002 != 0,
            writable_by_group: metadata.mode() & 0o020 != 0,
        }
    }
}

/// What is started: the program by its absolute path, with its fixed arguments, in its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Start {
    pub(crate) program: PathBuf,
    pub(crate) args: &'static [&'static str],
    pub(crate) working_directory: PathBuf,
}

/// Checks a run once more, as the port requires, and says what to start: the path the run names,
/// the real path its caller judged, in the folder that holds it. Nothing is started for a run
/// that the rules refuse: the path must pass SEC-117 and SEC-126 under this system's rules, and
/// the arguments must be one of the fixed lists (SEC-011, KC-354).
fn prepare(run: &Run) -> Result<Start, Error> {
    let system = host_system();
    check_run(system, run)?;
    check_location(system, run.location.as_str()).map_err(|refusal| refusal.to_error())?;
    Ok(Start {
        program: PathBuf::from(run.location.as_str()),
        args: run.args,
        working_directory: PathBuf::from(run.location.folder()),
    })
}

/// A started program, as far as the watching thread needs it.
pub(crate) trait Child: Send {
    /// Standard output, once.
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>>;
    /// Standard error, once.
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>>;
    /// `Some(exit code)` once it has exited (the code is `None` when it ended by a signal).
    fn try_wait(&mut self) -> io::Result<Option<Option<i32>>>;
    /// Ends it and every process it started, through the job or group that holds them.
    fn kill(&mut self) -> io::Result<()>;
    /// Waits for it to have exited (on Windows, for its job to hold no process).
    fn wait(&mut self) -> io::Result<Option<i32>>;
}

/// Starts programs. The adapter's own is [`SystemStarter`]; a test gives one that records.
pub(crate) trait Starter: Send + Sync {
    fn start(&self, start: &Start) -> io::Result<Box<dyn Child>>;
}

/// Starts programs with the standard library, wrapped so that the whole tree is ended (SEC-119).
struct SystemStarter;

impl Starter for SystemStarter {
    fn start(&self, start: &Start) -> io::Result<Box<dyn Child>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "SEC-011: the adapter that starts gcloud, one of the two programs FireCraft \
                      runs"
        )]
        let mut command = Command::new(&start.program);
        command
            .args(start.args)
            .current_dir(&start.working_directory)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // The environment is passed on unchanged (SEC-120): nothing is set or removed here.
        let mut wrapped = process_wrap::std::CommandWrap::from(command);
        tree::contain(&mut wrapped);
        Ok(Box::new(SystemChild(wrapped.spawn()?)))
    }
}

/// The program and everything it starts, held together on Windows: a job object.
#[cfg(windows)]
mod tree {
    use process_wrap::std::{CommandWrap, CreationFlags, JobObject, KillOnDrop};

    /// `CREATE_NO_WINDOW`: no console window opens for the interpreter (SEC-126).
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// The interpreter is created suspended, assigned to a job of its own and only then resumed,
    /// so that every process it starts, at any depth, is in the job before it can run (KC-224).
    /// Ending the child terminates the job. The job is set to end its processes when its last
    /// handle closes, and only this process holds one (the handle is not inheritable): when the
    /// run's handle is dropped, or FireCraft exits while a run is in flight, the tree ends too.
    /// The creation flags are given to the wrapper rather than to the command, which would lose
    /// them when the job asks for a suspended start.
    pub(super) fn contain(command: &mut CommandWrap) {
        command
            .wrap(CreationFlags(CREATE_NO_WINDOW))
            .wrap(JobObject)
            .wrap(KillOnDrop);
    }
}

/// The program and everything it starts, held together on macOS and Linux: a process group.
#[cfg(unix)]
mod tree {
    use process_wrap::std::{CommandWrap, ProcessGroup};

    /// A process group of its own, led by the program, so that its descendants are in it unless
    /// they leave it; ending the child sends `SIGKILL` to the group. It also keeps a signal sent
    /// to FireCraft's group, such as an interrupt typed in the terminal that started it, from
    /// reaching `gcloud`. The group is ended only while its leader has not been reaped, so its ID
    /// cannot have been reused: `watch` ends the child only before it has seen it exit, and the
    /// group is not ended when the handle drops.
    pub(super) fn contain(command: &mut CommandWrap) {
        command.wrap(ProcessGroup::leader());
    }
}

/// A started program, with the job or group that holds its tree.
struct SystemChild(Box<dyn process_wrap::std::ChildWrapper>);

/// The process this call started, at the end of the wrappers: whether the program itself has
/// exited is asked of it, because the wrappers on Windows answer only once the whole job is empty.
fn leader(mut node: &mut dyn process_wrap::std::ChildWrapper) -> Option<&mut std::process::Child> {
    // The chain holds three wrappers at most; the bound only keeps a malformed one from looping.
    for _ in 0..8 {
        let any: &dyn std::any::Any = node;
        if any.is::<std::process::Child>() {
            let any: &mut dyn std::any::Any = node;
            return any.downcast_mut::<std::process::Child>();
        }
        node = node.inner_mut();
    }
    None
}

impl Child for SystemChild {
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.0
            .stdout()
            .take()
            .map(|stream| Box::new(stream) as Box<dyn Read + Send>)
    }

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        self.0
            .stderr()
            .take()
            .map(|stream| Box::new(stream) as Box<dyn Read + Send>)
    }

    fn try_wait(&mut self) -> io::Result<Option<Option<i32>>> {
        let leader = leader(self.0.as_mut()).ok_or_else(|| io::Error::other("no process"))?;
        Ok(leader.try_wait()?.map(|status| status.code()))
    }

    fn kill(&mut self) -> io::Result<()> {
        // The job, or the group: everything the program started, with it.
        self.0.start_kill()
    }

    fn wait(&mut self) -> io::Result<Option<i32>> {
        // On Windows this returns once the job holds no process; on macOS and Linux once the
        // program has been reaped.
        Ok(self.0.wait()?.code())
    }
}

/// Which stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stream {
    Out,
    Err,
}

/// What the watching thread hears.
enum Event {
    /// A stream ended within its limit, with everything it said.
    Finished(Stream, SecretBytes),
    /// A stream passed its limit.
    Over,
    /// A stream could not be read.
    ReadFailed,
    /// The run's future was dropped.
    Cancel,
}

/// The bytes a stream said, before they become [`SecretBytes`]: they may hold a token (SEC-121),
/// so the buffer erases its whole allocation whenever it is dropped (SEC-005), on every way out
/// of [`read_stream`]: over the limit, a failed read, a run abandoned at the time limit or by
/// cancellation, and a panic unwinding.
struct OutputBuffer(Vec<u8>);

impl OutputBuffer {
    /// Hands the bytes over without a copy; the empty buffer left behind holds nothing.
    fn into_secret(mut self) -> SecretBytes {
        SecretBytes::new(std::mem::take(&mut self.0))
    }
}

impl Drop for OutputBuffer {
    fn drop(&mut self) {
        firecraft_model::secret::erase(&mut self.0);
        #[cfg(test)]
        tests::note_dropped(&self.0);
    }
}

/// Reads `stream` up to `limit` bytes into a buffer allocated once, so that no copy of what it
/// says is left behind by a buffer that grew (SEC-005). It stops at the first byte past the limit,
/// and when `abandon` is set.
fn read_stream(
    mut stream: Box<dyn Read + Send>,
    which: Stream,
    limit: usize,
    abandon: &AtomicBool,
    events: &Sender<Event>,
) {
    let most = limit.saturating_add(1);
    let mut buffer = OutputBuffer(Vec::with_capacity(most));
    let event = loop {
        if abandon.load(Ordering::SeqCst) {
            // The buffer is dropped here, and erases itself.
            return;
        }
        let filled = buffer.0.len();
        let want = most.saturating_sub(filled).min(CHUNK);
        buffer.0.resize(filled.saturating_add(want), 0);
        let read = buffer
            .0
            .get_mut(filled..)
            .map_or(Ok(0), |space| stream.read(space));
        match read {
            Ok(0) => {
                buffer.0.truncate(filled);
                break Event::Finished(which, buffer.into_secret());
            }
            Ok(count) => {
                buffer.0.truncate(filled.saturating_add(count));
                if buffer.0.len() > limit {
                    break Event::Over;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => buffer.0.truncate(filled),
            Err(_) => break Event::ReadFailed,
        }
    };
    // Unless it was handed over, the buffer is dropped here, before the event is sent, and
    // erases itself.
    let _ = events.send(event);
}

/// Where the result of a run waits for its future.
#[derive(Default)]
struct Slot {
    result: Option<Result<ProcessOutput, Error>>,
    waker: Option<Waker>,
}

fn lock(slot: &Mutex<Slot>) -> std::sync::MutexGuard<'_, Slot> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The future of a run. Dropping it before it completes cancels the run (ARC-037).
struct RunFuture {
    slot: Arc<Mutex<Slot>>,
    cancel: Option<Sender<Event>>,
}

impl std::future::Future for RunFuture {
    type Output = Result<ProcessOutput, Error>;

    fn poll(mut self: std::pin::Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let taken = {
            let mut slot = lock(&self.slot);
            match slot.result.take() {
                Some(result) => Some(result),
                None => {
                    slot.waker = Some(context.waker().clone());
                    None
                }
            }
        };
        match taken {
            Some(result) => {
                self.cancel = None;
                Poll::Ready(result)
            }
            None => Poll::Pending,
        }
    }
}

impl Drop for RunFuture {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(Event::Cancel);
        }
    }
}

/// Starts the watching thread of a run, and gives the future that completes with its result.
fn start_run(
    starter: Arc<dyn Starter>,
    start: Start,
    limit: usize,
    time_limit: Duration,
    now: Now,
) -> RunFuture {
    let slot = Arc::new(Mutex::new(Slot::default()));
    let (sender, events) = mpsc::channel();
    let future = RunFuture {
        slot: Arc::clone(&slot),
        cancel: Some(sender.clone()),
    };
    let finish = Arc::clone(&slot);
    let spawned = std::thread::Builder::new()
        .name(String::from("firecraft-process"))
        .spawn(move || {
            let result = watch(
                starter.as_ref(),
                &start,
                limit,
                time_limit,
                &*now,
                &sender,
                &events,
            );
            let waker = {
                let mut slot = lock(&finish);
                slot.result = Some(result);
                slot.waker.take()
            };
            if let Some(waker) = waker {
                waker.wake();
            }
        });
    if spawned.is_err() {
        lock(&slot).result = Some(Err(error(Category::Internal, codes::START_FAILED)));
    }
    future
}

/// Ends the child and everything it started, through the job or group it holds, waits for it
/// (SEC-119), and tells the readers to stop. Called only before the child has been seen to exit.
fn end(child: &mut dyn Child, abandon: &AtomicBool) {
    abandon.store(true, Ordering::SeqCst);
    // It may have exited already; the wait below is what proves it is gone.
    let _ = child.kill();
    let _ = child.wait();
}

/// Starts the program and watches it until it ends, a limit is passed or the run is cancelled.
fn watch(
    starter: &dyn Starter,
    start: &Start,
    limit: usize,
    time_limit: Duration,
    now: &dyn Fn() -> Instant,
    sender: &Sender<Event>,
    events: &Receiver<Event>,
) -> Result<ProcessOutput, Error> {
    let deadline = now().checked_add(time_limit);
    let mut child = starter.start(start).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            error(Category::NotFound, codes::NOT_FOUND)
        } else {
            error(Category::Internal, codes::START_FAILED)
        }
    })?;
    let abandon = Arc::new(AtomicBool::new(false));
    for (stream, which) in [
        (child.take_stdout(), Stream::Out),
        (child.take_stderr(), Stream::Err),
    ] {
        let Some(stream) = stream else {
            end(child.as_mut(), &abandon);
            return Err(error(Category::Internal, codes::FAILED));
        };
        let (stop, events) = (Arc::clone(&abandon), sender.clone());
        let spawned = std::thread::Builder::new()
            .name(String::from("firecraft-process-read"))
            .spawn(move || read_stream(stream, which, limit, &stop, &events));
        if spawned.is_err() {
            end(child.as_mut(), &abandon);
            return Err(error(Category::Internal, codes::FAILED));
        }
    }
    let mut stdout: Option<SecretBytes> = None;
    let mut stderr: Option<SecretBytes> = None;
    loop {
        let wait = deadline.map_or(POLL, |deadline| {
            deadline.saturating_duration_since(now()).min(POLL)
        });
        match events.recv_timeout(wait) {
            Ok(Event::Finished(Stream::Out, bytes)) => stdout = Some(bytes),
            Ok(Event::Finished(Stream::Err, bytes)) => stderr = Some(bytes),
            Ok(Event::Over) => {
                end(child.as_mut(), &abandon);
                return Err(error(Category::InvalidInput, codes::OUTPUT_LIMIT));
            }
            Ok(Event::ReadFailed) => {
                end(child.as_mut(), &abandon);
                return Err(error(Category::Internal, codes::FAILED));
            }
            Ok(Event::Cancel) | Err(RecvTimeoutError::Disconnected) => {
                end(child.as_mut(), &abandon);
                return Err(error(Category::Cancelled, codes::CANCELLED));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if stdout.is_some() && stderr.is_some() {
            match child.try_wait() {
                Ok(Some(exit_code)) => {
                    if let (Some(stdout), Some(stderr)) = (stdout, stderr) {
                        return Ok(ProcessOutput {
                            exit_code,
                            stdout,
                            stderr,
                        });
                    }
                    return Err(error(Category::Internal, codes::FAILED));
                }
                Ok(None) => {}
                Err(_) => {
                    end(child.as_mut(), &abandon);
                    return Err(error(Category::Internal, codes::FAILED));
                }
            }
        }
        if deadline.is_some_and(|deadline| now() >= deadline) {
            end(child.as_mut(), &abandon);
            return Err(error(Category::Internal, codes::TIME_LIMIT));
        }
    }
}

#[cfg(test)]
mod tests;
