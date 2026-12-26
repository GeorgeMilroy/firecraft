//! Running cargo and other tools from the workspace root.
//!
//! Every program started here runs without the environment variables that would change what the
//! gate proves ([`REMOVED_PREFIXES`]), and in a workflow its output passes through inside a
//! region in which GitHub Actions reads no workflow command ([`CommandsOff`]).

use std::collections::hash_map::RandomState;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{BufRead as _, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::annotations::{self, Kept};

/// The environment variables, by prefix, that no program started here inherits, because each can
/// change what a check proves while the check still passes:
///
/// - `NEXTEST_`: nextest's settings, such as `NEXTEST_RETRIES` (a test that passes only on a
///   retry would pass, against QA-070), `NEXTEST_NO_TESTS=pass` (a row that selected no test
///   would pass) or `NEXTEST_PROFILE`; the configuration file and the arguments decide instead.
/// - `PROPTEST_`: the property tests' cases, seed, generator and shrinking; the gate runs the
///   committed configuration (QA-074).
/// - `CARGO_ALIAS_`: an alias such as `CARGO_ALIAS_NEXTEST` would turn `cargo nextest` into
///   another command.
/// - `CARGO_LLVM_COV_TARGET_DIR`: the coverage tool would leave its profiles in another folder than
///   the one that is searched for empty ones (QA-069).
pub const REMOVED_PREFIXES: &[&str] = &[
    "NEXTEST_",
    "PROPTEST_",
    "CARGO_ALIAS_",
    "CARGO_LLVM_COV_TARGET_DIR",
];

/// Variables under [`REMOVED_PREFIXES`] that are kept all the same. None is needed today.
pub const KEPT_VARIABLES: &[&str] = &[];

/// Whether the variable `name` is removed from the environment of every program started here.
pub fn removed_variable(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        // A name that is not Unicode is none of the variables above.
        return false;
    };
    // Windows' variable names ignore case, so a prefix in any case is the same variable there.
    let upper = name.to_ascii_uppercase();
    REMOVED_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
        && !KEPT_VARIABLES.iter().any(|kept| upper == *kept)
}

/// Removes from `command`'s environment every variable of this process that
/// [`removed_variable`] names.
pub fn remove_variables(command: &mut Command) -> &mut Command {
    for (name, _) in std::env::vars_os() {
        if removed_variable(&name) {
            command.env_remove(name);
        }
    }
    command
}

/// Whether a region of [`CommandsOff`] is open in this process.
static COMMANDS_OFF: AtomicBool = AtomicBool::new(false);

/// A region of this program's standard output in which GitHub Actions reads no workflow command:
/// opened with `::stop-commands::<token>`, closed with `::<token>::`, with a token nobody can
/// guess. The output of the programs started here passes through inside one, so that a line a
/// test prints (`::stop-commands::…`, `::error::…`, `::add-mask::…`) is shown as text and never
/// acted on, and cannot stop the runner from reading the annotations this program prints after
/// the region closes.
///
/// Outside a workflow, or inside a region already open, it does nothing. The region closes when
/// the value is dropped, so an annotation printed after that is read.
///
/// A known limit: a process that a test leaves running after the region has closed can still
/// write to this program's standard output (on Linux, by opening `/proc/<pid>/fd/1`), and so open
/// a region of its own that hides the annotations printed after it. That changes what the run's
/// annotations show, never an exit status: a failed check still fails the run.
#[derive(Debug)]
pub struct CommandsOff {
    token: Option<String>,
}

impl CommandsOff {
    /// Opens a region when this process runs in a workflow and none is open.
    pub fn start() -> Self {
        Self::start_if(annotations::in_a_workflow())
    }

    fn start_if(enabled: bool) -> Self {
        if !enabled || COMMANDS_OFF.swap(true, Ordering::SeqCst) {
            return Self { token: None };
        }
        let token = token();
        let mut out = std::io::stdout().lock();
        // What this program printed so far is read before the region opens.
        let _ = std::io::stderr().flush();
        let _ = writeln!(out, "{}", stop_line(&token));
        let _ = out.flush();
        Self { token: Some(token) }
    }

    /// Whether this value opened a region.
    #[cfg(test)]
    const fn is_open(&self) -> bool {
        self.token.is_some()
    }
}

impl Drop for CommandsOff {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            let _ = std::io::stderr().flush();
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{}", resume_line(&token));
            let _ = out.flush();
            COMMANDS_OFF.store(false, Ordering::SeqCst);
        }
    }
}

/// The line that opens a region of [`CommandsOff`].
pub fn stop_line(token: &str) -> String {
    format!("::stop-commands::{token}")
}

/// The line that closes it.
pub fn resume_line(token: &str) -> String {
    format!("::{token}::")
}

/// 128 bits as 32 hexadecimal digits that no program started here can guess: two SipHash values
/// under the keys of std's `RandomState`, which std draws from the operating system's random
/// source, over the process id, the time and an address, so that two tokens of one process
/// differ too. No dependency is needed for it.
fn token() -> String {
    let mut text = String::with_capacity(32);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    for round in 0_u8..2 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u8(round);
        hasher.write_u32(std::process::id());
        hasher.write_u128(now);
        hasher.write_usize(std::ptr::from_ref(&text).addr());
        let _ = write!(text, "{:016x}", hasher.finish());
    }
    text
}

/// The workspace root: the parent of this crate's directory.
pub fn workspace_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| String::from("cannot find the workspace root above the xtask crate"))
}

/// Cargo's target directory: `CARGO_TARGET_DIR`, or `target` in the workspace.
pub fn target_directory() -> Result<PathBuf, String> {
    let named = std::env::var_os("CARGO_TARGET_DIR");
    Ok(target_directory_of(&workspace_root()?, named.as_deref()))
}

/// The target directory of `workspace` where `CARGO_TARGET_DIR` is `named`. Cargo is started in the
/// workspace root, so a relative one is taken from there.
fn target_directory_of(workspace: &Path, named: Option<&OsStr>) -> PathBuf {
    workspace.join(named.unwrap_or(OsStr::new("target")))
}

/// A `cargo` command that runs in the workspace root.
///
/// Uses the cargo that started this program when there is one, so that every check runs with the
/// same toolchain.
pub fn cargo_command(args: &[&str]) -> Result<Command, String> {
    let program = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let mut command = Command::new(program);
    remove_variables(&mut command);
    command.args(args).current_dir(workspace_root()?);
    Ok(command)
}

/// Runs `cargo <args>` with its output shown and fails unless it exits successfully.
///
/// In a GitHub Actions workflow the output passes through this program line by line, so that the
/// lines that explain a failure can be repeated as a public annotation (see `annotations`); the
/// error then carries them after its first line. Elsewhere the output is inherited, so that a
/// terminal keeps its colors and progress display.
pub fn cargo(args: &[&str]) -> Result<(), String> {
    cargo_with_env(args, &[])
}

/// [`cargo`] with the environment variables `env` set for the command.
pub fn cargo_with_env(args: &[&str], env: &[(&str, &OsStr)]) -> Result<(), String> {
    cargo_keeping(args, env).0
}

/// [`cargo`], and the lines of its output that report what a system answered for an entry of
/// the knowledge register ([`annotations::is_record`]), so that they can be made public. Only in
/// a workflow does the output pass through this program; elsewhere it is inherited, shown as it
/// comes, and no line is returned.
pub fn cargo_with_records(args: &[&str]) -> (Result<(), String>, Vec<String>) {
    cargo_keeping(args, &[])
}

fn cargo_keeping(args: &[&str], env: &[(&str, &OsStr)]) -> (Result<(), String>, Vec<String>) {
    let rendered = format!("cargo {}", args.join(" "));
    let mut command = match cargo_command(args) {
        Ok(command) => command,
        Err(error) => return (Err(error), Vec::new()),
    };
    command.envs(env.iter().copied());
    let ran = if annotations::in_a_workflow() {
        pass_through(command)
    } else {
        inherit(command)
    };
    let (status, kept) = match ran {
        Ok(ran) => ran,
        Err(error) => {
            return (
                Err(format!("could not start `{rendered}`: {error}")),
                Vec::new(),
            );
        }
    };
    if status.success() {
        return (Ok(()), kept.records());
    }
    let mut message = format!("`{rendered}` failed ({status})");
    for line in kept.lines() {
        message.push('\n');
        message.push_str(&line);
    }
    (Err(message), kept.records())
}

fn inherit(mut command: Command) -> std::io::Result<(ExitStatus, Kept)> {
    Ok((command.status()?, Kept::default()))
}

/// Runs `command`, copies each line of its output to this program's own output as it arrives,
/// and returns its exit status with the diagnostic and register lines it printed.
///
/// The output passes through inside a region of [`CommandsOff`], so that none of it is read as a
/// workflow command. Both of the child's streams go to standard output, where the region's own
/// lines are, so that no line of the child can reach the runner before the region opens or after
/// it closes.
fn pass_through(mut command: Command) -> std::io::Result<(ExitStatus, Kept)> {
    let commands_off = CommandsOff::start();
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let kept = Arc::new(Mutex::new(Kept::default()));
    // One thread for each stream: reading them in turn could block on one while the child waits
    // for the other to be read.
    let out = child.stdout.take().map(|pipe| {
        let kept = Arc::clone(&kept);
        std::thread::spawn(move || copy_lines(pipe, std::io::stdout(), &kept))
    });
    let err = child.stderr.take().map(|pipe| {
        let kept = Arc::clone(&kept);
        std::thread::spawn(move || copy_lines(pipe, std::io::stdout(), &kept))
    });
    let status = child.wait()?;
    for thread in [out, err].into_iter().flatten() {
        // A copying thread that failed only loses output; the exit status still decides.
        let _ = thread.join();
    }
    // Every line of the child has been copied; the region closes after the last.
    drop(commands_off);
    let kept = kept
        .lock()
        .map(|mut kept| std::mem::take(&mut *kept))
        .unwrap_or_default();
    Ok((status, kept))
}

/// Copies `from` to `to` line by line, as bytes, and offers each line to `kept`.
fn copy_lines(from: impl Read, mut to: impl Write, kept: &Mutex<Kept>) {
    let mut reader = BufReader::new(from);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        // Output that cannot be written (a closed pipe) must not stop the reading: the child
        // would block on a full pipe.
        let _ = to.write_all(&line);
        let _ = to.flush();
        if let Ok(mut kept) = kept.lock() {
            kept.offer(&String::from_utf8_lossy(&line));
        }
    }
}

/// Runs `cargo <args>` and returns its standard output, failing unless it exits successfully.
pub fn cargo_output(args: &[&str]) -> Result<Vec<u8>, String> {
    cargo_output_with_env(args, &[])
}

/// [`cargo_output`] with the environment variables `env` set for the command. Its standard error
/// is shown as it comes.
pub fn cargo_output_with_env(args: &[&str], env: &[(&str, &OsStr)]) -> Result<Vec<u8>, String> {
    let rendered = format!("cargo {}", args.join(" "));
    let output = cargo_command(args)?
        .envs(env.iter().copied())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|error| format!("could not start `{rendered}`: {error}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!("`{rendered}` failed ({})", output.status))
    }
}

/// What a finished process wrote, and whether it succeeded.
pub struct Captured {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `git <args>` in the workspace root and captures its output, whatever its exit status.
/// Fails only when git cannot be started.
pub fn git_capture(args: &[&str]) -> Result<Captured, String> {
    git_capture_in(&workspace_root()?, args)
}

/// Runs `git <args>` in `dir` and captures its output, whatever its exit status.
///
/// The variables through which a caller (such as a Git hook) points git at another repository
/// are removed, so that git always works on the repository that contains `dir`.
pub fn git_capture_in(dir: &Path, args: &[&str]) -> Result<Captured, String> {
    let output = remove_variables(&mut Command::new("git"))
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_COMMON_DIR")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("could not start `git {}`: {error}", args.join(" ")))?;
    Ok(Captured {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    })
}

/// Runs `git <args>` in `dir` and returns its standard output, failing unless it exits
/// successfully.
pub fn git_in(dir: &Path, args: &[&str]) -> Result<String, String> {
    let captured = git_capture_in(dir, args)?;
    if captured.success {
        Ok(captured.stdout)
    } else {
        Err(format!(
            "`git {}` failed: {}",
            args.join(" "),
            captured.stderr
        ))
    }
}

/// Runs `git <args>` in the workspace root and returns its standard output, failing unless it
/// exits successfully.
pub fn git(args: &[&str]) -> Result<String, String> {
    let captured = git_capture(args)?;
    if captured.success {
        Ok(captured.stdout)
    } else {
        Err(format!(
            "`git {}` failed: {}",
            args.join(" "),
            captured.stderr
        ))
    }
}

/// The commit where the current branch left `origin/main`, or why it cannot be found. Checks
/// that compare against it report "not run" with this reason rather than passing (QA-090).
pub fn merge_base() -> Result<String, String> {
    let shallow = git_capture(&["rev-parse", "--is-shallow-repository"])?;
    if shallow.stdout.trim() == "true" {
        return Err(String::from(
            "the clone is shallow, so the merge base with origin/main may be missing",
        ));
    }
    let base = git_capture(&["merge-base", "HEAD", "origin/main"])?;
    if base.success {
        Ok(base.stdout.trim().to_owned())
    } else {
        Err(format!(
            "no merge base with origin/main ({})",
            if base.stderr.is_empty() {
                "the branches share no history"
            } else {
                base.stderr.as_str()
            }
        ))
    }
}

/// Whether the cargo subcommand `name` is installed: `cargo <name> --version` succeeds.
pub fn cargo_subcommand_installed(name: &str) -> bool {
    cargo_command(&[name, "--version"]).is_ok_and(|mut command| {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

#[cfg(test)]
mod tests {
    use super::{
        CommandsOff, KEPT_VARIABLES, REMOVED_PREFIXES, removed_variable, resume_line, stop_line,
        token,
    };
    use firecraft_testkit::covers;
    use std::ffi::OsStr;

    #[test]
    fn the_variables_that_change_what_a_check_proves_never_reach_a_child() {
        covers!("QA-093", "QA-070", "QA-074");
        for name in [
            "NEXTEST_RETRIES",
            "NEXTEST_NO_TESTS",
            "NEXTEST_PROFILE",
            "NEXTEST_TEST_THREADS",
            "PROPTEST_CASES",
            "PROPTEST_RNG_SEED",
            "PROPTEST_RNG_ALGORITHM",
            "PROPTEST_MAX_SHRINK_ITERS",
            "PROPTEST_FORK",
            "CARGO_ALIAS_NEXTEST",
            "CARGO_LLVM_COV_TARGET_DIR",
            // Windows' names ignore case.
            "nextest_retries",
            "Proptest_Cases",
        ] {
            assert!(removed_variable(OsStr::new(name)), "{name}");
        }
        for name in [
            "PATH",
            "CARGO",
            "CARGO_TERM_COLOR",
            "RUST_BACKTRACE",
            "GITHUB_ACTIONS",
            "FIRECRAFT_DESKTOP_BINARY",
            "FIRECRAFT_GPUI_BINARY",
            "XTASK_NO_EMULATORS",
            "MY_NEXTEST_RETRIES",
        ] {
            assert!(!removed_variable(OsStr::new(name)), "{name}");
        }
        assert_eq!(
            REMOVED_PREFIXES,
            [
                "NEXTEST_",
                "PROPTEST_",
                "CARGO_ALIAS_",
                "CARGO_LLVM_COV_TARGET_DIR"
            ]
        );
        assert!(KEPT_VARIABLES.is_empty());
    }

    /// Where the coverage profiles are searched, among others: the folder that cargo builds in.
    #[test]
    fn the_target_directory_is_the_one_that_cargo_is_told() {
        covers!("QA-069");
        let workspace = std::env::temp_dir().join("firecraft");
        let of = |named: Option<&OsStr>| super::target_directory_of(&workspace, named);
        assert_eq!(of(None), workspace.join("target"));
        assert_eq!(of(Some(OsStr::new("built"))), workspace.join("built"));
        let elsewhere = std::env::temp_dir().join("elsewhere");
        assert_eq!(of(Some(elsewhere.as_os_str())), elsewhere);
    }

    #[test]
    fn a_command_built_here_starts_without_those_variables() {
        covers!("QA-093");
        // The command's own environment, as the child will get it: every removed variable of
        // this process is listed with no value.
        let names: Vec<String> = std::env::vars_os()
            .filter(|(name, _)| removed_variable(name))
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        let command = super::cargo_command(&["--version"]).unwrap();
        for name in &names {
            assert!(
                command
                    .get_envs()
                    .any(|(set, value)| set.to_string_lossy() == *name && value.is_none()),
                "{name}"
            );
        }
    }

    /// What GitHub Actions does with lines of output: the workflow commands it acts on, given
    /// that `::stop-commands::<token>` makes it ignore every command until `::<token>::`.
    fn acted_on<'a>(lines: &[&'a str]) -> Vec<&'a str> {
        let mut stopped: Option<String> = None;
        let mut acted = Vec::new();
        for line in lines {
            if let Some(token) = &stopped {
                if *line == format!("::{token}::") {
                    stopped = None;
                }
                continue;
            }
            if let Some(token) = line.strip_prefix("::stop-commands::") {
                stopped = Some(token.to_owned());
            } else if line.starts_with("::") {
                acted.push(*line);
            }
        }
        acted
    }

    #[test]
    fn output_inside_the_region_is_never_read_as_a_command_and_what_follows_it_is() {
        covers!("QA-093");
        let token = token();
        let (stop, resume) = (stop_line(&token), resume_line(&token));
        assert_eq!(stop, format!("::stop-commands::{token}"));
        assert_eq!(resume, format!("::{token}::"));
        // A test that tries to stop the commands itself, or to write one.
        let lines = [
            "::error title=before::read",
            stop.as_str(),
            "::stop-commands::guess",
            "::error title=from a test::not read",
            "::guess::",
            "::add-mask::not read",
            resume.as_str(),
            "::error title=cargo xtask ci: tests failed::read",
        ];
        assert_eq!(
            acted_on(&lines),
            [
                "::error title=before::read",
                "::error title=cargo xtask ci: tests failed::read"
            ]
        );
        // Without the region, the test's own stop would swallow the annotation after it.
        let unframed = [
            "::stop-commands::guess",
            "::error title=cargo xtask ci: tests failed::lost",
        ];
        assert_eq!(acted_on(&unframed), Vec::<&str>::new());
    }

    #[test]
    fn each_token_is_long_hexadecimal_and_new() {
        covers!("QA-093");
        let first = token();
        let second = token();
        assert_eq!(first.len(), 32);
        assert!(
            first.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{first}"
        );
        assert_ne!(first, second);
    }

    #[test]
    fn a_region_opens_only_in_a_workflow_and_never_inside_another() {
        covers!("QA-093");
        assert!(!CommandsOff::start_if(false).is_open());
        let outer = CommandsOff::start_if(true);
        assert!(outer.is_open());
        assert!(!CommandsOff::start_if(true).is_open());
        drop(outer);
        let again = CommandsOff::start_if(true);
        assert!(again.is_open());
    }
}
