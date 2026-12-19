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
