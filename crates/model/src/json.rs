//! JSON as FireCraft reads and writes it: a bounded reader (RFC 8259) and a writer whose
//! strings and canonical form follow the JSON Canonicalization Scheme (RFC 8785).
//!
//! The reader's limits are part of the reading (SEC-061): the size of the input is checked
//! before the first byte is parsed, nesting deeper than the caller allows is refused where it
//! starts, and a failure names a place in the text, never the text itself. It makes one choice
//! of its own: an object that names a member twice is refused, because two members of one name
//! would leave open which one counts.
//!
//! A number keeps the exact text of its token ([`Number`]), so that an integer beyond 2⁵³ and a
//! double are both read without loss; the reader of Typed JSON (JOB-040) asks whether the token
//! had a fraction or an exponent and takes it as `i64` or `f64` accordingly. The writer writes a
//! number as its token, so the caller chooses the form by how it builds the number:
//! [`Number::from_i64`] in decimal, [`Number::from_f64`] in the shortest form of ECMAScript that
//! RFC 8785 prescribes. No float is written through `Display`.

use std::collections::HashSet;

mod number;
mod write;

pub use number::Number;
pub use write::{Style, compare_utf16, write, write_into, write_string};

/// What a document may not exceed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest document, in bytes.
    pub max_bytes: usize,
    /// The deepest nesting: a document that is one object has depth 1.
    pub max_depth: usize,
}

/// A place in a document, counted from 1: the line, and the character within the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Location {
    /// The line, from 1.
    pub line: u64,
    /// The character within the line, from 1.
    pub column: u64,
}

impl Location {
    /// The place of byte `offset` of `input`.
    fn of(input: &[u8], offset: usize) -> Self {
        let before = input.get(..offset).unwrap_or(input);
        let mut line: u64 = 1;
        let mut column: u64 = 1;
        for byte in before {
            if *byte == b'\n' {
                line = line.saturating_add(1);
                column = 1;
            } else if *byte & 0xc0 != 0x80 {
                // A continuation byte of UTF-8 does not start a character.
                column = column.saturating_add(1);
            }
        }
        Self { line, column }
    }
}

/// Why a document was refused: exactly one reason, and no text of the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// Larger than [`Limits::max_bytes`].
    TooLarge,
    /// Nested deeper than [`Limits::max_depth`], at the container that goes too deep.
    TooDeep(Location),
    /// Not JSON, at the first byte that cannot be read.
    NotJson(Location),
    /// An object names a member a second time, at that second name.
    RepeatedName(Location),
}

impl ReadError {
    /// Where the document was refused; `None` for a document refused by its size alone.
    #[must_use]
    pub const fn location(self) -> Option<Location> {
        match self {
            Self::TooLarge => None,
            Self::TooDeep(at) | Self::NotJson(at) | Self::RepeatedName(at) => Some(at),
        }
    }
}

/// One value of a document.
///
/// Its `Debug` form shows the kind of value and how much it holds, never what it holds: a
/// document a service sent may name a project or an account (SEC-041), and a document of a
/// project holds its data (SEC-091).
#[derive(Clone, PartialEq, Eq)]
pub enum Value {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number, with the exact text of its token.
    Number(Number),
    /// A string, decoded.
    String(String),
    /// An array.
    Array(Vec<Self>),
    /// An object, its members in the order of the document.
    Object(Vec<(String, Self)>),
}

impl std::fmt::Debug for Value {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Null => formatter.write_str("Null"),
            Self::Bool(_) => formatter.write_str("Bool"),
            Self::Number(_) => formatter.write_str("Number"),
            Self::String(text) => {
                write!(formatter, "String(<{} characters>)", text.chars().count())
            }
            Self::Array(items) => write!(formatter, "Array(<{} items>)", items.len()),
            Self::Object(members) => write!(formatter, "Object(<{} members>)", members.len()),
        }
    }
}

impl Value {
    /// The member `name` of an object; `None` for another value or a missing member.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Self> {
        match self {
            Self::Object(members) => members
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    /// The text of a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    /// The flag of `true` or `false`.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(flag) => Some(*flag),
            _ => None,
        }
    }

    /// The number, whatever its form.
    #[must_use]
    pub const fn as_number(&self) -> Option<&Number> {
        match self {
            Self::Number(number) => Some(number),
            _ => None,
        }
    }

    /// The value of a number written as a whole number without sign, fraction or exponent that
    /// fits 64 bits: `Some(8080)` for `8080`, `None` for `-1`, `1.0`, `1e3` or
    /// `18446744073709551616` (see [`Number::as_u64`]).
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        self.as_number().and_then(Number::as_u64)
    }

    /// The items of an array.
    #[must_use]
    pub fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    /// The members of an object, in the order of the document.
    #[must_use]
    pub fn as_object(&self) -> Option<&[(String, Self)]> {
        match self {
            Self::Object(members) => Some(members),
            _ => None,
        }
    }

    /// Whether the value is an object.
    #[must_use]
    pub const fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    /// Whether the value is `null`.
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

/// Reads `input` as one JSON document within `limits`.
///
/// # Errors
///
/// [`ReadError`]: too large, too deep, not JSON, or an object naming a member twice.
pub fn read(input: &[u8], limits: Limits) -> Result<Value, ReadError> {
    if input.len() > limits.max_bytes {
        return Err(ReadError::TooLarge);
    }
    if let Err(error) = std::str::from_utf8(input) {
        return Err(ReadError::NotJson(Location::of(input, error.valid_up_to())));
    }
    let mut parser = Parser {
        input,
        at: 0,
        max_depth: limits.max_depth,
    };
    parser.skip_space();
    let value = parser.value(1)?;
    parser.skip_space();
    if parser.at < input.len() {
        return Err(parser.not_json());
    }
    Ok(value)
}

struct Parser<'a> {
    input: &'a [u8],
    at: usize,
    max_depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.input.get(self.at).copied()
    }

    fn advance(&mut self) {
        self.at = self.at.saturating_add(1);
    }

    fn not_json(&self) -> ReadError {
        ReadError::NotJson(Location::of(self.input, self.at))
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.advance();
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), ReadError> {
        if self.peek() == Some(byte) {
            self.advance();
            Ok(())
        } else {
            Err(self.not_json())
        }
    }

    fn literal(&mut self, word: &[u8], value: Value) -> Result<Value, ReadError> {
        for expected in word {
            self.expect(*expected)?;
        }
        Ok(value)
    }

    fn value(&mut self, depth: usize) -> Result<Value, ReadError> {
        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => self.string().map(Value::String),
            Some(b't') => self.literal(b"true", Value::Bool(true)),
            Some(b'f') => self.literal(b"false", Value::Bool(false)),
            Some(b'n') => self.literal(b"null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.not_json()),
        }
    }

    fn enter(&self, depth: usize) -> Result<(), ReadError> {
        if depth > self.max_depth {
            Err(ReadError::TooDeep(Location::of(self.input, self.at)))
        } else {
            Ok(())
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, ReadError> {
        self.enter(depth)?;
        self.advance();
        let mut members = Vec::new();
        let mut names = HashSet::new();
        self.skip_space();
        if self.peek() == Some(b'}') {
            self.advance();
            return Ok(Value::Object(members));
        }
        loop {
            self.skip_space();
            if self.peek() != Some(b'"') {
                return Err(self.not_json());
            }
            let starts = self.at;
            let name = self.string()?;
            if !names.insert(name.clone()) {
                return Err(ReadError::RepeatedName(Location::of(self.input, starts)));
            }
            self.skip_space();
            self.expect(b':')?;
            self.skip_space();
            let value = self.value(depth.saturating_add(1))?;
            members.push((name, value));
            self.skip_space();
            match self.peek() {
                Some(b',') => self.advance(),
                Some(b'}') => {
                    self.advance();
                    return Ok(Value::Object(members));
                }
                _ => return Err(self.not_json()),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, ReadError> {
        self.enter(depth)?;
        self.advance();
        let mut items = Vec::new();
        self.skip_space();
        if self.peek() == Some(b']') {
            self.advance();
            return Ok(Value::Array(items));
        }
        loop {
            self.skip_space();
            items.push(self.value(depth.saturating_add(1))?);
            self.skip_space();
            match self.peek() {
                Some(b',') => self.advance(),
                Some(b']') => {
                    self.advance();
                    return Ok(Value::Array(items));
                }
                _ => return Err(self.not_json()),
            }
        }
    }

    fn digits(&mut self) -> usize {
        let mut count: usize = 0;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.advance();
            count = count.saturating_add(1);
        }
        count
    }

    /// A number checked against the grammar of RFC 8259 (no leading zero, no lone sign, digits
    /// after a point and in an exponent), kept as the text of its token.
    fn number(&mut self) -> Result<Value, ReadError> {
        let starts = self.at;
        if self.peek() == Some(b'-') {
            self.advance();
        }
        match self.peek() {
            Some(b'0') => self.advance(),
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return Err(self.not_json()),
        }
        if self.peek() == Some(b'.') {
            self.advance();
            if self.digits() == 0 {
                return Err(self.not_json());
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.advance();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.advance();
            }
            if self.digits() == 0 {
                return Err(self.not_json());
            }
        }
        // The token is ASCII by the grammar just checked.
        let token = self
            .input
            .get(starts..self.at)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or_else(|| self.not_json())?;
        Ok(Value::Number(Number::checked(token)))
    }

    fn hex4(&mut self) -> Result<u32, ReadError> {
        let mut code: u32 = 0;
        for _ in 0..4 {
            let digit = self
                .peek()
                .and_then(|byte| char::from(byte).to_digit(16))
                .ok_or_else(|| self.not_json())?;
            code = code.wrapping_mul(16).wrapping_add(digit);
            self.advance();
        }
        Ok(code)
    }

    fn escape(&mut self, text: &mut String) -> Result<(), ReadError> {
        let starts = self.at;
        let byte = self.peek().ok_or_else(|| self.not_json())?;
        self.advance();
        let decoded = match byte {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let first = self.hex4()?;
                let code = if (0xd800..0xdc00).contains(&first) {
                    // A high surrogate must be followed by the escape of a low one.
                    self.expect(b'\\')?;
                    self.expect(b'u')?;
                    let second = self.hex4()?;
                    if !(0xdc00..0xe000).contains(&second) {
                        return Err(ReadError::NotJson(Location::of(self.input, starts)));
                    }
                    0x1_0000_u32
                        .wrapping_add(first.wrapping_sub(0xd800).wrapping_shl(10))
                        .wrapping_add(second.wrapping_sub(0xdc00))
                } else {
                    first
                };
                char::from_u32(code)
                    .ok_or_else(|| ReadError::NotJson(Location::of(self.input, starts)))?
            }
            _ => return Err(ReadError::NotJson(Location::of(self.input, starts))),
        };
        text.push(decoded);
        Ok(())
    }

    fn string(&mut self) -> Result<String, ReadError> {
        self.expect(b'"')?;
        let mut text = String::new();
        loop {
            let run_starts = self.at;
            while matches!(self.peek(), Some(byte) if byte != b'"' && byte != b'\\' && byte >= 0x20)
            {
                self.advance();
            }
            // The input was checked to be UTF-8 and the run ends before an ASCII byte or at the
            // end, so the run is whole characters.
            let run = self
                .input
                .get(run_starts..self.at)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .ok_or_else(|| self.not_json())?;
            text.push_str(run);
            match self.peek() {
                Some(b'"') => {
                    self.advance();
                    return Ok(text);
                }
                Some(b'\\') => {
                    self.advance();
                    self.escape(&mut text)?;
                }
                _ => return Err(self.not_json()),
            }
        }
    }
}

#[cfg(test)]
mod tests;
