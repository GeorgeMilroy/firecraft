//! Changing documents (spec 007, sections 6 and 9): the editor of one, in the details of a table
//! and in the tab of the document alike; what is offered for a document and for the selected
//! ones; and the notice of what was done, with its undo. The questions are in [`dialogs`].
//!
//! What is typed and what is under way is `firecraft_ui_core::app::front::firestore::writing`'s.

pub(in crate::app) mod cell;
mod dialogs;
mod files;
mod many;

use std::collections::HashMap;
use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::{DataView, Sighting};
use firecraft_ui_core::app::front::firestore::drafts::{Form, Verdict};
use firecraft_ui_core::app::front::firestore::edit::Edit;
use firecraft_ui_core::app::front::firestore::many::{Among, too_many};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::way::Way as Back;
use firecraft_ui_core::app::front::firestore::writing::{Next, WriteDeed, in_numbers, why_not};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::dates::SystemTime;
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Focusable as _, Subscription, Window, div};

pub(in crate::app) use self::dialogs::Inputs;
use super::super::AppView;
use super::super::offers::{Deed, Does, Offer};
use super::super::parts::{banner, failure, id_of, loading, say, short, short_name, tone};
use super::document::near_words;
use super::meant::{Across, Meant};
use super::panes::{Surface, Way};
use super::placed::Waiting;
use super::tab::{foot_strip, read, strip};
use crate::components::Use;
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item};
use crate::components::details::PATH_LINES;
use crate::components::fields::{self, FieldsEditor};
use crate::components::table::Place;
use crate::components::toast::{Acted, Toast, ToastId, Toasts};
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;
use gpui::Role;

/// What a press on a button does.
type Click = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>;

/// The editor of one edit, wherever it is shown.
struct Editor {
    view: Entity<FieldsEditor>,
    _events: Subscription,
}

/// A notice of a change.
struct Notice {
    id: ToastId,
    offer: Option<Next>,
    /// It says what became of undoing something.
    undoes: bool,
}

/// Where typing begins in a document.
enum BeginsAt {
    /// At the field that these names lead to; with `true` its type is chosen first.
    Field(Vec<String>, bool),
    /// In the whole of it as Typed JSON.
    Json,
}

/// What the view keeps itself for the documents that are edited.
pub(in crate::app) struct Editors {
    /// By the number of the edit.
    open: HashMap<u64, Editor>,
    /// The document that the user asked to edit, whose editor gets the focus.
    begun: Option<Spot>,
    /// Where typing begins there; at its first field when that is not said.
    begun_at: Option<BeginsAt>,
    /// A document that is opened for something else.
    pub(super) waiting: Option<Waiting>,
    /// The edit that was shown last.
    shown: Option<u64>,
    /// The notices of changes that may still be shown.
    notices: Vec<Notice>,
    /// The window is closing.
    closing: bool,
    /// The value that is edited in its cell of the table or the tree.
    cell: Option<cell::CellEdit>,
    /// The edit that was sent from a cell, and the tab and the view of that.
    from_cell: Option<(u64, TabId, Way)>,
    _acted: Subscription,
}

impl Editors {
    pub(in crate::app) fn new(
        toasts: &Entity<Toasts>,
        window: &Window,
        cx: &mut Context<AppView>,
    ) -> Self {
        let acted = cx.subscribe_in(toasts, window, |this, _, acted: &Acted, window, cx| {
            let notices = &mut this.editors.notices;
            if let Some(at) = notices.iter().position(|notice| notice.id == acted.0) {
                match notices.remove(at).offer {
                    Some(Next::Undo(done)) => this.write(WriteDeed::Undo(done), window, cx),
                    Some(Next::LookUp(number)) => {
                        this.write(WriteDeed::LookUp(number), window, cx);
                    }
                    Some(Next::Activity) => this.perform(Action::OpenActivity, window, cx),
                    None => {}
                }
            }
        });
        Self {
            open: HashMap::new(),
            begun: None,
            begun_at: None,
            waiting: None,
            shown: None,
            notices: Vec::new(),
            closing: false,
            cell: None,
            from_cell: None,
            _acted: acted,
        }
    }
}

/// Why nothing can be typed in `edit` now.
fn closed(edit: &Edit) -> Option<String> {
    if edit.is_open() {
        None
    } else if edit.is_saving() {
        Some(tr!("Wait until it is saved."))
    } else if edit.meanwhile().is_some() {
        Some(tr!("The document changed meanwhile. Decide first."))
    } else {
        Some(tr!("It is not known yet whether it was saved."))
    }
}

/// That what is typed is not all saved, as far as that is known.
fn not_all_saved(edit: &Edit) -> String {
    if edit.is_unknown().is_some() {
        tr!("Not known whether it is saved")
    } else if edit.meanwhile().is_some() && edit.was_saved() != Some(false) {
        tr!("Waits for your choice")
    } else {
        tr!("Not saved")
    }
}

/// Why it cannot be saved now, as the button says it. A large text that was typed since it was
/// judged is judged when the button is pressed, and what is wrong is said then.
fn not_saved(edit: &Edit, verdict: &Verdict) -> Option<String> {
    if edit.is_elsewhere() {
        return Some(tr!("The connection leads elsewhere now."));
    }
    closed(edit).or_else(|| {
        if edit.is_stale() {
            None
        } else if let Some(fault) = &verdict.fault {
            Some(fault.said.clone())
        } else if verdict.edited.is_none() {
            Some(tr!("Nothing is changed."))
        } else {
            None
        }
    })
}

impl AppView {
    pub(in crate::app) fn write(
        &mut self,
        deed: WriteDeed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.perform(read(Reading::Write(deed)), window, cx);
    }

    /// Why nothing can be written where `spot` is.
    pub(super) fn why_not_written(&self, spot: &Spot) -> Option<String> {
        match self.front.connections.view(&spot.connection) {
            Ok(view) => why_not(view, &spot.database),
            Err(why) => Some(why),
        }
    }

    /// The document that `tab` shows whole: its own, or the one in the details of a table or of the
    /// panel in use.
    pub(super) fn document_in(&self, tab: TabId) -> Option<Spot> {
        let state = &self.front.firestore;
        if let Some(document) = state.document(tab) {
            return Some(document.spot().clone());
        }
        let collection = state.collection(tab)?;
        let is_open =
            self.class_in(tab) != LayoutClass::Compact && collection.looks.details == Some(true);
        if collection.looks.view == DataView::Panels {
            return collection.detailed().there().filter(|_| is_open).cloned();
        }
        let beside = is_open && self.way_of(tab, collection) == Way::Table;
        let (at, _) = collection.current().filter(|_| beside)?;
        (!collection.missing().contains(&at))
            .then(|| collection.spot_of(at))
            .flatten()
    }

    /// The tab in view that shows the edit of the document at `spot`: the one it was begun in,
    /// else the one in use, else the first. The others show the document as it was read, so
    /// that what is typed is in one place alone.
    pub(super) fn home_of(&self, spot: &Spot) -> Option<TabId> {
        let edit = self.front.firestore.writing.edit_at(spot)?;
        let front = self.front.firestore_tab().map(|(tab, _)| tab);
        let shown: Vec<TabId> = self
            .front
            .tabs_in_view(self.class)
            .into_iter()
            .filter(|tab| self.document_in(*tab).as_ref() == Some(spot))
            .collect();
        let first = [Some(edit.tab), front].into_iter().flatten();
        first
            .chain(shown.first().copied())
            .find(|tab| shown.contains(tab))
    }

    /// The edit that `tab` shows.
    pub(super) fn edit_in(&self, tab: TabId) -> Option<&Edit> {
        // Its document is not shown any more, and what is typed still is.
        let left = self.front.firestore.left_edit(tab);
        if left.is_some() {
            return left;
        }
        let spot = self.document_in(tab)?;
        if self.home_of(&spot).is_some_and(|home| home != tab) {
            return None;
        }
        // What is typed in a cell is shown there and nowhere else.
        let edit = self.front.firestore.writing.edit_at(&spot);
        edit.filter(|_| !self.is_in_cell(&spot))
    }

    /// Begins to edit the document at `spot`: beside the table when it is there and there is
    /// room, else in the tab of the document.
    pub(super) fn edit_document(
        &mut self,
        tab: TabId,
        spot: Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editors.begun_at = None;
        self.begin_edit(tab, spot, window, cx);
    }

    /// The same, at the field that the names `path` lead to; with `kind`, its type is chosen first.
    pub(super) fn edit_field(
        &mut self,
        tab: TabId,
        spot: Spot,
        (path, kind): (Vec<String>, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editors.begun_at = Some(BeginsAt::Field(path, kind));
        self.begin_edit(tab, spot, window, cx);
    }

    /// The same, as Typed JSON (UX-111).
    pub(super) fn edit_as_json(
        &mut self,
        tab: TabId,
        spot: Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editors.begun_at = Some(BeginsAt::Json);
        self.begin_edit(tab, spot, window, cx);
    }

    fn begin_edit(&mut self, tab: TabId, spot: Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.editors.begun = Some(spot.clone());
        if let Some(home) = self.home_of(&spot).filter(|home| *home != tab) {
            // It is edited in another pane, and typing goes on there.
            self.perform(Action::ShowTab(home), window, cx);
            return;
        }
        self.show_beside(tab, &spot, false, cx);
        if self.document_in(tab).as_ref() == Some(&spot) {
            self.write(WriteDeed::Edit(tab, spot), window, cx);
        } else {
            // The edit begins once the document was read there.
            self.perform(read(Reading::Open(spot)), window, cx);
        }
    }

    /// Selects the row of the document at `spot` and opens the details beside it, where there is
    /// room. Beside panels it goes to one that shows the document. With `switch` it leaves the tree or
    /// the text for the table. Whether it is shown then.
    fn show_beside(
        &mut self,
        tab: TabId,
        spot: &Spot,
        switch: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let narrow = self.class_in(tab) == LayoutClass::Compact;
        let Some(collection) = self.front.firestore.collection_mut(tab) else {
            return false;
        };
        if collection.looks.view == DataView::Panels {
            let shown = collection.show_in_panels(spot).filter(|_| !narrow);
            let Some((level, row)) = shown else {
                return false;
            };
            collection.looks.details = Some(true);
            if let Some(row) = row {
                self.select_in_panel(tab, (level, row), cx);
            }
            return true;
        }
        let place = collection.place_of(spot, &mut Sighting::default());
        let there = switch || collection.looks.view == DataView::Table;
        let Some(place) = place.filter(|_| there && !narrow) else {
            return false;
        };
        collection.looks.view = DataView::Table;
        collection.looks.details = Some(true);
        collection.select([place], Some(place));
        let selected = collection.selected().clone();
        if let Some(Surface::Grid(table)) = self.pane(tab).and_then(|pane| pane.surface(Way::Table))
        {
            table.update(cx, |table, cx| {
                let column = table.active().column;
                table.set_selection(selected, false, cx);
                table.go_to(
                    Place {
                        row: Some(place),
                        column,
                    },
                    cx,
                );
            });
        }
        true
    }

    /// Has the table of the panel at `level` show that `row` alone is selected.
    fn select_in_panel(&self, tab: TabId, (level, row): (usize, usize), cx: &mut Context<Self>) {
        let way = Way::Panel(level);
        let place = self.table_place(tab, way);
        let collection = self.front.firestore.collection(tab);
        let table = place.and_then(|place| collection?.table_of(&place));
        let Some((shown, grid)) = table.zip(self.table_of(tab, way)) else {
            return;
        };
        let selected = shown.selected().clone();
        grid.update(cx, |table, cx| {
            let column = table.active().column;
            table.set_selection(selected, false, cx);
            let row = Some(row);
            table.go_to(Place { row, column }, cx);
        });
    }

    /// Goes to the document of the edit `number`, which `tab` does not show.
    fn go_to_edit(&mut self, tab: TabId, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        let edit = self.front.firestore.writing.edit(number);
        let Some(spot) = edit.map(|edit| edit.spot().clone()) else {
            return;
        };
        self.editors.begun = Some(spot.clone());
        if self.show_beside(tab, &spot, true, cx) {
            self.settle(window, cx);
        } else {
            self.perform(read(Reading::OpenInNewTab(spot)), window, cx);
        }
    }

    /// Shows what a save of the edit in front would change.
    pub(in crate::app) fn save_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editors.cell.is_some() {
            self.save_cell(window, cx);
            return;
        }
        let tab = self.front.firestore_tab().map(|(tab, _)| tab);
        let edit = tab.and_then(|tab| self.edit_in(tab));
        if let Some(number) = edit.filter(|edit| edit.can_be_saved()).map(|it| it.number) {
            self.write(WriteDeed::Review(number), window, cx);
        } else {
            // What is typed was judged by this: its editor says what is wrong.
            self.settle(window, cx);
        }
    }

    /// Whether the tab in front shows an edit, which has the shortcut for saving then.
    pub(in crate::app) fn is_editing(&self) -> bool {
        let tab = self.front.firestore_tab().map(|(tab, _)| tab);
        self.editors.cell.is_some() || tab.is_some_and(|tab| self.edit_in(tab).is_some())
    }

    /// Calls `told` with whether something typed is not saved, in any tab or as a new document
    /// (UX-365): when that becomes so, and when it ends. For a host whose window closes without
    /// asking the view, as a browser's tab does.
    pub fn tell_unsaved(&self, mut told: impl FnMut(bool) + 'static, cx: &mut Context<Self>) {
        let mut last = false;
        // What is typed is always drawn: no change comes without a notice of the view.
        cx.observe_self(move |this, _| {
            let unsaved = this.front.holds_unsaved();
            if unsaved != last {
                last = unsaved;
                told(unsaved);
            }
        })
        .detach();
    }

    /// The window is asked to close. Whether it may do so at once.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let may = self.front.may_quit();
        self.settle(window, cx);
        may
    }

    /// Brings the editors in line with the edits, says what was done, and moves the focus into an
    /// editor that opened and away from one that went.
    pub(in crate::app) fn sync_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_opened();
        self.go_on_waiting(window, cx);
        self.sync_cell(window, cx);
        let writing = &self.front.firestore.writing;
        self.editors
            .open
            .retain(|number, _| writing.edit(*number).is_some());
        // Each pane shows the edit of its own tab; the one in use has the focus and the shortcut.
        let front = self.front.firestore_tab().map(|(tab, _)| tab);
        let mut shown = None;
        let show = self.shows_values();
        for tab in self.front.tabs_in_view(self.class) {
            let edit = self.edit_in(tab);
            let edit = edit.map(|edit| (edit.number, edit.drafts().clone(), closed(edit)));
            let Some((number, drafts, closed)) = edit else {
                continue;
            };
            let editor = self.editors.open.entry(number).or_insert_with(|| {
                let view = cx.new(|cx| FieldsEditor::new(drafts, window, cx));
                let events = cx.subscribe_in(&view, window, Self::on_fields);
                Editor {
                    view,
                    _events: events,
                }
            });
            editor
                .view
                .update(cx, |view, cx| view.sync(closed, &show, cx));
            if front == Some(tab) {
                shown = Some(number);
            }
        }
        self.focus_editor(shown, window, cx);
        self.say_news(window, cx);
        self.say_counted(window, cx);
        self.front.mark_unsaved();
        if self.front.quits() && !self.editors.closing {
            self.editors.closing = true;
            window.remove_window();
        }
    }

    /// Begins the edit that waited for its document to be read in its own tab.
    fn begin_opened(&mut self) {
        let Some(spot) = &self.editors.begun else {
            return;
        };
        let state = &self.front.firestore;
        let front = self.front.firestore_tab().map(|(tab, _)| tab);
        let document = front.and_then(|tab| Some((tab, state.document(tab)?)));
        if let Some((tab, document)) = document
            && document.spot() == spot
            && document.row().is_some()
            && state.writing.edit_at(spot).is_none()
            && !state.writing.is_opening(spot)
        {
            let deed = WriteDeed::Edit(tab, spot.clone());
            self.front.perform(read(Reading::Write(deed)), self.class);
        }
    }

    /// Whether the document that is to be edited is still being read in the tab in front.
    fn is_awaited(&self, spot: &Spot) -> bool {
        let state = &self.front.firestore;
        let front = self.front.firestore_tab().map(|(tab, _)| tab);
        let document = front.and_then(|tab| state.document(tab));
        state.writing.is_opening(spot)
            || document.is_some_and(|it| it.spot() == spot && it.found().is_none())
    }

    /// The editor that was shown went with its tab, which takes care of the focus.
    pub(in crate::app) const fn forget_editor(&mut self) {
        self.editors.shown = None;
    }

    fn focus_editor(&mut self, shown: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let writing = &self.front.firestore.writing;
        let begun = self.editors.begun.as_ref();
        let ready = begun.and_then(|spot| writing.edit_at(spot).map(|edit| edit.number));
        if ready.is_some() && ready == shown {
            self.editors.begun = None;
            let at = self.editors.begun_at.take();
            if let Some(editor) = shown.and_then(|number| self.editors.open.get(&number)) {
                editor.view.clone().update(cx, |view, cx| match at {
                    Some(BeginsAt::Field(path, kind)) => view.begin_at(&path, kind, window, cx),
                    Some(BeginsAt::Json) => view.switch(Form::Json, window, cx),
                    None => view.begin(window, cx),
                });
            }
        } else if begun.is_some_and(|spot| ready.is_none() && !self.is_awaited(spot)) {
            // It is not opened for editing after all.
            self.editors.begun = None;
            self.editors.begun_at = None;
        }
        // What had the focus went with the editor.
        let ended = self
            .editors
            .shown
            .is_some_and(|number| writing.edit(number).is_none());
        // An edit in a cell may have been shown there alone.
        if let Some((number, tab, way)) = self.editors.from_cell
            && !ended
            && self.dialog.is_none()
            && writing.edit(number).is_none()
        {
            self.editors.from_cell = None;
            let nowhere = window
                .focused(cx)
                .is_none_or(|focus| focus == *self.workspace_focus());
            let front = self.front.firestore_tab().map(|(tab, _)| tab);
            if nowhere
                && front == Some(tab)
                && self.current_way(tab) == Some(way)
                && let Some(table) = self.table_of(tab, way)
            {
                window.focus(&table.focus_handle(cx), cx);
            }
        }
        if ended && self.dialog.is_none() {
            let table = self
                .editors
                .from_cell
                .take()
                .filter(|(number, ..)| Some(*number) == self.editors.shown)
                .and_then(|(_, tab, way)| Some(self.table_of(tab, way)?.focus_handle(cx)));
            let front = self
                .front
                .firestore_tab()
                .and_then(|(tab, _)| self.pane(tab));
            match table.or_else(|| front.map(|pane| pane.begin.clone())) {
                Some(focus) => window.focus(&focus, cx),
                None => self.focus_workspace(window, cx),
            }
        }
        if !ended || self.dialog.is_none() {
            self.editors.shown = shown;
        }
    }

    /// How values are shown behind the lines of a text that is typed.
    pub(super) fn shows_values(&self) -> fields::Showing {
        let (settings, system) = self.front.display();
        fields::Showing {
            settings,
            system: Rc::new(SystemTime::new(system.port())),
        }
    }

    fn on_fields(
        &mut self,
        view: &Entity<FieldsEditor>,
        event: &fields::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            fields::Event::Changed => {
                self.front.mark_unsaved();
                cx.notify();
            }
            fields::Event::OpenLink(address) => {
                self.perform(Action::OpenLink(address.clone()), window, cx);
            }
            fields::Event::Follow(reference) => {
                let mut editors = self.editors.open.iter();
                let number = editors
                    .find(|(_, editor)| editor.view == *view)
                    .map(|(number, _)| *number);
                let edit = number.and_then(|number| self.front.firestore.writing.edit(number));
                if let Some(edit) = edit {
                    let from =
                        Spot::database(&edit.spot().connection, reference.database.database());
                    // The edit stays where it is.
                    let spot = from.at(reference.path.format());
                    self.perform(read(Reading::OpenInNewTab(spot)), window, cx);
                }
            }
        }
    }

    /// Takes away the notices that hold no longer: of a change that is being undone or was, and
    /// what became of an earlier undo once another begins.
    fn drop_notices(&mut self, undoes: bool, cx: &mut Context<Self>) {
        let writing = &self.front.firestore.writing;
        let mut over = Vec::new();
        self.editors.notices.retain(|notice| {
            let offered = notice
                .offer
                .as_ref()
                .is_none_or(|offer| writing.offers(offer));
            let stays = offered && !(undoes && notice.undoes);
            if !stays {
                over.push(notice.id);
            }
            stays
        });
        if !over.is_empty() {
            self.held.toasts.update(cx, |toasts, cx| {
                for id in over {
                    toasts.dismiss(id, cx);
                }
            });
        }
    }

    fn say_news(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.drop_notices(self.front.firestore.writing.undoes(), cx);
        for news in self.front.firestore.writing.take_news() {
            self.drop_notices(news.undoes, cx);
            let mut toast = Toast::new(tone(news.status), news.text);
            toast = match &news.offer {
                Some(Next::Undo(done)) => toast.action(done.way().offer()),
                Some(Next::LookUp(_)) => toast.action(tr!("Look it up")),
                Some(Next::Activity) => toast.action(tr!("Open Activity")),
                None => toast,
            };
            let id = self
                .held
                .toasts
                .update(cx, |toasts, cx| toasts.show(toast, window, cx));
            if news.offer.is_some() || news.undoes {
                self.editors.notices.push(Notice {
                    id,
                    offer: news.offer,
                    undoes: news.undoes,
                });
            }
        }
    }

    // ----- drawing ------------------------------------------------------------------------------

    /// The button that begins to edit the document at `spot`.
    pub(super) fn edit_button(&self, tab: TabId, spot: &Spot, cx: &mut Context<Self>) -> Button {
        let button = Button::new("edit-document", tr!("Edit"))
            .icon(Icon::Pencil)
            .height(Height::Compact);
        let button = match self.pane(tab) {
            Some(pane) => button.focus(pane.begin.clone()),
            None => button,
        };
        self.begins_edit(button, spot, cx, move |this, spot, window, cx| {
            this.edit_document(tab, spot, window, cx);
        })
    }

    /// `button` as one that begins to edit the document at `spot` by `how`, or says why not.
    pub(super) fn begins_edit(
        &self,
        button: Button,
        spot: &Spot,
        cx: &mut Context<Self>,
        how: impl Fn(&mut Self, Spot, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        if let Some(reason) = self.why_not_written(spot) {
            return button.disabled(reason);
        }
        let writing = &self.front.firestore.writing;
        if writing.is_opening(spot) || writing.is_changing(spot) {
            return button.usable(Use::Busy);
        }
        let spot = spot.clone();
        button.on_click(cx.listener(move |this, _, window, cx| {
            how(this, spot.clone(), window, cx);
        }))
    }

    /// The edit of the document that `tab` shows: what can be done with it, how it stands, and
    /// its fields.
    pub(super) fn edit_panel(
        &self,
        edit: &Edit,
        beside: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let verdict = edit.seen();
        let number = edit.number;
        let fields = self.editors.open.get(&number).map(|it| it.view.clone());
        let deed = |deed: WriteDeed, cx: &Context<Self>| -> Click {
            Box::new(self.on::<gpui::ClickEvent>(read(Reading::Write(deed)), cx))
        };
        let save = Button::new("save", tr!("Save…"))
            .kind(Kind::Primary)
            .height(Height::Compact)
            .tip(tr!("Shows what is changed before anything is sent"))
            .shortcut(keys::shown(shortcuts::SAVE));
        let save = if edit.is_saving() {
            save.usable(Use::Busy)
        } else {
            match not_saved(edit, &verdict) {
                Some(reason) => save.disabled(reason),
                None => save.on_click(deed(WriteDeed::Review(number), cx)),
            }
        };
        let changed = edit.is_unsaved();
        let leave = Button::new(
            "leave-edit",
            if changed {
                tr!("Discard…")
            } else {
                tr!("Close the editor")
            },
        )
        .height(Height::Compact);
        let leave = if edit.is_saving() {
            leave.disabled(tr!("Wait until it is saved."))
        } else if changed {
            leave.on_click(cx.listener(move |this, _, window, cx| {
                this.front.ask_discard(number);
                this.settle(window, cx);
            }))
        } else {
            leave.on_click(deed(WriteDeed::Discard(number), cx))
        };
        let form = edit.drafts().borrow().form();
        let forms = Choice::segments(
            "edit-as",
            tr!("Edit as"),
            vec![
                Item::new("fields", tr!("Fields")).icon(Icon::ListTree),
                Item::new("json", tr!("JSON")).icon(Icon::Braces),
            ],
            usize::from(form == Form::Json),
        );
        let forms = fields.clone().map(|fields| {
            forms.on_choose(cx.processor(move |_: &mut Self, at: usize, window, cx| {
                let form = if at == 0 { Form::Fields } else { Form::Json };
                fields.update(cx, |fields, cx| fields.switch(form, window, cx));
            }))
        });
        let forms = forms.filter(|_| edit.is_open());
        let title = tr!("Editing {document}", document = short(edit.spot().id()));
        // Until a large text is judged, what is known is of the one before.
        let known = |said: String| {
            if edit.is_stale() {
                tr!("Before what was typed last: {said}", said = said)
            } else {
                said
            }
        };
        let count = verdict
            .edited
            .as_ref()
            .filter(|_| edit.is_open() && changed)
            .map(|edited| known(in_numbers(&edited.diff)));
        let state = count.unwrap_or_else(|| {
            if changed {
                not_all_saved(edit)
            } else {
                tr!("Nothing is changed")
            }
        });
        let size = verdict.size.filter(|size| size.warn);
        let size = size.map(|size| known(near_words(size.size, size.limit)));
        // Beside panels it can be of another collection than the panel in use.
        let of_panels = self.front.firestore.collection(edit.tab);
        let of_panels = of_panels.is_some_and(|it| it.looks.view == DataView::Panels);
        let path = edit.spot().path().filter(|_| beside && of_panels);
        let bar = strip("edit-bar", theme)
            .semantics(Role::Toolbar, title.clone(), States::default())
            .border_b(theme.hairline)
            .when(beside, |el| {
                el.child(say(&title, Type::Button, c.text, theme).w_full().truncate())
            })
            .children(path.map(|path| {
                say(path, Type::MonoSmall, c.text_secondary, theme)
                    .w_full()
                    .line_clamp(PATH_LINES)
                    .text_ellipsis()
            }))
            .child(save)
            .child(leave)
            .children(forms)
            .child(self.edit_files_button(number, cx))
            .child(say(
                &state,
                Type::Caption,
                if changed { c.warning } else { c.text_secondary },
                theme,
            ))
            .children(size.map(|said| say(&said, Type::Caption, c.warning, theme)));
        div()
            .id("editing")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(c.canvas)
            .child(bar)
            .children(self.edit_notes(edit, &verdict, theme, cx))
            .children(fields.map(|fields| div().flex_1().min_h_0().w_full().child(fields)))
            .into_any_element()
    }

    /// What a tab shows in place of its documents, of which none is shown for `refused`, while it still
    /// has an `edit`: what is typed stays in view, to be copied or discarded. With `named`, it says
    /// of which document it is.
    pub(super) fn left_behind(
        &self,
        refused: Option<gpui::Stateful<gpui::Div>>,
        edit: &Edit,
        named: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        let why = div()
            .id("refused")
            .flex_none()
            .w_full()
            .p(theme.space.s)
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .children(refused)
            .children(
                edit.spot()
                    .path()
                    .filter(|_| named)
                    .map(|path| say(path, Type::MonoSmall, theme.colors.text_secondary, theme)),
            );
        let edit = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(self.edit_panel(edit, false, theme, cx));
        [why.into_any_element(), edit.into_any_element()]
    }

    /// What keeps an edit from being saved, or what became of saving it.
    fn edit_notes(
        &self,
        edit: &Edit,
        verdict: &Verdict,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let number = edit.number;
        let press = |id: &'static str, label: String, deed: WriteDeed, cx: &mut Context<Self>| {
            Button::new(id, label)
                .height(Height::Compact)
                .on_click(self.on(read(Reading::Write(deed)), cx))
                .into_any_element()
        };
        let mut notes: Vec<AnyElement> = Vec::new();
        if edit.is_saving() {
            notes.push(loading("saving", &tr!("Saving the document"), theme).into_any_element());
        }
        let unknown = edit.is_unknown();
        let actions = match unknown {
            Some(false) => vec![press(
                "check",
                tr!("Read it to find out"),
                WriteDeed::Check(number),
                cx,
            )],
            _ => Vec::new(),
        };
        if let Some(problem) = edit.problem() {
            notes.push(failure("not-saved", problem, actions, theme).into_any_element());
        } else if unknown.is_some() {
            let said = tr!("It is not known whether the document was saved.");
            notes
                .push(banner("unknown", Status::Warning, &said, actions, theme).into_any_element());
        }
        if unknown == Some(true) {
            notes.push(loading("checking", &tr!("Reading the document"), theme).into_any_element());
        }
        if let Some(meanwhile) = edit.meanwhile() {
            let said = meanwhile.words();
            let look = press(
                "resolve",
                tr!("Compare and decide"),
                WriteDeed::Resolve(number),
                cx,
            );
            notes.push(
                banner("meanwhile", Status::Warning, &said, vec![look], theme).into_any_element(),
            );
        }
        notes.extend(self.loaded_note(edit, theme));
        // JSON says at its text what is wrong.
        let form = edit.drafts().borrow().form();
        if let Some(fault) = verdict
            .fault
            .as_ref()
            .filter(|_| edit.is_open() && form == Form::Fields && !edit.is_stale())
        {
            let said = tr!(
                "It cannot be saved yet. {reason}",
                reason = fault.said.as_str()
            );
            notes.push(
                banner("fault", Status::Warning, &said, Vec::new(), theme).into_any_element(),
            );
        }
        (!notes.is_empty()).then(|| {
            div()
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .p(theme.space.s)
                .children(notes)
                .into_any_element()
        })
    }

    /// That the document of `tab` is edited in another pane, and the way there.
    pub(super) fn edited_elsewhere(
        &self,
        tab: TabId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let spot = self.document_in(tab)?;
        let home = self.home_of(&spot).filter(|home| *home != tab)?;
        let said = tr!(
            "{document} is being edited in another pane. Here it is as it was read.",
            document = short(spot.id())
        );
        Some(
            foot_strip("edited-elsewhere", theme)
                .child(say(&said, Type::Caption, theme.colors.warning, theme))
                .child(
                    Button::new("go-to-edit", tr!("Go to the editor"))
                        .icon(Icon::Pencil)
                        .height(Height::Compact)
                        .on_click(self.on(Action::ShowTab(home), cx)),
                )
                .into_any_element(),
        )
    }

    /// The edits of `tab` with unsaved changes that it does not show now.
    pub(super) fn unseen_edits(
        &self,
        tab: TabId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shown = self.edit_in(tab).map(|edit| edit.number);
        let edits = self.front.firestore.writing.edits().iter();
        let edits = edits.filter(|edit| {
            edit.tab == tab
                && Some(edit.number) != shown
                && edit.is_unsaved()
                // These are shown one after the other, in place of what the tab showed.
                && !edit.is_elsewhere()
                && !self.is_in_cell(edit.spot())
        });
        let edits: Vec<&Edit> = edits.collect();
        // Of a save without an answer it is not known that nothing is saved.
        let unsaved = edits.iter().all(|edit| edit.was_saved() == Some(false));
        let buttons: Vec<AnyElement> = edits
            .into_iter()
            .map(|edit| {
                let number = edit.number;
                Button::new(
                    id_of("unsaved", &number.to_string()),
                    tr!(
                        "Go on editing {document}",
                        document = short(edit.spot().id())
                    ),
                )
                .shown(tr!("Go on editing"))
                .icon(Icon::Pencil)
                .height(Height::Compact)
                .fits()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.go_to_edit(tab, number, window, cx);
                }))
                .into_any_element()
            })
            .collect();
        (!buttons.is_empty()).then(|| {
            let said = if unsaved {
                tr!(
                    one: "A document with changes that are not saved is not shown now.",
                    other: "{count} documents with changes that are not saved are not shown now.",
                    count = buttons.len()
                )
            } else {
                tr!(
                    one: "A document with changes that are not settled yet is not shown now.",
                    other: "{count} documents with changes that are not settled yet are not shown \
                            now.",
                    count = buttons.len()
                )
            };
            foot_strip("unseen-edits", theme)
                .child(say(&said, Type::Caption, theme.colors.warning, theme))
                .children(buttons)
                .into_any_element()
        })
    }

    // ----- what is offered ----------------------------------------------------------------------

    /// What can be done to the documents that are `meant`. Away from it, as in the palette, the
    /// entries say which document they are for.
    pub(super) fn change_offers(&self, tab: TabId, meant: Meant) -> Vec<Offer> {
        let several = meant.are_several();
        if let Some(across) = meant.across {
            return self.across_offers(tab, &meant, across);
        }
        let Meant {
            one,
            all,
            among,
            left_out,
            of,
            ..
        } = meant;
        let Some(first) = all.first() else {
            return Vec::new();
        };
        let locked = self.why_not_written(first);
        let writing = &self.front.firestore.writing;
        let is_busy = |spots: &[Spot]| {
            let busy = spots.iter().any(|spot| writing.is_changing(spot));
            busy.then(|| match spots {
                [_] => tr!("A change of it is under way."),
                _ => tr!("A change of them is under way."),
            })
        };
        let not_all = self.why_not_among(tab, among, of.as_ref());
        let mut offers: Vec<Offer> = Vec::new();
        if let Some(spot) = one {
            let document = self.name_away(tab, &spot);
            let (edited, saved) = (spot.clone(), spot.clone());
            offers.push(
                Deed::does(
                    tr!("Edit the document"),
                    Some(Icon::Pencil),
                    move |this, window, cx| this.edit_document(tab, edited.clone(), window, cx),
                )
                .away(tr!(
                    "Edit the document {document}",
                    document = document.as_str()
                ))
                .unless(locked.clone())
                .unless(is_busy(std::slice::from_ref(&spot)))
                .into(),
            );
            offers.push(
                Deed::new(
                    tr!("Duplicate the document…"),
                    Some(Icon::Copy),
                    vec![read(Reading::Write(WriteDeed::Duplicate(tab, spot)))],
                )
                .away(tr!(
                    "Duplicate the document {document}…",
                    document = document
                ))
                .unless(locked.clone())
                .into(),
            );
            offers.push(self.save_file_offer(tab, None, &saved).into());
        }
        let count = all.len();
        if several {
            let chosen = (count, all.as_slice(), left_out, of.as_ref());
            offers.extend(self.field_offer(tab, among, chosen, None, false));
        }
        let place = self.chosen_in(tab, of.as_ref()).filter(|_| several);
        let delete = if let Some(place) = place {
            tr!(
                one: "Delete {count} document of {collection}…",
                other: "Delete {count} documents of {collection}…",
                count = count,
                collection = place
            )
        } else if several {
            tr!(
                one: "Delete {count} document…",
                other: "Delete {count} documents…",
                count = count
            )
        } else {
            tr!("Delete the document…")
        };
        let away = if several {
            delete.clone()
        } else {
            tr!(
                "Delete the document {document}…",
                document = self.name_away(tab, first)
            )
        };
        let busy = is_busy(&all);
        offers.push(
            Deed::new(
                delete,
                Some(Icon::Trash),
                vec![read(Reading::Write(WriteDeed::Delete(
                    tab, all, among, left_out, of,
                )))],
            )
            .doing(Does::Delete)
            .away(away)
            .danger()
            .unless(locked)
            .unless(busy)
            .unless(not_all)
            .into(),
        );
        offers
    }

    /// The same for documents of different collections, selected in the tree (UX-218): each entry
    /// says that it is for each of their paths, and what one of them alone could do is not here.
    fn across_offers(&self, tab: TabId, meant: &Meant, across: Across) -> Vec<Offer> {
        let Meant {
            all,
            among,
            left_out,
            of,
            ..
        } = meant;
        let of = of.as_ref();
        // Those that are not there are none of what is reached.
        let refused = if !across.documents {
            Some(tr!(
                "Something else than documents is selected too. Take it out of the selection to \
                 change the documents together."
            ))
        } else if all.is_empty() {
            Some(tr!("There is no document at the selected paths."))
        } else {
            None
        };
        let count = if refused.is_some() {
            across.items
        } else {
            all.len()
        };
        let label = match self.chosen_in(tab, of) {
            Some(place) => tr!(
                one: "Delete document at {count} selected path in {place}…",
                other: "Delete document at each of {count} selected paths in {place}…",
                count = count,
                place = place
            ),
            None => tr!(
                one: "Delete document at {count} selected path…",
                other: "Delete document at each of {count} selected paths…",
                count = count
            ),
        };
        let delete = |actions| {
            let deed = Deed::new(label, Some(Icon::Trash), actions);
            deed.doing(Does::Delete).danger()
        };
        let (None, Some(first)) = (&refused, all.first()) else {
            return vec![delete(Vec::new()).unless(refused).into()];
        };
        let writing = &self.front.firestore.writing;
        let busy = all.iter().any(|spot| writing.is_changing(spot));
        let not_all = self.why_not_among(tab, *among, of);
        let deed = WriteDeed::Delete(tab, all.clone(), *among, *left_out, of.cloned());
        let delete = delete(vec![read(Reading::Write(deed))])
            .unless(self.why_not_written(first))
            .unless(busy.then(|| tr!("A change of them is under way.")))
            .unless(not_all)
            .unless(too_many(count));
        let chosen = (count, all.as_slice(), *left_out, of);
        let fields = self.field_offer(tab, *among, chosen, None, true);
        fields.into_iter().chain([delete.into()]).collect()
    }

    /// Creating a document where `spot` is: in a collection, or at the path of a document that is
    /// not there.
    pub(super) fn create_offer(&self, tab: TabId, spot: &Spot) -> Deed {
        self.creating(tab, spot, tr!("Create a document…"))
    }

    fn creating(&self, tab: TabId, spot: &Spot, label: String) -> Deed {
        Deed::new(
            label,
            Some(Icon::Plus),
            vec![read(Reading::Write(WriteDeed::Create(tab, spot.clone())))],
        )
        .doing(Does::New)
        .unless(self.why_not_written(spot))
    }

    /// Creating a document in the collection that is in use in `tab`, which is named where that is
    /// not the one of the tab.
    pub(super) fn create_here_offer(&self, tab: TabId) -> Option<Deed> {
        let (spot, name) = self.collection_in_use(tab)?;
        let Some(name) = name else {
            return Some(self.create_offer(tab, &spot));
        };
        let path = short_name(spot.path()?);
        let label = tr!("Create a document in {collection}…", collection = name);
        let away = tr!("Create a document in {collection}…", collection = path);
        Some(self.creating(tab, &spot, label).away(away))
    }

    /// The same as a button.
    pub(super) fn create_here_button(&self, tab: TabId, cx: &mut Context<Self>) -> Option<Button> {
        let (spot, name) = self.collection_in_use(tab)?;
        let label = match name {
            Some(name) => tr!("Create a document in {collection}", collection = name),
            None => tr!("Create a document"),
        };
        Some(self.create_button(tab, &spot, label, cx))
    }

    pub(super) fn create_button(
        &self,
        tab: TabId,
        spot: &Spot,
        label: String,
        cx: &mut Context<Self>,
    ) -> Button {
        let button = Button::new("create-document", label)
            .icon(Icon::Plus)
            .height(Height::Compact);
        match self.why_not_written(spot) {
            Some(reason) => button.disabled(reason),
            None => {
                let deed = WriteDeed::Create(tab, spot.clone());
                button.on_click(self.on(read(Reading::Write(deed)), cx))
            }
        }
    }

    /// The path of the collection at `of`, where documents were chosen in its panel: what is offered
    /// for several of them names it, since other panels have a selection too. A collection group is
    /// named as one: a panel can show the collection of the same name in one document of it.
    pub(super) fn chosen_in(&self, tab: TabId, of: Option<&Spot>) -> Option<String> {
        let collection = self.front.firestore.collection(tab)?;
        let of = of.filter(|_| collection.looks.view == DataView::Panels)?;
        let name = short_name(of.path()?);
        Some(if collection.is_group() && of == collection.spot() {
            tr!("the collection group {name}", name = name)
        } else {
            name
        })
    }

    /// Why nothing is done with documents that were chosen as `among` says of the collection at `of`,
    /// or of that of the tab: they stand for everything that is loaded, and not everything could be
    /// read (SEC-061).
    pub(super) fn why_not_among(
        &self,
        tab: TabId,
        among: Among,
        of: Option<&Spot>,
    ) -> Option<String> {
        let collection = self.front.firestore.collection(tab)?;
        collection.why_not_among(among, of.unwrap_or_else(|| collection.spot()))
    }

    /// What the palette offers for the documents of the tab in front, besides what its menus do.
    pub(in crate::app) fn writing_offers(&self) -> Vec<Offer> {
        let mut offers = Vec::new();
        if let Some((tab, _)) = self.front.firestore_tab() {
            if let Some(edit) = self.edit_in(tab) {
                let document = self.name_away(tab, edit.spot());
                offers.push(
                    Deed::does(
                        tr!("Save the document {document}…", document = document),
                        Some(Icon::Check),
                        |this, window, cx| {
                            this.save_shown(window, cx);
                        },
                    )
                    .shortcut(Some(keys::shown(shortcuts::SAVE)))
                    .into(),
                );
                offers.extend(self.edit_file_offers(edit.number));
            }
            let (count, loaded, of) = self.loaded_spots(tab);
            let loaded = (count, loaded.as_slice(), 0, of.as_ref());
            offers.extend(self.field_offer(tab, Among::Loaded, loaded, None, false));
            offers.extend(self.create_here_offer(tab).map(Offer::from));
        }
        offers
    }

    /// Undoing the last change, wherever the user is: what it was and where, since that may be
    /// another connection than the one in front.
    pub(in crate::app) fn undo_offer(&self) -> Option<Offer> {
        let done = self.front.firestore.writing.last()?;
        let connection = self.front.connections.known(&done.connection);
        let connection = connection.map_or("", |view| view.name.as_str());
        let words = done.words(connection);
        let label = match done.way() {
            Back::Undo => tr!("Undo last change: {change}", change = words),
            Back::Redo => tr!(
                "Undo last change: {change}, which makes it again",
                change = words
            ),
        };
        let waits = done
            .is_under_way()
            .then(|| tr!("It is still under way. Undo it once it has ended."));
        // One that cannot be undone says why, and leads to an earlier one.
        let deed = vec![read(Reading::Write(WriteDeed::UndoLast(done.clone())))];
        let deed = Deed::new(label, Some(Icon::Undo), deed).unless(waits);
        Some(deed.into())
    }
}
