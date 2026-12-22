//! The appearance settings: theme (UX-060), density (UX-063), interface scale (UX-068), pointer
//! (UX-044) and motion (UX-125), as plain values.
//!
//! [`Appearance`] is a small value that the shell owns, with the rest of the settings. The
//! interface crate applies it to its toolkit; [`Look`] holds the few facts components read while
//! drawing.

use crate::tokens;

/// Light, Dark, or follow the operating system or browser (UX-060).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeChoice {
    Light,
    Dark,
    /// Follows the system, and changes live when it changes.
    #[default]
    System,
}

/// Row and control heights (UX-063).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

/// The kind of pointer in use (UX-044). Coarse pointers get 44-point targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Pointer {
    #[default]
    Fine,
    Coarse,
}

/// Whether the system asks for reduced motion (UX-125).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Motion {
    #[default]
    Full,
    /// Transitions are removed, and the busy spinner stands still.
    Reduced,
}

/// Everything about how the interface looks, as the user and the system set it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appearance {
    pub theme: ThemeChoice,
    pub density: Density,
    /// The interface scale, a factor from 0.8 to 2.0 on top of the system's display scale.
    /// [`Appearance::clamped_scale`] holds it to that range.
    pub scale: f32,
    /// Set by the frame from the platform: a touch screen, or the browser's `pointer: coarse`.
    pub pointer: Pointer,
    /// Set by the frame from the platform's reduced-motion preference.
    pub motion: Motion,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            density: Density::default(),
            scale: tokens::scale::DEFAULT,
            pointer: Pointer::default(),
            motion: Motion::default(),
        }
    }
}

impl Appearance {
    /// The facts about this appearance that components read while drawing.
    #[must_use]
    pub const fn look(&self) -> Look {
        Look {
            density: self.density,
            pointer: self.pointer,
            motion: self.motion,
        }
    }

    /// The scale, within 80% to 200% and on a 10% step. A scale that is not a number is 100%.
    #[must_use]
    pub fn clamped_scale(&self) -> f32 {
        if self.scale.is_nan() {
            return tokens::scale::DEFAULT;
        }
        let steps = (self.scale / tokens::scale::STEP).round();
        (steps * tokens::scale::STEP).clamp(tokens::scale::MIN, tokens::scale::MAX)
    }

    /// One step larger, up to 200%.
    pub fn zoom_in(&mut self) {
        self.scale = (self.clamped_scale() + tokens::scale::STEP).min(tokens::scale::MAX);
        self.scale = self.clamped_scale();
    }

    /// One step smaller, down to 80%.
    pub fn zoom_out(&mut self) {
        self.scale = (self.clamped_scale() - tokens::scale::STEP).max(tokens::scale::MIN);
        self.scale = self.clamped_scale();
    }

    /// Back to 100%.
    pub fn reset_zoom(&mut self) {
        self.scale = tokens::scale::DEFAULT;
    }
}

/// What components need to know about the appearance that a toolkit's style may not hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub density: Density,
    pub pointer: Pointer,
    pub motion: Motion,
}

impl Look {
    /// The height of a regular control at this density.
    #[must_use]
    pub fn control_height(self) -> f32 {
        let height = match self.density {
            Density::Comfortable => tokens::control::REGULAR,
            Density::Compact => tokens::control::COMPACT,
        };
        height.max(self.min_target())
    }

    /// The height of a row in a list, table or menu at this density.
    #[must_use]
    pub fn row_height(self) -> f32 {
        let height = match self.density {
            Density::Comfortable => tokens::row::COMFORTABLE,
            Density::Compact => tokens::row::COMPACT,
        };
        height.max(self.min_target())
    }

    /// The smallest a pointer target may be in either direction (UX-126, UX-044).
    #[must_use]
    pub fn min_target(self) -> f32 {
        match self.pointer {
            Pointer::Fine => tokens::target::FINE,
            Pointer::Coarse => tokens::target::COARSE,
        }
    }

    /// Whether transitions run.
    #[must_use]
    pub fn animates(self) -> bool {
        self.motion == Motion::Full
    }
}
