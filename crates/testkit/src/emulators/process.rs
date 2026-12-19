//! The processes the harness starts, and how it stops every one of them and nothing else.
//!
//! The Firebase CLI is a Node.js program that starts further processes: the Firestore, Realtime
//! Database and Storage rules emulators are Java programs, which it spawns with Node's
//! `detached: true` (firebase-tools `lib/emulator/downloadableEmulators.js`). On macOS and Linux
//! that puts each Java process in a session and process group of its own, so signalling the CLI's
//! group does not reach them; on Windows the npm shim adds a `cmd.exe` in front of Node. The
//! standard library can only kill the one process it spawned, and the workspace forbids `unsafe`.
//!
//! The rule on every platform: a process is stopped only through an identity that the operating
//! system maintains for the harness, never because a row of the process table looks like one of
//! its own.
//!
//! - **Windows: a job object.** The CLI is created suspended, assigned to a job of its own and
//!   only then resumed (`process-wrap`), so every process it starts afterwards, at any depth, is
//!   in the job: Node's `detached: true` does not break away from a job. Stopping terminates the
//!   job, and the tree is gone when the job's own count of active processes is zero. The job is
//!   created with kill-on-close, so when the harness's handle closes (on drop, on a panic, or
//!   because the test process itself was killed) Windows ends the whole tree. The process table
//!   is never read and no process is ever chosen by its ID: Windows does not re-parent orphans,
//!   so a parent ID can name a dead process whose ID was reused, and no rule over parent IDs can
//!   be trusted to choose what to kill. Windows has no `SIGINT` to send without `unsafe` code, so
//!   the emulators are not stopped cleanly; their data is thrown away anyway.
//! - **macOS and Linux: the recorded tree.** Orphans are re-parented there, so a parent ID always
//!   names a live process, and the tree descended from the CLI can be read from the process
//!   table. A process's identity is its ID together with its start time, read without any local
//!   time: on Linux the start time in clock ticks since boot from `/proc/<pid>/stat`, on macOS
//!   `ps` with `TZ=UTC` and `LC_ALL=C`, run with a timeout. A child joins the tree only if it
//!   started no earlier than its parent. The tree is recorded every time the harness looks at
//!   the CLI, just before it asks whether the CLI has exited, as long as the CLI is unreaped:
//!   once the CLI has exited its children belong to another parent and can no longer be traced
//!   to it, so what was recorded before is what a stop works from, also when the CLI crashed or
//!   was killed before the suite was ready. A process the CLI starts and loses again within one
//!   look (a quarter of a second while the suite starts) is not seen. Stopping sends `SIGINT` to
//!   the CLI's process group, which the CLI handles by stopping each emulator cleanly; after a
//!   grace period the group, and every recorded process whose identity is confirmed, get
//!   `SIGKILL`. The group is signalled, and the CLI killed through its handle, only while the CLI
//!   has not been reaped, so neither ID can have been reused. A recorded process whose identity
//!   cannot be confirmed is reported as an error, never killed and never counted as gone; the
//!   others are still killed. When the process table cannot be read at all, the CLI and its group
//!   are still killed through the handle before the error is returned. What to kill is decided by
//!   [`observe`] and [`judge`], plain functions over a reading of the table, so that the decision
//!   is tested on every platform; the platform code only reads the table and sends the signals.

use std::fmt;
use std::process::Command;
use std::time::{Duration, Instant};

use super::HarnessError;

/// How long the processes may take to disappear after they were killed.
pub const KILL_TIMEOUT: Duration = Duration::from_secs(15);

/// How often the harness looks at the processes while it stops them.
const POLL: Duration = Duration::from_millis(100);

/// One process of the tree, as the process table shows it (macOS and Linux).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessRecord {
    pid: u32,
    parent: u32,
    /// When the process started, as a number that grows with time and does not depend on the
    /// time zone or the wall clock: clock ticks since boot on Linux, and on macOS the UTC start
    /// time written as the digits `YYYYMMDDhhmmss`. Zero means unknown, and such a process never
    /// joins a tree. With the process ID it identifies the process: a later process with the
    /// same ID has a different start time.
    started: u64,
    name: String,
    /// A process that has exited and waits to be reaped by its parent.
    zombie: bool,
}

impl fmt::Display for ProcessRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (pid {})", self.name, self.pid)
    }
}

/// A reading of the process table: the rows, and the IDs of the processes whose row could not
/// be read although they exist.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    rows: Vec<ProcessRecord>,
    unreadable: Vec<u32>,
}

/// `root` and every process descended from it, as `table` shows them. A process joins the tree
/// only when its parent is in the tree, its start time is known and it started no earlier than
/// its parent: an older process that names a tree member as its parent names an earlier process
/// that had the same ID (on Windows, where orphans keep the ID of their dead parent, this is how
/// unrelated system processes once entered the tree).
#[cfg_attr(
    all(not(unix), not(test)),
    expect(
        dead_code,
        reason = "Windows stops the tree through a job object; the walk is unit-tested on every \
                  platform"
    )
)]
pub fn descendants(table: &Table, root: u32) -> Vec<ProcessRecord> {
    let Some(root) = table
        .rows
        .iter()
        .find(|row| row.pid == root && row.started != 0)
    else {
        return Vec::new();
    };
    let mut found = vec![root.clone()];
    let mut frontier = vec![root.clone()];
    while let Some(parent) = frontier.pop() {
        for row in &table.rows {
            let is_child = row.parent == parent.pid
                && row.pid != parent.pid
                && row.started != 0
                && row.started >= parent.started;
            if is_child && !found.iter().any(|known| known.pid == row.pid) {
                found.push(row.clone());
                frontier.push(row.clone());
            }
        }
    }
    found
}

/// Adds to `known` the processes of `more` it does not hold yet.
#[cfg_attr(
    all(not(unix), not(test)),
    expect(dead_code, reason = "as `descendants`")
)]
fn merge(known: &mut Vec<ProcessRecord>, more: Vec<ProcessRecord>) {
    for process in more {
        if !known
            .iter()
            .any(|p| p.pid == process.pid && p.started == process.started)
        {
            known.push(process);
        }
    }
}

/// Records in `known` the processes that `table` shows descended from `root`, while the root is
/// unreaped. Once it is reaped its ID may belong to another process, and its children have been
/// given to another parent, so nothing more can be traced to it; what was recorded stays.
#[cfg_attr(
    all(not(unix), not(test)),
    expect(dead_code, reason = "as `descendants`")
)]
pub fn observe(known: &mut Vec<ProcessRecord>, table: &Table, root: u32, root_reaped: bool) {
    if !root_reaped {
        merge(known, descendants(table, root));
    }
}

/// What a stop does with a fresh reading of the table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    /// The recorded processes that still run: a row with the same ID and the same start time that
    /// is not a zombie. These are killed by ID. A process with a different start time under the
    /// same ID is another process, and the recorded one is gone.
    pub kill: Vec<ProcessRecord>,
    /// The recorded processes whose row exists but could not be read: whether they still run
    /// cannot be confirmed, so they are neither killed nor counted as gone, but reported.
    pub unconfirmed: Vec<ProcessRecord>,
}

impl Verdict {
    /// Nothing recorded is left, or could be.
    #[cfg_attr(
        all(not(unix), not(test)),
        expect(dead_code, reason = "as `descendants`")
    )]
    pub const fn is_clear(&self) -> bool {
        self.kill.is_empty() && self.unconfirmed.is_empty()
    }
}

/// Which of the `known` processes a stop kills and which it reports, by `table`.
#[cfg_attr(
    all(not(unix), not(test)),
    expect(dead_code, reason = "as `descendants`")
)]
pub fn judge(known: &[ProcessRecord], table: &Table) -> Verdict {
    let mut verdict = Verdict::default();
    for process in known {
        if table.unreadable.contains(&process.pid) {
            verdict.unconfirmed.push(process.clone());
        } else if table
            .rows
            .iter()
            .any(|row| row.pid == process.pid && row.started == process.started && !row.zombie)
        {
            verdict.kill.push(process.clone());
        }
    }
    verdict
}

/// The error for recorded processes whose identity could not be confirmed.
#[cfg_attr(not(unix), expect(dead_code, reason = "as `descendants`"))]
fn unconfirmed(processes: &[ProcessRecord]) -> HarnessError {
    HarnessError::ProcessTable(format!(
        "the harness could not confirm whether these processes it started are still running, so \
         it neither killed them nor counts them as stopped: {}",
        processes
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

#[cfg(unix)]
pub use unix::Tree;
#[cfg(windows)]
pub use windows::Tree;

/// Starts `command` as the root of a tree that [`Tree::stop`] stops completely.
///
/// # Errors
///
/// When the process cannot be started, or (Windows) put in its job.
pub fn spawn(command: Command) -> Result<Tree, HarnessError> {
    Tree::spawn(command)
}

/// Waits until `done` holds or `timeout` has passed, looking every [`POLL`].
#[cfg_attr(
    all(unix, not(test)),
    expect(dead_code, reason = "the macOS and Linux stop has its own loop")
)]
fn wait_for(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    loop {
        if done() {
            return true;
        }
        if started.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(windows)]
mod windows {
    use std::any::Any;
    use std::process::{Child, Command};
    use std::time::Duration;

    use process_wrap::std::{
        ChildWrapper, CommandWrap, JobObject, JobObjectChild, JobObjectHandle, KillOnDrop,
    };

    use super::{HarnessError, KILL_TIMEOUT, wait_for};

    /// The CLI and everything it starts, held in one job object.
    #[derive(Debug)]
    pub struct Tree {
        /// The CLI, wrapped so that dropping it terminates the job and waits for it.
        child: Box<dyn ChildWrapper>,
        /// A second handle to the job, to terminate it without consuming `child`.
        job: JobObjectHandle,
        id: u32,
    }

    impl Tree {
        pub(super) fn spawn(command: Command) -> Result<Self, HarnessError> {
            let mut wrapped = CommandWrap::from(command);
            // `JobObject` creates the process suspended, assigns it to a new job and resumes it
            // only then; `KillOnDrop` sets kill-on-close on that job and terminates it on drop.
            wrapped.wrap(JobObject).wrap(KillOnDrop);
            let child = wrapped.spawn().map_err(|error| {
                HarnessError::io("cannot start the process in a job object", error)
            })?;
            let Some(job) = job_of(child.as_ref()) else {
                // Dropping `child` terminates whatever job it has.
                return Err(HarnessError::Setup(String::from(
                    "the process was started but its job object cannot be found",
                )));
            };
            let id = child.id();
            Ok(Self { child, job, id })
        }

        /// How the root process ended, or `None` while it runs. Processes it started may still
        /// run.
        pub fn root_exit(&mut self) -> Option<String> {
            native(self.child.as_mut())
                .and_then(|child| child.try_wait().ok().flatten())
                .map(|status| status.to_string())
        }

        /// Nothing to record: the job holds the tree. (The same interface as the macOS and Linux
        /// tree, which reads the table here.)
        pub const fn record(&mut self) -> Result<(), HarnessError> {
            Ok(())
        }

        /// Whether every process of the job has exited, by the job's own count.
        pub fn is_empty(&mut self) -> bool {
            matches!(self.child.try_wait(), Ok(Some(_)))
        }

        /// Terminates the job and waits until it holds no process.
        ///
        /// # Errors
        ///
        /// [`HarnessError::StopFailed`] when the job still holds a process after
        /// [`KILL_TIMEOUT`].
        pub fn stop(&mut self, _grace: Duration) -> Result<(), HarnessError> {
            // The job may be empty already; terminating an empty job is harmless.
            let terminated = self.job.terminate(1);
            if wait_for(KILL_TIMEOUT, || self.is_empty()) {
                return Ok(());
            }
            Err(HarnessError::StopFailed {
                survivors: vec![format!(
                    "the processes of the job of process {} ({})",
                    self.id,
                    match terminated {
                        Ok(()) => String::from("terminated, but not ended"),
                        Err(error) => format!("terminating it failed: {error}"),
                    }
                )],
            })
        }
    }

    /// The job handle of the `JobObjectChild` in the wrapper chain.
    fn job_of(mut node: &dyn ChildWrapper) -> Option<JobObjectHandle> {
        for _ in 0..8 {
            let any: &dyn Any = node;
            if let Some(job) = any.downcast_ref::<JobObjectChild>() {
                return Some(job.job_handle().clone());
            }
            node = node.inner();
        }
        None
    }

    /// The root `Child` at the end of the wrapper chain, to ask whether the root itself has
    /// exited: the wrappers' own `try_wait` answers only once the whole job is empty.
    fn native(node: &mut dyn ChildWrapper) -> Option<&mut Child> {
        native_at(node, 8)
    }

    fn native_at(node: &mut dyn ChildWrapper, depth: u8) -> Option<&mut Child> {
        let is_native = {
            let any: &dyn Any = node;
            any.is::<Child>()
        };
        if is_native {
            let any: &mut dyn Any = node;
            return any.downcast_mut::<Child>();
        }
        let depth = depth.checked_sub(1)?;
        native_at(node.inner_mut(), depth)
    }
}

#[cfg(unix)]
mod unix {
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use super::{
        HarnessError, KILL_TIMEOUT, POLL, ProcessRecord, Table, judge, observe, platform,
        unconfirmed,
    };

    /// The CLI, the process group it leads, and every process recorded as descended from it.
    #[derive(Debug)]
    pub struct Tree {
        child: Child,
        /// How the CLI ended, once it has been reaped: from then on its ID, and its process
        /// group's, may belong to others.
        exit: Option<String>,
        known: Vec<ProcessRecord>,
        /// `stop` has run.
        stopped: bool,
    }

    impl Drop for Tree {
        /// Stops a tree that was not stopped, as the job object does on Windows; there is no
        /// one to report an error to.
        fn drop(&mut self) {
            if !self.stopped {
                let _ = self.stop(Duration::ZERO);
            }
        }
    }

    impl Tree {
        pub(super) fn spawn(mut command: Command) -> Result<Self, HarnessError> {
            use std::os::unix::process::CommandExt as _;
            // A process group of its own, whose ID is the CLI's process ID. The CLI then no
            // longer gets the terminal's Ctrl-C: an interrupted `cargo test` leaves the suite
            // running until something kills it (see the module `emulators`).
            command.process_group(0);
            let child = command
                .spawn()
                .map_err(|error| HarnessError::io("cannot start the process", error))?;
            Ok(Self {
                child,
                exit: None,
                known: Vec::new(),
                stopped: false,
            })
        }

        const fn reaped(&self) -> bool {
            self.exit.is_some()
        }

        /// Reads the table, records the tree from it while the CLI is unreaped, and only then
        /// asks whether the CLI has exited, which reaps it. In this order a child of the CLI is
        /// recorded while it can still be traced to the CLI, even when the CLI dies before it is
        /// ready.
        fn look(&mut self) -> Result<Table, HarnessError> {
            let table = super::table();
            let (root, reaped) = (self.child.id(), self.reaped());
            if let Ok(table) = &table {
                observe(&mut self.known, table, root, reaped);
            }
            if !self.reaped()
                && let Ok(Some(status)) = self.child.try_wait()
            {
                self.exit = Some(status.to_string());
            }
            table
        }

        /// How the root process ended, or `None` while it runs. Records the tree first (see
        /// `look`); a table that cannot be read here is reported by `stop`, which reads it again.
        pub fn root_exit(&mut self) -> Option<String> {
            let _ = self.look();
            self.exit.clone()
        }

        /// Records the processes now descended from the root.
        ///
        /// # Errors
        ///
        /// When the process table cannot be read.
        pub fn record(&mut self) -> Result<(), HarnessError> {
            self.look().map(|_| ())
        }

        /// Whether no recorded process runs any more and the root has exited.
        #[cfg_attr(
            not(test),
            expect(dead_code, reason = "the tests' view; `stop` reads the table itself")
        )]
        pub fn is_empty(&mut self) -> bool {
            self.root_exit().is_some()
                && super::table().is_ok_and(|table| judge(&self.known, &table).is_clear())
        }

        /// Signals the root's process group, while the root is unreaped.
        fn signal_group(&self, signal: &str) {
            if !self.reaped() {
                platform::signal_group(signal, self.child.id());
            }
        }

        /// Kills the root and its group through the root's handle, while that is safe, and
        /// reaps it.
        fn kill_root(&mut self) {
            if !self.reaped() {
                self.signal_group("KILL");
                let _ = self.child.kill();
            }
            let status = self.child.wait();
            if !self.reaped() {
                self.exit = Some(
                    status.map_or_else(|error| error.to_string(), |status| status.to_string()),
                );
            }
        }

        /// Reads the table, recording the tree; when that fails, kills the root first, so that
        /// an unreadable table never leaves the whole tree running.
        fn look_or_kill(&mut self) -> Result<Table, HarnessError> {
            let table = self.look();
            if table.is_err() {
                self.kill_root();
            }
            table
        }

        /// Stops every process of the tree; see the module's documentation.
        ///
        /// # Errors
        ///
        /// When the process table cannot be read, when a recorded process cannot be confirmed
        /// as running or gone, or when one survives [`KILL_TIMEOUT`].
        pub fn stop(&mut self, grace: Duration) -> Result<(), HarnessError> {
            self.stopped = true;
            // Record the tree again: a process started since the last look is known from this
            // one, and one whose parent has exited from an earlier one.
            self.look_or_kill()?;
            if !self.reaped() {
                self.signal_group("INT");
                let started = Instant::now();
                while started.elapsed() < grace {
                    let table = self.look_or_kill()?;
                    if judge(&self.known, &table).kill.is_empty() {
                        break;
                    }
                    std::thread::sleep(POLL);
                }
            }
            self.kill_root();
            let started = Instant::now();
            loop {
                let table = super::table()?;
                let verdict = judge(&self.known, &table);
                if verdict.kill.is_empty() {
                    return if verdict.unconfirmed.is_empty() {
                        Ok(())
                    } else {
                        Err(unconfirmed(&verdict.unconfirmed))
                    };
                }
                if started.elapsed() >= KILL_TIMEOUT {
                    return Err(HarnessError::StopFailed {
                        survivors: verdict
                            .kill
                            .iter()
                            .chain(&verdict.unconfirmed)
                            .map(ToString::to_string)
                            .collect(),
                    });
                }
                // Each one's identity was confirmed by the reading just made.
                for survivor in &verdict.kill {
                    platform::kill(survivor.pid);
                }
                std::thread::sleep(POLL);
            }
        }
    }

    /// Runs a signal command. Its failure is not an error here: the process may have exited in
    /// the meantime, and the caller reads the table afterwards.
    pub(super) fn run_quietly(command: &mut Command) {
        let _ = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(unix)]
mod platform {
    use std::process::Command;

    use super::unix::run_quietly;

    /// Sends `signal` to the process group `group`.
    pub fn signal_group(signal: &str, group: u32) {
        run_quietly(Command::new("kill").args(["-s", signal, "--", &format!("-{group}")]));
    }

    /// Sends `SIGKILL` to one process.
    pub fn kill(pid: u32) {
        run_quietly(Command::new("kill").args(["-s", "KILL", &pid.to_string()]));
    }
}

/// Linux: the table from `/proc`, with no subprocess and no time zone involved.
#[cfg(target_os = "linux")]
mod table_source {
    use std::io::ErrorKind;

    use super::{HarnessError, ProcessRecord, Table};

    pub fn read() -> Result<Table, HarnessError> {
        let entries = std::fs::read_dir("/proc")
            .map_err(|error| HarnessError::io("cannot list /proc", error))?;
        let mut table = Table::default();
        for entry in entries.filter_map(Result::ok) {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            match std::fs::read_to_string(entry.path().join("stat")) {
                Ok(text) => match parse_stat(pid, &text) {
                    Some(row) => table.rows.push(row),
                    None => table.unreadable.push(pid),
                },
                // The process exited between the listing and the read.
                Err(error) if matches!(error.kind(), ErrorKind::NotFound) => {}
                Err(error) if error.raw_os_error() == Some(3) => {}
                Err(_) => table.unreadable.push(pid),
            }
        }
        if table.rows.is_empty() {
            return Err(HarnessError::ProcessTable(String::from(
                "/proc lists no readable process",
            )));
        }
        Ok(table)
    }

    /// `/proc/<pid>/stat`: `pid (comm) state ppid ...`, where field 22 is the start time in
    /// clock ticks after boot (proc(5)). The name may contain spaces and parentheses, so the
    /// fields are counted from the last `)`.
    pub fn parse_stat(pid: u32, text: &str) -> Option<ProcessRecord> {
        let open = text.find('(')?;
        let close = text.rfind(')')?;
        let name = text.get(open.checked_add(1)?..close)?.to_owned();
        let mut fields = text.get(close.checked_add(1)?..)?.split_whitespace();
        let state = fields.next()?;
        let parent = fields.next()?.parse().ok()?;
        // Fields 5 to 21, then 22.
        let started = fields.nth(17)?.parse().ok()?;
        Some(ProcessRecord {
            pid,
            parent,
            started,
            name,
            zombie: state.starts_with('Z') || state.starts_with('X'),
        })
    }
}

/// macOS (and any other Unix): the table from `ps`, in UTC and the C locale, with a timeout.
#[cfg(all(unix, not(target_os = "linux")))]
mod table_source {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::{HarnessError, ProcessRecord, Table};

    /// How long `ps` may take.
    const TIMEOUT: Duration = Duration::from_secs(20);

    pub fn read() -> Result<Table, HarnessError> {
        let mut command = Command::new("ps");
        // `lstart` is the full start time, which `TZ=UTC` renders in UTC and `LC_ALL=C` in a
        // fixed format. The name comes last because it may contain spaces.
        command
            .args(["-A", "-o", "pid=,ppid=,stat=,lstart=,comm="])
            .env("TZ", "UTC")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command
            .spawn()
            .map_err(|error| HarnessError::io("cannot run ps", error))?;
        let mut stdout = child.stdout.take();
        let reader = std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(stdout) = stdout.as_mut() {
                let _ = stdout.read_to_end(&mut text);
            }
            text
        });
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < TIMEOUT => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    // `ps` is the harness's own child, killed through its handle.
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(HarnessError::ProcessTable(format!(
                        "ps did not finish within {} s",
                        TIMEOUT.as_secs()
                    )));
                }
            }
        };
        let text = reader.join().unwrap_or_default();
        if !status.success() {
            return Err(HarnessError::ProcessTable(format!("ps failed: {status}")));
        }
        let rows: Vec<ProcessRecord> = String::from_utf8_lossy(&text)
            .lines()
            .filter_map(parse_row)
            .collect();
        if rows.is_empty() {
            return Err(HarnessError::ProcessTable(String::from(
                "ps printed no readable process",
            )));
        }
        Ok(Table {
            rows,
            unreadable: Vec::new(),
        })
    }

    /// `pid ppid stat Www Mmm dd hh:mm:ss yyyy name`, the time in UTC.
    pub fn parse_row(line: &str) -> Option<ProcessRecord> {
        let mut fields = line.split_whitespace();
        let pid = fields.next()?.parse().ok()?;
        let parent = fields.next()?.parse().ok()?;
        let zombie = fields.next()?.starts_with('Z');
        let _weekday = fields.next()?;
        let month = fields.next()?;
        let day: u64 = fields.next()?.parse().ok()?;
        let time = fields.next()?;
        let year: u64 = fields.next()?.parse().ok()?;
        let month = 1_u64.checked_add(
            u64::try_from(
                [
                    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov",
                    "Dec",
                ]
                .iter()
                .position(|name| *name == month)?,
            )
            .ok()?,
        )?;
        let mut clock = time.split(':').map(|part| part.parse::<u64>().ok());
        let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next()??);
        if clock.next().is_some() {
            return None;
        }
        let started = [year, month, day, hour, minute, second]
            .into_iter()
            .zip([1_u64, 100, 100, 100, 100, 100])
            .try_fold(0_u64, |acc, (part, scale)| {
                acc.checked_mul(scale)?.checked_add(part)
            })?;
        let name = fields.collect::<Vec<_>>().join(" ");
        let name = name.rsplit('/').next().unwrap_or_default().to_owned();
        Some(ProcessRecord {
            pid,
            parent,
            started,
            name,
            zombie,
        })
    }
}

/// Every process on the machine (macOS and Linux).
///
/// # Errors
///
/// When the table cannot be read.
#[cfg(unix)]
pub fn table() -> Result<Table, HarnessError> {
    table_source::read()
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use super::{ProcessRecord, Table, Verdict, descendants, judge, observe};
    use crate::emulators::tests::{listed_with, marker};

    fn record(pid: u32, parent: u32, started: u64) -> ProcessRecord {
        ProcessRecord {
            pid,
            parent,
            started,
            name: format!("p{pid}"),
            zombie: false,
        }
    }

    fn table(rows: Vec<ProcessRecord>) -> Table {
        Table {
            rows,
            unreadable: Vec::new(),
        }
    }

    fn pids(records: &[ProcessRecord]) -> Vec<u32> {
        let mut pids: Vec<u32> = records.iter().map(|p| p.pid).collect();
        pids.sort_unstable();
        pids
    }

    #[test]
    fn the_tree_is_every_descendant_and_identity_includes_the_start_time() {
        crate::covers!("QA-050");
        let rows = table(vec![
            record(1, 0, 1),
            record(10, 1, 100),
            record(11, 10, 110),
            record(12, 11, 120),
            record(20, 1, 200),
        ]);
        assert_eq!(pids(&descendants(&rows, 10)), [10, 11, 12]);

        let known = descendants(&rows, 10);
        // Process 11 exited and its ID was reused by an unrelated process: not ours.
        let later = table(vec![record(11, 1, 900), record(12, 1, 120)]);
        assert_eq!(pids(&judge(&known, &later).kill), [12]);
    }

    /// C1 of the review: on Windows an orphan keeps the ID of its dead parent, and when a process
    /// of the tree receives that ID, the orphan seemed to be its child. `csrss.exe` and
    /// `winlogon.exe` were recorded, and killed, that way.
    #[test]
    fn an_older_orphan_naming_a_tree_member_as_its_parent_is_not_in_the_tree() {
        crate::covers!("QA-055");
        let rows = table(vec![
            // The CLI and a JVM it started.
            record(1612, 4, 5_000),
            record(2000, 1612, 5_100),
            record(2001, 2000, 5_200),
            // Boot-time processes whose parent, long dead, also had ID 1612 or 2000.
            record(1628, 1612, 10),
            record(2092, 1612, 12),
            record(2240, 2092, 20),
            record(3000, 2000, 4_999),
            // A process whose start time is unknown (Windows reports none for some).
            record(4000, 1612, 0),
        ]);
        assert_eq!(pids(&descendants(&rows, 1612)), [1612, 2000, 2001]);
        // A root whose start time is unknown has no tree at all.
        let unknown = table(vec![record(7, 1, 0), record(8, 7, 5)]);
        assert!(descendants(&unknown, 7).is_empty());
    }

    #[test]
    fn a_process_whose_row_cannot_be_read_is_neither_running_nor_gone() {
        crate::covers!("QA-055");
        let known = vec![record(10, 1, 100), record(11, 10, 110)];
        let mut rows = table(vec![record(10, 1, 100)]);
        rows.unreadable.push(11);
        let verdict = judge(&known, &rows);
        assert_eq!(pids(&verdict.unconfirmed), [11]);
        // The process that is confirmed is still killed.
        assert_eq!(pids(&verdict.kill), [10]);
        // A zombie has exited: it is gone.
        let mut zombie = record(10, 1, 100);
        zombie.zombie = true;
        assert!(judge(&known, &table(vec![zombie])).is_clear());
    }

    /// The CLI (100) and the three Java emulators it started detached (200, 201, 202), while the
    /// CLI runs, next to an unrelated process (300).
    fn while_the_cli_runs() -> Table {
        table(vec![
            record(1, 0, 1),
            record(50, 1, 500),
            record(100, 50, 1_000),
            record(200, 100, 1_100),
            record(201, 100, 1_150),
            record(202, 100, 1_200),
            record(300, 1, 900),
        ])
    }

    /// The same machine after the CLI crashed and was reaped: its children now name the init
    /// process as their parent, and the CLI's ID has gone to a new, unrelated process.
    fn after_the_cli_was_reaped() -> Table {
        table(vec![
            record(1, 0, 1),
            record(50, 1, 500),
            record(100, 1, 5_000),
            record(200, 1, 1_100),
            record(201, 1, 1_150),
            record(202, 1, 1_200),
            record(300, 1, 900),
        ])
    }

    /// F1 of the review: the CLI exits before the suite is ready, so it is reaped before the
    /// stop. What was recorded while it ran is what the stop works from.
    #[test]
    fn a_cli_reaped_before_ready_still_has_its_detached_children_stopped() {
        crate::covers!("QA-055");
        let mut known = Vec::new();
        // Each look while the suite starts records the tree before asking whether the CLI has
        // exited; the last look before the exit saw the CLI and its children.
        observe(&mut known, &while_the_cli_runs(), 100, false);
        // The look that finds the CLI exited reads the table before reaping it: the CLI is a
        // zombie and its children already have another parent, so nothing is added and nothing
        // is lost.
        let mut zombie = while_the_cli_runs();
        for row in &mut zombie.rows {
            if row.pid == 100 {
                row.zombie = true;
            } else if row.parent == 100 {
                row.parent = 1;
            }
        }
        observe(&mut known, &zombie, 100, false);
        // After the reaping nothing is traced to the CLI's ID, which may belong to another
        // process now.
        let after = after_the_cli_was_reaped();
        observe(&mut known, &after, 100, true);
        assert_eq!(pids(&known), [100, 200, 201, 202]);

        let verdict = judge(&known, &after);
        // The three children are killed; neither the new process with the CLI's old ID nor the
        // unrelated one is.
        assert_eq!(pids(&verdict.kill), [200, 201, 202]);
        assert!(verdict.unconfirmed.is_empty());
        // Without the record made while the CLI ran, nothing would have been stopped.
        let mut late = Vec::new();
        observe(&mut late, &after, 100, true);
        assert_eq!(judge(&late, &after), Verdict::default());
    }

    #[test]
    fn a_child_whose_identity_cannot_be_confirmed_after_the_cli_was_reaped_is_reported() {
        crate::covers!("QA-055");
        let mut known = Vec::new();
        observe(&mut known, &while_the_cli_runs(), 100, false);
        let mut after = after_the_cli_was_reaped();
        // The row of 201 exists but cannot be read; 202 has exited, and its ID has gone to an
        // unrelated process.
        after.rows.retain(|row| row.pid != 201 && row.pid != 202);
        after.unreadable.push(201);
        after.rows.push(record(202, 1, 9_000));
        let verdict = judge(&known, &after);
        assert_eq!(pids(&verdict.kill), [200]);
        assert_eq!(pids(&verdict.unconfirmed), [201]);
        assert!(!verdict.is_clear());
    }

    /// The table's sources: the rows of `/proc/<pid>/stat` on Linux and of `ps` on macOS parse,
    /// and this process is in the table with a known start time. Windows reads no table.
    #[test]
    fn the_process_table_reads_ids_parents_and_start_times() {
        crate::covers!("QA-050");
        #[cfg(target_os = "linux")]
        {
            let line = "4242 (java (x) y) S 17 4242 4242 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 30 \
                        0 987654 1 2 3";
            let row = super::table_source::parse_stat(4242, line).unwrap();
            assert_eq!(
                (row.pid, row.parent, row.started, row.name.as_str()),
                (4242, 17, 987_654, "java (x) y")
            );
            let zombie = "7 (node) Z 1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0 5";
            assert!(super::table_source::parse_stat(7, zombie).unwrap().zombie);
            assert!(super::table_source::parse_stat(7, "7 (node) S 1").is_none());
        }
        #[cfg(all(unix, not(target_os = "linux")))]
        {
            let row = super::table_source::parse_row(
                "  4242     1 Ss   Sat Dec 19 10:00:00 2026 /usr/bin/java",
            )
            .unwrap();
            assert_eq!(
                (row.pid, row.parent, row.started, row.name.as_str()),
                (4242, 1, 20_261_219_100_000, "java")
            );
            let zombie = " 7 1 Z+ Sat Dec 19 10:00:00 2026 node";
            assert!(super::table_source::parse_row(zombie).unwrap().zombie);
            assert!(super::table_source::parse_row("PID PPID").is_none());
        }
        #[cfg(unix)]
        {
            let rows = super::table().unwrap();
            let me = rows
                .rows
                .iter()
                .find(|p| p.pid == std::process::id())
                .unwrap();
            assert_ne!(me.started, 0);
        }
    }

    /// A real tree, started through the same code as the CLI: a shell that starts a background
    /// process carrying `marker` in its command line and, on Windows, exits at once, leaving it
    /// an orphan, as the CLI leaves the detached JVMs.
    #[cfg(windows)]
    fn small_tree(marker: &str) -> Command {
        use std::os::windows::process::CommandExt as _;
        let mut command = Command::new("cmd.exe");
        command.raw_arg(format!(
            "/d /c \"start /b cmd.exe /d /c ping -n 300 127.0.0.1 ^>nul ^& rem {marker}\""
        ));
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    #[cfg(unix)]
    fn small_tree(marker: &str) -> Command {
        let mut command = Command::new("sh");
        // `set -m` puts the background process in a process group of its own, as Node's
        // `detached: true` does with the JVMs; the shell waits for it, as the CLI waits for
        // the emulators.
        command
            .args([
                "-c",
                &format!("set -m; sh -c 'sleep 300; : {marker}' & wait"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    #[test]
    fn a_real_tree_that_is_dropped_ends_completely() {
        crate::covers!("QA-055");
        let marker = marker();
        let tree = super::spawn(small_tree(&marker)).unwrap();
        assert!(
            super::wait_for(Duration::from_secs(20), || !listed_with(&marker).is_empty()),
            "the tree's background process never appeared"
        );
        let mut tree = tree;
        tree.record().unwrap();
        drop(tree);
        // On Windows the job is terminated on drop; Windows ends its processes asynchronously.
        assert!(
            super::wait_for(Duration::from_secs(15), || listed_with(&marker).is_empty()),
            "left running: {:?}",
            listed_with(&marker)
        );
    }

    /// A shell that starts a detached background process carrying `marker`, lives on for a
    /// second, and exits: the CLI crashing before it is ready.
    #[cfg(windows)]
    fn exiting_tree(marker: &str) -> Command {
        use std::os::windows::process::CommandExt as _;
        let mut command = Command::new("cmd.exe");
        command.raw_arg(format!(
            "/d /c \"start /b cmd.exe /d /c ping -n 300 127.0.0.1 ^>nul ^& rem {marker} \
             & ping -n 2 127.0.0.1 >nul & exit 3\""
        ));
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    #[cfg(unix)]
    fn exiting_tree(marker: &str) -> Command {
        let mut command = Command::new("sh");
        command
            .args([
                "-c",
                &format!("set -m; sh -c 'sleep 300; : {marker}' & sleep 1; exit 3"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    /// F1 of the review, with real processes: the root exits, and is reaped, before anything
    /// else records the tree; looking at it while it ran is what lets the stop end its child.
    #[test]
    fn a_real_tree_whose_root_exits_first_is_still_stopped_completely() {
        crate::covers!("QA-055");
        let marker = marker();
        let mut tree = super::spawn(exiting_tree(&marker)).unwrap();
        assert!(
            super::wait_for(Duration::from_secs(20), || tree.root_exit().is_some()),
            "the root did not exit"
        );
        assert!(
            !listed_with(&marker).is_empty(),
            "the root's background process is not running"
        );
        tree.stop(Duration::from_secs(1)).unwrap();
        assert!(tree.is_empty());
        let left = listed_with(&marker);
        assert!(left.is_empty(), "left running: {left:?}");
    }

    #[test]
    fn a_real_tree_is_stopped_completely() {
        crate::covers!("QA-055");
        let marker = marker();
        let mut tree = super::spawn(small_tree(&marker)).unwrap();
        assert!(
            super::wait_for(Duration::from_secs(20), || !listed_with(&marker).is_empty()),
            "the tree's background process never appeared"
        );
        tree.record().unwrap();
        if cfg!(windows) {
            // The root has exited and its child is an orphan: only the job still holds it.
            assert!(
                super::wait_for(Duration::from_secs(20), || tree.root_exit().is_some()),
                "the root did not exit"
            );
        }
        assert!(!tree.is_empty());
        tree.stop(Duration::from_secs(5)).unwrap();
        assert!(tree.is_empty());
        let left = listed_with(&marker);
        assert!(left.is_empty(), "left running: {left:?}");
    }
}
