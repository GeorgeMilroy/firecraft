//! The one-line preview of a collapsed record in the tree (UX-209) and the template language it
//! may be written in (UX-210), as pure functions: a template is parsed once, or refused with the
//! rule it breaks and the character at which it does (`previews.template_invalid`); rendering a
//! parsed template over any record never panics, and its output is inert text on one line
//! (SEC-030).
//!
//! A template is text in which:
//!
//! - `{path}` writes the value at a field path, in the form of UX-200 (segments joined by dots,
//!   backquotes around any other segment), with `[n]` after a segment for an array's element;
//! - `{$id}`, `{$path}`, `{$createTime}`, `{$updateTime}`, `{$readTime}` and `{$size}` write
//!   the system fields the service supplies (for Firestore, FS-203), handed in as the table's
//!   metadata columns are;
//! - `{path|format}` formats a timestamp with a pattern of UX-212, or a number with a fixed
//!   count of fraction digits (`{total|.2}`); a format that does not fit the value's type leaves
//!   the value as the display settings write it;
//! - `{{` and `}}` write a brace.
//!
//! A missing field writes nothing; a system field the record has no value for writes nothing,
//! and one that is not known for it (the read time of a listed page) writes "not known".
//! Values are written as the views display them (UX-212), through [`super::value`]: there is
//! no second way of writing a value.

use std::sync::Arc;

use firecraft_engine::settings;
use firecraft_i18n::tr;
use firecraft_model::error::{Category, Error};
use firecraft_model::firestore::{FieldPath, FieldPathRule, Map, Value};
use firecraft_model::outside::ELLIPSIS;

use super::rows::MetaValue;
use super::settings::{DisplaySettings, FractionDigits, TimestampFormat};
use super::value::{self, ShowContext};
use crate::tokens::data::{FRACTION_DIGITS_MAX, PREVIEW_ERROR_CHARACTERS, SHOWN_CHARACTERS};

/// A system field a template may write (UX-210), which the service supplies (FS-203).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemField {
    /// `$id`: the record's identifier.
    Id,
    /// `$path`: the record's full path.
    Path,
    /// `$createTime`: when it was created.
    CreateTime,
    /// `$updateTime`: when it was last changed.
    UpdateTime,
    /// `$readTime`: the read time of its page, not known for a listed page (FS-011).
    ReadTime,
    /// `$size`: its estimated size (FS-028).
    Size,
}

impl SystemField {
    /// Every system field.
    pub const ALL: [Self; 6] = [
        Self::Id,
        Self::Path,
        Self::CreateTime,
        Self::UpdateTime,
        Self::ReadTime,
        Self::Size,
    ];

    /// The field a name after `$` stands for, spelled exactly as UX-210 spells it
    /// (`createTime`, not `createtime` or `create_time`).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        // The names are camel case; compared as snake case, which is how the interface writes
        // a name it compares. A name with an underscore or a leading capital is none of them.
        if name.contains('_') || name.starts_with(|c: char| c.is_ascii_uppercase()) {
            return None;
        }
        let mut snake = String::with_capacity(name.len());
        for character in name.chars() {
            if character.is_ascii_uppercase() {
                snake.push('_');
                snake.push(character.to_ascii_lowercase());
            } else {
                snake.push(character);
            }
        }
        let names = [
            (crate::wire!("id"), Self::Id),
            (crate::wire!("path"), Self::Path),
            (crate::wire!("create_time"), Self::CreateTime),
            (crate::wire!("update_time"), Self::UpdateTime),
            (crate::wire!("read_time"), Self::ReadTime),
            (crate::wire!("size"), Self::Size),
        ];
        names
            .into_iter()
            .find(|(wire, _)| *wire == snake)
            .map(|(_, field)| field)
    }
}

/// What a collapsed record node shows on its line (UX-209).
#[derive(Clone, Default, PartialEq, Eq)]
pub enum RecordPreview {
    /// Nothing: the default.
    #[default]
    None,
    /// The whole record, cut as UX-107 says.
    Whole,
    /// The chosen fields, each as `name: value`.
    Fields(Vec<FieldPath>),
    /// A template (UX-210), as the user wrote it.
    Template(String),
}

/// A template holds field names and the user's own text (SEC-091): its length only.
impl std::fmt::Debug for RecordPreview {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => formatter.write_str(crate::wire!("none")),
            Self::Whole => formatter.write_str(crate::wire!("whole")),
            Self::Fields(paths) => formatter
                .debug_tuple(crate::wire!("fields"))
                .field(&paths.len())
                .finish(),
            Self::Template(text) => formatter
                .debug_tuple(crate::wire!("template"))
                .field(&text.len())
                .finish(),
        }
    }
}

impl RecordPreview {
    /// What is kept as `kept`: in the settings, or for a resource pattern. None when it is not one
    /// that can be kept, which another build may have written.
    #[must_use]
    pub fn from_kept(kept: &settings::RecordPreview) -> Option<Self> {
        if !kept.fits() {
            return None;
        }
        Some(match kept {
            settings::RecordPreview::None => Self::None,
            settings::RecordPreview::Whole => Self::Whole,
            settings::RecordPreview::Fields(paths) => {
                let paths = paths.iter().map(|path| FieldPath::parse(path).ok());
                Self::Fields(paths.collect::<Option<_>>()?)
            }
            settings::RecordPreview::Template(text) => Self::Template(text.clone()),
        })
    }

    /// It as it is kept.
    #[must_use]
    pub fn as_kept(&self) -> settings::RecordPreview {
        match self {
            Self::None => settings::RecordPreview::None,
            Self::Whole => settings::RecordPreview::Whole,
            Self::Fields(paths) => {
                settings::RecordPreview::Fields(paths.iter().map(FieldPath::format).collect())
            }
            Self::Template(text) => settings::RecordPreview::Template(text.clone()),
        }
    }

    /// Which kind it is.
    #[must_use]
    pub const fn mode(&self) -> PreviewMode {
        match self {
            Self::None => PreviewMode::None,
            Self::Whole => PreviewMode::Whole,
            Self::Fields(_) => PreviewMode::Fields,
            Self::Template(_) => PreviewMode::Template,
        }
    }
}

/// The kinds of preview, in the order the choice offers them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewMode {
    #[default]
    None,
    Whole,
    Fields,
    Template,
}

impl PreviewMode {
    /// Every kind.
    pub const ALL: [Self; 4] = [Self::None, Self::Whole, Self::Fields, Self::Template];

    /// Its place among [`Self::ALL`].
    #[must_use]
    pub fn index(self) -> usize {
        let mut all = Self::ALL.iter();
        all.position(|mode| *mode == self).unwrap_or_default()
    }

    /// Its name, as the choice shows it.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::None => tr!(context: "a preview", "None"),
            Self::Whole => tr!("Whole record"),
            Self::Fields => tr!("Chosen fields"),
            Self::Template => tr!("Template"),
        }
    }

    /// The preview of this kind that `text` writes: the paths of its fields with commas between
    /// them, or a template. The other kinds need none.
    ///
    /// # Errors
    ///
    /// The sentence to show at the field.
    pub fn written(self, text: &str) -> Result<RecordPreview, String> {
        let preview = match self {
            Self::None => RecordPreview::None,
            Self::Whole => RecordPreview::Whole,
            Self::Fields => {
                let mut paths = Vec::new();
                for part in super::tree_nodes::split_paths(text) {
                    let path = FieldPath::parse(&part).map_err(|error| {
                        tr!(
                            "{path}: {reason}",
                            path = value::inert(&part)
                                .0
                                .chars()
                                .take(PREVIEW_ERROR_CHARACTERS)
                                .collect::<String>(),
                            reason = super::rows::path_error(error.rule, error.at)
                        )
                    })?;
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
                if paths.is_empty() {
                    return Err(tr!("Enter the path of a field."));
                }
                if paths.len() > settings::MAX_PREVIEW_FIELDS {
                    return Err(tr!(
                        "No more than {number} fields.",
                        number = settings::MAX_PREVIEW_FIELDS.to_string()
                    ));
                }
                RecordPreview::Fields(paths)
            }
            Self::Template => {
                if text.is_empty() {
                    return Err(tr!("Enter a template."));
                }
                Template::parse(text).map_err(|error| error.message())?;
                RecordPreview::Template(text.to_owned())
            }
        };
        if preview.as_kept().fits() {
            Ok(preview)
        } else {
            Err(tr!(
                "No more than {number} characters.",
                number = settings::MAX_PREVIEW_CHARS.to_string()
            ))
        }
    }
}

/// A preview that is ready to be written for many records: its template is read once.
#[derive(Clone, Debug, Default)]
pub struct Previewing {
    preview: Arc<RecordPreview>,
    template: Option<Template>,
}

impl Previewing {
    /// `preview`, whose template shows nothing where it does not parse.
    #[must_use]
    pub fn new(preview: Arc<RecordPreview>) -> Self {
        let template = match &*preview {
            RecordPreview::Template(text) => Template::parse(text).ok(),
            _ => None,
        };
        Self { preview, template }
    }

    /// The preview it writes.
    #[must_use]
    pub fn preview(&self) -> &RecordPreview {
        &self.preview
    }

    /// Whether it writes the system field `field`, which may take work to find.
    #[must_use]
    pub fn uses(&self, field: SystemField) -> bool {
        self.template.as_ref().is_some_and(|it| it.uses(field))
    }

    /// The line of `record`; none when nothing is to be shown of it.
    #[must_use]
    pub fn line(&self, record: &PreviewRecord<'_>, cx: &ShowContext<'_>) -> Option<String> {
        preview_line(&self.preview, self.template.as_ref(), record, cx)
    }
}

/// One step of a template's path: a field of a map, or an element of an array.
#[derive(Clone, PartialEq, Eq)]
pub enum PathStep {
    /// A field by name.
    Field(String),
    /// An array's element by index.
    Index(usize),
}

/// A field's name is remote data (SEC-091): its length only.
impl std::fmt::Debug for PathStep {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Field(name) => formatter
                .debug_tuple(crate::wire!("field"))
                .field(&name.len())
                .finish(),
            Self::Index(index) => formatter
                .debug_tuple(crate::wire!("index"))
                .field(index)
                .finish(),
        }
    }
}

/// A path to a value in a record: the form of UX-200 with `[n]` for an array's element.
#[derive(Clone, PartialEq, Eq)]
pub struct TemplatePath {
    steps: Vec<PathStep>,
}

/// Field names are remote data (SEC-091): the number of steps only.
impl std::fmt::Debug for TemplatePath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("template_path"))
            .field(crate::wire!("steps"), &self.steps.len())
            .finish_non_exhaustive()
    }
}

impl TemplatePath {
    /// The steps, the first always a field.
    #[must_use]
    pub fn steps(&self) -> &[PathStep] {
        &self.steps
    }

    /// The value at the path in `fields`; `None` where a step is missing or does not fit.
    #[must_use]
    pub fn value_in<'a>(&self, fields: &'a Map) -> Option<&'a Value> {
        let mut steps = self.steps.iter();
        let mut value = match steps.next()? {
            PathStep::Field(name) => fields.get(name)?,
            PathStep::Index(_) => return None,
        };
        for step in steps {
            value = match (step, value) {
                (PathStep::Field(name), Value::Map(map)) => map.get(name)?,
                (PathStep::Index(index), Value::Array(items)) => items.get(*index)?,
                _ => return None,
            };
        }
        Some(value)
    }

    /// Reads `text`, which starts at character `offset` (from 0) of the template.
    ///
    /// # Errors
    ///
    /// The rule broken and the character of the template, from 1, at which it was found.
    pub fn parse(text: &[char], offset: usize) -> Result<Self, TemplateError> {
        let error = |rule: TemplateRule, index: usize| TemplateError {
            rule,
            at: offset.saturating_add(index).saturating_add(1),
        };
        let mut steps = Vec::new();
        let mut run_start = 0_usize;
        let mut at = 0_usize;
        let mut in_quote = false;
        while let Some(&character) = text.get(at) {
            if in_quote {
                match character {
                    '\\' => at = at.saturating_add(1),
                    '`' => in_quote = false,
                    _ => {}
                }
                at = at.saturating_add(1);
                continue;
            }
            if character == '`' {
                in_quote = true;
                at = at.saturating_add(1);
                continue;
            }
            if character != '[' {
                at = at.saturating_add(1);
                continue;
            }
            // The segments before an index; none only right after another index (`a[0][1]`).
            let follows_index = matches!(steps.last(), Some(PathStep::Index(_)));
            if !(follows_index && run_start == at) {
                push_run(&mut steps, text, run_start, at, offset)?;
            }
            let digits_from = at.saturating_add(1);
            let mut end = digits_from;
            while text.get(end).is_some_and(char::is_ascii_digit) {
                end = end.saturating_add(1);
            }
            if end == digits_from || text.get(end) != Some(&']') {
                return Err(error(TemplateRule::Index, at));
            }
            let digits: String = text
                .get(digits_from..end)
                .unwrap_or_default()
                .iter()
                .collect();
            let index = digits
                .parse::<usize>()
                .map_err(|_| error(TemplateRule::Index, digits_from))?;
            steps.push(PathStep::Index(index));
            at = end.saturating_add(1);
            match text.get(at) {
                None => return Ok(Self { steps }),
                Some('[') => run_start = at,
                Some('.') => {
                    at = at.saturating_add(1);
                    run_start = at;
                }
                Some(_) => return Err(error(TemplateRule::AfterIndex, at)),
            }
        }
        push_run(&mut steps, text, run_start, text.len(), offset)?;
        Ok(Self { steps })
    }
}

/// Reads the field segments of `text[from..to]` with the parser of UX-200 and adds them.
fn push_run(
    steps: &mut Vec<PathStep>,
    text: &[char],
    from: usize,
    to: usize,
    offset: usize,
) -> Result<(), TemplateError> {
    let run: String = text.get(from..to).unwrap_or_default().iter().collect();
    match FieldPath::parse(&run) {
        Ok(path) => {
            steps.extend(path.segments().iter().cloned().map(PathStep::Field));
            Ok(())
        }
        Err(error) => Err(TemplateError {
            rule: TemplateRule::Path(error.rule),
            // The path parser counts from 1 within the run.
            at: offset.saturating_add(from).saturating_add(error.at.max(1)),
        }),
    }
}

/// How a placeholder's value is formatted (`{path|format}`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Format {
    /// A timestamp pattern of UX-212.
    Pattern(String),
    /// A fixed count of fraction digits.
    Fraction(u8),
}

/// Where a placeholder's value comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Field(TemplatePath),
    System(SystemField),
}

/// A part of a parsed template.
#[derive(Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Value {
        source: Source,
        format: Option<Format>,
    },
}

/// The user's own text (SEC-091): its length only.
impl std::fmt::Debug for Part {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(text) => formatter
                .debug_tuple(crate::wire!("text"))
                .field(&text.len())
                .finish(),
            Self::Value { .. } => formatter.write_str(crate::wire!("value")),
        }
    }
}

/// The rule a template breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TemplateRule {
    /// A `{` that no `}` closes, or a `{` inside a placeholder.
    Unclosed,
    /// A `}` that is not doubled and closes no placeholder.
    LoneClosing,
    /// `{}`, or `{|format}`: a placeholder names nothing.
    Empty,
    /// `{$name}` with a name that is not a system field.
    UnknownSystemField,
    /// The field path does not parse (UX-200).
    Path(FieldPathRule),
    /// `[` not followed by digits and `]`.
    Index,
    /// Something other than `.`, `[` or the end follows `]`.
    AfterIndex,
    /// `|` followed by nothing.
    EmptyFormat,
    /// `.n` with more fraction digits than UX-212 allows, or `.` without digits.
    FractionDigits,
}

/// Why a template does not parse: the rule, and the character, from 1, at which it breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TemplateError {
    /// The rule broken.
    pub rule: TemplateRule,
    /// The character, counted from 1, at which it was found.
    pub at: usize,
}

impl TemplateError {
    /// `InvalidInput`, `previews.template_invalid`. It names no part of the template, which may
    /// hold a field's name (SEC-091); the view says the rule and the position itself.
    #[must_use]
    pub fn to_error(&self) -> Error {
        Error::new(
            Category::InvalidInput,
            firecraft_model::error_code!("previews.template_invalid"),
        )
    }

    /// The words that say what is wrong and where, shown where the template is edited.
    #[must_use]
    pub fn message(&self) -> String {
        let at = self.at.to_string();
        match self.rule {
            TemplateRule::Unclosed => tr!(
                "At character {at}: this brace is not closed. Write two braces for one.",
                at = at
            ),
            TemplateRule::LoneClosing => tr!(
                "At character {at}: this brace closes nothing. Write two braces for one.",
                at = at
            ),
            TemplateRule::Empty => {
                tr!("At character {at}: the braces name no field.", at = at)
            }
            TemplateRule::UnknownSystemField => tr!(
                "At character {at}: not a system field. They are $id, $path, $createTime, $updateTime, $readTime and $size.",
                at = at
            ),
            TemplateRule::Path(rule) => match rule {
                FieldPathRule::EmptySegment => {
                    tr!(
                        "At character {at}: a segment of the path is empty.",
                        at = at
                    )
                }
                FieldPathRule::UnquotedCharacter => tr!(
                    "At character {at}: a segment other than letters, digits and underscores, or one that starts with a digit, goes in backquotes.",
                    at = at
                ),
                FieldPathRule::Unclosed => {
                    tr!("At character {at}: this backquote is not closed.", at = at)
                }
                FieldPathRule::Escape => tr!(
                    "At character {at}: inside backquotes, a backslash may only come before a backslash or a backquote.",
                    at = at
                ),
                FieldPathRule::AfterQuote => tr!(
                    "At character {at}: a dot, an index or the end must follow a closing backquote.",
                    at = at
                ),
                FieldPathRule::TooLong => tr!(
                    "At character {at}: the path is longer than 1,500 bytes.",
                    at = at
                ),
            },
            TemplateRule::Index => tr!(
                "At character {at}: an index is digits in square brackets, such as [0].",
                at = at
            ),
            TemplateRule::AfterIndex => tr!(
                "At character {at}: a dot, another index or the end must follow an index.",
                at = at
            ),
            TemplateRule::EmptyFormat => {
                tr!("At character {at}: the format after | is empty.", at = at)
            }
            TemplateRule::FractionDigits => tr!(
                "At character {at}: fraction digits are a dot and 0 to 6, such as .2.",
                at = at
            ),
        }
    }
}

/// A template, parsed (UX-210).
#[derive(Clone, PartialEq, Eq)]
pub struct Template {
    parts: Vec<Part>,
}

/// A template holds field names and the user's own text (SEC-091): its size only.
impl std::fmt::Debug for Template {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("template"))
            .field(crate::wire!("parts"), &self.parts.len())
            .finish_non_exhaustive()
    }
}

/// The values a template reads from one record: its fields, and the system fields the
/// service supplies for it (FS-203).
#[derive(Clone, Copy, Debug)]
pub struct PreviewRecord<'a> {
    /// The record's fields.
    pub fields: &'a Map,
    /// The system fields the service supplied, each at most once.
    pub system: &'a [(SystemField, MetaValue)],
}

impl Template {
    /// Whether it writes the system field `field`.
    #[must_use]
    pub fn uses(&self, field: SystemField) -> bool {
        self.parts.iter().any(|part| {
            let Part::Value { source, .. } = part else {
                return false;
            };
            *source == Source::System(field)
        })
    }

    /// Reads a template.
    ///
    /// # Errors
    ///
    /// The rule it breaks and the character, from 1, at which it does.
    pub fn parse(text: &str) -> Result<Self, TemplateError> {
        let chars: Vec<char> = text.chars().collect();
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut at = 0_usize;
        while let Some(&character) = chars.get(at) {
            let next = chars.get(at.saturating_add(1)).copied();
            match character {
                '{' if next == Some('{') => {
                    literal.push('{');
                    at = at.saturating_add(1).saturating_add(1);
                }
                '}' if next == Some('}') => {
                    literal.push('}');
                    at = at.saturating_add(1).saturating_add(1);
                }
                '}' => {
                    return Err(TemplateError {
                        rule: TemplateRule::LoneClosing,
                        at: at.saturating_add(1),
                    });
                }
                '{' => {
                    let close = closing(&chars, at)?;
                    if !literal.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut literal)));
                    }
                    let inner = chars.get(at.saturating_add(1)..close).unwrap_or_default();
                    parts.push(placeholder(inner, at.saturating_add(1))?);
                    at = close.saturating_add(1);
                }
                other => {
                    literal.push(other);
                    at = at.saturating_add(1);
                }
            }
        }
        if !literal.is_empty() {
            parts.push(Part::Text(literal));
        }
        Ok(Self { parts })
    }

    /// The template written over `record`: one line of inert text, cut at 1,000 characters
    /// with an ellipsis (UX-107, SEC-030).
    #[must_use]
    pub fn render(&self, record: &PreviewRecord<'_>, cx: &ShowContext<'_>) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Value { source, format } => {
                    let value = match source {
                        Source::Field(path) => path.value_in(record.fields).map(Written::Value),
                        Source::System(field) => {
                            record.system.iter().find(|(name, _)| name == field).map(
                                |(_, value)| match value {
                                    MetaValue::Value(value) => Written::Value(value),
                                    MetaValue::Read(_) | MetaValue::NotKnown => Written::NotKnown,
                                },
                            )
                        }
                    };
                    match value {
                        Some(Written::Value(value)) => {
                            out.push_str(&formatted(value, format.as_ref(), cx));
                        }
                        Some(Written::NotKnown) => out.push_str(&tr!("not known")),
                        None => {}
                    }
                }
            }
            if out.len() > SHOWN_CHARACTERS.saturating_mul(char::MAX.len_utf8()) {
                break;
            }
        }
        one_line(&out)
    }
}

/// What a placeholder writes.
enum Written<'a> {
    Value(&'a Value),
    NotKnown,
}

/// The index of the `}` that closes the placeholder opened at `open`. Braces inside a
/// backquoted segment are the segment's own.
fn closing(chars: &[char], open: usize) -> Result<usize, TemplateError> {
    let unclosed = TemplateError {
        rule: TemplateRule::Unclosed,
        at: open.saturating_add(1),
    };
    let mut at = open.saturating_add(1);
    let mut in_quote = false;
    while let Some(&character) = chars.get(at) {
        if in_quote {
            match character {
                '\\' => at = at.saturating_add(1),
                '`' => in_quote = false,
                _ => {}
            }
        } else {
            match character {
                '`' => in_quote = true,
                '}' => return Ok(at),
                '{' => return Err(unclosed),
                _ => {}
            }
        }
        at = at.saturating_add(1);
    }
    Err(unclosed)
}

/// Reads the inside of a placeholder, which starts at character `offset` (from 0).
fn placeholder(inner: &[char], offset: usize) -> Result<Part, TemplateError> {
    // The format starts at the first `|` outside backquotes.
    let mut bar = None;
    let mut in_quote = false;
    let mut at = 0_usize;
    while let Some(&character) = inner.get(at) {
        if in_quote {
            match character {
                '\\' => at = at.saturating_add(1),
                '`' => in_quote = false,
                _ => {}
            }
        } else if character == '`' {
            in_quote = true;
        } else if character == '|' {
            bar = Some(at);
            break;
        }
        at = at.saturating_add(1);
    }
    let (name, format) = match bar {
        Some(bar) => (
            inner.get(..bar).unwrap_or_default(),
            Some((
                inner.get(bar.saturating_add(1)..).unwrap_or_default(),
                offset.saturating_add(bar),
            )),
        ),
        None => (inner, None),
    };
    if name.is_empty() {
        return Err(TemplateError {
            rule: TemplateRule::Empty,
            at: offset,
        });
    }
    let source = if name.first() == Some(&'$') {
        let rest: String = name.get(1..).unwrap_or_default().iter().collect();
        Source::System(SystemField::from_name(&rest).ok_or(TemplateError {
            rule: TemplateRule::UnknownSystemField,
            at: offset.saturating_add(1),
        })?)
    } else {
        Source::Field(TemplatePath::parse(name, offset)?)
    };
    let format = match format {
        None => None,
        Some((text, bar_at)) => Some(read_format(text, bar_at)?),
    };
    Ok(Part::Value { source, format })
}

/// Reads a format: `.n` for fraction digits, anything else a timestamp pattern. `bar_at` is
/// the index, from 0, of the `|` before it.
fn read_format(text: &[char], bar_at: usize) -> Result<Format, TemplateError> {
    let first = bar_at.saturating_add(1).saturating_add(1);
    if text.is_empty() {
        return Err(TemplateError {
            rule: TemplateRule::EmptyFormat,
            at: bar_at.saturating_add(1),
        });
    }
    if text.first() == Some(&'.') {
        let digits: String = text.get(1..).unwrap_or_default().iter().collect();
        let refused = TemplateError {
            rule: TemplateRule::FractionDigits,
            at: first,
        };
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return Err(refused);
        }
        let count = digits.parse::<u8>().map_err(|_| refused)?;
        if count > FRACTION_DIGITS_MAX {
            return Err(refused);
        }
        return Ok(Format::Fraction(count));
    }
    Ok(Format::Pattern(text.iter().collect()))
}

/// A value as the views display it, with the placeholder's format where it fits the type.
fn formatted(value: &Value, format: Option<&Format>, cx: &ShowContext<'_>) -> String {
    match (format, value) {
        (Some(Format::Pattern(pattern)), Value::Timestamp(time)) => {
            let settings = DisplaySettings {
                timestamp_format: TimestampFormat::Custom,
                timestamp_pattern: pattern.clone(),
                ..cx.settings.clone()
            };
            let cx = ShowContext {
                settings: &settings,
                ..*cx
            };
            value::timestamp_text(*time, &cx).0
        }
        (Some(Format::Fraction(digits)), Value::Double(number)) => {
            let settings = DisplaySettings {
                fraction_digits: FractionDigits::Fixed(*digits),
                ..cx.settings.clone()
            };
            value::double_text(*number, &settings).0
        }
        (Some(Format::Fraction(digits)), Value::Integer(number)) => {
            let mut text = value::integer_text(*number, cx.settings);
            if *digits > 0 {
                text.push('.');
                text.extend(std::iter::repeat_n('0', usize::from(*digits)));
            }
            text
        }
        _ => value::display_text(Some(value), cx),
    }
}

/// `text` as one line of inert text: every character that would not be drawn as itself, a line
/// break included, becomes the visible mark of SEC-128; cut at 1,000 characters with an
/// ellipsis (UX-107).
#[must_use]
pub fn one_line(text: &str) -> String {
    let mut clean = value::inert(text).0;
    if let Some((cut, _)) = clean.char_indices().nth(SHOWN_CHARACTERS) {
        clean.truncate(cut);
        clean.push(ELLIPSIS);
    }
    clean
}

/// The preview line of a collapsed record, as `preview` asks (UX-209): `None` when it asks for
/// none, or when a template is asked for that `template` holds no parse of.
#[must_use]
pub fn preview_line(
    preview: &RecordPreview,
    template: Option<&Template>,
    record: &PreviewRecord<'_>,
    cx: &ShowContext<'_>,
) -> Option<String> {
    match preview {
        RecordPreview::None => None,
        RecordPreview::Whole => {
            let settings = DisplaySettings {
                inline_previews: true,
                ..cx.settings.clone()
            };
            let cx = ShowContext {
                settings: &settings,
                ..*cx
            };
            Some(value::show_fields(record.fields, &cx).text)
        }
        RecordPreview::Fields(paths) => {
            let mut line = String::new();
            for path in paths {
                let Some(value) = super::layout::value_at(record.fields, path) else {
                    continue;
                };
                if !line.is_empty() {
                    line.push_str(", ");
                }
                line.push_str(&tr!(
                    "{name}: {value}",
                    name = path.format(),
                    value = value::display_text(Some(value), cx)
                ));
                // More than is shown.
                if line.len() > SHOWN_CHARACTERS.saturating_mul(char::MAX.len_utf8()) {
                    break;
                }
            }
            Some(one_line(&line))
        }
        RecordPreview::Template(_) => template.map(|template| template.render(record, cx)),
    }
}
