//! Running cargo and other tools from the workspace root.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead as _, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};

use crate::annotations::{self, Kept};

/// The workspace root: the parent of this crate's directory.
pub fn workspace_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| String::from("cannot find the workspace root above the xtask crate"))
}

/// A `cargo` command that runs in the workspace root.
///
/// Uses the cargo that started this program when there is one, so that every check runs with the
/// same toolchain.
pub fn cargo_command(args: &[&str]) -> Result<Command, String> {
    let program = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let mut command = Command::new(program);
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
    let rendered = format!("cargo {}", args.join(" "));
    let mut command = cargo_command(args)?;
    command.envs(env.iter().copied());
    let (status, diagnostics) = if annotations::in_a_workflow() {
        pass_through(command)
    } else {
        inherit(command)
    }
    .map_err(|error| format!("could not start `{rendered}`: {error}"))?;
    if status.success() {
        return Ok(());
    }
    let mut message = format!("`{rendered}` failed ({status})");
    for line in diagnostics {
        message.push('\n');
        message.push_str(&line);
    }
    Err(message)
}

fn inherit(mut command: Command) -> std::io::Result<(ExitStatus, Vec<String>)> {
    Ok((command.status()?, Vec::new()))
}

/// Runs `command`, copies each line of its output to this program's own output as it arrives,
/// and returns its exit status with the diagnostic lines it printed.
fn pass_through(mut command: Command) -> std::io::Result<(ExitStatus, Vec<String>)> {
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
        std::thread::spawn(move || copy_lines(pipe, std::io::stderr(), &kept))
    });
    let status = child.wait()?;
    for thread in [out, err].into_iter().flatten() {
        // A copying thread that failed only loses output; the exit status still decides.
        let _ = thread.join();
    }
    let lines = kept.lock().map(|kept| kept.lines()).unwrap_or_default();
    Ok((status, lines))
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
    let rendered = format!("cargo {}", args.join(" "));
    let output = cargo_command(args)?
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
    let output = Command::new("git")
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
