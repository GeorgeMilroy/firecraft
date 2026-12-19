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
//!   table. No other module holds such a literal (UX-062).
//! - [`appearance`]: theme, density, interface scale, pointer and motion, applied to an egui
//!   context at once (UX-060, UX-061, UX-063, UX-068).
//! - [`fonts`] and [`icons`]: the embedded Inter, JetBrains Mono and Lucide fonts (UX-065).
//! - [`components`]: the components of spec 006, section 7, as thin functions over egui.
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
//! Two marker macros, [`key!`] and [`data!`], mark the only other string literals the crate may
//! hold: identifiers that are never shown, and sample data that the gallery shows as data. The
//! test in `tests/source_rules.rs` fails on any other literal with words in it.

pub mod app;
pub mod appearance;
pub mod components;
pub mod focus;
pub mod fonts;
pub mod gallery;
pub mod icons;
pub mod tokens;

mod a11y;
pub(crate) mod preview;

pub use a11y::{Busy, describe};

/// Marks a string literal as an identifier that is never shown to the user: an id salt, a font
/// family name, a test ID. It expands to the literal unchanged. The hard-coded-text test
/// (ARC-070) accepts literals inside it.
#[macro_export]
macro_rules! key {
    ($text:literal) => {
        $text
    };
}

/// Marks a literal as sample data that the gallery shows as data, such as a document path or a
/// field value, which is never translated. It expands to the literal unchanged. The
/// hard-coded-text test (ARC-070) and the token rule test (UX-062) accept literals inside it.
#[macro_export]
macro_rules! data {
    ($value:literal) => {
        $value
    };
}

/// Prepares an egui context for FireCraft: embeds the fonts (UX-065) and registers the focus
/// ring (UX-121). Call it once, before the first frame. The appearance is applied separately,
/// by [`appearance::Appearance::apply`].
pub fn install(ctx: &egui::Context) {
    fonts::install(ctx);
    focus::install(ctx);
}
