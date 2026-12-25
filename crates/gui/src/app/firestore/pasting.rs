//! Pasting text into the table (UX-206). The clipboard is read when the user pastes and at no other
//! time, and what is on it is shown in a dialog before anything is sent.

use std::collections::BTreeSet;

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
use super::panes::{Surface, Way};
use super::pressing::is_typing;
use super::tab::read;
use crate::components::paste;
use crate::{clipboard, keys};

impl AppView {
    /// The tab whose table has the focus, while nothing is typed there.
    pub(super) fn tab_with_focused_table(&self, window: &Window, cx: &App) -> Option<TabId> {
        // The result of several targets is at no single place.
        let tab = self.front.workspace.focused_tab()?.id();
        let table = if self.is_result(tab) {
            self.result_table(tab)?
        } else {
            let way = self.current_way(tab).filter(|way| *way == Way::Table)?;
            match self.pane(tab)?.surface(way)? {
                Surface::Grid(table) => table,
                Surface::Cards(_) => return None,
            }
        };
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

    /// Pasting from the cell that `begins` names in `tab`, or else from where the user points.
    pub(super) fn paste_offer(&self, tab: TabId, begins: Option<Begins>) -> Deed {
        let web = self.is_web();
        let paste = Deed::does(tr!("Paste here…"), None, move |this, window, cx| {
            let begins = match &begins {
                Some(begins) => this.begins_now(begins),
                None => this.begins_at(tab, cx),
            };
            let Some(begins) = begins else {
                let said = tr!("Choose the cell to paste from first.");
                this.say_briefly(said, window, cx);
                return;
            };
            if web {
                // A page reads the clipboard only when the user pastes with the keys.
                // The table took the cell over when the menu was opened on it.
                if let Some(Surface::Grid(table)) =
                    this.pane(tab).and_then(|pane| pane.surface(Way::Table))
                {
                    window.focus(&table.focus_handle(cx), cx);
                }
                let keys = keys::shown(shortcuts::PASTE);
                let said = tr!("Press {keys} to paste here.", keys = keys);
                this.say_briefly(said, window, cx);
                return;
            }
            let text = clipboard::read(cx).unwrap_or_default();
            this.paste_cells(tab, &begins, &text, window, cx);
        });
        paste.doing(Does::Paste).unless(self.why_not_pasted(tab))
    }

    /// Shows what `text` does to the documents that it falls on from the cell `begins`.
    fn paste_cells(
        &mut self,
        tab: TabId,
        begins: &(usize, String),
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let below = self.pasted_over(tab, begins, cx);
        match below.map(|below| Pasted::over(&below, text)) {
            Some(Ok(pasted)) => {
                let deed = read(Reading::Write(WriteDeed::Paste(tab, pasted)));
                self.perform(deed, window, cx);
            }
            Some(Err(why)) => self.say_briefly(why, window, cx),
            None => {}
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
                let _ = view.update(cx, |this, cx| {
                    if this.tab_with_focused_table(window, cx) != Some(tab) {
                        return;
                    }
                    // Why it takes none was said when the keys were pressed.
                    let begins = this.begins_at(tab, cx);
                    if let Some(begins) = begins.filter(|_| this.why_not_pasted(tab).is_none()) {
                        this.paste_cells(tab, &begins, &text, window, cx);
                    }
                });
            },
        )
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
        Some(Begins {
            pointed: self.pointed(tab, Way::Table, row)?,
            row,
            column,
        })
    }

    /// Where that cell is now; none when its row is not shown any more.
    fn begins_now(&self, begins: &Begins) -> Option<(usize, String)> {
        let places = self.places_now(&begins.pointed, &BTreeSet::from([begins.row]))?;
        Some((*places.first()?, begins.column.clone()))
    }
}
