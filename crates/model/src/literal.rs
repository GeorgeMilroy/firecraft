//! Text that can only have been written in the source: [`StaticText`] (ARC-081, SEC-040).
//!
//! Log records and errors must never hold text produced while the program runs: a credential, a
//! header value, a document value or an identifier. `&'static str` does not prove that, because
//! run-time text can become `&'static str` without `unsafe` (a `String` kept in a
//! `static OnceLock<String>` or `LazyLock<String>`, or a leaked `OsString` or `PathBuf`).
//!
//! A [`StaticText`] is built only by [`StaticText::new`], which takes no value at all: it reads
//! the associated constant [`Literal::TEXT`] of a type. An associated constant is evaluated while
//! compiling, so whatever it holds is fixed before the program runs; nothing read, computed or
//! received at run time can get in, and no lint is needed to keep it so. The [`text!`](crate::text)
//! macro declares a private type for one piece of text and builds the value from it:
//!
//! ```
//! use firecraft_model::{StaticText, text};
//!
//! const PHASE: StaticText = text!("connect");
//! assert_eq!(PHASE.as_str(), "connect");
//! // A constant expression is accepted too, since it is fixed at compile time.
//! let version = text!(env!("CARGO_PKG_VERSION"));
//! assert!(!version.as_str().is_empty());
//! ```
//!
//! Text kept in a `static OnceLock<String>` cannot be used, because reading it is not a constant
//! expression:
//!
//! ```compile_fail,E0015
//! use std::sync::OnceLock;
//! use firecraft_model::text;
//!
//! static PROJECT: OnceLock<String> = OnceLock::new();
//! let _ = text!(PROJECT.get_or_init(|| String::from("shop-prod")).as_str());
//! ```
//!
//! nor can text in a `LazyLock<String>`:
//!
//! ```compile_fail,E0015
//! use std::sync::LazyLock;
//! use firecraft_model::text;
//!
//! static HOME: LazyLock<String> = LazyLock::new(|| String::from("/home/a"));
//! let _ = text!(HOME.as_str());
//! ```
//!
//! nor a leaked `String`:
//!
//! ```compile_fail,E0015
//! use firecraft_model::text;
//!
//! let _ = text!(String::from("ya29.a0Af").leak());
//! ```
//!
//! nor a `&'static str` that the program obtained some other way, since there is no conversion:
//!
//! ```compile_fail,E0308
//! use firecraft_model::StaticText;
//!
//! fn wrap(text: &'static str) -> StaticText {
//!     text
//! }
//! ```
//!
//! and implementing [`Literal`] by hand meets the same rule as the macro:
//!
//! ```compile_fail,E0435
//! use firecraft_model::{Literal, StaticText};
//!
//! fn wrap(secret: &'static str) -> StaticText {
//!     struct Secret;
//!     impl Literal for Secret {
//!         const TEXT: &'static str = secret;
//!     }
//!     StaticText::new::<Secret>()
//! }
//! ```

use std::fmt;

/// A type that names one piece of compile-time text. Implement it through [`text!`](crate::text);
/// an implementation by hand is held to the same rule, because [`Literal::TEXT`] is a constant.
pub trait Literal {
    /// The text. A constant, so it is fixed while compiling.
    const TEXT: &'static str;
}

/// Text written in the program's source. See the [module documentation](self).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StaticText(&'static str);

impl StaticText {
    /// The text of `L`. Takes no argument, so that only a constant can supply the text.
    #[must_use]
    pub const fn new<L: Literal>() -> Self {
        Self(L::TEXT)
    }

    /// The text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for StaticText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl fmt::Debug for StaticText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

impl PartialEq<str> for StaticText {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for StaticText {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl PartialEq<StaticText> for &str {
    fn eq(&self, other: &StaticText) -> bool {
        *self == other.0
    }
}

/// Builds a [`StaticText`] from a string literal or another constant expression, such as
/// `env!("CARGO_PKG_VERSION")`. Usable in constants.
///
/// ```
/// use firecraft_model::{StaticText, text};
///
/// const RULE: StaticText = text!("https_required");
/// assert_eq!(RULE, "https_required");
/// ```
#[macro_export]
macro_rules! text {
    ($text:expr) => {{
        struct Text;
        impl $crate::Literal for Text {
            const TEXT: &'static str = $text;
        }
        $crate::StaticText::new::<Text>()
    }};
}

/// Writes `text` with every control character escaped (`\n` as `\n`, others as `\u{…}`), so
/// that whatever a record or an error holds, it stays on one line and cannot drive a terminal.
pub(crate) fn write_escaped(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    let mut rest = text;
    while let Some((clean, tail)) = rest
        .find(char::is_control)
        .and_then(|position| rest.split_at_checked(position))
    {
        f.write_str(clean)?;
        let mut chars = tail.chars();
        if let Some(control) = chars.next() {
            match control {
                '\n' => f.write_str("\\n")?,
                '\r' => f.write_str("\\r")?,
                '\t' => f.write_str("\\t")?,
                other => write!(f, "\\u{{{:x}}}", u32::from(other))?,
            }
        }
        rest = chars.as_str();
    }
    f.write_str(rest)
}

/// Shows text through [`write_escaped`].
pub(crate) struct Escaped<'a>(pub(crate) &'a str);

impl fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_escaped(f, self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{Escaped, StaticText};
    use firecraft_testkit::covers;

    #[test]
    fn static_text_compares_with_plain_text() {
        covers!("ARC-081", "SEC-040");
        const WORD: StaticText = text!("word");
        assert_eq!(WORD, "word");
        assert_eq!("word", WORD);
        assert_eq!(WORD.as_str(), "word");
        assert_eq!(format!("{WORD} {WORD:?}"), "word \"word\"");
        assert_eq!(text!(concat!("a", "b")), "ab");
    }

    #[test]
    fn escaping_leaves_no_control_character() {
        covers!("ARC-081", "SEC-040");
        let shown = Escaped("a\nb\r\tc\u{1b}[31m\u{9b}d").to_string();
        assert_eq!(shown, "a\\nb\\r\\tc\\u{1b}[31m\\u{9b}d");
        assert!(!shown.chars().any(char::is_control));
        assert_eq!(Escaped("plain").to_string(), "plain");
    }
}
