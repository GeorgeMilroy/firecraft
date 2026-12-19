//! The accessibility tree walk (UX-120, UX-081).

use egui::accesskit::{Action, NodeId, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{AccessKitNode, NodeT as _};

/// A visible node of the accessibility tree that a person using assistive technology could not
/// make sense of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// What is wrong.
    pub issue: Issue,
    /// The node's role, bounds and nearest named ancestor, to find it by.
    pub node: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    /// The node states no role.
    NoRole,
    /// The node needs a name and has none.
    NoName,
    /// The name holds an icon's glyph (a private-use character), which a screen reader cannot
    /// read: the name should be the visible label alone.
    GlyphInName,
}

/// Roles that mean nothing without a name, besides the input roles egui lists in
/// [`egui::accessibility::is_input`]: things a person reaches by name or that announce
/// themselves.
const NAMED_ROLES: [Role; 9] = [
    Role::ProgressIndicator,
    Role::Dialog,
    Role::AlertDialog,
    Role::TabList,
    Role::RadioGroup,
    Role::Navigation,
    Role::List,
    Role::ListItem,
    Role::Alert,
];

/// Walks every visible node and returns the problems found (UX-120):
///
/// - a node whose role is `Unknown`;
/// - a node without a name that is an input (egui's list), has one of [`NAMED_ROLES`], or can
///   take keyboard focus;
/// - a node whose name contains an icon glyph.
///
/// A name is a non-blank label, from the node itself or from what labels it, or for a text
/// field a non-blank placeholder. Hidden nodes and their descendants are skipped: they are not
/// presented.
#[must_use]
pub fn problems<State>(harness: &Harness<'_, State>) -> Vec<Problem> {
    let mut found = Vec::new();
    for node in harness.root().children_recursive() {
        let node = node.accesskit_node();
        if is_hidden(&node) {
            continue;
        }
        let role = node.role();
        if role == Role::Unknown {
            found.push(Problem {
                issue: Issue::NoRole,
                node: describe(&node),
            });
            continue;
        }
        let needs_name = egui::accessibility::is_input(role)
            || NAMED_ROLES.contains(&role)
            || node.data().supports_action(Action::Focus);
        if needs_name && !has_name(&node) {
            found.push(Problem {
                issue: Issue::NoName,
                node: describe(&node),
            });
        }
        if node
            .label()
            .is_some_and(|label| label.chars().any(is_private_use))
        {
            found.push(Problem {
                issue: Issue::GlyphInName,
                node: describe(&node),
            });
        }
    }
    found
}

/// Whether `c` is in the Basic Multilingual Plane's private use area, where icon fonts put
/// their glyphs.
const fn is_private_use(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}')
}

/// The visible, enabled nodes that can take keyboard focus, with a description of each.
#[must_use]
pub fn focusable<State>(harness: &Harness<'_, State>) -> Vec<(NodeId, String)> {
    harness
        .root()
        .children_recursive()
        .map(|node| node.accesskit_node())
        .filter(|node| !is_hidden(node) && !node.is_disabled())
        .filter(|node| node.data().supports_action(Action::Focus))
        .map(|node| (node.locate().0, describe(&node)))
        .collect()
}

/// Whether the node or one of its ancestors is hidden.
fn is_hidden(node: &AccessKitNode<'_>) -> bool {
    core::iter::successors(Some(*node), AccessKitNode::parent).any(|node| node.is_hidden())
}

fn has_name(node: &AccessKitNode<'_>) -> bool {
    let label = node.label().is_some_and(|label| !label.trim().is_empty());
    let placeholder = node
        .data()
        .placeholder()
        .is_some_and(|placeholder| !placeholder.trim().is_empty());
    label || placeholder
}

/// The node's role and name, its bounds, and its nearest named ancestor.
#[must_use]
pub fn describe(node: &AccessKitNode<'_>) -> String {
    let name = node
        .label()
        .map_or_else(String::new, |label| format!(" {label:?}"));
    let ancestor = core::iter::successors(node.parent(), AccessKitNode::parent)
        .find_map(|ancestor| ancestor.label())
        .map_or_else(String::new, |label| format!(" inside {label:?}"));
    format!(
        "{:?}{name} at {:?}{ancestor}",
        node.role(),
        node.raw_bounds()
    )
}
