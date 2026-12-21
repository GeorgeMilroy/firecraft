//! Field names (KC-482) and field paths (KC-480, FS-084).

use std::fmt;

use crate::literal::StaticText;

use super::limits::{MAX_FIELD_PATH_BYTES, MAX_NAME_BYTES};

/// Whether `name` matches `__.*__`: two underscores, anything, two underscores, the four
/// underscores not shared (so `___` does not match and `____` does).
pub(crate) fn is_reserved_name(name: &str) -> bool {
    name.len() >= 4 && name.starts_with("__") && name.ends_with("__")
}

/// The rule of KC-482 that a field name breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldNameRule {
    /// The name is empty.
    Empty,
    /// More than 1,500 bytes of UTF-8.
    TooLong,
    /// The name matches `__.*__`, which Firestore reserves.
    Reserved,
}

impl FieldNameRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::Empty => crate::text!("field_name_empty"),
            Self::TooLong => crate::text!("field_name_too_long"),
            Self::Reserved => crate::text!("field_name_reserved"),
        }
    }
}

/// Checks a field name or map key against KC-482: not empty, at most 1,500 bytes of UTF-8, not
/// matching `__.*__`.
///
/// # Errors
///
/// The [`FieldNameRule`] broken.
pub fn check_field_name(name: &str) -> Result<(), FieldNameRule> {
    if name.is_empty() {
        Err(FieldNameRule::Empty)
    } else if name.len() > MAX_NAME_BYTES {
        Err(FieldNameRule::TooLong)
    } else if is_reserved_name(name) {
        Err(FieldNameRule::Reserved)
    } else {
        Ok(())
    }
}

/// A path to a field: the names from a top-level field down through maps, never empty.
///
/// It is written as KC-480 and FS-084 say ([`FieldPath::format`]) and read back by
/// [`FieldPath::parse`]. Its `Debug` form gives the number of segments only.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FieldPath {
    segments: Vec<String>,
}

impl fmt::Debug for FieldPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FieldPath(<{} segments>)", self.segments.len())
    }
}

/// The rule a field path's text breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldPathRule {
    /// The text is empty, or a segment between two dots is.
    EmptySegment,
    /// An unquoted segment holds a character outside `[A-Za-z0-9_]`, or starts with a digit.
    UnquotedCharacter,
    /// A backtick opens a segment that no backtick closes.
    Unclosed,
    /// A backslash in a quoted segment is followed by a character other than `\` or `` ` ``
    /// (FS-084, KC-542).
    Escape,
    /// A quoted segment is not followed by a dot or the end.
    AfterQuote,
    /// More than 1,500 bytes as [`FieldPath::byte_len`] measures them (KC-480).
    TooLong,
}

impl FieldPathRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::EmptySegment => crate::text!("field_path_empty_segment"),
            Self::UnquotedCharacter => crate::text!("field_path_unquoted_character"),
            Self::Unclosed => crate::text!("field_path_unclosed"),
            Self::Escape => crate::text!("field_path_escape"),
            Self::AfterQuote => crate::text!("field_path_after_quote"),
            Self::TooLong => crate::text!("field_path_too_long"),
        }
    }
}

/// Why a field path's text was refused: the rule, and the character, counted from 1, where it
/// was found. Neither is any of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FieldPathError {
    /// The rule broken.
    pub rule: FieldPathRule,
    /// The character, from 1, at which it was found.
    pub at: usize,
}

/// Whether `name` may be written without backticks: `[A-Za-z_][A-Za-z0-9_]*` (KC-480).
fn is_plain(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

impl FieldPath {
    /// The path of `segments`; `None` when there is none or one is empty.
    #[must_use]
    pub fn new(segments: Vec<String>) -> Option<Self> {
        (!segments.is_empty() && segments.iter().all(|segment| !segment.is_empty()))
            .then_some(Self { segments })
    }

    /// The path of the top-level field `name`; `None` when `name` is empty.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        Self::new(vec![name.to_owned()])
    }

    /// This path followed by `name`; `None` when `name` is empty.
    #[must_use]
    pub fn child(&self, name: &str) -> Option<Self> {
        if name.is_empty() {
            return None;
        }
        let mut segments = self.segments.clone();
        segments.push(name.to_owned());
        Some(Self { segments })
    }

    /// The names, from the top-level field down.
    #[must_use]
    pub fn segments(&self) -> &[String] {
        &self.segments
    }

    /// The path as KC-480 writes it: segments joined by `.`; a segment that is not
    /// `[A-Za-z_][A-Za-z0-9_]*` in backticks, inside which a backslash is written as two
    /// backslashes and a backtick as a backslash and a backtick, and no other character is
    /// escaped (FS-084).
    #[must_use]
    pub fn format(&self) -> String {
        let mut out = String::new();
        for (index, segment) in self.segments.iter().enumerate() {
            if index > 0 {
                out.push('.');
            }
            if is_plain(segment) {
                out.push_str(segment);
            } else {
                out.push('`');
                for character in segment.chars() {
                    if matches!(character, '\\' | '`') {
                        out.push('\\');
                    }
                    out.push(character);
                }
                out.push('`');
            }
        }
        out
    }

    /// The length in bytes of [`FieldPath::format`]: the text, backticks and escapes included.
    #[must_use]
    pub fn formatted_len(&self) -> usize {
        self.format().len()
    }

    /// The measure KC-480's 1,500 bytes are held to: the UTF-8 bytes of the names plus one byte
    /// for each separator, without the backticks and backslashes of the quoted form, so that
    /// every valid field name is a valid path of one segment. How Google counts is not
    /// recorded; the server stays the judge of a path this measure lets through.
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.segments
            .iter()
            .fold(self.segments.len().saturating_sub(1), |sum, segment| {
                sum.saturating_add(segment.len())
            })
    }

    /// Reads the text [`FieldPath::format`] writes. An unquoted segment must be
    /// `[A-Za-z_][A-Za-z0-9_]*`; a quoted one may hold any character, a backslash only before a
    /// backslash or a backtick (FS-084: the emulator accepts a backslash before another character
    /// but then names neither field, KC-542). The path read is held to 1,500 bytes as
    /// [`FieldPath::byte_len`] measures it.
    ///
    /// # Errors
    ///
    /// [`FieldPathError`]: the rule and the character where it was broken; a path too long at
    /// character 1.
    pub fn parse(text: &str) -> Result<Self, FieldPathError> {
        let too_long = FieldPathError {
            rule: FieldPathRule::TooLong,
            at: 1,
        };
        // The quoted text of a path within the limit is at most two and a half times as long
        // (every character escaped, every one-byte segment quoted): anything longer is refused
        // before it is read.
        if text.len() > MAX_FIELD_PATH_BYTES.saturating_mul(3) {
            return Err(too_long);
        }
        let path = Self::read(text)?;
        if path.byte_len() > MAX_FIELD_PATH_BYTES {
            return Err(too_long);
        }
        Ok(path)
    }

    fn read(text: &str) -> Result<Self, FieldPathError> {
        let mut segments = Vec::new();
        let mut chars = text.chars().enumerate().peekable();
        let refuse = |rule, index: usize| FieldPathError {
            rule,
            at: index.saturating_add(1),
        };
        loop {
            let Some(&(start, first)) = chars.peek() else {
                return Err(refuse(FieldPathRule::EmptySegment, text.chars().count()));
            };
            let mut segment = String::new();
            if first == '`' {
                chars.next();
                let mut closed = false;
                while let Some((index, character)) = chars.next() {
                    match character {
                        '`' => {
                            closed = true;
                            break;
                        }
                        '\\' => match chars.next() {
                            Some((_, escaped @ ('\\' | '`'))) => segment.push(escaped),
                            _ => return Err(refuse(FieldPathRule::Escape, index)),
                        },
                        other => segment.push(other),
                    }
                }
                if !closed {
                    return Err(refuse(FieldPathRule::Unclosed, start));
                }
                if segment.is_empty() {
                    return Err(refuse(FieldPathRule::EmptySegment, start));
                }
                match chars.peek() {
                    None | Some((_, '.')) => {}
                    Some(&(index, _)) => return Err(refuse(FieldPathRule::AfterQuote, index)),
                }
            } else {
                while let Some(&(index, character)) = chars.peek() {
                    if character == '.' {
                        break;
                    }
                    let allowed = character.is_ascii_alphabetic()
                        || character == '_'
                        || (character.is_ascii_digit() && !segment.is_empty());
                    if !allowed {
                        return Err(refuse(FieldPathRule::UnquotedCharacter, index));
                    }
                    segment.push(character);
                    chars.next();
                }
                if segment.is_empty() {
                    return Err(refuse(FieldPathRule::EmptySegment, start));
                }
            }
            segments.push(segment);
            match chars.next() {
                None => return Ok(Self { segments }),
                Some((index, '.')) => {
                    if chars.peek().is_none() {
                        return Err(refuse(FieldPathRule::EmptySegment, index.saturating_add(1)));
                    }
                }
                Some((index, _)) => return Err(refuse(FieldPathRule::AfterQuote, index)),
            }
        }
    }
}
