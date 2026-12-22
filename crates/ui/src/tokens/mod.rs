//! The design tokens (`firecraft_ui_core::tokens`) with the palettes in egui's colors.

pub mod color;
pub mod contrast;

pub use firecraft_ui_core::tokens::*;

/// Converts a spacing token to an egui margin, which counts in whole points. Spacing tokens are
/// small whole numbers, so the conversion is exact; anything out of range saturates.
#[must_use]
pub fn margin(points: f32) -> i8 {
    // `as` from a float saturates and maps NaN to zero, which is the wanted behavior here.
    points.round() as i8
}
