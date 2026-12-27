//! The pure parts of the JSON view and editor (UX-111, UX-112, UX-216, FS-086, FS-220): the text
//! a value or a document's fields are shown and edited as, its coloring, folding and places,
//! the check of an edited text, Format, the marker snippets and the inline hints.
//!
//! Whether a text is valid is the model's alone: it is read by `firecraft_model::json::read`,
//! decoded by `typed_json::decode` and judged by `validate_write` with the edition it is told.
//! What this module reads of a text itself is only what drawing needs: the pieces of one line,
//! for their colors; where brackets open and close, for folding; and, in a text the model has
//! read, where a member or an item stands, to mark the place of a problem. None of it decides
//! anything about the value.
//!
//! The text is data from outside (SEC-030): it is drawn inert. A text FireCraft writes holds
//! every control and format character and every line or paragraph separator of a string as a
//! `\u` escape ([`inert_json`]), which reads back to the same value and is visible; a character
//! of that kind typed or pasted into the editor is drawn as the mark of SEC-128.

use std::collections::HashMap;
use std::ops::Range;

use firecraft_i18n::tr;
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, FieldNameRule, GeoPoint, IdRule, MAX_VIOLATIONS, Map,
    PathRule, Place, RangeRule, Timestamp, Value, WriteRule, validate_write,
};
use firecraft_model::json::{self as model_json, Limits, ReadError, Style};
use firecraft_model::must_escape;
use firecraft_model::typed_json::{
    self, DecodeError, DecodeRule, MAX_JSON_DEPTH, Step, encode, encode_fields, plain, plain_fields,
};

use super::diff::{self, DiffPath, StepRef};
use super::value::{self, ShowContext};
use crate::dates::number;
use crate::tokens::data::{JSON_TEXT_PER_DOCUMENT_BYTE, UNICODE_ESCAPE_DIGITS};

/// What a piece of a line of JSON is, which decides its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Piece {
    /// A member's name.
    Key,
    /// A member's name that is a Typed JSON marker (`$timestamp`).
    Marker,
    /// A string value.
    String,
    /// A number.
    Number,
    /// `true`, `false` or `null`.
    Literal,
    /// Brackets, braces, colons and commas.
    Punctuation,
    /// White space.
    Space,
    /// Anything else: text the model will refuse.
    Other,
}

/// One piece of a line: its byte range in the line, and what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub range: Range<usize>,
    pub piece: Piece,
}

/// The names of the Typed JSON markers (JOB-040), as the model's encoder writes them, with a
/// snippet of each (FS-220).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Markers {
    snippets: Vec<Snippet>,
}

/// A completion snippet: a marker, and a whole value written with it.
#[derive(Clone, PartialEq, Eq)]
pub struct Snippet {
    /// The marker's name, `$` included.
    pub marker: String,
    /// The value's Typed JSON, ready to insert.
    pub text: String,
}

impl Markers {
    /// Every marker of Typed JSON. Each snippet is the encoder's own text for a value that needs
    /// its marker, so the list cannot fall behind the format: an integer beyond 2⁵³, a whole
    /// double, a timestamp, a geopoint, a reference, bytes, a vector, and a map with a name
    /// beginning with `$`.
    #[must_use]
    pub fn new(this: &DatabaseName) -> Self {
        let mut samples = vec![
            Value::Integer(i64::MAX),
            Value::Double(0.0),
            Value::Timestamp(Timestamp::EPOCH),
            Value::GeoPoint(GeoPoint {
                latitude: 0.0,
                longitude: 0.0,
            }),
            Value::Bytes(Vec::new()),
            Value::Vector(vec![0.0]),
            Value::Map([(String::from('$'), Value::Null)].into_iter().collect()),
        ];
        let example = tr!(context: "an example document path", "collection/document");
        if let Ok(path) = DocumentPath::parse(&example).or_else(|_| DocumentPath::parse("0/0")) {
            samples.push(Value::Reference(firecraft_model::firestore::Reference {
                database: this.clone(),
                path,
            }));
        }
        let snippets = samples
            .iter()
            .filter_map(|sample| {
                let encoded = encode(sample, this);
                let marker = encoded.as_object()?.first()?.0.clone();
                Some(Snippet {
                    marker,
                    text: model_json::write(&encoded, Style::Compact),
                })
            })
            .collect();
        Self { snippets }
    }

    /// The snippets, one per marker.
    #[must_use]
    pub fn snippets(&self) -> &[Snippet] {
        &self.snippets
    }

    /// Whether `name` is a marker.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.snippets.iter().any(|snippet| snippet.marker == name)
    }

    /// The marker of the value of `kind`'s sample: the timestamp's, the reference's.
    fn of(&self, sample: fn(&Value) -> bool, this: &DatabaseName) -> Option<&str> {
        self.snippets
            .iter()
            .find(|snippet| {
                model_json::read(snippet.text.as_bytes(), small_limits(snippet.text.len()))
                    .ok()
                    .and_then(|json| typed_json::decode(&json, this).ok())
                    .is_some_and(|value| sample(&value))
            })
            .map(|snippet| snippet.marker.as_str())
    }
}

fn small_limits(bytes: usize) -> Limits {
    Limits {
        max_bytes: bytes,
        max_depth: MAX_JSON_DEPTH,
    }
}

/// The pieces of one line of JSON. JSON has no string that spans lines, so each line is read on
/// its own, and a line in view is colored without reading the rest.
#[must_use]
pub fn lex_line(line: &str, markers: &Markers) -> Vec<Token> {
    let bytes = line.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let start = at;
        let piece = match byte {
            b' ' | b'\t' | b'\r' => {
                at = scan(bytes, at, |byte| matches!(byte, b' ' | b'\t' | b'\r'));
                Piece::Space
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                at = at.saturating_add(1);
                Piece::Punctuation
            }
            b'"' => {
                at = string_end(bytes, at);
                // A string followed by a colon is a member's name.
                let next = scan(bytes, at, |byte| matches!(byte, b' ' | b'\t' | b'\r'));
                if bytes.get(next) == Some(&b':') {
                    let name = line
                        .get(start.saturating_add(1)..at.saturating_sub(1))
                        .unwrap_or_default();
                    if markers.contains(name) {
                        Piece::Marker
                    } else {
                        Piece::Key
                    }
                } else {
                    Piece::String
                }
            }
            b'-' | b'0'..=b'9' => {
                at = scan(bytes, at, |byte| {
                    byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E')
                });
                Piece::Number
            }
            b'a'..=b'z' => {
                at = scan(bytes, at, |byte| byte.is_ascii_lowercase());
                let word = line.get(start..at).unwrap_or_default();
                if [
                    crate::wire!("true"),
                    crate::wire!("false"),
                    crate::wire!("null"),
                ]
                .contains(&word)
                {
                    Piece::Literal
                } else {
                    Piece::Other
                }
            }
            _ => {
                at = scan(bytes, at, |byte| {
                    !matches!(
                        byte,
                        b' ' | b'\t' | b'\r' | b'{' | b'}' | b'[' | b']' | b':' | b',' | b'"'
                    )
                });
                // Never split a character.
                while !line.is_char_boundary(at) {
                    at = at.saturating_add(1);
                }
                Piece::Other
            }
        };
        tokens.push(Token {
            range: start..at,
            piece,
        });
    }
    tokens
}

/// The first index from `at` whose byte does not pass `keep`.
fn scan(bytes: &[u8], mut at: usize, keep: impl Fn(u8) -> bool) -> usize {
    while bytes.get(at).is_some_and(|&byte| keep(byte)) {
        at = at.saturating_add(1);
    }
    at
}

/// One past the closing quote of the string that opens at `at`, or the end of the line when it
/// does not close there.
pub(super) fn string_end(bytes: &[u8], at: usize) -> usize {
    let mut at = at.saturating_add(1);
    while let Some(&byte) = bytes.get(at) {
        match byte {
            // An escape and the character it escapes.
            b'\\' => at = at.saturating_add(1).saturating_add(1),
            b'"' => return at.saturating_add(1),
            _ => at = at.saturating_add(1),
        }
    }
    bytes.len()
}

/// The lines of a text and the regions that fold: where each line starts, and for a line that
/// opens a bracket closed on a later line, that later line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outline {
    /// The byte offset where each line starts.
    pub starts: Vec<usize>,
    /// For each line, the line that closes the bracket it opens last, when that is a later line.
    pub folds: Vec<Option<usize>>,
}

impl Outline {
    /// Reads where `text`'s lines start and which of them fold. With `fold` off (a text above
    /// 1 MiB, UX-111), nothing folds.
    #[must_use]
    pub fn of(text: &str, fold: bool) -> Self {
        let mut starts = vec![0];
        starts.extend(
            text.bytes()
                .enumerate()
                .filter(|(_, byte)| *byte == b'\n')
                .map(|(index, _)| index.saturating_add(1)),
        );
        let mut folds = vec![None; starts.len()];
        if fold {
            let mut open: Vec<usize> = Vec::new();
            let mut line = 0_usize;
            let bytes = text.as_bytes();
            let mut at = 0;
            while let Some(&byte) = bytes.get(at) {
                match byte {
                    b'\n' => line = line.saturating_add(1),
                    b'"' => {
                        at = string_end(bytes, at).saturating_sub(1);
                    }
                    b'{' | b'[' => open.push(line),
                    b'}' | b']' => {
                        if let Some(opened) = open.pop()
                            && opened < line
                            && let Some(slot) = folds.get_mut(opened)
                            && slot.is_none()
                        {
                            *slot = Some(line);
                        }
                    }
                    _ => {}
                }
                at = at.saturating_add(1);
            }
        }
        Self { starts, folds }
    }

    /// How many lines there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.starts.len()
    }

    /// Whether there is no line, which never happens: an empty text is one empty line.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    /// Line `index` of `text`, without its line break.
    #[must_use]
    pub fn line<'a>(&self, text: &'a str, index: usize) -> &'a str {
        let start = self.starts.get(index).copied().unwrap_or(text.len());
        let end = self
            .starts
            .get(index.saturating_add(1))
            .map_or(text.len(), |next| next.saturating_sub(1));
        text.get(start..end.max(start)).unwrap_or_default()
    }

    /// The line and column, from 1, of byte `offset`; the column counts characters.
    #[must_use]
    pub fn place(&self, text: &str, offset: usize) -> TextPlace {
        self.place_after(text, offset, None, &mut 0)
    }

    /// [`Outline::place`], counting on from `last`, an earlier place, when it is on the same line:
    /// so the places of many offsets in their order read each line once, however long it is.
    /// Adds the bytes read to `work`.
    fn place_after(
        &self,
        text: &str,
        offset: usize,
        last: Option<TextPlace>,
        work: &mut usize,
    ) -> TextPlace {
        let line = self
            .starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        let number = line.saturating_add(1);
        let (start, column) = last
            .filter(|last| last.line == number && last.offset <= offset)
            .map_or_else(
                || (self.starts.get(line).copied().unwrap_or(0), 1),
                |last| (last.offset, last.column),
            );
        let before = text.get(start..offset.max(start)).unwrap_or_default();
        *work = work.saturating_add(before.len());
        TextPlace {
            line: number,
            column: column.saturating_add(before.chars().count()),
            offset,
        }
    }

    /// The byte offset of the line and column `place`, both from 1.
    #[must_use]
    pub fn offset(&self, text: &str, line: usize, column: usize) -> usize {
        let start = self
            .starts
            .get(line.saturating_sub(1))
            .copied()
            .unwrap_or(text.len());
        let rest = text.get(start..).unwrap_or_default();
        rest.char_indices()
            .nth(column.saturating_sub(1))
            .map_or(text.len(), |(index, _)| start.saturating_add(index))
    }
}

/// A place in a text: line and column from 1, the column in characters, and the byte offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextPlace {
    pub line: usize,
    pub column: usize,
    pub offset: usize,
}

/// `text`, a JSON text FireCraft wrote, with every character [`must_escape`] names inside a
/// string written as a `\u` escape: the same JSON, which reads back to the same value, with
/// nothing invisible or reordering in it (SEC-030, UX-128).
#[must_use]
pub fn inert_json(text: &str) -> String {
    if text.is_ascii() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    for character in text.chars() {
        if in_string && !escaped && character != '"' && must_escape(character) {
            let mut units = [0_u16; 2];
            for unit in character.encode_utf16(&mut units) {
                out.push('\\');
                out.push(char::from(b'u'));
                out.push_str(&format!("{unit:0width$x}", width = UNICODE_ESCAPE_DIGITS));
            }
            continue;
        }
        out.push(character);
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
        } else if character == '"' {
            in_string = true;
        }
    }
    out
}

/// A document's fields as the JSON view and editor show them: Typed JSON, indented, inert.
#[must_use]
pub fn fields_text(fields: &Map, this: &DatabaseName) -> String {
    inert_json(&model_json::write(
        &encode_fields(fields, this),
        Style::Indented,
    ))
}

/// A document's fields as plain JSON (JOB-044), indented, inert: the labeled lossy choice of
/// FS-027.
#[must_use]
pub fn plain_fields_text(fields: &Map, this: &DatabaseName) -> String {
    inert_json(&model_json::write(
        &plain_fields(fields, this),
        Style::Indented,
    ))
}

/// One value as Typed JSON, indented, inert.
#[must_use]
pub fn value_text(value: &Value, this: &DatabaseName) -> String {
    inert_json(&model_json::write(&encode(value, this), Style::Indented))
}

/// One value as plain JSON, indented, inert.
#[must_use]
pub fn plain_value_text(value: &Value, this: &DatabaseName) -> String {
    inert_json(&model_json::write(&plain(value, this), Style::Indented))
}

/// A problem with an edited text: what is wrong, said in words, where it is when that is
/// known, and the field it concerns. The field path is the document's data: it is drawn inert
/// and is never in an error's facts (SEC-091).
#[derive(Clone, PartialEq, Eq)]
pub struct Problem {
    pub message: String,
    pub at: Option<TextPlace>,
    pub field: Option<String>,
}

impl Problem {
    /// The message with its place and field, as it is shown and said (UX-112, UX-129).
    #[must_use]
    pub fn said(&self) -> String {
        let mut said = self.message.clone();
        if let Some(field) = &self.field {
            said = tr!(
                "{field}: {message}",
                field = value::inert(field).0,
                message = said
            );
        }
        if let Some(at) = self.at {
            said = tr!(
                "Line {line}, column {column}: {message}",
                line = at.line.to_string(),
                column = at.column.to_string(),
                message = said,
            );
        }
        said
    }
}

/// What the editor knows of the document it edits.
#[derive(Clone, Copy, Debug)]
pub struct EditContext<'a> {
    /// The database's edition, whose limits apply (Standard when it is not known, FS-004).
    pub edition: Edition,
    pub this: &'a DatabaseName,
    /// The document's path, which is not edited.
    pub path: &'a DocumentPath,
    /// The fields as they were read, the editor opened with.
    pub opened: &'a Map,
}

/// The result of checking an edited text: the fields when it decodes, and every problem.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checked {
    /// The decoded fields, when the text is Typed JSON of a map.
    pub fields: Option<Map>,
    /// The problems, the first where it is in the text.
    pub problems: Vec<Problem>,
    /// How many problems there are beyond those listed (FS-093).
    pub unlisted: usize,
    /// The document's computed size (FS-028), when it decodes.
    pub size: Option<u64>,
}

impl Checked {
    /// Whether the text may be saved.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.fields.is_some() && self.problems.is_empty() && self.unlisted == 0
    }
}

/// Checks an edited text as the user types (UX-112, FS-086, FS-093, FS-094): read by the model,
/// decoded as Typed JSON of a map, every value FireCraft does not edit as it was opened, or its
/// field removed, and judged by `validate_write` with the edition's limits.
///
/// The work is linear in the text and the fields opened, however many problems there are: at most
/// [`MAX_VIOLATIONS`] of a kind are listed and the rest counted, and one walk of the text finds
/// the places of all those listed.
#[must_use]
pub fn check(text: &str, cx: &EditContext<'_>) -> Checked {
    check_counting(text, cx, &mut 0)
}

/// The largest text that [`check`] reads for a database of this edition, in bytes.
#[must_use]
pub fn max_text_bytes(edition: Edition) -> usize {
    usize::try_from(edition.max_document_bytes())
        .unwrap_or(usize::MAX)
        .saturating_mul(JSON_TEXT_PER_DOCUMENT_BYTE)
}

/// [`check`], adding to `work` the bytes read to find the places of the problems.
fn check_counting(text: &str, cx: &EditContext<'_>, work: &mut usize) -> Checked {
    let outline = Outline::of(text, false);
    let max_bytes = max_text_bytes(cx.edition);
    let limits = Limits {
        max_bytes,
        max_depth: MAX_JSON_DEPTH,
    };
    let json = match model_json::read(text.as_bytes(), limits) {
        Ok(json) => json,
        Err(error) => {
            return Checked {
                problems: vec![read_problem(error, max_bytes, text, &outline)],
                ..Checked::default()
            };
        }
    };
    let value = match typed_json::decode(&json, cx.this) {
        Ok(value) => value,
        Err(error) => {
            let path = error.path();
            let steps = path
                .iter()
                .map(|step| match step {
                    Step::Member(name) => StepRef::Field(name),
                    Step::Index(index) => StepRef::Index(*index),
                })
                .collect();
            let at = locate_all(text, &[steps], None, work)
                .first()
                .map(|offset| outline.place(text, *offset));
            return Checked {
                problems: vec![Problem {
                    message: decode_text(&error),
                    at,
                    field: None,
                }],
                ..Checked::default()
            };
        }
    };
    let Value::Map(fields) = value else {
        return Checked {
            problems: vec![Problem {
                message: tr!("The document's fields must be one JSON object of fields."),
                at: Some(outline.place(text, 0)),
                field: None,
            }],
            ..Checked::default()
        };
    };
    let mut listed: Vec<Listed> = Vec::new();
    let mut unlisted = 0_usize;
    diff::each_change(cx.opened, &fields, &mut |change| {
        // Removing the field that holds such a value writes no value: it is a removal as any
        // other (FS-084, FS-094). A field given another name is a removal and an added value,
        // and the added value is refused.
        let removes_field = change.kind == diff::ChangeKind::Removed
            && matches!(change.path.last(), Some(StepRef::Field(_)));
        let touches = || {
            [change.before, change.after]
                .into_iter()
                .flatten()
                .any(Value::holds_read_only)
        };
        if removes_field || !touches() {
            return;
        }
        if listed.len() >= MAX_VIOLATIONS {
            unlisted = unlisted.saturating_add(1);
            return;
        }
        let path = DiffPath::of(change.path);
        listed.push(Listed {
            message: tr!(
                "This value is one FireCraft does not edit (a vector, or a map with a name reserved by Firestore); it must stay as it was read, or its field be removed."
            ),
            field: Some(path.text()),
            path: Some(path),
        });
    });
    let violations = validate_write(cx.edition, cx.this, cx.path, &fields);
    unlisted = unlisted.saturating_add(violations.unlisted());
    for violation in violations.listed() {
        let (path, field) = match &violation.place {
            Place::Document => (None, None),
            Place::Field(path) => (
                Some(DiffPath(
                    path.segments()
                        .iter()
                        .cloned()
                        .map(diff::Step::Field)
                        .collect(),
                )),
                Some(path.format()),
            ),
        };
        listed.push(Listed {
            message: rule_text(violation.rule),
            field,
            path,
        });
    }
    let problems = placed(text, &outline, listed, cx.this, work);
    let size = firecraft_model::firestore::document_size(cx.path, &fields);
    Checked {
        fields: Some(fields),
        problems,
        unlisted,
        size: Some(size),
    }
}

/// A problem listed, before its place in the text is known.
struct Listed {
    message: String,
    field: Option<String>,
    path: Option<DiffPath>,
}

/// The problems `listed`, each with its place in the text: the first in the text first, since it
/// is the one marked (UX-112), and those without a place last.
fn placed(
    text: &str,
    outline: &Outline,
    listed: Vec<Listed>,
    this: &DatabaseName,
    work: &mut usize,
) -> Vec<Problem> {
    let paths = listed
        .iter()
        .filter_map(|problem| problem.path.as_ref())
        .map(|path| {
            path.0
                .iter()
                .map(|step| match step {
                    diff::Step::Field(name) => StepRef::Field(name),
                    diff::Step::Index(index) => StepRef::Index(*index),
                })
                .collect()
        })
        .collect::<Vec<Vec<_>>>();
    let mut offsets = if paths.is_empty() {
        Vec::new()
    } else {
        locate_all(text, &paths, Some(&map_marker(this)), work)
    }
    .into_iter();
    let mut found = listed
        .into_iter()
        .map(|problem| {
            let offset = problem.path.as_ref().and_then(|_| offsets.next());
            (offset, problem)
        })
        .collect::<Vec<_>>();
    found.sort_by_key(|(offset, _)| offset.unwrap_or(usize::MAX));
    let mut last: Option<TextPlace> = None;
    found
        .into_iter()
        .map(|(offset, problem)| {
            if let Some(offset) = offset {
                last = Some(outline.place_after(text, offset, last, work));
            }
            Problem {
                message: problem.message,
                at: offset.and(last),
                field: problem.field,
            }
        })
        .collect()
}

fn read_problem(error: ReadError, max_bytes: usize, text: &str, outline: &Outline) -> Problem {
    let place = |location: firecraft_model::json::Location| {
        let line = usize::try_from(location.line).unwrap_or(usize::MAX);
        let column = usize::try_from(location.column).unwrap_or(usize::MAX);
        Some(outline.place(text, outline.offset(text, line, column)))
    };
    let (message, at) = match error {
        ReadError::TooLarge => (
            tr!(
                "The text is larger than {limit} bytes, more than a document of this database can hold.",
                limit = number(max_bytes)
            ),
            None,
        ),
        ReadError::NotJson(location) => (tr!("This is not valid JSON here."), place(location)),
        ReadError::TooDeep(location) => (tr!("The JSON is nested too deep here."), place(location)),
        ReadError::RepeatedName(location) => (
            tr!("This name is already a member of the same object."),
            place(location),
        ),
    };
    Problem {
        message,
        at,
        field: None,
    }
}

/// What a Typed JSON decoding problem is, in words.
#[must_use]
pub fn decode_text(error: &DecodeError) -> String {
    match error.rule() {
        DecodeRule::IntegerOutOfRange => {
            tr!("An integer must be within -9223372036854775808 to 9223372036854775807.")
        }
        DecodeRule::IntInvalid => tr!("$int must hold a string of decimal digits."),
        DecodeRule::DoubleInvalid => {
            tr!("$double must hold a number, or \"NaN\", \"Infinity\", \"-Infinity\" or \"-0\".")
        }
        DecodeRule::DoubleOutOfRange => tr!("This number is too large for a double."),
        DecodeRule::TimestampInvalid => {
            tr!("$timestamp must hold RFC 3339 text in UTC, such as 2026-12-19T10:15:30.123456Z.")
        }
        DecodeRule::TimestampOutOfRange => {
            tr!("A timestamp must be within 0001-01-01T00:00:00Z and 9999-12-31T23:59:59.999999Z.")
        }
        DecodeRule::GeoPointInvalid => {
            tr!("$geopoint must hold an object of exactly latitude and longitude.")
        }
        DecodeRule::ReferenceInvalid => tr!(
            "$reference must hold a document path, or an object of a database's full name and a path."
        ),
        DecodeRule::BytesInvalid => tr!("$bytes must hold standard base64 with padding."),
        DecodeRule::VectorInvalid => tr!("$vector must hold an array of numbers."),
        DecodeRule::MapInvalid => tr!("$map must hold an object."),
        DecodeRule::UnknownMarker => {
            tr!("A name beginning with $ alone in an object must be a Typed JSON marker.")
        }
        DecodeRule::MarkerAmongMembers => {
            tr!("A name beginning with $ may not stand among other members; wrap the map in $map.")
        }
        DecodeRule::TooDeep => tr!("Arrays and maps are nested too deep here."),
        _ => tr!("This is not valid Typed JSON."),
    }
}

/// What a broken rule of a write is, in words (FS-081, FS-083, FS-093).
#[must_use]
pub fn rule_text(rule: WriteRule) -> String {
    match rule {
        WriteRule::DocumentTooLarge { size, limit } => tr!(
            "The document is {size} bytes, above its limit of {limit} bytes.",
            size = number(size),
            limit = number(limit)
        ),
        WriteRule::OutOfRange(range) => range_text(range),
        WriteRule::TooDeep { level } => tr!(
            "Nested {level} levels deep; at most 20 levels are allowed.",
            level = level.to_string()
        ),
        WriteRule::ArrayInArray => {
            tr!("An array directly inside an array is not allowed on a Standard database.")
        }
        WriteRule::FieldName(FieldNameRule::Empty) => tr!("A field name cannot be empty."),
        WriteRule::FieldName(FieldNameRule::TooLong) => {
            tr!("A field name can be at most 1,500 bytes.")
        }
        WriteRule::FieldName(FieldNameRule::Reserved) => {
            tr!("A field name cannot begin and end with two underscores; Firestore reserves them.")
        }
        WriteRule::FieldPathTooLong { bytes } => tr!(
            "The field's path is {bytes} bytes; at most 1,500 are allowed.",
            bytes = number(bytes)
        ),
        WriteRule::Path { rule, .. } => match rule {
            PathRule::NameTooLong => tr!("The document's name is longer than 6 KiB."),
            PathRule::TooDeep => tr!("The document is nested in more than 100 collections."),
            _ => tr!("The document's path is not valid."),
        },
        WriteRule::Reference { rule, .. } => match rule {
            IdRule::Empty => tr!("A reference's path has an empty segment."),
            _ => tr!("A reference's path holds a segment Firestore does not allow."),
        },
    }
}

/// A value outside its range, in words, naming the range or the limit (FS-081).
#[must_use]
pub fn range_text(range: RangeRule) -> String {
    match range {
        RangeRule::Integer => {
            tr!("An integer must be within -9223372036854775808 to 9223372036854775807.")
        }
        RangeRule::Timestamp => {
            tr!("A timestamp must be within 0001-01-01T00:00:00Z and 9999-12-31T23:59:59.999999Z.")
        }
        RangeRule::Latitude => tr!("A latitude must be within -90 to 90."),
        RangeRule::Longitude => tr!("A longitude must be within -180 to 180."),
        RangeRule::StringSize { limit } => tr!(
            "A string can be at most {limit} bytes on this database.",
            limit = number(limit)
        ),
        RangeRule::BytesSize { limit } => tr!(
            "Bytes can be at most {limit} bytes on this database.",
            limit = number(limit)
        ),
    }
}

/// Format (UX-216): the text read by the model and written again, indented, with every number
/// kept as it was typed. A text the model refuses is left as it is, with the problem.
///
/// # Errors
///
/// The problem that keeps the text from being read.
pub fn format_text(text: &str) -> Result<String, Problem> {
    let outline = Outline::of(text, false);
    let limits = Limits {
        max_bytes: text.len(),
        max_depth: MAX_JSON_DEPTH,
    };
    model_json::read(text.as_bytes(), limits)
        .map(|json| inert_json(&model_json::write(&json, Style::Indented)))
        .map_err(|error| read_problem(error, text.len(), text, &outline))
}

/// Where each of `paths` leads in `text`, which the model has read: the byte offset of a member's
/// name or of an item, or for a path that is not in the text (a field removed) that of the nearest
/// place on its way that is. With the name of the map marker, a map written as `{"$map": …}` is
/// looked into, so that a field path finds its field.
///
/// One walk of the text finds them all: no byte is read twice but a name's, which is decoded.
/// Adds the bytes read to `work`.
fn locate_all(
    text: &str,
    paths: &[Vec<StepRef<'_>>],
    map_marker: Option<&str>,
    work: &mut usize,
) -> Vec<usize> {
    let mut wanted = Wanted::default();
    for path in paths {
        let mut node = &mut wanted;
        for step in path {
            node = match step {
                StepRef::Field(name) => node.members.entry(name).or_default(),
                StepRef::Index(index) => node.items.entry(*index).or_default(),
            };
        }
    }
    let start = skip_space(text.as_bytes(), 0);
    let mut walk = Locating {
        text,
        map_marker,
        work,
    };
    // A text that ends early leaves what was not reached at the nearest place.
    let _ = walk.value(start, &mut wanted);
    paths
        .iter()
        .map(|path| {
            let mut node = &wanted;
            let mut found = start;
            for step in path {
                let next = match step {
                    StepRef::Field(name) => node.members.get(name),
                    StepRef::Index(index) => node.items.get(index),
                };
                let Some((next, at)) = next.and_then(|next| Some((next, next.found?))) else {
                    break;
                };
                found = at;
                node = next;
            }
            found
        })
        .collect()
}

/// The places looked for below one place, and where that one was found.
#[derive(Default)]
struct Wanted<'a> {
    members: HashMap<&'a str, Self>,
    items: HashMap<usize, Self>,
    found: Option<usize>,
}

/// The one walk of a text that finds the places wanted.
struct Locating<'t, 'w> {
    text: &'t str,
    map_marker: Option<&'t str>,
    work: &'w mut usize,
}

impl Locating<'_, '_> {
    /// Counts the bytes from `from` to `to` as read, and gives `to`.
    fn read(&mut self, from: usize, to: usize) -> usize {
        *self.work = self.work.saturating_add(to.saturating_sub(from));
        to
    }

    fn space(&mut self, at: usize) -> usize {
        let end = skip_space(self.text.as_bytes(), at);
        self.read(at, end)
    }

    fn skip(&mut self, at: usize) -> Option<usize> {
        let end = skip_value(self.text.as_bytes(), at)?;
        Some(self.read(at, end))
    }

    /// Reads the value at `at`, noting the places `wanted` below it, and gives its end. A value
    /// nothing is wanted in is skipped. The recursion is as deep as the paths wanted.
    fn value(&mut self, at: usize, wanted: &mut Wanted<'_>) -> Option<usize> {
        match self.text.as_bytes().get(at) {
            Some(b'{') if !wanted.members.is_empty() => self.object(at, wanted),
            Some(b'[') if !wanted.items.is_empty() => self.array(at, wanted),
            _ => self.skip(at),
        }
    }

    fn object(&mut self, at: usize, wanted: &mut Wanted<'_>) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let mut index = self.space(at.saturating_add(1));
        while bytes.get(index) == Some(&b'"') {
            let key_end = string_end(bytes, index);
            let raw = self.text.get(index..key_end)?;
            let read = model_json::read(raw.as_bytes(), small_limits(raw.len())).ok()?;
            let name = read.as_str()?;
            self.read(index, key_end);
            let colon = self.space(key_end);
            let value = self.space(colon.saturating_add(1));
            // Decoded text holds a marker alone in its object: what it wraps is the map itself.
            let wraps = self.map_marker == Some(name) && bytes.get(value) == Some(&b'{');
            let end = if wraps {
                self.value(value, wanted)?
            } else if let Some(member) = wanted.members.get_mut(name) {
                member.found = Some(index);
                self.value(value, member)?
            } else {
                self.skip(value)?
            };
            let after = self.space(end);
            if bytes.get(after) != Some(&b',') {
                return Some(after.saturating_add(1));
            }
            index = self.space(after.saturating_add(1));
        }
        Some(index.saturating_add(1))
    }

    fn array(&mut self, at: usize, wanted: &mut Wanted<'_>) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let mut index = self.space(at.saturating_add(1));
        if bytes.get(index) == Some(&b']') {
            return Some(index.saturating_add(1));
        }
        let mut item = 0_usize;
        loop {
            let end = if let Some(place) = wanted.items.get_mut(&item) {
                place.found = Some(index);
                self.value(index, place)?
            } else {
                self.skip(index)?
            };
            let after = self.space(end);
            if bytes.get(after) != Some(&b',') {
                return Some(after.saturating_add(1));
            }
            index = self.space(after.saturating_add(1));
            item = item.saturating_add(1);
        }
    }
}

/// The name of the marker that wraps a map with a name beginning with `$`, as the encoder
/// writes it.
fn map_marker(this: &DatabaseName) -> String {
    let sample = Value::Map([(String::from('$'), Value::Null)].into_iter().collect());
    encode(&sample, this)
        .as_object()
        .and_then(|members| members.first().map(|(name, _)| name.clone()))
        .unwrap_or_default()
}

fn skip_space(bytes: &[u8], at: usize) -> usize {
    scan(bytes, at, |byte| {
        matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
    })
}

/// One past the end of the JSON value that starts at `at`, in a text the model has read.
fn skip_value(bytes: &[u8], at: usize) -> Option<usize> {
    match bytes.get(at)? {
        b'"' => Some(string_end(bytes, at)),
        b'{' | b'[' => {
            let mut depth = 0_usize;
            let mut index = at;
            while let Some(&byte) = bytes.get(index) {
                match byte {
                    b'"' => {
                        index = string_end(bytes, index);
                        continue;
                    }
                    b'{' | b'[' => depth = depth.saturating_add(1),
                    b'}' | b']' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return Some(index.saturating_add(1));
                        }
                    }
                    _ => {}
                }
                index = index.saturating_add(1);
            }
            None
        }
        _ => Some(scan(bytes, at, |byte| {
            !matches!(byte, b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
        })),
    }
}

/// One past the end of the string or of the flat object that starts at `at`: an object that holds
/// strings and numbers and no other object or array, as the value of a timestamp or a reference
/// does. `None` for anything else, at the first byte that shows it, and for a string not closed on
/// its line. So reading one value after another, in a text that need not be JSON, reads no byte
/// more than twice. Adds the bytes read to `work`.
fn flat_value_end(bytes: &[u8], at: usize, work: &mut usize) -> Option<usize> {
    let object = match bytes.get(at)? {
        b'"' => false,
        b'{' => true,
        _ => return None,
    };
    let mut in_string = !object;
    let mut index = at.saturating_add(1);
    while let Some(&byte) = bytes.get(index) {
        *work = work.saturating_add(1);
        index = index.saturating_add(1);
        match (in_string, byte) {
            (true, b'\\') => index = index.saturating_add(1),
            (true, b'"') if !object => return Some(index),
            (_, b'"') => in_string = !in_string,
            (true, b'\n') | (false, b'{' | b'[' | b']') => return None,
            (false, b'}') => return Some(index),
            _ => {}
        }
    }
    None
}

/// The string value around byte `offset` of `text`, when it is a link (SEC-032): what **Open
/// link** opens, through its caller.
#[must_use]
pub fn link_at(text: &str, outline: &Outline, offset: usize) -> Option<String> {
    let string = string_at(text, outline, offset)?;
    value::link(&string).map(str::to_owned)
}

/// The string value around byte `offset` of `text`.
#[must_use]
pub fn string_at(text: &str, outline: &Outline, offset: usize) -> Option<String> {
    let place = outline.place(text, offset);
    let line_index = place.line.saturating_sub(1);
    let line = outline.line(text, line_index);
    let start = outline.starts.get(line_index).copied()?;
    let within = offset.saturating_sub(start);
    let markers = Markers {
        snippets: Vec::new(),
    };
    let token = lex_line(line, &markers).into_iter().find(|token| {
        token.piece == Piece::String && token.range.start <= within && within <= token.range.end
    })?;
    let raw = line.get(token.range)?;
    let read = model_json::read(raw.as_bytes(), small_limits(raw.len())).ok()?;
    read.as_str().map(str::to_owned)
}

/// What is said of a value beside its line (FS-220).
#[derive(Clone, PartialEq, Eq)]
pub struct Hint {
    /// The number of the line, from 0.
    pub line: usize,
    /// Where the value ends, counted from the start of the line.
    pub end: usize,
    pub said: String,
}

/// What it says is the project's data (SEC-091).
impl std::fmt::Debug for Hint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.line)
            .field(&self.end)
            .finish()
    }
}

/// The inline hints of FS-220, computed from the text alone: for each line that holds a
/// timestamp, the time in the display time zone; for each that holds a reference, its database
/// and path. Each is `(line index, hint)`. The text need not be valid, so that the hints stay
/// while the user types; the work is linear in it all the same.
#[must_use]
pub fn hints(
    text: &str,
    outline: &Outline,
    markers: &Markers,
    cx: &ShowContext<'_>,
) -> Vec<(usize, String)> {
    let hints = placed_hints(text, outline, markers, cx).into_iter();
    hints.map(|hint| (hint.line, hint.said)).collect()
}

/// [`hints`], each with the place of its value.
#[must_use]
pub fn placed_hints(
    text: &str,
    outline: &Outline,
    markers: &Markers,
    cx: &ShowContext<'_>,
) -> Vec<Hint> {
    hints_counting(text, outline, markers, cx, &mut 0)
}

/// [`hints`], adding to `work` the bytes read to find the values of the markers.
fn hints_counting(
    text: &str,
    outline: &Outline,
    markers: &Markers,
    cx: &ShowContext<'_>,
    work: &mut usize,
) -> Vec<Hint> {
    let timestamp = markers.of(|value| matches!(value, Value::Timestamp(_)), cx.this);
    let reference = markers.of(|value| matches!(value, Value::Reference(_)), cx.this);
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    for index in 0..outline.len() {
        let line = outline.line(text, index);
        if !line.contains('$') {
            continue;
        }
        let start = outline.starts.get(index).copied().unwrap_or(0);
        let tokens = lex_line(line, markers);
        for (at, token) in tokens.iter().enumerate() {
            if token.piece != Piece::Marker {
                continue;
            }
            let name = line
                .get(token.range.start.saturating_add(1)..token.range.end.saturating_sub(1))
                .unwrap_or_default();
            if Some(name) != timestamp && Some(name) != reference {
                continue;
            }
            // The value follows the colon: a string on this line, or an object.
            let Some(value) = tokens.iter().skip(at.saturating_add(1)).find(|token| {
                token.piece != Piece::Space && line.get(token.range.clone()) != Some(":")
            }) else {
                continue;
            };
            let value_start = start.saturating_add(value.range.start);
            let Some(value_end) = flat_value_end(bytes, value_start, work) else {
                continue;
            };
            let Some(raw) = text.get(value_start..value_end) else {
                continue;
            };
            let wrapped = format!(
                "{{{}:{raw}}}",
                line.get(token.range.clone()).unwrap_or_default()
            );
            let Some(decoded) = model_json::read(wrapped.as_bytes(), small_limits(wrapped.len()))
                .ok()
                .and_then(|json| typed_json::decode(&json, cx.this).ok())
            else {
                continue;
            };
            let mut hint = |said: String| {
                // The brace that ends the object of the marker belongs to the value.
                let behind = text.get(value_end..).unwrap_or_default();
                let brace = behind.trim_start();
                let brace = if brace.starts_with('}') {
                    behind.len().saturating_sub(brace.len()).saturating_add(1)
                } else {
                    0
                };
                out.push(Hint {
                    line: index,
                    end: value_end.saturating_add(brace).saturating_sub(start),
                    said,
                });
            };
            match decoded {
                Value::Timestamp(time) => hint(value::timestamp_text(time, cx).0),
                Value::Reference(reference) => {
                    let database = if reference.database.project() == cx.this.project() {
                        reference.database.database().to_owned()
                    } else {
                        reference.database.format()
                    };
                    hint(tr!(
                        "database {database}, path {path}",
                        database = value::inert(&database).0,
                        path = value::inert(&reference.path.format()).0,
                    ));
                }
                _ => {}
            }
        }
    }
    out
}

/// A problem's words and field name the project's data (SEC-091): its `Debug` form shows their
/// sizes and the place only.
impl std::fmt::Debug for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.message.len())
            .field(&self.at)
            .field(&self.field.as_ref().map(String::len))
            .finish()
    }
}

/// A snippet of a reference names this database (SEC-091): the `Debug` form shows the marker
/// and the text's size only.
impl std::fmt::Debug for Snippet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.marker)
            .field(&self.text.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition, Map, Value};
    use firecraft_testkit::covers;

    use super::{EditContext, Markers, Outline, check_counting, fields_text, hints_counting};
    use crate::data_views::settings::DisplaySettings;
    use crate::data_views::value::ShowContext;

    /// How many bytes one check or one pass over the hints may read for each byte of its text.
    const PASSES: usize = 4;

    /// The larger text of each case is this many times the smaller.
    const GROWTH: usize = 4;

    fn this() -> DatabaseName {
        DatabaseName::new("demo-project", "(default)").unwrap()
    }

    /// The bytes one check reads to place its problems, and how many it lists.
    fn placing(text: &str, opened: &Map) -> (usize, usize) {
        let path = DocumentPath::parse("orders/o1").unwrap();
        let mut work = 0;
        let checked = check_counting(
            text,
            &EditContext {
                edition: Edition::Standard,
                this: &this(),
                path: &path,
                opened,
            },
            &mut work,
        );
        (work, checked.problems.len())
    }

    /// The bytes one pass over the hints reads to find the values.
    fn hinting(text: &str) -> usize {
        let settings = DisplaySettings::default();
        let mut work = 0;
        hints_counting(
            text,
            &Outline::of(text, false),
            &Markers::new(&this()),
            &ShowContext {
                settings: &settings,
                this: &this(),
                system: None,
            },
            &mut work,
        );
        work
    }

    /// An array of maps, each with a vector and some text beside it.
    fn vectors(count: usize) -> Vec<Value> {
        (0..count)
            .map(|index| {
                let number = f64::from(u32::try_from(index).unwrap_or(0));
                Value::Map(
                    [
                        (String::from("name"), Value::String("x".repeat(PASSES))),
                        (String::from("v"), Value::Vector(vec![number])),
                    ]
                    .into_iter()
                    .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn placing_the_problems_of_a_check_reads_the_text_a_few_times() {
        covers!("FS-086", "FS-094");
        const ITEMS: usize = 200;
        for count in [ITEMS, ITEMS * GROWTH] {
            let fields = |items: Vec<Value>| -> Map {
                [(String::from("items"), Value::Array(items))]
                    .into_iter()
                    .collect()
            };
            let opened = fields(vectors(count));
            // The first item taken out: every vector after it lies elsewhere than it was read.
            let mut moved = vectors(count);
            moved.remove(0);
            let indented = fields_text(&fields(moved), &this());
            let one_line = indented.lines().map(str::trim).collect::<String>();
            for text in [indented, one_line] {
                let (work, problems) = placing(&text, &opened);
                assert!(problems > 1);
                assert!(work > 0);
                assert!(
                    work <= PASSES.saturating_mul(text.len()),
                    "{work} for {}",
                    text.len()
                );
            }
        }
    }

    #[test]
    fn the_hints_of_a_text_that_is_not_closed_read_it_a_few_times() {
        covers!("FS-086");
        const LINES: usize = 1_000;
        for count in [LINES, LINES * GROWTH] {
            for text in [
                "{\"$reference\":{\n".repeat(count),
                "{\"$reference\":{".repeat(count),
                "{\"$timestamp\":\"\n".repeat(count),
                "\"$reference\":{\"a\":\n".repeat(count),
            ] {
                let work = hinting(&text);
                assert!(work > 0);
                assert!(
                    work <= PASSES.saturating_mul(text.len()),
                    "{work} for {}",
                    text.len()
                );
            }
        }
    }
}
