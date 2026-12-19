//! Forced interaction states for the gallery (UX-082).
//!
//! The gallery shows each component hovered, pressed and focused without a pointer or a
//! keyboard, so that a snapshot can hold every state at once. egui decides those states from
//! real input, so the gallery instead draws the control with the look egui gives that state
//! copied into its resting look. Components that restyle themselves call [`settle`] after doing
//! so, so the forced look wins. Outside the gallery no state is forced and [`settle`] changes
//! nothing; the cost is one lookup in the context's memory per control, which is accepted so
//! that the gallery draws the components' real code rather than copies of it.
//!
//! A focused control is drawn by the same two pieces of code as real focus: egui's focused look
//! (its "active" visuals, which egui also uses for a focused widget) and
//! [`crate::focus::paint`], the ring the focus plugin paints around whatever has focus.

use egui::{Id, Ui};

use crate::ident;

/// A state the gallery forces on the controls drawn inside [`with`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Forced {
    /// Real input decides, as everywhere outside the gallery.
    #[default]
    Natural,
    /// Drawn as if the pointer were over it.
    Hover,
    /// Drawn as if it were being pressed.
    Pressed,
    /// Drawn as if it had keyboard focus; the gallery adds the ring.
    Focused,
}

fn id() -> Id {
    Id::unique(ident!("firecraft-forced-state"))
}

/// Draws `add` with `forced` applied to every control inside it. Calls nest: the state
/// forced outside is back in force afterwards.
pub fn with<R>(ui: &mut Ui, forced: Forced, add: impl FnOnce(&mut Ui) -> R) -> R {
    let outside = ui.ctx().data(|data| data.get_temp::<Forced>(id()));
    ui.ctx().data_mut(|data| data.insert_temp(id(), forced));
    let inner = ui
        .scope(|ui| {
            settle(ui);
            add(ui)
        })
        .inner;
    ui.ctx().data_mut(|data| {
        if let Some(outside) = outside {
            data.insert_temp(id(), outside);
        } else {
            data.remove::<Forced>(id());
        }
    });
    inner
}

/// The state forced on the controls being drawn, if any.
#[must_use]
pub fn forced(ui: &Ui) -> Forced {
    ui.ctx()
        .data(|data| data.get_temp::<Forced>(id()))
        .unwrap_or_default()
}

/// Copies the forced look into the resting look of `ui`'s widgets.
pub fn settle(ui: &mut Ui) {
    let forced = forced(ui);
    let widgets = &mut ui.visuals_mut().widgets;
    match forced {
        Forced::Natural => {}
        Forced::Hover => widgets.inactive = widgets.hovered,
        Forced::Pressed | Forced::Focused => {
            widgets.inactive = widgets.active;
            widgets.hovered = widgets.active;
        }
    }
}
