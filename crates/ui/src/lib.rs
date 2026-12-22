//! # firecraft-ui (layer L6)
//!
//! The egui interface: components, screens and the application shell, over the tokens, models and
//! texts of `firecraft-ui-core`, whose values [`toolkit`] turns into egui's types. Every
//! action it can trigger is a variant of one action enumeration, mapped to a command or marked
//! interface-only (ARC-034).
//!
//! May depend on layers L0 to L5 and is the only library crate allowed to depend on an interface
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
//! Start an app with [`install`] once, then call [`appearance::Apply::apply`] whenever the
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
//! Two marker macros of `firecraft-ui-core` hold the only other string literals the crate may
//! have:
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
pub mod focus;
pub mod fonts;
pub mod gallery;
pub mod icons;
pub mod tokens;
pub mod toolkit;

mod a11y;
pub(crate) mod preview;

pub use a11y::{Busy, describe};
pub use firecraft_ui_core::dates;

pub(crate) use firecraft_ui_core::{data, ident, wire};

/// Prepares an egui context for FireCraft: embeds the fonts (UX-065) and registers the focus
/// ring (UX-121). Call it once, before the first frame. The appearance is applied separately,
/// by [`appearance::Apply::apply`].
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
