//! The sheet that copies the values of some columns (UX-217): of the rows that are selected, in the
//! columns that are checked, as CSV, JSON or JSON Lines, and each value once when that is wanted.

use std::collections::BTreeSet;
use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::copy::{
    Copied, columns_csv_with, columns_json, columns_json_lines,
};
use firecraft_ui_core::tokens::data::COLUMNS_LISTED;
use gpui::prelude::*;
use gpui::{AnyElement, Context, FocusHandle, ScrollHandle, Window, div};

use super::super::AppView;
use super::super::offers::Deed;
use super::super::parts::{id_of, say};
use super::columns::Sheet;
use crate::clipboard;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::components::popup::{Opener, list_height};
use crate::components::scroll::ScrollArea;
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

/// The cells of some columns as they are now, with the database that they are written for, or why
/// there are none, or none that can be written with their types when that is wanted.
type Source = Rc<dyn Fn(&AppView, &[String], bool) -> Result<(Copied, DatabaseName), String>>;

/// What the sheet is opened for.
#[derive(Clone)]
pub(super) struct Wanted {
    pub tab: TabId,
    /// How many rows.
    pub rows: usize,
    /// They are all that is loaded, and stand for everything (SEC-061).
    pub everything: bool,
    /// The names of the columns that are shown, and what they are called.
    pub all: Vec<(String, String)>,
    /// Those that are checked at first.
    pub chosen: Vec<String>,
    /// Why the values cannot be written with their types.
    pub untyped: Option<String>,
    pub source: Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Csv,
    Json,
    Lines,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Csv, Self::Json, Self::Lines];

    fn name(self) -> String {
        match self {
            Self::Csv => tr!("CSV"),
            Self::Json => tr!("JSON"),
            Self::Lines => tr!("JSON Lines"),
        }
    }
}

/// The sheet while it is open.
pub(in crate::app) struct Open {
    wanted: Wanted,
    chosen: BTreeSet<String>,
    kind: Kind,
    /// The types are written with the values.
    typed: bool,
    unique: bool,
    /// A value that a spreadsheet would run is kept from it (SEC-062).
    guarded: bool,
    /// The panel as a whole, inside of which the focus stays.
    place: FocusHandle,
    opener: Opener,
    scroll: ScrollHandle,
}

impl Open {
    /// The columns that are checked, in the order of the table.
    fn columns(&self) -> Vec<String> {
        let names = self.wanted.all.iter().map(|(name, _)| name);
        let chosen = names.filter(|name| self.chosen.contains(*name));
        chosen.cloned().collect()
    }

    fn is_typed(&self) -> bool {
        self.typed && self.wanted.untyped.is_none()
    }

    fn writes_types(&self) -> bool {
        self.kind != Kind::Csv && self.is_typed()
    }

    /// The text, of how many rows it holds the values, and how many rows it leaves out because they
    /// have none.
    fn write(&self, copied: Copied, this: &DatabaseName) -> (String, usize, usize) {
        let (copied, without) = match self.kind {
            // Each row has its line, which is empty for one without a value.
            Kind::Csv => (copied, 0),
            Kind::Json | Kind::Lines => copied.with_values(),
        };
        let copied = if self.unique {
            copied.unique(this)
        } else {
            copied
        };
        let text = match self.kind {
            Kind::Csv => columns_csv_with(&copied, this, self.guarded),
            Kind::Json => columns_json(&copied, this, self.is_typed()),
            Kind::Lines => columns_json_lines(&copied, this, self.is_typed()),
        };
        (text, copied.rows.len(), without)
    }
}

impl AppView {
    /// The entry that opens the sheet for `wanted`, called `label`.
    pub(super) fn copy_columns_offer(&self, label: String, wanted: Wanted) -> Deed {
        let hidden = self.hidden_from_copy(wanted.tab);
        let deed = Deed::does(label, Some(Icon::Columns2), move |this, window, cx| {
            this.open_copying(wanted.clone(), window, cx);
        });
        match hidden {
            Some(note) => deed.note(note),
            None => deed,
        }
    }

    fn open_copying(&mut self, wanted: Wanted, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_covered() {
            return;
        }
        let opener = Opener::remember(window, cx);
        let place = cx.focus_handle();
        window.focus(&place, cx);
        self.copying = Some(Open {
            chosen: {
                // What is copied is what the list shows as chosen.
                let listed = wanted.all.iter().take(COLUMNS_LISTED);
                let listed = listed.map(|(name, _)| name);
                let chosen = listed.filter(|name| wanted.chosen.contains(name));
                chosen.cloned().collect()
            },
            wanted,
            kind: Kind::Csv,
            typed: true,
            unique: false,
            guarded: true,
            place,
            opener,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    fn close_copying(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut open) = self.copying.take() {
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    /// Closes the sheet when its tab is not in front any more.
    pub(in crate::app) fn sync_copying(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.table_in_front().map(|(tab, _)| tab);
        if (self.copying.as_ref()).is_some_and(|open| Some(open.wanted.tab) != front) {
            self.close_copying(window, cx);
        }
    }

    fn copy_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.copying else {
            return;
        };
        let (tab, everything) = (open.wanted.tab, open.wanted.everything);
        let made = (open.wanted.source)(self, &open.columns(), open.writes_types());
        let made = made.map(|(copied, this)| open.write(copied, &this));
        // Judged now, since a page may have come after the sheet was opened.
        if everything && self.front.firestore.refuses_all(tab) {
            self.close_copying(window, cx);
            self.settle(window, cx);
            return;
        }
        let said = match made {
            Ok((_, 0, 1..)) => {
                tr!("None of the rows has a value in this column. Nothing was copied.")
            }
            Ok((text, rows, without)) => {
                clipboard::write(text, cx).detach();
                let mut said = vec![tr!(
                    one: "The values of {count} row were copied.",
                    other: "The values of {count} rows were copied.",
                    count = rows
                )];
                if without > 0 {
                    said.push(tr!(
                        one: "{count} row has no value in this column and was left out.",
                        other: "{count} rows have no value in this column and were left out.",
                        count = without
                    ));
                }
                said.join(" ")
            }
            Err(why) => why,
        };
        self.close_copying(window, cx);
        self.say_briefly(said, window, cx);
    }

    /// Changes something of the sheet.
    fn in_copying<T: 'static>(
        cx: &Context<Self>,
        change: impl Fn(&mut Open, T) + 'static,
    ) -> impl Fn(T, &mut Window, &mut gpui::App) + 'static {
        cx.processor(move |this: &mut Self, to: T, _, cx| {
            if let Some(open) = &mut this.copying {
                change(open, to);
            }
            cx.notify();
        })
    }

    /// What the form that is chosen does to the values.
    fn copying_notes(open: &Open) -> Vec<String> {
        let mut notes = Vec::new();
        match open.kind {
            Kind::Csv => {
                notes.push(tr!(
                    "CSV keeps no types: a number and its text look the same in it."
                ));
            }
            Kind::Json | Kind::Lines if !open.is_typed() => {
                notes.push(tr!("Plain JSON keeps no types."));
                notes.extend(open.wanted.untyped.clone());
            }
            Kind::Json | Kind::Lines => {}
        }
        notes
    }

    pub(in crate::app) fn copying_panel(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.copying.as_ref()?;
        let c = theme.colors;
        let title = tr!(
            one: "Copy columns of {count} row",
            other: "Copy columns of {count} rows",
            count = open.wanted.rows
        );
        let mut list = div().w_full().flex().flex_col();
        for (name, label) in open.wanted.all.iter().take(COLUMNS_LISTED) {
            let chosen = open.chosen.contains(name);
            let named = name.clone();
            let toggle = Toggle::checkbox(id_of("column-copied", name), label.clone(), chosen)
                .on_change(Self::in_copying(cx, move |open: &mut Open, on: bool| {
                    if on {
                        open.chosen.insert(named.clone());
                    } else {
                        open.chosen.remove(&named);
                    }
                }));
            list = list.child(div().w_full().px(theme.space.m).child(toggle));
        }
        let left = open.wanted.all.len().saturating_sub(COLUMNS_LISTED);
        let more = (left > 0).then(|| {
            tr!(
                one: "{count} more column is not listed. Take its cells as a block to copy it.",
                other: "{count} more columns are not listed. Take their cells as a block to copy \
                        them.",
                count = left
            )
        });
        let kinds = Kind::ALL.map(|kind| Item::new(format!("{kind:?}"), kind.name()));
        let at = Kind::ALL.iter().position(|kind| *kind == open.kind);
        let kinds = Choice::segments("copy-as", tr!("Copy as"), kinds.into(), at.unwrap_or(0))
            .on_choose(Self::in_copying(cx, |open: &mut Open, at: usize| {
                if let Some(kind) = Kind::ALL.get(at) {
                    open.kind = *kind;
                }
            }));
        let form = if open.kind == Kind::Csv {
            let label = tr!("Change values that a spreadsheet would run as a formula");
            Toggle::checkbox("copy-guarded", label, open.guarded)
                .on_change(Self::in_copying(cx, |open: &mut Open, on| {
                    open.guarded = on
                }))
        } else {
            let label = tr!("With their types, as Typed JSON");
            let toggle = Toggle::checkbox("copy-typed", label, open.is_typed());
            match &open.wanted.untyped {
                Some(why) => toggle.disabled(why.clone()),
                None => {
                    toggle.on_change(Self::in_copying(cx, |open: &mut Open, on| open.typed = on))
                }
            }
        };
        let unique = Toggle::checkbox("copy-unique", tr!("Only unique values"), open.unique)
            .on_change(Self::in_copying(cx, |open: &mut Open, on| open.unique = on));
        let several = open.unique && open.chosen.len() > 1;
        let notes = Self::copying_notes(open).into_iter();
        let notes = notes.chain(
            several.then(|| tr!("Rows that are the same in all of these columns are copied once.")),
        );
        let notes = notes
            .chain(self.hidden_from_copy(open.wanted.tab))
            .chain(more);
        let notes: Vec<_> = notes
            .map(|note| say(&note, Type::Caption, c.text_secondary, theme))
            .collect();
        let copy = Button::new("copy-columns", tr!("Copy"))
            .kind(Look::Primary)
            .icon(Icon::Copy);
        let copy = if open.chosen.is_empty() {
            copy.disabled(tr!("No column is chosen."))
        } else {
            copy.on_click(cx.listener(|this, _, window, cx| this.copy_columns(window, cx)))
        };
        let close = Button::icon_only("close-copying", Icon::X, tr!("Close"))
            .kind(Look::Quiet)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.close_copying(window, cx)));
        let head = Sheet {
            ids: ["copying-panel", "outside-copying"],
            title: &title,
            place: &open.place,
            shut: Self::close_copying,
        };
        let names = [
            tr!("Columns to copy").into(),
            tr!("Columns to copy, across").into(),
        ];
        let content = div()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .max_h(list_height(theme, window))
                    .child(
                        ScrollArea::new("copying-scroll", names, list)
                            .handle(open.scroll.clone())
                            .down_only(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(theme.space.s)
                    .px(theme.space.m)
                    .child(kinds)
                    .child(form)
                    .child(unique)
                    .children(notes)
                    .child(copy),
            );
        Some(self.sheet(&head, close, content, theme, window, cx))
    }
}
