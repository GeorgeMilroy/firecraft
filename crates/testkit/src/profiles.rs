//! Programs that a test ends, under coverage measurement (QA-069).
//!
//! An instrumented program writes its profile as it exits. One that is ended just then leaves part
//! of a file, and one such file is enough for the profiles of the whole run not to be merged.
//! So a program that a test, or the code it tests, ends by force writes its profile to
//! [`NOWHERE`]: what it covered up to then was never counted. One that ends by itself, or by an
//! interrupt that it handles, keeps its profile.

use std::ffi::OsString;
use std::process::Command;

/// The variable that says where an instrumented program writes its profile.
pub const VARIABLE: &str = "LLVM_PROFILE_FILE";

/// Where what is written is gone: the null device.
pub const NOWHERE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

/// What [`VARIABLE`] held, for a program that started itself again without a profile.
const GIVEN: &str = "FIRECRAFT_TEST_GIVEN_PROFILE_FILE";

/// Has the program of `command` leave no profile. For each program that a test may kill.
pub fn leaves_none(command: &mut Command) -> &mut Command {
    command.env(VARIABLE, NOWHERE)
}

/// Replaces this program with itself, leaving no profile, when it was started to write one: for a
/// stand-in that the code under test starts and ends, whose environment no test can choose. The
/// process stays the same one, with its ID, its group and its streams, and what it was given
/// is still known ([`given`]).
///
/// Windows cannot replace a program, so there it does nothing: coverage is measured on Linux.
///
/// # Errors
///
/// The program could not be started again.
pub fn leave_none() -> std::io::Result<()> {
    #[cfg(unix)]
    if let Some(file) = std::env::var_os(VARIABLE).filter(|file| file != NOWHERE) {
        use std::os::unix::process::CommandExt as _;
        #[expect(
            clippy::disallowed_methods,
            reason = "a stand-in of the tests goes on as itself, with another environment"
        )]
        let mut command = Command::new(std::env::current_exe()?);
        command.args(std::env::args_os().skip(1)).env(GIVEN, file);
        return Err(leaves_none(&mut command).exec());
    }
    Ok(())
}

/// `environment`, that of a program which called [`leave_none`], as it was given to the program.
#[must_use]
pub fn given(environment: Vec<(OsString, OsString)>) -> Vec<(OsString, OsString)> {
    let file = environment
        .iter()
        .find(|(name, _)| name == GIVEN)
        .map(|(_, file)| file.clone());
    let Some(file) = file else {
        return environment;
    };
    environment
        .into_iter()
        .filter(|(name, _)| name != GIVEN)
        .map(|(name, value)| {
            let value = if name == VARIABLE {
                file.clone()
            } else {
                value
            };
            (name, value)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{GIVEN, NOWHERE, VARIABLE, given, leaves_none};
    use crate::covers;
    use std::ffi::{OsStr, OsString};

    fn environment(variables: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        variables
            .iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect()
    }

    #[test]
    fn a_program_that_a_test_ends_leaves_no_profile() {
        covers!("QA-069");
        #[expect(clippy::disallowed_methods, reason = "the program is never started")]
        let mut command = std::process::Command::new("ended");
        command.env(VARIABLE, "merged-%p-%4m.profraw");
        let set: Vec<_> = leaves_none(&mut command).get_envs().collect();
        assert_eq!(set, [(OsStr::new(VARIABLE), Some(OsStr::new(NOWHERE)))]);
        // The null device takes what is written and keeps none of it.
        std::fs::write(NOWHERE, b"profile").unwrap();
        assert!(std::fs::read(NOWHERE).unwrap().is_empty());
    }

    #[test]
    fn what_a_program_was_given_is_known_after_it_started_itself_again() {
        covers!("QA-069");
        let first = environment(&[("PATH", "/bin"), (VARIABLE, "a-%p.profraw"), ("Z", "")]);
        let again = environment(&[
            ("PATH", "/bin"),
            (VARIABLE, NOWHERE),
            ("Z", ""),
            (GIVEN, "a-%p.profraw"),
        ]);
        assert_eq!(given(again), first);
        assert_eq!(given(first.clone()), first);
    }
}
