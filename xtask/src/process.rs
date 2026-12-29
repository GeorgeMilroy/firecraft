//! Running cargo and other tools from the workspace root.
//!
//! Every program started here runs without the environment variables that would change what the
//! gate proves ([`REMOVED_PREFIXES`], [`REMOVED_VARIABLES`]). What a check sets itself is set after
//! that, and arrives.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
/// - `CARGO_PROFILE_`: the settings of cargo's build profiles; without debug assertions, for one,
///   the tests that count what is read pass with nothing counted. `Cargo.toml` decides instead.
/// - `CARGO_LLVM_COV_TARGET_DIR`: the coverage tool would leave its profiles in another folder than
///   the one that is searched for empty ones (QA-069).
/// - `CARGO_BUILD_`: cargo's `[build]` settings, such as `CARGO_BUILD_RUSTFLAGS`, which can turn
///   every lint off, another compiler or target, or `CARGO_BUILD_BUILD_DIR`, a second folder that
///   the search for paths of this machine does not know (SEC-089).
/// - `TRUNK_`: the settings of the web build, which `Trunk.toml` decides.
pub const REMOVED_PREFIXES: &[&str] = &[
    "NEXTEST_",
    "PROPTEST_",
    "CARGO_ALIAS_",
    "CARGO_PROFILE_",
    "CARGO_LLVM_COV_TARGET_DIR",
    "CARGO_BUILD_",
    "TRUNK_",
];

/// The environment variables, by their whole name, that no program started here inherits either:
///
/// - `UPDATE_SNAPSHOTS`: a test would write the picture it draws over the committed one, and pass
///   (QA-065).
/// - The flags of the compiler and of rustdoc: `--cap-lints=allow` alone lets clippy pass over
///   everything it refuses.
/// - Clippy's own: another folder for `clippy.toml`, and further arguments.
/// - Another compiler, rustdoc or rustfmt, or a program around the compiler, each of which answers
///   for the tool that the row is about; and `RUSTC_BOOTSTRAP`, with which the pinned compiler
///   takes what only a nightly one does.
/// - `RUST_MIN_STACK`: with a larger stack a recursion that is too deep passes its test.
pub const REMOVED_VARIABLES: &[&str] = &[
    "UPDATE_SNAPSHOTS",
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTDOCFLAGS",
    "CLIPPY_CONF_DIR",
    "CLIPPY_ARGS",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTC_BOOTSTRAP",
    "RUSTDOC",
    "RUSTFMT",
    "RUST_MIN_STACK",
];

/// How the names end of the variables for one target, `CARGO_TARGET_<TARGET>_`, that are removed:
/// its compiler flags, and the program that its tests are started through.
const REMOVED_FOR_A_TARGET: &[&str] = &["_RUSTFLAGS", "_RUSTDOCFLAGS", "_RUNNER"];

/// Variables under [`REMOVED_PREFIXES`] that are kept all the same, because they change what a
/// debugger shows, how fast a build is or where it lies, and not what a check proves: how much
/// debug information the builds of the tests have, without which a machine that is short of memory
/// or disk space builds; how many programs build at once; whether builds are incremental; and the
/// folder that cargo builds in, which [`target_directory`] follows.
pub const KEPT_VARIABLES: &[&str] = &[
    "CARGO_PROFILE_DEV_DEBUG",
    "CARGO_PROFILE_TEST_DEBUG",
    "CARGO_BUILD_JOBS",
    "CARGO_BUILD_INCREMENTAL",
    TARGET_DIR_SETTING,
];

/// Cargo's setting `build.target-dir` as a variable, which `CARGO_TARGET_DIR` goes before.
const TARGET_DIR_SETTING: &str = "CARGO_BUILD_TARGET_DIR";

/// Whether the variable `name` is removed from the environment of every program started here.
pub fn removed_variable(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        // A name that is not Unicode is none of the variables above.
        return false;
    };
    // Windows' variable names ignore case, so a prefix in any case is the same variable there.
    let upper = name.to_ascii_uppercase();
    let named = REMOVED_VARIABLES.contains(&upper.as_str())
        || REMOVED_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(prefix))
        || (upper.starts_with("CARGO_TARGET_")
            && REMOVED_FOR_A_TARGET.iter().any(|end| upper.ends_with(end)));
    named && !KEPT_VARIABLES.contains(&upper.as_str())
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

/// The workspace root: the parent of this crate's directory.
pub fn workspace_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| String::from("cannot find the workspace root above the xtask crate"))
}

/// Cargo's target directory: `CARGO_TARGET_DIR`, or the setting `CARGO_BUILD_TARGET_DIR`, or
/// `target` in the workspace.
pub fn target_directory() -> Result<PathBuf, String> {
    let workspace = workspace_root()?;
    Ok(target_directory_of(&workspace, |name| {
        std::env::var_os(name)
    }))
}

/// The target directory of `workspace` in the environment that `variable` reads. Cargo is started
/// in the workspace root, so a relative one is taken from there.
fn target_directory_of(workspace: &Path, variable: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let named = variable("CARGO_TARGET_DIR").or_else(|| variable(TARGET_DIR_SETTING));
    workspace.join(named.unwrap_or_else(|| OsString::from("target")))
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

/// Runs `cargo <args>` with its output shown and fails unless it exits successfully. The output
/// is inherited, so that a terminal keeps its colors and progress display.
pub fn cargo(args: &[&str]) -> Result<(), String> {
    cargo_with_env(args, &[])
}

/// [`cargo`] with the environment variables `env` set for the command.
pub fn cargo_with_env(args: &[&str], env: &[(&str, &OsStr)]) -> Result<(), String> {
    let rendered = format!("cargo {}", args.join(" "));
    let status = cargo_command(args)?
        .envs(env.iter().copied())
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
    use super::{KEPT_VARIABLES, REMOVED_PREFIXES, REMOVED_VARIABLES, removed_variable};
    use firecraft_testkit::covers;
    use std::ffi::OsStr;

    #[test]
    fn the_variables_that_change_what_a_check_proves_never_reach_a_child() {
        covers!("QA-093", "QA-070", "QA-074", "QA-065", "SEC-088");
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
            "CARGO_PROFILE_DEV_DEBUG_ASSERTIONS",
            "CARGO_PROFILE_TEST_DEBUG_ASSERTIONS",
            "CARGO_PROFILE_DEV_OVERFLOW_CHECKS",
            "CARGO_PROFILE_DEV_PACKAGE_FIRECRAFT_UI_CORE_DEBUG_ASSERTIONS",
            "CARGO_PROFILE_RELEASE_WEB_OPT_LEVEL",
            "CARGO_LLVM_COV_TARGET_DIR",
            "UPDATE_SNAPSHOTS",
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_BUILD_RUSTFLAGS",
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS",
            "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS",
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER",
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTDOCFLAGS",
            "RUSTDOCFLAGS",
            "CARGO_ENCODED_RUSTDOCFLAGS",
            "CARGO_BUILD_RUSTDOCFLAGS",
            "CLIPPY_CONF_DIR",
            "CLIPPY_ARGS",
            "RUSTC",
            "RUSTC_WRAPPER",
            "RUSTC_WORKSPACE_WRAPPER",
            "RUSTC_BOOTSTRAP",
            "RUSTDOC",
            "RUSTFMT",
            "CARGO_BUILD_RUSTC",
            "CARGO_BUILD_RUSTC_WRAPPER",
            "CARGO_BUILD_TARGET",
            "CARGO_BUILD_WARNINGS",
            "CARGO_BUILD_BUILD_DIR",
            "RUST_MIN_STACK",
            "TRUNK_BUILD_RELEASE",
            // Windows' names ignore case.
            "nextest_retries",
            "RustFlags",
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
            "CARGO_PROFILE_DEV_DEBUG",
            "CARGO_PROFILE_TEST_DEBUG",
            "CARGO_BUILD_JOBS",
            "CARGO_BUILD_INCREMENTAL",
            "CARGO_BUILD_TARGET_DIR",
            "CARGO_INCREMENTAL",
            "CARGO_TARGET_DIR",
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER",
            "CARGO_HOME",
            // Rustup sets it for what it starts; the gate checks what it names.
            "RUSTUP_TOOLCHAIN",
        ] {
            assert!(!removed_variable(OsStr::new(name)), "{name}");
        }
        assert_eq!(
            REMOVED_PREFIXES,
            [
                "NEXTEST_",
                "PROPTEST_",
                "CARGO_ALIAS_",
                "CARGO_PROFILE_",
                "CARGO_LLVM_COV_TARGET_DIR",
                "CARGO_BUILD_",
                "TRUNK_"
            ]
        );
        assert_eq!(REMOVED_VARIABLES.len(), 14);
        assert_eq!(
            KEPT_VARIABLES,
            [
                "CARGO_PROFILE_DEV_DEBUG",
                "CARGO_PROFILE_TEST_DEBUG",
                "CARGO_BUILD_JOBS",
                "CARGO_BUILD_INCREMENTAL",
                "CARGO_BUILD_TARGET_DIR"
            ]
        );
    }

    /// Where the coverage profiles are searched, among others: the folder that cargo builds in.
    #[test]
    fn the_target_directory_is_the_one_that_cargo_is_told() {
        covers!("QA-069");
        let workspace = std::env::temp_dir().join("firecraft");
        let of = |set: &[(&str, &OsStr)]| {
            super::target_directory_of(&workspace, |name| {
                let named = set.iter().find(|(of, _)| *of == name);
                named.map(|(_, value)| value.to_os_string())
            })
        };
        let (own, setting) = ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR");
        let built = OsStr::new("built");
        let elsewhere = std::env::temp_dir().join("elsewhere");
        let away = elsewhere.as_os_str();
        assert_eq!(of(&[]), workspace.join("target"));
        for name in [own, setting] {
            assert_eq!(of(&[(name, built)]), workspace.join("built"), "{name}");
            assert_eq!(of(&[(name, away)]), elsewhere, "{name}");
        }
        assert_eq!(of(&[(setting, built), (own, away)]), elsewhere);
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
}
