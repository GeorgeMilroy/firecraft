//! The keys that do something with what has the focus in Firestore (spec 006, section 10): running
//! the query, a new item, deleting, and the query as a text.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::Collection;
use firecraft_ui_core::app::front::firestore::spot::SpotKind;
use firecraft_ui_core::app::shell::Destination;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::shortcuts;
use gpui::{App, Context, Focusable as _, KeyDownEvent, Window};

use super::super::AppView;
use super::super::offers::{Does, Offer, meaning};
use super::meant::Meant;
use super::panes::{Surface, Way};
use super::tab::read;
use crate::components::from_now;
use crate::keys::{self, is_typing};
use crate::theme::Theme;

impl AppView {
    /// Does what `event` asks of what has the focus. Whether it was one of these keys.
    pub(in crate::app) fn does_with_keys(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.front.destination != Destination::Overview {
            return false;
        }
        let new = Does::New.shortcut(self.is_web());
        if keys::is(shortcuts::RUN, event) {
            let Some(tab) = self.tab_that_runs() else {
                return false;
            };
            if !event.is_held {
                self.run_written(tab, window, cx);
            }
        } else if keys::is(new, event) {
            let Some(offers) = self.offers_of_the_place(window, cx) else {
                return false;
            };
            return self.carries_out(offers, Does::New, event, window, cx);
        } else if keys::is(shortcuts::DELETE, event) && !is_typing(window) {
            let Some((offers, does)) = self.offers_to_delete(window, cx) else {
                return false;
            };
            if self.has_block_in_front(cx) {
                let said = tr!(
                    "Cells are taken, and not the documents they are of. Select rows to delete \
                     their documents."
                );
                self.say_briefly(said, window, cx);
                return true;
            }
            match does {
                Ok(does) => return self.carries_out(offers, does, event, window, cx),
                Err(said) if !event.is_held => self.say_briefly(said, window, cx),
                Err(_) => {}
            }
        } else if keys::is(shortcuts::COPY, event) || keys::is(shortcuts::PASTE, event) {
            let copies = keys::is(shortcuts::COPY, event);
            let Some(tab) = self.tab_with_focused_query(window, cx) else {
                let table = self.tab_with_focused_table(window, cx);
                let Some(tab) = table.filter(|_| !copies) else {
                    let refused = (!copies).then(|| self.why_no_paste_here(window, cx));
                    let Some(said) = refused.flatten() else {
                        return false;
                    };
                    if !event.is_held {
                        self.say_briefly(said, window, cx);
                    }
                    return true;
                };
                if self.is_web() && self.why_not_pasted(tab).is_none() {
                    return false;
                }
                let paste = vec![self.paste_offer(tab, self.begins_at(tab, cx)).into()];
                return self.carries_out(paste, Does::Paste, event, window, cx);
            };
            // A browser hands the text over with an event of its own, which follows this one.
            if !copies && self.is_web() {
                return false;
            }
            let does = if copies { Does::Copy } else { Does::Paste };
            return self.carries_out(self.written_offers(tab), does, event, window, cx);
        } else {
            return false;
        }
        true
    }

    /// Why nothing is pasted into the view that has the focus, which is no table of documents;
    /// none while something is typed there.
    fn why_no_paste_here(&self, window: &Window, cx: &App) -> Option<String> {
        let (tab, _) = self.front.firestore_tab()?;
        let way = self.current_way(tab)?;
        // A table without a row is not drawn, and the panel has the focus in its place.
        if let Way::Panel(level) = way
            && let Some(said) = self.why_no_table(tab, level)
        {
            let is_here = self.is_in_panel(tab, level, window, cx) && !is_typing(window);
            return is_here.then_some(said);
        }
        let focus = match self.pane(tab)?.surface(way)? {
            Surface::Grid(table) => table.focus_handle(cx),
            Surface::Cards(cards) => cards.focus_handle(cx),
        };
        if is_typing(window) || !focus.is_focused(window) {
            return None;
        }
        Some(if let Way::Panel(level) = way {
            if self.listed_in(tab, level).is_some() {
                tr!("Nothing is pasted in this view. View the panel as a table to paste there.")
            } else {
                tr!(
                    "Nothing is pasted in this panel. View the panel of its collection as a table \
                     to paste there."
                )
            }
        } else if self.front.firestore.collection(tab).is_some() {
            tr!("Nothing is pasted in this view. View the collection as a table to paste.")
        } else {
            tr!("Nothing is pasted in this view. Open its collection as a table to paste there.")
        })
    }

    /// Whether a block of cells is taken in the table in front, which names no document to delete.
    fn has_block_in_front(&self, cx: &App) -> bool {
        let tab = self.front.firestore_tab().map(|(tab, _)| tab);
        tab.is_some_and(|tab| self.block_taken(tab, cx).is_some())
    }

    /// Chooses the entry of `offers` that is meant by `does`, or says why it cannot be chosen.
    /// Whether there is one.
    fn carries_out(
        &mut self,
        offers: Vec<Offer>,
        does: Does,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(chosen) = meaning(offers, does) else {
            return false;
        };
        if event.is_held {
            return true;
        }
        match chosen {
            Ok((actions, act)) => {
                if let Some(act) = act {
                    act(self, window, cx);
                }
                for action in actions {
                    self.perform(action, window, cx);
                }
            }
            Err(reason) => self.say_briefly(reason, window, cx),
        }
        cx.notify();
        true
    }

    /// The tab in front, when its query is unfolded.
    fn tab_that_runs(&self) -> Option<TabId> {
        let (tab, _) = self.front.firestore_tab()?;
        let collection = self.front.firestore.collection(tab)?;
        (collection.builder.open && !collection.looks.runs).then_some(tab)
    }

    fn run_written(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let edition = self.front.firestore.edition_in(tab);
        let collection = self.front.firestore.collection(tab);
        let Some(collection) = collection.filter(|it| !it.is_loading()) else {
            return;
        };
        let checked = collection.builder.checked(edition);
        if let Some(problem) = checked.refusal() {
            self.say_briefly(problem.message.clone(), window, cx);
            return;
        }
        // The second of two quick presses reads nothing again, also where the first was answered
        // in between. One that was changed is another query.
        let settles = Theme::of(cx).dialog_settles;
        let mut ran = self.ran.iter();
        let ran_now = ran.any(|(of, ago)| *of == tab && ago(cx) < settles);
        if ran_now && !collection.is_unrun(edition) {
            return;
        }
        self.ran = Some((tab, from_now(cx)));
        self.perform(read(Reading::Run(tab)), window, cx);
    }

    /// What is offered for the item of the navigator that has the focus, or else for what the tab
    /// in front shows.
    fn offers_of_the_place(&self, window: &Window, cx: &Context<Self>) -> Option<Vec<Offer>> {
        if let Some(offers) = self.offers_of_the_item(window, cx)
            && meaning(offers.clone(), Does::New).is_some()
        {
            return Some(offers);
        }
        let (tab, _) = self.front.firestore_tab()?;
        Some(self.here_offers(tab))
    }

    fn offers_of_the_item(&self, window: &Window, cx: &Context<Self>) -> Option<Vec<Offer>> {
        if !self.handles.side.contains_focused(window, cx) {
            return None;
        }
        self.side_offers(&self.focused_item()?).map(|it| it.1)
    }

    /// What is offered for the item of the navigator or the rows that have the focus, and which of
    /// it deletes that, or why nothing does.
    fn offers_to_delete(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<(Vec<Offer>, Result<Does, String>)> {
        if let Some(offers) = self.offers_of_the_item(window, cx) {
            return Some((offers, Ok(Does::Delete)));
        }
        let (tab, _) = self.front.firestore_tab()?;
        let way = self.current_way(tab)?;
        let (focus, row) = match self.pane(tab)?.surface(way)? {
            Surface::Grid(table) => (table.focus_handle(cx), table.read(cx).pointed()),
            Surface::Cards(cards) => (cards.focus_handle(cx), None),
        };
        if !focus.is_focused(window) {
            return None;
        }
        let meant = self.meant(tab, None, cx);
        let does = match row {
            Some(row) => self.deletes(tab, way, row, meant.as_ref(), cx),
            None => Ok(Does::Delete),
        };
        Some((self.pointed_offers(tab, cx), does))
    }

    /// What the key that deletes means in `row`: the field that a line of the tree or of a panel
    /// shows, or the document; or else why it does nothing there.
    pub(super) fn deletes(
        &self,
        tab: TabId,
        way: Way,
        row: usize,
        meant: Option<&Meant>,
        cx: &App,
    ) -> Result<Does, String> {
        let of_value = self.panel_of(tab, way);
        let of_value = of_value.is_some_and(|(_, steps)| !steps.is_empty());
        if of_value && self.lines_in(tab, way).is_some() {
            return Err(tr!(
                "This is the text of one value, of which nothing is deleted here. Show the panel \
                 as a tree to remove a field."
            ));
        }
        let held = self.pane(tab).and_then(|pane| pane.held(way));
        let is_value = |row: usize| held.is_some_and(|held| held.value_of(row).is_some());
        let of_many = |meant: &Meant| meant.are_several() || meant.across.is_some();
        if !is_value(row) || meant.is_some_and(of_many) {
            return Ok(Does::Delete);
        }
        let of_several = self.table_of(tab, way).is_some_and(|table| {
            let selected = table.read(cx).selected();
            let fields = selected.iter().filter(|row| is_value(**row));
            selected.contains(&row) && fields.take(2).count() > 1
        });
        if of_several {
            return Err(tr!(
                "Several fields are selected, and they are removed one at a time. Select one of \
                 them."
            ));
        }
        Ok(Does::RemoveField)
    }

    /// The tab whose query is being written, while the focus is in the builder and in no text.
    pub(super) fn tab_with_focused_query(&self, window: &Window, cx: &App) -> Option<TabId> {
        let (tab, spot) = self.front.firestore_tab()?;
        let open = self.front.firestore.collection(tab);
        let open = open.is_some_and(|it: &Collection| it.builder.open && !it.looks.runs);
        let is_there = self.pane(tab)?.builder.contains_focused(window, cx);
        (open && is_there && !is_typing(window) && spot.kind() == SpotKind::Collection)
            .then_some(tab)
    }
}
