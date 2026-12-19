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
