//! How the side panels stand in each breakpoint class, kept on this device over a restart
//! (UX-002).

use firecraft_engine::settings::panels::{PANEL_WIDTHS, Panel, Panels, PanelsOfClass};

use super::Front;
use crate::app::layout::{LayoutClass, PerClass};
use crate::app::preferences::Preferences;
use crate::app::shell::{Side, Sides, Which, overlays};
use crate::tokens::workbench::shell::DETAILS;

/// How the panels stand where nothing is kept.
fn usual(class: LayoutClass) -> Sides {
    let mut sides = Sides::new(!overlays(class), false);
    sides.inspector.width = DETAILS;
    sides
}

/// The panels as `kept` says, where each class says it, and as they usually stand elsewhere.
pub(super) fn sides_of(kept: &Panels) -> PerClass<Sides> {
    let with = |class: LayoutClass, kept: PanelsOfClass| {
        let mut sides = usual(class);
        let put = |side: &mut Side, kept: Panel| {
            side.open = kept.open.unwrap_or(side.open);
            side.width = kept.width.map_or(side.width, f32::from);
        };
        put(&mut sides.navigator, kept.navigator);
        put(&mut sides.inspector, kept.inspector);
        // One that would lie over the workspace is not open before it is asked for.
        sides.navigator.open &= !overlays(class);
        sides
    };
    PerClass {
        compact: with(LayoutClass::Compact, PanelsOfClass::default()),
        medium: with(LayoutClass::Medium, kept.medium),
        expanded: with(LayoutClass::Expanded, kept.expanded),
        wide: with(LayoutClass::Wide, kept.wide),
    }
}

/// `side` as it is kept: only what is not as it usually is.
fn kept_of(side: Side, usual: Side, overlays: bool) -> Panel {
    Panel {
        open: (side.open != usual.open && !overlays).then_some(side.open),
        width: ((side.width - usual.width).abs() >= 1.0).then(|| whole(side.width)),
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "within the range that is kept, which the clamp sees to"
)]
fn whole(width: f32) -> u16 {
    let (least, most) = (*PANEL_WIDTHS.start(), *PANEL_WIDTHS.end());
    // In this order a width that is no number is the least.
    width.round().max(f32::from(least)).min(f32::from(most)) as u16
}

impl Front {
    /// Takes over how the panels stand when what is kept of it is not `before` any more: it was
    /// read just now, another window changed it, or all data was erased.
    pub(super) fn follow_panels(&mut self, before: &Panels) {
        let now = self.preferences().panels;
        if now != *before {
            self.sides = sides_of(&now);
        }
    }

    /// Keeps how the panels stand now, for the next start.
    pub fn keep_panels(&mut self) {
        let of = |class: LayoutClass| {
            let (now, usual) = (*self.sides.get(class), usual(class));
            PanelsOfClass {
                navigator: kept_of(now.navigator, usual.navigator, overlays(class)),
                inspector: kept_of(now.inspector, usual.inspector, false),
            }
        };
        let panels = Panels {
            medium: of(LayoutClass::Medium),
            expanded: of(LayoutClass::Expanded),
            wide: of(LayoutClass::Wide),
        };
        self.set_preferences(Preferences {
            panels,
            ..self.preferences().clone()
        });
    }

    /// How wide a panel is where the user has not changed it.
    #[must_use]
    pub fn usual_width(class: LayoutClass, which: Which) -> f32 {
        let usual = usual(class);
        match which {
            Which::Navigator => usual.navigator.width,
            Which::Inspector => usual.inspector.width,
        }
    }

    /// Opens or closes the inspector in `class`, for the tabs that are opened from now on; whether
    /// it is open in a tab, that tab says itself.
    pub fn open_inspector(&mut self, class: LayoutClass, open: bool) {
        self.sides.get_mut(class).inspector.open = open;
        self.keep_panels();
    }
}

#[cfg(test)]
mod tests {
    use firecraft_engine::settings::panels::{Panel, Panels, PanelsOfClass};
    use firecraft_testkit::covers;

    use super::{sides_of, usual, whole};
    use crate::app::layout::LayoutClass;

    #[test]
    fn what_is_kept_stands_in_its_class_alone_and_a_drawer_is_never_open_at_a_start() {
        covers!(UI: "UX-002");
        let panel = |open, width| Panel { open, width };
        let kept = Panels {
            medium: PanelsOfClass {
                navigator: panel(Some(true), Some(410)),
                inspector: panel(Some(true), None),
            },
            expanded: PanelsOfClass {
                navigator: panel(Some(false), None),
                inspector: panel(None, Some(500)),
            },
            wide: PanelsOfClass::default(),
        };
        let sides = sides_of(&kept);
        assert!(!sides.medium.navigator.open && sides.medium.inspector.open);
        assert!((sides.medium.navigator.width - 410.0).abs() < f32::EPSILON);
        assert!(!sides.expanded.navigator.open && !sides.expanded.inspector.open);
        assert!((sides.expanded.inspector.width - 500.0).abs() < f32::EPSILON);
        assert_eq!(sides.wide, usual(LayoutClass::Wide));
        assert_eq!(whole(f32::NAN), whole(0.0));
        assert_eq!(whole(1.0e9), 2_000);
    }
}
