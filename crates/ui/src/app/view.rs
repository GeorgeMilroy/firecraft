//! The states every view has (UX-160): loading, empty, partial and error, as pieces that each
//! screen uses the same way.
//!
//! A view that waits for the engine keeps a [`Load`] and draws it with [`show`]: a busy status
//! with skeleton rows while it loads, the error panel of ARC-050 when it failed, and its content
//! once it is there. A view with nothing to show draws [`empty`] (what belongs there and the
//! action that begins it) or, where the user fills it from elsewhere, [`nothing_yet`]. A view that
//! shows part of what it should says so above it with [`partial`].

use egui::Ui;
use firecraft_model::Error;

use crate::components::chip::Status;
use crate::components::feedback;
use crate::icons::Icon;
use crate::tokens;

pub use firecraft_ui_core::app::view::*;

/// Draws `load`: a busy status named `label` while loading, the error panel when it failed, and
/// `ready` with the content once it is here. Returns what `ready` returned.
pub fn show<T, R>(
    ui: &mut Ui,
    label: &str,
    load: &Load<T>,
    ready: impl FnOnce(&mut Ui, &T) -> R,
) -> Option<R> {
    match load {
        Load::Loading => {
            loading(ui, label);
            None
        }
        Load::Failed(report) => {
            let _ = feedback::error_panel(ui, report);
            None
        }
        Load::Ready(value) => Some(ready(ui, value)),
    }
}

/// The loading state: a named busy status and still skeleton rows, which cost no frames.
pub fn loading(ui: &mut Ui, label: &str) {
    ui.horizontal(|ui| {
        let _ = feedback::spinner(ui, label);
    });
    let _ = feedback::skeleton_rows(ui, tokens::SKELETON_ROWS);
}

/// The empty state: what belongs here and the action that begins it. Returns whether the action
/// was clicked.
pub fn empty(ui: &mut Ui, icon: Icon, title: &str, explanation: &str, action: &str) -> bool {
    feedback::empty_state(ui, icon, title, explanation, action)
}

/// The empty state of a place the user fills from elsewhere, with no action of its own.
pub fn nothing_yet(ui: &mut Ui, icon: Icon, title: &str, explanation: &str) {
    feedback::empty_note(ui, icon, title, explanation);
}

/// The partial state: a banner above what is shown that says what is missing. Returns whether
/// its action, if any, was clicked.
pub fn partial(ui: &mut Ui, message: &str, action: Option<&str>) -> bool {
    feedback::banner(ui, Status::Warning, message, action)
}

/// Draws `report` as a short banner of `status` with its message alone, and notes its source
/// for the diagnostics, as the error panel does (ARC-050, ARC-082).
pub fn banner(ui: &mut Ui, status: Status, report: &ErrorReport) {
    if let Some(source) = report.source {
        feedback::note_shown(ui.ctx(), source);
    }
    let _ = feedback::banner(ui, status, &report.message, None);
}

/// Notes that the engine `error` is shown on this screen, in words the screen gives elsewhere,
/// for the diagnostics (ARC-050, ARC-082): for a state that a screen states each frame, such as
/// the store's, rather than a report it keeps.
pub fn note(ctx: &egui::Context, error: &Error) {
    feedback::note_shown(ctx, (error.category(), error.code()));
}
