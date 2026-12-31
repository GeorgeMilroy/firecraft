//! The command line: what can be asked, and the words for it (all through `tr!`, PRD-018).
//!
//! ```text
//! firecraft-cli commands list [--json]
//! firecraft-cli run <command id> [--params <json> | --params-file <path or ->] [--confirm <text>]...
//!                   [--answer <keep|decline|replace|keep_held>]
//! firecraft-cli --version
//! ```
//!
//! `clap` parses; its own English (help headings, usage lines, error messages) is replaced: the
//! help template, headings and usage lines are given here through `tr!`, and a parse error is
//! described by [`describe_error`] in translated words. clap's own rendering of an error is never
//! printed: it would repeat the user's input verbatim, control characters included. Whatever is
//! quoted from the command line passes through [`output::printable`](crate::output::printable).

use std::ffi::OsString;
use std::path::PathBuf;

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Arg, ArgAction, ArgGroup, Command};
use firecraft_i18n::tr;

use crate::output::printable;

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
        /// The confirmations a command asks for (SEC-124, SEC-131), one `--confirm` each, such as
        /// the connection's name, the record family's name for `data.clear` or the word `erase`
        /// for `data.erase_all`; the help of `--confirm` names the text of each command.
        confirm: Vec<String>,
        /// The answer to the decision a Google sign-in leaves, given in the same run (CON-132):
        /// one of [`ANSWERS`].
        answer: Option<String>,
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
    /// Standard input, named by `--params-file -`.
    Stdin,
}

/// The answers `--answer` takes: those of `connections.answer_sign_in`.
pub const ANSWERS: [&str; 4] = ["keep", "decline", "replace", "keep_held"];

/// What parsing produced instead of a request.
#[derive(Debug)]
pub enum NotARequest {
    /// `--help` was asked for: this is the text to print.
    Help(String),
    /// The command line is not valid: this is what to tell the user.
    Invalid(Usage),
}

/// What to tell the user of an invalid command line, in translated words. Only this module makes
/// one, and it quotes the command line through [`printable`] alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage(String);

impl Usage {
    /// The text to print.
    pub fn as_str(&self) -> &str {
        &self.0
    }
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
                if path.as_os_str() == "-" {
                    ParamsSource::Stdin
                } else {
                    ParamsSource::File(path.clone())
                }
            } else {
                ParamsSource::Empty
            };
            let confirm = run
                .get_many::<String>("confirm")
                .map(|given| given.cloned().collect())
                .unwrap_or_default();
            let answer = run.get_one::<String>("answer").cloned();
            Ok(Request::Run {
                id,
                params,
                confirm,
                answer,
            })
        }
        _ => Err(NotARequest::Invalid(missing_what_to_do())),
    }
}

fn missing_what_to_do() -> Usage {
    with_hint(&tr!(
        "Say what to do: \"commands list\", or \"run\" with a command ID."
    ))
}

fn with_hint(problem: &str) -> Usage {
    Usage(tr!(
        "{problem}\nRun \"firecraft-cli --help\" to see how to use it.",
        problem = problem
    ))
}

/// A parse error in translated words. The argument the user typed is quoted when `clap` names it.
fn describe_error(error: &clap::Error) -> Usage {
    // Every quotation of the command line goes through `printable`.
    let context = |kind: ContextKind| {
        let text = match error.get(kind) {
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
        text.map(|text| printable(&text))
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
        .override_usage(tr!("firecraft-cli [OPTIONS] <COMMAND>"))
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
                .override_usage(tr!("firecraft-cli commands <COMMAND>"))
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
                        .override_usage(tr!("firecraft-cli commands list [--json]"))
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
                .override_usage(tr!(
                    "firecraft-cli run <COMMAND_ID> [--params <JSON> | --params-file <PATH>] \
                     [--confirm <TEXT>]... [--answer <ANSWER>]"
                ))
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
                        .help(tr!(
                            "A file holding the parameters as JSON; - reads standard input"
                        )),
                )
                .group(ArgGroup::new("parameters").args(["params", "params-file"]))
                .arg(
                    Arg::new("confirm")
                        .long("confirm")
                        .value_name(tr!("TEXT"))
                        .action(ArgAction::Append)
                        .help(tr!(
                            "Confirms a command that asks for it, with the text it expects: the \
                             connection's name for connections.remove, for \
                             connections.remove_credential given a connection and for \
                             connections.set_credential when it asks; for \
                             connections.remove_credential given an account, the account's \
                             address as shown, or the credential's ID when Google gave no \
                             address; the record family's name for data.clear; the word erase \
                             for data.erase_all; the word remove for \
                             vault.passphrase.remove; the location's full path for \
                             connections.confirm_gcloud_location; the client's name for \
                             connections.google_client.remove; usage_history for \
                             usage.history.clear; the view's name for data_views.delete; the \
                             saved query's name for firestore.queries.delete; the folder for \
                             firestore.query_folders.delete; the entry's number for \
                             firestore.history.delete; the connection's name, or query_history \
                             without one, for firestore.history.clear; the \
                             connection's name for connections.update when it changes the \
                             environment tag or read-only, or turns on automatic counts on a \
                             Production connection; the bucket's name or the instance's host \
                             for connections.resources.add; the resource's name for \
                             connections.resources.remove and \
                             connections.read_only_marks.set when a read-only mark goes; the \
                             setting's key for settings.set \
                             and settings.reset, for each change that weakens a protection; \
                             a number of items not less than safety.large_read_items for a \
                             large read, which then reads no more than that many, and for a \
                             change that reads that many first, the number it reads; activity \
                             for activity.clear; the document's path for a change that deletes, \
                             replaces or removes something in one document, the number of \
                             documents for one of several or for more than \
                             safety.production_confirm_items on a Production connection, and \
                             the project's ID for such a \
                             change of several on a Production connection, and beside it \
                             not_undoable for a change that cannot be undone. \
                             Give it once for each text, twice for a number that is asked \
                             for twice. A refusal says which text it expects"
                        )),
                )
                .arg(
                    Arg::new("answer")
                        .long("answer")
                        .value_name(tr!("ANSWER"))
                        .value_parser(ANSWERS)
                        .hide_possible_values(true)
                        .help(tr!(
                            "Answers the decision a Google sign-in leaves, in the same run: keep \
                             or decline a new account, replace or keep_held for an account held. \
                             Only for connections.add_google and connections.grant_scopes"
                        )),
                ),
        )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::{NotARequest, ParamsSource, Request, command, parse};
    use firecraft_engine::commands::data::DataFamily;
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
                params: ParamsSource::Empty,
                confirm: Vec::new(),
                answer: None
            }
        );
        assert_eq!(
            parse(args(&["run", "app.info", "--params", "{}"])).unwrap(),
            Request::Run {
                id: String::from("app.info"),
                params: ParamsSource::Text(String::from("{}")),
                confirm: Vec::new(),
                answer: None
            }
        );
        assert_eq!(
            parse(args(&["run", "x.y", "--params-file", "p.json"])).unwrap(),
            Request::Run {
                id: String::from("x.y"),
                params: ParamsSource::File(PathBuf::from("p.json")),
                confirm: Vec::new(),
                answer: None
            }
        );
        assert_eq!(
            parse(args(&["run", "x.y", "--params-file", "-"])).unwrap(),
            Request::Run {
                id: String::from("x.y"),
                params: ParamsSource::Stdin,
                confirm: Vec::new(),
                answer: None
            }
        );
        assert_eq!(
            parse(args(&["run", "data.erase_all", "--confirm", "erase"])).unwrap(),
            Request::Run {
                id: String::from("data.erase_all"),
                params: ParamsSource::Empty,
                confirm: vec![String::from("erase")],
                answer: None
            }
        );
        for answer in super::ANSWERS {
            assert_eq!(
                parse(args(&["run", "connections.add_google", "--answer", answer])).unwrap(),
                Request::Run {
                    id: String::from("connections.add_google"),
                    params: ParamsSource::Empty,
                    confirm: Vec::new(),
                    answer: Some(answer.to_owned())
                }
            );
        }
        assert_eq!(parse(args(&["--version"])).unwrap(), Request::Version);
    }

    #[test]
    fn a_mistake_quotes_the_command_line_without_its_control_characters() {
        covers!("ARC-035");
        for line in [
            &["--x\u{1b}[31mRED\u{1b}]0;title\u{7}"][..],
            &["evil\nline2\u{1b}[2J"],
            &["commands", "\u{1b}]0;title\u{7}"],
            &["commands", "list", "\u{1b}[31m\r"],
            &["run", "a.b", "--\u{9b}31m"],
            &["--version", "\u{1b}[2J"],
        ] {
            let Err(NotARequest::Invalid(usage)) = parse(args(line)) else {
                panic!("{line:?}");
            };
            let text = usage.as_str();
            assert!(
                !text.chars().any(|c| c.is_control() && c != '\n'),
                "{line:?}: {text:?}"
            );
            assert_eq!(text.lines().count(), 2, "{line:?}: {text:?}");
        }
    }

    #[test]
    fn the_help_and_its_usage_lines_are_translated() {
        covers!("PRD-018");
        let pseudo = firecraft_i18n::language("en-XA").expect("the `pseudo` feature is on");
        for line in [
            &["--help"][..],
            &["run", "--help"],
            &["commands", "list", "--help"],
        ] {
            let help = |language| {
                firecraft_i18n::with_language(language, || match parse(args(line)) {
                    Err(NotARequest::Help(text)) => text,
                    other => panic!("{other:?}"),
                })
            };
            let english = help(firecraft_i18n::Language::ENGLISH);
            let translated = help(pseudo);
            assert!(english.contains("Usage: firecraft-cli"), "{english}");
            // The usage line, its placeholders and the program name in it are all translated
            // text, so none of their English survives in the pseudo-language.
            for word in ["Usage", "OPTIONS", "COMMAND", "firecraft-cli", "PATH"] {
                assert!(!translated.contains(word), "{word} in {translated}");
            }
        }
    }

    fn registry() -> firecraft_engine::Registry {
        firecraft_engine::commands::registry(firecraft_engine::About {
            build: firecraft_engine::BuildInfo::this_build(),
            platform: firecraft_platform_native::PLATFORM,
            capabilities: firecraft_platform_native::capabilities(),
        })
        .unwrap()
    }

    /// The help of `--confirm` names every command of the registry that requires a
    /// confirmation, so that a new one fails here until the help says what text it expects, and
    /// says that a refusal names it (SEC-124). The list is the registry's own.
    #[test]
    fn the_help_of_confirm_names_every_command_that_requires_a_confirmation() {
        covers!("SEC-124");
        let registry = registry();
        let help = match parse(args(&["run", "--help"])) {
            Err(NotARequest::Help(text)) => text,
            other => panic!("{other:?}"),
        };
        // The help may wrap its lines; a command ID holds no space, so it is never split.
        let words: Vec<&str> = help
            .split_whitespace()
            .map(|word| word.trim_end_matches([',', ';', '.']))
            .collect();
        let required: Vec<&str> = registry
            .specs()
            .filter(|spec| spec.meta().confirm == firecraft_model::Confirm::Required)
            .map(|spec| spec.id().as_str())
            .collect();
        assert!(required.contains(&"data.erase_all"), "{required:?}");
        for id in &required {
            assert!(
                words.contains(id),
                "the help of --confirm does not name {id}: {help}"
            );
        }
        let flat = words.join(" ");
        assert!(
            flat.contains("A refusal says which text it expects"),
            "{help}"
        );
    }

    /// The commands that name a confirmation of their own, always or only sometimes, as the engine's
    /// source has them: the registry knows only those that always do. A command that asks from its
    /// body, as those that change documents do by what they change, is not among them.
    fn asking() -> BTreeSet<String> {
        let commands = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/engine/src/commands"
        );
        let mut folders = vec![PathBuf::from(commands)];
        let mut asking = BTreeSet::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let source = std::fs::read_to_string(&path).unwrap();
                for part in source.split("\nimpl Command for ").skip(1) {
                    let body = part.split("\n}\n").next().unwrap_or_default();
                    let asks = ["fn confirmation<", "fn confirmations<"];
                    // One that takes the description of another is the same command.
                    if !asks.iter().any(|asks| body.contains(asks)) || body.contains("::META;") {
                        continue;
                    }
                    // Its description comes first, and its ID first in that.
                    let id = body.split("text!(\"").nth(1).unwrap_or_default();
                    asking.insert(id.split('"').next().unwrap_or_default().to_owned());
                }
            }
        }
        asking
    }

    /// Commands that name a confirmation and are not in the guide's table of commands, nor in the
    /// help, each with the reason.
    const NOT_IN_THE_TABLE: [(&str, &str); 6] = [
        ("activity.look_up", LARGE_READ),
        ("firestore.documents.list", LARGE_READ),
        ("firestore.documents.query", LARGE_READ),
        ("firestore.queries.run", LARGE_READ),
        ("firestore.queries.run_many", LARGE_READ),
        (
            "connections.answer_gcloud",
            "its decision ends with the run of the command line that was asked",
        ),
    ];
    const LARGE_READ: &str = "a large read, of which the guide speaks below its tables";

    /// The guide's table of confirmations names every command that requires one and the same commands
    /// as the help of `--confirm`, no command that does not exist, and every kind of data that
    /// `data.clear` takes. Those that ask only sometimes are not in the registry: the ones that name
    /// their confirmation apart ([`asking`]) are read from the engine's source, and each is in the
    /// table or has a reason not to be. One that asks from its body is not noticed when it is missing.
    #[test]
    fn the_guide_and_the_help_name_the_same_commands_that_ask_for_a_confirmation() {
        covers!("SEC-124");
        let registry = registry();
        let guide = include_str!("../../../docs/guide/command-line.md");
        let rows: Vec<&str> = guide
            .lines()
            .skip_while(|line| *line != "| Command | Text for `--confirm` |")
            .skip(2)
            .take_while(|line| line.starts_with('|'))
            .collect();
        // What stands in backquotes in one cell of a row.
        let quoted = |row: &'static str, cell: usize| -> BTreeSet<&'static str> {
            let cell = row.split('|').nth(cell).unwrap_or_default();
            cell.split('`').skip(1).step_by(2).collect()
        };
        let named: BTreeSet<&str> = rows.iter().flat_map(|row| quoted(row, 1)).collect();
        let known: BTreeSet<&str> = registry.specs().map(|spec| spec.id().as_str()).collect();
        let unknown: Vec<_> = named.difference(&known).collect();
        assert!(unknown.is_empty(), "no such command: {unknown:?}");
        for spec in registry.specs() {
            let id = spec.id().as_str();
            let required = spec.meta().confirm == firecraft_model::Confirm::Required;
            assert!(!required || named.contains(id), "the guide leaves out {id}");
        }
        let asking = asking();
        for spec in registry.specs() {
            let id = spec.id().as_str();
            let required = spec.meta().confirm == firecraft_model::Confirm::Required;
            assert!(!required || asking.contains(id), "not read: {id}");
        }
        for id in &asking {
            let id = id.as_str();
            assert!(known.contains(id), "read, and no command: {id:?}");
            let reason = NOT_IN_THE_TABLE.iter().find(|(other, _)| *other == id);
            assert_ne!(
                named.contains(id),
                reason.is_some(),
                "{id} asks: either the guide and the help name it, or a reason is given: {reason:?}"
            );
        }
        for (id, reason) in NOT_IN_THE_TABLE {
            assert!(asking.contains(id), "{id} asks no more: {reason}");
        }

        let command = command();
        let run = command.find_subcommand("run").unwrap();
        let confirm = run.get_arguments().find(|arg| arg.get_id() == "confirm");
        let help = confirm.unwrap().get_help().unwrap().to_string();
        let words = help.split_whitespace();
        let in_help: BTreeSet<&str> = words
            .map(|word| word.trim_end_matches([',', ';', '.']))
            .filter(|word| known.contains(word))
            .collect();
        assert_eq!(named, in_help, "the guide, then the help");

        let clears = rows.iter().find(|row| row.contains("`data.clear`"));
        let kinds: BTreeSet<&str> = DataFamily::ALL
            .into_iter()
            .chain([DataFamily::PremigrationCopy])
            .map(|family| family.id().as_str())
            .collect();
        assert_eq!(quoted(clears.unwrap(), 2), kinds);
    }

    #[test]
    fn mistakes_are_described_in_the_clis_own_words() {
        covers!("ARC-035", "PRD-018");
        let invalid = |line: &[&str]| match parse(args(line)) {
            Err(NotARequest::Invalid(usage)) => usage.as_str().to_owned(),
            other => panic!("{other:?}"),
        };
        assert!(invalid(&["--colour"]).starts_with("Unknown option --colour."));
        assert!(invalid(&["launch"]).starts_with("Unknown command launch."));
        assert!(invalid(&[]).starts_with("Say what to do"));
        assert!(invalid(&["run"]).starts_with("Missing"));
        let both = invalid(&["run", "a.b", "--params", "{}", "--params-file", "p"]);
        assert!(both.contains("cannot be used with"), "{both}");
        assert!(both.ends_with("Run \"firecraft-cli --help\" to see how to use it."));
        // CON-132: an answer that no decision takes is a mistake of the command line.
        assert!(
            invalid(&["run", "connections.add_google", "--answer", "maybe"])
                .starts_with("The value given for --answer"),
        );
        match parse(args(&["--help"])) {
            Err(NotARequest::Help(text)) => {
                assert!(text.contains("Usage: firecraft-cli"), "{text}");
                assert!(text.contains("Show this help"), "{text}");
            }
            other => panic!("{other:?}"),
        }
    }
}
