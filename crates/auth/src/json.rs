//! A small JSON reader for the documents sign-in reads: a service account key file, the answers
//! of the token and token-information endpoints, and what `gcloud version` prints.
//!
//! It exists, rather than a general parser, for two reasons. Every string it decodes goes
//! straight into a buffer that erases itself, sized once from the encoded text so that it never
//! grows and leaves a copy behind; that is how the `private_key` of a key file and an access token
//! are read without passing through a plain string (CON-012, SEC-005). And its limits are part of
//! the reading (SEC-061): the input's size is checked before the first byte is parsed, nesting
//! deeper than the caller allows is refused where it starts, and a failure names a place in the
//! text and never quotes it.
//!
//! It reads RFC 8259 JSON, with two choices of its own: a leading UTF-8 byte-order mark is
//! skipped, as a key file saved by some editors has one; and an object that names a member twice
//! is refused, because two `private_key` or `token_uri` members would leave it open which one
//! counts.

use std::collections::HashMap;
use std::hash::{BuildHasher as _, RandomState};

use firecraft_model::SecretBytes;

/// What a document may not exceed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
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
    pub(crate) fn of(input: &[u8], offset: usize) -> Self {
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

/// Why a document was refused. Exactly one reason, and no text of the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadError {
    /// Larger than [`Limits::max_bytes`].
    TooLarge,
    /// Nested deeper than [`Limits::max_depth`], at the container that goes too deep.
    TooDeep(Location),
    /// Not JSON, at the first byte that cannot be read.
    NotJson(Location),
    /// An object names a member twice, at the second use of the name. A key file treats this as
    /// not JSON (CON-010); a Google sign-in's client file, token answer and ID token name it as a
    /// reason of its own (SEC-061).
    RepeatedName(Location),
}

/// A string from the document, decoded, in a buffer that erases itself.
pub(crate) struct Text(SecretBytes);

impl Text {
    /// The decoded bytes, which are UTF-8.
    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.expose()
    }

    /// The decoded text, which the reader checked is UTF-8.
    pub(crate) fn as_str(&self) -> &str {
        std::str::from_utf8(self.0.expose()).unwrap_or_default()
    }

    /// The buffer, handed on without a copy.
    pub(crate) fn into_secret(self) -> SecretBytes {
        self.0
    }
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Text(<redacted>)")
    }
}

/// One value of the document. The reader keeps every value it reads, so that a document is
/// checked whole; sign-in itself reads only strings, numbers and objects.
#[derive(Debug)]
pub(crate) enum Value {
    Null,
    Bool(#[expect(dead_code, reason = "no document sign-in reads has a flag it uses")] bool),
    /// A number, kept as its text, which the reader checked against the grammar.
    Number(Vec<u8>),
    String(Text),
    Array(#[expect(dead_code, reason = "no document sign-in reads has a list it uses")] Vec<Node>),
    Object(Vec<Member>),
}

/// A value and the byte at which it starts.
#[derive(Debug)]
pub(crate) struct Node {
    pub value: Value,
    pub offset: usize,
}

/// A member of an object.
#[derive(Debug)]
pub(crate) struct Member {
    pub name: Text,
    pub node: Node,
}

impl Node {
    /// The member called `name`, if this is an object that has one.
    pub(crate) fn member(&self, name: &str) -> Option<&Node> {
        match &self.value {
            Value::Object(members) => members
                .iter()
                .find(|member| member.name.bytes() == name.as_bytes())
                .map(|member| &member.node),
            _ => None,
        }
    }

    /// Takes the member called `name` out of this object, if it has one.
    pub(crate) fn take_member(&mut self, name: &str) -> Option<Node> {
        match &mut self.value {
            Value::Object(members) => {
                let at = members
                    .iter()
                    .position(|member| member.name.bytes() == name.as_bytes())?;
                Some(members.remove(at).node)
            }
            _ => None,
        }
    }

    /// The string, if this is one.
    pub(crate) fn as_text(&self) -> Option<&Text> {
        match &self.value {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    /// The string, taken out, if this is one.
    pub(crate) fn into_text(self) -> Option<Text> {
        match self.value {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    /// The value as a whole number of at most `u64::MAX`: a number written with digits only, or
    /// a string of digits only, as some of Google's answers write their numbers.
    pub(crate) fn as_whole_number(&self) -> Option<u64> {
        let digits = match &self.value {
            Value::Number(text) => text.as_slice(),
            Value::String(text) => text.bytes(),
            _ => return None,
        };
        if digits.is_empty() {
            return None;
        }
        digits.iter().try_fold(0_u64, |total, byte| {
            let digit = byte.is_ascii_digit().then(|| byte.wrapping_sub(b'0'))?;
            total.checked_mul(10)?.checked_add(u64::from(digit))
        })
    }
}

/// Reads `input` as one JSON document within `limits`.
pub(crate) fn read(input: &[u8], limits: Limits) -> Result<Node, ReadError> {
    if input.len() > limits.max_bytes {
        return Err(ReadError::TooLarge);
    }
    let start = if input.starts_with(b"\xef\xbb\xbf") {
        3
    } else {
        0
    };
    let mut parser = Parser {
        input,
        pos: start,
        max_depth: limits.max_depth,
    };
    let result = parser.document();
    result.map_err(|failure| match failure {
        Failure::TooDeep(at) => ReadError::TooDeep(Location::of(input, at)),
        Failure::Syntax(at) => ReadError::NotJson(Location::of(input, at)),
        Failure::RepeatedName(at) => ReadError::RepeatedName(Location::of(input, at)),
    })
}

/// The names of an object's members, found by a hash of each name, so that checking a name for a
/// second use takes the same time however many members came before it (the check is not
/// quadratic in the size of the object). Equal hashes are confirmed by comparing the names.
#[derive(Default)]
struct NameIndex {
    by_hash: HashMap<u64, Vec<usize>>,
    hasher: RandomState,
}

impl NameIndex {
    /// Whether `name` is the name of one of `members`; if not, it is noted as the name of the
    /// member that will be pushed next.
    fn seen_before(&mut self, members: &[Member], name: &[u8]) -> bool {
        let hash = self.hasher.hash_one(name);
        let positions = self.by_hash.entry(hash).or_default();
        if positions.iter().any(|at| {
            members
                .get(*at)
                .is_some_and(|member| same_name(member.name.bytes(), name))
        }) {
            return true;
        }
        positions.push(members.len());
        false
    }
}

/// Whether two member names are equal: the one comparison of whole names the reader makes,
/// counted in the tests to show that the check of a name does not grow with the members before it.
fn same_name(a: &[u8], b: &[u8]) -> bool {
    #[cfg(test)]
    tests::NAME_COMPARISONS.with(|count| count.set(count.get().saturating_add(1)));
    a == b
}

/// A failure at a byte offset, turned into a [`Location`] once, at the end.
enum Failure {
    TooDeep(usize),
    Syntax(usize),
    RepeatedName(usize),
}

struct Parser<'a> {
    input: &'a [u8],
    pos: usize,
    max_depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn bump(&mut self) {
        self.pos = self.pos.saturating_add(1);
    }

    fn syntax<T>(&self) -> Result<T, Failure> {
        Err(Failure::Syntax(self.pos))
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.bump();
        }
    }

    fn document(&mut self) -> Result<Node, Failure> {
        self.skip_space();
        let node = self.value(0)?;
        self.skip_space();
        if self.peek().is_some() {
            return self.syntax();
        }
        Ok(node)
    }

    /// A value inside `depth` enclosing containers.
    fn value(&mut self, depth: usize) -> Result<Node, Failure> {
        let offset = self.pos;
        let value = match self.peek() {
            Some(b'{') => self.object(depth.saturating_add(1))?,
            Some(b'[') => self.array(depth.saturating_add(1))?,
            Some(b'"') => Value::String(self.string()?),
            Some(b't') => self.word(b"true", Value::Bool(true))?,
            Some(b'f') => self.word(b"false", Value::Bool(false))?,
            Some(b'n') => self.word(b"null", Value::Null)?,
            Some(b'-' | b'0'..=b'9') => self.number()?,
            _ => return self.syntax(),
        };
        Ok(Node { value, offset })
    }

    fn word(&mut self, word: &[u8], value: Value) -> Result<Value, Failure> {
        let rest = self.input.get(self.pos..).unwrap_or_default();
        if rest.starts_with(word) {
            self.pos = self.pos.saturating_add(word.len());
            Ok(value)
        } else {
            self.syntax()
        }
    }

    fn open(&mut self, depth: usize) -> Result<(), Failure> {
        if depth > self.max_depth {
            return Err(Failure::TooDeep(self.pos));
        }
        self.bump();
        self.skip_space();
        Ok(())
    }

    fn object(&mut self, depth: usize) -> Result<Value, Failure> {
        self.open(depth)?;
        let mut members: Vec<Member> = Vec::new();
        let mut names = NameIndex::default();
        if self.peek() == Some(b'}') {
            self.bump();
            return Ok(Value::Object(members));
        }
        loop {
            if self.peek() != Some(b'"') {
                return self.syntax();
            }
            let name_at = self.pos;
            let name = self.string()?;
            if names.seen_before(&members, name.bytes()) {
                return Err(Failure::RepeatedName(name_at));
            }
            self.skip_space();
            if self.peek() != Some(b':') {
                return self.syntax();
            }
            self.bump();
            self.skip_space();
            let node = self.value(depth)?;
            members.push(Member { name, node });
            self.skip_space();
            match self.peek() {
                Some(b',') => {
                    self.bump();
                    self.skip_space();
                }
                Some(b'}') => {
                    self.bump();
                    return Ok(Value::Object(members));
                }
                _ => return self.syntax(),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, Failure> {
        self.open(depth)?;
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.bump();
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value(depth)?);
            self.skip_space();
            match self.peek() {
                Some(b',') => {
                    self.bump();
                    self.skip_space();
                }
                Some(b']') => {
                    self.bump();
                    return Ok(Value::Array(items));
                }
                _ => return self.syntax(),
            }
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.bump();
        }
        self.pos.saturating_sub(start)
    }

    fn number(&mut self) -> Result<Value, Failure> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.bump();
        }
        match self.peek() {
            Some(b'0') => self.bump(),
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return self.syntax(),
        }
        if self.peek() == Some(b'.') {
            self.bump();
            if self.digits() == 0 {
                return self.syntax();
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.bump();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump();
            }
            if self.digits() == 0 {
                return self.syntax();
            }
        }
        let text = self.input.get(start..self.pos).unwrap_or_default();
        Ok(Value::Number(text.to_vec()))
    }

    /// The four hexadecimal digits after `\u`.
    fn hex4(&mut self) -> Result<u32, Failure> {
        let mut value: u32 = 0;
        for _ in 0..4 {
            let digit = self
                .peek()
                .and_then(|byte| char::from(byte).to_digit(16))
                .ok_or(Failure::Syntax(self.pos))?;
            value = value.wrapping_shl(4) | digit;
            self.bump();
        }
        Ok(value)
    }

    /// A string, decoded into a buffer allocated once: decoding never makes text longer, so the
    /// encoded length is enough and the buffer never moves, leaving no copy behind.
    fn string(&mut self) -> Result<Text, Failure> {
        let mut out = SecretBytes::with_capacity(0);
        self.string_into(&mut out)?;
        Ok(Text(out))
    }

    /// Decodes a string into `out`, which it first gives room for the whole string: every byte
    /// decoded goes straight into that buffer, which erases itself. A string that turns out to be
    /// malformed part-way leaves the part decoded so far there, and nowhere else, so that it is
    /// erased with the buffer (CON-012).
    fn string_into(&mut self, out: &mut SecretBytes) -> Result<(), Failure> {
        let start = self.pos;
        self.bump();
        // First pass: find the closing quote, so that the buffer can be sized.
        let mut end = self.pos;
        loop {
            match self.input.get(end) {
                None => return Err(Failure::Syntax(end)),
                Some(b'"') => break,
                Some(b'\\') => end = end.saturating_add(2),
                Some(_) => end = end.saturating_add(1),
            }
        }
        out.grow_to(end.saturating_sub(self.pos));
        let mut push = |bytes: &[u8], at: usize| {
            if out.extend_within_capacity(bytes) {
                Ok(())
            } else {
                // Decoding never makes text longer than its encoding: this cannot happen.
                Err(Failure::Syntax(at))
            }
        };
        while self.pos < end {
            let Some(byte) = self.peek() else {
                return self.syntax();
            };
            match byte {
                0x00..=0x1f => return self.syntax(),
                b'\\' => {
                    self.bump();
                    let escape = self.peek();
                    let simple = match escape {
                        Some(b'"') => Some(b'"'),
                        Some(b'\\') => Some(b'\\'),
                        Some(b'/') => Some(b'/'),
                        Some(b'b') => Some(0x08),
                        Some(b'f') => Some(0x0c),
                        Some(b'n') => Some(b'\n'),
                        Some(b'r') => Some(b'\r'),
                        Some(b't') => Some(b'\t'),
                        _ => None,
                    };
                    if let Some(decoded) = simple {
                        push(&[decoded], self.pos)?;
                        self.bump();
                    } else if escape == Some(b'u') {
                        let at = self.pos;
                        self.bump();
                        let c = self.unicode_escape(at)?;
                        let mut buffer = [0_u8; 4];
                        push(c.encode_utf8(&mut buffer).as_bytes(), at)?;
                    } else {
                        return self.syntax();
                    }
                }
                _ => {
                    push(&[byte], self.pos)?;
                    self.bump();
                }
            }
        }
        // The closing quote.
        self.bump();
        if std::str::from_utf8(out.expose()).is_err() {
            return Err(Failure::Syntax(start));
        }
        Ok(())
    }

    /// The character of a `\u` escape whose `u` is at `at`, with the low half of a surrogate
    /// pair when the first half is a high one.
    fn unicode_escape(&mut self, at: usize) -> Result<char, Failure> {
        let first = self.hex4()?;
        let code = if (0xd800..0xdc00).contains(&first) {
            let rest = self.input.get(self.pos..).unwrap_or_default();
            if !rest.starts_with(b"\\u") {
                return Err(Failure::Syntax(at));
            }
            self.pos = self.pos.saturating_add(2);
            let second = self.hex4()?;
            if !(0xdc00..0xe000).contains(&second) {
                return Err(Failure::Syntax(at));
            }
            0x1_0000_u32
                .wrapping_add(first.wrapping_sub(0xd800).wrapping_shl(10))
                .wrapping_add(second.wrapping_sub(0xdc00))
        } else {
            first
        };
        char::from_u32(code).ok_or(Failure::Syntax(at))
    }
}

/// Writes `text` as a JSON string, with its quotes, onto `out`.
pub(crate) fn write_string(out: &mut Vec<u8>, text: &str) {
    out.push(b'"');
    for c in text.chars() {
        match c {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\r' => out.extend_from_slice(b"\\r"),
            '\t' => out.extend_from_slice(b"\\t"),
            c if u32::from(c) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                out.extend_from_slice(format!("\\u{:04x}", u32::from(c)).as_bytes());
            }
            c => {
                let mut buffer = [0_u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
            }
        }
    }
    out.push(b'"');
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{Limits, Location, Parser, ReadError, Value, read, write_string};
    use firecraft_model::SecretBytes;
    use firecraft_testkit::covers;

    thread_local! {
        /// How many whole member names the reader compared on this thread.
        pub(super) static NAME_COMPARISONS: Cell<u64> = const { Cell::new(0) };
    }

    /// An object of `count` distinct member names, each a number in hexadecimal.
    fn object_of_distinct_names(count: u32) -> String {
        let mut text = String::from("{");
        for index in 0..count {
            if index > 0 {
                text.push(',');
            }
            text.push_str(&format!("\"{index:x}\":0"));
        }
        text.push('}');
        text
    }

    /// A string that turns out to be malformed part-way, as a `private_key` with a control
    /// character or a bad escape in it, leaves what was decoded so far in the buffer that erases
    /// itself, and in no other: the part of a key decoded before the error is erased when that
    /// buffer is dropped (CON-012).
    #[test]
    fn a_string_malformed_part_way_leaves_its_decoded_part_only_in_the_erasing_buffer() {
        covers!("CON-012", "SEC-005");
        for (input, decoded) in [
            (&b"\"MIIEv\\u0041g\x01rest\""[..], &b"MIIEvAg"[..]),
            (b"\"MIIE\\nvAg\\qrest\"", b"MIIE\nvAg"),
            (b"\"MIIEvAg\\u12\"", b"MIIEvAg"),
        ] {
            let mut parser = Parser {
                input,
                pos: 0,
                max_depth: 1,
            };
            let mut out = SecretBytes::with_capacity(input.len());
            let capacity = out.capacity();
            assert!(parser.string_into(&mut out).is_err());
            assert_eq!(
                out.expose(),
                decoded,
                "{:?}",
                String::from_utf8_lossy(input)
            );
            assert_eq!(out.capacity(), capacity, "never moved");
        }
    }

    /// The check for a name used twice compares a name only with members whose name has the
    /// same hash, not with every member before it: an object of thousands of distinct names makes
    /// next to no comparison, where checking against every earlier member would make millions.
    #[test]
    fn checking_for_a_repeated_name_does_not_grow_with_the_object() {
        covers!("SEC-061");
        let limits = Limits {
            max_bytes: 64 * 1024,
            max_depth: 4,
        };
        let text = object_of_distinct_names(6000);
        assert!(text.len() <= limits.max_bytes);
        NAME_COMPARISONS.with(|count| count.set(0));
        assert!(read(text.as_bytes(), limits).is_ok());
        let made = NAME_COMPARISONS.with(Cell::get);
        assert!(made < 100, "{made} comparisons for 6000 distinct names");
        // A repeated name is still found, wherever it is, in nested objects too.
        let repeated = format!("{}, \"10\":1}}", text.trim_end_matches('}'));
        assert!(matches!(
            read(repeated.as_bytes(), limits).map(|_| ()),
            Err(ReadError::RepeatedName(_))
        ));
        assert!(read(br#"{"a":{"a":1},"b":{"a":2}}"#, limits).is_ok());
        assert!(read(br#"{"a":{"b":1,"b":2}}"#, limits).is_err());
        // A name and its escaped spelling are the same name once decoded.
        assert!(read(br#"{"a":1,"\u0061":2}"#, limits).is_err());
    }

    const LIMITS: Limits = Limits {
        max_bytes: 1024,
        max_depth: 3,
    };

    fn text_of(input: &str, member: &str) -> String {
        read(input.as_bytes(), LIMITS)
            .unwrap()
            .member(member)
            .and_then(|node| node.as_text())
            .map(|text| text.as_str().to_owned())
            .unwrap()
    }

    #[test]
    fn decodes_strings_with_every_escape() {
        covers!("SEC-061");
        assert_eq!(
            text_of(r#"{"a": "x\"\\\/\b\f\n\r\t\u00e9\ud83d\ude00"}"#, "a"),
            "x\"\\/\u{8}\u{c}\n\r\t\u{e9}\u{1f600}"
        );
        assert_eq!(text_of("\u{feff}{\"a\":\"\u{e9}\"}", "a"), "\u{e9}");
    }

    #[test]
    fn refuses_what_is_not_json_at_its_place() {
        covers!("SEC-061");
        let cases: &[(&str, u64, u64)] = &[
            ("", 1, 1),
            ("{", 1, 2),
            ("{\"a\":1,}", 1, 8),
            ("{\"a\":01}", 1, 7),
            ("{\"a\":1.}", 1, 8),
            ("{\"a\":-}", 1, 7),
            ("{\"a\":tru}", 1, 6),
            ("{\"a\":\"\\x\"}", 1, 8),
            ("{\"a\":\"\\ud800\"}", 1, 8),
            ("{\"a\":\"\\udc00\"}", 1, 8),
            ("{\"a\":\"\n\"}", 1, 7),
            ("{\"a\":1}\n x", 2, 2),
            ("{'a':1}", 1, 2),
            ("{\"\u{e9}\":1 x}", 1, 8),
        ];
        for (input, line, column) in cases {
            assert_eq!(
                read(input.as_bytes(), LIMITS).map(|_| ()).unwrap_err(),
                ReadError::NotJson(Location {
                    line: *line,
                    column: *column
                }),
                "{input:?}"
            );
        }
        // A repeated name is a reason of its own, placed at its second use.
        assert_eq!(
            read(b"{\"a\":1,\"a\":2}", LIMITS).map(|_| ()).unwrap_err(),
            ReadError::RepeatedName(Location { line: 1, column: 8 })
        );
        // Invalid UTF-8 inside a string is placed at the string.
        assert_eq!(
            read(b"{\"a\":\"\xff\"}", LIMITS).map(|_| ()).unwrap_err(),
            ReadError::NotJson(Location { line: 1, column: 6 })
        );
    }

    #[test]
    fn enforces_size_before_reading_and_depth_where_it_is_exceeded() {
        covers!("SEC-061");
        let big = vec![b' '; 1025];
        assert_eq!(
            read(&big, LIMITS).map(|_| ()).unwrap_err(),
            ReadError::TooLarge
        );
        assert!(read(b"[[[1]]]", LIMITS).is_ok());
        assert_eq!(
            read(b"[[[[1]]]]", LIMITS).map(|_| ()).unwrap_err(),
            ReadError::TooDeep(Location { line: 1, column: 4 })
        );
        assert_eq!(
            read(b"{\"a\":{\"b\":{\"c\":{}}}}", LIMITS)
                .map(|_| ())
                .unwrap_err(),
            ReadError::TooDeep(Location {
                line: 1,
                column: 16
            })
        );
    }

    #[test]
    fn reads_whole_numbers_from_numbers_and_digit_strings() {
        covers!("SEC-061");
        let node = read(
            br#"{"a": 3599, "b": "42", "c": 1.5, "d": -1, "e": "x", "f": 99999999999999999999}"#,
            LIMITS,
        )
        .unwrap();
        let number = |name| node.member(name).and_then(|n| n.as_whole_number());
        assert_eq!(number("a"), Some(3599));
        assert_eq!(number("b"), Some(42));
        assert_eq!(number("c"), None);
        assert_eq!(number("d"), None);
        assert_eq!(number("e"), None);
        assert_eq!(number("f"), None);
        assert!(matches!(
            node.member("c").map(|n| &n.value),
            Some(Value::Number(_))
        ));
    }

    #[test]
    fn writes_strings_that_read_back() {
        covers!("SEC-061");
        for text in [
            "plain",
            "q\"b\\s/",
            "line\nbreak\u{1}\u{2028}",
            "\u{e9}\u{1f600}",
        ] {
            let mut out = b"{\"a\":".to_vec();
            write_string(&mut out, text);
            out.push(b'}');
            let node = read(&out, LIMITS).unwrap();
            assert_eq!(
                node.member("a").and_then(|n| n.as_text()).unwrap().as_str(),
                text
            );
        }
    }
}
