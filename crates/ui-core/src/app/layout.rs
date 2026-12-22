//! The four layout classes of spec 006, section 5 (UX-040), and state kept once per class.
//!
//! The class comes from the **layout width**: the window's width in points divided by the
//! interface scale. egui already measures in those points (the interface scale is its zoom
//! factor), so the width of the app's area is the layout width.

use crate::tokens::breakpoint;

/// One of the four layout classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayoutClass {
    /// Below 640 points: one region at a time, the rail as a bottom bar.
    Compact,
    /// 640 to 1023 points: rail and workspace; navigator and inspector as overlay drawers.
    Medium,
    /// 1024 to 1439 points: rail, navigator and workspace; the inspector as a side panel.
    Expanded,
    /// 1440 points and above: every region side by side.
    Wide,
}

impl LayoutClass {
    /// Every class, narrowest first.
    pub const ALL: [Self; 4] = [Self::Compact, Self::Medium, Self::Expanded, Self::Wide];

    /// The class of a layout `width` in points. A width that is not a number is Compact.
    #[must_use]
    pub fn of_width(width: f32) -> Self {
        if width >= breakpoint::WIDE {
            Self::Wide
        } else if width >= breakpoint::EXPANDED {
            Self::Expanded
        } else if width >= breakpoint::MEDIUM {
            Self::Medium
        } else {
            Self::Compact
        }
    }

    /// The class of a window `window_width` screen points wide at the interface `scale`.
    #[must_use]
    pub fn of_window(window_width: f32, scale: f32) -> Self {
        if scale.is_finite() && scale > 0.0 {
            Self::of_width(window_width / scale)
        } else {
            Self::of_width(window_width)
        }
    }
}

/// A value kept once for each layout class, such as the size and state of the side regions
/// (UX-002).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerClass<T> {
    pub compact: T,
    pub medium: T,
    pub expanded: T,
    pub wide: T,
}

impl<T> PerClass<T> {
    /// The value of `class`.
    #[must_use]
    pub const fn get(&self, class: LayoutClass) -> &T {
        match class {
            LayoutClass::Compact => &self.compact,
            LayoutClass::Medium => &self.medium,
            LayoutClass::Expanded => &self.expanded,
            LayoutClass::Wide => &self.wide,
        }
    }

    /// The value of `class`, to change.
    pub const fn get_mut(&mut self, class: LayoutClass) -> &mut T {
        match class {
            LayoutClass::Compact => &mut self.compact,
            LayoutClass::Medium => &mut self.medium,
            LayoutClass::Expanded => &mut self.expanded,
            LayoutClass::Wide => &mut self.wide,
        }
    }
}
