//! The focus ring (UX-121; spec 006: "2 points in accent, offset 2 points, never clipped").
//!
//! egui marks a focused widget only by giving it its "active" look, the same as a pressed one,
//! and draws no ring. FireCraft draws the ring itself, once per frame, around whichever widget
//! has keyboard focus, so every widget gets it, egui's own and FireCraft's alike. It is painted
//! on the widget's layer after everything else and with no clip rectangle, so a scroll area or
//! a panel edge never cuts it off.
//!
//! egui also drops keyboard focus on Escape, wherever it is, and the next Tab then starts again
//! from the first control. The same plugin remembers the last focused control, so Tab and
//! Shift+Tab after Escape move on from where the user was. That is also how a code field, where
//! Tab indents, is left: Escape, then Tab. The shell puts the focus back after an Escape on a
//! control of its regions that is still drawn (UX-121), so that Escape never leaves the focus on
//! nothing there; it leaves a code field alone, since there Escape is the way out.

use egui::{Context, CornerRadius, Id, Key, Modifiers, Painter, Rect, Stroke, StrokeKind, Ui};

use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{GROUNDS, Ink};
use crate::tokens::{focus, radius};

/// The colors the focus ring draws (UX-064): the accent, around a control on whatever it sits.
pub const INKS: &[Ink] = &[RING];
const RING: Ink = Ink::graphic(Token::Accent, GROUNDS);

/// How many extra frames the ring asks for while it waits to give focus back to a control that
/// a modal still covers. The modal that closed is gone after one more frame; any modal that
/// stays open keeps the request waiting without a frame of its own, so an idle interface stays
/// idle (ARC-043, ARC-062), and the next input re-checks it.
const GIVE_BACK_RETRIES: u8 = focus::GIVE_BACK_RETRIES;

/// Registers the focus ring with `ctx`. Registering it again has no effect.
pub fn install(ctx: &Context) {
    ctx.add_plugin(FocusRing::default());
}

#[derive(Default)]
struct FocusRing {
    /// The control that last had keyboard focus.
    last: Option<Id>,
    /// The control focus waits to go back to, and the frames asked for so far while a modal
    /// covers it.
    waiting: Option<(Id, u8)>,
}

impl egui::Plugin for FocusRing {
    fn debug_name(&self) -> &'static str {
        ident!("firecraft-focus-ring").as_str()
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let focused = ctx.memory(|memory| memory.focused());
        if focused.is_some() {
            self.last = focused;
            return;
        }
        if let Some(target) = ctx.data(|data| data.get_temp::<Id>(give_back_id())) {
            // Wait until no modal layer above the target is left from the last frame: egui
            // drops focus requested for a control behind a modal.
            let layer = ctx.read_response(target).map(|response| response.layer_id);
            match layer {
                Some(layer) if ctx.memory(|memory| memory.allows_interaction(layer)) => {
                    ctx.memory_mut(|memory| memory.request_focus(target));
                    ctx.data_mut(|data| data.remove::<Id>(give_back_id()));
                    self.last = Some(target);
                    self.waiting = None;
                    return;
                }
                Some(_) => {
                    let retries = match self.waiting {
                        Some((waiting, retries)) if waiting == target => retries,
                        _ => 0,
                    };
                    if retries < GIVE_BACK_RETRIES {
                        ctx.request_repaint();
                    }
                    self.waiting = Some((target, retries.saturating_add(1)));
                }
                None => {
                    ctx.data_mut(|data| data.remove::<Id>(give_back_id()));
                    self.waiting = None;
                }
            }
        }
        let tabbed = ctx.input(|input| {
            input.key_pressed(Key::Tab)
                && (input.modifiers.is_none() || input.modifiers.matches_exact(Modifiers::SHIFT))
        });
        // Give the focus back to the last control for this pass only: egui then moves it on to
        // the next or previous control, as it would have without the Escape.
        if tabbed
            && let Some(last) = self.last
            && ctx.read_response(last).is_some()
        {
            ctx.memory_mut(|memory| memory.request_focus(last));
        }
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let Some(id) = ctx.memory(|memory| memory.focused()) else {
            return;
        };
        self.last = Some(id);
        let Some(response) = ctx.read_response(id) else {
            return;
        };
        let palette = Palette::of(ctx.global_style().visuals.dark_mode);
        paint(
            &ctx.layer_painter(response.layer_id),
            response.rect,
            palette,
        );
    }
}

fn give_back_id() -> Id {
    Id::unique(ident!("firecraft-give-focus-back"))
}

/// Gives keyboard focus back to `target`, the control that opened an overlay, as soon as that
/// overlay has gone (UX-121). Call it when an overlay closes.
pub fn give_back(ctx: &Context, target: Id) {
    ctx.data_mut(|data| data.insert_temp(give_back_id(), target));
    // One frame, to let the overlay go; the ring's plugin asks for at most a few more.
    ctx.request_repaint();
}

fn keeps_tab_id() -> Id {
    Id::unique(ident!("firecraft-keeps-tab"))
}

/// The controls marked by [`keep_tab`] in the pass `pass` and in the one before it. A mark
/// lasts no longer: an id drawn as a code field once and later as another control is that
/// other control then, and the marks of controls no longer drawn are dropped.
#[derive(Clone, Debug, Default)]
struct TabKeepers {
    pass: u64,
    now: Vec<Id>,
    before: Vec<Id>,
}

impl TabKeepers {
    /// The marks as they stand in the pass `pass`.
    fn at(mut self, pass: u64) -> Self {
        if self.pass != pass {
            self.before = if self.pass.saturating_add(1) == pass {
                core::mem::take(&mut self.now)
            } else {
                Vec::new()
            };
            self.now = Vec::new();
            self.pass = pass;
        }
        self
    }
}

/// Marks `id`, drawn in this pass, as a control that keeps Tab for itself: a code field, where
/// Tab indents. Escape is the way out of such a control (Escape, then Tab), so what gives the
/// focus back after an Escape leaves it alone. Call it in every pass that draws the control; the
/// mark holds for this pass and the next, since an Escape is read before the control is drawn
/// again.
pub fn keep_tab(ctx: &Context, id: Id) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        let keepers = data.get_temp_mut_or_default::<TabKeepers>(keeps_tab_id());
        *keepers = core::mem::take(keepers).at(pass);
        if !keepers.now.contains(&id) {
            keepers.now.push(id);
        }
    });
}

/// Whether `id` was marked by [`keep_tab`] in this pass or the one before it.
#[must_use]
pub fn keeps_tab(ctx: &Context, id: Id) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|data| data.get_temp::<TabKeepers>(keeps_tab_id()))
        .map(|keepers| keepers.at(pass))
        .is_some_and(|keepers| keepers.now.contains(&id) || keepers.before.contains(&id))
}

/// Paints the focus ring around `rect`, outside it by the ring's offset.
pub fn paint(painter: &Painter, rect: Rect, palette: &Palette) {
    let outset = focus::OFFSET + focus::WIDTH;
    let ring = rect.expand(outset);
    // The ring follows the control's corners at its distance from them.
    let corner = radius::CONTROL.saturating_add(outset.round() as u8);
    painter.rect_stroke(
        ring,
        CornerRadius::same(corner),
        Stroke::new(focus::WIDTH, RING.color(palette)),
        StrokeKind::Inside,
    );
}
