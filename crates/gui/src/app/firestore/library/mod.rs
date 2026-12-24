//! The queries that are kept on this device (FS-055 to FS-057): the runs of a place, listed in
//! its tab; the saved queries, in the navigator; and the dialogs that name one, ask before one is
//! deleted and ask for the values that a query leaves open. Opening one sends nothing.

mod choosing;
mod dialogs;
mod runs;
mod side;

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::library::LibraryDeed;
use gpui::prelude::*;
use gpui::{Context, Entity, Window};

pub(in crate::app) use self::dialogs::{Fields, Kind};
use super::super::AppView;
use super::super::rows::Rows;
use super::tab::read;
use crate::components::tag::Tone;
use crate::components::toast::{Toast, Toasts};

/// What the view keeps itself for the runs and the saved queries.
pub(in crate::app) struct Held {
    /// What was done or did not work away from the focus (UX-127).
    pub(in crate::app) toasts: Entity<Toasts>,
    /// The runs as they are drawn.
    rows: Rows,
    /// A query is being opened, and the focus goes to it.
    opens: bool,
    /// A query was sent to several targets, and the focus goes to its result.
    pub(in crate::app) to_result: bool,
}

impl Held {
    pub(in crate::app) fn new(cx: &mut Context<AppView>) -> Self {
        Self {
            toasts: cx.new(|cx| Toasts::new(tr!("Dismiss"), cx)),
            rows: Rows::default(),
            opens: false,
            to_result: false,
        }
    }

    pub(in crate::app) fn clear_rows(&self) {
        self.rows.clear();
    }
}

impl AppView {
    /// Opens a run or a saved query, and goes on with the keyboard where it is written.
    pub(in crate::app) fn open_kept(
        &mut self,
        deed: LibraryDeed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.held.opens = true;
        self.perform(read(Reading::Library(deed)), window, cx);
    }

    /// Says what ended, and moves the focus to the query that was opened.
    pub(in crate::app) fn sync_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let library = &mut self.front.firestore.library;
        let done = library.done.take();
        let problem = library.problem.take();
        let opening = library.is_opening();
        // The focus stays where the user asked for what did not open.
        self.held.opens &= problem.is_none();
        let mut said = Vec::new();
        said.extend(done.map(|text| Toast::new(Tone::Success, text)));
        said.extend(problem.map(|report| {
            let said = [report.message, report.next_step, report.detail];
            let said: Vec<String> = said.into_iter().filter(|it| !it.is_empty()).collect();
            Toast::new(Tone::Danger, said.join(" "))
        }));
        for toast in said {
            self.held
                .toasts
                .update(cx, |toasts, cx| toasts.show(toast, window, cx));
        }
        if self.held.opens && !opening && self.dialog.is_none() {
            self.held.opens = false;
            let tab = self.front.firestore_tab().map(|(tab, _)| tab);
            if let Some(pane) = tab.and_then(|tab| self.pane(tab)) {
                window.focus(&pane.written, cx);
            }
        }
    }
}
