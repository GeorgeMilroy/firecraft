//! The tab of a query that runs on several targets (FS-211, FS-300): a line for each target with
//! what was read of it, over one table of all documents. It is for reading only: a document is
//! edited in a tab of its own, and what is offered for a row is about the document of the target
//! that brought the row, in its own database and connection.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::query::DOCUMENT_NAME;
use firecraft_model::firestore::{DatabaseName, Map, Value};
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::front::firestore::collection::Rows as Loaded;
use firecraft_ui_core::app::front::firestore::columns::Arrange;
use firecraft_ui_core::app::front::firestore::many::Among;
use firecraft_ui_core::app::front::firestore::meter::words as figures;
use firecraft_ui_core::app::front::firestore::remember::Scrolled;
use firecraft_ui_core::app::front::firestore::several::choosing::path_words;
use firecraft_ui_core::app::front::firestore::several::goal::Goal;
use firecraft_ui_core::app::front::firestore::several::{Line, Several};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::{Reading, is_emulator, tab_name};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::copy::{Copied, columns_csv, reserved_name};
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::json::{fields_text, plain_fields_text};
use firecraft_ui_core::data_views::layout::{ColumnKey, value_at};
use firecraft_ui_core::data_views::list::List;
use firecraft_ui_core::data_views::rows::{DataRow, More};
use firecraft_ui_core::data_views::settings::DisplaySettings;
use firecraft_ui_core::data_views::value::{inert, show};
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::wire;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Role,
    SharedString, Subscription, Window, div, px, relative,
};

use super::super::AppView;
use super::super::areas::held;
use super::super::home::guarded;
use super::super::offers::{Deed, Offer, about};
use super::super::parts::{empty, environment_tag, loading, say, short, told};
use super::columns_copied::Wanted;
use super::copy::{copy_made, copy_text};
use super::copying::{Cells, Form, cells_words};
use super::meant::Meant;
use super::meter::of_each_kind;
use super::panes::{column_name, own_width, referred, server_counted, wide};
use super::path::is_roomy;
use super::peek::elsewhere;
use super::placed::count_costs;
use super::query::{Inputs, with_unread};
use super::show::{Showing, cell_of, id_cell, meta_shown, meta_value, of_row, text_in, went};
use super::tab::{foot_strip, middle, read};
use super::tree_copied::{column_in_part_words, in_part_words};
use crate::clipboard;
use crate::components::button::{Button, Height, Kind};
use crate::components::menu;
use crate::components::scroll::ScrollArea;
use crate::components::table::{Before, Cell, Column, Event, Places, Rows, Table};
use crate::components::tag::{Tag, Tone};
use crate::icons::{DataIcon, Draw as _, Icon};
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// The column that names the target. No field has this name: a path as it is written has no
/// slash outside of backquotes.
pub(super) const TARGET: &str = "//";

/// The bits of a row's key that say which document of its target it is. The others say which
/// target, of which there are twenty at most.
const PLACE_BITS: u32 = 26;

/// How far from its place a document is looked for when others came or went before it.
const NEAR: usize = 64;

/// One target, as the rows name it.
struct Named {
    goal: Goal,
    /// How many documents it brought.
    count: usize,
    /// The places among them of those that the local filter lets through; none while nothing is
    /// filtered.
    passes: Option<List<usize>>,
    cell: Cell,
    /// What a copy names it by: the connection, the database and the path.
    text: String,
    show: Option<Showing>,
}

impl Named {
    /// How many rows it has.
    fn shown(&self) -> usize {
        self.passes.as_ref().map_or(self.count, List::len)
    }
}

/// The documents of all targets, those of a target together.
pub(super) struct Documents {
    rows: Loaded,
    targets: Vec<Named>,
    /// The names of the columns that are shown, in their order.
    names: Vec<String>,
    /// Where the values of each are, and whether they all have one type.
    columns: HashMap<String, (ColumnKey, bool)>,
}

impl Documents {
    /// The target of the row at `at`, its number, and the place of the document among its own.
    fn target(&self, at: usize) -> Option<(usize, usize, &Named)> {
        let mut left = at;
        for (number, target) in self.targets.iter().enumerate() {
            if left < target.shown() {
                let place = match &target.passes {
                    Some(passes) => *passes.get(left)?,
                    None => left,
                };
                return Some((number, place, target));
            }
            left = left.saturating_sub(target.shown());
        }
        None
    }

    fn row(&self, at: usize) -> Option<(&Named, &DataRow)> {
        let (number, place, target) = self.target(at)?;
        let before = self.targets.iter().take(number);
        let before = before.fold(place, |sum, it| sum.saturating_add(it.count));
        Some((target, self.rows.get(before)?))
    }

    /// The fields of the document of the row at `at`.
    fn fields(&self, at: usize) -> Option<&Map> {
        Some(&self.row(at)?.1.fields)
    }

    /// Where the document of the row at `at` is, unless it was deleted since: nothing acts on that.
    fn there(&self, at: usize) -> Option<Spot> {
        let (_, row) = self.row(at)?;
        self.spot(at).filter(|_| !row.is_deleted())
    }

    /// Where the document of the row at `at` is, or was.
    fn spot(&self, at: usize) -> Option<Spot> {
        let (target, row) = self.row(at)?;
        Some(target.goal.spot_of(row))
    }

    fn value(&self, at: usize, name: &str) -> Option<Value> {
        let (target, row) = self.row(at)?;
        if name == TARGET {
            return Some(Value::String(target.text.clone()));
        }
        match &self.columns.get(name)?.0 {
            ColumnKey::Id => Some(Value::String(row.id.clone())),
            ColumnKey::Field(path) => value_at(&row.fields, path).cloned(),
            ColumnKey::Metadata(key) => meta_value(row, key),
        }
    }

    /// The text of the cell at `at` in the column `name`, uncut, as Find searches it (UX-108).
    pub(super) fn text(&self, at: usize, name: &str) -> Option<String> {
        let (target, row) = self.row(at)?;
        if name == TARGET {
            return Some(target.text.clone());
        }
        text_in(row, &self.columns.get(name)?.0, target.show.as_ref()?)
    }

    /// What tells the document at `at` from all others here.
    pub(super) fn identity(&self, at: usize) -> Option<(usize, &str)> {
        let (number, ..) = self.target(at)?;
        Some((number, &self.row(at)?.1.id))
    }

    fn this(&self, at: usize) -> Option<&DatabaseName> {
        Some(&self.row(at)?.0.show.as_ref()?.this)
    }

    /// Where the document that `before` has under `key` is here; none when it is gone, or further
    /// from its place than a few changed documents put it.
    fn found(&self, before: &Self, key: usize) -> Option<usize> {
        let was = before.row(before.place_of(key)?)?;
        let is_it = |key: &usize| {
            let now = self.place_of(*key).and_then(|at| self.row(at));
            now.is_some_and(|now| {
                was.1.id == now.1.id && was.0.goal == now.0.goal && !went(was.1, now.1)
            })
        };
        // A document that was deleted moves those after it, and an undo moves them back.
        let near = (0..=NEAR).flat_map(|by| [key.checked_sub(by), key.checked_add(by)]);
        self.place_of(near.flatten().find(is_it)?)
    }
}

impl Rows for Documents {
    fn count(&self) -> usize {
        let shown = self.targets.iter().map(Named::shown);
        shown.fold(0, usize::saturating_add)
    }

    fn cell(&self, at: usize, column: &str) -> Cell {
        let Some((target, row)) = self.row(at) else {
            return Cell::default();
        };
        if column == TARGET {
            return target.cell.clone();
        }
        let (Some((key, shared)), Some(showing)) = (self.columns.get(column), &target.show) else {
            return Cell::default();
        };
        let cell = match key {
            ColumnKey::Id => id_cell(row, false, showing),
            ColumnKey::Field(path) => {
                let value = value_at(&row.fields, path);
                cell_of(&show(value, &showing.context()), !shared)
            }
            ColumnKey::Metadata(key) => meta_shown(row, key, showing),
        };
        of_row(row, cell)
    }

    fn refers(&self, at: usize, column: &str) -> bool {
        matches!(self.value(at, column), Some(Value::Reference(_)))
    }

    /// Its ID and its target: the first cell is the same for every document of a target.
    fn name(&self, at: usize) -> Option<SharedString> {
        let (target, row) = self.row(at)?;
        Some(format!("{}, {}", inert(&row.id).0, target.text).into())
    }

    /// The number of its target and its place there, which rows of other targets do not change.
    fn key_of(&self, at: usize) -> usize {
        self.target(at).map_or(usize::MAX, |(number, place, _)| {
            number.checked_shl(PLACE_BITS).unwrap_or(usize::MAX) | place
        })
    }

    fn place_of(&self, key: usize) -> Option<usize> {
        let number = key.checked_shr(PLACE_BITS)?;
        let place = key ^ number.checked_shl(PLACE_BITS)?;
        let target = self.targets.get(number)?;
        let before = self.targets.iter().take(number);
        let before = before.fold(0_usize, |sum, it| sum.saturating_add(it.shown()));
        let row = match &target.passes {
            Some(passes) => {
                let row = passes.partition_point(|other| *other < place);
                (passes.get(row) == Some(&place)).then_some(row)
            }
            None => (place < target.count).then_some(place),
        };
        row.map(|row| before.saturating_add(row))
    }
}

/// What the table was last brought in line with.
#[derive(Clone, PartialEq)]
pub(super) struct Seen {
    revision: u64,
    loads: u64,
    arrangement: u64,
    settings: DisplaySettings,
    scale: f32,
    compact: bool,
    /// What the connections are called, with their environments.
    names: Vec<String>,
}

impl Seen {
    /// It without what changes no text: how large it is drawn.
    fn of_text(&self) -> Self {
        Self {
            scale: 1.0,
            compact: false,
            ..self.clone()
        }
    }
}

/// What the view keeps of such a tab.
pub(in crate::app) struct Pane {
    table: Option<(Entity<Table>, Rc<Documents>, Seen, Subscription)>,
    /// The width that the user gave the column of the targets, in points at the usual size. Those
    /// of the others are in the layout.
    width: Option<f32>,
    /// The lines of the targets are folded away.
    folded: bool,
    /// The controls of the local filter, and where the focus goes when one of them is gone.
    filter: Option<Inputs>,
    filtered: FocusHandle,
    /// The first control of the tab, where the focus goes when it is opened.
    first: FocusHandle,
}

type SearchedResult<'a> = (&'a Entity<Table>, &'a Rc<Documents>, Seen, Vec<String>);

/// What a connection is called that cannot be read and was not listed in this session.
pub(in crate::app) fn unread_connection() -> String {
    tr!("Connection that cannot be read")
}

/// The connection and the database of a target, as they stand beside each other.
fn beside(connection: &str, database: &str) -> String {
    tr!(
        "{connection} / {database}",
        connection = connection,
        database = inert(database).0
    )
}

impl AppView {
    /// The connection of `goal` with its environment, or that it is gone.
    fn connection_of(&self, goal: &Goal) -> String {
        let view = self.front.connections.known(&goal.connection);
        view.map_or_else(
            || {
                if self.front.connections.unread(&goal.connection).is_some() {
                    unread_connection()
                } else {
                    tr!("Connection not saved any more")
                }
            },
            connections::short_name,
        )
    }

    /// The name alone of the connection `id`, as it was last known.
    pub(in crate::app) fn connection_called(&self, id: &str) -> String {
        let connections = &self.front.connections;
        let known = connections.known(id).map(|view| view.name.clone());
        known.unwrap_or_else(|| {
            if connections.unread(id).is_some() {
                unread_connection()
            } else {
                tr!("A connection that is gone")
            }
        })
    }

    /// Whether `tab` shows a query on several targets.
    pub(in crate::app) fn is_result(&self, tab: TabId) -> bool {
        self.front.firestore.several(tab).is_some()
    }

    /// Brings the tables of the tabs in view in line with what was read.
    pub(in crate::app) fn sync_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Where a tab was scrolled to that lets go of what it read.
        let holds = |tab: TabId| self.front.workspace.tab(tab).is_some_and(|it| it.loaded());
        let left = self.results.iter().filter(|(tab, _)| !holds(**tab));
        let left = left.filter_map(|(tab, pane)| Some((*tab, pane.table.as_ref()?)));
        let scale = f64::from(Theme::of(cx).scale);
        let left: Vec<_> = left
            .map(|(tab, (table, ..))| {
                let (down, across) = table.read(cx).scrolled();
                let across = across / scale;
                (tab, Scrolled { down, across })
            })
            .collect();
        for (tab, at) in left {
            self.front.firestore.result_left_scrolled(tab, at);
        }
        let front = &self.front;
        self.results
            .retain(|tab, _| front.workspace.tab(*tab).is_some());
        for (tab, pane) in &mut self.results {
            let rows = front.firestore.several(*tab).map(Several::rows);
            if rows.is_none_or(|rows| rows.is_empty()) {
                pane.table = None;
            }
        }
        for tab in self.front.tabs_in_view(self.class) {
            if self.is_result(tab) {
                self.sync_result(tab, window, cx);
            }
        }
        if self.tab_in_front().is_some_and(|tab| self.is_result(tab)) {
            self.sync_finding(window, cx);
        }
        // A run was just asked for: the keyboard goes on in its tab.
        if self.held.to_result
            && self.dialog.is_none()
            && let Some(tab) = self.tab_in_front()
        {
            self.held.to_result = false;
            if let Some(pane) = self.results.get(&tab) {
                window.focus(&pane.first, cx);
            }
        }
    }

    fn sync_result(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let theme = Theme::of(cx);
        let mut pane = self.results.remove(&tab).unwrap_or_else(|| Pane {
            table: None,
            width: None,
            folded: false,
            filter: None,
            filtered: cx.focus_handle(),
            first: cx.focus_handle().tab_stop(true),
        });
        if let Some(several) = self.front.firestore.several(tab)
            && !several.rows().is_empty()
        {
            let lines = several.lines().iter();
            let seen = Seen {
                revision: several.revision(),
                loads: several.loads(),
                arrangement: several.laid().arrangement(),
                settings: self.front.display().0,
                scale: theme.scale,
                compact: self.class_in(tab) == LayoutClass::Compact,
                names: lines.map(|line| self.connection_of(&line.goal)).collect(),
            };
            let busy = several.is_loading();
            let ruled = seen.settings.grid_lines;
            if pane
                .table
                .as_ref()
                .is_none_or(|(_, _, was, _)| *was != seen)
            {
                let documents = Rc::new(self.documents_of(several, &seen.names));
                let of_first = several.lines().iter().find_map(|line| line.this());
                let show = of_first.map(|this| self.showing(this));
                let columns = result_columns(several, &seen, show.as_ref(), pane.width, &theme);
                if let Some((table, before, was, _)) = &mut pane.table {
                    let same = was.loads == seen.loads;
                    table.update(cx, |table, cx| {
                        table.set_ruled(ruled, cx);
                        table.set_columns(columns, cx);
                        let places = follow(&documents, before, table, same);
                        table.set_rows_at(documents.clone(), places, cx);
                    });
                    *before = documents;
                    *was = seen;
                } else {
                    let rows = documents.clone();
                    let table = cx.new(|cx| {
                        let bars = [tr!("Rows").into(), tr!("Columns").into()];
                        let name = tr!("Documents of all targets");
                        Table::new(name, bars, columns, rows, cx)
                            .numbered()
                            .movable()
                            .expands()
                            .peeks()
                            .blocks()
                            .data()
                    });
                    let events =
                        cx.subscribe_in(&table, window, move |this, _, event, window, cx| {
                            this.on_result(tab, event, window, cx);
                        });
                    pane.table = Some((table, documents, seen, events));
                }
            }
            if let Some((table, ..)) = &pane.table {
                let mut said = vec![several.count_and_more()];
                said.extend(several.counted_by_server().map(server_counted));
                table.update(cx, |table, cx| {
                    table.set_busy(busy, cx);
                    table.set_description(said.join(". "), cx);
                });
                if let Some(at) = self.front.firestore.take_result_scrolled(tab) {
                    let across = at.across * f64::from(theme.scale);
                    table.update(cx, |table, cx| {
                        // Unless the user scrolled meanwhile.
                        if table.scrolled() == (0.0, 0.0) {
                            table.scroll_back((at.down, across), cx);
                        }
                    });
                }
            }
        }
        self.sync_result_filter(tab, &mut pane.filter, window, cx);
        self.results.insert(tab, pane);
    }

    /// The controls of the filter over the result in `tab`, and where the focus goes when one of
    /// them is gone.
    pub(super) fn result_filter(&self, tab: TabId) -> Option<(Option<&Inputs>, &FocusHandle)> {
        let pane = self.results.get(&tab)?;
        Some((pane.filter.as_ref(), &pane.filtered))
    }

    fn documents_of(&self, several: &Several, names: &[String]) -> Documents {
        let all = several.lines().len();
        let targets = several.lines().iter().zip(names).enumerate();
        let targets = targets.map(|(at, (line, name))| {
            let goal = line.goal.clone();
            let text = format!(
                "{} / {}",
                beside(name, &goal.database),
                path_words(&goal.way)
            );
            let view = self.front.connections.known(&goal.connection);
            let icon = view.map_or(Icon::CircleAlert, |view| {
                connections::environment(view).icon()
            });
            // Whole, where the column has no room for it.
            let tip = tr!(
                "Target {number} of {all}: {name}",
                number = at.saturating_add(1).to_string(),
                all = all.to_string(),
                name = &text
            );
            Named {
                cell: Cell::new(text.clone()).icon(icon).tip(tip),
                count: line.rows(),
                passes: line.passes().cloned(),
                show: line.this().map(|this| self.showing(this)),
                text,
                goal,
            }
        });
        let laid = several.laid();
        let columns = laid.columns().iter();
        let shown = laid.shown_columns().iter();
        Documents {
            names: shown.map(|column| column.name()).collect(),
            targets: targets.collect(),
            rows: several.rows().clone(),
            columns: columns
                .map(|column| (column.name(), (column.key.clone(), column.kind.is_some())))
                .collect(),
        }
    }

    pub(super) fn result_table(&self, tab: TabId) -> Option<&Entity<Table>> {
        self.shown_result(tab).map(|(table, _)| table)
    }

    /// What Find searches in the result in `tab`: its table, the documents, the state they are of
    /// and the names of the columns that are shown.
    pub(super) fn searched_result(&self, tab: TabId) -> Option<SearchedResult<'_>> {
        let (table, documents, seen, _) = self.results.get(&tab)?.table.as_ref()?;
        let names = std::iter::once(TARGET.to_owned()).chain(documents.names.iter().cloned());
        Some((table, documents, seen.of_text(), names.collect()))
    }

    fn shown_result(&self, tab: TabId) -> Option<(&Entity<Table>, &Rc<Documents>)> {
        let (table, documents, ..) = self.results.get(&tab)?.table.as_ref()?;
        Some((table, documents))
    }

    /// The documents that the result in `tab` means ([`AppView::meant`]): each with the target
    /// that brought it.
    pub(super) fn meant_in_result(
        &self,
        tab: TabId,
        row: Option<usize>,
        cx: &gpui::App,
    ) -> Option<Meant> {
        let (table, documents) = self.shown_result(tab)?;
        let table = table.read(cx);
        let row = row.or(table.pointed());
        let pointed = row.and_then(|row| documents.there(row));
        let selected = table.selected_places();
        let is_in = row.is_none_or(|row| selected.contains(&row));
        if selected.is_empty() || !is_in {
            return pointed.map(Meant::one);
        }
        let all: Vec<Spot> = selected
            .iter()
            .filter_map(|row| documents.there(*row))
            .collect();
        if all.is_empty() {
            return None;
        }
        Some(Meant {
            // Nothing is changed from a result, so that nothing says how many a change leaves out.
            left_out: 0,
            one: match all.as_slice() {
                [one] => Some(one.clone()),
                _ => pointed,
            },
            all,
            among: if table.is_all_selected() {
                Among::AllSelected
            } else {
                Among::Picked
            },
            across: None,
            of: None,
        })
    }

    /// The number of the target whose row is meant with the document at `spot`: the one that is
    /// pointed at, or else one that is selected.
    pub(super) fn line_meant(&self, tab: TabId, spot: &Spot, cx: &gpui::App) -> Option<usize> {
        let (table, documents) = self.shown_result(tab)?;
        let table = table.read(cx);
        let pointed = table
            .pointed()
            .filter(|row| documents.there(*row).as_ref() == Some(spot));
        let row = pointed.or_else(|| {
            let mut selected = table.selected_places().into_iter();
            selected.find(|row| documents.there(*row).as_ref() == Some(spot))
        })?;
        documents.target(row).map(|(line, ..)| line)
    }

    // ----- what is asked of the table -----------------------------------------------------------

    fn on_result(
        &mut self,
        tab: TabId,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            Event::Opened { row, .. } => {
                let spot = self
                    .shown_result(tab)
                    .and_then(|(_, documents)| documents.spot(*row));
                self.open_spot(spot, window, cx);
            }
            Event::Peek { row, column } => self.peek_in_result(tab, *row, column, window, cx),
            Event::Beside { row, column } => {
                if let Some(spot) = self.referred_in_result(tab, *row, column) {
                    self.open_beside(spot, window, cx);
                }
            }
            Event::Copy => self.copy_result(tab, false, window, cx),
            Event::Menu {
                row: Some(row),
                column,
                at,
            } => {
                let offers = self.result_offers(tab, *row, column, cx);
                if !offers.is_empty() {
                    let name = tr!("Actions for the row");
                    self.open_menu(name, offers, menu::Place::At(*at), window, cx);
                }
            }
            Event::Resized(column, width) => {
                let width = width / Theme::of(cx).scale;
                if column.as_ref() != TARGET {
                    let how = |key| Arrange::Width(key, Some(width));
                    self.arrange(tab, column, how, window, cx);
                } else if let Some(pane) = self.results.get_mut(&tab) {
                    pane.width = Some(width);
                }
            }
            Event::Fits(column) => {
                if column.as_ref() != TARGET {
                    let how = |key| Arrange::Width(key, None);
                    self.arrange(tab, column, how, window, cx);
                    return;
                }
                if let Some(pane) = self.results.get_mut(&tab) {
                    pane.width = None;
                    if let Some((_, _, seen, _)) = &mut pane.table {
                        // Drawn anew.
                        seen.scale = 0.0;
                    }
                }
                self.settle(window, cx);
            }
            Event::Sort(_) | Event::SortToo(_) => {
                let said = tr!(
                    "The documents of each target stay together, in the order of the query. Write \
                     the order in the query to change it."
                );
                self.say_briefly(said, window, cx);
            }
            Event::Moved {
                column,
                beside,
                after,
            } => {
                // The column of the targets stays the first.
                if let Some(beside) = self.column_key(tab, beside) {
                    let place = |key| Arrange::Place(key, beside, *after);
                    self.arrange(tab, column, place, window, cx);
                }
            }
            Event::Expand { row, column } => self.expand_in_result(tab, *row, column, window, cx),
            Event::Menu {
                row: None,
                column,
                at,
            } => {
                let offers = self.result_header_offers(tab, column, cx);
                let name = tr!("Actions for the column");
                self.open_menu(name, offers, menu::Place::At(*at), window, cx);
            }
            Event::Selected | Event::Block => cx.notify(),
            // This is no list, and blocks can be taken.
            Event::Chosen(_) | Event::Turned(_) | Event::Edit(_) => {}
            Event::Fold(_) => {}
        }
    }

    /// Where the reference at `row` and `column` leads: to a database of its own project.
    fn referred_in_result(&self, tab: TabId, row: usize, column: &str) -> Option<Option<Spot>> {
        let (_, documents) = self.shown_result(tab)?;
        let Some(Value::Reference(reference)) = documents.value(row, column) else {
            return None;
        };
        let same = documents
            .this(row)
            .is_some_and(|this| this.project() == reference.database.project());
        let spot = documents.spot(row).filter(|_| same);
        Some(spot.map(|spot| referred(&spot, &reference)))
    }

    fn peek_in_result(
        &mut self,
        tab: TabId,
        row: usize,
        column: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let spot = match self.referred_in_result(tab, row, column) {
            Some(Some(spot)) => Some((spot, None)),
            Some(None) => {
                self.say_briefly(elsewhere(), window, cx);
                return;
            }
            None => self.shown_result(tab).and_then(|(_, documents)| {
                let line = documents.target(row).map(|(line, ..)| line);
                Some((documents.spot(row)?, line))
            }),
        };
        if let Some((spot, line)) = spot {
            self.peek_from(spot, line, window, cx);
        }
    }

    /// What the menu of a header offers. The documents of a target stay together, so there is no
    /// order here.
    fn result_header_offers(&self, tab: TabId, column: &str, cx: &gpui::App) -> Vec<Offer> {
        let Some(key) = self.column_key(tab, column) else {
            let mut offers = vec![self.chooser_offer(tab, false)];
            offers.extend(self.copy_result_column_offer(tab, column, cx));
            return offers;
        };
        let mut offers = self.layout_offers(tab, column);
        offers.push(Offer::Line);
        offers.push(self.filter_result_offer(tab, &key));
        offers.push(Offer::Line);
        // What is known besides the fields has no path.
        let path = match key {
            ColumnKey::Id => Some(DOCUMENT_NAME.to_owned()),
            ColumnKey::Field(path) => Some(path.format()),
            ColumnKey::Metadata(_) => None,
        };
        offers.extend(path.map(|path| copy_text(tr!("Copy the field path"), path)));
        offers.extend(self.copy_result_column_offer(tab, column, cx));
        offers
    }

    /// Adds a condition on the column `key` to the local filter: a result cannot be queried again
    /// (UX-205).
    fn filter_result_offer(&self, tab: TabId, key: &ColumnKey) -> Offer {
        let no_field = matches!(key, ColumnKey::Metadata(_));
        let laid = self.front.firestore.laid(tab);
        let kind = laid.and_then(|laid| laid.columns().iter().find(|it| it.key == *key)?.kind);
        let key = key.clone();
        Deed::does(
            tr!("Filter by this column"),
            Some(Icon::Search),
            move |this, window, cx| {
                this.change_filter(tab, |filter| filter.add_condition(&key, kind), window, cx);
            },
        )
        .note(tr!(
            "Adds a condition to the filter of the loaded rows. Nothing is sent."
        ))
        .unless(no_field.then(|| tr!("The filter has no condition on this column.")))
        .into()
    }

    /// The sheet that copies columns of `rows` of `documents`, as they are now.
    fn wanted_of_result(
        &self,
        tab: TabId,
        documents: &Rc<Documents>,
        rows: BTreeSet<usize>,
        chosen: Vec<String>,
        everything: bool,
    ) -> Wanted {
        let mut all = vec![(TARGET.to_owned(), tr!("Target"))];
        all.extend(self.named_columns(tab));
        let documents = documents.clone();
        Wanted {
            tab,
            rows: rows.len(),
            everything,
            all,
            chosen,
            untyped: (!of_one_database(&documents, &rows)).then(of_several_databases),
            source: Rc::new(move |view, columns, typed| {
                let part = || view.why_not_typed_of(tab, &documents, &rows, Some(columns));
                if let Some(why) = typed.then(part).flatten() {
                    return Err(why);
                }
                // References to other databases than the first are written with their names.
                let this = rows.first().and_then(|row| documents.this(*row));
                let this = this.ok_or_else(|| tr!("No row is selected."))?;
                Ok((cells(&documents, &rows, columns), this.clone()))
            }),
        }
    }

    /// As the header of the table of one collection has it.
    fn copy_result_column_offer(&self, tab: TabId, column: &str, cx: &gpui::App) -> Option<Offer> {
        let (table, documents) = self.shown_result(tab)?;
        let (rows, everything) = match self.block_in(tab, cx) {
            Some((_, cells)) => (cells.rows, false),
            None => {
                let table = table.read(cx);
                (table.selected_places(), table.is_all_selected())
            }
        };
        let none = rows.is_empty().then(|| tr!("No row is selected."));
        let not_all = self.front.firestore.several(tab)?.why_not_all();
        let not_all = not_all.filter(|_| everything);
        let chosen = vec![column.to_owned()];
        let wanted = self.wanted_of_result(tab, documents, rows, chosen, everything);
        let deed = self.copy_columns_offer(tr!("Copy values of the column…"), wanted);
        Some(deed.unless(none).unless(not_all).into())
    }

    /// Shows the whole value at `row` and `column` over its cell (UX-107).
    fn expand_in_result(
        &mut self,
        tab: TabId,
        row: usize,
        column: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((table, documents)) = self.shown_result(tab) else {
            return;
        };
        let name = self.called(tab, column);
        let (Some(value), Some(this), Some(document)) = (
            documents.value(row, column),
            documents.this(row).cloned(),
            documents.spot(row),
        ) else {
            return;
        };
        let table = table.clone();
        self.expand_value(tab, (&name, &value), (&document, &this), &table, window, cx);
    }

    fn expand_result_offer(&self, tab: TabId, row: usize, column: &str) -> Option<Offer> {
        let (_, documents) = self.shown_result(tab)?;
        let absent = documents.value(row, column).is_none();
        let absent = absent.then(|| self.no_value(tab, column));
        let (before, column) = (documents.clone(), column.to_owned());
        let deed = Deed::does(
            tr!("Expand value"),
            Some(Icon::Eye),
            move |this, window, cx| {
                // Others may have come before it since the menu was opened.
                let now = this.shown_result(tab);
                let row = now.and_then(|(_, now)| now.found(&before, before.key_of(row)));
                if let Some(row) = row {
                    this.expand_in_result(tab, row, &column, window, cx);
                }
            },
        );
        Some(deed.unless(absent).into())
    }

    /// Writes the query for the target of `row` alone, to start after its document (FS-207).
    fn start_in_result_offer(&self, tab: TabId, row: usize) -> Option<Offer> {
        let (_, documents) = self.shown_result(tab)?;
        let (line, _, target) = documents.target(row)?;
        let spot = documents.there(row)?;
        let refused = self.front.firestore.starting_after(tab, line, &spot).err();
        let deed = Deed::new(
            tr!("Start after this document"),
            Some(Icon::ArrowDown),
            vec![read(Reading::StartAfter(tab, line, spot))],
        );
        let note = tr!(
            "Writes the query with this start in a tab of {target}. It counts once you run it.",
            target = &target.text
        );
        Some(deed.note(note).unless(refused).into())
    }

    fn result_offers(&self, tab: TabId, row: usize, column: &str, cx: &gpui::App) -> Vec<Offer> {
        let Some((table, documents)) = self.shown_result(tab) else {
            return Vec::new();
        };
        let Some(spot) = documents.spot(row) else {
            return Vec::new();
        };
        let line = documents.target(row).map(|(line, ..)| line);
        let refers = self.referred_in_result(tab, row, column);
        let name = self.name_away(tab, &spot);
        let of_block = |Cells { rows, columns }: Cells, form: Form| {
            let documents = documents.clone();
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.write_cells(tab, &documents, &rows, Some(&columns), form, window, cx);
            }
        };
        let part = |Cells { rows, columns }: &Cells| {
            self.why_not_typed_of(tab, documents, rows, Some(columns))
        };
        let mut offers = self.block_offers(tab, row, of_block, part, cx);
        // The keys that copy mean the block then.
        let in_block = !offers.is_empty();
        let opening: Vec<Offer> = vec![
            Deed::new(
                tr!("Open in tab"),
                Some(Icon::ExternalLink),
                vec![read(Reading::Open(spot.clone()))],
            )
            .away(tr!(
                "Open the document {document} in tab",
                document = name.as_str()
            ))
            .note(tr!(
                "This result is read-only. The document can be edited in its own tab."
            ))
            .into(),
            Deed::new(
                tr!("Open in a new tab"),
                Some(Icon::Plus),
                vec![read(Reading::OpenInNewTab(spot.clone()))],
            )
            .away(tr!(
                "Open the document {document} in a new tab",
                document = name.as_str()
            ))
            .into(),
            self.peek_offer_from(&spot, line, tr!("Peek at the document"))
                .away(tr!(
                    "Peek at the document {document}",
                    document = name.as_str()
                ))
                .shortcut(Self::peek_keys().filter(|_| refers.is_none()))
                .into(),
        ];
        offers.extend(opening);
        if let Some(Some(spot)) = &refers {
            offers.extend(self.referred_offers(spot));
        }
        let mut cell: Vec<Offer> = Vec::new();
        cell.extend(self.expand_result_offer(tab, row, column));
        offers.extend(self.start_in_result_offer(tab, row));
        offers.push(Offer::Line);
        let copies = |label: String, rows: BTreeSet<usize>, column: Option<String>, form: Form| {
            // What is copied is what the menu was opened over, though more came since.
            let documents = documents.clone();
            Deed::does(label, Some(Icon::Copy), move |_, _, cx| {
                let columns = column.as_ref().map(std::slice::from_ref);
                if let Some(text) = written(&documents, &rows, columns, form) {
                    clipboard::write(text, cx).detach();
                }
            })
        };
        let one = BTreeSet::from([row]);
        let absent = documents.value(row, column).is_none();
        let absent = absent.then(|| self.no_value(tab, column));
        cell.push(
            copies(
                tr!("Copy the value"),
                one.clone(),
                Some(column.to_owned()),
                Form::Tabs,
            )
            .unless(absent.clone())
            .into(),
        );
        cell.push(
            copies(
                tr!("Copy the value as Typed JSON"),
                one.clone(),
                Some(column.to_owned()),
                Form::Typed,
            )
            .shortcut((!in_block).then(|| self.copy_json_keys()))
            .unless(absent)
            .unless(self.why_not_typed_of(tab, documents, &one, Some(&[column.to_owned()])))
            .into(),
        );
        let field = short(&self.called(tab, column));
        let of = tr!(
            "{field} of {document}",
            field = field,
            document = name.as_str()
        );
        offers.extend(about(&of, cell));
        offers.push(Offer::Line);
        offers.extend(Self::name_copies(&spot));
        let in_part = self.front.firestore.several(tab);
        let in_part = in_part.is_some_and(Several::is_partial);
        let in_part = in_part.then(|| in_part_words(1));
        let whole = [
            (tr!("Copy the document as Typed JSON"), true),
            (tr!("Copy as plain JSON, which loses types"), false),
        ]
        .map(|(label, typed)| {
            let documents = documents.clone();
            copy_made(label, Icon::Braces, move |_| {
                let (row, this) = (documents.fields(row)?, documents.this(row)?);
                Some(if typed {
                    fields_text(row, this)
                } else {
                    plain_fields_text(row, this)
                })
            })
            .unless(in_part.clone())
            .into()
        });
        if documents.there(row).is_some() {
            offers.push(self.save_file_offer(tab, line, &spot).into());
            offers.extend(about(&name, whole.into()));
        }
        offers.push(Offer::Line);
        let table = table.read(cx);
        let selected = table.selected_places();
        let is_in = selected.contains(&row);
        let rows = if is_in { selected } else { one };
        // What was selected all at once stands for everything (SEC-061).
        let everything = is_in && table.is_all_selected();
        let not_all = self.front.firestore.several(tab);
        let not_all = not_all
            .and_then(Several::why_not_all)
            .filter(|_| everything);
        let mixed = (!of_one_database(documents, &rows)).then(of_several_databases);
        let mixed = mixed.or_else(|| self.why_not_typed_of(tab, documents, &rows, None));
        for (label, form, reason) in [
            (tr!("Copy the rows with their target"), Form::Tabs, None),
            (tr!("Copy the rows as CSV with a header"), Form::Csv, None),
            (tr!("Copy the rows as Typed JSON"), Form::Typed, mixed),
        ] {
            let mut copy = copies(label, rows.clone(), None, form);
            if let Some(note) = self.hidden_from_copy(tab) {
                copy = copy.note(note);
            }
            offers.push(copy.unless(not_all.clone()).unless(reason).into());
        }
        let (rows, chosen, everything) = match self.block_around(tab, row, cx) {
            Some((_, cells)) => (cells.rows, cells.columns, false),
            None => (rows, vec![column.to_owned()], everything),
        };
        let label = tr!(
            one: "Copy columns of {count} row…",
            other: "Copy columns of {count} rows…",
            count = rows.len()
        );
        let not_all = not_all.filter(|_| everything);
        let wanted = self.wanted_of_result(tab, documents, rows, chosen, everything);
        offers.push(
            self.copy_columns_offer(label, wanted)
                .unless(not_all)
                .into(),
        );
        offers
    }

    /// Why the cells at `rows` in `columns`, or in all that are shown, are not copied as Typed
    /// JSON: in one of them stands a field of which only a part was read (FS-045).
    fn why_not_typed_of(
        &self,
        tab: TabId,
        documents: &Documents,
        rows: &BTreeSet<usize>,
        columns: Option<&[String]>,
    ) -> Option<String> {
        let state = &self.front.firestore;
        let is_in_part = |name: &String| match documents.columns.get(name) {
            Some((ColumnKey::Field(path), _)) => {
                let mut rows = rows.iter();
                state.asks_below(tab, path) && rows.any(|row| documents.value(*row, name).is_some())
            }
            _ => false,
        };
        let names = columns.unwrap_or(&documents.names);
        let name = names.iter().find(|name| is_in_part(name))?;
        Some(column_in_part_words(&self.called(tab, name)))
    }

    /// Copies the cells of `documents` at `rows` in `columns`, or in all that are shown. Whether it
    /// did: in Typed JSON a row would not say of which database it is.
    #[allow(clippy::too_many_arguments, reason = "what is copied, and where it is")]
    fn write_cells(
        &self,
        tab: TabId,
        documents: &Documents,
        rows: &BTreeSet<usize>,
        columns: Option<&[String]>,
        form: Form,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if form.is_typed() && !of_one_database(documents, rows) {
            let said =
                tr!("Nothing was copied: rows of several databases cannot be one Typed JSON text.");
            self.say_briefly(said, window, cx);
            return false;
        }
        let part = || self.why_not_typed_of(tab, documents, rows, columns);
        if let Some(why) = form.is_typed().then(part).flatten() {
            self.say_briefly(why, window, cx);
            return false;
        }
        let text = written(documents, rows, columns, form);
        let is_there = text.is_some();
        if let Some(text) = text {
            clipboard::write(text, cx).detach();
        }
        is_there
    }

    /// The copy of the keyboard: the block of cells, the active cell, or the selected rows when they
    /// are several.
    fn copy_result(
        &mut self,
        tab: TabId,
        typed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((table, documents)) = self.shown_result(tab) else {
            return;
        };
        let (table, documents) = (table.read(cx), documents.clone());
        let selected = table.selected_places();
        let several = selected.len() > 1;
        let column = table.active_column_id().to_string();
        let active = table.active().row;
        if table.is_all_selected() && self.front.firestore.refuses_all(tab) {
            self.settle(window, cx);
            return;
        }
        let rows = if several {
            selected
        } else {
            active.into_iter().collect()
        };
        let form = if typed { Form::Typed } else { Form::Tabs };
        if let Some((_, Cells { rows, columns })) = self.block_in(tab, cx) {
            self.write_cells(tab, &documents, &rows, Some(&columns), form, window, cx);
            return;
        }
        let column = (!several).then_some(column);
        let columns = column.as_ref().map(std::slice::from_ref);
        if self.write_cells(tab, &documents, &rows, columns, form, window, cx)
            && several
            && let Some(note) = self.hidden_from_copy(tab)
        {
            self.say_briefly(note, window, cx);
        }
    }

    /// What the menus offer for the row and the column that are pointed at, for the palette.
    pub(super) fn pointed_in_result(&self, tab: TabId, cx: &gpui::App) -> Vec<Offer> {
        let Some((table, _)) = self.shown_result(tab) else {
            return Vec::new();
        };
        let table = table.read(cx);
        let column = table.active_column_id().to_string();
        let row = table.pointed();
        let mut offers = row.map_or_else(Vec::new, |row| self.result_offers(tab, row, &column, cx));
        // One that is selected without being pointed at is peeked at too.
        let meant = self.meant(tab, None, cx).filter(|_| row.is_none());
        if let Some(spot) = meant.and_then(|meant| meant.one) {
            let line = self.line_meant(tab, &spot, cx);
            let document = self.name_away(tab, &spot);
            let peek = self.peek_offer_from(&spot, line, tr!("Peek at the document"));
            let peek = peek.away(tr!("Peek at the document {document}", document = document));
            offers.push(peek.shortcut(Self::peek_keys()).into());
        }
        let header = self.result_header_offers(tab, &column, cx);
        offers.extend(self.column_offer(tab, &column, header));
        offers
    }

    /// Counting the documents of every target, or having the totals of the query calculated.
    fn result_totals_offers(&self, tab: TabId) -> Vec<Offer> {
        let Some(several) = self.front.firestore.several(tab) else {
            return Vec::new();
        };
        let (running, shown) = several.totals();
        let why_not = if several.is_read() {
            running.then(|| tr!("The totals are being calculated."))
        } else {
            Some(tr!("It is not loaded yet."))
        };
        let asks = |label: String, reading: Reading| {
            // What is shown of it stands with the targets.
            Deed::does(label, Some(Icon::Info), move |this, window, cx| {
                if let Some(pane) = this.results.get_mut(&tab) {
                    pane.folded = false;
                }
                this.perform(read(reading.clone()), window, cx);
            })
            .note(count_costs())
            .unless(why_not.clone())
            .into()
        };
        let mut offers = vec![asks(
            tr!("Count the documents of each target"),
            Reading::CountShown(tab),
        )];
        if several.has_totals() {
            let label = tr!("Calculate the totals of each target");
            offers.push(asks(label, Reading::Calculate(tab)));
        }
        if shown && !running {
            let hide = vec![read(Reading::HideTotals(tab))];
            offers.push(Deed::new(tr!("Hide the totals"), Some(Icon::X), hide).into());
        }
        offers.push(Offer::Line);
        offers
    }

    /// What can be done with the tab itself.
    pub(super) fn result_here(&self, tab: TabId) -> Vec<Offer> {
        let laid = self.front.firestore.laid(tab);
        let find = self
            .find_offer()
            .filter(|_| self.tab_in_front() == Some(tab));
        let mut offers: Vec<Offer> = find.into_iter().collect();
        let several = self.front.firestore.several(tab);
        let filter = several.filter(|it| self.is_low && !it.rows().is_empty());
        let filter = filter.and_then(|several| several.filter());
        offers.extend(filter.map(|filter| Self::unfold_filter_offer(tab, filter, None)));
        offers.extend(self.result_totals_offers(tab));
        offers.extend([
            self.chooser_offer(tab, laid.is_none_or(|laid| laid.columns().is_empty())),
            self.views_offer(tab),
            Offer::Line,
            Self::page_size_offer(tab).into(),
            self.clear_offer(tab).into(),
        ]);
        offers
    }

    // ----- what is drawn ------------------------------------------------------------------------

    pub(in crate::app) fn result_view(
        &self,
        tab: TabId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let several = self.front.firestore.several(tab)?;
        let loaded = self.front.workspace.tab(tab).is_some_and(|it| it.loaded());
        // What was asked of the history may have gone while the tab was loaded.
        let loaded = loaded && !(several.is_lost() && several.asked().is_none());
        let mut parts = vec![self.result_bar(tab, several, loaded, theme, cx)];
        if loaded {
            parts.extend(self.result_body(tab, several, theme, cx));
        } else {
            parts.push(self.result_not_loaded(tab, several, theme, cx));
        }
        let emulated = several.lines().iter().all(|line| {
            let connection = self.front.connections.known(&line.goal.connection);
            connection.is_some_and(is_emulator)
        });
        parts.extend(self.waiting_line(tab, emulated, theme));
        let view = div()
            .id("query-result")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(theme.colors.canvas)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if keys::is(this.copy_json_shortcut(), event) {
                    cx.stop_propagation();
                    this.copy_result(tab, true, window, cx);
                }
                if event.keystroke.key == "escape" && this.close_finding(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .children(parts);
        Some(view.into_any_element())
    }

    /// The table of the result in `tab`, for the focus.
    pub(super) fn result_focus(&self, tab: TabId, cx: &App) -> Option<FocusHandle> {
        let (table, ..) = self.results.get(&tab)?.table.as_ref()?;
        Some(table.focus_handle(cx))
    }

    fn result_bar(
        &self,
        tab: TabId,
        several: &Several,
        loaded: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let pane = self.results.get(&tab);
        let refresh = Button::icon_only("refresh", Icon::RefreshCw, tr!("Refresh"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .shortcut(keys::shown(if self.is_web() {
                shortcuts::REFRESH_WEB
            } else {
                shortcuts::REFRESH
            }));
        let refresh = match pane {
            Some(pane) => refresh.focus(pane.first.clone()),
            None => refresh,
        };
        let refresh = if loaded {
            refresh.on_click(self.on(read(Reading::Refresh(tab)), cx))
        } else {
            refresh.disabled(tr!("It is not loaded yet."))
        };
        let asked = several.in_short().unwrap_or_else(|| {
            if several.asked().is_some() {
                tr!("Every document, in the order of their IDs")
            } else {
                // It is read when the tab is loaded.
                tr!("The query that ran last")
            }
        });
        let title = tr!(
            one: "Query on {count} target",
            other: "Query on {count} targets",
            count = several.lines().len()
        );
        // Beside other panes, each says itself where its documents are (UX-022).
        let environment = self.is_split().then(|| {
            let mixed = self.front.mixed(tab).map(|mixed| mixed.environment());
            mixed.or_else(|| {
                let mut lines = several.lines().iter();
                let of = |line: &Line| self.front.connections.known(&line.goal.connection);
                lines.find_map(of).map(connections::environment)
            })
        });
        let environment = environment.flatten().map(|environment| {
            div()
                .flex_none()
                .child(environment_tag(environment))
                .into_any_element()
        });
        let folded = pane.is_some_and(|pane| pane.folded);
        let targets = loaded.then(|| {
            Button::new("targets", tr!("Targets"))
                .tip(tr!("Shows what was read of each target over the documents"))
                .height(Height::Compact)
                .pressed(!folded)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(pane) = this.results.get_mut(&tab) {
                        pane.folded = !folded;
                    }
                    cx.notify();
                }))
        });
        // Where there is less room, the menu beside it offers it alone.
        let columns = loaded && is_roomy(self.class_in(tab));
        let columns = columns.then(|| self.columns_button(tab, Some(several.laid()), cx));
        let actions = self.menu_button(
            "tab-actions",
            tr!("Actions for the result"),
            move |this| this.result_here(tab),
            cx,
        );
        let bar = div()
            .id("tab-bar")
            .semantics(Role::Toolbar, tr!("Query and targets"), States::default())
            .flex_none()
            .w_full()
            .p(theme.space.s)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.s)
            .bg(c.surface)
            .border_b(theme.hairline)
            .border_color(c.border)
            .children(environment)
            .child(refresh)
            .child(
                div()
                    .flex_1()
                    .min_w(px(theme.widths.tab[1]))
                    .flex()
                    .flex_col()
                    .child(say(&title, Type::Button, c.text, theme))
                    .child(say(&asked, Type::Caption, c.text_secondary, theme)),
            )
            .children(targets)
            .children(columns)
            .child(actions);
        let focus = (self.tab_in_front() == Some(tab)).then_some(&self.areas.toolbar);
        held(focus, bar).w_full().into_any_element()
    }

    fn result_not_loaded(
        &self,
        tab: TabId,
        several: &Several,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if several.is_lost() && several.asked().is_none() {
            let text = tr!(
                "What ran here is not in the history on this device any more, so it cannot be run \
                 again. Run the query on its targets from the tab of a collection."
            );
            let title = tr!("The query was not kept");
            return middle(
                "not-kept",
                empty(Icon::History, &title, &text, None, theme),
                theme,
            );
        }
        let pages = self.front.page_size(tab);
        let mut what = vec![tr!(
            one: "Loading it runs the query on {count} target again: up to {pages} documents \
                  of it.",
            other: "Loading it runs the query on {count} targets again: up to {pages} documents \
                    of each.",
            count = several.lines().len(),
            pages = pages.to_string()
        )];
        if self.is_billed(several) {
            what.push(tr!("Each document counts as one read."));
        }
        let names: Vec<String> = several
            .lines()
            .iter()
            .map(|line| self.target_words(line))
            .collect();
        let load = Button::new("load", tr!("Load"))
            .icon(Icon::RefreshCw)
            .kind(Kind::Primary)
            .on_click(self.on(read(Reading::Load(tab)), cx));
        let list = names
            .iter()
            .map(|name| say(name, Type::Small, theme.colors.text_secondary, theme));
        let content = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(theme.space.m)
            .child(empty(
                Icon::History,
                &tr!("Not loaded"),
                &what.join(" "),
                Some(load.into_any_element()),
                theme,
            ))
            .children(list);
        middle("not-loaded", content, theme)
    }

    /// Whether what one of the targets reads is billed.
    pub(in crate::app) fn is_billed(&self, several: &Several) -> bool {
        several.lines().iter().any(|line| {
            let view = self.front.connections.known(&line.goal.connection);
            view.is_some_and(|view| !is_emulator(view))
        })
    }

    fn target_words(&self, line: &Line) -> String {
        let name = beside(&self.connection_of(&line.goal), &line.goal.database);
        format!("{name} / {}", path_words(&line.goal.way))
    }

    fn result_body(
        &self,
        tab: TabId,
        several: &Several,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        let folded = self.results.get(&tab).is_some_and(|pane| pane.folded);
        if several.asked().is_none() && several.is_loading() {
            let text = tr!("Reading the query from this device");
            return vec![self.reading(tab, &text, theme, cx)];
        }
        if let (Some(halted), Some(line)) = (&several.halted, several.lines().first()) {
            let spot = line.goal.spot();
            let again = Reading::Again(tab);
            parts.push(self.halted_over(("halted", None), halted, &spot, again, theme, cx));
        }
        if !folded {
            parts.push(self.targets(tab, several, theme, cx));
        }
        parts.extend(self.filter_panel(tab, theme, cx));
        parts.extend(self.find_bar(tab, theme, cx));
        if several.passed() == Some(0) && !several.rows().is_empty() {
            let text = tr!("None of the loaded rows passes the filter.");
            parts.push(middle(
                "none-passes",
                empty(Icon::Inbox, &tr!("No rows"), &text, None, theme),
                theme,
            ));
            parts.push(self.result_foot(tab, several, theme, cx));
            return parts;
        }
        let table = self.shown_result(tab).map(|(table, _)| table.clone());
        let text = match table {
            Some(table) if !several.rows().is_empty() => {
                parts.push(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(table)
                        .into_any_element(),
                );
                None
            }
            _ if several.is_loading() => Some(tr!("Running the query")),
            _ if several.asks().is_some() => Some(tr!("Nothing is read before you answer.")),
            _ if several.is_read() => Some(tr!("No document that was read can be shown.")),
            _ => Some(tr!("No target was read.")),
        };
        parts.extend(text.map(|text| {
            let text = if several.is_read() && several.unread() == 0 && !several.is_loading() {
                tr!("No document matches the query.")
            } else {
                text
            };
            middle(
                "no-rows",
                say(&text, Type::Small, theme.colors.text_secondary, theme),
                theme,
            )
        }));
        parts.push(self.result_foot(tab, several, theme, cx));
        parts
    }

    /// The summary: a line for each target, with its error when it has one.
    fn targets(
        &self,
        tab: TabId,
        several: &Several,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lines = several.lines().iter().enumerate();
        let lines: Vec<AnyElement> = lines
            .map(|(at, line)| self.target_line(tab, several, at, line, theme, cx))
            .collect();
        let content = div()
            .id("target-lines")
            .semantics(Role::List, tr!("Targets"), States::default())
            .w_full()
            .flex()
            .flex_col()
            .children(lines);
        div()
            .flex_none()
            .w_full()
            // Enough of the documents stays in view.
            .max_h(relative(theme.widths.query.refusal))
            .flex()
            .flex_col()
            .bg(theme.colors.surface)
            .border_b(theme.hairline)
            .border_color(theme.colors.border)
            .child(
                ScrollArea::new(
                    "targets-scroll",
                    [tr!("Targets").into(), tr!("Targets, across").into()],
                    content,
                )
                .beside_bar(theme.space.m)
                .down_only(),
            )
            .into_any_element()
    }

    fn target_line(
        &self,
        tab: TabId,
        several: &Several,
        at: usize,
        line: &Line,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let name = self.target_words(line);
        let state = target_state(line);
        let unread = (line.unread() > 0).then(|| {
            tr!(
                one: "{count} cannot be read here",
                other: "{count} cannot be read here",
                count = line.unread()
            )
        });
        // Its later pages can have been read at another time than its first (FS-011).
        let times = line.two_times().map(|(first, last)| {
            tr!(
                "The rows are of two times: {first} and {last}",
                first = self.read_at(first),
                last = self.read_at(last)
            )
        });
        // Two targets of one database share its reads, which stand with the first of them.
        let base = line.goal.base();
        let mut before = several.lines().iter().take(at);
        let is_first = before.all(|line| line.goal.base() != base);
        let view = self.front.connections.known(&line.goal.connection);
        let reads = view.filter(|_| is_first).map(|view| {
            let emulator = is_emulator(view);
            let meter = &self.front.firestore.meter;
            let own = meter.of_tab(&tab_name(tab), &base, emulator);
            let shown = figures(&own, self.front.firestore.edition(&base)).shown;
            if emulator {
                tr!("{figures} from this database, not billed", figures = shown)
            } else {
                tr!("{figures} from this database", figures = shown)
            }
        });
        let spoken: Vec<String> = [
            Some(name.clone()),
            // Its last sentence ends where the next part begins.
            Some(state.trim_end_matches('.').to_owned()),
            times.clone(),
            unread.clone(),
            reads.clone(),
        ]
        .into_iter()
        .flatten()
        .collect();
        let view = view.filter(|_| line.away().is_none());
        let icon = view.map_or(Icon::CircleAlert, |view| {
            connections::environment(view).icon()
        });
        let again = if line.is_stale() {
            Reading::ReadTarget(tab, at)
        } else {
            Reading::MoreOf(tab, at)
        };
        // What stays of one that was not read again, or whose changed document was not, can be gone
        // on from where it ends.
        let can_go_on = line.halted.is_none() || line.is_stale();
        // While its page is on its way the button stays, and the focus on it.
        let more = (line.has_next() && can_go_on) || line.reads_on();
        let more = (more && !several.is_running()).then(|| {
            let reads = line.reads_on().then(|| tr!("A page is being read."));
            let button = Button::new(
                ("load-more", at),
                tr!("Load more from {name}", name = &name),
            )
            .shown(tr!("Load more"))
            .height(Height::Compact)
            .on_click(self.on(read(Reading::MoreOf(tab, at)), cx));
            guarded(button, reads.as_deref())
        });
        // What was agreed to was read before it was its turn, or its connection was away then.
        let not_read = several.can_read_alone(at) && line.halted.is_none();
        let not_read = not_read.then(|| {
            let button = Button::new(("read-target", at), tr!("Read {name}", name = &name))
                .shown(tr!("Read it"))
                .height(Height::Compact)
                .on_click(self.on(read(Reading::ReadTarget(tab, at)), cx));
            guarded(button, several.why_not_alone().as_deref())
        });
        let halted = line.halted.as_ref().filter(|_| !line.gone);
        let halted = halted.map(|halted| {
            div().id(("target-halted", at)).w_full().child(self.halted(
                halted,
                &line.goal.spot(),
                again.clone(),
                theme,
                cx,
            ))
        });
        let totals = self.target_totals(tab, at, line, theme, cx);
        div()
            .id(("target", at))
            .semantics(Role::ListItem, spoken.join(", "), States::default())
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .px(theme.space.m)
            .py(theme.space.xs)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.s)
                    .child(icon.draw(theme.icon_xs, c.text_secondary))
                    .child(say(&name, Type::Small, c.text, theme))
                    .child(say(&state, Type::Caption, c.text_secondary, theme))
                    .children(
                        times.map(|times| say(&times, Type::Caption, c.text_secondary, theme)),
                    )
                    .children(unread.map(|text| {
                        Tag::new(("target-unread", at), text)
                            .tone(Tone::Warning)
                            .icon(Icon::CircleAlert)
                    }))
                    .children(
                        reads.map(|reads| say(&reads, Type::Caption, c.text_secondary, theme)),
                    )
                    .children(more)
                    .children(not_read),
            )
            .children(totals)
            .children(halted)
            .into_any_element()
    }

    /// What was calculated of the target `line`, or why it was not.
    fn target_totals(
        &self,
        tab: TabId,
        at: usize,
        line: &Line,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let totals = line.totals();
        let shown = if totals.is_running() {
            let text = tr!("Calculating the totals");
            loading(("calculating", at), &text, theme).into_any_element()
        } else if let Some(halted) = totals.halted() {
            let again = Reading::CalculateAgain(tab);
            self.halted(halted, &line.goal.spot(), again, theme, cx)
                .into_any_element()
        } else {
            let more = (line.unread() > 0).then(with_unread);
            // The foot says once that they are there, and not each target of twenty.
            let more = more.into_iter().collect();
            self.calculated(
                totals.shown()?,
                line.this()?,
                more,
                States::default(),
                theme,
            )
        };
        let name = tr!("Totals of {target}", target = self.target_words(line));
        Some(
            div()
                .id(("target-totals", at))
                .semantics(Role::Group, name, States::default())
                .w_full()
                .flex()
                .child(shown)
                .into_any_element(),
        )
    }

    fn result_foot(
        &self,
        tab: TabId,
        several: &Several,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let (done, failed) = several.counted();
        let mut said = vec![several.count()];
        said.extend(several.marks().said());
        said.push(tr!(
            "{done} of {all} targets read",
            done = done.to_string(),
            all = several.lines().len().to_string()
        ));
        if failed > 0 {
            said.push(tr!(
                one: "{count} target is not complete",
                other: "{count} targets are not complete",
                count = failed
            ));
        }
        if several.unread() > 0 {
            said.push(tr!(
                one: "{count} document cannot be read here",
                other: "{count} documents cannot be read here",
                count = several.unread()
            ));
        }
        said.extend(self.block_taken(tab, cx).map(cells_words));
        if let Some((table, documents)) = self.shown_result(tab) {
            let is_gone = |key: usize| {
                let row = documents.place_of(key).and_then(|at| documents.row(at));
                row.is_some_and(|(_, row)| row.is_deleted())
            };
            let is_gone = (several.marks().deleted > 0).then_some(is_gone);
            let at = (tab, several.revision());
            said.extend(self.selected_words(at, table.read(cx).selected(), is_gone));
        }
        let laid = several.laid();
        if let Some(name) = laid.saved_view() {
            said.push(tr!("Saved view: {name}", name = inert(name).0));
        }
        if laid.hidden_columns() > 0 {
            said.push(tr!(
                one: "{count} column hidden",
                other: "{count} columns hidden",
                count = laid.hidden_columns()
            ));
        }
        if laid.not_shown() > 0 {
            said.push(tr!(
                one: "{count} field has no column",
                other: "{count} fields have no column",
                count = laid.not_shown()
            ));
        }
        // Those of each database stand with its target (FS-140), so that this stays short.
        let own = self.of_its_databases(several, |meter, spot, emulator| {
            meter.of_tab(&tab_name(tab), spot, emulator)
        });
        let edition = self.edition_of(several);
        let [billed, local] = own.map(|sum| sum.map(|sum| figures(&sum, edition).shown));
        said.extend(of_each_kind(billed.as_deref(), local.as_deref()));
        let partial = several.is_partial().then(|| {
            Tag::new(
                "partial",
                tr!("Partial documents: only chosen fields were read"),
            )
            .tone(Tone::Info)
            .icon(Icon::Info)
        });
        let calculated = several.calculated();
        let calculated = (calculated > 0).then(|| {
            let said = tr!(
                one: "Totals of {count} target calculated",
                other: "Totals of {count} targets calculated",
                count = calculated
            );
            let ink = (Type::Caption, c.text_secondary);
            told("calculated", &said, &said, ink, theme)
        });
        let calculating = several.totals().0.then(|| {
            Button::new("stop-totals", tr!("Stop calculating"))
                .stops()
                .height(Height::Compact)
                .on_click(self.on(read(Reading::StopCalculating(tab)), cx))
        });
        let filter = several.filter();
        let filter = filter.filter(|_| !self.is_low && !several.rows().is_empty());
        let filter = filter.map(|filter| Self::filter_button(tab, filter, None, cx));
        let stop = several.is_loading().then(|| {
            Button::new("stop", tr!("Stop"))
                .stops()
                .height(Height::Compact)
                .on_click(self.on(read(Reading::Stop(tab)), cx))
        });
        foot_strip("result-foot", theme)
            .when(!self.is_low, |el| el.min_h(theme.control))
            .children(partial)
            .children(said.into_iter().enumerate().map(|(at, said)| {
                if at == 0 && !several.is_loading() {
                    let ink = (Type::Caption, c.text);
                    return told("loaded", &said, &several.count_and_more(), ink, theme);
                }
                let ink = if at == 0 { c.text } else { c.text_secondary };
                say(&said, Type::Caption, ink, theme)
            }))
            .children(calculated)
            .child(div().flex_1())
            .children(stop)
            .children(calculating)
            .children(filter)
            .into_any_element()
    }
}

/// How far a target was read, in words.
fn target_state(line: &Line) -> String {
    if line.gone {
        return tr!("Its connection is not saved any more, so nothing is read from it.");
    }
    let read = read_state(line);
    match line.away() {
        Some(why) => tr!("{state}. {why}", state = read, why = why),
        None => read,
    }
}

fn read_state(line: &Line) -> String {
    let loaded = tr!(
        one: "{count} document loaded",
        other: "{count} documents loaded",
        count = line.loaded()
    );
    if line.is_loading() {
        return tr!("{loaded}, reading", loaded = loaded);
    }
    if line.not_read {
        return tr!("Not read: what you agreed to read was reached before it.");
    }
    if !line.is_read() {
        return tr!("Not read");
    }
    match line.more() {
        _ if line.is_before() => tr!("{loaded}, not read again with the others", loaded = loaded),
        _ if line.is_stale() => tr!(
            "{loaded}, and what is shown may be from before a change",
            loaded = loaded
        ),
        More::None => tr!("{loaded}, all there are", loaded = loaded),
        _ => tr!("{loaded}, more may exist", loaded = loaded),
    }
}

/// What `table`, over `before`, keeps among `now`: the same documents, wherever they are.
fn follow(now: &Documents, before: &Documents, table: &Table, same: bool) -> Places {
    let kept = table.places(false);
    let place = |row: usize| now.found(before, before.key_of(row)).filter(|_| same);
    let found = |keys: &BTreeSet<usize>| -> BTreeSet<usize> {
        let keys = keys.iter().filter(|_| same);
        let keys = keys.filter_map(|key| Some(now.key_of(now.found(before, *key)?)));
        keys.collect()
    };
    let active = kept.active.and_then(place);
    // What Escape goes back to while rows are dragged over.
    let was = kept.before.map(|kept| {
        let active = kept.active.and_then(place);
        Before {
            active: active.or(kept.active),
            anchor: place(kept.anchor).unwrap_or(kept.anchor),
            pointed: kept.pointed && active.is_some(),
            selected: table.selected_before().map(|keys| found(keys)),
            block: kept
                .block
                .filter(|rows| rows.clone().all(|row| place(row) == Some(row))),
        }
    });
    Places {
        active: active.or(kept.active),
        anchor: place(kept.anchor).unwrap_or(kept.anchor),
        pointed: kept.pointed && active.is_some(),
        steady: same
            && table
                .taken()
                .is_none_or(|mut taken| taken.all(|row| place(row) == Some(row))),
        selected: Some(found(table.selected())),
        before: was,
    }
}

fn result_columns(
    several: &Several,
    seen: &Seen,
    show: Option<&Showing>,
    target: Option<f32>,
    theme: &Theme,
) -> Vec<Column> {
    let [narrow, widest] = theme.widths.column;
    let sides =
        2.0 * f32::from(theme.space.s) + f32::from(theme.icon_xs) + f32::from(theme.space.s);
    let of_target = several.lines().iter().zip(&seen.names).map(|(line, name)| {
        let text = beside(name, &line.goal.database);
        let path = path_words(&line.goal.way);
        text.chars()
            .count()
            .saturating_add(path.chars().count())
            .saturating_add(3)
    });
    let longest = wide(of_target.max().unwrap_or(0), theme) + sides;
    // In a narrow window there is to be room for the documents beside it.
    let most = if seen.compact { narrow * 2.0 } else { widest };
    let target = target.map(|width| width * theme.scale);
    let target = target.unwrap_or_else(|| longest.min(most));
    let mut all = vec![Column::new(TARGET, tr!("Target"), target.clamp(narrow, widest)).pinned()];
    let laid = several.laid();
    all.extend(laid.shown_columns().iter().map(|column| {
        let name = column.name();
        let is_id = column.key == ColumnKey::Id;
        let label = laid.label(column);
        let kind = column.kind.filter(|_| !is_id);
        let said = kind.map(type_name);
        let head = label.chars().count().saturating_add(
            said.as_ref()
                .map_or(0, |said| said.chars().count().saturating_add(3)),
        );
        let width = laid.width_of(&column.key).map(|width| width * theme.scale);
        let width = width.unwrap_or_else(|| own_width(column, (head, 0.0), show, theme));
        let mut drawn = Column::new(name, label, width.clamp(narrow, widest));
        if let (Some(kind), Some(said)) = (kind, said) {
            drawn = drawn.type_icon(DataIcon::of(kind)).kind(said);
        }
        // In a narrow window the target alone keeps its place, or nothing else has room.
        if laid.is_pinned(&column.key) && !seen.compact {
            drawn = drawn.pinned();
        }
        drawn
    }));
    all
}

/// Whether the rows at `rows` are all of one database of one connection: a text that does not name
/// the target would hide where each came from, and a reference is only right in its own.
fn of_one_database(documents: &Documents, rows: &BTreeSet<usize>) -> bool {
    let all = rows.iter();
    let mut all = all.map(|row| Some(documents.target(*row)?.2.goal.base()));
    let first = all.next();
    first.is_none_or(|first| all.all(|this| this == first))
}

fn of_several_databases() -> String {
    tr!(
        "The rows are of several databases, and Typed JSON does not say which. Select rows of one \
         database."
    )
}

/// The cells at `rows` in the columns named `names`.
fn cells(documents: &Documents, rows: &BTreeSet<usize>, names: &[String]) -> Copied {
    let header = |name: &String| match (name == TARGET, documents.columns.get(name)) {
        (true, _) => reserved_name(wire!("target")),
        (_, Some((key, _))) => column_name(key, name),
        _ => name.clone(),
    };
    let row = |at: &usize| {
        names
            .iter()
            .map(|name| documents.value(*at, name))
            .collect()
    };
    Copied {
        headers: names.iter().map(header).collect(),
        rows: rows.iter().map(row).collect(),
    }
}

/// The cells at `rows` in the columns as they are shown, or in `columns` alone, as text. Whole
/// rows begin with their target. Each row is written as a value of its own database.
fn written(
    documents: &Documents,
    rows: &BTreeSet<usize>,
    columns: Option<&[String]>,
    form: Form,
) -> Option<String> {
    let names: Vec<String> = match columns {
        Some(columns) => columns.to_vec(),
        None => {
            let names = documents.names.iter().cloned();
            std::iter::once(TARGET.to_owned()).chain(names).collect()
        }
    };
    let row = |at: usize| cells(documents, &BTreeSet::from([at]), &names);
    let first = documents.this(*rows.first()?)?;
    Some(match form {
        Form::Typed | Form::Plain => form.write(&cells(documents, rows, &names), first),
        Form::Tabs => {
            let lines = rows
                .iter()
                .filter_map(|at| Some(form.write(&row(*at), documents.this(*at)?)));
            lines.collect::<Vec<_>>().join("\n")
        }
        Form::Csv => {
            let mut text = columns_csv(&cells(documents, &BTreeSet::new(), &names), first);
            let head = text.len();
            for at in rows {
                let one = columns_csv(&row(*at), documents.this(*at)?);
                text.push_str(one.get(head..)?);
            }
            text
        }
    })
}
