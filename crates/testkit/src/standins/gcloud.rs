//! A stand-in `gcloud` (QA-057): a program written into a directory the test owns that prints a
//! recorded standard output and standard error, ends with a recorded exit status, and appends one
//! line per start, with its arguments, to a file the test reads.
//!
//! It needs no interpreter beyond the system's own: on Windows it is `gcloud.cmd`, a batch file,
//! as the real entry point is (KC-088), run by the command interpreter; elsewhere an executable
//! `gcloud` script for `/bin/sh`. The outputs it prints are kept in files beside it, so that no
//! byte of them passes through the script's own quoting.
//!
//! The recorded outputs are in [`recorded`], in one place. Those whose register entry is not yet
//! settled are marked as placeholders there, to be replaced when the entry is (KC-350, KC-282,
//! KC-281).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// One recorded run of `gcloud`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recorded {
    /// What it writes to standard output.
    pub stdout: &'static [u8],
    /// What it writes to standard error.
    pub stderr: &'static [u8],
    /// Its exit status, 0 to 255.
    pub status: u8,
    /// The register entry the output was taken from.
    pub source: &'static str,
    /// Whether the output is a placeholder, because its register entry is not settled.
    pub placeholder: bool,
}

/// The recorded runs. Each placeholder names the entry whose settlement replaces it.
pub mod recorded {
    use super::Recorded;

    /// `gcloud version --format=json`. PLACEHOLDER until KC-350 records the members that
    /// `version --format=json` prints; the member named here is not known to be the one.
    pub const VERSION_JSON: Recorded = Recorded {
        stdout: b"{\"Google Cloud SDK\": \"0.0.0-placeholder\"}\n",
        stderr: b"",
        status: 0,
        source: "KC-350",
        placeholder: true,
    };

    /// `gcloud auth application-default print-access-token` with credentials: the token alone,
    /// then a line break. PLACEHOLDER until KC-281, which is Inferred, is settled.
    pub const PRINT_ACCESS_TOKEN: Recorded = Recorded {
        stdout: b"standin-gcloud-access-token\n",
        stderr: b"",
        status: 0,
        source: "KC-281",
        placeholder: true,
    };

    /// `gcloud auth application-default print-access-token` without credentials. PLACEHOLDER
    /// until KC-282 records the exit status and the message.
    pub const NOT_SIGNED_IN: Recorded = Recorded {
        stdout: b"",
        stderr: b"PLACEHOLDER: the message of KC-282 is not yet recorded\n",
        status: 1,
        source: "KC-282",
        placeholder: true,
    };

    /// Every recorded run, for the test that each cites the register.
    pub const ALL: &[Recorded] = &[VERSION_JSON, PRINT_ACCESS_TOKEN, NOT_SIGNED_IN];
}

/// The file name of the entry point on this system (KC-088, CON-125).
pub const FILE_NAME: &str = if cfg!(windows) {
    "gcloud.cmd"
} else {
    "gcloud"
};

/// A stand-in `gcloud` installed in a directory.
#[derive(Debug)]
pub struct FakeGcloud {
    program: PathBuf,
    starts: PathBuf,
    stdout: PathBuf,
    stderr: PathBuf,
}

impl FakeGcloud {
    /// Writes the program into `directory`, which the test owns, to play `run` on every start.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn install(directory: &Path, run: &Recorded) -> io::Result<Self> {
        let installed = Self {
            program: directory.join(FILE_NAME),
            starts: directory.join("gcloud-starts.txt"),
            stdout: directory.join("gcloud-stdout.bin"),
            stderr: directory.join("gcloud-stderr.bin"),
        };
        fs::write(&installed.starts, b"")?;
        installed.play(run)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&installed.program, fs::Permissions::from_mode(0o755))?;
        }
        Ok(installed)
    }

    /// Plays `run` from the next start on.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn play(&self, run: &Recorded) -> io::Result<()> {
        fs::write(&self.stdout, run.stdout)?;
        fs::write(&self.stderr, run.stderr)?;
        fs::write(&self.program, self.script(run.status)?)
    }

    /// Plays `version` for every start whose first argument is `version`, and `run` for the
    /// others, from the next start on: the version check and the token of one adding.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn play_by_args(&self, version: &Recorded, run: &Recorded) -> io::Result<()> {
        let paths = self.version_paths();
        fs::write(&paths.0, version.stdout)?;
        fs::write(&paths.1, version.stderr)?;
        fs::write(&self.stdout, run.stdout)?;
        fs::write(&self.stderr, run.stderr)?;
        let script = self.script(run.status)?;
        fs::write(&self.program, self.branching(&script, version.status)?)
    }

    /// The program's absolute path.
    #[must_use]
    pub fn program(&self) -> &Path {
        &self.program
    }

    fn version_paths(&self) -> (PathBuf, PathBuf) {
        let folder = self.program.parent().unwrap_or_else(|| Path::new("."));
        (
            folder.join("gcloud-version-stdout.bin"),
            folder.join("gcloud-version-stderr.bin"),
        )
    }

    /// `script` with a first branch, after the record of the start, for a first argument
    /// `version`.
    #[cfg(windows)]
    fn branching(&self, script: &str, status: u8) -> io::Result<String> {
        let (stdout, stderr) = self.version_paths();
        let branch = format!(
            "if \"%~1\"==\"version\" (\r\ntype \"{stdout}\"\r\ntype \"{stderr}\" 1>&2\r\n\
             exit /b {status}\r\n)\r\n",
            stdout = batch_path(&stdout)?,
            stderr = batch_path(&stderr)?,
        );
        Ok(insert_after_second_line(script, &branch, "\r\n"))
    }

    #[cfg(not(windows))]
    fn branching(&self, script: &str, status: u8) -> io::Result<String> {
        let (stdout, stderr) = self.version_paths();
        let branch = format!(
            "if [ \"$1\" = version ]; then /bin/cat {stdout}; /bin/cat {stderr} >&2; \
             exit {status}; fi\n",
            stdout = shell_path(&stdout)?,
            stderr = shell_path(&stderr)?,
        );
        Ok(insert_after_second_line(script, &branch, "\n"))
    }

    /// The arguments of every start so far, in order, one list per start. Quotes the command
    /// interpreter kept around an argument are removed.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn starts(&self) -> io::Result<Vec<Vec<String>>> {
        let text = fs::read_to_string(&self.starts)?;
        Ok(text
            .lines()
            .map(|line| {
                line.split_whitespace()
                    .map(|argument| argument.trim_matches('"').to_owned())
                    .collect()
            })
            .collect())
    }

    #[cfg(windows)]
    fn script(&self, status: u8) -> io::Result<String> {
        // `echo(` prints the arguments, or an empty line when there are none.
        Ok(format!(
            "@echo off\r\n>>\"{starts}\" echo(%*\r\ntype \"{stdout}\"\r\ntype \"{stderr}\" 1>&2\r\n\
             exit /b {status}\r\n",
            starts = batch_path(&self.starts)?,
            stdout = batch_path(&self.stdout)?,
            stderr = batch_path(&self.stderr)?,
        ))
    }

    // `cat` is named by its full path: a test may give the program a `PATH` that holds only the
    // stand-in's own folder, so that the real `gcloud` is never found, and the shell would then
    // find no `cat` either and print nothing. Everything else here is built into the shell.
    #[cfg(not(windows))]
    fn script(&self, status: u8) -> io::Result<String> {
        Ok(format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {starts}\n/bin/cat {stdout}\n\
             /bin/cat {stderr} >&2\nexit {status}\n",
            starts = shell_path(&self.starts)?,
            stdout = shell_path(&self.stdout)?,
            stderr = shell_path(&self.stderr)?,
        ))
    }
}

/// `script` with `inserted` after its second line: after the line that starts it and the one
/// that records the start.
fn insert_after_second_line(script: &str, inserted: &str, newline: &str) -> String {
    let mut lines = script.splitn(3, newline);
    let first = lines.next().unwrap_or_default();
    let second = lines.next().unwrap_or_default();
    let rest = lines.next().unwrap_or_default();
    format!("{first}{newline}{second}{newline}{inserted}{rest}")
}

/// A path for a batch file, refused when the interpreter would read a character of it as syntax
/// even inside quotes (the same characters SEC-117 refuses).
#[cfg(windows)]
fn batch_path(path: &Path) -> io::Result<String> {
    let text = path
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not UTF-8"))?;
    if text.chars().any(|c| "%^&|<>\"!".contains(c)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the test directory's path holds a character the command interpreter reads as syntax",
        ));
    }
    Ok(text.to_owned())
}

/// A path quoted for `/bin/sh`.
#[cfg(not(windows))]
fn shell_path(path: &Path) -> io::Result<String> {
    let text = path
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not UTF-8"))?;
    Ok(format!("'{}'", text.replace('\'', r"'\''")))
}

/// The scenario file the stand-in program plays, beside it.
pub const SCENARIO: &str = "standin-scenario.txt";

/// The scenario the stand-in program plays when its first argument is `version`, beside it, when
/// the file is there: the version check and the token can then be played in one sequence of
/// starts, as an engine runs them, without the test changing the scenario between them.
pub const VERSION_SCENARIO: &str = "standin-scenario-version.txt";

/// The record of the program's starts, one line per start, beside it: inside the folder the test
/// made, never in a folder shared with other tests. It holds the names of the variables the
/// program was given and never their values, so that nothing of the machine's environment (a
/// token a continuous integration job holds, for one) is written to disk; with a [`SALT`], also
/// a salted digest of each value.
pub const RECORD: &str = "standin-starts.jsonl";

/// The salt the test gave, beside the program, when it gave one: with it the record holds, for
/// each variable, the SHA-256 digest of the salt followed by the variable's value, so that a test
/// can compare every value with its own without any value being written (SEC-120). The salt is
/// random and new for each test, so a digest cannot be looked up in a table made beforehand.
pub const SALT: &str = "standin-salt.bin";

/// The digest the record holds for a variable's `value` under `salt`: SHA-256 over the salt and
/// then the value's bytes as the standard library encodes them, in hexadecimal.
#[must_use]
pub fn value_digest(salt: &[u8], value: &std::ffi::OsStr) -> String {
    use sha2::{Digest as _, Sha256};
    let mut context = Sha256::new();
    context.update(salt);
    context.update(value.as_encoded_bytes());
    hex(&context.finalize())
}

/// Whether the command interpreter of Windows defines the variable `name` for itself when it
/// starts a batch file: `PROMPT`, when it is not set, and the hidden ones whose names begin with
/// `=`. FireCraft adds none of them; the interpreter the standard library starts does (KC-354),
/// and SEC-120 allows them.
#[must_use]
pub fn set_by_the_interpreter(name: &str) -> bool {
    name.eq_ignore_ascii_case("PROMPT") || name.starts_with('=')
}

/// The record of the program's heartbeats while it sleeps, one byte each, beside it.
pub const HEARTBEATS: &str = "standin-alive.txt";

/// The argument with which the stand-in starts a copy of itself as its own child, the
/// grandchild of whoever started the stand-in. FireCraft's fixed argument lists never hold it.
pub const GRANDCHILD_ARG: &str = "--standin-grandchild";

/// The file, beside the stand-in, that its grandchild holds open with an exclusive lock for as
/// long as it lives. The operating system releases the lock when the process ends, so the lock
/// says whether that process is gone, without a process table and without a process id.
pub const GRANDCHILD_LOCK: &str = "standin-grandchild.lock";

/// The file, beside the stand-in, in which the grandchild writes its process id once it holds
/// its lock: the sign that it runs. The id is only shown in messages; nothing acts on it.
pub const GRANDCHILD_PID: &str = "standin-grandchild.pid";

/// The file whose appearance beside the stand-in tells the grandchild to exit. Only the test's
/// guard writes it, after the test has looked, so that a failing test leaves no process behind.
pub const GRANDCHILD_STOP: &str = "standin-grandchild.stop";

/// How long the grandchild lives at most when nothing ends it: far longer than any test.
pub const GRANDCHILD_LIFETIME: std::time::Duration = std::time::Duration::from_secs(300);

/// What the stand-in program does when it is started (see `src/bin/standin_gcloud.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scenario {
    /// What it writes to standard output.
    pub stdout: Vec<u8>,
    /// What it writes to standard error.
    pub stderr: Vec<u8>,
    /// How many more bytes it writes to standard output after `stdout`.
    pub flood_stdout: usize,
    /// How many more bytes it writes to standard error after `stderr`.
    pub flood_stderr: usize,
    /// How long it sleeps before it exits.
    pub sleep: std::time::Duration,
    /// Its exit status.
    pub exit: u8,
    /// Whether it first starts a grandchild: a copy of itself that inherits its standard output
    /// and standard error, writes nothing to them, holds [`GRANDCHILD_LOCK`] and waits, so that
    /// only an end of the whole process tree ends it. The stand-in goes on with the rest of the
    /// scenario once the grandchild has written [`GRANDCHILD_PID`].
    pub grandchild: bool,
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn unhex(text: &str) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "not hexadecimal");
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return Err(invalid());
    }
    digits
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(invalid)
        })
        .collect()
}

impl Scenario {
    /// Prints `stdout` and exits with `exit`.
    #[must_use]
    pub fn prints(stdout: &[u8], exit: u8) -> Self {
        Self {
            stdout: stdout.to_vec(),
            exit,
            ..Self::default()
        }
    }

    /// The scenario as the text of its file: one `name value` line each, bytes in hexadecimal.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!(
            "stdout {}\nstderr {}\nflood-stdout {}\nflood-stderr {}\nsleep-ms {}\nexit {}\n\
             grandchild {}\n",
            hex(&self.stdout),
            hex(&self.stderr),
            self.flood_stdout,
            self.flood_stderr,
            self.sleep.as_millis(),
            self.exit,
            u8::from(self.grandchild),
        )
    }

    /// Reads the text [`Scenario::to_text`] wrote.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a line it does not know.
    pub fn from_text(text: &str) -> io::Result<Self> {
        let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
        let number = |value: &str| value.parse::<u64>().map_err(|_| invalid("not a number"));
        let mut scenario = Self::default();
        for line in text.lines() {
            let (name, value) = line.split_once(' ').unwrap_or((line, ""));
            match name {
                "stdout" => scenario.stdout = unhex(value)?,
                "stderr" => scenario.stderr = unhex(value)?,
                "flood-stdout" => {
                    scenario.flood_stdout = usize::try_from(number(value)?).unwrap_or(0);
                }
                "flood-stderr" => {
                    scenario.flood_stderr = usize::try_from(number(value)?).unwrap_or(0);
                }
                "sleep-ms" => scenario.sleep = std::time::Duration::from_millis(number(value)?),
                "exit" => {
                    scenario.exit = u8::try_from(number(value)?).map_err(|_| invalid("status"))?;
                }
                "grandchild" => scenario.grandchild = number(value)? != 0,
                _ => return Err(invalid("unknown line")),
            }
        }
        Ok(scenario)
    }
}

/// What the stand-in program found when it was started.
#[derive(Clone, PartialEq, Eq)]
pub struct StartRecord {
    /// Its arguments, without its own name.
    pub args: Vec<String>,
    /// Its working directory.
    pub working_directory: String,
    /// The names of the variables of its environment, without their values.
    pub variables: Vec<String>,
    /// When the test gave a [`SALT`], the digest of each variable's value under it
    /// ([`value_digest`]), in the order of `variables`; empty otherwise. Never a value.
    pub digests: Vec<String>,
}

impl std::fmt::Debug for StartRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The environment is the machine's: never shown, only counted.
        f.debug_struct("StartRecord")
            .field("args", &self.args)
            .field("variables", &self.variables.len())
            .field("digests", &self.digests.len())
            .finish_non_exhaustive()
    }
}

impl StartRecord {
    /// The names this start received that are not in `expected`, the names of the test's own
    /// environment, and those of `expected` it did not receive, each sorted: on Windows the
    /// names the command interpreter sets for itself are left out of the first (SEC-120).
    #[must_use]
    pub fn variables_against(&self, expected: &[String]) -> (Vec<String>, Vec<String>) {
        let mut added: Vec<String> = self
            .variables
            .iter()
            .filter(|name| !expected.contains(name))
            .filter(|name| !(cfg!(windows) && set_by_the_interpreter(name)))
            .cloned()
            .collect();
        let mut missing: Vec<String> = expected
            .iter()
            .filter(|name| !self.variables.contains(name))
            .cloned()
            .collect();
        added.sort();
        missing.sort();
        (added, missing)
    }

    /// The names of `expected`, the test's own variables with their values, that this start
    /// received with another value, sorted: each value compared by its digest under `salt`, the
    /// salt the test gave ([`SALT`]), never by the value itself (SEC-120). A name the start did
    /// not receive is left to [`StartRecord::variables_against`]. A start recorded without
    /// digests names every variable, since no value can be shown to be unchanged.
    #[must_use]
    pub fn values_against(
        &self,
        salt: &[u8],
        expected: &[(std::ffi::OsString, std::ffi::OsString)],
    ) -> Vec<String> {
        let mut changed: Vec<String> = expected
            .iter()
            .filter_map(|(name, value)| {
                let name = name.to_string_lossy().into_owned();
                let place = self
                    .variables
                    .iter()
                    .position(|received| *received == name)?;
                let same = self
                    .digests
                    .get(place)
                    .is_some_and(|digest| *digest == value_digest(salt, value));
                (!same).then_some(name)
            })
            .collect();
        changed.sort();
        changed
    }

    /// The record as one line of JSON.
    #[must_use]
    pub fn to_line(&self) -> String {
        serde_json::json!({
            "args": self.args,
            "working_directory": self.working_directory,
            "variables": self.variables,
            "digests": self.digests,
        })
        .to_string()
    }

    /// Reads a line [`StartRecord::to_line`] wrote.
    ///
    /// # Errors
    ///
    /// `InvalidData` when it is not one.
    pub fn from_line(line: &str) -> io::Result<Self> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "not a start record");
        let value: serde_json::Value = serde_json::from_str(line).map_err(|_| invalid())?;
        let texts = |value: &serde_json::Value| -> Option<Vec<String>> {
            value
                .as_array()?
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect()
        };
        let variables = value.get("variables").and_then(texts).ok_or_else(invalid)?;
        let digests = value.get("digests").and_then(texts).ok_or_else(invalid)?;
        Ok(Self {
            args: value.get("args").and_then(texts).ok_or_else(invalid)?,
            working_directory: value
                .get("working_directory")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(invalid)?
                .to_owned(),
            variables,
            digests,
        })
    }
}

/// The stand-in program installed in a folder: as `gcloud`, or on Windows as
/// `gcloud-standin.exe` beside a `gcloud.cmd` that starts it with its arguments and returns its
/// status, as the real entry point is a batch file (KC-088).
#[derive(Debug)]
pub struct StandinGcloud {
    folder: PathBuf,
    program: PathBuf,
}

impl StandinGcloud {
    /// Copies the built stand-in `binary` into `folder`, which the test made, with an empty
    /// scenario that exits with 0.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn install(folder: &Path, binary: &Path) -> io::Result<Self> {
        let program = folder.join(FILE_NAME);
        if cfg!(windows) {
            fs::copy(binary, folder.join("gcloud-standin.exe"))?;
            // `%~dp0` is the folder of the batch file; `%*` its arguments as they were given.
            fs::write(
                &program,
                "@\"%~dp0gcloud-standin.exe\" %*\r\n@exit /b %ERRORLEVEL%\r\n",
            )?;
        } else {
            fs::copy(binary, &program)?;
        }
        let installed = Self {
            folder: folder.to_path_buf(),
            program,
        };
        installed.play(&Scenario::default())?;
        fs::write(folder.join(RECORD), b"")?;
        fs::write(folder.join(HEARTBEATS), b"")?;
        Ok(installed)
    }

    /// The program's absolute path: `gcloud.cmd` on Windows, `gcloud` elsewhere.
    #[must_use]
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Plays `scenario` from the next start on.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn play(&self, scenario: &Scenario) -> io::Result<()> {
        fs::write(self.folder.join(SCENARIO), scenario.to_text())
    }

    /// Plays `scenario` from the next start on for every start whose first argument is
    /// `version`, and [`StandinGcloud::play`]'s scenario for the others.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn play_version(&self, scenario: &Scenario) -> io::Result<()> {
        fs::write(self.folder.join(VERSION_SCENARIO), scenario.to_text())
    }

    /// Gives the program `salt`, from its next start on: the record then holds the digest of each
    /// variable's value under it ([`SALT`]).
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn salt(&self, salt: &[u8]) -> io::Result<()> {
        fs::write(self.folder.join(SALT), salt)
    }

    /// Every start so far, in order.
    ///
    /// # Errors
    ///
    /// The file system's error, or a line that is not a record.
    pub fn starts(&self) -> io::Result<Vec<StartRecord>> {
        fs::read_to_string(self.folder.join(RECORD))?
            .lines()
            .map(StartRecord::from_line)
            .collect()
    }

    /// Whether the grandchild has started: it has written its process id, which it does only
    /// once it holds its lock.
    ///
    /// # Errors
    ///
    /// The file system's error, other than the file's absence.
    pub fn grandchild_started(&self) -> io::Result<bool> {
        match fs::metadata(self.folder.join(GRANDCHILD_PID)) {
            Ok(metadata) => Ok(metadata.len() > 0),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// The process id the grandchild wrote, for messages only.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn grandchild_pid(&self) -> io::Result<String> {
        Ok(fs::read_to_string(self.folder.join(GRANDCHILD_PID))?
            .trim()
            .to_owned())
    }

    /// Whether the grandchild's lock is held: whether the grandchild still runs. Taking the lock
    /// for a moment is how it is asked; it is let go at once.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn grandchild_alive(&self) -> io::Result<bool> {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.folder.join(GRANDCHILD_LOCK))?;
        match file.try_lock() {
            Ok(()) => {
                file.unlock()?;
                Ok(false)
            }
            Err(fs::TryLockError::WouldBlock) => Ok(true),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }

    /// Waits up to `timeout` for the grandchild to be gone, and says whether it is.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn grandchild_gone_within(&self, timeout: std::time::Duration) -> io::Result<bool> {
        let started = std::time::Instant::now();
        loop {
            if !self.grandchild_alive()? {
                return Ok(true);
            }
            if started.elapsed() >= timeout {
                return Ok(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// Tells the grandchild to exit, by writing [`GRANDCHILD_STOP`], waits up to `timeout` for it
    /// to be gone, and then removes the copy of the program, after which the stand-in cannot be
    /// started again. A test's guard calls it whatever the outcome; it ends nothing itself.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn stop_grandchild(&self, timeout: std::time::Duration) -> io::Result<bool> {
        fs::write(self.folder.join(GRANDCHILD_STOP), b"")?;
        let started = std::time::Instant::now();
        if self.folder.join(GRANDCHILD_LOCK).exists() && !self.grandchild_gone_within(timeout)? {
            return Ok(false);
        }
        // The lock is let go as the process ends, a moment before Windows lets go of its
        // program file. The copy of the program is removed here, which Windows refuses while
        // any process runs from it, so that the folder can be removed after the test.
        let binary = if cfg!(windows) {
            self.folder.join("gcloud-standin.exe")
        } else {
            self.program.clone()
        };
        loop {
            match fs::remove_file(&binary) {
                Ok(()) => return Ok(true),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
                Err(_) if started.elapsed() < timeout => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// How many heartbeats the program has written while sleeping.
    ///
    /// # Errors
    ///
    /// The file system's error.
    pub fn heartbeats(&self) -> io::Result<u64> {
        Ok(fs::metadata(self.folder.join(HEARTBEATS))?.len())
    }
}
