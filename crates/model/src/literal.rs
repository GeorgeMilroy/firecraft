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
//! macro declares a private type for one piece of text and builds the value from it. It takes
//! one string literal and nothing else:
//!
//! ```
//! use firecraft_model::{StaticText, text};
//!
//! const PHASE: StaticText = text!("connect");
//! assert_eq!(PHASE.as_str(), "connect");
//! ```
//!
//! A constant expression is not enough, because some are fixed at compile time and still carry
//! text of the machine that built the program: `env!("CARGO_MANIFEST_DIR")` holds a folder of
//! it, and `include_str!` the content of one of its files (SEC-041, SEC-089). So `env!` is
//! refused:
//!
//! ```compile_fail
//! use firecraft_model::text;
//!
//! let _ = text!(env!("CARGO_MANIFEST_DIR"));
//! ```
//!
//! and so is `concat!`, which could join it to a literal:
//!
//! ```compile_fail
//! use firecraft_model::text;
//!
//! let _ = text!(concat!("built in ", env!("CARGO_MANIFEST_DIR")));
//! ```
//!
//! The one piece of build information a record may hold, the release version, has a macro of its
//! own, [`package_version!`](crate::package_version).
//!
//! Text kept in a `static OnceLock<String>` cannot be used either:
//!
//! ```compile_fail
//! use std::sync::OnceLock;
//! use firecraft_model::text;
//!
//! static PROJECT: OnceLock<String> = OnceLock::new();
//! let _ = text!(PROJECT.get_or_init(|| String::from("shop-prod")).as_str());
//! ```
//!
//! nor text in a `LazyLock<String>`:
//!
//! ```compile_fail
//! use std::sync::LazyLock;
//! use firecraft_model::text;
//!
//! static HOME: LazyLock<String> = LazyLock::new(|| String::from("/home/a"));
//! let _ = text!(HOME.as_str());
//! ```
//!
//! nor a leaked `String`:
//!
//! ```compile_fail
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
//! and implementing [`Literal`] by hand cannot take a value either, since the text is a constant:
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

/// A type that names one piece of compile-time text. Implement it through [`text!`](crate::text)
/// (or [`error_code!`](crate::error_code) or [`package_version!`](crate::package_version)), never
/// by hand.
///
/// An implementation by hand cannot take a value met at run time, because [`Literal::TEXT`] is a
/// constant. It can still take a constant expression that the macros refuse, such as
/// `const TEXT: &'static str = env!("CARGO_MANIFEST_DIR");`, which is text of the build machine.
/// Safe Rust offers no way to forbid that, so the project's check tool refuses any
/// implementation of this trait outside the macros of this crate.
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

/// Builds a [`StaticText`] from one string literal, and nothing else: not a constant, not
/// `env!` or `concat!` (see the [module documentation](crate::literal)). Usable in constants.
///
/// ```
/// use firecraft_model::{StaticText, text};
///
/// const RULE: StaticText = text!("https_required");
/// assert_eq!(RULE, "https_required");
/// ```
#[macro_export]
macro_rules! text {
    ($text:literal) => {{
        struct Text;
        impl $crate::Literal for Text {
            const TEXT: &'static str = $text;
        }
        $crate::StaticText::new::<Text>()
    }};
}

/// The release version of the crate that calls it, `CARGO_PKG_VERSION`, as a [`StaticText`]:
/// the one piece of build information that a log record or a crash note may hold (SEC-043).
///
/// ```
/// use firecraft_model::{StaticText, package_version};
///
/// const VERSION: StaticText = package_version!();
/// assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
/// ```
#[macro_export]
macro_rules! package_version {
    () => {{
        struct Version;
        impl $crate::Literal for Version {
            const TEXT: &'static str = ::core::env!("CARGO_PKG_VERSION");
        }
        $crate::StaticText::new::<Version>()
    }};
}

/// Whether `c` must be escaped before it is shown, in a log line or in text a program prints
/// back: a control character (general category Cc), a format character (Cf: the bidirectional
/// controls that reorder text, the zero-width characters that hide it, and the rest), and the
/// line and paragraph separators U+2028 and U+2029, which end a line in some readers. Shown as
/// they are, these could make a line look like something it is not.
#[must_use]
pub fn must_escape(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') || is_format(c)
}

/// Whether `c` is of general category Cf (format), as of Unicode 16.0. Kept by hand, since the
/// standard library does not expose general categories and a table crate is not worth a
/// dependency for one category; the test lists every range.
const fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{600}'..='\u{605}'
            | '\u{61C}'
            | '\u{6DD}'
            | '\u{70F}'
            | '\u{890}'..='\u{891}'
            | '\u{8E2}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

/// Whether `c` may be a letter that is written from the right: it lies in one of the blocks that
/// Unicode keeps for them, which hold all of the classes R and AL (UAX #9) but for the marks that
/// [`must_escape`] names.
#[must_use]
pub const fn is_from_the_right(c: char) -> bool {
    matches!(
        c,
        '\u{590}'..='\u{8FF}'
            | '\u{FB1D}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFF}'
            | '\u{10800}'..='\u{10FFF}'
            | '\u{1E800}'..='\u{1EFFF}'
    )
}

/// Writes `text` with every character that [`must_escape`] names escaped (`\n`, `\r` and `\t`
/// as such, others as `\u{…}`), so that whatever a record or an error holds, it stays on one
/// line, cannot drive a terminal and cannot reorder or hide part of the line.
pub(crate) fn write_escaped(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    let mut rest = text;
    while let Some((clean, tail)) = rest
        .find(must_escape)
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
    use super::{Escaped, StaticText, must_escape};
    use firecraft_testkit::covers;

    #[test]
    fn static_text_compares_with_plain_text() {
        covers!("ARC-081", "SEC-040");
        const WORD: StaticText = text!("word");
        assert_eq!(WORD, "word");
        assert_eq!("word", WORD);
        assert_eq!(WORD.as_str(), "word");
        assert_eq!(format!("{WORD} {WORD:?}"), "word \"word\"");
        assert_eq!(package_version!(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn escaping_leaves_no_control_character() {
        covers!("ARC-081", "SEC-040");
        let shown = Escaped("a\nb\r\tc\u{1b}[31m\u{9b}d").to_string();
        assert_eq!(shown, "a\\nb\\r\\tc\\u{1b}[31m\\u{9b}d");
        assert!(!shown.chars().any(char::is_control));
        assert_eq!(Escaped("plain").to_string(), "plain");
    }

    /// The characters the review named, one by one: the bidirectional controls, the line and
    /// paragraph separators and the zero-width characters.
    const NAMED: &[char] = &[
        '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}',
        '\u{2068}', '\u{2069}', '\u{200E}', '\u{200F}', '\u{61C}', '\u{2028}', '\u{2029}',
        '\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}', '\u{FEFF}',
    ];

    /// Every character of general category Cf, by range, as Unicode 16.0 lists them.
    const FORMAT: &[(u32, u32)] = &[
        (0xAD, 0xAD),
        (0x600, 0x605),
        (0x61C, 0x61C),
        (0x6DD, 0x6DD),
        (0x70F, 0x70F),
        (0x890, 0x891),
        (0x8E2, 0x8E2),
        (0x180E, 0x180E),
        (0x200B, 0x200F),
        (0x202A, 0x202E),
        (0x2060, 0x2064),
        (0x2066, 0x206F),
        (0xFEFF, 0xFEFF),
        (0xFFF9, 0xFFFB),
        (0x110BD, 0x110BD),
        (0x110CD, 0x110CD),
        (0x13430, 0x1343F),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0001, 0xE0001),
        (0xE0020, 0xE007F),
    ];

    #[test]
    fn escaping_covers_every_character_that_can_reorder_or_hide_text() {
        covers!("ARC-081", "SEC-040");
        let named = NAMED.iter().copied();
        let controls = (0_u32..=0x9F)
            .filter_map(char::from_u32)
            .filter(|c| c.is_control());
        let format = FORMAT
            .iter()
            .flat_map(|(first, last)| (*first..=*last).filter_map(char::from_u32));
        let mut checked = 0_usize;
        for c in named.chain(controls).chain(format) {
            assert!(must_escape(c), "U+{:04X}", u32::from(c));
            let shown = Escaped(&format!("a{c}b")).to_string();
            assert!(
                !shown.contains(c),
                "U+{:04X} shown as {shown:?}",
                u32::from(c)
            );
            assert!(shown.starts_with('a') && shown.ends_with('b'), "{shown:?}");
            checked = checked.saturating_add(1);
        }
        assert!(checked > 200, "{checked}");
        // Everything around them is shown as it is, letters of any script and emoji included.
        for plain in [
            "plain",
            "日本語",
            "عربي",
            "x\u{301}",
            "👍🏽",
            "\u{A0}",
            "\u{2027}",
            "\u{2030}",
        ] {
            assert_eq!(Escaped(plain).to_string(), plain);
        }
        assert_eq!(
            Escaped("\u{202E}evil\u{2028}").to_string(),
            "\\u{202e}evil\\u{2028}"
        );
    }
}
