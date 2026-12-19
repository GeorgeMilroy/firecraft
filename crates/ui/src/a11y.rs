//! Accessibility helpers shared by the components (UX-081, UX-120, UX-083).
//!
//! egui gives each widget an AccessKit node with a role, a name and a toggled state. These
//! helpers add what the spec needs beyond that: a description, an invalid or busy state, and a
//! reason on a disabled control that can be reached by keyboard.

use egui::accesskit::{self, Role};
use egui::{Response, Sense, Ui, WidgetInfo};

/// Changes the accessibility node of `response`, if the tree is being built this frame.
pub fn node(response: &Response, change: impl FnOnce(&mut accesskit::Node)) {
    response.ctx.accesskit_node_builder(response.id, change);
}

/// Sets the accessible description of a widget: its hint, its validation message, or why it is
/// disabled.
pub fn describe(response: &Response, description: &str) {
    node(response, |node| node.set_description(description));
}

/// Whether a component is waiting for something to finish (UX-080 "busy").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Busy {
    #[default]
    No,
    Yes,
}

/// Shows `text` beside a widget while it has keyboard focus, as a hover tooltip shows it to the
/// pointer (spec 006: a tooltip "appears on hover and on focus").
pub fn tooltip_on_focus(response: &Response, text: &str) {
    if response.has_focus() {
        response.show_tooltip_text(text.to_owned());
    }
}

/// Gives a tooltip to an enabled widget: on hover, on focus, and as its description.
pub fn tooltip(response: Response, text: &str) -> Response {
    tooltip_on_focus(&response, text);
    response.on_hover_text(text.to_owned())
}

/// Makes a disabled control explain itself (UX-083).
///
/// egui does not let a disabled widget take focus, so the reason could otherwise be read only
/// with a pointer. This puts a focusable stand-in over the control: it takes the control's role,
/// name and toggled state, is marked disabled, carries the reason as its description, and shows
/// the reason as a tooltip on hover and on focus. The control's own node is hidden from the
/// accessibility tree, so assistive technology meets the control once. The stand-in senses
/// focus but not clicks, so nothing happens when it is activated.
pub fn explain_disabled(ui: &mut Ui, control: &Response, reason: &str) -> Response {
    let original = control
        .ctx
        .accesskit_node_builder(control.id, |node| {
            let copy = (node.role(), node.label().map(str::to_owned), node.toggled());
            node.set_hidden();
            copy
        })
        .unwrap_or((Role::Unknown, None, None));
    let (role, label, toggled) = original;
    let stand_in = ui.interact(
        control.rect,
        control.id.with(crate::key!("disabled-reason")),
        Sense::focusable_noninteractive(),
    );
    stand_in.widget_info(|| {
        let mut info = WidgetInfo::new(role);
        info.enabled = false;
        info.label.clone_from(&label);
        info
    });
    node(&stand_in, |node| {
        node.set_disabled();
        if let Some(toggled) = toggled {
            node.set_toggled(toggled);
        }
        node.set_description(reason);
    });
    tooltip_on_focus(&stand_in, reason);
    stand_in.on_hover_text(reason.to_owned())
}
