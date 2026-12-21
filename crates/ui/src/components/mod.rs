//! The components of spec 006, section 7.
//!
//! Each is a thin function or builder over egui that adds what egui leaves out: the FireCraft
//! look from [`crate::tokens`], the accessible role, name, state and value (UX-120), a visible
//! focus ring (UX-121, painted by [`crate::focus`]), a minimum target size (UX-126), a reason
//! for every disabled control (UX-083), validation text next to its field (UX-129) and an icon or
//! text beside every status color (UX-123).
//!
//! Every visible text, accessible name and tooltip is passed in already translated, or made
//! with `tr!` here (ARC-070).
//!
//! ## Colors
//!
//! Each module declares, in its `INKS`, every color it draws as text or as a meaningful
//! graphic and the backgrounds it draws it on, and takes those colors from the declarations.
//! [`INKS`] gathers them; the contrast test checks every pair (UX-064), and the source scan
//! refuses a foreground color taken any other way.
//!
//! ## Ids, for screen authors
//!
//! A component that keeps state between frames derives its id from its parent `Ui` and its
//! label: a select from its label, a splitter from its name. Two of them with the same label in
//! the same parent would share an id; egui then paints an id clash warning in debug builds. Put
//! each in a parent of its own with `Ui::push_id` in that rare case. Overlays live at the level
//! of the context and take an [`egui::Id`]: make it with `Id::unique` from something unique in
//! the app, not with the deprecated `Id::new`.

pub mod button;
pub mod chip;
pub mod choice;
pub mod feedback;
pub mod field;
pub mod layout;
pub mod menu;
pub mod overlay;
pub mod tabs;

pub use button::{Button, IconButton, Variant};
pub use chip::{Environment, Status, Tone};
pub use field::{FieldKind, TextArea, TextField};

use crate::tokens::contrast::Ink;

/// Every color the interface draws as text or a meaningful graphic, with what it draws it on:
/// the egui style, the focus ring, each component, the gallery and the app's own screens. The
/// contrast test checks every pair, in every theme (UX-064).
pub const INKS: &[&[Ink]] = &[
    crate::appearance::INKS,
    crate::focus::INKS,
    button::INKS,
    chip::INKS,
    choice::INKS,
    feedback::INKS,
    field::INKS,
    layout::INKS,
    menu::INKS,
    overlay::INKS,
    tabs::INKS,
    crate::gallery::INKS,
    crate::data_views::INKS,
    crate::app::home::INKS,
    crate::app::google::INKS,
    crate::app::overview::INKS,
    crate::app::emulators::INKS,
    crate::app::switcher::INKS,
    crate::app::shell::INKS,
    crate::app::settings::INKS,
    crate::app::data::INKS,
    crate::app::about::INKS,
    crate::app::privacy::INKS,
    crate::app::first_run::INKS,
    crate::app::add::INKS,
    crate::app::capability::INKS,
    crate::app::editing::colour::INKS,
    crate::app::editing::settings_of::INKS,
    crate::app::editing::credential::INKS,
    crate::app::editing::arrange::INKS,
    crate::app::suggest::INKS,
    crate::app::workspace::INKS,
    crate::app::workspace::dialogs::INKS,
];

/// Draws `add` with style changes that last only for it, in the same `Ui`.
///
/// `Ui::scope` would do the same in a child `Ui`, but a child `Ui` asks for all the width left
/// in a row, so a wrapping row (`Ui::horizontal_wrapped`) could no longer move the control to
/// its next line.
pub(crate) fn styled<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let saved = std::sync::Arc::clone(ui.style());
    let inner = add(ui);
    ui.set_style(saved);
    inner
}
