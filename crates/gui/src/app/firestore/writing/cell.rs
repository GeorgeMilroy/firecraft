//! A value edited in its cell of the table (FS-095, UX-105). It is an edit of the document as any
//! other: what is typed is in its drafts, and saving it shows first what is sent. The cell is
//! only another place to type it in, over the table and at its active cell.

use firecraft_i18n::tr;
use firecraft_model::firestore::FieldPath;
use firecraft_ui_core::app::front::firestore::collection::DataView;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::writing::WriteDeed;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::editors::Draft;
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::shortcuts;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, Focusable as _, KeyDownEvent, Point, Role, Subscription, Window,
    anchored, deferred, div,
};

use super::super::super::AppView;
use super::super::super::parts::{say, short};
use super::super::panes::{Held, Surface, Way};
use crate::components::button::{Button, Height, Kind};
use crate::components::editor::{Allowed, Changed, Entered, ValueEditor};
use crate::components::fields::not_for_a_field;
use crate::components::popup;
use crate::components::table::Table;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::{OUTSIDE, Theme};

/// The cell that is being edited.
pub(super) struct CellEdit {
    tab: TabId,
    spot: Spot,
    path: FieldPath,
    /// Once the document was read whole.
    editor: Option<(Entity<ValueEditor>, [Subscription; 2])>,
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
        let Some(spot) = self.document_at(tab, Way::Table, row) else {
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
        if writing.edit_at(&spot).is_some() {
            // What was typed before is in its editor, and this goes on there.
            self.edit_document(tab, spot, window, cx);
            return true;
        }
        self.editors.cell = Some(CellEdit {
            tab,
            spot: spot.clone(),
            path,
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

    /// Whether the document of the cell is still the one at the active cell of the table in front.
    fn shows_cell(&self, cell: &CellEdit, cx: &Context<Self>) -> bool {
        let front = self.front.firestore_tab().map(|(tab, _)| tab);
        let table = self.table_of(cell.tab).map(|table| table.read(cx).active());
        let view = self.front.firestore.collection(cell.tab);
        front == Some(cell.tab)
            && view.is_some_and(|collection| collection.looks.view == DataView::Table)
            && table
                .and_then(|active| self.document_at(cell.tab, Way::Table, active.row?))
                .as_ref()
                == Some(&cell.spot)
    }

    /// Makes the editor in the cell once the document was read, and closes it when its edit is no
    /// longer there to be typed in or the table shows something else.
    pub(super) fn sync_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = &self.editors.cell else {
            return;
        };
        let writing = &self.front.firestore.writing;
        let shown = self.shows_cell(cell, cx);
        let Some(edit) = writing.edit_at(&cell.spot) else {
            if !shown || !writing.is_opening(&cell.spot) {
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
        if !shown {
            self.leave_cell(window, cx);
            return;
        }
        if cell.editor.is_some() {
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

    /// The editor over the active cell of `tab`.
    pub(in crate::app::firestore) fn cell_layer(
        &self,
        tab: TabId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = theme.colors;
        let cell = self.editors.cell.as_ref().filter(|cell| cell.tab == tab)?;
        let (editor, _) = cell.editor.as_ref()?;
        let edit = self.front.firestore.writing.edit_at(&cell.spot)?;
        let at = self.table_of(tab)?.read(cx).active_bounds();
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
        let outside = div()
            .id("outside-cell")
            .size(OUTSIDE)
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.leave_cell(window, cx);
                this.settle(window, cx);
            }));
        Some(
            deferred(
                div()
                    .child(anchored().position(Point::default()).child(outside))
                    .child(
                        anchored()
                            .snap_to_window_with_margin(theme.space.s)
                            .position(at.origin)
                            .child(body),
                    ),
            )
            // Below a dialog: the question before it is saved opens over it.
            .with_priority(popup::CELL)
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
        Some(
            super::Deed::does(
                tr!("Edit the value"),
                Some(crate::icons::Icon::Pencil),
                move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    this.edit_cell(tab, row, &column, window, cx);
                },
            )
            .unless(self.why_not_written(&spot))
            .into(),
        )
    }
}
