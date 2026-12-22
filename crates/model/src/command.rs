//! The metadata that describes a command, as defined in section 6 of the architecture spec
//! (`docs/specs/002-architecture.md`): its identifier, its effect and how it runs.

use std::error::Error;
use std::fmt;
use std::str::FromStr;

/// The stable identifier of a command, such as `firestore.documents.query` (ARC-031).
///
/// The form is `<service>.<nouns>.<verb>`, or `<nouns>.<verb>` for a command that belongs to no
/// service (`connections.add_emulator`). Each segment is lower-case ASCII: it starts with a
/// letter, continues with letters and digits, and joins words with single underscores
/// (`auth.users.revoke_sessions`). A value of this type has always passed that check.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommandId(String);

impl CommandId {
    /// The fewest segments an identifier has: `<nouns>.<verb>`.
    pub const MIN_SEGMENTS: usize = 2;
    /// The most segments an identifier has: `<service>.<nouns>.<verb>`.
    pub const MAX_SEGMENTS: usize = 3;
    /// The longest identifier, in characters (all of which are ASCII, so also in bytes). It bounds
    /// what the CLI and automation clients can make the engine store and log.
    pub const MAX_LEN: usize = 64;

    /// Checks `id` and wraps it.
    ///
    /// # Errors
    ///
    /// Returns a [`CommandIdError`] naming the first rule that `id` breaks.
    pub fn new(id: impl Into<String>) -> Result<Self, CommandIdError> {
        let id = id.into();
        validate(&id)?;
        Ok(Self(id))
    }

    /// The identifier as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The dot-separated segments, in order.
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.split('.')
    }
}

fn validate(id: &str) -> Result<(), CommandIdError> {
    if id.is_empty() {
        return Err(CommandIdError::Empty);
    }
    // Checked first, so that an oversized input is refused before it is scanned. `len` counts
    // bytes; a character is at least one byte, so this also bounds the character count, and a
    // valid identifier is ASCII, where the two agree.
    if id.len() > CommandId::MAX_LEN {
        return Err(CommandIdError::TooLong { length: id.len() });
    }
    let found = id.split('.').count();
    if !(CommandId::MIN_SEGMENTS..=CommandId::MAX_SEGMENTS).contains(&found) {
        return Err(CommandIdError::SegmentCount { found });
    }
    for (segment, text) in (1_usize..).zip(id.split('.')) {
        validate_segment(segment, text)?;
    }
    Ok(())
}

fn validate_segment(segment: usize, text: &str) -> Result<(), CommandIdError> {
    let mut chars = text.chars();
    match chars.next() {
        None => return Err(CommandIdError::EmptySegment { segment }),
        Some('a'..='z') => {}
        Some(character) => {
            return Err(CommandIdError::MustStartWithLetter { segment, character });
        }
    }
    let mut after_underscore = false;
    for character in chars {
        match character {
            'a'..='z' | '0'..='9' => after_underscore = false,
            '_' if after_underscore => return Err(CommandIdError::MisplacedUnderscore { segment }),
            '_' => after_underscore = true,
            _ => return Err(CommandIdError::InvalidCharacter { segment, character }),
        }
    }
    if after_underscore {
        return Err(CommandIdError::MisplacedUnderscore { segment });
    }
    Ok(())
}

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for CommandId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for CommandId {
    type Err = CommandIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<String> for CommandId {
    type Error = CommandIdError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<&str> for CommandId {
    type Error = CommandIdError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<CommandId> for String {
    fn from(value: CommandId) -> Self {
        value.0
    }
}

/// Why a text is not a valid [`CommandId`]. Segments are numbered from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandIdError {
    /// The text is empty.
    Empty,
    /// The text is longer than [`CommandId::MAX_LEN`] bytes.
    TooLong {
        /// The length of the text, in bytes.
        length: usize,
    },
    /// The text has fewer than two or more than three dot-separated segments.
    SegmentCount {
        /// How many segments the text has.
        found: usize,
    },
    /// Two dots are adjacent, or the text starts or ends with a dot.
    EmptySegment {
        /// The empty segment.
        segment: usize,
    },
    /// A segment starts with something other than a lower-case ASCII letter.
    MustStartWithLetter {
        /// The offending segment.
        segment: usize,
        /// What it starts with.
        character: char,
    },
    /// A segment contains a character other than a lower-case ASCII letter, a digit or `_`.
    InvalidCharacter {
        /// The offending segment.
        segment: usize,
        /// The first character that is not allowed.
        character: char,
    },
    /// A segment ends with `_` or contains `__`: underscores only join words.
    MisplacedUnderscore {
        /// The offending segment.
        segment: usize,
    },
}

impl fmt::Display for CommandIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("a command ID cannot be empty"),
            Self::TooLong { length } => write!(
                f,
                "a command ID has at most {} characters, not {length}",
                CommandId::MAX_LEN,
            ),
            Self::SegmentCount { found } => write!(
                f,
                "a command ID has {} or {} dot-separated segments, not {found}",
                CommandId::MIN_SEGMENTS,
                CommandId::MAX_SEGMENTS,
            ),
            Self::EmptySegment { segment } => {
                write!(f, "segment {segment} of the command ID is empty")
            }
            Self::MustStartWithLetter { segment, character } => write!(
                f,
                "segment {segment} of the command ID starts with {character:?}, \
                 not a lower-case letter"
            ),
            Self::InvalidCharacter { segment, character } => write!(
                f,
                "segment {segment} of the command ID contains {character:?}; only lower-case \
                 letters, digits and underscores are allowed"
            ),
            Self::MisplacedUnderscore { segment } => write!(
                f,
                "segment {segment} of the command ID has an underscore that does not join two words"
            ),
        }
    }
}

impl Error for CommandIdError {}

/// What a command does to the outside world, as defined in section 6 of the architecture spec.
///
/// The variants are declared, and therefore ordered, from weakest to strongest, so a command's
/// declared effect is the maximum over what its invocations can do, and "at least as strong as"
/// is `>=` (ARC-032).
///
/// Sending data to a host outside Google's APIs is not a step on this scale. The spec calls it
/// the `external` mark, and a command carries it beside its effect, so it is a separate field of
/// the command's description and not a variant here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Effect {
    /// Touches only the local store or the interface. No request to a project.
    Local,
    /// Reads remote data. Changes nothing remotely.
    Read,
    /// Adds items, fields or values, or changes the values the user named. Removes nothing.
    Write,
    /// Removes something, makes it unreachable at its previous address, or replaces existing
    /// content from another source.
    Destructive,
}

impl Effect {
    /// Every effect, from weakest to strongest.
    pub const ALL: [Self; 4] = [Self::Local, Self::Read, Self::Write, Self::Destructive];

    /// The name used in command metadata and on the command line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.text().as_str()
    }

    /// The name as [`StaticText`](crate::StaticText), for a log record.
    #[must_use]
    pub const fn text(self) -> crate::StaticText {
        match self {
            Self::Local => crate::text!("local"),
            Self::Read => crate::text!("read"),
            Self::Write => crate::text!("write"),
            Self::Destructive => crate::text!("destructive"),
        }
    }
}

impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Effect {
    type Err = ParseEffectError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|effect| effect.as_str() == s)
            .ok_or(ParseEffectError)
    }
}

/// The text is not the name of an [`Effect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseEffectError;

impl fmt::Display for ParseEffectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an effect is one of: local, read, write, destructive")
    }
}

impl Error for ParseEffectError {}

/// How a command runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunsAs {
    /// Runs to completion and returns its result.
    Call,
    /// Reports progress, can be cancelled, and can resume from checkpoints (ARC-038).
    Job,
}

impl RunsAs {
    /// Both ways a command can run.
    pub const ALL: [Self; 2] = [Self::Call, Self::Job];

    /// The name used in command metadata and on the command line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Job => "job",
        }
    }
}

impl fmt::Display for RunsAs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RunsAs {
    type Err = ParseRunsAsError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|runs_as| runs_as.as_str() == s)
            .ok_or(ParseRunsAsError)
    }
}

/// The text is not the name of a [`RunsAs`] value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseRunsAsError;

impl fmt::Display for ParseRunsAsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a command runs as one of: call, job")
    }
}

impl Error for ParseRunsAsError {}

/// What a command acts on, which decides what it needs before it can run (spec 002, section 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// The application itself: no connection is needed.
    App,
    /// One connection to a project or an emulator.
    Connection,
    /// One resource inside a connection, such as a collection or a bucket.
    Resource,
}

impl Scope {
    /// Every scope.
    pub const ALL: [Self; 3] = [Self::App, Self::Connection, Self::Resource];

    /// The name used in command metadata and on the command line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Connection => "connection",
            Self::Resource => "resource",
        }
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How the activity log can reverse a command (spec 002, section 6; spec 011).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Undo {
    /// It cannot be undone, or there is nothing to undo.
    None,
    /// It is undone by running its inverse, such as a delete for a create.
    Inverse,
    /// It is undone by restoring the before-images saved when it ran.
    Snapshot,
}

impl Undo {
    /// Every kind of undo.
    pub const ALL: [Self; 3] = [Self::None, Self::Inverse, Self::Snapshot];

    /// The name used in command metadata and on the command line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Inverse => "inverse",
            Self::Snapshot => "snapshot",
        }
    }
}

impl fmt::Display for Undo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether a `local` command must be confirmed before it runs, because it deletes saved data
/// (spec 002, section 6). Remote effects are confirmed by the safety policy instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Confirm {
    /// It runs without asking.
    None,
    /// The interface asks first, and the CLI needs an explicit flag.
    Required,
}

impl Confirm {
    /// Both values.
    pub const ALL: [Self; 2] = [Self::None, Self::Required];

    /// The name used in command metadata and on the command line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Required => "required",
        }
    }
}

impl fmt::Display for Confirm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CommandId, CommandIdError, Confirm, Effect, ParseEffectError, ParseRunsAsError, RunsAs,
        Scope, Undo,
    };
    use firecraft_testkit::covers;

    #[test]
    fn command_id_accepts_the_forms_the_spec_shows() {
        covers!("ARC-031");
        for id in [
            "firestore.documents.query",
            "auth.users.revoke_sessions",
            "connections.add_emulator",
            "app.info",
            "storage.objects2.list",
        ] {
            let parsed = CommandId::new(id).unwrap();
            assert_eq!(parsed.as_str(), id);
            assert_eq!(parsed.to_string(), id);
        }
    }

    #[test]
    fn command_id_segments_are_in_order() {
        covers!("ARC-031");
        let id = CommandId::new("auth.users.revoke_sessions").unwrap();
        assert_eq!(
            id.segments().collect::<Vec<_>>(),
            ["auth", "users", "revoke_sessions"]
        );
    }

    #[test]
    fn command_id_rejects_each_broken_rule() {
        covers!("ARC-031");
        let cases = [
            ("", CommandIdError::Empty),
            ("info", CommandIdError::SegmentCount { found: 1 }),
            ("a.b.c.d", CommandIdError::SegmentCount { found: 4 }),
            ("app..info", CommandIdError::EmptySegment { segment: 2 }),
            (".info", CommandIdError::EmptySegment { segment: 1 }),
            ("app.", CommandIdError::EmptySegment { segment: 2 }),
            (
                "App.info",
                CommandIdError::MustStartWithLetter {
                    segment: 1,
                    character: 'A',
                },
            ),
            (
                "app.1info",
                CommandIdError::MustStartWithLetter {
                    segment: 2,
                    character: '1',
                },
            ),
            (
                "app._info",
                CommandIdError::MustStartWithLetter {
                    segment: 2,
                    character: '_',
                },
            ),
            (
                "app.in-fo",
                CommandIdError::InvalidCharacter {
                    segment: 2,
                    character: '-',
                },
            ),
            (
                "app.inFo",
                CommandIdError::InvalidCharacter {
                    segment: 2,
                    character: 'F',
                },
            ),
            (
                "app.inf\u{f6}",
                CommandIdError::InvalidCharacter {
                    segment: 2,
                    character: '\u{f6}',
                },
            ),
            (
                "app.in fo",
                CommandIdError::InvalidCharacter {
                    segment: 2,
                    character: ' ',
                },
            ),
            (
                "app.info_",
                CommandIdError::MisplacedUnderscore { segment: 2 },
            ),
            (
                "app.in__fo",
                CommandIdError::MisplacedUnderscore { segment: 2 },
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(CommandId::new(text), Err(expected), "{text:?}");
        }
    }

    #[test]
    fn a_refused_command_id_says_which_segment_breaks_which_rule() {
        covers!("ARC-031");
        for (text, message) in [
            ("", "a command ID cannot be empty"),
            (
                "info",
                "a command ID has 2 or 3 dot-separated segments, not 1",
            ),
            ("app.", "segment 2 of the command ID is empty"),
            (
                "app.1info",
                "segment 2 of the command ID starts with '1', not a lower-case letter",
            ),
            (
                "app.in-fo",
                "segment 2 of the command ID contains '-'; only lower-case letters, digits and \
                 underscores are allowed",
            ),
            (
                "app.in__fo",
                "segment 2 of the command ID has an underscore that does not join two words",
            ),
        ] {
            assert_eq!(CommandId::new(text).unwrap_err().to_string(), message);
        }
    }

    #[test]
    fn command_id_length_is_limited() {
        covers!("ARC-031", "ARC-004");
        // 64 characters exactly: "abc.def." plus 56 letters.
        let longest = format!("abc.def.{}", "x".repeat(56));
        assert_eq!(longest.len(), CommandId::MAX_LEN);
        assert!(CommandId::new(longest.as_str()).is_ok());

        let too_long = format!("{longest}y");
        assert_eq!(
            CommandId::new(too_long),
            Err(CommandIdError::TooLong { length: 65 })
        );
        // The limit applies before any other rule, so a huge input is refused at once.
        let huge = "A".repeat(1_000_000);
        assert_eq!(
            CommandId::new(huge),
            Err(CommandIdError::TooLong { length: 1_000_000 })
        );
        // Multi-byte characters count by their bytes, which can only refuse earlier.
        let wide = format!("abc.def.{}", "\u{f6}".repeat(30));
        assert!(matches!(
            CommandId::new(wide),
            Err(CommandIdError::TooLong { length: 68 })
        ));
        assert!(
            CommandIdError::TooLong { length: 65 }
                .to_string()
                .contains("64")
        );
    }

    #[test]
    fn command_id_conversions_agree() {
        covers!("ARC-031");
        let id: CommandId = "app.info".parse().unwrap();
        assert_eq!(CommandId::try_from("app.info"), Ok(id.clone()));
        assert_eq!(
            CommandId::try_from(String::from("app.info")),
            Ok(id.clone())
        );
        assert_eq!(String::from(id), "app.info");
        assert!("App.info".parse::<CommandId>().is_err());
    }

    #[test]
    fn effects_are_ordered_from_weakest_to_strongest() {
        covers!("ARC-032");
        assert!(Effect::Local < Effect::Read);
        assert!(Effect::Read < Effect::Write);
        assert!(Effect::Write < Effect::Destructive);
        assert!(Effect::ALL.is_sorted());
        assert_eq!(Effect::ALL.iter().max(), Some(&Effect::Destructive));
    }

    #[test]
    fn effect_names_round_trip() {
        covers!("ARC-032");
        let names: Vec<_> = Effect::ALL.iter().map(|effect| effect.as_str()).collect();
        assert_eq!(names, ["local", "read", "write", "destructive"]);
        for effect in Effect::ALL {
            assert_eq!(effect.to_string().parse::<Effect>(), Ok(effect));
        }
        // `external` is a mark beside the effect, not an effect.
        assert_eq!("external".parse::<Effect>(), Err(ParseEffectError));
        assert_eq!("Read".parse::<Effect>(), Err(ParseEffectError));
        assert_eq!("".parse::<Effect>(), Err(ParseEffectError));
    }

    #[test]
    fn runs_as_names_round_trip() {
        // The names are what the CLI prints when it lists commands.
        covers!("ARC-035");
        assert_eq!(RunsAs::Call.as_str(), "call");
        assert_eq!(RunsAs::Job.as_str(), "job");
        for runs_as in RunsAs::ALL {
            assert_eq!(runs_as.to_string().parse::<RunsAs>(), Ok(runs_as));
        }
        assert_eq!("task".parse::<RunsAs>(), Err(ParseRunsAsError));
    }

    #[test]
    fn scope_undo_and_confirm_names_are_the_specs_words() {
        // The names are what the CLI prints when it lists commands.
        covers!("ARC-035");
        let scopes: Vec<_> = Scope::ALL.iter().map(|scope| scope.to_string()).collect();
        assert_eq!(scopes, ["app", "connection", "resource"]);
        let undos: Vec<_> = Undo::ALL.iter().map(|undo| undo.to_string()).collect();
        assert_eq!(undos, ["none", "inverse", "snapshot"]);
        let confirms: Vec<_> = Confirm::ALL.iter().map(|c| c.to_string()).collect();
        assert_eq!(confirms, ["none", "required"]);
    }
}
