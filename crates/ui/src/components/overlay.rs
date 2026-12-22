//! Overlays (spec 006: "Dialog and sheet", "Confirmation", "Peek overlay").
//!
//! A dialog is an egui modal: nothing behind it reacts while it is open, Escape or a click on
//! the backdrop closes it, and focus goes back to what opened it (UX-121). Below the Medium
//! class it becomes a full-screen sheet (UX-045). Its actions sit below its scrolling body, so
//! the primary and cancel actions stay visible however long the body is. It fades in over the
//! panel duration of spec 006 (200 ms, easing out), and appears at once when motion is reduced.
//!
//! A confirmation is a dialog for a risky action: it names the action, the target and its
//! environment, its confirm button names the action, and the safe choice has the initial focus
//! (UX-162), each time it opens.
//!
//! The peek overlay shows an item read-only above the current view without blocking it; Escape
//! closes it.
//!
//! Each overlay's state is one [`Overlay`] value that the screen keeps: whether it is open, and
//! what opened it. Opening it from a control remembers that control, and every way it closes
//! gives the focus back to it, so a screen cannot lose the focus by forgetting a step.

use egui::accesskit::Role;
use egui::{
    Align2, Area, Context, CornerRadius, Frame, Id, Key, Margin, Modal, Modifiers, Order, Response,
    RichText, ScrollArea, Stroke, Ui, Vec2, emath::easing,
};

use crate::appearance::{Look, LookOf as _};
use crate::components::chip::{Environment, environment_tag};
use crate::components::{Button, IconButton};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{Ink, PANELS};
use crate::tokens::{self, breakpoint, motion, radius, shape, space, stroke};
use firecraft_i18n::tr;

/// The colors overlays draw (UX-064).
pub const INKS: &[Ink] = &[TITLE, BODY, SECONDARY, PEEK_ICON];
const TITLE: Ink = Ink::text(Token::Text, &[Token::Raised]);
const BODY: Ink = Ink::text(Token::Text, &[Token::Raised]);
const SECONDARY: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);
/// The eye before a peek's title: it says "read-only" with the word beside it.
const PEEK_ICON: Ink = Ink::graphic(Token::TextSecondary, PANELS);

/// The state of one overlay, kept by the screen that shows it: whether it is open, and the
/// control that opened it, which gets the focus back when it closes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overlay {
    open: bool,
    opener: Option<Id>,
    /// Whether the overlay still has to give its initial focus: set on opening, cleared once
    /// given, so a confirmation focuses its safe choice each time it opens.
    focus_pending: bool,
}

impl Overlay {
    /// Opens the overlay from the control whose response is `opener`.
    pub fn open(&mut self, opener: &Response) {
        self.open = true;
        self.opener = Some(opener.id);
        self.focus_pending = true;
    }

    /// Opens the overlay for a flow whose opener is known by its ID, or not at all: the focus
    /// goes back to `opener` when it closes, and stays where it is without one.
    pub fn open_for(&mut self, opener: Option<Id>) {
        self.open = true;
        self.opener = opener;
        self.focus_pending = true;
    }

    /// Closes the overlay and gives the focus back to what opened it. Closing one that is not
    /// open does nothing.
    pub fn close(&mut self, ctx: &Context) {
        if !self.open {
            return;
        }
        self.open = false;
        self.focus_pending = false;
        if let Some(opener) = self.opener.take() {
            crate::focus::give_back(ctx, opener);
        }
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the overlay has yet to give its initial focus; returns `true` once per opening.
    fn take_initial_focus(&mut self) -> bool {
        core::mem::replace(&mut self.focus_pending, false)
    }
}

/// How far a dialog has faded in: from 0 when it opens to 1 after [`motion::PANEL`], easing
/// out, or 1 at once when motion is reduced. Called every frame, open or not, so that egui
/// sees the change from closed to open.
fn appearance(ctx: &Context, id: Id, open: bool) -> f32 {
    let time = if Look::of(ctx).animates() {
        motion::PANEL.as_secs_f32()
    } else {
        0.0
    };
    ctx.animate_bool_with_time_and_easing(id.with(ident!("fade")), open, time, easing::cubic_out)
}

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
            ui.label(Type::Title.wrapped(title).color(TITLE.color(&palette)));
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

/// Shows a modal dialog while `overlay` is open. `body` draws the body; `actions` draws the
/// actions row and returns what they decided, which this returns while the dialog is open.
/// Escape and the backdrop close it, giving the focus back to its opener. `id` names the
/// dialog's layer: unique within the app, as any egui area's.
pub fn dialog<R>(
    ctx: &Context,
    id: Id,
    title: &str,
    overlay: &mut Overlay,
    body: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    // The first focus goes to the first control, as egui gives it on Tab.
    decision(ctx, id, title, overlay, body, |ui, _| actions(ui))
}

/// Shows a modal dialog as [`dialog`] does, for a decision whose safe choice takes the focus:
/// `actions` is told, with `true`, on the first frame of each opening, so that it can give
/// that choice the focus (UX-162).
pub fn decision<R>(
    ctx: &Context,
    id: Id,
    title: &str,
    overlay: &mut Overlay,
    body: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui, bool) -> R,
) -> Option<R> {
    let shown = appearance(ctx, id, overlay.is_open());
    if !overlay.is_open() {
        return None;
    }
    // Opened by a pointer, the focus is given once the button is released: egui takes the
    // focus from every widget when the pointer goes down or up away from it.
    let pointer_busy = ctx.input(|input| input.pointer.any_down() || input.pointer.any_released());
    let first = !pointer_busy && overlay.take_initial_focus();
    let palette = *Palette::of(ctx.global_style().visuals.dark_mode);
    let viewport = ctx.content_rect();
    let sheet = viewport.width() < breakpoint::MEDIUM;
    let width = if sheet {
        viewport.width() * shape::SHEET_WIDTH
    } else {
        shape::DIALOG_MAX_WIDTH.min(viewport.width() - space::XXL)
    }
    .max(0.0);
    let max_height = if sheet {
        viewport.height()
    } else {
        viewport.height() - space::XXL
    }
    .max(0.0);
    let area = Modal::default_area(id)
        .role(Role::Dialog)
        .accessible_name(title)
        .fade_in(false);
    let response = Modal::new(id)
        .area(area)
        .backdrop_color(palette.backdrop.gamma_multiply(shown))
        .frame(Frame::new())
        .show(ctx, |ui| {
            ui.multiply_opacity(shown);
            ui.set_width(width);
            ui.set_max_height(max_height);
            if sheet {
                ui.set_min_height(max_height);
            }
            dialog_frame(ui, title, body, |ui| actions(ui, first))
        });
    if response.should_close() {
        overlay.close(ctx);
    }
    Some(response.inner)
}

/// What a confirmation says.
#[derive(Clone, Debug)]
pub struct Confirmation {
    /// The question, naming the action ("Delete 12 documents?").
    pub title: String,
    /// What will happen, and that it cannot be undone if so.
    pub message: String,
    /// Each change the action makes, one line each, for an action that is asked about because
    /// of them (SEC-131).
    pub changes: Vec<String>,
    /// What else there is to know about those changes, under them.
    pub note: Option<String>,
    /// The connection the action affects, when there is one.
    pub target: Option<String>,
    pub environment: Option<Environment>,
    /// The confirm button's text, which names the action ("Delete 12 documents"), never "OK".
    pub confirm: String,
    /// The confirm button's icon.
    pub icon: Option<Icon>,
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
    changes(
        ui,
        &confirmation.message,
        &confirmation.changes,
        confirmation.note.as_deref(),
    );
    let Some(target) = &confirmation.target else {
        return;
    };
    ui.add_space(space::S);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(tr!("Connection")).color(SECONDARY.color(palette)));
        ui.label(
            RichText::new(target.as_str())
                .text_style(Type::Mono.style())
                .color(BODY.color(palette)),
        );
        if let Some(environment) = confirmation.environment {
            environment_tag(ui, environment);
        }
    });
}

/// What an action does in a confirmation: a `message`, the `changes` it makes, one line each,
/// and a `note` under them.
pub fn changes(ui: &mut Ui, message: &str, changes: &[String], note: Option<&str>) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Body.wrapped(message).color(BODY.color(&palette)));
    if !changes.is_empty() {
        ui.add_space(space::S);
    }
    for change in changes {
        ui.label(
            Type::Body
                .wrapped(change.as_str())
                .family(fonts::bold())
                .color(BODY.color(&palette)),
        );
    }
    if let Some(note) = note {
        ui.add_space(space::S);
        ui.label(Type::Body.wrapped(note).color(BODY.color(&palette)));
    }
}

fn confirmation_actions(ui: &mut Ui, confirmation: &Confirmation, focus_safe: bool) -> Answer {
    let cancel = Button::new(tr!("Cancel")).show(ui);
    if focus_safe {
        cancel.request_focus();
    }
    let mut confirm = Button::danger(confirmation.confirm.as_str());
    if let Some(icon) = confirmation.icon {
        confirm = confirm.icon(icon);
    }
    let confirm = confirm.show(ui);
    if confirm.clicked() {
        Answer::Confirmed
    } else if cancel.clicked() {
        Answer::Cancelled
    } else {
        Answer::Waiting
    }
}

/// Shows a confirmation while `overlay` is open. Escape and the backdrop cancel. Each time it
/// opens, the safe choice takes the focus. An answer closes it and gives the focus back.
pub fn confirmation(
    ctx: &Context,
    id: Id,
    confirmation: &Confirmation,
    overlay: &mut Overlay,
) -> Answer {
    let answer = decision(
        ctx,
        id,
        &confirmation.title,
        overlay,
        |ui| {
            let palette = *Palette::of(ui.visuals().dark_mode);
            confirmation_body(ui, confirmation, &palette);
        },
        |ui, first| confirmation_actions(ui, confirmation, first),
    );
    match answer {
        None => Answer::Waiting,
        // Closed by Escape or the backdrop.
        Some(Answer::Waiting) if !overlay.is_open() => Answer::Cancelled,
        Some(Answer::Waiting) => Answer::Waiting,
        Some(answer) => {
            overlay.close(ctx);
            answer
        }
    }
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
                    crate::a11y::icon_label(
                        ui,
                        Icon::Eye,
                        tokens::icon::S,
                        PEEK_ICON.color(&palette),
                    );
                    ui.label(
                        RichText::new(title)
                            .text_style(Type::Heading.style())
                            .color(TITLE.color(&palette)),
                    );
                    ui.label(
                        RichText::new(tr!("Read-only"))
                            .text_style(Type::Caption.style())
                            .color(SECONDARY.color(&palette)),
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

/// Shows a peek overlay above the current view while `overlay` is open. Escape closes it, as
/// do its close and "Open in tab" buttons, and the focus goes back to its opener.
pub fn peek(
    ctx: &Context,
    id: Id,
    title: &str,
    overlay: &mut Overlay,
    contents: impl FnOnce(&mut Ui),
) -> PeekEvents {
    if !overlay.is_open() {
        return PeekEvents::default();
    }
    let _ = overlay.take_initial_focus();
    let viewport = ctx.content_rect();
    let width = shape::PEEK_MAX_WIDTH
        .min(viewport.width() - space::L)
        .max(0.0);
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
        overlay.close(ctx);
    }
    events
}
