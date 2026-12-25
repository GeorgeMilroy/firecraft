//! The queries that are kept on this device (FS-055 to FS-057): the runs of a place, listed in
//! its tab; the saved queries, in the navigator; and the dialogs that name one, ask before one is
//! deleted and ask for the values that a query leaves open. Opening one sends nothing.

mod chips;
mod choosing;
mod dialogs;
pub(in crate::app) mod filing;
mod runs;
mod side;

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::library::{LibraryDeed, Naming};
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::value::inert;
use gpui::prelude::*;
use std::cell::Cell;
use std::collections::HashMap;

use gpui::{Context, Entity, Subscription, Window};

pub(in crate::app) use self::dialogs::{Fields, Kind};
use super::super::AppView;
use super::super::rows::Rows;
use super::tab::read;
use crate::components::tag::Tone;
use crate::components::toast::{Acted, Toast, ToastId, Toasts};

/// What the view keeps itself for the runs and the saved queries.
pub(in crate::app) struct Held {
    /// What was done or did not work away from the focus (UX-127).
    pub(in crate::app) toasts: Entity<Toasts>,
    /// The runs as they are drawn.
    rows: Rows,
    /// The run whose row had the focus when it was drawn last.
    pub(in crate::app) run: Cell<Option<u64>>,
    /// A query is being opened, and the focus goes to it.
    opens: bool,
    /// A query was sent to several targets, and the focus goes to its result.
    pub(in crate::app) to_result: bool,
    /// The saved queries that fit what the tabs in view show.
    chips: HashMap<TabId, chips::Chips>,
    /// What says that a query was saved in one step, and its ID: it can be renamed there.
    named: Option<(ToastId, String)>,
    _acted: Subscription,
}

impl Held {
    pub(in crate::app) fn new(window: &Window, cx: &mut Context<AppView>) -> Self {
        let toasts = cx.new(|cx| Toasts::new(tr!("Dismiss"), cx));
        let acted = cx.subscribe_in(&toasts, window, |this, _, acted: &Acted, window, cx| {
            let named = this.held.named.take_if(|(toast, _)| *toast == acted.0);
            if let Some((_, id)) = named {
                let deed = LibraryDeed::Name(Naming::Rename(id));
                this.perform(read(Reading::Library(deed)), window, cx);
            }
        });
        Self {
            run: Cell::new(None),
            toasts,
            chips: HashMap::new(),
            named: None,
            _acted: acted,
            rows: Rows::default(),
            opens: false,
            to_result: false,
        }
    }

    pub(in crate::app) fn clear_rows(&self) {
        self.rows.clear();
        self.run.set(None);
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
        self.sync_chips();
        if let Some((id, name)) = self.front.firestore.library.just_named() {
            let said = tr!("The query was saved as {name}.", name = inert(&name).0);
            let toast = Toast::new(Tone::Success, said).action(tr!("Rename"));
            let toasts = &self.held.toasts;
            let shown = toasts.update(cx, |toasts, cx| toasts.show(toast, window, cx));
            // One at a time: the older one is in the navigator.
            if let Some((before, _)) = self.held.named.replace((shown, id)) {
                self.held
                    .toasts
                    .update(cx, |toasts, cx| toasts.dismiss(before, cx));
            }
        }
        let filed = self.front.firestore.filing.was_opened();
        let library = &mut self.front.firestore.library;
        let done = library.done.take();
        let problem = library.problem.take();
        let opening = library.is_opening();
        // The focus stays where the user asked for what did not open.
        self.held.opens |= filed;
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
