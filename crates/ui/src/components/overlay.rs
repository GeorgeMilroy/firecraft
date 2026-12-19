//! Overlays (spec 006: "Dialog and sheet", "Confirmation", "Peek overlay").
//!
//! A dialog is an egui modal: nothing behind it reacts while it is open, Escape or a click on
//! the backdrop closes it, and focus goes back to what opened it (UX-121). Below the Medium
//! class it becomes a full-screen sheet (UX-045). Its actions sit below its scrolling body, so
//! the primary and cancel actions stay visible however long the body is.
//!
//! A confirmation is a dialog for a risky action: it names the action, the target and its
//! environment, its confirm button names the action, and the safe choice has the initial focus
//! (UX-162).
//!
//! The peek overlay shows an item read-only above the current view without blocking it; Escape
//! closes it.

use egui::accesskit::Role;
use egui::{
    Align2, Area, Context, CornerRadius, Frame, Id, Key, Margin, Modal, Modifiers, Order, Response,
    RichText, ScrollArea, Stroke, Ui, Vec2,
};

use crate::appearance::Look;
use crate::components::chip::{Environment, environment_tag};
use crate::components::{Button, IconButton};
use crate::fonts::Type;
use crate::icons::Icon;
use crate::key;
use crate::tokens::{self, breakpoint, color::Palette, radius, shape, space, stroke};
use firecraft_i18n::tr;

/// The chrome of a dialog: a raised frame with a title, a body that scrolls, and an actions row
/// that does not. The gallery draws it in place; [`dialog`] draws it in a modal.
pub fn dialog_frame<R>(
    ui: &mut Ui,
    title: &str,
    body: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui) -> R,
) -> R {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let look = Look::of(ui.ctx());
    Frame::new()
        .fill(palette.raised)
        .stroke(Stroke::new(stroke::HAIRLINE, palette.border))
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::same(crate::tokens::margin(space::XL)))
        .show(ui, |ui| {
            ui.label(
                RichText::new(title)
                    .text_style(Type::Title.style())
                    .color(palette.text),
            );
            ui.add_space(space::S);
            // The body gets what is left after the title and one row of actions.
            let reserve = look.control_height() + space::XL;
            ScrollArea::vertical()
                .id_salt(ui.next_auto_id())
                .max_height((ui.available_height() - reserve).max(look.control_height()))
                .auto_shrink([false, true])
                .show(ui, body);
            ui.add_space(space::M);
            ui.horizontal_wrapped(|ui| actions(ui)).inner
        })
        .inner
}

/// Shows a modal dialog while `open` is true. `opener` gets the focus back when it closes.
/// `contents` draws the body and returns what the actions decided, if anything; `actions` draws
/// the actions row.
pub fn dialog<R>(
    ctx: &Context,
    id: Id,
    title: &str,
    open: &mut bool,
    opener: Option<Id>,
    body: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    if !*open {
        return None;
    }
    let palette = *Palette::of(ctx.global_style().visuals.dark_mode);
    let viewport = ctx.content_rect();
    let sheet = viewport.width() < breakpoint::MEDIUM;
    let width = if sheet {
        viewport.width() * shape::SHEET_WIDTH
    } else {
        shape::DIALOG_MAX_WIDTH.min(viewport.width() - space::XXL)
    };
    let max_height = if sheet {
        viewport.height()
    } else {
        viewport.height() - space::XXL
    };
    let area = Modal::default_area(id)
        .role(Role::Dialog)
        .accessible_name(title);
    let response = Modal::new(id)
        .area(area)
        .backdrop_color(palette.backdrop)
        .frame(Frame::new())
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.set_max_height(max_height);
            if sheet {
                ui.set_min_height(max_height);
            }
            dialog_frame(ui, title, body, actions)
        });
    if response.should_close() {
        close(ctx, open, opener);
    }
    Some(response.inner)
}

/// Closes an overlay and gives the focus back to what opened it.
pub fn close(ctx: &Context, open: &mut bool, opener: Option<Id>) {
    *open = false;
    if let Some(opener) = opener {
        crate::focus::give_back(ctx, opener);
    }
}

/// What a confirmation says.
#[derive(Clone, Debug)]
pub struct Confirmation {
    /// The question, naming the action ("Delete 12 documents?").
    pub title: String,
    /// What will happen, and that it cannot be undone if so.
    pub message: String,
    /// The connection the action affects.
    pub target: String,
    pub environment: Option<Environment>,
    /// The confirm button's text, which names the action ("Delete 12 documents"), never "OK".
    pub confirm: String,
}

/// The user's answer to a confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Waiting,
    Confirmed,
    Cancelled,
}

/// The body and actions of a confirmation, drawn in place. `focus_safe` gives the cancel
/// button the focus.
pub fn confirmation_frame(ui: &mut Ui, confirmation: &Confirmation, focus_safe: bool) -> Answer {
    let palette = *Palette::of(ui.visuals().dark_mode);
    dialog_frame(
        ui,
        &confirmation.title,
        |ui| confirmation_body(ui, confirmation, &palette),
        |ui| confirmation_actions(ui, confirmation, focus_safe),
    )
}

fn confirmation_body(ui: &mut Ui, confirmation: &Confirmation, palette: &Palette) {
    ui.label(RichText::new(confirmation.message.as_str()).color(palette.text));
    ui.add_space(space::S);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(tr!("Connection")).color(palette.text_secondary));
        ui.label(
            RichText::new(confirmation.target.as_str())
                .text_style(Type::Mono.style())
                .color(palette.text),
        );
        if let Some(environment) = confirmation.environment {
            environment_tag(ui, environment);
        }
    });
}

fn confirmation_actions(ui: &mut Ui, confirmation: &Confirmation, focus_safe: bool) -> Answer {
    let cancel = Button::new(tr!("Cancel")).show(ui);
    if focus_safe {
        cancel.request_focus();
    }
    let confirm = Button::danger(confirmation.confirm.as_str())
        .icon(Icon::Trash)
        .show(ui);
    if confirm.clicked() {
        Answer::Confirmed
    } else if cancel.clicked() {
        Answer::Cancelled
    } else {
        Answer::Waiting
    }
}

/// Shows a confirmation while `open` is true. Escape and the backdrop cancel.
pub fn confirmation(
    ctx: &Context,
    id: Id,
    confirmation: &Confirmation,
    open: &mut bool,
    opener: Option<Id>,
) -> Answer {
    if !*open {
        return Answer::Waiting;
    }
    // The safe choice takes the focus once, when the confirmation opens.
    let focused_id = id.with(key!("initial-focus"));
    let first = !ctx.data(|data| data.get_temp::<bool>(focused_id).unwrap_or(false));
    if first {
        ctx.data_mut(|data| data.insert_temp(focused_id, true));
    }
    let palette = *Palette::of(ctx.global_style().visuals.dark_mode);
    let answer = dialog(
        ctx,
        id,
        &confirmation.title,
        open,
        opener,
        |ui| confirmation_body(ui, confirmation, &palette),
        |ui| confirmation_actions(ui, confirmation, first),
    );
    let answer = match answer {
        Some(answer) => answer,
        // Closed by Escape or the backdrop.
        None => Answer::Cancelled,
    };
    let answer = if !*open && answer == Answer::Waiting {
        Answer::Cancelled
    } else {
        answer
    };
    if answer != Answer::Waiting {
        close(ctx, open, opener);
        ctx.data_mut(|data| data.remove::<bool>(focused_id));
    }
    answer
}

/// What the user did with a peek overlay this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PeekEvents {
    pub open_in_tab: bool,
    pub closed: bool,
}

/// The chrome of a peek overlay, drawn in place: a title, its actions, and the item read-only.
pub fn peek_frame(ui: &mut Ui, title: &str, contents: impl FnOnce(&mut Ui)) -> PeekEvents {
    let palette = *Palette::of(ui.visuals().dark_mode);
    Frame::new()
        .fill(palette.raised)
        .stroke(Stroke::new(stroke::HAIRLINE, palette.border))
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::same(crate::tokens::margin(space::L)))
        .show(ui, |ui| {
            let events = ui
                .horizontal_wrapped(|ui| {
                    ui.label(Icon::Eye.text(tokens::icon::S, palette.text_secondary));
                    ui.label(
                        RichText::new(title)
                            .text_style(Type::Heading.style())
                            .color(palette.text),
                    );
                    ui.label(
                        RichText::new(tr!("Read-only"))
                            .text_style(Type::Caption.style())
                            .color(palette.text_secondary),
                    );
                    let open_in_tab = Button::quiet(tr!("Open in tab"))
                        .icon(Icon::ExternalLink)
                        .show(ui)
                        .clicked();
                    let closed = IconButton::new(Icon::X, tr!("Close peek"))
                        .show(ui)
                        .clicked();
                    PeekEvents {
                        open_in_tab,
                        closed,
                    }
                })
                .inner;
            ui.separator();
            contents(ui);
            events
        })
        .inner
}

/// Shows a peek overlay above the current view while `open` is true. Escape closes it.
pub fn peek(
    ctx: &Context,
    id: Id,
    title: &str,
    open: &mut bool,
    opener: Option<Id>,
    contents: impl FnOnce(&mut Ui),
) -> PeekEvents {
    if !*open {
        return PeekEvents::default();
    }
    let viewport = ctx.content_rect();
    let width = shape::PEEK_MAX_WIDTH.min(viewport.width() - space::L);
    let inner = Area::new(id)
        .order(Order::Foreground)
        .role(Role::Dialog)
        .accessible_name(title)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, space::XXXL))
        .show(ctx, |ui| {
            ui.set_width(width);
            peek_frame(ui, title, contents)
        });
    let escape = ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
    let mut events = inner.inner;
    if escape || events.closed || events.open_in_tab {
        events.closed = events.closed || escape;
        close(ctx, open, opener);
    }
    events
}

/// Shows `opener`'s overlay state: a helper for a button that opens an overlay, returning the
/// button's id to give the focus back to.
#[must_use]
pub fn opener(response: &Response) -> Option<Id> {
    Some(response.id)
}
