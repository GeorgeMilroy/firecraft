//! The states every view has (UX-160): loading, empty, partial and error, as pieces that each
//! screen uses the same way.
//!
//! A view that waits for the engine keeps a [`Load`] and draws it with [`show`]: a busy status
//! with skeleton rows while it loads, the error panel of ARC-050 when it failed, and its content
//! once it is there. A view with nothing to show draws [`empty`] (what belongs there and the
//! action that begins it) or, where the user fills it from elsewhere, [`nothing_yet`]. A view that
//! shows part of what it should says so above it with [`partial`].

use egui::Ui;
use firecraft_i18n::tr;
use firecraft_model::{Category, Error};

use crate::components::chip::Status;
use crate::components::feedback::{self, ErrorReport};
use crate::icons::Icon;
use crate::tokens;

/// What a view knows about content it asked the engine for.
#[derive(Clone, Debug)]
pub enum Load<T> {
    /// The engine is working on it.
    Loading,
    /// It is here.
    Ready(T),
    /// It could not be had; the report says why and what to do.
    Failed(ErrorReport),
}

impl<T> Load<T> {
    /// The content, once it is here.
    #[must_use]
    pub const fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            Self::Loading | Self::Failed(_) => None,
        }
    }

    /// Whether the engine is still working on it.
    #[must_use]
    pub const fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }
}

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

/// The error report of ARC-050 for an engine `error` met while doing `what`: its category in
/// words, what failed, the next step, and the code as the detail.
///
/// This is the one place that turns an engine error into what the interface shows: every error
/// panel is built here or by [`cancelled`]. The detail holds the error's code and nothing the
/// error came with, so no payload reaches the screen unredacted: an engine error carries static
/// text and numbers only.
#[must_use]
pub fn report(error: &Error, what: &str) -> ErrorReport {
    ErrorReport {
        category: category_name(error.category()),
        message: what.to_owned(),
        next_step: next_step(error.category()),
        detail: error.code().as_str().to_owned(),
        source: Some((error.category(), error.code())),
    }
}

/// The report of an engine `error` that a screen says in a sentence of its own, `sentence`,
/// where a short banner fits better than the error panel: the sentence is the message, and the
/// error's category and code are its source, as for [`report`].
#[must_use]
pub fn stated(error: &Error, sentence: String) -> ErrorReport {
    report(error, &sentence)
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

/// The report of something a screen refused by itself, with no engine error: nothing to count.
#[must_use]
pub fn said(sentence: String) -> ErrorReport {
    ErrorReport {
        category: String::new(),
        message: sentence,
        next_step: String::new(),
        detail: String::new(),
        source: None,
    }
}

/// The error report for a request that was cancelled before it finished.
#[must_use]
pub fn cancelled(what: &str) -> ErrorReport {
    ErrorReport {
        category: category_name(Category::Cancelled),
        message: what.to_owned(),
        next_step: next_step(Category::Cancelled),
        detail: tr!("The request was cancelled before it finished."),
        source: None,
    }
}

pub(crate) fn category_name(category: Category) -> String {
    match category {
        Category::Auth => tr!("Sign-in problem"),
        Category::Permission => tr!("Permission problem"),
        Category::NotFound => tr!("Not found"),
        Category::Conflict => tr!("Conflict"),
        Category::Quota => tr!("Limit reached"),
        Category::Network => tr!("Network problem"),
        Category::InvalidInput => tr!("Invalid input"),
        Category::Unsupported => tr!("Not supported here"),
        Category::Cancelled => tr!("Cancelled"),
        Category::Internal => tr!("Internal error"),
    }
}

fn next_step(category: Category) -> String {
    match category {
        Category::Network => tr!("Check the connection and try again."),
        Category::Cancelled => tr!("Open this view again to retry."),
        Category::Unsupported => tr!("This platform cannot do this; the reason is in the details."),
        Category::Auth
        | Category::Permission
        | Category::NotFound
        | Category::Conflict
        | Category::Quota
        | Category::InvalidInput
        | Category::Internal => {
            tr!("Restart FireCraft. If this happens again, report it with the details below.")
        }
    }
}

/// A file's name as the system or the browser gives it, made safe to show and to speak: every
/// control and format character (a right-to-left override among them) replaced by a visible
/// mark, as [`OutsideText`](firecraft_model::OutsideText) does, and cut at
/// [`FILE_NAME_CHARACTERS`](crate::tokens::FILE_NAME_CHARACTERS) with an ellipsis (SEC-128). Whoever named the file is outside
/// FireCraft.
pub(crate) fn file_name(raw: &str) -> String {
    let cleaned = firecraft_model::OutsideText::clean(raw);
    let shown = cleaned.shown();
    if shown
        .chars()
        .nth(crate::tokens::FILE_NAME_CHARACTERS)
        .is_none()
    {
        return shown.to_owned();
    }
    let mut cut: String = shown
        .chars()
        .take(crate::tokens::FILE_NAME_CHARACTERS)
        .collect();
    cut.push(firecraft_model::outside::ELLIPSIS);
    cut
}

#[cfg(test)]
mod tests {
    use firecraft_model::{Category, Error, error_code};

    use super::{cancelled, report};

    #[test]
    fn every_category_is_shown_with_its_name_a_message_and_a_next_step_and_only_the_code() {
        firecraft_testkit::covers!("ARC-050");
        let mut names = Vec::new();
        for category in Category::ALL {
            let error = Error::new(category, error_code!("demo.failed"));
            let shown = report(&error, "The list could not be read.");
            assert!(!shown.category.trim().is_empty(), "{category:?}");
            assert_eq!(shown.message, "The list could not be read.");
            assert!(!shown.next_step.trim().is_empty(), "{category:?}");
            // The detail is the code alone: nothing else the error came with.
            assert_eq!(shown.detail, "demo.failed", "{category:?}");
            assert_eq!(shown.source, Some((category, error.code())));
            names.push(shown.category);
        }
        // Each category has a name of its own, so that what is shown tells them apart.
        let mut distinct = names.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), names.len(), "{names:?}");
        let stopped = cancelled("The list could not be read.");
        assert!(!stopped.category.is_empty() && !stopped.next_step.is_empty());
        assert!(stopped.source.is_none());
    }
}
