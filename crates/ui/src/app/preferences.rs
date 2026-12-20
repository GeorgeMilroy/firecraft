//! The user's settings (UX-164) and where they are kept.
//!
//! [`Preferences`] holds what the user chose. What the platform reports ([`super::System`]) is
//! combined with it each frame, and the user's choice wins: a motion setting other than
//! "follow the system" is used whatever the system says.
//!
//! In M0 the settings last for the session: [`SessionStore`] keeps them in memory. The local
//! store of M1 implements [`PreferenceStore`] and takes its place, without a change to the
//! screens, which only ever read and write through the store.

use crate::appearance::{Appearance, Density, Motion, ThemeChoice};
use crate::tokens;

/// Whether transitions run: as the system asks, or as the user chose (UX-125).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionChoice {
    /// Follow the operating system's or browser's reduced-motion preference.
    #[default]
    System,
    /// Transitions run, whatever the system asks.
    Full,
    /// Transitions are removed, whatever the system asks.
    Reduced,
}

impl MotionChoice {
    /// The motion to use, given what the system asks for, or `None` when the platform cannot
    /// tell: following a system that says nothing is full motion.
    #[must_use]
    pub const fn resolve(self, system: Option<Motion>) -> Motion {
        match self {
            Self::System => match system {
                Some(motion) => motion,
                None => Motion::Full,
            },
            Self::Full => Motion::Full,
            Self::Reduced => Motion::Reduced,
        }
    }
}

/// Every setting that works in M0, as the user chose it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preferences {
    pub theme: ThemeChoice,
    pub density: Density,
    /// The interface scale, from 0.8 to 2.0 (UX-068); [`Appearance::clamped_scale`] keeps it
    /// in range when it is applied.
    pub scale: f32,
    pub motion: MotionChoice,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            density: Density::default(),
            scale: tokens::scale::DEFAULT,
            motion: MotionChoice::default(),
        }
    }
}

impl Preferences {
    /// The appearance these preferences give on a system that reports `motion` and `pointer`.
    #[must_use]
    pub fn appearance(&self, system: super::System) -> Appearance {
        Appearance {
            theme: self.theme,
            density: self.density,
            scale: self.scale,
            pointer: system.pointer,
            motion: self.motion.resolve(system.motion),
        }
    }
}

/// Where the settings are kept. The screens read and write only through it.
pub trait PreferenceStore {
    /// The settings kept, or the defaults when none are.
    fn load(&self) -> Preferences;
    /// Keeps `preferences`, replacing what was kept.
    fn save(&mut self, preferences: &Preferences);
}

/// Keeps the settings in memory, for the session only (M0).
#[derive(Clone, Copy, Debug, Default)]
pub struct SessionStore {
    kept: Option<Preferences>,
}

impl PreferenceStore for SessionStore {
    fn load(&self) -> Preferences {
        self.kept.unwrap_or_default()
    }

    fn save(&mut self, preferences: &Preferences) {
        self.kept = Some(*preferences);
    }
}
