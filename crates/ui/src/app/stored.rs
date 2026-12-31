//! Draws what the interface says about the local store's state (LOC-016, LOC-023, ARC-045), in
//! the words of [`firecraft_ui_core::app::stored`].
//!
//! Nothing here changes the store. **Try again** is the one way back from a state that a
//! retry can mend ([`super::screens::Screens::try_store_again`]); **Erase all data** is never
//! offered here: Settings → Data offers it as an action of its own.

use egui::Ui;
use firecraft_engine::StoreState;
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use super::view;
use crate::components::Button;
use crate::components::feedback;
use crate::tokens::space;

pub(crate) use firecraft_ui_core::app::stored::*;

/// What the user asked of a notice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub retry: bool,
    pub open_data: bool,
}

/// Draws the notice of `state` as a banner, with **Try again** where a retry can mend it and,
/// when `point_to_data`, a way to Settings → Data. Draws nothing for a state without a notice.
pub fn banner(
    ui: &mut Ui,
    state: &StoreState,
    platform: PlatformKind,
    point_to_data: bool,
) -> Asked {
    let Some(notice) = notice(state, platform) else {
        return Asked::default();
    };
    // A store that failed to open is an error shown: the diagnostics count it (ARC-050).
    if let StoreState::Failed { error } = state {
        view::note(ui.ctx(), error);
    }
    let retry_label = tr!("Try again");
    let retry = feedback::banner(
        ui,
        notice.status,
        &notice.message,
        notice.retry.then_some(retry_label.as_str()),
    );
    let mut asked = Asked {
        retry,
        open_data: false,
    };
    if point_to_data {
        ui.horizontal_wrapped(|ui| {
            asked.open_data = Button::quiet(tr!("Open Settings, Data")).show(ui).clicked();
        });
    }
    ui.add_space(space::S);
    asked
}
