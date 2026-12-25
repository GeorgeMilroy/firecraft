//! The shell's regions as values (spec 006, section 3): which there are, which side regions are
//! open in a layout class, and where the workspace is.

use firecraft_i18n::tr;

use super::layout::LayoutClass;
use crate::tokens::shell;

/// Where the workspace is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Destination {
    /// Home, the list of projects, where the app starts (UX-360).
    #[default]
    Start,
    /// The overview of the active connection (UX-361).
    Overview,
    /// Settings, About among its sections (UX-164).
    Settings,
    /// The log of the changes made to remote data (JOB-121).
    Activity,
    /// What FireCraft counted of its own requests (PRD-051).
    Usage,
}

/// One side region: whether it is open, and how wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    /// Whether it is shown.
    pub open: bool,
    /// Its width in layout points, as the user left it.
    pub width: f32,
}

/// The navigator and the inspector of one layout class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sides {
    pub navigator: Side,
    pub inspector: Side,
}

impl Sides {
    pub const fn new(navigator: bool, inspector: bool) -> Self {
        Self {
            navigator: Side {
                open: navigator,
                width: shell::NAVIGATOR,
            },
            inspector: Side {
                open: inspector,
                width: shell::INSPECTOR,
            },
        }
    }
}

/// Which side region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Navigator,
    Inspector,
}

/// A value for each side region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BySide<T> {
    pub navigator: T,
    pub inspector: T,
}

impl<T> BySide<T> {
    pub const fn get(&self, which: Which) -> &T {
        match which {
            Which::Navigator => &self.navigator,
            Which::Inspector => &self.inspector,
        }
    }

    pub const fn get_mut(&mut self, which: Which) -> &mut T {
        match which {
            Which::Navigator => &mut self.navigator,
            Which::Inspector => &mut self.inspector,
        }
    }
}

/// The regions of spec 006, section 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    TopBar,
    Rail,
    Navigator,
    Workspace,
    Inspector,
    StatusBar,
}

impl Region {
    /// The region's accessible name.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::TopBar => tr!("Top bar"),
            Self::Rail => tr!("Rail"),
            Self::Navigator => tr!("Navigator"),
            Self::Workspace => tr!("Workspace"),
            Self::Inspector => tr!("Inspector"),
            Self::StatusBar => tr!("Status bar"),
        }
    }
}

/// Whether the side regions of `class` cover the workspace, as pages or drawers.
pub const fn overlays(class: LayoutClass) -> bool {
    matches!(class, LayoutClass::Compact | LayoutClass::Medium)
}
