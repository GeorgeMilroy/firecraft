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

use std::ops::Range;

use firecraft_i18n::tr;
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, FieldNameRule, GeoPoint, IdRule, Map, PathRule, Place,
    RangeRule, Timestamp, Value, WriteRule, validate_write,
};
use firecraft_model::json::{self as model_json, Limits, ReadError, Style};
use firecraft_model::must_escape;
use firecraft_model::typed_json::{
    self, DecodeError, DecodeRule, MAX_JSON_DEPTH, Step, encode, encode_fields, plain, plain_fields,
};

use super::diff::{self, DiffPath};
use super::value::{self, ShowContext};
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
fn string_end(bytes: &[u8], at: usize) -> usize {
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
        let line = self
            .starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        let start = self.starts.get(line).copied().unwrap_or(0);
        let column = text
            .get(start..offset.max(start))
            .map_or(0, |before| before.chars().count());
        TextPlace {
            line: line.saturating_add(1),
            column: column.saturating_add(1),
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
/// decoded as Typed JSON of a map, every value FireCraft does not edit as it was opened, and
/// judged by `validate_write` with the edition's limits.
#[must_use]
pub fn check(text: &str, cx: &EditContext<'_>) -> Checked {
    let outline = Outline::of(text, false);
    let max_bytes = usize::try_from(cx.edition.max_document_bytes())
        .unwrap_or(usize::MAX)
        .saturating_mul(JSON_TEXT_PER_DOCUMENT_BYTE);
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
            let at = locate(text, &error.path(), None).map(|offset| outline.place(text, offset));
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
    let mut problems = Vec::new();
    for change in diff::diff_fields(Some(cx.opened), Some(&fields)).changes {
        let touches = [change.before.as_ref(), change.after.as_ref()]
            .into_iter()
            .flatten()
            .any(holds_read_only);
        if touches {
            problems.push(Problem {
                message: tr!(
                    "This value is one FireCraft does not edit (a vector, or a map with a name reserved by Firestore); it must stay as it was read."
                ),
                at: locate_field(text, &change.path, cx.this)
                    .map(|offset| outline.place(text, offset)),
                field: Some(change.path.text()),
            });
        }
    }
    let violations = validate_write(cx.edition, cx.this, cx.path, &fields);
    let unlisted = violations.unlisted();
    for violation in violations.listed() {
        let (at, field) = match &violation.place {
            Place::Document => (None, None),
            Place::Field(path) => {
                let steps = DiffPath(
                    path.segments()
                        .iter()
                        .cloned()
                        .map(diff::Step::Field)
                        .collect(),
                );
                (
                    locate_field(text, &steps, cx.this).map(|offset| outline.place(text, offset)),
                    Some(path.format()),
                )
            }
        };
        problems.push(Problem {
            message: rule_text(violation.rule),
            at,
            field,
        });
    }
    // The first problem in the text comes first: it is the one marked (UX-112).
    problems.sort_by_key(|problem| problem.at.map_or(usize::MAX, |at| at.offset));
    let size = firecraft_model::firestore::document_size(cx.path, &fields);
    Checked {
        fields: Some(fields),
        problems,
        unlisted,
        size: Some(size),
    }
}

/// Whether `value` is, or holds at any depth, a value FireCraft does not edit (FS-094).
#[must_use]
pub fn holds_read_only(value: &Value) -> bool {
    if value.is_read_only() {
        return true;
    }
    match value {
        Value::Map(map) => map.iter().any(|(_, value)| holds_read_only(value)),
        Value::Array(items) => items.iter().any(holds_read_only),
        _ => false,
    }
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
                limit = max_bytes.to_string()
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
            size = size.to_string(),
            limit = limit.to_string()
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
            bytes = bytes.to_string()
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
            limit = limit.to_string()
        ),
        RangeRule::BytesSize { limit } => tr!(
            "Bytes can be at most {limit} bytes on this database.",
            limit = limit.to_string()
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

/// The byte offset in `text`, which the model has read, of the place `steps` lead to: a
/// member's name, or an item. With the name of the map marker, a map written as `{"$map": …}`
/// is looked into, so that a field path finds its field.
#[must_use]
pub fn locate(text: &str, steps: &[Step], map_marker: Option<&str>) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = skip_space(bytes, 0);
    let mut found = at;
    for step in steps {
        if let Some(marker) = map_marker {
            at = through_map_marker(text, at, marker)?;
        }
        match (step, bytes.get(at)) {
            (Step::Member(name), Some(b'{')) => {
                let (key, value) = members(text, at)?
                    .into_iter()
                    .find(|(member, _, _)| member == name)
                    .map(|(_, key, value)| (key, value))?;
                found = key;
                at = value;
            }
            (Step::Index(index), Some(b'[')) => {
                at = items(text, at)?.get(*index).copied()?;
                found = at;
            }
            _ => return None,
        }
    }
    Some(found)
}

/// [`locate`] for a record's path: its fields' names, and its items.
#[must_use]
pub fn locate_field(text: &str, path: &DiffPath, this: &DatabaseName) -> Option<usize> {
    let marker = map_marker(this);
    let steps = path
        .0
        .iter()
        .map(|step| match step {
            diff::Step::Field(name) => Step::Member(name.clone()),
            diff::Step::Index(index) => Step::Index(*index),
        })
        .collect::<Vec<_>>();
    // A field that is not in the text (one removed) is placed at the nearest place that is.
    (0..=steps.len()).rev().find_map(|count| {
        locate(
            text,
            steps.get(..count).unwrap_or_default(),
            Some(marker.as_str()),
        )
    })
}

/// When the object at `at` is `{"$map": …}`, the start of the object inside; else `at`.
fn through_map_marker(text: &str, at: usize, marker: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(at) != Some(&b'{') {
        return Some(at);
    }
    match members(text, at)?.as_slice() {
        [(name, _, value)] if name == marker && bytes.get(*value) == Some(&b'{') => Some(*value),
        _ => Some(at),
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

/// The members of the object at `at`: each name, read by the model, where the name starts and
/// where its value starts.
fn members(text: &str, at: usize) -> Option<Vec<(String, usize, usize)>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = skip_space(bytes, at.saturating_add(1));
    while bytes.get(index) == Some(&b'"') {
        let key_end = string_end(bytes, index);
        let raw = text.get(index..key_end)?;
        let name = model_json::read(raw.as_bytes(), small_limits(raw.len()))
            .ok()?
            .as_str()?
            .to_owned();
        let colon = skip_space(bytes, key_end);
        let value = skip_space(bytes, colon.saturating_add(1));
        out.push((name, index, value));
        let after = skip_space(bytes, skip_value(bytes, value)?);
        if bytes.get(after) != Some(&b',') {
            break;
        }
        index = skip_space(bytes, after.saturating_add(1));
    }
    Some(out)
}

/// Where each item of the array at `at` starts.
fn items(text: &str, at: usize) -> Option<Vec<usize>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = skip_space(bytes, at.saturating_add(1));
    if bytes.get(index) == Some(&b']') {
        return Some(out);
    }
    loop {
        out.push(index);
        let after = skip_space(bytes, skip_value(bytes, index)?);
        if bytes.get(after) != Some(&b',') {
            break;
        }
        index = skip_space(bytes, after.saturating_add(1));
    }
    Some(out)
}

/// The string value around byte `offset` of `text`, when it is a link (SEC-032): what **Open
/// link** opens, through its caller.
#[must_use]
pub fn link_at(text: &str, outline: &Outline, offset: usize) -> Option<String> {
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
    let string = read.as_str()?;
    value::link(string).map(str::to_owned)
}

/// The inline hints of FS-220, computed from the text alone: for each line that holds a
/// timestamp, the time in the display time zone; for each that holds a reference, its database
/// and path. Each is `(line index, hint)`.
#[must_use]
pub fn hints(
    text: &str,
    outline: &Outline,
    markers: &Markers,
    cx: &ShowContext<'_>,
) -> Vec<(usize, String)> {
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
            let Some(value_end) = skip_value(bytes, value_start) else {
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
            match decoded {
                Value::Timestamp(time) => {
                    out.push((index, value::timestamp_text(time, cx).0));
                }
                Value::Reference(reference) => {
                    let database = if reference.database.project() == cx.this.project() {
                        reference.database.database().to_owned()
                    } else {
                        reference.database.format()
                    };
                    out.push((
                        index,
                        tr!(
                            "database {database}, path {path}",
                            database = value::inert(&database).0,
                            path = value::inert(&reference.path.format()).0,
                        ),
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
