//! What the command line asks for, and the codes the process ends with.

use firecraft_model::{Level, Record, StaticText, text};

/// The exit codes of the table in the crate's documentation. Those of the self-test's verdicts are
/// [`crate::self_test::Verdict::exit_code`].
pub mod exit {
    pub const FAILED: u8 = 1;
    pub const USAGE: u8 = 2;
    /// `--self-test`: the window closed before the test decided.
    pub const NO_VERDICT: u8 = 15;
    /// `--self-test`: a check beyond the renderer failed.
    pub const SYSTEM_CHECK: u8 = 16;
    /// `EX_UNAVAILABLE` of BSD's `sysexits.h`: a service the program needs is not available.
    pub const UNAVAILABLE: u8 = 69;
}

/// How the app was asked to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The usual window.
    Window,
    /// `--self-test`.
    SelfTest,
}

impl Mode {
    /// The mode named by the command line, or what is wrong with it.
    pub fn from_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Self, Usage> {
        let mode = match args.next() {
            None => Self::Window,
            Some(arg) if arg == "--self-test" => Self::SelfTest,
            Some(_) => return Err(Usage::UnknownArgument),
        };
        match args.next() {
            None => Ok(mode),
            Some(_) => Err(Usage::TooManyArguments),
        }
    }
}

/// What is wrong with a command line that is not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Usage {
    /// The first argument is not `--self-test`.
    UnknownArgument,
    /// More than one argument.
    TooManyArguments,
}

impl Usage {
    /// The record that says what was wrong and what is accepted. It never holds the argument:
    /// the log takes text written in the source only (ARC-081), and the release build on Windows
    /// has no console to print to, so the log is where the reason goes.
    pub fn record(self, usage: StaticText) -> Record {
        let reason = match self {
            Self::UnknownArgument => text!("unknown_argument"),
            Self::TooManyArguments => text!("more_than_one_argument"),
        };
        Record::new(Level::Error, text!("the command line is not valid"))
            .with_fact(text!("reason"), reason)
            .with_fact(text!("usage"), usage)
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, Usage};
    use firecraft_model::text;
    use firecraft_testkit::covers;
    use std::ffi::OsString;

    fn mode(args: &[&str]) -> Result<Mode, Usage> {
        Mode::from_args(args.iter().map(OsString::from))
    }

    #[test]
    fn the_command_line_names_a_mode_or_says_what_is_wrong() {
        covers!("ARC-080");
        assert_eq!(mode(&[]), Ok(Mode::Window));
        assert_eq!(mode(&["--self-test"]), Ok(Mode::SelfTest));
        assert_eq!(mode(&["--selftest"]), Err(Usage::UnknownArgument));
        assert_eq!(mode(&["--self-test", "x"]), Err(Usage::TooManyArguments));
        assert_eq!(
            Usage::UnknownArgument
                .record(text!("firecraft [--self-test]"))
                .to_string(),
            "ERROR the command line is not valid reason=unknown_argument usage=firecraft \
             [--self-test]"
        );
        assert_eq!(
            Usage::TooManyArguments
                .record(text!("firecraft [--self-test]"))
                .to_string(),
            "ERROR the command line is not valid reason=more_than_one_argument \
             usage=firecraft [--self-test]"
        );
    }
}
