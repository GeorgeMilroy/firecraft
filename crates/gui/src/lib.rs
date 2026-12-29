//! The GPUI interface of FireCraft (ADR-0019): the theme, the embedded fonts and icons, the
//! components and the gallery that shows them.
//!
//! An app calls [`install`] once, then opens a window over an [`app::AppView`]. All words a
//! component shows come from its caller, already in the user's language (UX-140).

pub mod app;
pub mod clipboard;
pub mod components;
pub mod dragging;
pub mod files;
pub mod gallery;
pub mod icons;
pub mod keys;
pub mod semantics;
pub mod text;
pub mod theme;

use gpui::App;

/// Gives the toolkit the embedded fonts and FireCraft's key bindings.
///
/// # Errors
/// The toolkit cannot read an embedded font.
pub fn install(cx: &mut App) -> Result<(), String> {
    text::install(cx)?;
    keys::install(cx);
    components::field::install(cx);
    Ok(())
}
