//! Pasting text into the table (UX-206). The clipboard is read when the user pastes and at no other
//! time, and what is on it is shown in a dialog before anything is sent.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::pasting::Pasted;
use firecraft_ui_core::app::front::firestore::writing::WriteDeed;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::shortcuts;
use gpui::prelude::*;
use gpui::{App, Context, Focusable as _, Window};

use super::super::AppView;
use super::super::offers::{Deed, Does};
use super::copying::Cells;
use super::meant::Begins;
use super::tab::read;
use crate::components::paste;
use crate::keys::is_typing;
use crate::{clipboard, keys};

impl AppView {
    /// The tab whose table has the focus, while nothing is typed there.
    pub(super) fn tab_with_focused_table(&self, window: &Window, cx: &App) -> Option<TabId> {
        let tab = self.front.workspace.focused_tab()?.id();
        let table = self.table_shown(tab)?;
        (table.focus_handle(cx).is_focused(window) && !is_typing(window)).then_some(tab)
    }

    /// Why nothing is pasted into the table in `tab`.
    pub(super) fn why_not_pasted(&self, tab: TabId) -> Option<String> {
        if self.is_result(tab) {
            return Some(tr!(
                "This result is read-only. Paste in the tab of one collection."
            ));
        }
        let collection = self.front.firestore.collection(tab)?;
        self.why_not_written(collection.spot())
    }

    /// Pasting from the cell that `begins` names in `tab`, which is taken when this is offered.
    pub(super) fn paste_offer(&self, tab: TabId, begins: Option<Begins>) -> Deed {
        let web = self.is_web();
        let paste = Deed::does(tr!("Paste here…"), None, move |this, window, cx| {
            let Some(begins) = &begins else {
                let said = tr!("Choose the cell to paste from first.");
                this.say_briefly(said, window, cx);
                return;
            };
            if web {
                if let Err(why) = this.pasted_over(begins, cx) {
                    this.say_briefly(why, window, cx);
                    return;
                }
                // A page reads the clipboard only when the user pastes with the keys.
                // The table took the cell over when the menu was opened on it.
                if let Some(table) = this.table_shown(tab) {
                    window.focus(&table.focus_handle(cx), cx);
                }
                let keys = keys::shown(shortcuts::PASTE);
                let said = tr!("Press {keys} to paste here.", keys = keys);
                this.say_briefly(said, window, cx);
                return;
            }
            let text = clipboard::read(cx).unwrap_or_default();
            this.paste_cells(tab, begins, &text, window, cx);
        });
        paste.doing(Does::Paste).unless(self.why_not_pasted(tab))
    }

    /// Shows what `text` does to the documents that it falls on from the cell `begins`.
    fn paste_cells(
        &mut self,
        tab: TabId,
        begins: &Begins,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let below = self.pasted_over(begins, cx);
        match below.and_then(|below| Pasted::over(&below, text)) {
            Ok(pasted) => {
                let deed = read(Reading::Write(WriteDeed::Paste(tab, pasted)));
                self.perform(deed, window, cx);
            }
            Err(why) => self.say_briefly(why, window, cx),
        }
    }

    /// Takes the text that a browser hands over while the table has the focus and nothing is
    /// typed there.
    pub(super) fn takes_cells(&self, tab: TabId, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        let takes = view.clone();
        paste::taker(
            move |window, cx| {
                let there = takes.upgrade();
                there.is_some_and(|it| it.read(cx).tab_with_focused_table(window, cx) == Some(tab))
            },
            move |text, window, cx| {
                // The view may be gone with its window.
                let _ = view.update(cx, |this, cx| this.take_cells(tab, &text, window, cx));
            },
        )
    }

    /// Pastes `text` from where the user points in the table that has the focus in `tab`.
    pub(in crate::app) fn take_cells(
        &mut self,
        tab: TabId,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab_with_focused_table(window, cx) != Some(tab) {
            return;
        }
        // Why it takes none was said when the keys were pressed.
        let begins = self.begins_at(tab, cx);
        if let Some(begins) = begins.filter(|_| self.why_not_pasted(tab).is_none()) {
            self.paste_cells(tab, &begins, text, window, cx);
        }
    }

    /// Where the entry of a menu over `column` of `row` pastes from: the first cell of the block
    /// that the row is in, or this one.
    pub(super) fn begins_over(
        &self,
        tab: TabId,
        (row, column): (usize, &str),
        cx: &App,
    ) -> Option<Begins> {
        let block = self.block_around(tab, row, cx);
        let first = block.and_then(|(_, Cells { rows, columns })| {
            Some((rows.first().copied()?, columns.first()?.clone()))
        });
        let (row, column) = first.unwrap_or_else(|| (row, column.to_owned()));
        self.begins_in(tab, row, column)
    }
}
