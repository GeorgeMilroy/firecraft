//! Fakes of `LocalTimeFormat`, `Opener`, `Process`, `LocalListener` and `InstanceLock`.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use firecraft_model::{Category, Error, SecretBytes, UtcTime, error_code};
use url::Url;

use super::{Faults, lock};
use crate::maybe_send::BoxFuture;
use crate::system::process::{
    HostSystem, LocationFacts, ProgramLocation, Run, SearchInputs, SignInFiles, check_run, codes,
};
use crate::system::{
    ClockHours, InstanceGuard, InstanceLock, LocalListener, LocalTimeFormat, LoopbackListener,
    LoopbackStream, Opener, Process, ProcessOutput,
};

/// A [`LocalTimeFormat`] whose readings the test sets: the same offset at every instant, and a
/// clock. Clones share the readings, so a test can change them while the code under test holds
/// another handle.
#[derive(Clone, Debug, Default)]
pub struct FakeTimeFormat {
    readings: Arc<Mutex<(Option<i32>, Option<ClockHours>)>>,
}

impl FakeTimeFormat {
    /// A system at `offset_minutes` east of UTC that shows `clock`.
    #[must_use]
    pub fn new(offset_minutes: Option<i32>, clock: Option<ClockHours>) -> Self {
        Self {
            readings: Arc::new(Mutex::new((offset_minutes, clock))),
        }
    }

    /// The system's readings from now on.
    pub fn set(&self, offset_minutes: Option<i32>, clock: Option<ClockHours>) {
        *lock(&self.readings) = (offset_minutes, clock);
    }
}

impl LocalTimeFormat for FakeTimeFormat {
    fn offset_minutes(&self, _at: UtcTime) -> Option<i32> {
        lock(&self.readings).0
    }

    fn clock_hours(&self) -> Option<ClockHours> {
        lock(&self.readings).1
    }
}

/// An [`Opener`] that records what it was asked to open, and refuses schemes other than `http`
/// and `https` as a real opener must (SEC-032).
#[derive(Clone, Debug, Default)]
pub struct FakeOpener {
    opened: Arc<Mutex<Vec<Url>>>,
    faults: Faults,
}

impl FakeOpener {
    /// The operation name of `open_url`, for [`Faults::fail_next`].
    pub const OPEN_URL: &'static str = "open_url";

    /// An opener that has opened nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Every URL opened, in order.
    #[must_use]
    pub fn opened(&self) -> Vec<Url> {
        lock(&self.opened).clone()
    }
}

impl Opener for FakeOpener {
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>> {
        let result = if let Some(error) = self.faults.take(Self::OPEN_URL) {
            Err(error)
        } else if matches!(url.scheme(), "http" | "https") {
            lock(&self.opened).push(url.clone());
            Ok(())
        } else {
            Err(Error::new(
                Category::InvalidInput,
                error_code!("opener.scheme_not_allowed"),
            ))
        };
        Box::pin(async move { result })
    }
}

/// One scripted program run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptedRun {
    exit_code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

struct ProcessState {
    inputs: SearchInputs,
    /// What the searches after the next one are answered.
    later_inputs: Option<SearchInputs>,
    files: Vec<(String, LocationFacts)>,
    script: VecDeque<(&'static [&'static str], Result<ScriptedRun, Error>)>,
    runs: Vec<Run>,
    looked_at: Vec<String>,
    sign_in_files: SignInFiles,
    sign_in_files_asked: usize,
}

impl Default for ProcessState {
    fn default() -> Self {
        Self {
            inputs: SearchInputs {
                system: HostSystem::Linux,
                path: None,
                home: None,
            },
            later_inputs: None,
            files: Vec::new(),
            script: VecDeque::new(),
            runs: Vec::new(),
            looked_at: Vec::new(),
            sign_in_files: SignInFiles::default(),
            sign_in_files_asked: 0,
        }
    }
}

/// A [`Process`] over a made-up file system: it answers the search from the inputs and files it
/// was given, returns scripted output, and records every location it was asked about and every
/// run. A file put at a location whose facts name another real path stands for a link: it can be
/// started by either path, and [`FakeProcess::runs`] shows which one was. Like a real adapter it refuses a run that [`check_run`] refuses, and a stream above the
/// run's limit is an error, not output.
#[derive(Clone, Default)]
pub struct FakeProcess {
    state: Arc<Mutex<ProcessState>>,
    faults: Faults,
}

impl FakeProcess {
    /// The operation name of `run`, for [`Faults::fail_next`].
    pub const RUN: &'static str = "run";
    /// The operation name of `inspect`, for [`Faults::fail_next`].
    pub const INSPECT: &'static str = "inspect";

    /// A Linux system with no `PATH`, no file and nothing scripted.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Sets what [`Process::search_inputs`] answers.
    pub fn set_inputs(&self, inputs: SearchInputs) {
        lock(&self.state).inputs = inputs;
    }

    /// Sets what [`Process::search_inputs`] answers once it has been asked one more time, as when
    /// the `PATH` changes between two searches.
    pub fn change_inputs_after_the_next_search(&self, inputs: SearchInputs) {
        lock(&self.state).later_inputs = Some(inputs);
    }

    /// Puts a file at `location` with these facts, or changes the facts of the one there.
    pub fn put_file(&self, location: &str, facts: LocationFacts) {
        let mut state = lock(&self.state);
        state.files.retain(|(path, _)| path != location);
        state.files.push((location.to_owned(), facts));
    }

    /// Removes the file at `location`.
    pub fn remove_file(&self, location: &str) {
        lock(&self.state).files.retain(|(path, _)| path != location);
    }

    /// Queues the result of the next run with `args`.
    pub fn script(
        &self,
        args: &'static [&'static str],
        exit_code: Option<i32>,
        stdout: &[u8],
        stderr: &[u8],
    ) {
        lock(&self.state).script.push_back((
            args,
            Ok(ScriptedRun {
                exit_code,
                stdout: stdout.to_vec(),
                stderr: stderr.to_vec(),
            }),
        ));
    }

    /// Queues an error as the result of the next run with `args`, as the adapter gives one when
    /// a limit is reached or the run is cancelled.
    pub fn script_error(&self, args: &'static [&'static str], error: Error) {
        lock(&self.state).script.push_back((args, Err(error)));
    }

    /// Every run that reached the program, in order.
    #[must_use]
    pub fn runs(&self) -> Vec<Run> {
        lock(&self.state).runs.clone()
    }

    /// Every location the file system was asked about, in order.
    #[must_use]
    pub fn looked_at(&self) -> Vec<String> {
        lock(&self.state).looked_at.clone()
    }

    /// Sets what [`Process::sign_in_files`] answers.
    pub fn set_sign_in_files(&self, files: SignInFiles) {
        lock(&self.state).sign_in_files = files;
    }

    /// How many times [`Process::sign_in_files`] was asked.
    #[must_use]
    pub fn sign_in_files_asked(&self) -> usize {
        lock(&self.state).sign_in_files_asked
    }
}

impl std::fmt::Debug for FakeProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeProcess").finish_non_exhaustive()
    }
}

impl Process for FakeProcess {
    fn search_inputs(&self) -> BoxFuture<'_, Result<SearchInputs, Error>> {
        let mut state = lock(&self.state);
        let inputs = state.inputs.clone();
        if let Some(later) = state.later_inputs.take() {
            state.inputs = later;
        }
        drop(state);
        Box::pin(async move { Ok(inputs) })
    }

    fn is_file(&self, location: &ProgramLocation) -> BoxFuture<'_, Result<bool, Error>> {
        let mut state = lock(&self.state);
        state.looked_at.push(location.as_str().to_owned());
        let found = state
            .files
            .iter()
            .any(|(path, _)| path == location.as_str());
        Box::pin(async move { Ok(found) })
    }

    fn inspect(&self, location: &ProgramLocation) -> BoxFuture<'_, Result<LocationFacts, Error>> {
        let result = match self.faults.take(Self::INSPECT) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                state.looked_at.push(location.as_str().to_owned());
                state
                    .files
                    .iter()
                    .find(|(path, _)| path == location.as_str())
                    .map(|(_, facts)| facts.clone())
                    .ok_or_else(|| Error::new(Category::NotFound, codes::NOT_FOUND))
            }
        };
        Box::pin(async move { result })
    }

    fn sign_in_files(&self) -> BoxFuture<'_, Result<SignInFiles, Error>> {
        let mut state = lock(&self.state);
        state.sign_in_files_asked = state.sign_in_files_asked.saturating_add(1);
        let files = state.sign_in_files.clone();
        Box::pin(async move { Ok(files) })
    }

    fn run(&self, run: Run) -> BoxFuture<'_, Result<ProcessOutput, Error>> {
        let result = match self.faults.take(Self::RUN) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                let system = state.inputs.system;
                check_run(system, &run).and_then(|()| {
                    // A file is reached by its location or by the real path it resolves to, as a
                    // link is followed.
                    if !state.files.iter().any(|(path, facts)| {
                        path == run.location.as_str()
                            || facts.real_path.as_str() == run.location.as_str()
                    }) {
                        return Err(Error::new(Category::NotFound, codes::NOT_FOUND));
                    }
                    let position = state.script.iter().position(|(args, _)| *args == run.args);
                    let limit = run.output_limit;
                    state.runs.push(run);
                    let scripted = position
                        .and_then(|index| state.script.remove(index))
                        .map(|(_, scripted)| scripted)
                        .ok_or_else(|| {
                            Error::new(Category::Internal, error_code!("fake.process.unscripted"))
                        })??;
                    if scripted.stdout.len() > limit || scripted.stderr.len() > limit {
                        return Err(Error::new(Category::InvalidInput, codes::OUTPUT_LIMIT));
                    }
                    Ok(ProcessOutput {
                        exit_code: scripted.exit_code,
                        stdout: SecretBytes::new(scripted.stdout),
                        stderr: SecretBytes::new(scripted.stderr),
                    })
                })
            }
        };
        Box::pin(async move { result })
    }
}

/// The test's side of a fake loopback connection: what the peer sends, and what the app wrote.
#[derive(Clone, Debug, Default)]
pub struct FakeConnection {
    inbound: Arc<Mutex<VecDeque<Vec<u8>>>>,
    written: Arc<Mutex<Vec<u8>>>,
}

impl FakeConnection {
    /// A connection whose peer sends `chunks` and then closes its side.
    #[must_use]
    pub fn with_inbound(chunks: Vec<Vec<u8>>) -> Self {
        Self {
            inbound: Arc::new(Mutex::new(chunks.into())),
            written: Arc::default(),
        }
    }

    /// Everything the app wrote to the connection.
    #[must_use]
    pub fn written(&self) -> Vec<u8> {
        lock(&self.written).clone()
    }
}

impl LoopbackStream for FakeConnection {
    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let mut inbound = lock(&self.inbound);
        let chunk = match inbound.pop_front() {
            Some(mut chunk) if chunk.len() > max => {
                let rest = chunk.split_off(max);
                inbound.push_front(rest);
                Some(chunk)
            }
            other => other,
        };
        drop(inbound);
        Box::pin(async move { Ok(chunk) })
    }

    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>> {
        lock(&self.written).extend_from_slice(&bytes);
        Box::pin(async move { Ok(()) })
    }
}

/// A [`LocalListener`] whose connections are the ones the test queued with
/// [`FakeLocalListener::connect`]. `accept` with nothing queued fails at once rather than
/// waiting, so that a test cannot hang.
#[derive(Clone, Debug, Default)]
pub struct FakeLocalListener {
    pending: Arc<Mutex<VecDeque<FakeConnection>>>,
    faults: Faults,
}

impl FakeLocalListener {
    /// The operation name of `bind`, for [`Faults::fail_next`].
    pub const BIND: &'static str = "bind";
    /// The port every fake listener reports.
    pub const PORT: u16 = 49_152;

    /// A listener with no connections queued.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Queues a connection for the next `accept`.
    pub fn connect(&self, connection: FakeConnection) {
        lock(&self.pending).push_back(connection);
    }
}

impl LocalListener for FakeLocalListener {
    fn bind(&self) -> BoxFuture<'_, Result<Box<dyn LoopbackListener>, Error>> {
        let result = match self.faults.take(Self::BIND) {
            Some(error) => Err(error),
            None => Ok(Box::new(FakeBound {
                pending: Arc::clone(&self.pending),
            }) as Box<dyn LoopbackListener>),
        };
        Box::pin(async move { result })
    }
}

struct FakeBound {
    pending: Arc<Mutex<VecDeque<FakeConnection>>>,
}

impl LoopbackListener for FakeBound {
    fn port(&self) -> u16 {
        FakeLocalListener::PORT
    }

    fn accept(&mut self) -> BoxFuture<'_, Result<Box<dyn LoopbackStream>, Error>> {
        let result = lock(&self.pending)
            .pop_front()
            .map(|connection| Box::new(connection) as Box<dyn LoopbackStream>)
            .ok_or_else(|| {
                Error::new(
                    Category::Internal,
                    error_code!("fake.listener.no_connection"),
                )
            });
        Box::pin(async move { result })
    }
}

/// Whether a holder of a [`FakeInstanceLock`] lost it, and who waits to learn it.
#[derive(Debug, Default)]
struct Loss {
    lost: bool,
    waiting: Vec<Waker>,
}

type Holder = Arc<Mutex<Loss>>;

/// An [`InstanceLock`] shared by its clones: each clone is one "instance", and only one holds the
/// lock at a time. [`FakeInstanceLock::take_over`] takes it from its holder, as a browser tab
/// takes the store over (ARC-045): that holder's [`InstanceGuard::lost`] then completes.
#[derive(Clone, Debug, Default)]
pub struct FakeInstanceLock {
    holder: Arc<Mutex<Option<Holder>>>,
    faults: Faults,
}

impl FakeInstanceLock {
    /// The operation name of `try_acquire`, for [`Faults::fail_next`].
    pub const TRY_ACQUIRE: &'static str = "try_acquire";

    /// A lock nobody holds.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Whether some instance holds the lock.
    #[must_use]
    pub fn is_held(&self) -> bool {
        lock(&self.holder).is_some()
    }

    /// The lock, taken from the instance that holds it, if one does: that instance's guard is
    /// told it lost the lock, and its dropping no longer releases it.
    #[must_use]
    pub fn take_over(&self) -> Box<dyn InstanceGuard> {
        let mut holder = lock(&self.holder);
        if let Some(previous) = holder.take() {
            let waiting = {
                let mut loss = lock(&previous);
                loss.lost = true;
                std::mem::take(&mut loss.waiting)
            };
            for waker in waiting {
                waker.wake();
            }
        }
        Box::new(self.guard(&mut holder))
    }

    fn guard(&self, holder: &mut Option<Holder>) -> FakeGuard {
        let loss = Holder::default();
        *holder = Some(Arc::clone(&loss));
        FakeGuard {
            holder: Arc::clone(&self.holder),
            loss,
        }
    }
}

impl InstanceLock for FakeInstanceLock {
    fn try_acquire(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        let result = match self.faults.take(Self::TRY_ACQUIRE) {
            Some(error) => Err(error),
            None => {
                let mut holder = lock(&self.holder);
                if holder.is_some() {
                    Ok(None)
                } else {
                    Ok(Some(
                        Box::new(self.guard(&mut holder)) as Box<dyn InstanceGuard>
                    ))
                }
            }
        };
        Box::pin(async move { result })
    }
}

struct FakeGuard {
    holder: Arc<Mutex<Option<Holder>>>,
    loss: Holder,
}

impl InstanceGuard for FakeGuard {
    fn lost(&self) -> BoxFuture<'static, ()> {
        Box::pin(Lost(Arc::clone(&self.loss)))
    }

    fn is_lost(&self) -> bool {
        lock(&self.loss).lost
    }
}

impl Drop for FakeGuard {
    fn drop(&mut self) {
        let mut holder = lock(&self.holder);
        // A guard whose lock was taken over has nothing left to release.
        if holder
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &self.loss))
        {
            *holder = None;
        }
    }
}

/// The future of [`FakeGuard::lost`].
struct Lost(Holder);

impl Future for Lost {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let mut loss = lock(&self.0);
        if loss.lost {
            return Poll::Ready(());
        }
        let waker = context.waker();
        if !loss.waiting.iter().any(|known| known.will_wake(waker)) {
            loss.waiting.push(waker.clone());
        }
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::{FakeConnection, FakeInstanceLock, FakeLocalListener, FakeOpener, FakeProcess};
    use crate::fakes::block_on;
    use std::time::Duration;

    use crate::system::process::{
        Fingerprint, HostSystem, LocationFacts, PRINT_TOKEN_ARGS, ProgramLocation, Run,
        VERSION_ARGS, codes,
    };
    use crate::system::{InstanceLock, LocalListener, Opener, Process};
    use firecraft_testkit::covers;
    use url::Url;

    fn facts(location: &ProgramLocation) -> LocationFacts {
        LocationFacts {
            real_path: location.clone(),
            ownership: None,
            fingerprint: Fingerprint {
                owner: None,
                mode: 0,
                size: 1,
                modified: None,
            },
        }
    }

    #[test]
    fn opener_records_web_links_and_refuses_other_schemes() {
        covers!("ARC-020", "SEC-032");
        let opener = FakeOpener::new();
        let web = Url::parse("https://console.firebase.google.com/").unwrap();
        block_on(opener.open_url(&web)).unwrap().unwrap();
        let file = Url::parse("file:///etc/passwd").unwrap();
        assert!(block_on(opener.open_url(&file)).unwrap().is_err());
        assert_eq!(opener.opened(), [web]);
    }

    #[test]
    fn process_plays_scripted_runs_and_refuses_what_a_real_adapter_refuses() {
        covers!("ARC-020", "SEC-011", "SEC-061");
        let process = FakeProcess::new();
        let location = ProgramLocation::new(HostSystem::Linux, "/usr/bin/gcloud").unwrap();
        let run = |args: &'static [&'static str]| Run {
            location: location.clone(),
            args,
            output_limit: 16,
            time_limit: Duration::from_secs(30),
        };
        // No file at the location: nothing is run.
        let error = block_on(process.run(run(PRINT_TOKEN_ARGS)))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code(), codes::NOT_FOUND);
        process.put_file(location.as_str(), facts(&location));
        assert!(block_on(process.is_file(&location)).unwrap().unwrap());
        process.script(PRINT_TOKEN_ARGS, Some(0), b"ya29.token\n", b"");
        let output = block_on(process.run(run(PRINT_TOKEN_ARGS)))
            .unwrap()
            .unwrap();
        assert_eq!(output.exit_code, Some(0));
        assert_eq!(output.stdout.expose(), b"ya29.token\n");
        assert!(!format!("{output:?}").contains("ya29"));
        // Arguments that are not a fixed list never reach the program.
        let error = block_on(process.run(run(&["auth", "login"])))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code(), codes::ARGUMENTS_REFUSED);
        // A stream above the limit is an error, not output.
        process.script(VERSION_ARGS, Some(0), &[b'a'; 17], b"");
        let error = block_on(process.run(run(VERSION_ARGS)))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code(), codes::OUTPUT_LIMIT);
        assert_eq!(process.runs().len(), 2);
        assert_eq!(process.looked_at(), ["/usr/bin/gcloud"]);
    }

    #[test]
    fn listener_hands_out_queued_connections() {
        covers!("ARC-020");
        let listener = FakeLocalListener::new();
        let connection = FakeConnection::with_inbound(vec![b"GET /?code=x HTTP/1.1\r\n".to_vec()]);
        listener.connect(connection.clone());
        let mut bound = block_on(listener.bind()).unwrap().unwrap();
        assert_eq!(bound.port(), FakeLocalListener::PORT);
        let mut stream = block_on(bound.accept()).unwrap().unwrap();
        assert_eq!(
            block_on(stream.read(4)).unwrap().unwrap(),
            Some(b"GET ".to_vec())
        );
        assert!(block_on(stream.read(100)).unwrap().unwrap().is_some());
        assert_eq!(block_on(stream.read(100)).unwrap().unwrap(), None);
        block_on(stream.write(b"HTTP/1.1 200 OK\r\n".to_vec()))
            .unwrap()
            .unwrap();
        assert_eq!(connection.written(), b"HTTP/1.1 200 OK\r\n");
        assert!(block_on(bound.accept()).unwrap().is_err());
    }

    #[test]
    fn instance_lock_admits_one_holder() {
        covers!("ARC-020");
        let first = FakeInstanceLock::new();
        let second = first.clone();
        let guard = block_on(first.try_acquire()).unwrap().unwrap();
        assert!(guard.is_some());
        assert!(block_on(second.try_acquire()).unwrap().unwrap().is_none());
        drop(guard);
        assert!(!first.is_held());
        assert!(block_on(second.try_acquire()).unwrap().unwrap().is_some());
    }

    #[test]
    fn a_guard_learns_that_its_lock_was_taken_over_and_not_before() {
        covers!("ARC-020", "ARC-045");
        let first = FakeInstanceLock::new();
        let held = block_on(first.try_acquire()).unwrap().unwrap().unwrap();
        let mut waiting = held.lost();
        // Nothing has happened: the future waits.
        assert!(block_on(&mut waiting).is_none());
        assert!(!held.is_lost());
        let taker = first.clone().take_over();
        assert!(held.is_lost() && !taker.is_lost());
        assert!(block_on(&mut waiting).is_some());
        // Asked again after the loss, it completes at once; the taker has lost nothing.
        assert!(block_on(held.lost()).is_some());
        assert!(block_on(taker.lost()).is_none());
        // The guard that lost the lock does not release the taker's when dropped.
        drop(held);
        assert!(first.is_held());
        drop(taker);
        assert!(!first.is_held());
    }
}
