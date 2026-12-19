//! The accessibility tree walk (UX-120, UX-081).

use egui::accesskit::{Action, NodeId, Role, Toggled};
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
    /// A text the node presents (its name, value, description, placeholder, shortcut, tooltip
    /// or role or state description, named here) holds an icon's glyph (a private-use
    /// character), which a screen reader cannot read. Decorative icons are hidden; a
    /// meaningful one gets a name in words.
    Glyph(&'static str),
    /// The description repeats the name, so it is read twice and says nothing more.
    DescriptionRepeatsName,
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
/// - a node with an icon glyph in any text it presents;
/// - a node whose description is its name again.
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
        for (field, text) in texts(&node) {
            if text.chars().any(is_private_use) {
                found.push(Problem {
                    issue: Issue::Glyph(field),
                    node: describe(&node),
                });
            }
        }
        let name = node.label().unwrap_or_default();
        if !name.trim().is_empty() && node.description().as_deref() == Some(name.as_str()) {
            found.push(Problem {
                issue: Issue::DescriptionRepeatsName,
                node: describe(&node),
            });
        }
    }
    found
}

/// Every text a node presents, with the name of its field.
fn texts(node: &AccessKitNode<'_>) -> Vec<(&'static str, String)> {
    let data = node.data();
    let own = |text: Option<&str>| text.map(str::to_owned);
    [
        ("name", node.label()),
        ("value", node.value()),
        ("description", node.description()),
        ("placeholder", own(data.placeholder())),
        ("keyboard shortcut", own(data.keyboard_shortcut())),
        ("tooltip", own(data.tooltip())),
        ("role description", own(data.role_description())),
        ("state description", own(data.state_description())),
    ]
    .into_iter()
    .filter_map(|(field, text)| Some((field, text?)))
    .collect()
}

/// Whether `c` is in the Basic Multilingual Plane's private use area, where icon fonts put
/// their glyphs.
const fn is_private_use(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}')
}

/// The visible nodes that can take keyboard focus, with a description of each. Disabled
/// controls count: they stay in the keyboard order so that their reason can be read (UX-083).
#[must_use]
pub fn focusable<State>(harness: &Harness<'_, State>) -> Vec<(NodeId, String)> {
    harness
        .root()
        .children_recursive()
        .map(|node| node.accesskit_node())
        .filter(|node| !is_hidden(node))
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

/// What a node tells assistive technology about itself: its role, name and states, the facts a
/// screen reader announces (UX-120).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub role: Option<Role>,
    pub name: String,
    pub description: Option<String>,
    /// Checked (`Some(true)`), not checked (`Some(false)`) or mixed (`None` with
    /// [`Facts::mixed`]); `None` when the node is not a toggle.
    pub checked: Option<bool>,
    pub mixed: bool,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub disabled: bool,
    pub invalid: bool,
    pub busy: bool,
    pub value: Option<f64>,
    pub range: Option<(f64, f64)>,
}

/// The facts of a node.
#[must_use]
pub fn facts(node: &AccessKitNode<'_>) -> Facts {
    let data = node.data();
    let (checked, mixed) = match data.toggled() {
        Some(Toggled::True) => (Some(true), false),
        Some(Toggled::False) => (Some(false), false),
        Some(Toggled::Mixed) => (None, true),
        None => (None, false),
    };
    Facts {
        role: Some(node.role()),
        name: node.label().unwrap_or_default(),
        description: node.description(),
        checked,
        mixed,
        selected: data.is_selected(),
        expanded: data.is_expanded(),
        disabled: node.is_disabled(),
        invalid: data.invalid().is_some(),
        busy: data.is_busy(),
        value: data.numeric_value(),
        range: data.min_numeric_value().zip(data.max_numeric_value()),
    }
}

/// The facts of every visible node.
#[must_use]
pub fn all_facts<State>(harness: &Harness<'_, State>) -> Vec<(Facts, String)> {
    harness
        .root()
        .children_recursive()
        .map(|node| node.accesskit_node())
        .filter(|node| !is_hidden(node))
        .map(|node| (facts(&node), describe(&node)))
        .collect()
}
