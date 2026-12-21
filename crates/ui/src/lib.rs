//! # firecraft-ui (layer L5)
//!
//! The egui interface: design tokens, components, screens and the application shell. Every
//! action it can trigger is a variant of one action enumeration, mapped to a command or marked
//! interface-only (ARC-034).
//!
//! May depend on layers L0 to L4 and is the only library crate allowed to depend on an interface
//! library such as `egui` (ARC-011). It must not depend on an adapter, and it must not call
//! clients, the store or adapters directly: it goes through engine commands (ARC-030).
//!
//! ## The design system (spec 006, sections 6 to 9)
//!
//! - [`tokens`]: every color, size, spacing, radius, duration and type size, and the contrast
//!   rules. No other module holds such a literal (UX-062).
//! - [`appearance`]: theme, density, interface scale, pointer and motion, applied to an egui
//!   context at once (UX-060, UX-061, UX-063, UX-068).
//! - [`fonts`] and [`icons`]: the embedded Space Grotesk, Inter, DM Mono and Lucide fonts
//!   (UX-065).
//! - [`components`]: the components of spec 006, section 7, as thin functions over egui. Each
//!   declares the colors it draws and what it draws them on, and the contrast test checks
//!   exactly those (UX-064).
//! - [`gallery`]: every component in every state, the subject of the interface tests and the
//!   source of documentation screenshots (UX-082).
//!
//! Start an app with [`install`] once, then call [`appearance::Appearance::apply`] whenever the
//! user changes the appearance.
//!
//! ## The application
//!
//! [`app::App`] holds the interface state of the desktop and browser apps. Their hosts build the
//! engine, hand it over with what they know about the platform, and call [`app::App::frame`]
//! once per frame; they draw nothing themselves (ARC-011).
//!
//! ## Text
//!
//! All interface text goes through `tr!` (ARC-070), accessible names and tooltips included.
//! Two crate-private marker macros hold the only other string literals the crate may have:
//!
//! - `ident!` marks an identifier that is never shown: an id salt, a font or plugin name. It
//!   accepts only lower-case kebab-case (`"disabled-reason"`), and its value is an `Ident`,
//!   which no text API accepts.
//! - `data!` marks sample data that the gallery shows as data, such as a document path. It
//!   accepts only a string literal, and the source scan allows it only under `src/gallery/`.
//!
//! The test in `tests/source_rules.rs` fails on any other literal with words in it.

pub mod app;
pub mod appearance;
pub mod components;
#[path = "data/mod.rs"]
pub mod data_views;
pub mod dates;
pub mod focus;
pub mod fonts;
pub mod gallery;
pub mod icons;
pub mod tokens;

mod a11y;
pub(crate) mod preview;

pub use a11y::{Busy, describe};

/// An identifier that is never shown to the user: an id salt, a font family name, a plugin
/// name. Made only by `ident!`, which checks at compile time that the text is lower-case
/// kebab-case, so a phrase meant for people cannot pass as one. It hashes like its text, so it
/// salts an egui id, but it is not text: no egui text API accepts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Ident(&'static str);

impl Ident {
    /// Whether `text` is lower-case kebab-case: ASCII lower-case letters and digits, words
    /// joined by single hyphens.
    pub(crate) const fn is_valid(text: &str) -> bool {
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
    pub(crate) const fn from_valid(text: &'static str) -> Self {
        Self(text)
    }

    /// The identifier as a string, for the few APIs that take a name as one (font names, a
    /// plugin's name). The source scan allows this only in the modules that need it, so that
    /// it does not become a way to show text.
    pub(crate) const fn as_str(self) -> &'static str {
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
pub(crate) use ident;

/// Marks a string literal as sample data that the gallery shows as data, such as a document
/// path or a field value, which is never translated. Only a string literal compiles, and the
/// source scan allows the macro only under `src/gallery/`.
macro_rules! data {
    ($value:literal) => {{
        const DATA: &str = $value;
        DATA
    }};
}
pub(crate) use data;

/// Whether `text` is a name of the engine's or a port's interface: ASCII lower-case letters and
/// digits, with words joined by single underscores or dots (`store.key.not_found`, `timed_out`).
pub(crate) const fn is_wire_name(text: &str) -> bool {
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
pub(crate) use wire;

/// Whether `text` is a web address FireCraft may hold as a constant: `https://`, then a host
/// and path of printable ASCII without spaces, quotes or angle brackets.
pub(crate) const fn is_fixed_address(text: &str) -> bool {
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
pub(crate) use web_page;

/// Prepares an egui context for FireCraft: embeds the fonts (UX-065) and registers the focus
/// ring (UX-121). Call it once, before the first frame. The appearance is applied separately,
/// by [`appearance::Appearance::apply`].
pub fn install(ctx: &egui::Context) {
    fonts::install(ctx);
    focus::install(ctx);
    ctx.data_mut(|data| data.insert_temp(installed_id(), true));
}

/// Whether [`install`] has prepared `ctx`.
#[must_use]
pub fn is_installed(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(installed_id()))
        .unwrap_or(false)
}

fn installed_id() -> egui::Id {
    egui::Id::unique(ident!("firecraft-installed"))
}
