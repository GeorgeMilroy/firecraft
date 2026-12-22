//! Accessibility helpers shared by the components (UX-081, UX-120, UX-083).
//!
//! egui gives each widget an AccessKit node with a role, a name and a toggled state. These
//! helpers add what the spec needs beyond that: a description, an invalid or busy state, a
//! reason on a disabled control that can be reached by keyboard, and icons that assistive
//! technology does not read as stray characters.

use egui::accesskit::{self, NodeId, Role, Toggled};
use egui::{Color32, Response, Sense, Ui, WidgetInfo};
use firecraft_i18n::tr;

use crate::icons::{Icon, IconText as _};
use crate::ident;

/// Changes the accessibility node of `response`, if the tree is being built this frame.
pub fn node(response: &Response, change: impl FnOnce(&mut accesskit::Node)) {
    response.ctx.accesskit_node_builder(response.id, change);
}

/// `rect` as bounds in the accessibility tree.
#[must_use]
pub fn bounds(rect: egui::Rect) -> accesskit::Rect {
    accesskit::Rect {
        x0: rect.min.x.into(),
        y0: rect.min.y.into(),
        x1: rect.max.x.into(),
        y1: rect.max.y.into(),
    }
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

/// An icon that only decorates: drawn as a label, and hidden from assistive technology, which
/// would otherwise read its glyph, a private-use character, as an unknown symbol. Whatever the
/// icon means must be said in text beside it, or as the name of the control it sits in.
pub fn icon_label(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let response = ui.label(icon.text(size, color));
    node(&response, accesskit::Node::set_hidden);
    response
}

/// What a control's accessibility node said before a stand-in took its place.
struct Original {
    role: Role,
    label: Option<String>,
    labelled_by: Vec<NodeId>,
    toggled: Option<Toggled>,
    description: Option<String>,
}

/// Hides `control`'s own node and returns what it said.
fn take_over(control: &Response) -> Original {
    control
        .ctx
        .accesskit_node_builder(control.id, |node| {
            let original = Original {
                role: node.role(),
                label: node.label().map(str::to_owned),
                labelled_by: node.labelled_by().to_vec(),
                toggled: node.toggled(),
                description: node.description().map(str::to_owned),
            };
            node.set_hidden();
            original
        })
        .unwrap_or(Original {
            role: Role::Unknown,
            label: None,
            labelled_by: Vec::new(),
            toggled: None,
            description: None,
        })
}

/// Puts a focusable stand-in over a control that egui will not let take focus, and moves the
/// control's accessibility node onto it: role, name (its own label or what labels it), toggled
/// state and description. The control's node is hidden, so assistive technology meets the
/// control once. The stand-in senses focus but not clicks, so activating it does nothing.
fn stand_in(
    ui: &mut Ui,
    control: &Response,
    describe: impl FnOnce(Option<String>) -> Option<String>,
    busy: bool,
) -> Response {
    let original = take_over(control);
    let stand_in = ui.interact(
        control.rect,
        control.id.with(ident!("stand-in")),
        Sense::focusable_noninteractive(),
    );
    let label = original.label.clone();
    stand_in.widget_info(|| {
        let mut info = WidgetInfo::new(original.role);
        info.enabled = false;
        info.label.clone_from(&label);
        info
    });
    let description = describe(original.description);
    node(&stand_in, |node| {
        node.set_disabled();
        for id in &original.labelled_by {
            node.push_labelled_by(*id);
        }
        if let Some(toggled) = original.toggled {
            node.set_toggled(toggled);
        }
        if let Some(description) = &description {
            node.set_description(description.as_str());
        }
        if busy {
            node.set_busy();
        }
    });
    stand_in
}

/// Makes a disabled control explain itself (UX-083).
///
/// egui does not let a disabled widget take focus, so the reason could otherwise be read only
/// with a pointer. This puts a focusable stand-in over the control that is announced by the
/// control's own name, is marked disabled, and carries the reason as its description, followed
/// by the control's hint if it had one. It shows the reason as a tooltip on hover and on focus.
pub fn explain_disabled(ui: &mut Ui, control: &Response, reason: &str) -> Response {
    let stand_in = stand_in(
        ui,
        control,
        |hint| {
            Some(match hint {
                Some(hint) if !hint.is_empty() => tr!(
                    context: "accessible description of a disabled control: why, then its hint",
                    "{reason}. {hint}",
                    reason = reason,
                    hint = hint
                ),
                _ => reason.to_owned(),
            })
        },
        false,
    );
    tooltip_on_focus(&stand_in, reason);
    stand_in.on_hover_text(reason.to_owned())
}

/// Keeps a busy control in the keyboard order (PRD-010, UX-121): egui does not let it take
/// focus while it refuses clicks, so a stand-in takes the focus, with the control's name and
/// the busy state, and says nothing when activated.
pub fn explain_busy(ui: &mut Ui, control: &Response) -> Response {
    stand_in(ui, control, |description| description, true)
}
