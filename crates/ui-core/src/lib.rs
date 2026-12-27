//! # firecraft-ui-core (layer L5)
//!
//! The part of the interface that does not draw: design tokens, the models of the workspace and of
//! the data views, what screens say, and what they keep between frames. It names no interface
//! toolkit, in its code or its dependencies (ARC-011), so any toolkit's crate can be built on it:
//! `firecraft-ui` is the one with egui.
//!
//! May depend on layers L0 to L4. It goes through engine commands like the interface itself
//! (ARC-030), and never waits (ARC-040).
//!
//! - [`tokens`]: every color, size, spacing, radius and duration (UX-062), with the contrast rules
//!   (UX-064). Colors are plain numbers ([`tokens::color::Color`]).
//! - [`appearance`], [`icons`] and [`status`]: theme, density, scale, the icons'
//!   code points, and the status and environment a connection carries.
//! - [`keys`] and [`shortcuts`]: keys and their combinations as plain values, and the shell's
//!   shortcuts.
//! - [`data_views`]: values in words, the column layout, copy, paste, comparison, drafts and the
//!   JSON text of the shared data views.
//! - [`dates`]: dates and times in words.
//! - [`app`]: the application's models and texts.
//!
//! ## Text
//!
//! All interface text goes through `tr!` (ARC-070). The marker macros [`ident!`], [`data!`],
//! [`wire!`] and [`web_page!`] hold the only other string literals the interface may have. They are
//! used by `firecraft-ui` too, whose `tests/source_rules.rs` reads the sources of both crates.

pub mod app;
pub mod appearance;
pub mod data_views;
pub mod dates;
pub mod icons;
pub mod keys;
pub mod shortcuts;
pub mod status;
pub mod tokens;

/// The table of what each action sends, which the tests of the actions compare with it. It is
/// shared with tests outside this crate, and so names the crate as they do.
#[cfg(test)]
#[path = "../tests/parity/mod.rs"]
mod parity;
#[cfg(test)]
extern crate self as firecraft_ui_core;

/// An identifier that is never shown to the user: an id salt, a font family name, a plugin
/// name. Made only by `ident!`, which checks at compile time that the text is lower-case
/// kebab-case, so a phrase meant for people cannot pass as one. It hashes like its text, so it
/// salts a toolkit's id, but it is not text: no text API accepts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ident(&'static str);

impl Ident {
    /// Whether `text` is lower-case kebab-case: ASCII lower-case letters and digits, words
    /// joined by single hyphens.
    pub const fn is_valid(text: &str) -> bool {
        let bytes = text.as_bytes();
        let mut index = 0;
        let mut previous_hyphen = true;
        while let Some(byte) = first(bytes, index) {
            let hyphen = byte == b'-';
            let word = byte.is_ascii_lowercase() || byte.is_ascii_digit();
            if !(word || (hyphen && !previous_hyphen)) {
                return false;
            }
            previous_hyphen = hyphen;
            index = index.saturating_add(1);
        }
        index > 0 && !previous_hyphen
    }

    /// Wraps text that [`Self::is_valid`] accepted; `ident!` checks it first.
    pub const fn from_valid(text: &'static str) -> Self {
        Self(text)
    }

    /// The identifier as a string, for the few APIs that take a name as one (font names, a
    /// plugin's name). The source scan allows this only in the modules that need it, so that
    /// it does not become a way to show text.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// The byte at `index`, in a `const fn`, where slice methods that return `Option` are not yet
/// available for indexing by a variable.
const fn first(bytes: &[u8], index: usize) -> Option<u8> {
    match bytes.split_at_checked(index) {
        Some((_, [byte, ..])) => Some(*byte),
        _ => None,
    }
}

/// Makes an `Ident` from a lower-case kebab-case string literal; anything else is a compile
/// error.
#[macro_export]
macro_rules! ident {
    ($text:literal) => {{
        const IDENT: $crate::Ident = {
            ::core::assert!(
                $crate::Ident::is_valid($text),
                "ident!: an identifier is lower-case kebab-case, such as \"disabled-reason\""
            );
            $crate::Ident::from_valid($text)
        };
        IDENT
    }};
}

/// Marks a string literal as sample data that the gallery shows as data, such as a document
/// path or a field value, which is never translated. Only a string literal compiles, and the
/// source scan allows the macro only under `src/gallery/`.
#[macro_export]
macro_rules! data {
    ($value:literal) => {{
        const DATA: &str = $value;
        DATA
    }};
}

/// Whether `text` is a name of the engine's or a port's interface: ASCII lower-case letters and
/// digits, with words joined by single underscores or dots (`store.key.not_found`, `timed_out`).
pub const fn is_wire_name(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut previous_joint = true;
    while let Some(byte) = first(bytes, index) {
        let joint = byte == b'_' || byte == b'.';
        let word = byte.is_ascii_lowercase() || byte.is_ascii_digit();
        if !(word || (joint && !previous_joint)) {
            return false;
        }
        previous_joint = joint;
        index = index.saturating_add(1);
    }
    index > 0 && !previous_joint
}

/// A name that the interface compares with what the engine or a port gives it, and never shows:
/// an error code, the name or textual value of an error's fact, a file extension. Only lower-case
/// snake case joined by dots compiles (`store.key.not_found`), so a phrase meant for people
/// cannot pass as one; the source scan allows it like `ident!`.
#[macro_export]
macro_rules! wire {
    ($text:literal) => {{
        const WIRE: &str = {
            ::core::assert!(
                $crate::is_wire_name($text),
                "wire!: a name of the engine's interface is lower-case snake case joined by dots"
            );
            $text
        };
        WIRE
    }};
}

/// Whether `text` is a web address FireCraft may hold as a constant: `https://`, then a host
/// and path of printable ASCII without spaces, quotes or angle brackets.
pub const fn is_fixed_address(text: &str) -> bool {
    let bytes = text.as_bytes();
    let scheme = b"https://";
    let mut index = 0;
    while index < scheme.len() {
        match (first(bytes, index), first(scheme, index)) {
            (Some(byte), Some(wanted)) if byte == wanted => {}
            _ => return false,
        }
        index = index.saturating_add(1);
    }
    let mut rest = 0_usize;
    while let Some(byte) = first(bytes, index) {
        if !byte.is_ascii_graphic() || matches!(byte, b'"' | b'<' | b'>' | b'\\') {
            return false;
        }
        rest = rest.saturating_add(1);
        index = index.saturating_add(1);
    }
    rest > 0
}

/// A web address FireCraft holds as a constant and may open in the system browser (SEC-032):
/// only `https://` addresses compile. It is data, never translated; the source scan allows it
/// like `wire!`.
#[macro_export]
macro_rules! web_page {
    ($text:literal) => {{
        const LINK: &str = {
            ::core::assert!(
                $crate::is_fixed_address($text),
                "web_page!: a fixed web address starts with https:// and holds no space or quote"
            );
            $text
        };
        LINK
    }};
}
