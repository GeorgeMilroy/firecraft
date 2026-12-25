//! Which side panels are open and how wide they are, per breakpoint class (UX-002).
//!
//! It follows from the window and the screen in front of the user, so it is device-local: neither
//! exported nor imported, and left by a reset.

use serde::{Deserialize, Serialize};

/// How wide a panel can be kept, in points at the usual scale. The window narrows it further.
pub const PANEL_WIDTHS: std::ops::RangeInclusive<u16> = 160..=2_000;

/// A side panel as the user left it. What was never changed is not there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panel {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    /// In points at the usual scale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u16>,
}

/// The panels of one breakpoint class.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelsOfClass {
    pub navigator: Panel,
    pub inspector: Panel,
}

/// See the module documentation (`appearance.panels`). In the Compact class a panel is a page,
/// which has neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panels {
    pub medium: PanelsOfClass,
    pub expanded: PanelsOfClass,
    pub wide: PanelsOfClass,
}

impl Panels {
    /// Whether each width is one that a panel can have.
    pub(super) fn fits(&self) -> bool {
        [self.medium, self.expanded, self.wide]
            .iter()
            .flat_map(|class| [class.navigator.width, class.inspector.width])
            .flatten()
            .all(|width| PANEL_WIDTHS.contains(&width))
    }
}
