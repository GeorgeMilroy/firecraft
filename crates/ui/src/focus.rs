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
//! Tab indents, is left: Escape, then Tab.

use egui::{Context, CornerRadius, Id, Key, Modifiers, Painter, Rect, Stroke, StrokeKind, Ui};

use crate::key;
use crate::tokens::{color::Palette, focus, radius};

/// Registers the focus ring with `ctx`. Registering it again has no effect.
pub fn install(ctx: &Context) {
    ctx.add_plugin(FocusRing::default());
}

#[derive(Default)]
struct FocusRing {
    /// The control that last had keyboard focus.
    last: Option<Id>,
}

impl egui::Plugin for FocusRing {
    fn debug_name(&self) -> &'static str {
        key!("firecraft-focus-ring")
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
                    return;
                }
                Some(_) => ctx.request_repaint(),
                None => ctx.data_mut(|data| data.remove::<Id>(give_back_id())),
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
    Id::unique(key!("firecraft-give-focus-back"))
}

/// Gives keyboard focus back to `target`, the control that opened an overlay, as soon as that
/// overlay has gone (UX-121). Call it when an overlay closes.
pub fn give_back(ctx: &Context, target: Id) {
    ctx.data_mut(|data| data.insert_temp(give_back_id(), target));
    ctx.request_repaint();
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
        Stroke::new(focus::WIDTH, palette.accent),
        StrokeKind::Inside,
    );
}
