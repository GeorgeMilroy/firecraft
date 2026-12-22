//! The contrast rules of `firecraft-ui-core` (UX-064), with the ratio of two of egui's colors.

use egui::Color32;

pub use firecraft_ui_core::tokens::contrast::*;

use crate::toolkit::plain;

/// The WCAG 2 contrast ratio of two opaque colors, from 1 to 21.
#[must_use]
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    firecraft_ui_core::tokens::contrast::contrast_ratio(plain(a), plain(b))
}
