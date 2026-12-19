//! Forced interaction states for the gallery (UX-082).
//!
//! The gallery shows each component hovered and pressed without a pointer, so that a snapshot
//! can hold every state at once. egui decides those states from real input, so the gallery
//! instead draws the control with the hovered or pressed look copied into its resting look.
//! Components that restyle themselves call [`settle`] after doing so, so the forced look wins.
//! Outside the gallery no state is forced and [`settle`] changes nothing.

use egui::{Id, Ui};

use crate::key;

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
}

fn id() -> Id {
    Id::unique(key!("firecraft-forced-state"))
}

/// Draws `add` with `forced` applied to every control inside it.
pub fn with<R>(ui: &mut Ui, forced: Forced, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.ctx().data_mut(|data| data.insert_temp(id(), forced));
    let inner = ui
        .scope(|ui| {
            settle(ui);
            add(ui)
        })
        .inner;
    ui.ctx().data_mut(|data| data.remove::<Forced>(id()));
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
        Forced::Pressed => {
            widgets.inactive = widgets.active;
            widgets.hovered = widgets.active;
        }
    }
}
