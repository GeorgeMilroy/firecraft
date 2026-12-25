//! A value edited in its cell of the table (FS-095, UX-105). It is an edit of the document as any
//! other: what is typed is in its drafts, and saving it shows first what is sent. The cell is
//! only another place to type it in, over the cell that shows it and over no other: where that
//! cell is not in view, a line says what is being edited and leads back to it.

use std::cell::Cell;

use firecraft_i18n::tr;
use firecraft_model::firestore::FieldPath;
use firecraft_ui_core::app::front::firestore::collection::Sighting;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::writing::WriteDeed;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::editors::Draft;
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::shortcuts;
use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, Entity, Focusable as _, KeyDownEvent, Pixels, Point, Role,
    Subscription, Window, anchored, container_query, deferred, div,
};

use super::super::super::AppView;
use super::super::super::parts::{say, short, short_name};
use super::super::panes::{Held, Seen, Surface, Way};
use super::super::tab::strip;
use crate::components::button::{Button, Height, Kind};
use crate::components::editor::{Allowed, Changed, Entered, ValueEditor};
use crate::components::field::Breaks;
use crate::components::fields::not_for_a_field;
use crate::components::popup;
use crate::components::table::{Place, Table};
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::{OUTSIDE, Theme};

/// The cell that is being edited.
pub(super) struct CellEdit {
    tab: TabId,
    spot: Spot,
    path: FieldPath,
    /// Where its document was among the rows when it was looked for.
    seen: Cell<Sighting>,
    /// Its cell, and what the table showed when it was looked for; none while it has none.
    placed: Option<(Seen, Option<Place>)>,
    /// Once the document was read whole.
    editor: Option<(Entity<ValueEditor>, [Subscription; 2])>,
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

impl AppView {
    pub(super) fn table_of(&self, tab: TabId) -> Option<&Entity<Table>> {
        match self.pane(tab)?.surface(Way::Table)? {
            Surface::Grid(table) => Some(table),
            Surface::Cards(_) => None,
        }
    }

    /// Edits the value at `row` and `column` in its cell. Whether it can be edited there.
    pub(in crate::app::firestore) fn edit_cell(
        &mut self,
        tab: TabId,
        row: usize,
        column: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(Held::Documents(documents)) =
            self.pane(tab).and_then(|pane| pane.held(Way::Table))
        else {
            return false;
        };
        let Some(ColumnKey::Field(path)) = documents.key(column).cloned() else {
            return false;
        };
        let Some(value) = documents.value(row, column) else {
            return false;
        };
        // What a deleted document still shows is not edited.
        let missing = documents
            .row(row)
            .is_none_or(|(at, _)| documents.is_missing(at));
        let Some(spot) = self.document_at(tab, Way::Table, row).filter(|_| !missing) else {
            return false;
        };
        let writing = &self.front.firestore.writing;
        let this = documents.this();
        if !fits(&Draft::of(&value, this))
            || self.why_not_written(&spot).is_some()
            || writing.is_changing(&spot)
        {
            return false;
        }
        if let Some(cell) = &self.editors.cell {
            if cell.tab == tab && cell.spot == spot && cell.path == path {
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
        self.editors.cell = Some(CellEdit {
            tab,
            spot: spot.clone(),
            path,
            seen: Cell::default(),
            placed: None,
            editor: None,
        });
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

    /// Whether the table of the cell is the one in front.
    fn has_table(&self, cell: &CellEdit) -> bool {
        let front = self.front.firestore_tab().map(|(tab, _)| tab);
        front == Some(cell.tab) && self.current_way(cell.tab) == Some(Way::Table)
    }

    /// The cell that shows the value, wherever its row and its column are now.
    fn place_of(&self, cell: &CellEdit) -> Option<Place> {
        let collection = self.front.firestore.collection(cell.tab)?;
        let mut seen = cell.seen.get();
        let row = collection.place_of(&cell.spot, &mut seen);
        cell.seen.set(seen);
        let row = row?;
        let mut columns = collection.laid().shown_columns().iter();
        let column = columns.position(|column| column.key.field() == Some(&cell.path))?;
        Some(Place {
            row: Some(row),
            column,
        })
    }

    /// Makes the editor in the cell once the document was read, and closes it when its edit is no
    /// longer there to be typed in. What was typed stays with its cell while the table is there,
    /// whichever cell is active and wherever the rows and columns go.
    pub(super) fn sync_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = &self.editors.cell else {
            return;
        };
        let tab = cell.tab;
        let there = self.has_table(cell);
        let seen = self.pane(tab).and_then(|pane| pane.seen(Way::Table));
        let known = cell.placed.as_ref();
        let mut moved = false;
        if known.map(|(seen, _)| seen) != seen {
            let placed = seen.cloned().map(|seen| (seen, self.place_of(cell)));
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
        let active = self.table_of(tab).map(|table| table.read(cx).active());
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
            self.editors.from_cell = Some((edit.number, cell.tab));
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
                && let Some(table) = self.table_of(tab)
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
        let front = self.front.firestore_tab().map(|(tab, _)| tab);
        if self.dialog.is_none()
            && front == Some(cell.tab)
            && let Some(table) = self.table_of(cell.tab)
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
        let (tab, spot) = (cell.tab, cell.spot.clone());
        if let Some(place) = cell.place()
            && let Some((editor, _)) = &cell.editor
            && let Some(table) = self.table_of(tab)
        {
            table.update(cx, |table, cx| table.go_to(place, cx));
            editor.focus_handle(cx).focus(window, cx);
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

    /// Gives the focus to the editor in the cell of `tab` when it is in view. Whether it did.
    pub(in crate::app::firestore) fn focus_cell(
        &self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cell = self.editors.cell.as_ref().filter(|cell| cell.tab == tab);
        let editor = cell.and_then(|cell| cell.editor.as_ref());
        match editor.filter(|_| self.cell_bounds(tab, cx).is_some()) {
            Some((editor, _)) => {
                editor.focus_handle(cx).focus(window, cx);
                true
            }
            None => false,
        }
    }

    /// Where the cell that is edited in `tab` is in the window, as far as it is in view.
    fn cell_bounds(&self, tab: TabId, cx: &Context<Self>) -> Option<Bounds<Pixels>> {
        let cell = self.editors.cell.as_ref().filter(|cell| cell.tab == tab)?;
        let place = cell.place()?;
        let table = self.table_of(tab)?.read(cx);
        table.cell_bounds(place.row?, place.column)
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
        } else {
            tr!(
                "You are editing {field} of {document}, which has no cell in the table now.",
                field = field,
                document = document
            )
        };
        Some(
            strip("edited-cell", theme)
                .border_t(theme.hairline)
                .child(say(&said, Type::Caption, theme.colors.warning, theme))
                .child(
                    Button::new(
                        "to-edited-cell",
                        tr!("Go on editing {document}", document = document),
                    )
                    .shown(tr!("Go on editing"))
                    .icon(Icon::Pencil)
                    .height(Height::Compact)
                    .fits()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.go_to_cell(window, cx);
                        this.settle(window, cx);
                    })),
                )
                .into_any_element(),
        )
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
            if body.is_none() != said {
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
        let table = self.table_of(tab)?.read(cx).bounds();
        let cell = self.editors.cell.as_ref()?;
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
        let save = match super::not_saved(edit, &edit.verdict()) {
            Some(reason) => save.disabled(reason),
            None => save.on_click(cx.listener(|this, _, window, cx| this.save_cell(window, cx))),
        };
        let cancel = Button::new("cancel-cell", tr!("Cancel"))
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.cancel_cell(window, cx)));
        let is_truth = matches!(editor.read(cx).draft(), Draft::Boolean(_));
        let body = popup::panel(theme)
            .id("cell-editor")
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

    /// Whether Enter in the active cell of `tab` edits it, for the menu that says so.
    pub(in crate::app::firestore) fn cell_offer(
        &self,
        tab: TabId,
        row: usize,
        column: &str,
    ) -> Option<super::Offer> {
        let Held::Documents(documents) = self.pane(tab)?.held(Way::Table)? else {
            return None;
        };
        let Some(ColumnKey::Field(_)) = documents.key(column) else {
            return None;
        };
        let value = documents.value(row, column)?;
        let spot = self.document_at(tab, Way::Table, row)?;
        if !fits(&Draft::of(&value, documents.this())) {
            return None;
        }
        let column = column.to_owned();
        let pointed = self.pointed(tab, Way::Table, row)?;
        Some(
            super::Deed::does(
                tr!("Edit the value"),
                Some(Icon::Pencil),
                move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    let Some(row) = this.found_with(&pointed, &column, window, cx) else {
                        return;
                    };
                    if !this.edit_cell(tab, row, &column, window, cx) {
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
