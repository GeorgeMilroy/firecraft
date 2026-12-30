//! A value edited in its cell of the table (FS-095, UX-105) or of the tree (UX-211), in the tab and
//! in its panels, or in its line of a panel that lists it (UX-214). It is an edit of the document as
//! any other: what is typed is in its drafts, and saving it shows first what is sent. The cell is
//! only another place to type it in, over the cell that shows it and over no other: where that cell
//! is not in view, a line says what is being edited and leads back to it.

use std::cell::Cell;

use firecraft_i18n::tr;
use firecraft_model::firestore::FieldPath;
use firecraft_ui_core::app::front::firestore::collection::Sighting;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::writing::WriteDeed;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::editors::Draft;
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::data_views::tree_nodes::{NodePath, Step};
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::shortcuts;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Pixels,
    Point, Role, Subscription, Window, anchored, container_query, deferred, div,
};

use super::super::super::AppView;
use super::super::super::parts::{say, short, short_name};
use super::super::panes::{Held, Seen, Surface, Way};
use super::super::show::VALUE;
use super::super::tab::foot_strip;
use crate::components::button::{Button, Height, Kind};
use crate::components::editor::{Allowed, Changed, Entered, ValueEditor};
use crate::components::field::Breaks;
use crate::components::fields::not_for_a_field;
use crate::components::popup;
use crate::components::table::{Place, Rows as _, Table};
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::{OUTSIDE, Theme};

/// What the keys that are pressed in the editor of a cell are pressed in.
const IN_CELL: &str = "cell-editor";

/// Whether the focus is in the editor of a cell, which lies over the tab, as it is drawn.
pub(in crate::app) fn is_focused(window: &Window) -> bool {
    let within = window.context_stack();
    within.iter().any(|context| context.contains(IN_CELL))
}

/// The cell that is being edited.
pub(super) struct CellEdit {
    tab: TabId,
    /// The table or the tree, of the tab or of a panel, or the list of a panel.
    way: Way,
    spot: Spot,
    path: FieldPath,
    /// Where its document was among the rows when it was looked for.
    seen: Cell<Sighting>,
    /// Its cell, and what the table showed when it was looked for; none while it has none.
    placed: Option<(Seen, Option<Place>)>,
    /// Once the document was read whole.
    editor: Option<(Entity<ValueEditor>, [Subscription; 2])>,
    /// The button that leads back to the cell while it is out of view.
    back: FocusHandle,
}

impl CellEdit {
    fn place(&self) -> Option<Place> {
        self.placed.as_ref()?.1
    }
}

/// Whether a value is typed in a cell: not what holds others, nor text that a line cannot show.
fn fits(draft: &Draft) -> bool {
    match draft {
        Draft::Null | Draft::Array(_) | Draft::Map(_) | Draft::ReadOnly(_) => false,
        Draft::String(text) | Draft::Bytes { text, .. } => not_for_a_field(text).is_none(),
        Draft::Reference {
            path,
            database,
            project,
            ..
        } => {
            project.is_none()
                && not_for_a_field(path).is_none()
                && not_for_a_field(database).is_none()
        }
        Draft::Boolean(_)
        | Draft::Integer(_)
        | Draft::Double(_)
        | Draft::Timestamp(_)
        | Draft::GeoPoint { .. } => true,
    }
}

/// A value that has a cell of its own.
struct InCell {
    spot: Spot,
    path: FieldPath,
    /// It is typed there.
    fits: bool,
}

impl AppView {
    pub(in crate::app::firestore) fn table_of(
        &self,
        tab: TabId,
        way: Way,
    ) -> Option<&Entity<Table>> {
        match self.pane(tab)?.surface(way)? {
            Surface::Grid(table) => Some(table),
            Surface::Cards(_) => None,
        }
    }

    /// The field whose value the cell at `row` and `column` of the table shows, or `row` of the
    /// tree or of a list. None for what is in an array, which has no cell, and for what a deleted
    /// document still shows.
    fn in_cell(&self, tab: TabId, way: Way, row: usize, column: &str) -> Option<InCell> {
        let held = self.pane(tab)?.held(way)?;
        let (value, path) = match held {
            Held::Documents(documents) => {
                let ColumnKey::Field(path) = documents.key(column)? else {
                    return None;
                };
                (documents.value(row, column)?, path.clone())
            }
            Held::Nodes(nodes) => (nodes.value(row)?.clone(), nodes.path(row)?.cell()?.2?),
            Held::Items(items) => (items.value(row)?.clone(), items.path(row)?),
            Held::Lines(_) => return None,
        };
        held.document(row).filter(|(_, there)| *there)?;
        let this = self.this_of(tab)?;
        // The tab of a document shows its fields alone.
        let alone = || Some(self.front.firestore.document(tab)?.spot().clone());
        Some(InCell {
            spot: self.document_at(tab, way, row).or_else(alone)?,
            path,
            fits: fits(&Draft::of(&value, &this)),
        })
    }

    /// Edits the value at `row` and `column` of the table, the tree or the list in its cell. Whether
    /// it can be edited there.
    pub(in crate::app::firestore) fn edit_cell(
        &mut self,
        tab: TabId,
        way: Way,
        (row, column): (usize, &str),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(InCell { spot, path, fits }) = self.in_cell(tab, way, row, column) else {
            return false;
        };
        let writing = &self.front.firestore.writing;
        if !fits || self.why_not_written(&spot).is_some() || writing.is_changing(&spot) {
            return false;
        }
        if let Some(cell) = &self.editors.cell {
            if (cell.tab, cell.way) == (tab, way) && cell.spot == spot && cell.path == path {
                self.go_to_cell(window, cx);
                return true;
            }
            self.leave_cell(window, cx);
        }
        if self.front.firestore.writing.edit_at(&spot).is_some() {
            // What was typed before is in its editor, and this goes on there.
            self.edit_document(tab, spot, window, cx);
            return true;
        }
        let cell = CellEdit {
            tab,
            way,
            spot: spot.clone(),
            path,
            seen: Cell::default(),
            placed: None,
            editor: None,
            back: cx.focus_handle(),
        };
        // In a tree the name of a value leads to it too, and in a list its menu does.
        if self.table_place(tab, way).is_none()
            && let Some(place) = self.place_of(&cell, cx)
            && let Some(table) = self.table_of(tab, way)
        {
            table.update(cx, |table, cx| table.go_to(place, cx));
        }
        self.editors.cell = Some(cell);
        self.write(WriteDeed::Edit(tab, spot), window, cx);
        true
    }

    /// Whether the edit of the document at `spot` is in its cell.
    pub(super) fn is_in_cell(&self, spot: &Spot) -> bool {
        self.editors
            .cell
            .as_ref()
            .is_some_and(|cell| cell.spot == *spot)
    }

    /// Whether what shows the cell is in front.
    fn is_in_front(&self, cell: &CellEdit) -> bool {
        let front = self.front.firestore_tab().map(|(tab, _)| tab);
        front == Some(cell.tab) && self.current_way(cell.tab) == Some(cell.way)
    }

    /// The cell that shows the value, wherever its row and its column are now.
    fn place_of(&self, cell: &CellEdit, cx: &App) -> Option<Place> {
        if let Some(items) = self.list_in(cell.tab, cell.way) {
            return Some(Place {
                row: Some(items.place_of_field(&cell.spot, &cell.path)?),
                // A list has one cell for the name and the value.
                column: 0,
            });
        }
        if self.nodes_in(cell.tab, cell.way).is_some() {
            return self.place_in_tree(cell, cx);
        }
        let place = self.table_place(cell.tab, cell.way)?;
        let collection = self.front.firestore.collection(cell.tab)?;
        let mut seen = cell.seen.get();
        let row = collection.place_in(&place, &cell.spot, &mut seen);
        cell.seen.set(seen);
        let row = row?;
        let laid = collection.table_of(&place)?.laid();
        let mut columns = laid.shown_columns().iter();
        let column = columns.position(|column| column.key.field() == Some(&cell.path))?;
        Some(Place {
            row: Some(row),
            column,
        })
    }

    fn place_in_tree(&self, cell: &CellEdit, cx: &App) -> Option<Place> {
        let state = &self.front.firestore;
        let documents = if let Some(collection) = state.collection(cell.tab) {
            let mut seen = cell.seen.get();
            let place = self.place_in_panel(cell.tab, cell.way);
            let nodes = collection.nodes_in(place.as_ref(), &cell.spot, &mut seen);
            cell.seen.set(seen);
            nodes
        } else {
            let document = state.document(cell.tab)?;
            let is_it = *document.spot() == cell.spot;
            Vec::from_iter(is_it.then(|| NodePath::row(0)))
        };
        let nodes = self.nodes_in(cell.tab, cell.way)?;
        let table = self.table_of(cell.tab, cell.way)?.read(cx);
        let places = documents.into_iter().filter_map(|document| {
            let names = cell.path.segments().iter();
            let node = names.fold(document, |node, name| node.with(Step::Field(name.clone())));
            nodes.place(&node)
        });
        let places: Vec<usize> = places.collect();
        // Where the document is shown more than once, it is typed in the one that the user is at.
        let active = table.active().row.filter(|row| places.contains(row));
        let columns = table.columns();
        Some(Place {
            row: Some(active.or(places.first().copied())?),
            column: columns.iter().position(|column| column.is(VALUE))?,
        })
    }

    /// Makes the editor in the cell once the document was read, and closes it when its edit is no
    /// longer there to be typed in. What was typed stays with its cell while the table is there,
    /// whichever cell is active and wherever the rows and columns go.
    pub(super) fn sync_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = &self.editors.cell else {
            return;
        };
        let (tab, way) = (cell.tab, cell.way);
        let there = self.is_in_front(cell);
        let seen = self.pane(tab).and_then(|pane| pane.seen(way));
        let known = cell.placed.as_ref();
        let mut moved = false;
        if known.map(|(seen, _)| seen) != seen {
            let placed = seen.cloned().map(|seen| (seen, self.place_of(cell, cx)));
            let now = placed.as_ref().and_then(|(_, place)| *place);
            moved = cell.place().is_some_and(|before| now != Some(before));
            if let Some(cell) = &mut self.editors.cell {
                cell.placed = placed;
            }
        }
        let Some(cell) = &self.editors.cell else {
            return;
        };
        let place = cell.place();
        let active = self.table_of(tab, way).map(|table| table.read(cx).active());
        let at_cell = there && place.is_some() && place == active;
        let writing = &self.front.firestore.writing;
        let Some(edit) = writing.edit_at(&cell.spot) else {
            if !at_cell || !writing.is_opening(&cell.spot) {
                self.end_cell(window, cx);
            }
            return;
        };
        if !edit.is_open() {
            // It is being saved, and the focus goes back to the table when that is done.
            self.editors.from_cell = Some((edit.number, tab, way));
            self.end_cell(window, cx);
            return;
        }
        if !there || (!at_cell && !edit.is_unsaved()) {
            self.leave_cell(window, cx);
            return;
        }
        if let Some((editor, _)) = &cell.editor {
            // Who types in it sees it, wherever a reading or a sorting took its row.
            if (moved || !at_cell)
                && let Some(place) = place
                && editor.focus_handle(cx).contains_focused(window, cx)
                && let Some(table) = self.table_of(tab, way)
            {
                table.update(cx, |table, cx| table.go_to(place, cx));
            }
            return;
        }
        let drafts = edit.drafts().clone();
        let found = drafts.borrow().at(cell.path.segments());
        let Some((place, draft)) = found.filter(|(_, draft)| fits(draft)) else {
            // It is another value by now: the document itself shows what there is.
            self.leave_cell(window, cx);
            return;
        };
        let allowed = Allowed {
            this: drafts.borrow().this().clone(),
            edition: drafts.borrow().edition(),
            kinds: Vec::new(),
            items: None,
            level: place.len().saturating_sub(1),
            breaks: Breaks::of_text(&tr!(
                "Edit the whole document as JSON to write such a text, with \\n for the line break."
            )),
        };
        let editor = cx.new(|cx| ValueEditor::new(draft, allowed, window, cx));
        let typed = cx.subscribe(&editor, move |this, editor, _: &Changed, cx| {
            let draft = editor.read(cx).draft().clone();
            drafts.borrow_mut().set_draft(&place, draft);
            this.front.mark_unsaved();
            cx.notify();
        });
        let entered = cx.subscribe_in(&editor, window, |this, _, _: &Entered, window, cx| {
            this.save_cell(window, cx);
        });
        editor.focus_handle(cx).focus(window, cx);
        if let Some(cell) = &mut self.editors.cell {
            cell.editor = Some((editor, [typed, entered]));
        }
    }

    /// Whether the focus is on what is not drawn any more, now that the editor `is_drawn` or not:
    /// in the editor, which the frame before still had, or on the button that leads back to it.
    fn is_cell_to_follow(&self, is_drawn: bool, window: &Window, cx: &App) -> bool {
        let Some(cell) = &self.editors.cell else {
            return false;
        };
        if is_drawn {
            return cell.back.is_focused(window);
        }
        let editor = cell.editor.as_ref();
        is_focused(window)
            || editor.is_some_and(|(editor, _)| editor.focus_handle(cx).is_focused(window))
    }

    /// The typing goes on in the cell, which comes back into view if there is room.
    fn follow_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cell = self.editors.cell.as_ref();
        if cell.is_some_and(|cell| self.is_in_front(cell) && cell.place().is_some()) {
            self.go_to_cell(window, cx);
        }
    }

    fn number_of_cell(&self) -> Option<(u64, bool)> {
        let cell = self.editors.cell.as_ref()?;
        let edit = self.front.firestore.writing.edit_at(&cell.spot)?;
        Some((edit.number, edit.is_unsaved()))
    }

    /// Shows what a save of the cell would change; nothing changed ends it.
    pub(super) fn save_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((number, changed)) = self.number_of_cell() else {
            return;
        };
        if !changed {
            self.cancel_cell(window, cx);
            return;
        }
        let edit = self.front.firestore.writing.edit(number);
        if edit.is_some_and(|edit| edit.can_be_saved()) {
            self.write(WriteDeed::Review(number), window, cx);
        }
    }

    /// Drops what was typed in the cell, which is all that the edit holds.
    fn cancel_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let number = self.number_of_cell();
        self.end_cell(window, cx);
        if let Some((number, _)) = number {
            self.write(WriteDeed::Discard(number), window, cx);
        }
    }

    /// Escape on the table or the tree of `tab`: closes the editor that lies over it, as Escape in
    /// the editor does. One that is out of view stays as it is. Whether there was one.
    pub(in crate::app::firestore) fn cancel_cell_over(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cell = self.editors.cell.as_ref();
        let cell = cell.filter(|cell| cell.tab == tab && cell.editor.is_some());
        let table = cell.and_then(|cell| self.table_of(tab, cell.way));
        let is_on_it =
            table.is_some_and(|table| table.focus_handle(cx).contains_focused(window, cx));
        if !is_on_it || self.cell_bounds(tab, cx).is_none() {
            return false;
        }
        self.cancel_cell(window, cx);
        true
    }

    /// The user goes on elsewhere. What was typed stays, as an edit of the document that is not
    /// saved.
    fn leave_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.number_of_cell() {
            Some((_, false)) => self.cancel_cell(window, cx),
            _ => self.end_cell(window, cx),
        }
    }

    /// Closes the editor in the cell. The table has the focus again if the editor had it.
    fn end_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = self.editors.cell.take() else {
            return;
        };
        // Who went on to another panel has the focus there.
        let stays = self.is_in_front(&cell) || !matches!(cell.way, Way::Panel(_));
        let front = self.front.firestore_tab().map(|(tab, _)| tab);
        if self.dialog.is_none()
            && front == Some(cell.tab)
            && stays
            && let Some(table) = self.table_of(cell.tab, cell.way)
        {
            table.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Goes back to the value that is edited: to its cell, or to its document when the table has
    /// no such cell now.
    fn go_to_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = &self.editors.cell else {
            return;
        };
        let (tab, way, spot) = (cell.tab, cell.way, cell.spot.clone());
        if let Way::Panel(level) = way
            && cell.place().is_some()
        {
            self.reveal_panel(tab, level, cx);
        }
        if let Some(place) = cell.place()
            && let Some((editor, _)) = &cell.editor
            && let Some(table) = self.table_of(tab, way)
        {
            let (typed, back) = (editor.focus_handle(cx), cell.back.clone());
            table.update(cx, |table, cx| table.go_to(place, cx));
            // Where there is no room for it, the line that says so has the focus until there is.
            let is_seen = self.cell_bounds(tab, cx).is_some();
            window.focus(if is_seen { &typed } else { &back }, cx);
        } else {
            self.leave_cell(window, cx);
            self.edit_document(tab, spot, window, cx);
        }
        cx.notify();
    }

    /// Find opens: an edit in a cell in which nothing was typed ends.
    pub(in crate::app::firestore) fn end_unchanged_cell(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unsaved = self.number_of_cell().is_some_and(|(_, unsaved)| unsaved);
        if self.editors.cell.is_some() && !unsaved {
            self.cancel_cell(window, cx);
        }
    }

    /// Whether the editor in the cell has the focus.
    pub(in crate::app::firestore) fn types_in_cell(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let editor = self.editors.cell.as_ref().and_then(|it| it.editor.as_ref());
        editor.is_some_and(|(editor, _)| editor.focus_handle(cx).contains_focused(window, cx))
    }

    /// Where the focus goes in place of the table of the cell that is edited, when the window is so
    /// low that no row is seen whole and a ring in the table cannot be seen: to the editor when a
    /// part of the cell is in view, and otherwise to the button that leads back to it. A cell that is
    /// not in front has no editor.
    pub(in crate::app) fn way_to_cell(&self, cx: &App) -> Option<FocusHandle> {
        let cell = self.editors.cell.as_ref()?;
        let (editor, _) = cell.editor.as_ref()?;
        let table = self.table_of(cell.tab, cell.way)?.read(cx);
        if table.has_room_for_a_row() {
            return None;
        }
        // The button is drawn wherever the cell is not in view, from the next frame at the latest.
        Some(if self.cell_bounds(cell.tab, cx).is_some() {
            editor.focus_handle(cx)
        } else {
            cell.back.clone()
        })
    }

    /// Gives the focus to the editor in the cell of `tab` when it is in view, or to what leads back
    /// to it where nothing else can show the focus. Whether it did.
    pub(in crate::app::firestore) fn focus_cell(
        &self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cell = self.editors.cell.as_ref().filter(|cell| cell.tab == tab);
        let editor = cell.and_then(|cell| cell.editor.as_ref());
        let Some((editor, _)) = editor else {
            return false;
        };
        let to = if self.cell_bounds(tab, cx).is_some() {
            Some(editor.focus_handle(cx))
        } else {
            self.way_to_cell(cx)
        };
        if let Some(to) = &to {
            window.focus(to, cx);
        }
        to.is_some()
    }

    /// Where the cell that is edited in `tab` is in the window, as far as it is in view.
    fn cell_bounds(&self, tab: TabId, cx: &App) -> Option<Bounds<Pixels>> {
        let cell = self.editors.cell.as_ref().filter(|cell| cell.tab == tab)?;
        let place = cell.place()?;
        let table = self.table_of(tab, cell.way)?.read(cx);
        let bounds = table.cell_bounds(place.row?, place.column)?;
        let Some(panels) = self.panels_bounds(tab, cell.way) else {
            return Some(bounds);
        };
        // A panel can be scrolled out of view with all that is in it.
        let seen = bounds.intersect(&panels);
        (seen.size.width > Pixels::ZERO && seen.size.height > Pixels::ZERO).then_some(seen)
    }

    /// Says which value is edited while its cell is not in view, and leads back to it.
    pub(in crate::app::firestore) fn cell_line(
        &self,
        tab: TabId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cell = self.editors.cell.as_ref().filter(|cell| cell.tab == tab)?;
        cell.editor.as_ref()?;
        if self.cell_bounds(tab, cx).is_some() {
            return None;
        }
        let field = short_name(&cell.path.format());
        let document = short(cell.spot.id());
        let said = if cell.place().is_some() {
            tr!(
                "You are editing {field} of {document}, whose cell is not in view.",
                field = field,
                document = document
            )
        } else if matches!(cell.way, Way::Panel(_)) {
            tr!(
                "You are editing {field} of {document}, which its panel does not show now.",
                field = field,
                document = document
            )
        } else if cell.way == Way::Tree {
            tr!(
                "You are editing {field} of {document}, which the tree does not show now.",
                field = field,
                document = document
            )
        } else {
            tr!(
                "You are editing {field} of {document}, which has no cell in the table now.",
                field = field,
                document = document
            )
        };
        let back = Button::new(
            "to-edited-cell",
            tr!("Go on editing {document}", document = document),
        )
        .focus(cell.back.clone())
        .icon(Icon::Pencil)
        .height(Height::Compact)
        .fits()
        .on_click(cx.listener(|this, _, window, cx| {
            this.go_to_cell(window, cx);
            this.settle(window, cx);
        }));
        let line = foot_strip("edited-cell", theme);
        // Under all of the words the documents would have no room for one of them.
        let line = if self.is_tight(tab) {
            line.child(back.tip(said))
        } else {
            line.child(say(&said, Type::Caption, theme.colors.warning, theme))
                .child(back.shown(tr!("Go on editing")))
        };
        Some(line.into_any_element())
    }

    /// The editor over its cell in `tab`. It is placed once the table was: a cell that has just
    /// been scrolled or moved away has no editor over the one that took its place.
    pub(in crate::app::firestore) fn cell_layer(
        &self,
        tab: TabId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cell = self.editors.cell.as_ref().filter(|cell| cell.tab == tab)?;
        cell.editor.as_ref()?;
        let said = self.cell_bounds(tab, cx).is_none();
        let this = cx.entity();
        let layer = container_query(move |_, window, cx| {
            let body = this.update(cx, |this, cx| this.cell_editor(tab, cx));
            let is_drawn = body.is_some();
            if this.read(cx).is_cell_to_follow(is_drawn, window, cx) {
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    this.update(cx, |this, cx| this.follow_cell(window, cx));
                });
            }
            if is_drawn == said {
                // Whether its line is there is to be drawn anew.
                window.on_next_frame(move |_, cx| this.update(cx, |_, cx| cx.notify()));
            }
            div().children(body)
        });
        Some(
            div()
                .absolute()
                // Below a dialog: the question before it is saved opens over it.
                .child(deferred(layer).with_priority(popup::CELL))
                .into_any_element(),
        )
    }

    fn cell_editor(&self, tab: TabId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = &Theme::of(cx);
        let c = theme.colors;
        let at = self.cell_bounds(tab, cx)?;
        let cell = self.editors.cell.as_ref()?;
        let table = self.table_of(tab, cell.way)?.read(cx).bounds();
        let (editor, _) = cell.editor.as_ref()?;
        let edit = self.front.firestore.writing.edit_at(&cell.spot)?;
        let field = inert(&cell.path.format()).0;
        let name = tr!(
            "{field} of {document}",
            field = field,
            document = short(edit.spot().id())
        );
        let changed = edit.is_unsaved();
        let save = Button::new("save-cell", tr!("Save…"))
            .kind(Kind::Primary)
            .height(Height::Compact)
            .shortcut(keys::shown(shortcuts::SAVE));
        let save = match super::not_saved(edit, &edit.seen()) {
            Some(reason) => save.disabled(reason),
            None => save.on_click(cx.listener(|this, _, window, cx| this.save_cell(window, cx))),
        };
        let cancel = Button::new("cancel-cell", tr!("Cancel"))
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.cancel_cell(window, cx)));
        let is_truth = matches!(editor.read(cx).draft(), Draft::Boolean(_));
        // Its cell in a list, which it lies over, says the name too.
        let named = self.list_in(tab, cell.way).and(cell.path.segments().last());
        let named = named.map(|name| short_name(name));
        let body = popup::panel(theme)
            .id("cell-editor")
            .key_context(keys::context(IN_CELL))
            .semantics(Role::Group, name, States::default())
            .described(tr!(
                "Enter shows what is saved. Escape leaves the value as it was."
            ))
            .occlude()
            .min_w(at.size.width)
            .w(gpui::px(theme.widths.details))
            .max_w_full()
            .p(theme.space.s)
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    this.cancel_cell(window, cx);
                }
            }))
            .children(named.map(|name| say(&name, Type::Caption, c.text_secondary, theme)))
            .child(
                div()
                    .w_full()
                    // Text fields say themselves when Enter was pressed in them.
                    .when(is_truth, |el| {
                        el.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "enter"
                                && !event.keystroke.modifiers.modified()
                                && !event.is_held
                            {
                                cx.stop_propagation();
                                this.save_cell(window, cx);
                            }
                        }))
                    })
                    .child(editor.clone()),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.s)
                    .child(save)
                    .child(cancel)
                    .when(changed, |el| {
                        el.child(say(
                            &super::not_all_saved(edit),
                            Type::Caption,
                            c.warning,
                            theme,
                        ))
                    }),
            );
        // Find goes on beside it: only a press on another cell leaves this one then.
        let (from, room) = if self.is_finding() {
            (table.origin, table.size)
        } else {
            (Point::default(), gpui::size(OUTSIDE, OUTSIDE))
        };
        let outside = div()
            .id("outside-cell")
            .w(room.width)
            .h(room.height)
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.leave_cell(window, cx);
                this.settle(window, cx);
            }));
        Some(
            div()
                .child(anchored().position(from).child(outside))
                .child(
                    anchored()
                        .snap_to_window_with_margin(theme.space.s)
                        .position(at.origin)
                        .child(body),
                )
                .into_any_element(),
        )
    }

    /// Why the value at `row` of a tree or of a list is not edited there; none where it is, or where
    /// the value is one that holds others.
    pub(in crate::app::firestore) fn why_not_in_place(
        &self,
        tab: TabId,
        way: Way,
        row: usize,
    ) -> Option<String> {
        let held = self.pane(tab)?.held(way)?;
        let holds = match held {
            Held::Nodes(nodes) => nodes.value(row).is_none() || nodes.open(row).is_some(),
            Held::Items(items) => items.value(row).is_none() || items.leads(row),
            Held::Documents(_) | Held::Lines(_) => true,
        };
        if holds {
            return None;
        }
        let Some(cell) = self.in_cell(tab, way, row, VALUE) else {
            return Some(if held.document(row).is_some_and(|(_, there)| there) {
                tr!("It is in an array. Edit the document to change it, or the array as a whole.")
            } else {
                tr!("The document was deleted, so its values cannot be edited.")
            });
        };
        let changing = self.front.firestore.writing.is_changing(&cell.spot);
        self.why_not_written(&cell.spot)
            .or_else(|| changing.then(|| tr!("A change of it is under way.")))
            .or_else(|| {
                (!cell.fits).then(|| {
                    tr!(
                        "This value is not typed in its cell. \u{201c}Edit the value\u{201d} in \
                         its menu opens the document at it."
                    )
                })
            })
    }

    /// Whether Enter in the active cell of `tab` edits it, for the menu that says so.
    pub(in crate::app::firestore) fn cell_offer(
        &self,
        tab: TabId,
        way: Way,
        (row, column): (usize, &str),
    ) -> Option<super::Offer> {
        let InCell { spot, .. } = self
            .in_cell(tab, way, row, column)
            .filter(|cell| cell.fits)?;
        let column = column.to_owned();
        let pointed = self.pointed(tab, way, row)?;
        Some(
            super::Deed::does(
                tr!("Edit the value"),
                Some(Icon::Pencil),
                move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    let Some(row) = this.found_with(&pointed, &column, window, cx) else {
                        return;
                    };
                    if !this.edit_cell(tab, way, (row, &column), window, cx) {
                        let said = tr!("The value cannot be edited in its cell now.");
                        this.say_briefly(said, window, cx);
                    }
                },
            )
            .unless(self.why_not_written(&spot))
            .into(),
        )
    }
}
