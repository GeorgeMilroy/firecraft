//! Running cargo and other tools from the workspace root.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

/// Runs `cargo <args>` with inherited output and fails unless it exits successfully.
pub fn cargo(args: &[&str]) -> Result<(), String> {
    let rendered = format!("cargo {}", args.join(" "));
    let status = cargo_command(args)?
        .status()
        .map_err(|error| format!("could not start `{rendered}`: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`{rendered}` failed ({status})"))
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
