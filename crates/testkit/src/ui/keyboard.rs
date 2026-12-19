//! Keyboard traversal (UX-121).

use egui::accesskit::NodeId;
use egui::{Id, Key, Modifiers};
use egui_kittest::Harness;

use super::tree;

/// What pressing Tab over and over did.
#[derive(Clone, Debug, Default)]
pub struct Traversal {
    /// The controls that took focus, in order, each once.
    pub reached: Vec<Id>,
    /// Controls where Tab did not move the focus, so that the walk pressed Escape and then Tab
    /// to go on (a code field, where Tab indents).
    pub held: Vec<Id>,
    /// Whether the walk came back round to the first control it reached.
    pub wrapped: bool,
}

impl Traversal {
    /// The focusable controls of the tree that Tab never reached, described.
    #[must_use]
    pub fn missed<State>(&self, harness: &Harness<'_, State>) -> Vec<String> {
        let reached = self
            .reached
            .iter()
            .map(Id::accesskit_id)
            .collect::<Vec<NodeId>>();
        tree::focusable(harness)
            .into_iter()
            .filter(|(id, _)| !reached.contains(id))
            .map(|(_, description)| description)
            .collect()
    }
}

/// The control that has keyboard focus.
#[must_use]
pub fn focused<State>(harness: &Harness<'_, State>) -> Option<Id> {
    harness.ctx.memory(|memory| memory.focused())
}

/// Presses `key` and lets the interface settle.
pub fn press<State>(harness: &mut Harness<'_, State>, key: Key) {
    harness.key_press(key);
    harness.run_ok();
}

/// Presses `key` with `modifiers` and lets the interface settle.
pub fn press_with<State>(harness: &mut Harness<'_, State>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run_ok();
}

/// Starts with nothing focused and presses Tab until the focus comes back to the first control
/// it reached, at most `limit` times. Where Tab does not move the focus, it presses Escape and
/// Tab once more, and notes the control in [`Traversal::held`].
pub fn tab_through<State>(harness: &mut Harness<'_, State>, limit: usize) -> Traversal {
    if let Some(id) = focused(harness) {
        harness.ctx.memory_mut(|memory| memory.surrender_focus(id));
        harness.run_ok();
    }
    let mut walk = Traversal::default();
    let mut previous = None;
    for _ in 0..limit {
        press(harness, Key::Tab);
        let mut now = focused(harness);
        if now.is_some() && now == previous {
            if let Some(id) = now {
                walk.held.push(id);
            }
            press(harness, Key::Escape);
            press(harness, Key::Tab);
            now = focused(harness);
        }
        let Some(id) = now else {
            break;
        };
        if walk.reached.first() == Some(&id) {
            walk.wrapped = true;
            break;
        }
        if !walk.reached.contains(&id) {
            walk.reached.push(id);
        }
        previous = Some(id);
    }
    walk
}
