//! The block of cells that is taken in a table (UX-105), and the forms that cells are copied in: the
//! same for the documents of one collection and for those of several targets.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::copy::{
    Copied, columns_csv, columns_json, tab_separated, typed_rows,
};
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::dates::number;
use firecraft_ui_core::shortcuts;
use gpui::{App, Entity};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::panes::Surface;
use super::several::TARGET;
use crate::components::table::{Block, Table};
use crate::icons::Icon;
use crate::keys;

/// The forms that cells are copied in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Form {
    Tabs,
    Typed,
    Plain,
    Csv,
}

impl Form {
    /// Whether the text says of which type each value is, so that it is read back as it was.
    pub(super) const fn is_typed(self) -> bool {
        matches!(self, Self::Typed)
    }

    /// `copied` in this form, of rows of the database `this`.
    pub(super) fn write(self, copied: &Copied, this: &DatabaseName) -> String {
        match self {
            Self::Tabs => tab_separated(copied, this),
            Self::Typed => typed_rows(copied, this),
            Self::Plain => columns_json(copied, this, false),
            Self::Csv => columns_csv(copied, this),
        }
    }
}

/// The cells of a block: its rows by their places, and its columns by their names.
#[derive(Clone)]
pub(super) struct Cells {
    pub rows: BTreeSet<usize>,
    pub columns: Vec<String>,
}

#[cfg(feature = "probe")]
thread_local! {
    static COLLECTED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How often the cells of a block were collected in this thread. A test holds that drawing a frame
/// does not do it: a block may be of every row that is loaded.
#[cfg(feature = "probe")]
#[must_use]
pub fn blocks_collected() -> u64 {
    COLLECTED.with(std::cell::Cell::get)
}

/// How large `block` is, in words.
pub(super) fn cells_words(block: Block) -> String {
    let (rows, columns) = block.size();
    tr!(
        "{rows} × {columns} cells",
        rows = number(rows),
        columns = number(columns)
    )
}

/// The selected rows whose documents were deleted since, counted once for each selection and each
/// change of the rows, since the foot is drawn with every frame.
#[derive(Default)]
pub(in crate::app) struct SelectedGone(RefCell<Option<Gone>>);

/// How many of the rows that were `selected` in a tab, with its rows at a revision, are deleted.
struct Gone {
    at: (TabId, u64),
    selected: Arc<BTreeSet<usize>>,
    count: usize,
}

impl SelectedGone {
    fn count(
        &self,
        at: (TabId, u64),
        selected: &Arc<BTreeSet<usize>>,
        is_gone: impl Fn(usize) -> bool,
    ) -> usize {
        let mut known = self.0.borrow_mut();
        let same = |it: &&Gone| it.at == at && Arc::ptr_eq(&it.selected, selected);
        if let Some(known) = known.as_ref().filter(same) {
            return known.count;
        }
        let count = selected.iter().filter(|row| is_gone(**row)).count();
        *known = Some(Gone {
            at,
            selected: Arc::clone(selected),
            count,
        });
        count
    }
}

impl AppView {
    /// How many rows are `selected` in `tab`, whose rows are at `revision`, when they are several:
    /// with how many of them hold no document any more, which nothing is done with (FS-205).
    /// `is_gone` says that of a row; none when no row is one.
    pub(super) fn selected_words(
        &self,
        at: (TabId, u64),
        selected: &Arc<BTreeSet<usize>>,
        is_gone: Option<impl Fn(usize) -> bool>,
    ) -> Option<String> {
        let count = selected.len();
        let said = (count > 1)
            .then(|| tr!(one: "{count} selected", other: "{count} selected", count = count))?;
        let gone = is_gone.map_or(0, |is_gone| self.selected_gone.count(at, selected, is_gone));
        Some(if gone == 0 {
            said
        } else {
            tr!(
                "{selected}, {number} of them deleted",
                selected = said,
                number = number(gone)
            )
        })
    }

    /// The table of documents that `tab` shows: its own, or that of the panel in use. None in a view
    /// that is another.
    pub(super) fn table_shown(&self, tab: TabId) -> Option<&Entity<Table>> {
        if self.is_result(tab) {
            return self.result_table(tab);
        }
        let way = self.current_way(tab)?;
        self.table_place(tab, way)?;
        match self.pane(tab)?.surface(way)? {
            Surface::Grid(table) => Some(table),
            Surface::Cards(_) => None,
        }
    }

    /// The block of cells that is taken in the table shown in `tab`; none while it is one cell
    /// alone. This looks at none of its cells, so that every frame can ask it.
    pub(super) fn block_taken(&self, tab: TabId, cx: &App) -> Option<Block> {
        self.table_shown(tab)?.read(cx).block()
    }

    /// The same with its cells, for what is done with them.
    pub(super) fn block_in(&self, tab: TabId, cx: &App) -> Option<(Block, Cells)> {
        #[cfg(feature = "probe")]
        COLLECTED.with(|count| count.set(count.get().saturating_add(1)));
        let table = self.table_shown(tab)?.read(cx);
        let block = table.block()?;
        let columns = table.columns_in(&block).into_iter().map(String::from);
        let cells = Cells {
            rows: block.rows().collect(),
            columns: columns.collect(),
        };
        Some((block, cells))
    }

    /// The same, where `row` is one of its rows.
    pub(super) fn block_around(&self, tab: TabId, row: usize, cx: &App) -> Option<(Block, Cells)> {
        let block = self.block_in(tab, cx);
        block.filter(|(_, cells)| cells.rows.contains(&row))
    }

    /// The names of the columns that are shown in `tab`, with what each is called.
    pub(super) fn named_columns(&self, tab: TabId) -> Vec<(String, String)> {
        let Some(laid) = self.front.firestore.laid_in_use(tab) else {
            return Vec::new();
        };
        let columns = laid.shown_columns().iter();
        columns
            .map(|column| (column.name(), laid.label(column)))
            .collect()
    }

    /// The column of `tab` with this name, with what its header says of it.
    fn column_of<'a>(&'a self, tab: TabId, name: &str) -> Option<(&'a ColumnKey, String)> {
        let laid = self.front.firestore.laid_in_use(tab)?;
        let column = laid.columns().iter().find(|it| it.name() == name)?;
        Some((&column.key, laid.label(column)))
    }

    /// What the column with this name is called, as its header says it.
    pub(super) fn called(&self, tab: TabId, name: &str) -> String {
        if self.is_result(tab) && name == TARGET {
            return tr!("Target");
        }
        let known = self.column_of(tab, name).map(|(_, label)| label);
        known.unwrap_or_else(|| inert(name).0)
    }

    /// Why a cell of the column with this name, which has no value in it, is not used. What is
    /// known about a document besides its fields is no field that it could lack.
    pub(super) fn no_value(&self, tab: TabId, name: &str) -> String {
        match self.column_of(tab, name) {
            Some((ColumnKey::Metadata(_), _)) => tr!("This is not known of the document."),
            _ => tr!("The document does not have this field."),
        }
    }

    /// What the menus offer for the block of cells in `tab` where `row` is one of its rows. `copy`
    /// makes what copies it, and `part` says why it is not copied with its types.
    pub(super) fn block_offers<A>(
        &self,
        tab: TabId,
        row: usize,
        copy: impl Fn(Cells, Form) -> A,
        part: impl Fn(&Cells) -> Option<String>,
        cx: &App,
    ) -> Vec<Offer>
    where
        A: Fn(&mut Self, &mut gpui::Window, &mut gpui::Context<Self>) + 'static,
    {
        let Some((block, cells)) = self.block_around(tab, row, cx) else {
            return Vec::new();
        };
        let size = cells_words(block);
        let part = part(&cells);
        let tabs = Deed::does(
            tr!("Copy {cells}", cells = size.as_str()),
            Some(Icon::Copy),
            copy(cells.clone(), Form::Tabs),
        );
        let typed = Deed::does(
            tr!("Copy {cells} as Typed JSON", cells = size),
            Some(Icon::Braces),
            copy(cells, Form::Typed),
        )
        .unless(part);
        vec![
            tabs.shortcut(Some(keys::shown(shortcuts::COPY))).into(),
            typed.shortcut(Some(self.copy_json_keys())).into(),
            Offer::Line,
        ]
    }
}
