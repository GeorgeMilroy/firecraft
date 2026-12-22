//! What a component tells assistive technology beyond what the toolkit's builders cover.
//!
//! GPUI sets a role, a name, a value and most states on an element. It has no builder for
//! *disabled*, *invalid*, *busy*, *modal* and live regions; [`Describe::semantics`] writes those
//! on the element's node itself. Every element with a role goes through it.
//!
//! The toolkit's report of its tree, which tests read, leaves the same states out, and the
//! bounds. With the test-only `probe` feature they are added to it, in a property the interface
//! never uses ([`PROBE`]).

use gpui::accesskit::{HasPopup, Invalid, Live, Node, SortDirection};
use gpui::{Role, SharedString, StatefulInteractiveElement};

/// The states of a node that the toolkit has no builder for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct States {
    pub disabled: bool,
    pub invalid: bool,
    pub busy: bool,
    pub modal: bool,
    pub read_only: bool,
    pub multiselectable: bool,
    /// The kind of popup the control opens.
    pub popup: Option<HasPopup>,
    /// How a change of the node is announced (UX-127).
    pub live: Option<Live>,
    /// The order the rows have by this column header.
    pub sort: Option<SortDirection>,
}

impl States {
    #[must_use]
    pub fn disabled(disabled: bool) -> Self {
        Self {
            disabled,
            ..Self::default()
        }
    }

    fn write(self, node: &mut Node) {
        if self.disabled {
            node.set_disabled();
        }
        if self.invalid {
            node.set_invalid(Invalid::True);
        }
        if self.busy {
            node.set_busy();
        }
        if self.modal {
            node.set_modal();
        }
        if self.read_only {
            node.set_read_only();
        }
        if self.multiselectable {
            node.set_multiselectable();
        }
        if let Some(popup) = self.popup {
            node.set_has_popup(popup);
        }
        if let Some(live) = self.live {
            node.set_live(live);
        }
        if let Some(sort) = self.sort {
            node.set_sort_direction(sort);
        }
    }
}

/// Gives an element its role, name and states.
pub trait Describe: StatefulInteractiveElement + Sized {
    /// The role, the name and the states of the element, which must have an id.
    #[must_use]
    fn semantics(self, role: Role, name: impl Into<SharedString>, states: States) -> Self {
        self.role(role)
            .aria_label(name)
            .a11y_synthetic_children(move |tree| {
                let node = tree.parent_node();
                states.write(node);
                #[cfg(feature = "probe")]
                probe(node);
            })
    }
}

impl<T: StatefulInteractiveElement> Describe for T {}

/// The property of the toolkit's report that carries what the report leaves out, as
/// `key=value` pairs with `;` between them.
#[cfg(feature = "probe")]
pub const PROBE: &str = "access_key";

#[cfg(feature = "probe")]
fn probe(node: &mut Node) {
    use std::fmt::Write as _;

    let mut facts = String::new();
    for (name, holds) in [
        ("disabled", node.is_disabled()),
        ("invalid", node.invalid().is_some()),
        ("busy", node.is_busy()),
        ("modal", node.is_modal()),
        ("read_only", node.is_read_only()),
        ("multiselectable", node.is_multiselectable()),
        ("popup", node.has_popup().is_some()),
    ] {
        // Writing to a `String` cannot fail.
        let _ = write!(facts, "{name}={holds};");
    }
    if let Some(live) = node.live() {
        let _ = write!(facts, "live={live:?};");
    }
    if let Some(sort) = node.sort_direction() {
        let _ = write!(facts, "sort={sort:?};");
    }
    if let Some(bounds) = node.bounds() {
        let _ = write!(
            facts,
            "bounds={},{},{},{};",
            bounds.x0, bounds.y0, bounds.x1, bounds.y1
        );
    }
    node.set_access_key(facts);
}
