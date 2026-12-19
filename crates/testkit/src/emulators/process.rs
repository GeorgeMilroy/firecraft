//! The processes the harness starts, and how it stops every one of them.
//!
//! The Firebase CLI is a Node.js program that starts further processes: the Firestore, Realtime
//! Database and Storage rules emulators are Java programs, which it spawns with Node's
//! `detached: true` (firebase-tools `lib/emulator/downloadableEmulators.js`). On macOS and Linux
//! that puts each Java process in a session and process group of its own, so signalling the CLI's
//! group does not reach them; on Windows the npm shim adds a `cmd.exe` in front of Node. The
//! standard library can only kill the one process it spawned, and the workspace forbids `unsafe`,
//! so the harness uses the operating system's own tools:
//!
//! - It records the tree: every process descended from the CLI, from the system's process table
//!   (`ps` on macOS and Linux, `Get-CimInstance Win32_Process` through Windows PowerShell), with
//!   the process's start time as part of its identity. It records the tree once the suite is
//!   ready and again just before stopping, so that a process whose parent has already gone is
//!   still known.
//! - It never kills by process ID alone: a recorded process is killed only while a process with
//!   the same ID and the same start time exists, so a reused process ID never makes it kill a
//!   process it did not start.
//! - macOS and Linux: the CLI runs in a process group of its own. Stopping sends `SIGINT` to that
//!   group, which the CLI handles by stopping each emulator cleanly; after a grace period, the
//!   group and every recorded process still running get `SIGKILL`. The group is signalled only
//!   while its leader has not been reaped, so its ID cannot have been reused.
//! - Windows: there is no `SIGINT` to send without `unsafe` code, so stopping runs
//!   `taskkill /T /F` on the root of the tree, then `taskkill /F` on every recorded process still
//!   running. The emulators lose nothing that matters: their data is thrown away anyway.

use std::fmt;
use std::process::{Command, Stdio};

use super::HarnessError;

/// One process the harness started, directly or through the CLI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessRecord {
    pid: u32,
    parent: u32,
    /// The start time as the process table reports it. With the process ID it identifies the
    /// process: a later process with the same ID has a different start time.
    started: String,
    name: String,
    /// A process that has exited and waits to be reaped by its parent (Unix only).
    zombie: bool,
}

impl ProcessRecord {
    /// The process ID.
    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }

    /// The executable's name, such as `node`, `java.exe` or `cmd.exe`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    fn same_process(&self, other: &Self) -> bool {
        self.pid == other.pid && self.started == other.started
    }
}

impl fmt::Display for ProcessRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (pid {})", self.name, self.pid)
    }
}

/// Every process on the machine, from the system's process table.
pub fn table() -> Result<Vec<ProcessRecord>, HarnessError> {
    let output = table_command()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| HarnessError::io("cannot list the running processes", error))?;
    if !output.status.success() {
        return Err(HarnessError::ProcessTable(format!(
            "listing the running processes failed: {}",
            output.status
        )));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let rows: Vec<ProcessRecord> = text.lines().filter_map(parse_row).collect();
    if rows.is_empty() {
        return Err(HarnessError::ProcessTable(String::from(
            "the process table was empty or could not be read",
        )));
    }
    Ok(rows)
}

/// `root` and every process descended from it, as `table` shows them.
pub fn descendants(table: &[ProcessRecord], root: u32) -> Vec<ProcessRecord> {
    let mut found: Vec<ProcessRecord> = table.iter().filter(|p| p.pid == root).cloned().collect();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for process in table
            .iter()
            .filter(|p| p.parent == parent && p.pid != parent)
        {
            if !found.iter().any(|known| known.pid == process.pid) {
                found.push(process.clone());
                frontier.push(process.pid);
            }
        }
    }
    found
}

/// Adds to `known` the processes of `more` it does not hold yet.
pub fn merge(known: &mut Vec<ProcessRecord>, more: Vec<ProcessRecord>) {
    for process in more {
        if !known.iter().any(|p| p.same_process(&process)) {
            known.push(process);
        }
    }
}

/// The processes of `known` that still run: same ID, same start time, not a zombie.
pub fn still_running(known: &[ProcessRecord], table: &[ProcessRecord]) -> Vec<ProcessRecord> {
    table
        .iter()
        .filter(|row| !row.zombie && known.iter().any(|p| p.same_process(row)))
        .cloned()
        .collect()
}

/// Runs a stop command. Its failure is not an error here: the process may have exited in the
/// meantime, and the caller checks the process table afterwards.
fn run_quietly(command: &mut Command) {
    let _ = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(unix)]
mod platform {
    use std::process::Command;

    use super::{ProcessRecord, run_quietly};

    pub fn table_command() -> Command {
        let mut command = Command::new("ps");
        // `lstart` is the full start time; `LC_ALL=C` keeps its format the same everywhere. The
        // name comes last because it may contain spaces.
        command
            .args([
                "-A", "-o", "pid=", "-o", "ppid=", "-o", "stat=", "-o", "lstart=", "-o",
            ])
            .arg("comm=")
            .env("LC_ALL", "C");
        command
    }

    /// `pid ppid stat Www Mmm dd hh:mm:ss yyyy name`.
    pub fn parse_row(line: &str) -> Option<ProcessRecord> {
        let mut fields = line.split_whitespace();
        let pid = fields.next()?.parse().ok()?;
        let parent = fields.next()?.parse().ok()?;
        let zombie = fields.next()?.starts_with('Z');
        let started: Vec<&str> = fields.by_ref().take(5).collect();
        if started.len() != 5 {
            return None;
        }
        let name = fields.collect::<Vec<_>>().join(" ");
        let name = name.rsplit('/').next().unwrap_or_default().to_owned();
        Some(ProcessRecord {
            pid,
            parent,
            started: started.join(" "),
            name,
            zombie,
        })
    }

    /// Puts the CLI in a process group of its own, whose ID is the CLI's process ID.
    pub fn prepare(command: &mut Command) {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }

    /// Asks the CLI to stop the emulators cleanly. Returns whether a signal was sent.
    pub fn interrupt_tree(root: u32) -> bool {
        run_quietly(Command::new("kill").args(["-INT", "--", &format!("-{root}")]));
        true
    }

    pub fn kill_tree(root: u32) {
        run_quietly(Command::new("kill").args(["-KILL", "--", &format!("-{root}")]));
    }

    pub fn kill(pid: u32) {
        run_quietly(Command::new("kill").args(["-KILL", &pid.to_string()]));
    }
}

#[cfg(windows)]
mod platform {
    use std::process::Command;

    use super::{ProcessRecord, run_quietly};

    /// One line per process: `pid parent creation-time name`. The creation time is a FILETIME
    /// number, or 0 where Windows does not report one (system processes).
    const SCRIPT: &str = "Get-CimInstance Win32_Process | ForEach-Object { \
        $t = 0; if ($_.CreationDate) { $t = $_.CreationDate.ToFileTimeUtc() }; \
        '{0} {1} {2} {3}' -f $_.ProcessId, $_.ParentProcessId, $t, $_.Name }";

    pub fn table_command() -> Command {
        let mut command = Command::new("powershell.exe");
        command.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            SCRIPT,
        ]);
        command
    }

    pub fn parse_row(line: &str) -> Option<ProcessRecord> {
        let mut fields = line.split_whitespace();
        let pid = fields.next()?.parse().ok()?;
        let parent = fields.next()?.parse().ok()?;
        let started = fields.next()?.to_owned();
        let name = fields.collect::<Vec<_>>().join(" ");
        Some(ProcessRecord {
            pid,
            parent,
            started,
            name,
            zombie: false,
        })
    }

    /// Nothing to prepare: `taskkill /T` finds the tree by parent process ID.
    pub const fn prepare(_command: &mut Command) {}

    /// Windows has no signal the harness can send without `unsafe` code.
    pub const fn interrupt_tree(_root: u32) -> bool {
        false
    }

    pub fn kill_tree(root: u32) {
        run_quietly(Command::new("taskkill").args(["/T", "/F", "/PID", &root.to_string()]));
    }

    pub fn kill(pid: u32) {
        run_quietly(Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]));
    }
}

pub use platform::{interrupt_tree, kill, kill_tree, prepare};
use platform::{parse_row, table_command};

#[cfg(test)]
mod tests {
    use super::{ProcessRecord, descendants, parse_row, still_running, table};

    fn record(pid: u32, parent: u32, started: &str) -> ProcessRecord {
        ProcessRecord {
            pid,
            parent,
            started: started.to_owned(),
            name: format!("p{pid}"),
            zombie: false,
        }
    }

    #[test]
    fn the_tree_is_every_descendant_and_identity_includes_the_start_time() {
        crate::covers!("QA-050");
        let table = vec![
            record(1, 0, "a"),
            record(10, 1, "b"),
            record(11, 10, "c"),
            record(12, 11, "d"),
            record(20, 1, "e"),
        ];
        let mut tree: Vec<u32> = descendants(&table, 10).iter().map(|p| p.pid).collect();
        tree.sort_unstable();
        assert_eq!(tree, [10, 11, 12]);

        let known = descendants(&table, 10);
        // Process 11 exited and its ID was reused by an unrelated process: not ours.
        let later = vec![record(11, 1, "later"), record(12, 1, "d")];
        let running: Vec<u32> = still_running(&known, &later)
            .iter()
            .map(|p| p.pid)
            .collect();
        assert_eq!(running, [12]);
    }

    #[test]
    fn this_process_is_in_the_table() {
        crate::covers!("QA-050");
        let rows = table().unwrap();
        assert!(rows.iter().any(|p| p.pid == std::process::id()), "{rows:?}");
    }

    #[test]
    fn rows_parse() {
        crate::covers!("QA-050");
        if cfg!(windows) {
            let row = parse_row("4242 17 133790000000000000 java.exe").unwrap();
            assert_eq!((row.pid, row.parent, row.name()), (4242, 17, "java.exe"));
        } else {
            let row =
                parse_row("  4242     1 Ss   Sat Dec 19 10:00:00 2026 /usr/bin/java").unwrap();
            assert_eq!((row.pid, row.parent, row.name()), (4242, 1, "java"));
            assert_eq!(row.started, "Sat Dec 19 10:00:00 2026");
            assert!(
                parse_row(" 7 1 Z+ Sat Dec 19 10:00:00 2026 node")
                    .unwrap()
                    .zombie
            );
        }
        assert!(parse_row("PID PPID").is_none());
    }
}
