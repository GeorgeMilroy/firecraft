//! The command line: what can be asked, and the words for it (all through `tr!`, PRD-018).
//!
//! ```text
//! firecraft-cli commands list [--json]
//! firecraft-cli run <command id> [--params <json> | --params-file <path>]
//! firecraft-cli --version
//! ```
//!
//! `clap` parses; its own English (help headings, error messages) is replaced: the help template
//! and headings are given here through `tr!`, and a parse error is described by
//! [`describe_error`] in translated words.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Arg, ArgAction, ArgGroup, Command};
use firecraft_i18n::tr;

/// What the command line asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// List the registered commands, as a table or as JSON.
    List {
        /// Print JSON instead of a table.
        json: bool,
    },
    /// Invoke a command.
    Run {
        /// The command ID as typed.
        id: String,
        /// Where its parameters come from.
        params: ParamsSource,
    },
    /// Print the version facts of `app.info`.
    Version,
}

/// Where a command's JSON parameters come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParamsSource {
    /// None given: `{}`.
    Empty,
    /// The text of `--params`.
    Text(String),
    /// The file named by `--params-file`.
    File(PathBuf),
}

/// What parsing produced instead of a request.
#[derive(Debug)]
pub enum NotARequest {
    /// `--help` was asked for: this is the text to print.
    Help(String),
    /// The command line is not valid: this is what to tell the user.
    Invalid(String),
}

/// Parses the command line (`args` includes the program name).
///
/// # Errors
///
/// [`NotARequest`] when the user asked for help or the command line is not valid.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Request, NotARequest> {
    let matches = command().try_get_matches_from(args).map_err(|error| {
        if matches!(
            error.kind(),
            ErrorKind::DisplayHelp | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        ) {
            NotARequest::Help(error.render().to_string())
        } else {
            NotARequest::Invalid(describe_error(&error))
        }
    })?;
    if matches.get_flag("version") {
        return Ok(Request::Version);
    }
    match matches.subcommand() {
        Some(("commands", commands)) => match commands.subcommand() {
            Some(("list", list)) => Ok(Request::List {
                json: list.get_flag("json"),
            }),
            _ => Err(NotARequest::Invalid(missing_what_to_do())),
        },
        Some(("run", run)) => {
            let id = run.get_one::<String>("id").cloned().unwrap_or_default();
            let params = if let Some(text) = run.get_one::<String>("params") {
                ParamsSource::Text(text.clone())
            } else if let Some(path) = run.get_one::<PathBuf>("params-file") {
                ParamsSource::File(path.clone())
            } else {
                ParamsSource::Empty
            };
            Ok(Request::Run { id, params })
        }
        _ => Err(NotARequest::Invalid(missing_what_to_do())),
    }
}

fn missing_what_to_do() -> String {
    with_hint(&tr!(
        "Say what to do: \"commands list\", or \"run\" with a command ID."
    ))
}

fn with_hint(problem: &str) -> String {
    tr!(
        "{problem}\nRun \"firecraft-cli --help\" to see how to use it.",
        problem = problem
    )
}

/// A parse error in translated words. The argument the user typed is quoted when `clap` names it.
fn describe_error(error: &clap::Error) -> String {
    let context = |kind: ContextKind| match error.get(kind) {
        Some(ContextValue::String(text)) => Some(text.clone()),
        Some(ContextValue::Strings(texts)) => Some(texts.join(", ")),
        Some(ContextValue::StyledStr(text)) => Some(text.to_string()),
        Some(ContextValue::StyledStrs(texts)) => Some(
            texts
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        ),
        _ => None,
    };
    let problem = match error.kind() {
        ErrorKind::UnknownArgument => match context(ContextKind::InvalidArg) {
            Some(argument) => tr!("Unknown option {argument}.", argument = argument),
            None => tr!("Unknown option."),
        },
        ErrorKind::InvalidSubcommand => match context(ContextKind::InvalidSubcommand) {
            Some(name) => tr!("Unknown command {name}.", name = name),
            None => tr!("Unknown command."),
        },
        ErrorKind::MissingRequiredArgument => match context(ContextKind::InvalidArg) {
            Some(arguments) => tr!("Missing {arguments}.", arguments = arguments),
            None => tr!("Something required is missing."),
        },
        ErrorKind::ArgumentConflict => match (
            context(ContextKind::InvalidArg),
            context(ContextKind::PriorArg),
        ) {
            (Some(argument), Some(other)) => tr!(
                "{argument} cannot be used with {other}.",
                argument = argument,
                other = other
            ),
            _ => tr!("Two options that cannot be used together were given."),
        },
        ErrorKind::MissingSubcommand => return missing_what_to_do(),
        ErrorKind::InvalidValue
        | ErrorKind::NoEquals
        | ErrorKind::ValueValidation
        | ErrorKind::TooManyValues
        | ErrorKind::TooFewValues
        | ErrorKind::WrongNumberOfValues => match context(ContextKind::InvalidArg) {
            Some(argument) => tr!(
                "The value given for {argument} is not valid.",
                argument = argument
            ),
            None => tr!("A value is not valid."),
        },
        _ => tr!("The command line is not valid."),
    };
    with_hint(&problem)
}

/// The command-line grammar, with every text through `tr!`.
fn command() -> Command {
    let help = || {
        Arg::new("help")
            .short('h')
            .long("help")
            .action(ArgAction::Help)
            .help(tr!("Show this help"))
    };
    Command::new("firecraft-cli")
        .bin_name("firecraft-cli")
        .subcommand_value_name(tr!("COMMAND"))
        .about(tr!(
            "FireCraft without its window: list commands and run them with JSON parameters."
        ))
        .help_template(tr!(
            "{{about-with-newline}}\nUsage: {{usage}}\n\n{{all-args}}"
        ))
        .subcommand_help_heading(tr!("Commands"))
        .next_help_heading(tr!("Options"))
        .disable_help_flag(true)
        .disable_version_flag(true)
        .disable_help_subcommand(true)
        .arg(help())
        .arg(
            Arg::new("version")
                .short('V')
                .long("version")
                .action(ArgAction::SetTrue)
                .help(tr!(
                    "Show the version, commit and build date, and the platform"
                )),
        )
        .subcommand(
            Command::new("commands")
                .about(tr!("Work with the registered commands"))
                .help_template(tr!(
                    "{{about-with-newline}}\nUsage: {{usage}}\n\n{{all-args}}"
                ))
                .subcommand_help_heading(tr!("Commands"))
                .next_help_heading(tr!("Options"))
                .disable_help_flag(true)
                .disable_help_subcommand(true)
                .arg(help())
                .subcommand(
                    Command::new("list")
                        .about(tr!("List every command with its effect and how it runs"))
                        .help_template(tr!(
                            "{{about-with-newline}}\nUsage: {{usage}}\n\n{{all-args}}"
                        ))
                        .next_help_heading(tr!("Options"))
                        .disable_help_flag(true)
                        .arg(help())
                        .arg(
                            Arg::new("json")
                                .long("json")
                                .action(ArgAction::SetTrue)
                                .help(tr!(
                                    "Print JSON, with the parameter and result schemas of each command"
                                )),
                        ),
                ),
        )
        .subcommand(
            Command::new("run")
                .about(tr!("Run a command and print its result as JSON"))
                .help_template(tr!(
                    "{{about-with-newline}}\nUsage: {{usage}}\n\n{{all-args}}"
                ))
                .next_help_heading(tr!("Options"))
                .disable_help_flag(true)
                .arg(help())
                .arg(
                    Arg::new("id")
                        .value_name(tr!("COMMAND_ID"))
                        .required(true)
                        .help_heading(tr!("Arguments"))
                        .help(tr!("The ID of the command, such as app.info")),
                )
                .arg(
                    Arg::new("params")
                        .long("params")
                        .value_name(tr!("JSON"))
                        .help(tr!("The parameters as JSON text; {{}} when left out")),
                )
                .arg(
                    Arg::new("params-file")
                        .long("params-file")
                        .value_name(tr!("PATH"))
                        .value_parser(clap::value_parser!(PathBuf))
                        .help(tr!("A file holding the parameters as JSON")),
                )
                .group(ArgGroup::new("parameters").args(["params", "params-file"])),
        )
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::{NotARequest, ParamsSource, Request, command, parse};
    use firecraft_testkit::covers;

    fn args(line: &[&str]) -> Vec<OsString> {
        std::iter::once("firecraft-cli")
            .chain(line.iter().copied())
            .map(OsString::from)
            .collect()
    }

    #[test]
    fn the_grammar_is_consistent() {
        covers!("ARC-035");
        command().debug_assert();
    }

    #[test]
    fn requests_parse() {
        covers!("ARC-035");
        assert_eq!(
            parse(args(&["commands", "list"])).unwrap(),
            Request::List { json: false }
        );
        assert_eq!(
            parse(args(&["commands", "list", "--json"])).unwrap(),
            Request::List { json: true }
        );
        assert_eq!(
            parse(args(&["run", "app.info"])).unwrap(),
            Request::Run {
                id: String::from("app.info"),
                params: ParamsSource::Empty
            }
        );
        assert_eq!(
            parse(args(&["run", "app.info", "--params", "{}"])).unwrap(),
            Request::Run {
                id: String::from("app.info"),
                params: ParamsSource::Text(String::from("{}"))
            }
        );
        assert_eq!(
            parse(args(&["run", "x.y", "--params-file", "p.json"])).unwrap(),
            Request::Run {
                id: String::from("x.y"),
                params: ParamsSource::File(PathBuf::from("p.json"))
            }
        );
        assert_eq!(parse(args(&["--version"])).unwrap(), Request::Version);
    }

    #[test]
    fn mistakes_are_described_in_the_clis_own_words() {
        covers!("ARC-035", "PRD-018");
        let invalid = |line: &[&str]| match parse(args(line)) {
            Err(NotARequest::Invalid(text)) => text,
            other => panic!("{other:?}"),
        };
        assert!(invalid(&["--colour"]).starts_with("Unknown option --colour."));
        assert!(invalid(&["launch"]).starts_with("Unknown command launch."));
        assert!(invalid(&[]).starts_with("Say what to do"));
        assert!(invalid(&["run"]).starts_with("Missing"));
        let both = invalid(&["run", "a.b", "--params", "{}", "--params-file", "p"]);
        assert!(both.contains("cannot be used with"), "{both}");
        assert!(both.ends_with("Run \"firecraft-cli --help\" to see how to use it."));
        match parse(args(&["--help"])) {
            Err(NotARequest::Help(text)) => {
                assert!(text.contains("Usage: firecraft-cli"), "{text}");
                assert!(text.contains("Show this help"), "{text}");
            }
            other => panic!("{other:?}"),
        }
    }
}
