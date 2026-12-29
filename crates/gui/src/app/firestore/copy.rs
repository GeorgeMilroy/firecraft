//! What is copied from the views of Firestore, and the menus that offer it (UX-105, UX-217).
//! Everything copied goes through the clipboard's port, and only when the user asks (SEC-033).

use std::collections::BTreeSet;
use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::{FieldPath, Value};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::{
    Collection, PanelText, Sort, TableView,
};
use firecraft_ui_core::app::front::firestore::many::{Among, Doing, Wish};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::writing::WriteDeed;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::copy::Copied;
use firecraft_ui_core::data_views::json::{fields_text, plain_fields_text};
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::data_views::rows::SortKey;
use firecraft_ui_core::data_views::value;
use firecraft_ui_core::shortcuts;
use gpui::{App, Context, Focusable as _, Pixels, Point, Window};

use super::super::AppView;
use super::super::offers::{Deed, Does, Offer, about, with_keys};
use super::super::parts::{short, short_name};
use super::columns_copied::Wanted;
use super::copying::{Cells, Form};
use super::meant::Meant;
use super::panes::{Held, Pointed, Surface, Way, copied_name};
use super::show::{Nodes, VALUE, copied};
use super::tree_copied::{column_in_part_words, in_part_words, value_in_part_words};
use crate::clipboard;
use crate::components::menu::Place;
use crate::components::table::Rows as _;
use crate::icons::Icon;
use crate::keys;

/// An entry that copies `text`.
pub(super) fn copy_text(label: String, text: String) -> Offer {
    Deed::does(label, Some(Icon::Copy), move |_, _, cx| {
        clipboard::write(text.clone(), cx).detach();
    })
    .into()
}

/// An entry that asks about opening the web address that `value` is (SEC-032).
fn link_offer(value: &Value) -> Option<Offer> {
    let Value::String(text) = value else {
        return None;
    };
    let too_long = value::is_long_link(text).then(value::long_link_words);
    let asks = match value::link(text) {
        Some(address) => vec![Action::OpenLink(address.to_owned())],
        None if too_long.is_some() => Vec::new(),
        None => return None,
    };
    let opens = Deed::new(tr!("Open the web address…"), Some(Icon::ExternalLink), asks);
    Some(opens.unless(too_long).into())
}

/// An entry that copies what `text` gives once it is chosen: writing it may take long, and the
/// palette makes its entries at every key.
pub(super) fn copy_made(
    label: String,
    icon: Icon,
    text: impl Fn(&AppView) -> Option<String> + 'static,
) -> Deed {
    Deed::does(label, Some(icon), move |this, window, cx| {
        if let Some(text) = text(this) {
            clipboard::write(text, cx).detach();
        } else {
            let said = tr!("It is not shown any more, so nothing was done.");
            this.say_briefly(said, window, cx);
        }
    })
}

impl AppView {
    pub(super) fn copy_json_keys(&self) -> String {
        keys::shown(self.copy_json_shortcut())
    }

    pub(in crate::app) fn copy_json_shortcut(&self) -> firecraft_ui_core::keys::Shortcut {
        if self.is_web() {
            shortcuts::COPY_JSON_WEB
        } else {
            shortcuts::COPY_JSON
        }
    }

    /// The tab in front, when its table, tree or text has the focus.
    pub(in crate::app) fn tab_with_focused_data(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<TabId> {
        let (tab, _) = self.front.firestore_tab()?;
        let surface = self.pane(tab)?.surface(self.current_way(tab)?)?;
        let Surface::Grid(table) = surface else {
            return None;
        };
        table.focus_handle(cx).is_focused(window).then_some(tab)
    }

    pub(in crate::app) fn is_web(&self) -> bool {
        self.front.platform == firecraft_ports::PlatformKind::Web
    }

    /// The names of the `columns` that are copied, or of all that are shown.
    fn names_copied(&self, tab: TabId, columns: Option<&[String]>) -> Option<Vec<String>> {
        if let Some(columns) = columns {
            return Some(columns.to_vec());
        }
        let shown = self.front.firestore.laid_in_use(tab)?.shown_columns();
        Some(shown.iter().map(|column| column.name()).collect())
    }

    /// Why the cells at `rows` in `columns`, or in all that are shown, are not copied as Typed
    /// JSON: in one of them stands a field of which only a part was read. One of a field that was
    /// asked for itself is whole, wherever that field is.
    fn why_not_typed(
        &self,
        tab: TabId,
        way: Way,
        rows: impl IntoIterator<Item = usize> + Clone,
        columns: Option<&[String]>,
    ) -> Option<String> {
        let Held::Documents(documents) = self.pane(tab)?.held(way)? else {
            return None;
        };
        let state = &self.front.firestore;
        let is_in_part = |name: &String| {
            let Some(ColumnKey::Field(path)) = documents.key(name) else {
                return false;
            };
            // The rows of a table were all read by one query.
            let has_it = |row: &usize| documents.value(*row, name).is_some();
            state.asks_below(tab, path)
                && rows
                    .clone()
                    .into_iter()
                    .find(has_it)
                    .is_some_and(|row| self.is_in_part(tab, way, row))
        };
        let names = self.names_copied(tab, columns)?;
        let name = names.iter().find(|name| is_in_part(name))?;
        Some(column_in_part_words(&self.called(tab, name)))
    }

    /// The cells of the documents at `rows`, in the columns in view order; in `columns` alone
    /// when they are given.
    fn cells(
        &self,
        tab: TabId,
        way: Way,
        rows: &[usize],
        columns: Option<&[String]>,
    ) -> Option<Copied> {
        let Held::Documents(documents) = self.pane(tab)?.held(way)? else {
            return None;
        };
        let names = self.names_copied(tab, columns)?;
        Some(Copied {
            headers: names
                .iter()
                .map(|name| copied_name(name, documents))
                .collect(),
            rows: rows
                .iter()
                .map(|row| {
                    names
                        .iter()
                        .map(|name| documents.value(*row, name))
                        .collect()
                })
                .collect(),
        })
    }

    /// Copies whole rows, unless they stand for everything and not everything could be read
    /// (SEC-061): judged now, since a page may have come after the menu opened. They are the
    /// `rows` that were shown then, wherever they are, or none is copied.
    fn write_rows(
        &mut self,
        pointed: &Pointed,
        rows: &BTreeSet<usize>,
        everything: bool,
        form: Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (tab, way) = (pointed.tab, pointed.way);
        if everything && self.front.firestore.refuses_all(tab) {
            self.settle(window, cx);
        } else if let Some(rows) = self.places_now(pointed, rows) {
            self.write_block(tab, way, &rows, None, form, window, cx);
        } else {
            let said = tr!("Not all of these rows are shown any more, so nothing was copied.");
            self.say_briefly(said, window, cx);
        }
    }

    /// Whether it copied them.
    #[allow(clippy::too_many_arguments, reason = "what is copied, and where it is")]
    fn write_block(
        &self,
        tab: TabId,
        way: Way,
        rows: &[usize],
        columns: Option<&[String]>,
        form: Form,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let part = form
            .is_typed()
            .then(|| self.why_not_typed(tab, way, rows.iter().copied(), columns));
        if let Some(why) = part.flatten() {
            self.say_briefly(why, window, cx);
            return false;
        }
        let (Some(cells), Some(collection)) = (
            self.cells(tab, way, rows, columns),
            self.front.firestore.collection(tab),
        ) else {
            return false;
        };
        clipboard::write(form.write(&cells, collection.this()), cx).detach();
        true
    }

    /// The copy of the keyboard: the block of cells, the active cell, or every column of the
    /// selected rows when they are several (UX-105). In a text it is the selected lines. What was selected all at once,
    /// and the folded line that holds a whole text, stand for everything (SEC-061).
    pub(in crate::app) fn copy_shown(
        &mut self,
        tab: TabId,
        typed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let way = self.current_way(tab);
        if let Some(why) = way.and_then(|way| self.why_not_copied(tab, way, cx)) {
            self.front.firestore.tell(why);
            self.settle(window, cx);
            return;
        }
        if let Some((way, (_, Cells { rows, columns }))) =
            self.current_way(tab).zip(self.block_in(tab, cx))
        {
            let form = if typed { Form::Typed } else { Form::Tabs };
            let rows: Vec<usize> = rows.into_iter().collect();
            self.write_block(tab, way, &rows, Some(&columns), form, window, cx);
            return;
        }
        let Some((way, pane)) = self.current_way(tab).zip(self.pane(tab)) else {
            return;
        };
        let (Some(Surface::Grid(table)), Some(held)) = (pane.surface(way), pane.held(way)) else {
            return;
        };
        let table = table.read(cx);
        let selected: Vec<usize> = table.selected_places().into_iter().collect();
        let active = table.active();
        let column = table
            .columns()
            .get(active.column)
            .map(|column| column.name().to_owned())
            .unwrap_or_default();
        let several = selected.len() > 1;
        let rows = if several {
            selected
        } else {
            active.row.into_iter().collect()
        };
        if rows.is_empty() {
            return;
        }
        match held {
            Held::Documents(_) => {
                let form = if typed { Form::Typed } else { Form::Tabs };
                let column = (!several).then_some(column);
                let column = column.as_ref().map(std::slice::from_ref);
                if self.write_block(tab, way, &rows, column, form, window, cx)
                    && several
                    && let Some(note) = self.hidden_from_copy(tab)
                {
                    self.say_briefly(note, window, cx);
                }
            }
            Held::Nodes(nodes) => {
                self.copy_nodes((tab, way), nodes, &rows, &column, typed, window, cx);
            }
            Held::Items(items) => {
                let (Some(this), Some(row)) = (self.this_of(tab), rows.first()) else {
                    return;
                };
                if typed {
                    self.copy_line_typed((tab, way), held, *row, window, cx);
                    return;
                }
                let text = match items.value(*row) {
                    Some(value) => copied(Some(value), &self.showing(&this)),
                    // The line of a collection group shows the path, by which it is told from others.
                    None => match self.document_at(tab, way, *row) {
                        Some(spot) if items.is_document(*row) => spot.id().to_owned(),
                        _ => items.raw_name(*row),
                    },
                };
                clipboard::write(text, cx).detach();
            }
            Held::Lines(lines) => {
                let text: Vec<String> = rows.iter().map(|row| lines.text(*row)).collect();
                clipboard::write(text.join("\n"), cx).detach();
            }
        }
    }

    /// Whether the copy of the keyboard would take everything that the view `way` of `tab` shows.
    pub(super) fn shows_all_selected(&self, tab: TabId, way: Way, cx: &App) -> bool {
        let Some(pane) = self.pane(tab) else {
            return false;
        };
        let Some(Surface::Grid(table)) = pane.surface(way) else {
            return false;
        };
        let table = table.read(cx);
        if table.is_all_selected() {
            return true;
        }
        let Some(Held::Lines(lines)) = pane.held(way) else {
            return false;
        };
        let holds_all = |row: usize| lines.opens_all(row) && lines.open(row) == Some(false);
        if table.selected().len() > 1 {
            table.selected_places().into_iter().any(holds_all)
        } else {
            table.active().row.is_some_and(holds_all)
        }
    }

    pub(super) fn this_of(&self, tab: TabId) -> Option<firecraft_model::firestore::DatabaseName> {
        let state = &self.front.firestore;
        state
            .collection(tab)
            .map(|collection| collection.this().clone())
            .or_else(|| Some(state.document(tab)?.this().clone()))
    }

    /// The menu of a cell, a node, a line or, without a row, of a column's header.
    #[allow(clippy::too_many_arguments, reason = "where the menu is asked for")]
    pub(super) fn data_menu(
        &mut self,
        tab: TabId,
        way: Way,
        row: Option<usize>,
        column: &str,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let meant = row.and_then(|row| self.meant(tab, Some(row), cx));
        let deletes = row.and_then(|row| self.deletes(tab, way, row, meant.as_ref(), cx).ok());
        let offers = match row {
            Some(row) => self.row_offers(tab, way, (row, column), meant, cx),
            None if matches!(way, Way::Table | Way::Panel(_)) => {
                self.header_offers(tab, column, cx)
            }
            None => Vec::new(),
        };
        if offers.is_empty() {
            return;
        }
        let mut keys = deletes.map_or_else(Vec::new, |does| vec![does]);
        keys.push(Does::Paste);
        let offers = with_keys(offers, &keys, self.is_web());
        let name = if row.is_some() {
            tr!("Actions for the row")
        } else {
            tr!("Actions for the column")
        };
        self.open_menu(name, offers, Place::At(at), window, cx);
    }

    /// What the menu of `row` offers, by what the view `way` shows.
    fn row_offers(
        &self,
        tab: TabId,
        way: Way,
        (row, column): (usize, &str),
        meant: Option<Meant>,
        cx: &App,
    ) -> Vec<Offer> {
        let mut offers = match self.pane(tab).and_then(|pane| pane.held(way)) {
            Some(Held::Documents(_)) => self.document_offers(tab, way, (row, column), meant, cx),
            Some(Held::Nodes(_)) => self.node_offers(tab, way, row, meant, cx),
            Some(Held::Lines(_)) => self.line_offers(tab, way, row),
            Some(Held::Items(items)) => self.list_offers(tab, way, row, items, meant),
            None => Vec::new(),
        };
        if let Way::Panel(level) = way
            && let Some(turn) = self.choosing_offer(tab, level, row)
        {
            offers.extend([Offer::Line, turn]);
        }
        offers
    }

    /// What the menus offer for what is pointed at in the view that `tab` shows, for the palette:
    /// the same entries, each with the name of what it is about.
    pub(in crate::app) fn pointed_offers(&self, tab: TabId, cx: &App) -> Vec<Offer> {
        if self.is_result(tab) {
            return self.pointed_in_result(tab, cx);
        }
        let meant = self.meant(tab, None, cx);
        let way = self.current_way(tab);
        let pane = self.pane(tab);
        let surface = pane.zip(way).and_then(|(pane, way)| pane.surface(way));
        let (row, column) = match surface {
            Some(Surface::Grid(table)) => {
                let table = table.read(cx);
                (table.pointed(), table.active_column_id().to_string())
            }
            Some(Surface::Cards(cards)) => (cards.read(cx).pointed(), String::new()),
            None => (None, String::new()),
        };
        let deletes = match (way, row) {
            (Some(way), Some(row)) => self.deletes(tab, way, row, meant.as_ref(), cx).ok(),
            _ => Some(Does::Delete),
        };
        let mut offers = match (way, row) {
            (Some(way), Some(row)) => self.row_offers(tab, way, (row, &column), meant.clone(), cx),
            _ => Vec::new(),
        };
        // A part of a document, and what is selected without being pointed at, lead to it too.
        if let Some(meant) = meant {
            if let Some(spot) = &meant.one {
                let label = tr!("Peek at the document");
                let away = tr!(
                    "Peek at the document {document}",
                    document = self.name_away(tab, spot)
                );
                // The text has no cell of its own, so the keys mean the document there.
                let in_text = way.is_some_and(|way| self.lines_in(tab, way).is_some());
                let whole = row.is_none() || in_text;
                let keys = Self::peek_keys().filter(|_| whole);
                offers.push(
                    self.peek_offer(spot, label)
                        .away(away)
                        .shortcut(keys)
                        .into(),
                );
            }
            offers.extend(self.change_offers(tab, meant));
        }
        if self.arranged_in(tab).is_some() && way != Some(Way::Cards) {
            let header = self.header_offers(tab, &column, cx);
            offers.extend(self.column_offer(tab, &column, header));
        }
        with_keys(offers, deletes.as_slice(), self.is_web())
    }

    /// The menu of the header `column`, by its name.
    pub(super) fn column_offer(
        &self,
        tab: TabId,
        column: &str,
        offers: Vec<Offer>,
    ) -> Option<Offer> {
        let laid = self.front.firestore.laid_in_use(tab)?;
        let columns = laid.shown_columns();
        let name = columns.iter().find(|it| it.name() == column);
        let name = name.map_or_else(|| column.to_owned(), |it| short(&laid.label(it)));
        let menu = Deed::new(tr!("Column {name}", name = name), None, Vec::new());
        (!offers.is_empty()).then(|| menu.inner(offers).into())
    }

    /// The sheet that copies columns of the documents that `pointed` was among at `rows`, `chosen`
    /// checked at first.
    fn wanted_columns(
        &self,
        pointed: Pointed,
        rows: BTreeSet<usize>,
        chosen: Vec<String>,
        everything: bool,
    ) -> Wanted {
        Wanted {
            tab: pointed.tab,
            rows: rows.len(),
            everything,
            all: self.named_columns(pointed.tab),
            chosen,
            untyped: None,
            source: Rc::new(move |this, columns, typed| {
                let (tab, way) = (pointed.tab, pointed.way);
                let rows = this.places_now(&pointed, &rows);
                let part = rows.as_ref().filter(|_| typed).and_then(|rows| {
                    this.why_not_typed(tab, way, rows.iter().copied(), Some(columns))
                });
                if let Some(why) = part {
                    return Err(why);
                }
                let found = rows.and_then(|rows| {
                    let cells = this.cells(tab, way, &rows, Some(columns))?;
                    Some((cells, this.this_of(tab)?))
                });
                found.ok_or_else(|| {
                    tr!("Not all of these rows are shown any more, so nothing was copied.")
                })
            }),
        }
    }

    /// Copies the values of `column` in the rows that are selected or that the block is of, or
    /// those of other columns with them (UX-217).
    fn copy_column_offer(&self, tab: TabId, column: &str, cx: &App) -> Option<Offer> {
        let label = tr!("Copy values of the column…");
        let way = self.current_way(tab)?;
        let state = self.front.firestore.collection(tab)?;
        let (rows, everything) = match (self.block_in(tab, cx), self.pane(tab)?.surface(way)) {
            (Some((_, cells)), _) => (cells.rows, false),
            (None, Some(Surface::Grid(table))) => {
                let table = table.read(cx);
                (table.selected_places(), table.is_all_selected())
            }
            _ => return None,
        };
        let none = rows.is_empty().then(|| tr!("No row is selected."));
        let pointed = self.pointed(tab, way, rows.first().copied().unwrap_or(0))?;
        let chosen = vec![column.to_owned()];
        let wanted = self.wanted_columns(pointed, rows, chosen, everything);
        let not_all = state.why_not_all().filter(|_| everything);
        let deed = self.copy_columns_offer(label, wanted);
        Some(deed.unless(none).unless(not_all).into())
    }

    fn header_offers(&self, tab: TabId, column: &str, cx: &App) -> Vec<Offer> {
        let collection = self.front.firestore.collection(tab);
        let place = self.arranged_in(tab);
        let Some((collection, place)) = collection.zip(place) else {
            return Vec::new();
        };
        let mut offers = Self::order_offers(tab, collection, &place, column);
        // The query is of the documents of the tab.
        if place == *collection.spot() {
            offers.extend(self.server_order_offer(tab, collection, column));
        }
        offers.extend(self.layout_offers(tab, column));
        let way = self.current_way(tab);
        if let Some(Held::Documents(documents)) = self.pane(tab).and_then(|pane| pane.held(way?)) {
            offers.push(Offer::Line);
            // What is known besides the fields has no path.
            if !matches!(documents.key(column), Some(ColumnKey::Metadata(_))) {
                let path = copied_name(column, documents);
                offers.push(copy_text(tr!("Copy the field path"), path));
            }
            offers.extend(self.copy_column_offer(tab, column, cx));
            // The ID and the times are no fields.
            if let Some(ColumnKey::Field(_)) = documents.key(column) {
                let selected = self.meant(tab, None, cx);
                let (count, loaded, loaded_of) = self.loaded_spots(tab);
                offers.push(Offer::Line);
                offers.extend(selected.filter(Meant::are_several).and_then(
                    |Meant {
                         all,
                         among,
                         left_out,
                         of,
                         ..
                     }| {
                        self.field_offer(
                            tab,
                            among,
                            (all.len(), &all, left_out, of.as_ref()),
                            Some(column),
                            false,
                        )
                    },
                ));
                offers.extend(self.field_offer(
                    tab,
                    Among::Loaded,
                    (count, &loaded, 0, loaded_of.as_ref()),
                    Some(column),
                    false,
                ));
            }
        }
        offers
    }

    /// Sorting the loaded rows by `column` alone, or after the columns that order them already
    /// (UX-202).
    fn order_offers(tab: TabId, collection: &Collection, place: &Spot, column: &str) -> Vec<Offer> {
        let Some(table) = collection.table_of(place) else {
            return Vec::new();
        };
        let sort = table.sort();
        let sorted = sort.iter().find(|(sorted, _)| sorted == column);
        let sorted = sorted.map(|(_, down)| *down);
        let all = collection.is_whole_in(place);
        let change = |by: for<'a> fn(&'a str, bool) -> Sort<'a>, down: bool| {
            let (column, place) = (column.to_owned(), place.clone());
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if let Some(collection) = this.front.firestore.collection_mut(tab) {
                    collection.sort_in(&place, by(&column, down));
                }
                this.settle(window, cx);
            }
        };
        let icon = |down: bool| Some(if down { Icon::ArrowDown } else { Icon::ArrowUp });
        let now = |down: bool| (sorted == Some(down)).then(|| tr!("The rows are in this order."));
        let mut offers = Vec::new();
        for down in [false, true] {
            let label = match (down, all) {
                (false, true) => tr!("Sort, rising"),
                (true, true) => tr!("Sort, falling"),
                (false, false) => tr!("Sort loaded rows only, rising"),
                (true, false) => tr!("Sort loaded rows only, falling"),
            };
            let alone = change(|name, down| Sort::By(Some((name, down))), down);
            let now = now(down).filter(|_| sort.len() == 1);
            offers.push(Deed::does(label, icon(down), alone).unless(now).into());
        }
        // After others, or in its place among them.
        if sort.iter().any(|(name, _)| name != column) {
            for down in [false, true] {
                let label = match (down, all) {
                    (false, true) => tr!("Sort by this column too, rising"),
                    (true, true) => tr!("Sort by this column too, falling"),
                    (false, false) => tr!("Sort loaded rows only by this column too, rising"),
                    (true, false) => tr!("Sort loaded rows only by this column too, falling"),
                };
                let too = change(|name, down| Sort::Too(name, Some(down)), down);
                let full = table.why_not_sorted_too().filter(|_| sorted.is_none());
                let deed = Deed::does(label, icon(down), too);
                offers.push(deed.unless(now(down)).unless(full).into());
            }
            if sorted.is_some() {
                let out = change(|name, _| Sort::Too(name, None), false);
                let label = tr!("Take this column out of the order");
                offers.push(Deed::does(label, None, out).into());
            }
        }
        if !sort.is_empty() {
            let back = change(|_, _| Sort::By(None), false);
            offers.push(Deed::does(tr!("Back to the order as read"), None, back).into());
        }
        offers
    }

    /// Has the server order the documents by `column`, which is a run of the query (UX-103).
    fn server_order_offer(
        &self,
        tab: TabId,
        collection: &Collection,
        column: &str,
    ) -> Option<Offer> {
        let columns = collection.columns();
        let key = &columns.iter().find(|one| one.name() == column)?.key;
        let edition = self.front.firestore.edition_in(tab);
        let by = |descending| SortKey {
            column: key.clone(),
            descending,
        };
        let way = |label: String, icon, keys: Vec<SortKey>| {
            let refused = collection.with_order(&keys, edition).err();
            Offer::from(
                Deed::new(
                    label,
                    Some(icon),
                    vec![Action::Firestore(Reading::SortOnServer(tab, keys))],
                )
                .unless(refused),
            )
        };
        let both = [false, true].map(|down| collection.with_order(&[by(down)], edition).err());
        // Refused in both directions for the same reason, it is said once.
        let [rising, falling] = both;
        let refused = rising.filter(|reason| falling.as_ref() == Some(reason));
        let note = if collection.is_unrun(edition) {
            tr!(
                "Runs the query as it is written now, which is not the one that was run last, with \
                 this order added: the first page is read again, and an index may be needed."
            )
        } else {
            tr!(
                "Adds the order to the query and runs it: the first page is read again, and an \
                 index may be needed."
            )
        };
        let mut ways = vec![
            way(tr!("Rising"), Icon::ArrowUp, vec![by(false)]),
            way(tr!("Falling"), Icon::ArrowDown, vec![by(true)]),
        ];
        // The whole order that the loaded rows have here (UX-202).
        let sort = collection.sort_keys();
        if sort.len() > 1 {
            let label = tr!(
                one: "By the {count} column that sorts the loaded rows",
                other: "By the {count} columns that sort the loaded rows",
                count = sort.len()
            );
            ways.push(way(label, Icon::Rows2, sort.to_vec()));
        }
        Some(
            Deed::new(tr!("Sort on the server"), Some(Icon::Database), Vec::new())
                .note(note)
                .inner(ways)
                .unless(refused)
                .into(),
        )
    }

    /// Has the query that is written start just after the document in `row` (FS-207).
    pub(super) fn start_offer(
        &self,
        tab: TabId,
        way: Way,
        row: usize,
        meant: Option<&Meant>,
    ) -> Option<Offer> {
        let collection = self.front.firestore.collection(tab)?;
        let (held, _) = self.pane(tab)?.held(way)?.document(row)?;
        let (held, edition) = (held.clone(), self.front.firestore.edition_in(tab));
        let spot = collection.spot_of_row(&held);
        let refused = if meant.is_some_and(Meant::are_several) {
            Some(tr!("A query starts after one document."))
        } else {
            collection.starting_after(&spot, &held, edition).err()
        };
        let away = tr!(
            "Start after this document: {document}",
            document = self.name_away(tab, &spot)
        );
        let deed = Deed::does(
            tr!("Start after this document"),
            Some(Icon::ArrowDown),
            move |this, window, cx| {
                if let Some(collection) = this.front.firestore.collection_mut(tab)
                    && let Ok(query) = collection.starting_after(&spot, &held, edition)
                {
                    collection.write_query(&query);
                }
                this.settle(window, cx);
            },
        )
        .away(away)
        .note(tr!(
            "Writes the start into the query, with the orders it needs. It counts once you run \
             the query."
        ));
        Some(deed.unless(refused).into())
    }

    /// What is done to the one field that the names `path` lead to, in the document at `spot`
    /// (FS-301). An item of an array has no such names.
    fn field_changes(&self, tab: TabId, spot: &Spot, path: Option<&FieldPath>) -> Vec<Offer> {
        let locked = self.why_not_written(spot);
        let busy = self.front.firestore.writing.is_changing(spot);
        let busy = busy.then(|| tr!("A change of it is under way."));
        let item = path.is_none().then(|| {
            tr!("It is in an array. Edit the document to change it, or the array as a whole.")
        });
        let names = path
            .map(|path| path.segments().to_vec())
            .unwrap_or_default();
        let kind = {
            let (spot, names) = (spot.clone(), names);
            Deed::does(
                tr!("Change the type…"),
                Some(Icon::Pencil),
                move |this, window, cx| {
                    this.edit_field(tab, spot.clone(), (names.clone(), true), window, cx);
                },
            )
        };
        let wish = |doing: Doing| {
            let wish = Wish {
                doing,
                among: Among::Picked,
                field: path.map(FieldPath::format).unwrap_or_default(),
                spots: vec![spot.clone()],
                left_out: 0,
                of: None,
            };
            vec![Action::Firestore(Reading::Write(WriteDeed::ChangeMany(
                tab, wish,
            )))]
        };
        let rename = Deed::new(
            tr!("Rename the field in this document…"),
            Some(Icon::Pencil),
            wish(Doing::Rename),
        );
        let remove = Deed::new(
            tr!("Remove the field from this document…"),
            Some(Icon::Trash),
            wish(Doing::Remove),
        )
        .doing(Does::RemoveField);
        [kind, rename, remove.danger()]
            .map(|deed| {
                deed.unless(item.clone())
                    .unless(locked.clone())
                    .unless(busy.clone())
                    .into()
            })
            .into()
    }

    /// Editing the value of a field where there is room for it: in the editor of its document.
    fn value_offer(&self, tab: TabId, spot: &Spot, path: Option<&FieldPath>) -> Offer {
        let item = path.is_none().then(|| {
            tr!("It is in an array. Edit the document to change it, or the array as a whole.")
        });
        let names = path
            .map(|path| path.segments().to_vec())
            .unwrap_or_default();
        let of = spot.clone();
        Deed::does(
            tr!("Edit the value"),
            Some(Icon::Pencil),
            move |this, window, cx| {
                this.edit_field(tab, of.clone(), (names.clone(), false), window, cx);
            },
        )
        .unless(item)
        .unless(self.why_not_written(spot))
        .into()
    }

    /// Opening the document at `spot`, here and in a tab of its own, and peeking at it.
    pub(super) fn opening_offers(&self, tab: TabId, spot: &Spot, keys: bool) -> Vec<Offer> {
        let name = self.name_away(tab, spot);
        let peek = self.peek_offer(spot, tr!("Peek at the document"));
        let peek = peek.away(tr!(
            "Peek at the document {document}",
            document = name.as_str()
        ));
        vec![
            Deed::new(
                tr!("Open the document"),
                Some(Icon::FileText),
                vec![Action::Firestore(Reading::Open(spot.clone()))],
            )
            .away(tr!(
                "Open the document {document}",
                document = name.as_str()
            ))
            .into(),
            Deed::new(
                tr!("Open in a new tab"),
                Some(Icon::Plus),
                vec![Action::Firestore(Reading::OpenInNewTab(spot.clone()))],
            )
            .away(tr!(
                "Open the document {document} in a new tab",
                document = name
            ))
            .into(),
            peek.shortcut(Self::peek_keys().filter(|_| keys)).into(),
        ]
    }

    fn document_offers(
        &self,
        tab: TabId,
        way: Way,
        (row, column): (usize, &str),
        meant: Option<Meant>,
        cx: &App,
    ) -> Vec<Offer> {
        let (Some(spot), Some(pointed)) =
            (self.document_at(tab, way, row), self.pointed(tab, way, row))
        else {
            return Vec::new();
        };
        let name = self.name_away(tab, &spot);
        let pane = self.pane(tab);
        let held = pane.and_then(|pane| pane.held(way));
        let value = match held {
            Some(Held::Documents(documents)) => documents.value(row, column),
            _ => None,
        };
        // On a reference the key shows what that refers to.
        let refers = matches!(value, Some(Value::Reference(_)));
        let of_block = |Cells { rows, columns }: Cells, form| {
            let pointed = pointed.clone();
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if let Some(rows) = this.places_now(&pointed, &rows) {
                    this.write_block(tab, way, &rows, Some(&columns), form, window, cx);
                } else {
                    let said =
                        tr!("Not all of these rows are shown any more, so nothing was copied.");
                    this.say_briefly(said, window, cx);
                }
            }
        };
        let part = |Cells { rows, columns }: &Cells| {
            self.why_not_typed(tab, way, rows.iter().copied(), Some(columns))
        };
        let mut offers = self.block_offers(tab, row, of_block, part, cx);
        // The keys that copy mean the block then.
        let in_block = !offers.is_empty();
        offers.extend(self.opening_offers(tab, &spot, !refers));
        if let Some(Value::Reference(reference)) = &value {
            offers.extend(self.reference_offer(tab, reference));
        }
        offers.extend(value.as_ref().and_then(link_offer));
        offers.push(Offer::Line);
        let documents = match held {
            Some(Held::Documents(documents)) => Some(documents),
            _ => None,
        };
        let is_table = way != Way::Cards;
        let missing = documents
            .and_then(|documents| Some(documents.is_missing(documents.row(row)?.0)))
            .unwrap_or_default();
        if missing {
            offers.push(self.create_offer(tab, &spot).into());
        } else if way.is_of_the_tab() {
            offers.extend(self.start_offer(tab, way, row, meant.as_ref()));
        }
        // In a panel what is selected can still be deleted beside a path without a document.
        if !missing || matches!(way, Way::Panel(_)) {
            offers.extend(meant.map_or_else(Vec::new, |it| self.change_offers(tab, it)));
        }
        let collection = tr!("Add a collection to {document}…", document = name.as_str());
        offers.push(self.collection_offer(&spot).away(collection).into());
        let field = documents.and_then(|documents| match documents.key(column)? {
            ColumnKey::Field(path) => Some(path.clone()),
            _ => None,
        });
        // The entries of the cell itself, by the name of its column.
        let mut cell: Vec<Offer> = Vec::new();
        if let Some(path) = field
            .as_ref()
            .filter(|_| value.is_some() && is_table && !missing)
        {
            let edit = self.cell_offer(tab, way, (row, column));
            cell.push(edit.unwrap_or_else(|| self.value_offer(tab, &spot, Some(path))));
            cell.extend(self.field_changes(tab, &spot, Some(path)));
        }
        if is_table {
            let copies = |form: Form| {
                let (pointed, column) = (pointed.clone(), column.to_owned());
                move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    if let Some(row) = this.found_with(&pointed, &column, window, cx) {
                        this.write_block(
                            tab,
                            way,
                            &[row],
                            Some(std::slice::from_ref(&column)),
                            form,
                            window,
                            cx,
                        );
                    }
                }
            };
            let absent = value.is_none().then(|| self.no_value(tab, column));
            let named = column.to_owned();
            let part = self.why_not_typed(tab, way, [row], Some(std::slice::from_ref(&named)));
            cell.push(self.expand_offer(tab, row, column));
            cell.push(
                Deed::does(tr!("Copy the value"), Some(Icon::Copy), copies(Form::Tabs))
                    .unless(absent.clone())
                    .into(),
            );
            cell.push(
                Deed::does(
                    tr!("Copy the value as Typed JSON"),
                    Some(Icon::Braces),
                    copies(Form::Typed),
                )
                .shortcut((!in_block).then(|| self.copy_json_keys()))
                .unless(absent)
                .unless(part)
                .into(),
            );
            let begins = self.begins_over(tab, (row, column), cx);
            let paste = begins.map(|begins| self.paste_offer(tab, Some(begins)));
            cell.extend(paste.map(Offer::from));
        }
        if !cell.is_empty() {
            offers.push(Offer::Line);
            let shown = short(&self.called(tab, column));
            let of = tr!(
                "{field} of {document}",
                field = shown,
                document = name.as_str()
            );
            offers.extend(about(&of, cell));
        }
        offers.push(Offer::Line);
        offers.extend(Self::name_copies(&spot));
        if !missing {
            offers.extend(self.copy_document_offers(&pointed, &name));
        }
        offers.extend(self.row_copies(tab, way, (row, column), &pointed, cx));
        offers
    }

    /// Copying the selected rows where `row` is one of them, or else that row alone.
    pub(super) fn row_copies(
        &self,
        tab: TabId,
        way: Way,
        (row, column): (usize, &str),
        pointed: &Pointed,
        cx: &App,
    ) -> Vec<Offer> {
        let mut offers = Vec::new();
        let pane = self.pane(tab);
        let selected = match pane.and_then(|pane| pane.surface(way)) {
            Some(Surface::Grid(table)) => table.read(cx).selected_places(),
            _ => BTreeSet::new(),
        };
        let selects = selected.contains(&row);
        let rows = if selects {
            selected
        } else {
            BTreeSet::from([row])
        };
        let count = rows.len();
        let collection = self.front.firestore.collection(tab);
        let place = self.table_place(tab, way);
        let everything = collection.zip(place).filter(|(collection, place)| {
            let table = collection.table_of(place);
            selects && table.is_some_and(TableView::is_all_selected)
        });
        let not_all = everything.as_ref();
        let not_all = not_all.and_then(|(collection, place)| collection.why_not_all_in(place));
        let everything = everything.is_some();
        let part = self.why_not_typed(tab, way, rows.iter().copied(), None);
        let copies = [
            (tr!("Tab-separated text"), Form::Tabs),
            (tr!("Typed JSON"), Form::Typed),
            (tr!("Plain JSON, which loses types"), Form::Plain),
            (tr!("CSV, which loses types"), Form::Csv),
        ]
        .map(|(label, form)| {
            let (pointed, rows) = (pointed.clone(), rows.clone());
            Deed::does(label, None, move |this, window, cx| {
                this.write_rows(&pointed, &rows, everything, form, window, cx);
            })
            .unless(part.clone().filter(|_| form.is_typed()))
            .into()
        });
        let mut copy = Deed::new(
            tr!(one: "Copy {count} row as", other: "Copy {count} rows as", count = count),
            Some(Icon::Table),
            Vec::new(),
        );
        if let Some(note) = self.hidden_from_copy(tab) {
            copy = copy.note(note);
        }
        offers.push(copy.inner(copies.into()).unless(not_all.clone()).into());
        let block = self.block_around(tab, row, cx);
        let (rows, chosen, everything) = match block {
            Some((_, cells)) => (cells.rows, cells.columns, false),
            None if column.is_empty() => (rows, Vec::new(), everything),
            None => (rows, vec![column.to_owned()], everything),
        };
        let label = tr!(
            one: "Copy columns of {count} row…",
            other: "Copy columns of {count} rows…",
            count = rows.len()
        );
        let not_all = not_all.filter(|_| everything);
        let wanted = self.wanted_columns(pointed.clone(), rows, chosen, everything);
        offers.push(
            self.copy_columns_offer(label, wanted)
                .unless(not_all)
                .into(),
        );
        offers
    }

    fn reference_offer(
        &self,
        tab: TabId,
        reference: &firecraft_model::firestore::Reference,
    ) -> Vec<Offer> {
        let Some(spot) = self.reference_spot(tab, reference) else {
            return Vec::new();
        };
        self.referred_offers(&spot)
    }

    /// Following a reference that leads to `spot` (FS-089, FS-204).
    pub(super) fn referred_offers(&self, spot: &Spot) -> Vec<Offer> {
        let path = short_name(spot.path().unwrap_or_default());
        let peek = self.peek_offer(spot, tr!("Peek at what it refers to"));
        let peek = peek.away(tr!(
            "Peek at what it refers to: {path}",
            path = path.as_str()
        ));
        vec![
            Deed::new(
                tr!("Open what it refers to"),
                Some(Icon::ExternalLink),
                vec![Action::Firestore(Reading::Open(spot.clone()))],
            )
            .away(tr!("Open what it refers to: {path}", path = path.as_str()))
            .into(),
            Deed::new(
                tr!("Open what it refers to in a new tab"),
                Some(Icon::Plus),
                vec![Action::Firestore(Reading::OpenInNewTab(spot.clone()))],
            )
            .away(tr!(
                "Open what it refers to in a new tab: {path}",
                path = path
            ))
            .into(),
            peek.shortcut(Self::peek_keys()).into(),
        ]
    }

    /// The whole document of the row that is `pointed` at, whose name is `name`.
    pub(super) fn copy_document_offers(&self, pointed: &Pointed, name: &str) -> [Offer; 2] {
        let in_part = self.is_in_part(pointed.tab, pointed.way, pointed.row);
        [
            (tr!("Copy the document as Typed JSON"), true),
            (tr!("Copy as plain JSON, which loses types"), false),
        ]
        .map(|(label, typed)| {
            let away = tr!("{menu}: {entry}", menu = name, entry = label.as_str());
            let pointed = pointed.clone();
            let why = in_part.then(|| in_part_words(1));
            Deed::does(label, Some(Icon::Braces), move |this, window, cx| {
                let (tab, way) = (pointed.tab, pointed.way);
                if let Some(row) = this.found_again(&pointed, window, cx) {
                    if this.is_in_part(tab, way, row) {
                        this.say_briefly(in_part_words(1), window, cx);
                    } else {
                        this.copy_document(tab, way, row, typed, cx);
                    }
                }
            })
            .unless(why)
            .away(away)
            .into()
        })
    }

    fn copy_document(&self, tab: TabId, way: Way, row: usize, typed: bool, cx: &mut Context<Self>) {
        let held = self.pane(tab).and_then(|pane| pane.held(way));
        let document = held.and_then(|held| held.document(row));
        if let Some(((row, _), this)) = document.zip(self.this_of(tab)) {
            let text = if typed {
                fields_text(&row.fields, &this)
            } else {
                plain_fields_text(&row.fields, &this)
            };
            clipboard::write(text, cx).detach();
        }
    }

    fn node_offers(
        &self,
        tab: TabId,
        way: Way,
        row: usize,
        meant: Option<Meant>,
        cx: &App,
    ) -> Vec<Offer> {
        let Some(nodes) = self.nodes_in(tab, way) else {
            return Vec::new();
        };
        if nodes.is_status(row) {
            return self.load_offer(tab, way, row).into_iter().collect();
        }
        let table = self.table_of(tab, way);
        let selected = table.is_some_and(|table| table.read(cx).is_selected(row));
        if let Some(meant) = meant.as_ref().filter(|it| it.across.is_some() && selected) {
            // What only one of them could do is not offered beside what is done to each.
            let mut offers = self.change_offers(tab, meant.clone());
            offers.push(Offer::Line);
            offers.extend(self.gathering_offers(tab, way, row, cx));
            return offers;
        }
        let mut offers = self.offers_of_node(tab, way, row, nodes, meant);
        let gathering = self.gathering_offers(tab, way, row, cx);
        if !offers.is_empty() && !gathering.is_empty() {
            offers.push(Offer::Line);
        }
        offers.extend(gathering);
        offers
    }

    fn offers_of_node(
        &self,
        tab: TabId,
        way: Way,
        row: usize,
        nodes: &Rc<Nodes>,
        meant: Option<Meant>,
    ) -> Vec<Offer> {
        if nodes.is_group(row) {
            return self.below_group_offers(tab, way, row);
        }
        // The tab of a document shows its fields alone.
        let alone = || Some(self.front.firestore.document(tab)?.spot().clone());
        let spot = self.document_at(tab, way, row).or_else(alone);
        if nodes.value(row).is_some() {
            let held = Held::Nodes(nodes.clone());
            let mut offers = self.value_offers(tab, (way, row), &held, spot.as_ref());
            // A value that holds no others has nothing to expand.
            if nodes.open(row).is_some() {
                offers.push(Offer::Line);
                offers.extend(self.below_offers(tab, way, row));
            }
            return offers;
        }
        let Some(spot) = spot else {
            return Vec::new();
        };
        let name = self.name_away(tab, &spot);
        let mut offers = self.opening_offers(tab, &spot, true);
        offers.push(Offer::Line);
        let missing = nodes.document(row).is_some_and(|it| !it.there);
        if missing {
            offers.push(self.create_offer(tab, &spot).into());
        } else if nodes.level(row) == 0 && way.is_of_the_tab() {
            // The query is of the documents at the top.
            offers.extend(self.start_offer(tab, way, row, meant.as_ref()));
        }
        offers.extend(meant.map_or_else(Vec::new, |it| self.change_offers(tab, it)));
        let collection = tr!("Add a collection to {document}…", document = name.as_str());
        offers.push(self.collection_offer(&spot).away(collection).into());
        offers.push(Offer::Line);
        offers.extend(Self::name_copies(&spot));
        let pointed = self.pointed(tab, way, row).filter(|_| !missing);
        let copies = pointed.map(|pointed| self.copy_document_offers(&pointed, &name));
        offers.extend(copies.into_iter().flatten());
        offers.push(Offer::Line);
        offers.extend(self.below_offers(tab, way, row));
        if let Some(preview) = self.preview_offer(tab).filter(|_| way == Way::Tree) {
            offers.extend([Offer::Line, preview]);
        }
        offers
    }

    /// What the menu of a collection below a document offers.
    fn below_group_offers(&self, tab: TabId, way: Way, row: usize) -> Vec<Offer> {
        let nodes = self.nodes_in(tab, way);
        let place = self.place_in_panel(tab, way);
        let collection = self.front.firestore.collection(tab);
        let path = nodes.and_then(|nodes| nodes.path(row));
        let spot = collection
            .zip(path)
            .and_then(|(it, path)| it.spot_of_node(place.as_ref(), &path));
        let Some(spot) = spot else {
            return Vec::new();
        };
        let path = short_name(spot.path().unwrap_or_default());
        let mut offers = about(&path, self.spot_offers(&spot));
        offers.push(Offer::Line);
        offers.extend(self.load_offer(tab, way, row));
        offers.extend(self.below_offers(tab, way, row));
        offers
    }

    /// What the menu of a value in the tree or in a panel offers, of the document at `spot`.
    pub(super) fn value_offers(
        &self,
        tab: TabId,
        (way, row): (Way, usize),
        held: &Held,
        spot: Option<&Spot>,
    ) -> Vec<Offer> {
        let mut offers = Vec::new();
        if let Some(Value::Reference(reference)) = held.value_of(row) {
            offers.extend(self.reference_offer(tab, reference));
            offers.push(Offer::Line);
        }
        if let Some(link) = held.value_of(row).and_then(link_offer) {
            offers.extend([link, Offer::Line]);
        }
        let path = held.field_of(row);
        let mut field = Vec::new();
        if let Some(spot) = spot {
            let edit = self.cell_offer(tab, way, (row, VALUE));
            field.push(edit.unwrap_or_else(|| self.value_offer(tab, spot, path.as_ref())));
            field.extend(self.field_changes(tab, spot, path.as_ref()));
            field.push(Offer::Line);
        }
        field.push(self.expand_offer(tab, row, VALUE));
        let copies = |label: String, icon: Icon, typed: bool| {
            // What the menu was opened over, though more came since.
            let held = held.clone();
            copy_made(label, icon, move |this| {
                let value = held.value_of(row)?;
                let this_database = this.this_of(tab)?;
                if typed {
                    held.typed_text(row, &this_database)
                } else {
                    Some(copied(Some(value), &this.showing(&this_database)))
                }
            })
        };
        let plain = copies(tr!("Copy the value"), Icon::Copy, false);
        field.push(plain.doing(Does::Copy).into());
        let typed = copies(tr!("Copy the value as Typed JSON"), Icon::Braces, true);
        let why = self
            .is_value_in_part(tab, way, held, row)
            .then(value_in_part_words);
        let typed = typed.unless(why);
        field.push(typed.shortcut(Some(self.copy_json_keys())).into());
        field.push(copy_text(tr!("Copy the name"), held.name_of(row)));
        let shown = path.map_or_else(|| held.name_of(row), |path| path.format());
        let of = match spot {
            Some(spot) => tr!(
                "{field} of {document}",
                field = short(&shown),
                document = self.name_away(tab, spot)
            ),
            None => short(&shown),
        };
        offers.extend(about(&of, field));
        offers
    }

    fn line_offers(&self, tab: TabId, way: Way, row: usize) -> Vec<Offer> {
        let Some(lines) = self.lines_in(tab, way) else {
            return Vec::new();
        };
        let state = self.front.firestore.collection(tab);
        let not_all = state.and_then(Collection::why_not_all);
        let part = if lines.open(row).is_some() {
            tr!("Copy this part")
        } else {
            tr!("Copy the line")
        };
        let of = self.panel_of(tab, way);
        let copies_all = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            // A panel may be of something else by now.
            if this.panel_of(tab, way) == of {
                this.copy_json(tab, way, window, cx);
            } else {
                this.say_not_shown(window, cx);
            }
        };
        // The part that the first line opens is the whole text.
        let part: Offer = if lines.opens_all(row) {
            Deed::does(part, Some(Icon::Copy), copies_all.clone())
                .unless(not_all.clone())
                .into()
        } else {
            let lines = lines.clone();
            copy_made(part, Icon::Copy, move |_| Some(lines.part(row))).into()
        };
        let all = Deed::does(tr!("Copy all"), Some(Icon::Copy), copies_all).unless(not_all);
        let mut offers = vec![part, all.into()];
        if let Way::Panel(level) = way {
            // The tab has a bar for these, for which a panel has no room.
            offers.push(Offer::Line);
            offers.extend(self.text_offers(tab, level, row));
        }
        offers
    }

    /// Copies the whole text of the JSON view, or of the panel that `way` is, as it is written,
    /// unless documents of the result cannot be read (SEC-061).
    pub(super) fn copy_json(
        &mut self,
        tab: TabId,
        way: Way,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current_way(tab) != Some(way) {
            self.say_not_shown(window, cx);
        } else if self.front.firestore.refuses_all(tab) {
            self.settle(window, cx);
        } else {
            let state = &self.front.firestore;
            let text = match state.collection(tab) {
                Some(collection) => match way {
                    Way::Panel(level) => collection.panel_text(level).map(PanelText::text),
                    _ => Some(collection.json_text()),
                },
                None => state
                    .document(tab)
                    .map(|document| document.json.text().to_owned()),
            };
            match text {
                Some(text) => clipboard::write(text, cx).detach(),
                // The panel shows it in another way by now.
                None => self.say_not_shown(window, cx),
            }
        }
    }

    pub(super) fn say_not_shown(&self, window: &Window, cx: &mut Context<Self>) {
        let said = tr!("It is not shown any more, so nothing was done.");
        self.say_briefly(said, window, cx);
    }

    /// What can be done with the document in `tab`.
    pub(super) fn whole_document_offers(&self, tab: TabId) -> Vec<Offer> {
        let Some(document) = self.front.firestore.document(tab) else {
            return Vec::new();
        };
        if document.row().is_none() {
            return Vec::new();
        }
        let spot = document.spot().clone();
        let mut offers = self.change_offers(tab, Meant::one(spot.clone()));
        offers.push(Offer::Line);
        let copies = [
            (tr!("Copy the document as Typed JSON"), true),
            (tr!("Copy as plain JSON, which loses types"), false),
        ];
        offers.extend(copies.map(|(label, typed)| {
            let spot = spot.clone();
            copy_made(label, Icon::Braces, move |this| {
                let document = this.front.firestore.document(tab)?;
                let row = document.row().filter(|_| *document.spot() == spot)?;
                Some(if typed {
                    fields_text(&row.fields, document.this())
                } else {
                    plain_fields_text(&row.fields, document.this())
                })
            })
            .into()
        }));
        offers
    }
}
