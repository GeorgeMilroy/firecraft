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

    /// The program's absolute path.
    #[must_use]
    pub fn program(&self) -> &Path {
        &self.program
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

    #[cfg(not(windows))]
    fn script(&self, status: u8) -> io::Result<String> {
        Ok(format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {starts}\ncat {stdout}\ncat {stderr} >&2\n\
             exit {status}\n",
            starts = shell_path(&self.starts)?,
            stdout = shell_path(&self.stdout)?,
            stderr = shell_path(&self.stderr)?,
        ))
    }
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
