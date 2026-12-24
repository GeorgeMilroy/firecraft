//! What is copied from the views of Firestore, and the menus that offer it (UX-105, UX-217).
//! Everything copied goes through the clipboard's port, and only when the user asks (SEC-033).

use std::collections::BTreeSet;

use firecraft_i18n::tr;
use firecraft_model::firestore::Value;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::Collection;
use firecraft_ui_core::app::front::firestore::many::Among;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::copy::{
    Copied, columns_csv, columns_json, tab_separated, typed_rows,
};
use firecraft_ui_core::data_views::json::{fields_text, plain_fields_text, value_text};
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::shortcuts;
use gpui::{Context, Focusable as _, Pixels, Point, Window};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::meant::Meant;
use super::panes::{Held, Pointed, Surface, Way, copied_name};
use super::show::{NAME, VALUE, copied};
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

/// The forms rows are copied in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Tabs,
    Typed,
    Plain,
    Csv,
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

    /// The cells of the documents at `rows`, in the columns in view order; in `column` alone
    /// when it is given.
    fn block(&self, tab: TabId, way: Way, rows: &[usize], column: Option<&str>) -> Option<Copied> {
        let Held::Documents(documents) = self.pane(tab)?.held(way)? else {
            return None;
        };
        let names: Vec<String> = match column {
            Some(column) => vec![column.to_owned()],
            None => self
                .front
                .firestore
                .collection(tab)?
                .laid()
                .shown_columns()
                .iter()
                .map(|column| column.name())
                .collect(),
        };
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
            self.write_block(tab, way, &rows, None, form, cx);
        } else {
            let said = tr!("Not all of these rows are shown any more, so nothing was copied.");
            self.say_briefly(said, window, cx);
        }
    }

    fn write_block(
        &self,
        tab: TabId,
        way: Way,
        rows: &[usize],
        column: Option<&str>,
        form: Form,
        cx: &mut Context<Self>,
    ) {
        let (Some(block), Some(collection)) = (
            self.block(tab, way, rows, column),
            self.front.firestore.collection(tab),
        ) else {
            return;
        };
        let this = collection.this();
        let text = match form {
            Form::Tabs => tab_separated(&block, this),
            Form::Typed => typed_rows(&block, this),
            Form::Plain => columns_json(&block, this, false),
            Form::Csv => columns_csv(&block, this),
        };
        clipboard::write(text, cx).detach();
    }

    /// The copy of the keyboard: the active cell, or every column of the selected rows when
    /// they are several (UX-105). In a text it is the selected lines. What was selected all at once,
    /// and the folded line that holds a whole text, stand for everything (SEC-061).
    pub(in crate::app) fn copy_shown(
        &mut self,
        tab: TabId,
        typed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shows_all_selected(tab, cx) && self.front.firestore.refuses_all(tab) {
            self.settle(window, cx);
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
                let column = (!several).then_some(column.as_str());
                self.write_block(tab, way, &rows, column, form, cx);
                if several && let Some(note) = self.hidden_from_copy(tab) {
                    self.say_briefly(note, window, cx);
                }
            }
            Held::Nodes(nodes) => {
                let Some(this) = self.this_of(tab) else {
                    return;
                };
                let show = self.showing(&this);
                let lines: Vec<String> = rows
                    .iter()
                    .map(|row| match nodes.value(*row) {
                        Some(value) if typed => value_text(value, &this),
                        Some(value) if several => {
                            let name = Value::String(nodes.raw_name(*row));
                            let name = copied(Some(&name), &show);
                            format!("{name}\t{}", copied(Some(value), &show))
                        }
                        Some(value) if column != NAME => copied(Some(value), &show),
                        _ => nodes.raw_name(*row),
                    })
                    .collect();
                clipboard::write(lines.join("\n"), cx).detach();
            }
            Held::Lines(lines) => {
                let text: Vec<String> = rows.iter().map(|row| lines.text(*row)).collect();
                clipboard::write(text.join("\n"), cx).detach();
            }
        }
    }

    /// Whether the copy of the keyboard would take everything that `tab` shows.
    fn shows_all_selected(&self, tab: TabId, cx: &Context<Self>) -> bool {
        let Some((way, pane)) = self.current_way(tab).zip(self.pane(tab)) else {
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
        let offers = match (way, row) {
            (Way::Table | Way::Cards, Some(row)) => self.document_offers(tab, way, row, column, cx),
            (Way::Tree, Some(row)) => self.node_offers(tab, row, cx),
            (Way::Json, Some(row)) => self.line_offers(tab, row),
            (Way::Table, None) => self.header_offers(tab, column, cx),
            _ => Vec::new(),
        };
        if offers.is_empty() {
            return;
        }
        let name = if row.is_some() {
            tr!("Actions for the row")
        } else {
            tr!("Actions for the column")
        };
        self.open_menu(name, offers, Place::At(at), window, cx);
    }

    fn header_offers(&self, tab: TabId, column: &str, cx: &Context<Self>) -> Vec<Offer> {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return Vec::new();
        };
        let sorted = collection.sort().filter(|(sorted, _)| sorted == column);
        let all = collection.is_whole();
        let sort = |down: Option<bool>| {
            let column = column.to_owned();
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if let Some(collection) = this.front.firestore.collection_mut(tab) {
                    collection.sort_loaded(down.map(|down| (column.as_str(), down)));
                }
                this.settle(window, cx);
            }
        };
        let label = |rising: bool| match (rising, all) {
            (true, true) => tr!("Sort, rising"),
            (false, true) => tr!("Sort, falling"),
            (true, false) => tr!("Sort loaded rows only, rising"),
            (false, false) => tr!("Sort loaded rows only, falling"),
        };
        let now = |down: bool| {
            sorted
                .as_ref()
                .is_some_and(|(_, sorted)| *sorted == down)
                .then(|| tr!("The rows are in this order."))
        };
        let mut offers: Vec<Offer> = vec![
            Deed::does(label(true), Some(Icon::ArrowUp), sort(Some(false)))
                .unless(now(false))
                .into(),
            Deed::does(label(false), Some(Icon::ArrowDown), sort(Some(true)))
                .unless(now(true))
                .into(),
        ];
        if collection.sort().is_some() {
            offers.push(Deed::does(tr!("Back to the order as read"), None, sort(None)).into());
        }
        offers.extend(self.server_order_offer(tab, collection, column));
        offers.extend(self.layout_offers(tab, column));
        if let Some(Held::Documents(documents)) =
            self.pane(tab).and_then(|pane| pane.held(Way::Table))
        {
            offers.push(Offer::Line);
            offers.push(copy_text(
                tr!("Copy the field path"),
                copied_name(column, documents),
            ));
            // The ID and the times are no fields.
            if let Some(ColumnKey::Field(_)) = documents.key(column) {
                let selected = self.meant(tab, None, cx);
                let (count, loaded) = self.loaded_spots(tab);
                offers.push(Offer::Line);
                offers.extend(selected.filter(Meant::are_several).and_then(
                    |Meant { all, among, .. }| {
                        self.field_offer(tab, among, (all.len(), &all), Some(column))
                    },
                ));
                offers.extend(self.field_offer(tab, Among::Loaded, (count, &loaded), Some(column)));
            }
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
        let way = |label: String, icon, descending| {
            let refused = collection.with_order(key, descending, edition).err();
            Offer::from(
                Deed::new(
                    label,
                    Some(icon),
                    vec![Action::Firestore(Reading::SortOnServer(
                        tab,
                        key.clone(),
                        descending,
                    ))],
                )
                .unless(refused),
            )
        };
        let both = [false, true].map(|down| collection.with_order(key, down, edition).err());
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
        Some(
            Deed::new(tr!("Sort on the server"), Some(Icon::Database), Vec::new())
                .note(note)
                .inner(vec![
                    way(tr!("Rising"), Icon::ArrowUp, false),
                    way(tr!("Falling"), Icon::ArrowDown, true),
                ])
                .unless(refused)
                .into(),
        )
    }

    /// Has the query that is written start just after the document in `row` (FS-207).
    fn start_offer(&self, tab: TabId, way: Way, row: usize, meant: &Meant) -> Option<Offer> {
        let collection = self.front.firestore.collection(tab)?;
        let Some(Held::Documents(documents)) = self.pane(tab)?.held(way) else {
            return None;
        };
        let (_, held) = documents.row(row)?;
        let (held, edition) = (held.clone(), self.front.firestore.edition_in(tab));
        let spot = meant.one.clone();
        let refused = match &spot {
            Some(_) if meant.are_several() => Some(tr!("A query starts after one document.")),
            Some(spot) => collection.starting_after(spot, &held, edition).err(),
            None => Some(tr!("A query starts after one document.")),
        };
        let deed = Deed::does(
            tr!("Start after this document"),
            Some(Icon::ArrowDown),
            move |this, window, cx| {
                let written = this.front.firestore.collection_mut(tab);
                if let Some((collection, spot)) = written.zip(spot.as_ref())
                    && let Ok(query) = collection.starting_after(spot, &held, edition)
                {
                    collection.write_query(&query);
                }
                this.settle(window, cx);
            },
        )
        .note(tr!(
            "Writes the start into the query, with the orders it needs. It counts once you run \
             the query."
        ));
        Some(deed.unless(refused).into())
    }

    fn document_offers(
        &self,
        tab: TabId,
        way: Way,
        row: usize,
        column: &str,
        cx: &Context<Self>,
    ) -> Vec<Offer> {
        let (Some(spot), Some(pointed)) =
            (self.document_at(tab, way, row), self.pointed(tab, way, row))
        else {
            return Vec::new();
        };
        let mut offers: Vec<Offer> = vec![
            Deed::new(
                tr!("Open the document"),
                Some(Icon::FileText),
                vec![Action::Firestore(Reading::Open(spot.clone()))],
            )
            .into(),
            Deed::new(
                tr!("Open in a new tab"),
                Some(Icon::Plus),
                vec![Action::Firestore(Reading::OpenInNewTab(spot.clone()))],
            )
            .into(),
        ];
        let pane = self.pane(tab);
        let held = pane.and_then(|pane| pane.held(way));
        let value = match held {
            Some(Held::Documents(documents)) => documents.value(row, column),
            _ => None,
        };
        // On a reference the key shows what that refers to.
        let refers = matches!(value, Some(Value::Reference(_)));
        let peek = self.peek_offer(&spot, tr!("Peek at the document"));
        offers.push(peek.shortcut(Self::peek_keys().filter(|_| !refers)).into());
        if let Some(Value::Reference(reference)) = &value {
            offers.extend(self.reference_offer(tab, reference));
        }
        offers.push(Offer::Line);
        let documents = match held {
            Some(Held::Documents(documents)) => Some(documents),
            _ => None,
        };
        let missing = self
            .front
            .firestore
            .collection(tab)
            .zip(documents.and_then(|documents| documents.row(row)))
            .is_some_and(|(collection, (at, _))| collection.missing().contains(&at));
        if missing {
            offers.push(self.create_offer(tab, &spot).into());
        } else {
            if way == Way::Table {
                offers.extend(self.cell_offer(tab, row, column));
            }
            let meant = self.meant(tab, Some(row), cx);
            if let Some(meant) = &meant {
                offers.extend(self.start_offer(tab, way, row, meant));
            }
            offers.extend(meant.map_or_else(Vec::new, |it| self.change_offers(tab, it, false)));
        }
        offers.push(Offer::Line);
        if way == Way::Table {
            let copies = |form: Form| {
                let (pointed, column) = (pointed.clone(), column.to_owned());
                move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    if let Some(row) = this.found_with(&pointed, &column, window, cx) {
                        this.write_block(tab, way, &[row], Some(&column), form, cx);
                    }
                }
            };
            let absent = value
                .is_none()
                .then(|| tr!("The document does not have this field."));
            offers.push(self.expand_offer(tab, row, column));
            offers.push(
                Deed::does(tr!("Copy the value"), Some(Icon::Copy), copies(Form::Tabs))
                    .unless(absent.clone())
                    .into(),
            );
            offers.push(
                Deed::does(
                    tr!("Copy the value as Typed JSON"),
                    Some(Icon::Braces),
                    copies(Form::Typed),
                )
                .shortcut(Some(self.copy_json_keys()))
                .unless(absent)
                .into(),
            );
        }
        offers.push(copy_text(tr!("Copy ID"), spot.id().to_owned()));
        offers.push(copy_text(
            tr!("Copy path"),
            spot.path().unwrap_or_default().to_owned(),
        ));
        if !missing {
            offers.push(Self::copy_document_offer(pointed.clone()));
        }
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
        let state = self.front.firestore.collection(tab);
        let not_all = state
            .and_then(Collection::why_not_selected)
            .filter(|_| way == Way::Table && selects);
        let everything = selects && state.is_some_and(Collection::is_all_selected);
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
        offers.push(copy.inner(copies.into()).unless(not_all).into());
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
        let peek = self.peek_offer(&spot, tr!("Peek at what it refers to"));
        vec![
            Deed::new(
                tr!("Open what it refers to"),
                Some(Icon::ExternalLink),
                vec![Action::Firestore(Reading::Open(spot))],
            )
            .into(),
            peek.shortcut(Self::peek_keys()).into(),
        ]
    }

    fn copy_document_offer(pointed: Pointed) -> Offer {
        Deed::does(
            tr!("Copy the document as Typed JSON"),
            Some(Icon::Braces),
            move |this, window, cx| {
                if let Some(row) = this.found_again(&pointed, window, cx) {
                    this.copy_document(pointed.tab, pointed.way, row, cx);
                }
            },
        )
        .into()
    }

    fn copy_document(&self, tab: TabId, way: Way, row: usize, cx: &mut Context<Self>) {
        let document = match self.pane(tab).and_then(|pane| pane.held(way)) {
            Some(Held::Documents(documents)) => documents.row(row).map(|(_, row)| row),
            Some(Held::Nodes(nodes)) => nodes
                .document(row)
                .and_then(|(at, _)| nodes.documents().get(at))
                .map(|row| &**row),
            _ => None,
        };
        if let Some((row, this)) = document.zip(self.this_of(tab)) {
            let text = fields_text(&row.fields, &this);
            clipboard::write(text, cx).detach();
        }
    }

    fn node_offers(&self, tab: TabId, row: usize, cx: &Context<Self>) -> Vec<Offer> {
        let Some(Held::Nodes(nodes)) = self.pane(tab).and_then(|pane| pane.held(Way::Tree)) else {
            return Vec::new();
        };
        let mut offers = Vec::new();
        if let Some(value) = nodes.value(row) {
            if let Value::Reference(reference) = value {
                offers.extend(self.reference_offer(tab, reference));
                offers.push(Offer::Line);
            }
            offers.push(self.expand_offer(tab, row, VALUE));
            if let Some(this) = self.this_of(tab) {
                let show = self.showing(&this);
                offers.push(copy_text(tr!("Copy the value"), copied(Some(value), &show)));
                offers.push(copy_text(
                    tr!("Copy the value as Typed JSON"),
                    value_text(value, &this),
                ));
            }
            offers.push(copy_text(tr!("Copy the name"), nodes.raw_name(row)));
        } else if let Some(spot) = self.document_at(tab, Way::Tree, row) {
            offers.push(
                Deed::new(
                    tr!("Open the document"),
                    Some(Icon::FileText),
                    vec![Action::Firestore(Reading::Open(spot.clone()))],
                )
                .into(),
            );
            let peek = self.peek_offer(&spot, tr!("Peek at the document"));
            offers.push(peek.shortcut(Self::peek_keys()).into());
            offers.push(Offer::Line);
            let meant = self.meant(tab, Some(row), cx);
            offers.extend(meant.map_or_else(Vec::new, |it| self.change_offers(tab, it, false)));
            offers.push(Offer::Line);
            offers.push(copy_text(tr!("Copy ID"), spot.id().to_owned()));
            offers.push(copy_text(
                tr!("Copy path"),
                spot.path().unwrap_or_default().to_owned(),
            ));
            let pointed = self.pointed(tab, Way::Tree, row);
            offers.extend(pointed.map(Self::copy_document_offer));
            if let Some(preview) = self.preview_offer(tab) {
                offers.extend([Offer::Line, preview]);
            }
        }
        offers
    }

    fn line_offers(&self, tab: TabId, row: usize) -> Vec<Offer> {
        let Some(Held::Lines(lines)) = self.pane(tab).and_then(|pane| pane.held(Way::Json)) else {
            return Vec::new();
        };
        let state = self.front.firestore.collection(tab);
        let not_all = state.and_then(Collection::why_not_all);
        let part = if lines.open(row).is_some() {
            tr!("Copy this part")
        } else {
            tr!("Copy the line")
        };
        let copies_all = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.copy_json(tab, window, cx);
        };
        // The part that the first line opens is the whole text.
        let part: Offer = if lines.opens_all(row) {
            Deed::does(part, Some(Icon::Copy), copies_all)
                .unless(not_all.clone())
                .into()
        } else {
            copy_text(part, lines.part(row))
        };
        let all = Deed::does(tr!("Copy all"), Some(Icon::Copy), copies_all).unless(not_all);
        vec![part, all.into()]
    }

    /// Copies the whole text of the JSON view, as it is written, unless documents of the result
    /// cannot be read (SEC-061).
    pub(super) fn copy_json(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.front.firestore.refuses_all(tab) {
            self.settle(window, cx);
        } else {
            let state = &self.front.firestore;
            let text = match state.collection(tab) {
                Some(collection) => Some(collection.json_text()),
                None => state
                    .document(tab)
                    .map(|document| document.json.text().to_owned()),
            };
            if let Some(text) = text {
                clipboard::write(text, cx).detach();
            }
        }
    }

    /// What can be done with the document in `tab`.
    pub(super) fn whole_document_offers(&self, tab: TabId) -> Vec<Offer> {
        let Some(document) = self.front.firestore.document(tab) else {
            return Vec::new();
        };
        let Some(row) = document.row() else {
            return Vec::new();
        };
        let mut offers = self.change_offers(tab, Meant::one(document.spot().clone()), false);
        offers.push(Offer::Line);
        offers.extend([
            copy_text(
                tr!("Copy the document as Typed JSON"),
                fields_text(&row.fields, document.this()),
            ),
            copy_text(
                tr!("Copy as plain JSON, which loses types"),
                plain_fields_text(&row.fields, document.this()),
            ),
        ]);
        offers
    }
}
