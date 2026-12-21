//! What Windows gives as the final path of a file reached through a drive letter (KC-398,
//! SEC-126; spec 003, section 13).
//!
//! The test maps two drive letters of the machine it runs on: one with `subst`, to a folder of
//! its own, and one with `net use`, to the administrative share of that folder's drive on the
//! loopback host. A developer's machine has drive letters of its own, so the test is `#[ignore]`d
//! and the `ci` profile leaves this binary out: it runs only in the `keychain` row of `cargo xtask
//! ci` (under `--strict`, which the workflows use on fresh runners, or as `cargo xtask keychain`),
//! the row of the contract tests that change the machine they run on. It is compiled on Windows
//! only; elsewhere the binary is empty.
//!
//! It starts only `subst.exe` and `net.exe`, by their absolute paths in the system directory, and
//! never the file it creates. Each mapping is removed by a guard, also when the test fails; the
//! test removes both itself before it asserts anything, and prints every observation before
//! that, so that a first run tells everything even when it fails. What it prints is the whole of
//! its output: lines that begin with `KC-398 `, in words of a closed set
//! (`firecraft_testkit::drives`), never a path, a user name or a host name.

#![cfg(windows)]
#![allow(
    clippy::unwrap_used,
    clippy::print_stdout,
    reason = "test code; a failed assumption fails the test, and the output is the record"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use firecraft_platform_native::NativeProcess;
use firecraft_ports::Process;
use firecraft_ports::system::process::{HostSystem, ProgramLocation, windows_real_path};
use firecraft_testkit::drives::{FinalForm, classify, drive_letter, free_letter, inspect_words};
use firecraft_testkit::{TempDir, covers};

/// The file examined: a name the location rules accept, with a body that does nothing. It is
/// never started.
const FILE_NAME: &str = "gcloud.cmd";
const FILE_BODY: &[u8] = b"@exit /b 0\r\n";

/// How long `subst` or `net use` may take before it is ended.
const COMMAND_LIMIT: Duration = Duration::from_secs(60);

/// How a command of the system ended, in words.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Ended(String);

impl Ended {
    fn success(&self) -> bool {
        self.0 == "status 0"
    }
}

/// The system directory's `subst.exe` or `net.exe`, by its absolute path. The test refuses to
/// run without `SystemRoot`: a program found any other way could be another one.
fn system_program(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot");
    assert!(
        root.as_ref()
            .is_some_and(|root| Path::new(root).is_absolute()),
        "SystemRoot is not set"
    );
    Path::new(&root.unwrap()).join("System32").join(name)
}

/// Runs a program of the system with `args`, input from the null device and its output
/// discarded (it would name the machine), and says how it ended. It is ended at the limit.
fn run(program: &str, args: &[&str]) -> Ended {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test maps and removes drive letters with the system's `subst` and `net`"
    )]
    let mut child = match Command::new(system_program(program))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return Ended(format!("no start ({:?})", error.kind())),
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ended(match status.code() {
                    Some(code) => format!("status {code}"),
                    None => String::from("no status"),
                });
            }
            Ok(None) if started.elapsed() < COMMAND_LIMIT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Ended(String::from("the time limit"));
            }
            Err(error) => return Ended(format!("no status ({:?})", error.kind())),
        }
    }
}

/// The two kinds of mapping, with the commands that make and remove them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Subst,
    Network,
}

/// A drive letter this test mapped, removed when dropped unless it was removed already.
struct Mapping {
    kind: Kind,
    letter: char,
    removed: Option<Ended>,
}

impl Mapping {
    /// Maps `letter` to `target`: a folder for `subst`, a share for `net use`.
    fn make(kind: Kind, letter: char, target: &str) -> Result<Self, Ended> {
        let drive = format!("{letter}:");
        let ended = match kind {
            Kind::Subst => run("subst.exe", &[&drive, target]),
            Kind::Network => run("net.exe", &["use", &drive, target, "/persistent:no"]),
        };
        if ended.success() {
            Ok(Self {
                kind,
                letter,
                removed: None,
            })
        } else {
            Err(ended)
        }
    }

    /// Removes the mapping, once, and says how the command ended.
    fn remove(&mut self) -> Ended {
        if let Some(ended) = &self.removed {
            return ended.clone();
        }
        let drive = format!("{}:", self.letter);
        let ended = match self.kind {
            Kind::Subst => run("subst.exe", &[&drive, "/D"]),
            Kind::Network => run("net.exe", &["use", &drive, "/delete", "/y"]),
        };
        self.removed = Some(ended.clone());
        ended
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

/// The letters in use on this machine: those whose root exists.
fn letters_in_use() -> Vec<char> {
    firecraft_testkit::drives::LETTERS
        .into_iter()
        .filter(|letter| Path::new(&format!("{letter}:\\")).exists())
        .collect()
}

/// What Windows gave for `path`, reached through `letter`, and what the adapter made of it.
/// `target` is the file's real path on the drive the mapping stands for.
fn observe(path: &str, letter: char, target: Option<&str>) -> (String, String) {
    let form = match std::fs::canonicalize(path) {
        Ok(final_path) => final_path.to_str().map_or_else(
            || String::from("other"),
            |text| classify(text, letter).word().to_owned(),
        ),
        Err(error) => format!("unresolved ({:?})", error.kind()),
    };
    let answer = match ProgramLocation::new(HostSystem::Windows, path) {
        Ok(location) => {
            let process = NativeProcess::new();
            match futures_ready(process.inspect(&location)) {
                Ok(facts) => Ok(facts.real_path.as_str().to_owned()),
                Err(error) => Err(error.code().as_str().to_owned()),
            }
        }
        Err(refusal) => Err(refusal.to_error().code().as_str().to_owned()),
    };
    let inspect = inspect_words(
        answer.as_ref().map(String::as_str).map_err(String::as_str),
        letter,
        target,
    );
    (form, inspect)
}

fn futures_ready<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

/// Whether the words of a line are what SEC-126 needs through `subst`: the system gave the
/// drive the letter stands for, and the adapter started from there or refused.
fn subst_holds(form: &str, inspect: &str) -> bool {
    form != FinalForm::SameLetter.word()
        && (inspect == "real path on the target drive" || inspect.starts_with("refused ("))
}

#[test]
#[ignore = "maps drive letters of this machine: run by the keychain row of cargo xtask ci"]
fn a_drive_letter_is_examined_at_the_drive_it_stands_for() {
    covers!(C: "SEC-126");
    let folder = TempDir::new("firecraft-drives").unwrap();
    let file = folder.path().join(FILE_NAME);
    std::fs::write(&file, FILE_BODY).unwrap();
    // The folder's and the file's own real paths, on the drive the mappings stand for.
    let folder_final = std::fs::canonicalize(folder.path()).unwrap();
    let folder_real = windows_real_path(folder_final.to_str().unwrap())
        .unwrap()
        .to_owned();
    let file_final = std::fs::canonicalize(&file).unwrap();
    let file_real = windows_real_path(file_final.to_str().unwrap())
        .unwrap()
        .to_owned();
    let mut taken = letters_in_use();

    // `subst`: the letter stands for the folder.
    let subst_line;
    let mut subst_failure = None;
    match free_letter(&taken) {
        None => {
            subst_line = String::from("not observed (no free drive letter)");
            subst_failure = Some(String::from("subst: not observed"));
        }
        Some(letter) => {
            taken.push(letter);
            match Mapping::make(Kind::Subst, letter, &folder_real) {
                Err(ended) => {
                    subst_line = format!("not observed (subst ended with {})", ended.0);
                    subst_failure = Some(String::from("subst: not observed"));
                }
                Ok(mut mapping) => {
                    let (form, inspect) =
                        observe(&format!("{letter}:\\{FILE_NAME}"), letter, Some(&file_real));
                    subst_line = format!("{form}; inspect: {inspect}");
                    let removed = mapping.remove();
                    if !removed.success() {
                        subst_failure = Some(format!("subst: not removed ({})", removed.0));
                    } else if form == FinalForm::SameLetter.word() {
                        subst_failure = Some(String::from("subst: same letter"));
                    } else if !subst_holds(&form, &inspect) {
                        subst_failure = Some(format!("subst: inspect: {inspect}"));
                    }
                }
            }
        }
    }

    // A network drive: the letter stands for the administrative share of the folder's drive,
    // on the loopback host. Not every runner shares its drives; then this half is not observed.
    let mapped_line;
    let mut mapped_failure = None;
    let letter = free_letter(&taken);
    match (letter, drive_letter(&folder_real)) {
        (None, _) => mapped_line = String::from("not observed (no free drive letter)"),
        (Some(_), None) => mapped_line = String::from("not observed (the folder has no letter)"),
        (Some(letter), Some(drive)) => {
            let share = format!(r"\\localhost\{drive}$");
            match Mapping::make(Kind::Network, letter, &share) {
                Err(ended) => {
                    mapped_line = format!("not observed (net use ended with {})", ended.0);
                }
                Ok(mut mapping) => {
                    // The file through the share: the same path, after the folder's letter.
                    let rest = file_real.get(2..).unwrap_or_default();
                    let (form, inspect) = observe(&format!("{letter}:{rest}"), letter, None);
                    mapped_line = format!("{form}; inspect: {inspect}");
                    let removed = mapping.remove();
                    if !removed.success() {
                        mapped_failure = Some(format!("mapped: not removed ({})", removed.0));
                    } else if form == FinalForm::OtherLetter.word() {
                        // Windows gave the local drive behind the loopback share, not the share:
                        // nothing was seen of a drive on another machine, so nothing is judged.
                    } else if !inspect.starts_with("refused (") {
                        mapped_failure = Some(format!("mapped: inspect: {inspect}"));
                    }
                }
            }
        }
    }

    // Everything observed is printed before anything is asserted.
    println!("KC-398 subst: {subst_line}");
    println!("KC-398 mapped: {mapped_line}");
    assert_eq!(subst_failure, None, "subst");
    assert_eq!(mapped_failure, None, "mapped");
}
