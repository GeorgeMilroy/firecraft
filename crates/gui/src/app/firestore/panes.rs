//! The tables, trees and texts of the Firestore tabs, which keep their place, their selection
//! and their focus from frame to frame. [`AppView::sync_panes`] brings those of the tab in front
//! in line with what was read; the others wait until their tab is shown.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Display;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, FieldPath, Reference, Value};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::{
    Collection, Column as Known, DataView, Detailed, PanelsSeen, Sort, TableView,
};
use firecraft_ui_core::app::front::firestore::columns::Arrange;
use firecraft_ui_core::app::front::firestore::document::Section;
use firecraft_ui_core::app::front::firestore::query::in_short;
use firecraft_ui_core::app::front::firestore::query::totals::Totals;
use firecraft_ui_core::app::front::firestore::remember::Scrolled;
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::copy::{id_name, reserved_name};
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::json_state::{
    EditOffer, JsonForm, JsonSource, JsonViewInput, JsonViewState, Prepared,
};
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::data_views::picked::picked_text;
use firecraft_ui_core::data_views::previews::RecordPreview;
use firecraft_ui_core::data_views::rows::DataRow;
use firecraft_ui_core::data_views::settings::DisplaySettings;
use firecraft_ui_core::data_views::tree_nodes::NodePath;
use firecraft_ui_core::data_views::value::{self, characters_of};
use firecraft_ui_core::dates::{SystemTime, number};
use firecraft_ui_core::tokens::data::CARD_FIELDS;
use gpui::prelude::*;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable as _, ScrollHandle, SharedString, Subscription,
    Window, point, px,
};

use super::super::AppView;
use super::inspector::Rest;
use super::panel_rows::Items;
use super::panels::{Panels, PlaceOf};
use super::query::Inputs;
use super::show::{Documents, KIND, LINE, Lead, Lines, NAME, Nodes, Showing, VALUE, fields_of};
use super::writing::cell;
use crate::components::Use;
use crate::components::cards::{self, Cards, Line};
use crate::components::details::{Details, Dismissed, Opened};
use crate::components::table::{
    Before, Column, Event, Order, Places, Rows, Table, near, to_f64, whole,
};
use crate::icons::DataIcon;
use crate::theme::Theme;

/// The ways a tab shows its data, each with a view of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Way {
    Table,
    Cards,
    Tree,
    Json,
    /// The lines of the panel at this level (UX-214).
    Panel(usize),
}

impl Way {
    /// Whether it shows the documents that the tab is of, on which its query was run.
    pub(super) const fn is_of_the_tab(self) -> bool {
        !matches!(self, Self::Panel(1..))
    }
}

/// The view of one way.
#[derive(Clone)]
pub(super) enum Surface {
    Grid(Entity<Table>),
    Cards(Entity<Cards>),
}

/// The rows behind a view.
#[derive(Clone)]
pub(super) enum Held {
    Documents(Rc<Documents>),
    Nodes(Rc<Nodes>),
    Lines(Rc<Lines>),
    Items(Rc<Items>),
}

impl Held {
    /// Where the rows that `before` shows at `rows` are now, by what they show: rows that come or
    /// go before one give it another place. With `or_above`, what is folded away is where that
    /// which folds it is.
    pub(super) fn places_from(
        &self,
        before: &Self,
        rows: &BTreeSet<usize>,
        or_above: bool,
    ) -> HashMap<usize, usize> {
        match (self, before) {
            (Self::Documents(now), Self::Documents(before)) => now.places_from(before, rows),
            (Self::Nodes(now), Self::Nodes(before)) => now.places_from(before, rows, or_above),
            (Self::Lines(now), Self::Lines(before)) => now.places_from(before, rows, or_above),
            (Self::Items(now), Self::Items(before)) => now.places_from(before, rows),
            _ => HashMap::new(),
        }
    }

    /// What a table over `before` keeps, as it is among these rows. What is not there any more
    /// leaves its place to what stands there now, and is neither selected nor pointed at.
    /// `folded` is what is selected and folded away, before and after.
    fn follow(&self, before: &Self, kept: Places, folded: &mut Folded) -> Places {
        let ends = kept.active.into_iter().chain([kept.anchor]).collect();
        let ends = self.places_from(before, &ends, true);
        let now = |row: usize| ends.get(&row).copied().unwrap_or(row);
        let there = kept.active.is_some_and(|row| ends.contains_key(&row));
        Places {
            active: kept.active.map(now),
            anchor: now(kept.anchor),
            pointed: kept.pointed && there,
            steady: kept.steady,
            before: kept.before.map(|kept| self.follow_before(before, kept)),
            selected: kept
                .selected
                .map(|selected| self.selection_from(before, &selected, folded)),
        }
    }

    /// As [`Self::follow`], for what Escape goes back to while rows are dragged over. What is
    /// folded away since is not selected again.
    fn follow_before(&self, before: &Self, kept: Before) -> Before {
        let ends = kept.active.into_iter().chain([kept.anchor]).collect();
        let ends = self.places_from(before, &ends, true);
        let now = |row: usize| ends.get(&row).copied().unwrap_or(row);
        let selected = |rows| self.places_from(before, &rows, false).into_values();
        Before {
            active: kept.active.map(now),
            anchor: now(kept.anchor),
            pointed: kept.pointed && kept.active.is_some_and(|row| ends.contains_key(&row)),
            selected: kept.selected.map(|rows| selected(rows).collect()),
            block: kept
                .block
                .filter(|rows| self.is_steady(before, rows.clone())),
        }
    }

    /// Whether the `rows` of `before` are all where they were.
    fn is_steady(&self, before: &Self, rows: RangeInclusive<usize>) -> bool {
        let rows: BTreeSet<usize> = rows.collect();
        let now = self.places_from(before, &rows, false);
        rows.iter().all(|row| now.get(row) == Some(row))
    }

    /// Where the selected `rows` of `before` are now, with those that were `folded` away and are
    /// not any more. What was not folded away and is not there is not selected any more.
    fn selection_from(
        &self,
        before: &Self,
        rows: &BTreeSet<usize>,
        folded: &mut Folded,
    ) -> BTreeSet<usize> {
        match (self, before) {
            (Self::Nodes(now), Self::Nodes(before)) => {
                now.selection_from(before, rows, &mut folded.nodes)
            }
            (Self::Lines(now), Self::Lines(before)) => {
                now.selection_from(before, rows, &mut folded.lines)
            }
            _ => self
                .places_from(before, rows, false)
                .into_values()
                .collect(),
        }
    }

    /// The document that `row` is, or is a part of, and whether there is one at its path; none
    /// for the lines around all documents.
    pub(super) fn document(&self, row: usize) -> Option<(&DataRow, bool)> {
        match self {
            Self::Documents(documents) => {
                let (at, shown) = documents.row(row)?;
                Some((shown, !documents.is_missing(at)))
            }
            Self::Nodes(nodes) => {
                let document = nodes.document(row)?;
                Some((document.row, document.there))
            }
            Self::Lines(lines) => Some((lines.shown_at(row)?, true)),
            Self::Items(items) => items.document(row),
        }
    }

    /// The value that the line at `row` of a tree or of a panel shows.
    pub(super) fn value_of(&self, row: usize) -> Option<&Value> {
        match self {
            Self::Nodes(nodes) => nodes.value(row),
            Self::Items(items) => items.value(row),
            Self::Documents(_) | Self::Lines(_) => None,
        }
    }

    /// What that line holds as Typed JSON, under its name in what holds it; none where it holds no
    /// value.
    pub(super) fn typed_text(&self, row: usize, this: &DatabaseName) -> Option<String> {
        match self {
            Self::Nodes(nodes) => {
                let (picked, _) = nodes.picked(&[row]);
                (!picked.is_empty()).then(|| picked_text(&picked, this))
            }
            Self::Items(items) => items.typed_text(row, this),
            Self::Documents(_) | Self::Lines(_) => None,
        }
    }

    /// The name of that line, uncut.
    pub(super) fn name_of(&self, row: usize) -> String {
        match self {
            Self::Nodes(nodes) => nodes.raw_name(row),
            Self::Items(items) => items.raw_name(row),
            Self::Documents(_) | Self::Lines(_) => String::new(),
        }
    }

    /// The path of the field that the line shows; none for what is in an array.
    pub(super) fn field_of(&self, row: usize) -> Option<FieldPath> {
        match self {
            Self::Nodes(nodes) => nodes.path(row)?.cell()?.2,
            Self::Items(items) => items.path(row),
            Self::Documents(_) | Self::Lines(_) => None,
        }
    }

    /// The documents that are among `rows` themselves, not only a part of them, in the order they
    /// are shown.
    pub(super) fn documents_among(&self, rows: &BTreeSet<usize>) -> Vec<&DataRow> {
        match self {
            Self::Documents(_) => {
                let there = rows.iter().filter_map(|row| self.document(*row));
                there
                    .filter_map(|(row, there)| there.then_some(row))
                    .collect()
            }
            Self::Nodes(nodes) => {
                let documents = rows.iter().filter_map(|row| nodes.document(*row));
                let there = documents.filter(|document| document.itself && document.there);
                there.map(|document| document.row).collect()
            }
            Self::Lines(lines) => lines.documents_among(rows),
            Self::Items(items) => {
                let documents = rows.iter().filter(|row| items.is_document(**row));
                let there = documents.filter_map(|row| items.document(*row));
                there
                    .filter_map(|(row, there)| there.then_some(row))
                    .collect()
            }
        }
    }

    /// Those of `rows` of a tree that are documents that are not there: a text has none of them.
    pub(super) fn missing_among(&self, rows: &BTreeSet<usize>) -> Vec<&DataRow> {
        let Self::Nodes(nodes) = self else {
            return Vec::new();
        };
        let documents = rows.iter().filter_map(|row| nodes.document(*row));
        let gone = documents.filter(|document| document.itself && !document.there);
        gone.map(|document| document.row).collect()
    }
}

/// What is selected in a tree or a text and folded away: it is selected again where it is
/// unfolded.
#[derive(Default)]
struct Folded {
    nodes: Vec<NodePath>,
    /// Of the whole text.
    lines: Vec<usize>,
}

/// A row that something is offered for. Others may come before it, or it may go, until the user
/// chooses.
#[derive(Clone)]
pub(super) struct Pointed {
    pub tab: TabId,
    pub way: Way,
    /// Of a panel: what it was of, which may be something else by then.
    pub(super) of: Option<PlaceOf>,
    held: Held,
    pub row: usize,
}

/// What a view was last brought in line with.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Seen {
    revision: u64,
    /// Which load the rows are of: another ends every selection (UX-207).
    loads: u64,
    /// Of the columns.
    arrangement: u64,
    folds: u64,
    form: JsonForm,
    /// Of the tree: what its closed documents show.
    preview: Option<Arc<RecordPreview>>,
    /// Of the tree: the state of what is loaded below its documents, and how wide the user made
    /// the names.
    below: u64,
    names: Option<f32>,
    /// Of the tree: items under different parents are selected together.
    pub(super) across: bool,
    /// Of the panels: what they are drawn from.
    pub(super) panels: Option<PanelsSeen>,
    settings: DisplaySettings,
    /// The size of the interface, which the widths of the columns follow.
    scale: f32,
    compact: bool,
}

impl Seen {
    /// It without what changes no text: the folds, and how large it is drawn.
    pub(super) fn of_text(&self) -> Self {
        Self {
            folds: 0,
            names: None,
            across: false,
            scale: 1.0,
            compact: false,
            ..self.clone()
        }
    }

    /// Whether what is there was written as in `before`: only which rows and which columns there
    /// are may differ.
    pub(super) fn is_written_as(&self, before: &Self) -> bool {
        let before = Self {
            revision: self.revision,
            loads: self.loads,
            arrangement: self.arrangement,
            preview: self.preview.clone(),
            below: self.below,
            panels: self.panels,
            ..before.clone()
        };
        self.of_text() == before.of_text()
    }
}

struct Kept {
    surface: Surface,
    held: Held,
    seen: Seen,
    folded: Folded,
    _events: Subscription,
}

/// Which document the details show.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Shows {
    /// The row at this place of the documents of the tab.
    Row(usize),
    /// The one of the panel in use.
    At(Spot),
}

/// The document that the details of a tab show.
struct Current {
    of: Shows,
    /// The state of what it is from.
    revision: u64,
    row: Arc<DataRow>,
    spot: Option<Spot>,
    /// Not all of its fields were asked for.
    partial: bool,
}

/// The panel with the fields of the current document.
struct Beside {
    panel: Entity<Details>,
    /// The ID of that document.
    id: String,
    /// The row it shows, the state of what it is from, and how values are shown.
    of: (Shows, u64, DisplaySettings),
    links: Vec<Option<Lead>>,
    /// Its other sections.
    rest: Rest,
    _events: [Subscription; 2],
}

/// The views of one tab.
pub(in crate::app) struct Pane {
    pub(super) spot: Spot,
    kept: HashMap<Way, Kept>,
    beside: Option<Beside>,
    /// The way it was shown last.
    way: Option<Way>,
    /// What scrolls the list of a database.
    pub(super) scroll: ScrollHandle,
    /// Counts what the user folded and unfolded.
    folds: u64,
    /// How wide the user made the names of the fields of a document, in points.
    pub(super) name_width: Option<f32>,
    /// Items under different parents are selected together in the tree (UX-218). It goes with these
    /// views: nothing keeps it for another time.
    pub(super) across: bool,
    prepared: Option<Rc<Prepared>>,
    /// The controls of the query that is written, while it is unfolded.
    pub(super) query: Option<Inputs>,
    /// The line over the query, where the focus goes when a part is taken out.
    pub(super) written: FocusHandle,
    /// The builder as a whole.
    pub(super) builder: FocusHandle,
    /// The same of the local filter.
    pub(super) filter: Option<Inputs>,
    pub(super) filtered: FocusHandle,
    /// The local filter as a whole.
    pub(super) filtering: FocusHandle,
    /// Whether the query and the filter were unfolded when the view was brought in line last.
    pub(super) unfolded: Option<[bool; 2]>,
    /// The button that begins an edit, where the focus goes when one ends.
    pub(super) begin: FocusHandle,
    /// The edge between the table and the details.
    pub(super) edge: FocusHandle,
    pub(super) panels: Panels,
}

impl Pane {
    pub(super) fn surface(&self, way: Way) -> Option<&Surface> {
        self.kept.get(&way).map(|kept| &kept.surface)
    }

    /// Lets go of the views of the ways that `stays` does not name.
    pub(super) fn keep_ways(&mut self, stays: impl Fn(Way) -> bool) {
        self.kept.retain(|way, _| stays(*way));
    }

    /// Lets go of the view `way`, of which another kind is shown next.
    pub(super) fn let_go(&mut self, way: Way) {
        self.kept.remove(&way);
    }

    /// What is selected in the view `way` and folded away is not selected any more.
    pub(super) fn forget_folded(&mut self, way: Way) {
        if let Some(kept) = self.kept.get_mut(&way) {
            kept.folded = Folded::default();
        }
    }

    pub(super) fn held(&self, way: Way) -> Option<&Held> {
        self.kept.get(&way).map(|kept| &kept.held)
    }

    pub(super) fn seen(&self, way: Way) -> Option<&Seen> {
        self.kept.get(&way).map(|kept| &kept.seen)
    }

    pub(super) fn details(&self) -> Option<&Entity<Details>> {
        self.beside.as_ref().map(|beside| &beside.panel)
    }

    pub(super) fn rest(&self) -> Option<&Rest> {
        self.beside.as_ref().map(|beside| &beside.rest)
    }

    pub(super) fn rest_mut(&mut self) -> Option<&mut Rest> {
        self.beside.as_mut().map(|beside| &mut beside.rest)
    }

    /// Where it is scrolled to, for a tab that lets go of it (UX-308). What is unfolded is not
    /// unfolded any more when the documents are read again, so that rows count without it.
    fn scrolled(&self, cx: &App) -> Scrolled {
        let scale = f64::from(Theme::of(cx).scale);
        if self.spot.kind() == SpotKind::Database {
            let above = -f64::from(f32::from(self.scroll.offset().y));
            return Scrolled {
                down: above.max(0.0) / scale,
                across: 0.0,
            };
        }
        let Some(kept) = self.way.and_then(|way| self.kept.get(&way)) else {
            return Scrolled::default();
        };
        let (down, across) = match &kept.surface {
            Surface::Grid(table) => table.read(cx).scrolled(),
            Surface::Cards(cards) => (cards.read(cx).scrolled(), 0.0),
        };
        let row = whole(down);
        let folded = match &kept.held {
            Held::Documents(_) | Held::Items(_) => row,
            Held::Nodes(nodes) => nodes.folded(row).unwrap_or(row),
            Held::Lines(lines) => lines.line(row).unwrap_or(row),
        };
        Scrolled {
            down: if folded == row { down } else { to_f64(folded) },
            across: across / scale,
        }
    }

    /// Scrolls to `at`, unless the user scrolled meanwhile.
    fn scroll_back(&self, at: Scrolled, cx: &mut App) {
        let scale = f64::from(Theme::of(cx).scale);
        if self.spot.kind() == SpotKind::Database {
            if self.scroll.offset() == gpui::Point::default() {
                self.scroll
                    .set_offset(point(px(0.0), near(-at.down * scale)));
            }
            return;
        }
        match self.way.and_then(|way| self.surface(way)) {
            Some(Surface::Grid(table)) => table.update(cx, |table, cx| {
                if table.scrolled() == (0.0, 0.0) {
                    table.scroll_back((at.down, at.across * scale), cx);
                }
            }),
            Some(Surface::Cards(cards)) => cards.update(cx, |cards, cx| {
                if cards.scrolled() == 0.0 {
                    cards.scroll_back(at.down, cx);
                }
            }),
            None => {}
        }
    }
}

/// The ID of a document from `id`, which in a collection group is the whole path. That stays where
/// the path does not stand beside it.
fn last_of(id: &str, has_path: bool) -> &str {
    let last = id.rsplit('/').next().filter(|_| has_path);
    last.unwrap_or(id)
}

/// How wide `characters` are drawn in the face of data.
pub(super) fn wide(characters: usize, theme: &Theme) -> f32 {
    let count = u16::try_from(characters).unwrap_or(u16::MAX);
    f32::from(count) * theme.data.advance * f32::from(theme.data.size)
}

/// The lines of a card, whose title is the ID: the pinned columns first (FS-021).
pub(super) fn card_lines(collection: &Collection) -> Vec<Line> {
    let laid = collection.laid();
    let columns = laid.shown_columns().iter();
    columns
        .filter(|column| column.key != ColumnKey::Id)
        .take(CARD_FIELDS)
        .map(|column| Line {
            id: column.name().into(),
            label: laid.label(column).into(),
        })
        .collect()
}

/// How wide the column `column` is when the user gave it no width of its own: the one width that
/// Settings gives all columns, or as wide as its header, of `head` characters and what stands
/// beside its name, and the values of the first page need (UX-201).
pub(super) fn own_width(
    column: &Known,
    (head, beside): (usize, f32),
    show: Option<&Showing>,
    theme: &Theme,
) -> f32 {
    let settings = show.map(|show| &show.settings);
    if let Some(settings) = settings.filter(|it| it.fixed_column_width) {
        return settings.column_width() * theme.scale;
    }
    let mut characters = column.characters;
    if let Some(show) = show {
        // How the values are written is not known where they are counted.
        let of = |kind| characters_of(kind, &show.context());
        characters = characters.max(column.kind.and_then(of).unwrap_or(0));
        if column.key == ColumnKey::Id
            && let Some(most) = show.settings.id_length()
        {
            characters = characters.min(most.saturating_add(1));
        }
    }
    let sides =
        2.0 * f32::from(theme.space.s) + f32::from(theme.icon_xs) + f32::from(theme.space.s);
    wide(characters, theme).max(wide(head, theme) + beside) + sides
}

pub(super) fn table_columns(shown: TableView<'_>, show: &Showing, theme: &Theme) -> Vec<Column> {
    let mut sort = shown.sort();
    if sort.is_empty() {
        sort = shown.server_sort();
    }
    let [narrow, widest] = theme.widths.column;
    let laid = shown.laid();
    laid.shown_columns()
        .iter()
        .map(|column| {
            let name = column.name();
            let is_id = column.key == ColumnKey::Id;
            let label = laid.label(column);
            let kind = column.kind.filter(|_| !is_id).map(type_name);
            let head = label.chars().count().saturating_add(
                kind.as_ref()
                    .map_or(0, |kind| kind.chars().count().saturating_add(3)),
            );
            let at = sort.iter().position(|(sorted, _)| *sorted == name);
            let order = at.and_then(|at| sort.get(at));
            let order = order.map(|(_, down)| if *down { Order::Falling } else { Order::Rising });
            // The arrow and the number are not to take the place of the name.
            let mark = f32::from(theme.icon_xs) + f32::from(theme.space.s);
            let arrow = match (order, sort.len()) {
                (None, _) => 0.0,
                (_, 1) => mark,
                _ => 2.0 * mark,
            };
            let width = laid
                .width_of(&column.key)
                .map(|width| width * theme.scale)
                .unwrap_or_else(|| own_width(column, (head, arrow), Some(show), theme))
                .clamp(narrow, widest);
            let place = at.map_or(0, |at| at.saturating_add(1));
            let drawn = Column::new(name, label, width).order(order);
            let mut drawn = drawn.place_in_order(place, sort.len());
            if laid.is_pinned(&column.key) {
                drawn = drawn.pinned();
            }
            if let (Some(kind), Some(label)) = (column.kind, kind) {
                drawn = drawn.type_icon(DataIcon::of(kind)).kind(label);
            }
            drawn
        })
        .collect()
}

/// How many characters wide one level of a tree is.
pub(super) fn indent(theme: &Theme) -> usize {
    whole(f64::from((theme.shell.indent / wide(1, theme)).ceil()))
}

/// The columns of a tree whose names are `names` characters wide, or as wide as the user made them,
/// `given`, in points (UX-208).
pub(super) fn tree_columns(
    names: usize,
    given: Option<f32>,
    compact: bool,
    theme: &Theme,
) -> Vec<Column> {
    let [narrow, widest] = theme.widths.column;
    let name = (wide(names, theme) + theme.shell.indent * 4.0).clamp(narrow * 2.0, widest / 1.5);
    let name = if compact {
        name.min(narrow * 2.2)
    } else {
        name
    };
    let given = given.map(|width| (width * theme.scale).clamp(narrow, widest));
    let name = given.unwrap_or(name);
    let mut columns = vec![Column::new(NAME, tr!("Name"), name)];
    // In a narrow window the icon of the type, which says it too, stands for its name.
    if !compact {
        columns.push(Column::new(
            KIND,
            tr!("Type"),
            wide(12, theme) + narrow / 2.0,
        ));
    }
    columns.push(
        Column::new(
            VALUE,
            tr!("Value"),
            if compact { narrow * 2.0 } else { widest },
        )
        .fills(),
    );
    columns
}

/// That the server counted `count` documents, which need not all be loaded (UX-128).
pub(super) fn server_counted(count: impl Display) -> String {
    tr!("Counted by the server: {number}", number = number(count))
}

impl AppView {
    /// How the values that `tab` shows are written: as Settings says, with what was chosen for its
    /// view (UX-204).
    fn display_in(&self, tab: TabId) -> DisplaySettings {
        let mut settings = self.front.display().0;
        let collection = self.front.firestore.collection(tab);
        if let Some(previews) = collection.and_then(|it| it.looks.previews) {
            settings.inline_previews = previews;
        }
        settings
    }

    /// Whether the collection in `tab` previews maps and arrays on their line.
    pub(super) fn previews_values(&self, tab: TabId) -> bool {
        self.display_in(tab).inline_previews
    }

    /// Previews them or not, in this view alone.
    pub(super) fn preview_values(
        &mut self,
        tab: TabId,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.looks.previews = Some(on);
        }
        self.settle(window, cx);
    }

    /// As [`Self::showing`], for what `tab` shows.
    pub(super) fn showing_in(
        &self,
        tab: TabId,
        this: &firecraft_model::firestore::DatabaseName,
    ) -> Showing {
        Showing {
            settings: self.display_in(tab),
            ..self.showing(this)
        }
    }

    pub(super) fn showing(&self, this: &firecraft_model::firestore::DatabaseName) -> Showing {
        let (settings, system) = self.front.display();
        Showing {
            settings,
            this: this.clone(),
            system: Rc::new(SystemTime::new(system.port())),
        }
    }

    /// How the collection in `tab` is shown in this window.
    pub(super) fn way_of(&self, tab: TabId, collection: &Collection) -> Way {
        match collection.looks.view {
            DataView::Table
                if self.class_in(tab) == LayoutClass::Compact && !collection.looks.as_table =>
            {
                Way::Cards
            }
            DataView::Table => Way::Table,
            DataView::Panels => Way::Panel(collection.focused_panel()),
            DataView::Tree => Way::Tree,
            DataView::Json => Way::Json,
        }
    }

    pub(super) fn pane(&self, tab: TabId) -> Option<&Pane> {
        self.panes.get(&tab)
    }

    pub(super) fn pane_mut(&mut self, tab: TabId) -> Option<&mut Pane> {
        self.panes.get_mut(&tab)
    }

    /// Lets go of the views whose tab shows something else now, and brings those of the
    /// tabs in view in line with what was read. Nothing is asked of the engine.
    pub(in crate::app) fn sync_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let front = &self.front;
        let shows = |tab: TabId, pane: &Pane| {
            if pane.spot.kind() == SpotKind::Database {
                let state = front.workspace.tab(tab);
                return state.is_some_and(|tab| {
                    tab.loaded() && Spot::of(&tab.visit().place).as_ref() == Some(&pane.spot)
                });
            }
            let of_collection = front.firestore.collection(tab).map(Collection::spot);
            let of_document = (front.firestore.document(tab)).map(|document| document.spot());
            of_collection.or(of_document) == Some(&pane.spot)
        };
        let left = self.panes.extract_if(|tab, pane| !shows(*tab, pane));
        let left: Vec<_> = left
            .map(|(tab, pane)| (tab, pane.scrolled(cx), pane.spot))
            .collect();
        for (tab, at, spot) in left {
            self.front.firestore.left_scrolled(tab, spot, at);
        }
        for tab in self.front.tabs_in_view(self.class) {
            self.fold_one(tab, window, cx);
            if let Some(spot) = self.front.spot_of(tab) {
                self.sync_pane(tab, spot, window, cx);
            }
        }
    }

    fn sync_pane(&mut self, tab: TabId, spot: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let kind = spot.kind();
        let of = spot.clone();
        let mut pane = self.panes.remove(&tab).unwrap_or_else(|| Pane {
            spot,
            kept: HashMap::new(),
            beside: None,
            way: None,
            scroll: ScrollHandle::new(),
            folds: 0,
            name_width: None,
            across: false,
            prepared: None,
            query: None,
            written: cx.focus_handle(),
            builder: cx.focus_handle(),
            filter: None,
            filtered: cx.focus_handle(),
            filtering: cx.focus_handle(),
            unfolded: None,
            begin: cx.focus_handle().tab_stop(true),
            edge: cx.focus_handle().tab_stop(true),
            panels: Panels::default(),
        });
        let there = match kind {
            SpotKind::Database => {
                let state = self.front.workspace.tab(tab);
                state.is_some_and(|tab| tab.loaded()).then_some(())
            }
            SpotKind::Collection => self.sync_collection(tab, &mut pane, window, cx),
            SpotKind::Document => self.sync_document(tab, &mut pane, window, cx),
        };
        if there.is_some() {
            pane.way = self.current_way(tab);
            if let Some(at) = self.front.firestore.take_scrolled(tab, &of) {
                pane.scroll_back(at, cx);
            }
            self.panes.insert(tab, pane);
        }
    }

    /// `rows` are the revision and the load of what is shown.
    fn seen(
        &self,
        tab: TabId,
        rows: (u64, u64),
        pane: &Pane,
        form: JsonForm,
        cx: &Context<Self>,
    ) -> Seen {
        let (revision, loads) = rows;
        Seen {
            revision,
            loads,
            arrangement: 0,
            folds: pane.folds,
            form,
            preview: None,
            below: 0,
            names: None,
            across: false,
            panels: None,
            settings: self.display_in(tab),
            scale: Theme::of(cx).scale,
            compact: self.class_in(tab) == LayoutClass::Compact,
        }
    }

    fn sync_collection(
        &mut self,
        tab: TabId,
        pane: &mut Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let theme = Theme::of(cx);
        let roomy = self.class_in(tab) != LayoutClass::Compact;
        let open = self.front.sides.get(self.class).inspector.open;
        let collection = self.front.firestore.collection_mut(tab)?;
        if roomy && collection.looks.details.is_none() {
            // A tab that was not shown yet: the details stand as the user left them (UX-002).
            collection.looks.details = Some(open);
        }
        let collection = self.front.firestore.collection(tab)?;
        let way = self.way_of(tab, collection);
        let form = collection.looks.json.form;
        let rows = (collection.revision(), collection.loads());
        let mut seen = self.seen(tab, rows, pane, form, cx);
        if matches!(way, Way::Table | Way::Cards | Way::Panel(_)) {
            seen.arrangement = collection.laid().arrangement();
        }
        if matches!(way, Way::Panel(_)) {
            // Each has the choice of its own collection path in its arrangement.
            seen.preview = Some(self.front.preferences().record_preview.clone());
        }
        if way == Way::Tree {
            seen.preview = Some(self.preview_in(tab, None));
            seen.below = collection.tree_revision();
            seen.names = collection.laid().name_width();
            seen.across = pane.across;
        }
        let busy = collection.is_loading();
        let of_panels = matches!(way, Way::Panel(_));
        let stale = pane.kept.get(&way).is_none_or(|kept| kept.seen != seen);
        if of_panels {
            self.sync_panels(tab, pane, seen, window, cx)?;
        } else if stale {
            let show = self.showing_in(tab, collection.this());
            let name = tr!("Documents of {collection}", collection = pane.spot.id());
            match way {
                Way::Table | Way::Cards => {
                    let columns = table_columns(collection.own_table(), &show, &theme);
                    let documents = Rc::new(Documents::new(collection.own_table(), show));
                    let selected = collection.selected().clone();
                    let all = collection.is_all_selected();
                    let held = Held::Documents(documents.clone());
                    if way == Way::Table {
                        let table = self.grid(
                            tab, way, pane, name, columns, documents, held, seen, window, cx,
                        );
                        table.update(cx, |table, cx| table.set_selection(selected, all, cx));
                    } else {
                        let lines = card_lines(collection);
                        self.cards(tab, pane, name, lines, documents, held, seen, window, cx);
                    }
                }
                Way::Tree => {
                    // An ID is no wider than Settings lets it be, and the sign that it is cut.
                    let most = show.settings.id_length();
                    let most = most.map_or(usize::MAX, |most| most.saturating_add(1));
                    let nodes = Nodes::of(collection, self.preview_in(tab, None), show);
                    let nodes = Rc::new(nodes.across(seen.across));
                    let ids = collection.widest_id().min(most);
                    let widest = ids.max(nodes.widest(indent(&theme)));
                    let columns = tree_columns(widest, seen.names, seen.compact, &theme);
                    let held = Held::Nodes(nodes.clone());
                    self.grid(tab, way, pane, name, columns, nodes, held, seen, window, cx);
                }
                Way::Json => {
                    let collection = self.front.firestore.collection_mut(tab)?;
                    collection.write_json();
                    let json = &collection.looks.json;
                    let lines = if let Some(listed) = collection.listed_json() {
                        pane.prepared = Some(Rc::new(json.prepared.clone()));
                        Lines::listed(listed.clone())
                    } else {
                        let lines = json.clone_view(&mut pane.prepared);
                        lines.of(collection.documents_in_json().cloned())
                    };
                    let widest = json.prepared.widest;
                    let lines = (lines, widest);
                    self.text(tab, way, pane, name, lines, seen, window, cx);
                }
                // Above.
                Way::Panel(_) => {}
            }
        }
        // The text of documents that were read anew went from the state: none of it stays here.
        let written = self
            .front
            .firestore
            .collection(tab)?
            .looks
            .json
            .prepared
            .key;
        if way != Way::Json && written.is_none() {
            pane.kept.remove(&Way::Json);
            pane.prepared = None;
        }
        let said = self.described(tab)?;
        match pane.surface(way) {
            // Each says what it holds itself.
            _ if of_panels => {}
            Some(Surface::Grid(table)) => table.update(cx, |table, cx| {
                table.set_busy(busy, cx);
                table.set_description(said, cx);
            }),
            Some(Surface::Cards(cards)) => {
                cards.update(cx, |cards, cx| cards.set_description(said, cx));
            }
            None => {}
        }
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.look_up_detailed();
        }
        self.sync_room(tab, pane, cx);
        self.sync_details(tab, pane, window, cx);
        self.sync_query(tab, pane, window, cx);
        Some(())
    }

    /// How many documents are loaded in `tab`, whether more may exist, and the number of all of
    /// them where that was counted (UX-128): by the totals of what is shown, or else, for a
    /// collection without a query, from the navigator.
    fn described(&self, tab: TabId) -> Option<String> {
        let state = &self.front.firestore;
        let collection = state.collection(tab)?;
        let of_the_rows = collection.totals_are_of_the_rows();
        let own = of_the_rows.then_some(collection.totals());
        let plain = collection
            .query()
            .is_none_or(|query| in_short(query).is_none());
        let of_place = || state.count_of(collection.spot()).filter(|_| plain);
        let automatic = collection.automatic(state.edition_in(tab));
        let automatic = automatic.filter(|count| collection.is_of_the_rows(count));
        let count = own.and_then(Totals::counted);
        let count = count.or_else(|| automatic.and_then(Totals::counted));
        let count = count.or_else(|| of_place().and_then(Totals::counted));
        let mut said = vec![collection.count()];
        said.extend(count.map(server_counted));
        Some(said.join(". "))
    }

    fn sync_document(
        &mut self,
        tab: TabId,
        pane: &mut Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let theme = Theme::of(cx);
        let document = self.front.firestore.document(tab)?;
        let Some(row) = document.row() else {
            // What was there is gone: nothing of it is kept.
            pane.kept.clear();
            pane.prepared = None;
            return Some(());
        };
        let way = match document.section {
            Section::Fields => Way::Tree,
            Section::Json => Way::Json,
            Section::Metadata => return Some(()),
        };
        let form = document.json.form;
        let rows = (document.revision(), document.loads());
        let mut seen = self.seen(tab, rows, pane, form, cx);
        seen.names = pane.name_width.filter(|_| way == Way::Tree);
        if pane.kept.get(&way).is_some_and(|kept| kept.seen == seen) {
            return Some(());
        }
        let show = self.showing(document.this());
        if way == Way::Tree {
            let nodes = Rc::new(Nodes::alone(row.clone(), &document.open, show));
            let widest = nodes.widest(indent(&theme));
            let columns = tree_columns(widest, seen.names, seen.compact, &theme);
            let held = Held::Nodes(nodes.clone());
            let name = tr!("Fields of {document}", document = pane.spot.id());
            self.grid(tab, way, pane, name, columns, nodes, held, seen, window, cx);
        } else {
            let revision = document.revision();
            let fields = row.fields.clone();
            let name = tr!("JSON of {document}", document = pane.spot.id());
            let json = &mut self.front.firestore.document_mut(tab)?.json;
            json.prepare(&input(JsonSource::Fields(&fields), revision, &show));
            let lines = (json.clone_view(&mut pane.prepared), json.prepared.widest);
            self.text(tab, way, pane, name, lines, seen, window, cx);
        }
        Some(())
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the parts of one view, made in one place"
    )]
    pub(super) fn grid(
        &self,
        tab: TabId,
        way: Way,
        pane: &mut Pane,
        name: String,
        columns: Vec<Column>,
        rows: Rc<dyn Rows>,
        held: Held,
        seen: Seen,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Entity<Table> {
        let ruled = seen.settings.grid_lines;
        if let Some(kept) = pane.kept.get_mut(&way)
            && let Surface::Grid(table) = &kept.surface
        {
            let table = table.clone();
            table.update(cx, |table, cx| {
                table.set_ruled(ruled, cx);
                // The widths the user gave the other columns of a tree stay.
                let resized = kept.seen.scale != seen.scale
                    || kept.seen.compact != seen.compact
                    || kept.seen.settings != seen.settings;
                let columns = if matches!(held, Held::Nodes(_)) && !resized {
                    let as_it_was = |column: Column| match column.is(NAME) {
                        true => column,
                        false => column.as_wide_as(table.columns()),
                    };
                    columns.into_iter().map(as_it_was).collect()
                } else {
                    columns
                };
                table.set_columns(columns, cx);
                // The state knows which rows of the table are selected.
                let mut places = table.places(!matches!(held, Held::Documents(_)));
                places.steady = kept.seen.loads == seen.loads
                    && table
                        .taken()
                        .is_none_or(|taken| held.is_steady(&kept.held, taken));
                if kept.seen.loads != seen.loads {
                    places.pointed = false;
                    places.selected = places.selected.map(|_| BTreeSet::new());
                    kept.folded = Folded::default();
                }
                let mut places = held.follow(&kept.held, places, &mut kept.folded);
                // It knows nothing of those that Escape goes back to.
                if let (Held::Documents(now), Held::Documents(was)) = (&held, &kept.held)
                    && let Some(before) = &mut places.before
                {
                    let chosen = table.selected_before();
                    before.selected = chosen.map(|chosen| now.chosen_from(was, chosen));
                }
                table.set_rows_at(rows, places, cx);
            });
            kept.held = held;
            kept.seen = seen;
            return table;
        }
        let table = cx.new(|cx| {
            let bars = [tr!("Rows").into(), tr!("Columns").into()];
            let mut table = Table::new(name, bars, columns, rows, cx).data();
            table.set_ruled(ruled, cx);
            match held {
                Held::Documents(_) => table.numbered().movable().expands().peeks().blocks(),
                Held::Nodes(_) => table.tree().peeks(),
                Held::Lines(_) => table.lines().numbered(),
                Held::Items(_) => table.list().peeks(),
            }
        });
        let events = cx.subscribe_in(&table, window, move |this, _, event, window, cx| {
            this.on_grid(tab, way, event, window, cx);
        });
        pane.kept.insert(
            way,
            Kept {
                surface: Surface::Grid(table.clone()),
                held,
                seen,
                folded: Folded::default(),
                _events: events,
            },
        );
        table
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the parts of one view, made in one place"
    )]
    fn cards(
        &self,
        tab: TabId,
        pane: &mut Pane,
        name: String,
        lines: Vec<Line>,
        rows: Rc<dyn Rows>,
        held: Held,
        seen: Seen,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(kept) = pane.kept.get_mut(&Way::Cards)
            && let Surface::Cards(cards) = &kept.surface
        {
            cards.update(cx, |cards, cx| {
                let active = cards.active();
                let place = held.places_from(&kept.held, &BTreeSet::from([active]), true);
                let place = place.get(&active).copied();
                let pointed =
                    cards.pointed().is_some() && place.is_some() && kept.seen.loads == seen.loads;
                cards.set(lines, rows, (place.unwrap_or(active), pointed), cx);
            });
            kept.held = held;
            kept.seen = seen;
            return;
        }
        let title = firecraft_ui_core::app::front::firestore::collection::Column {
            key: ColumnKey::Id,
            kind: None,
            characters: 0,
            itself: true,
        }
        .name();
        let cards = cx.new(|cx| Cards::new(name, title, lines, rows, cx));
        let events = cx.subscribe_in(&cards, window, move |this, _, event, window, cx| {
            this.on_card(tab, event, window, cx);
        });
        pane.kept.insert(
            Way::Cards,
            Kept {
                surface: Surface::Cards(cards),
                held,
                seen,
                folded: Folded::default(),
                _events: events,
            },
        );
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the parts of one view, made in one place"
    )]
    pub(super) fn text(
        &self,
        tab: TabId,
        way: Way,
        pane: &mut Pane,
        name: String,
        (lines, widest): (Lines, usize),
        seen: Seen,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Entity<Table> {
        let theme = Theme::of(cx);
        let width = wide(widest.saturating_add(4), &theme) + theme.shell.indent;
        let columns = vec![Column::new(LINE, tr!("JSON"), width).fills()];
        let lines = Rc::new(lines);
        let held = Held::Lines(lines.clone());
        self.grid(tab, way, pane, name, columns, lines, held, seen, window, cx)
    }

    /// The document that the details of `tab` show, whether or not they are open: the current one of
    /// the table, or beside panels that of the one in use.
    fn detailed(&self, tab: TabId) -> Option<Current> {
        let collection = self.front.firestore.collection(tab)?;
        if collection.looks.view == DataView::Panels {
            let Detailed::There { spot, row, partial } = collection.detailed() else {
                return None;
            };
            return Some(Current {
                of: Shows::At(spot.clone()),
                revision: collection.detailed_revision(),
                row: Arc::clone(row),
                spot: Some(spot.clone()),
                partial: *partial,
            });
        }
        let (at, _) = collection.current()?;
        if collection.missing().contains(&at) {
            return None;
        }
        Some(Current {
            of: Shows::Row(at),
            revision: collection.revision(),
            row: Arc::clone(collection.rows().get(at)?),
            spot: collection.spot_of(at),
            partial: collection.is_partial(),
        })
    }

    /// The details of the current document, while they are asked for and there is room.
    fn sync_details(
        &self,
        tab: TabId,
        pane: &mut Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return;
        };
        let is_open =
            collection.looks.details == Some(true) && self.class_in(tab) != LayoutClass::Compact;
        let Some(current) = self.detailed(tab).filter(|_| is_open) else {
            pane.beside = None;
            return;
        };
        let Current {
            of,
            revision,
            row,
            spot,
            partial,
        } = current;
        let row = row.as_ref();
        let usable = spot.clone().map(|spot| {
            let writing = &self.front.firestore.writing;
            match self.why_not_written(&spot) {
                Some(reason) => Use::Disabled(reason.into()),
                None if writing.is_opening(&spot) || writing.is_changing(&spot) => Use::Busy,
                None => Use::Ready,
            }
        });
        let begin = pane.begin.clone();
        let offer = |panel: &Entity<Details>, cx: &mut Context<Self>| {
            if let Some(usable) = usable.clone() {
                panel.update(cx, |panel, cx| panel.set_edit(&begin, usable, cx));
            }
        };
        if let Some(beside) = &pane.beside {
            offer(&beside.panel, cx);
        }
        let show = self.showing(collection.this());
        let rest = |beside: &mut Beside, window: &Window, cx: &mut Context<Self>| {
            if let Some(spot) = &spot {
                let of = (&of, row, revision, partial);
                self.sync_rest(
                    tab,
                    &mut beside.rest,
                    &beside.panel,
                    of,
                    spot,
                    &show,
                    window,
                    cx,
                );
            }
        };
        // Beside panels, documents of several collections are shown one after the other.
        let path = spot.as_ref().filter(|_| matches!(of, Shows::At(_)));
        let path = path.and_then(Spot::path).map(|path| value::inert(path).0);
        let id = path.clone().unwrap_or_else(|| row.id.clone());
        let of = (of.clone(), revision, show.settings.clone());
        if let Some(beside) = pane.beside.as_mut().filter(|beside| beside.of == of) {
            rest(beside, window, cx);
            return;
        }
        let (fields, links) = fields_of(row, &show);
        // The fields that were not asked for are not said to be missing.
        let title = if partial {
            tr!("{id} (partial)", id = last_of(&row.id, path.is_some()))
        } else {
            last_of(&row.id, path.is_some()).to_owned()
        };
        if let Some(beside) = &mut pane.beside {
            beside.of = of;
            beside.links = links;
            // Another page and another order leave the document where it was read.
            let same = beside.id == id;
            beside.id = id;
            beside.panel.update(cx, |panel, cx| {
                if same {
                    panel.renew(fields, cx);
                } else {
                    panel.set(title, fields, cx);
                }
                panel.set_path(path, partial, cx);
            });
            rest(beside, window, cx);
            return;
        }
        let panel =
            cx.new(|cx| Details::new(title, fields, window, cx).opens(tr!("Open the document")));
        panel.update(cx, |panel, cx| panel.set_path(path, partial, cx));
        offer(&panel, cx);
        let shut = cx.subscribe_in(&panel, window, move |this, _, _: &Dismissed, window, cx| {
            this.show_details(tab, false, window, cx);
        });
        let opened = cx.subscribe_in(
            &panel,
            window,
            move |this, _, event: &Opened, window, cx| {
                this.on_details(tab, *event, window, cx);
            },
        );
        let beside = pane.beside.insert(Beside {
            panel,
            id,
            of,
            links,
            rest: Rest::default(),
            _events: [shut, opened],
        });
        rest(beside, window, cx);
    }

    pub(super) fn show_details(
        &mut self,
        tab: TabId,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.looks.details = Some(show);
        }
        self.front.open_inspector(self.class, show);
        self.settle(window, cx);
        // Who types in a cell goes on there.
        if !show
            && !cell::is_focused(window)
            && let Some(Surface::Grid(table)) = self.current_surface(tab)
        {
            let focus = gpui::Focusable::focus_handle(table.read(cx), cx);
            window.focus(&focus, cx);
        }
    }

    pub(super) fn current_way(&self, tab: TabId) -> Option<Way> {
        if let Some(collection) = self.front.firestore.collection(tab) {
            return Some(self.way_of(tab, collection));
        }
        match self.front.firestore.document(tab)?.section {
            Section::Fields => Some(Way::Tree),
            Section::Json => Some(Way::Json),
            Section::Metadata => None,
        }
    }

    fn current_surface(&self, tab: TabId) -> Option<&Surface> {
        self.pane(tab)?.surface(self.current_way(tab)?)
    }

    /// What has the focus when the user goes to what the tab in front shows: its table, tree, text
    /// or cards, or the panel in use.
    pub(in crate::app) fn data_focus(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        let tab = self.tab_in_front()?;
        if self.is_result(tab) {
            return self.result_focus(tab, cx);
        }
        if let Some(Way::Panel(_)) = self.current_way(tab) {
            return self.focus_in_panels(tab, window, cx);
        }
        Some(match self.current_surface(tab)? {
            Surface::Grid(table) => table.focus_handle(cx),
            Surface::Cards(cards) => cards.focus_handle(cx),
        })
    }

    /// What is around the query of `tab` while its builder, or the history in its place, is open.
    pub(in crate::app) fn query_builder(&self, tab: TabId) -> Option<&FocusHandle> {
        self.pane(tab).map(|pane| &pane.builder)
    }

    fn on_details(
        &mut self,
        tab: TabId,
        event: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.detailed(tab).and_then(|current| current.spot);
        let lead = match event {
            Opened::Field(at) | Opened::Beside(at) | Opened::Peek(at) => self
                .pane(tab)
                .and_then(|pane| pane.beside.as_ref()?.links.get(at)?.clone()),
            Opened::Section(at) => {
                self.show_section(tab, at, window, cx);
                return;
            }
            Opened::Typed(typed) => {
                self.show_form(tab, typed, window, cx);
                return;
            }
            Opened::Copy => {
                self.copy_beside(tab, cx);
                return;
            }
            Opened::Row | Opened::Edit | Opened::EditJson => None,
        };
        if let Some(Lead::Address(address)) = lead {
            self.perform(Action::OpenLink(address), window, cx);
            return;
        }
        let referred = || {
            let spot = &self.pane(tab)?.spot;
            match &lead {
                Some(Lead::Document(to)) => Some(referred(spot, to)),
                _ => None,
            }
        };
        let spot = match event {
            Opened::Edit => {
                if let Some(spot) = current {
                    self.edit_document(tab, spot, window, cx);
                }
                return;
            }
            Opened::EditJson => {
                if let Some(spot) = current {
                    self.edit_as_json(tab, spot, window, cx);
                }
                return;
            }
            Opened::Section(_) | Opened::Typed(_) | Opened::Copy => None,
            Opened::Row => current,
            Opened::Beside(_) => {
                let spot = referred();
                self.open_beside(spot, window, cx);
                return;
            }
            Opened::Field(_) | Opened::Peek(_) => referred(),
        };
        if let (Opened::Peek(_), Some(spot)) = (event, &spot) {
            self.peek_at(spot.clone(), window, cx);
        } else {
            self.open_spot(spot, window, cx);
        }
    }

    pub(super) fn open_spot(
        &mut self,
        spot: Option<Spot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(spot) = spot {
            self.perform(Action::Firestore(Reading::Open(spot)), window, cx);
        }
    }

    fn on_card(
        &mut self,
        tab: TabId,
        event: &cards::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            cards::Event::Opened(row) => {
                let spot = self.document_at(tab, Way::Cards, *row);
                self.open_spot(spot, window, cx);
            }
            cards::Event::Peek(row) => {
                self.peek_row(tab, Way::Cards, (*row, ""), window, cx);
            }
            cards::Event::Menu(row, at) => {
                let at = at.unwrap_or_else(|| self.under_strip(tab));
                self.data_menu(tab, Way::Cards, Some(*row), "", at, window, cx);
            }
        }
    }

    fn on_grid(
        &mut self,
        tab: TabId,
        way: Way,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Way::Panel(level) = way
            && self.on_panel(tab, level, event, window, cx)
        {
            return;
        }
        let in_tree = self.nodes_in(tab, way).is_some();
        match event {
            Event::Sort(column) => self.sort_by(tab, way, (column, false), window, cx),
            Event::SortToo(column) => self.sort_by(tab, way, (column, true), window, cx),
            Event::Resized(column, width) => {
                let width = width / Theme::of(cx).scale;
                if self.table_place(tab, way).is_some() {
                    self.arrange(
                        tab,
                        column,
                        |key| Arrange::Width(key, Some(width)),
                        window,
                        cx,
                    );
                } else if in_tree {
                    self.set_name_width(tab, way, (column, Some(width)), window, cx);
                }
            }
            Event::Fits(column) => {
                if self.table_place(tab, way).is_some() {
                    self.arrange(tab, column, |key| Arrange::Width(key, None), window, cx);
                } else if in_tree {
                    self.set_name_width(tab, way, (column, None), window, cx);
                }
            }
            Event::Moved {
                column,
                beside,
                after,
            } => {
                if let Some(beside) = self.column_key(tab, beside) {
                    let after = *after;
                    let place = |key| Arrange::Place(key, beside, after);
                    self.arrange(tab, column, place, window, cx);
                }
            }
            Event::Selected => {
                if let Some(place) = self.table_place(tab, way) {
                    self.take_selection(tab, way, &place, cx);
                    self.settle(window, cx);
                } else if let Some(pane) = self.panes.get_mut(&tab)
                    && let Some(kept) = pane.kept.get_mut(&way)
                {
                    // The user selects anew among what is shown.
                    kept.folded = Folded::default();
                }
            }
            Event::Block => cx.notify(),
            // Only the lists of the panels have them, which took them above.
            Event::Chosen(_) | Event::Turned(_) | Event::Edit(_) => {}
            Event::Opened { row, column } => {
                let cell = (*row, column.as_ref());
                // On the name of a reference, what it refers to is opened.
                let follows = in_tree
                    && column != VALUE
                    && matches!(
                        self.value_there(tab, way, *row, VALUE),
                        Some(Value::Reference(_))
                    );
                if follows || !self.edit_cell(tab, way, cell, window, cx) {
                    let why = (in_tree && !follows)
                        .then(|| self.why_not_in_place(tab, way, *row))
                        .flatten();
                    match why {
                        Some(why) => self.say_briefly(why, window, cx),
                        None => self.open_row(tab, way, *row, window, cx),
                    }
                }
            }
            Event::Fold(row) => self.fold_row(tab, way, *row, window, cx),
            Event::Expand { row, column } => self.expand(tab, *row, column, window, cx),
            Event::Peek { row, column } => self.peek_row(tab, way, (*row, column), window, cx),
            Event::Beside { row, column } => {
                if let Some(Value::Reference(reference)) = self.value_there(tab, way, *row, column)
                {
                    self.open_beside(self.reference_spot(tab, &reference), window, cx);
                }
            }
            Event::Copy => self.copy_shown(tab, false, window, cx),
            Event::Menu { row, column, at } => {
                self.data_menu(tab, way, *row, column, *at, window, cx);
            }
        }
    }

    /// The rows of `way` where it is a tree.
    pub(super) fn nodes_in(&self, tab: TabId, way: Way) -> Option<&Rc<Nodes>> {
        match self.pane(tab)?.held(way)? {
            Held::Nodes(nodes) => Some(nodes),
            _ => None,
        }
    }

    /// The same where it is a text.
    pub(super) fn lines_in(&self, tab: TabId, way: Way) -> Option<&Rc<Lines>> {
        match self.pane(tab)?.held(way)? {
            Held::Lines(lines) => Some(lines),
            _ => None,
        }
    }

    /// The same where it is the list of a panel.
    pub(super) fn list_in(&self, tab: TabId, way: Way) -> Option<&Rc<Items>> {
        match self.pane(tab)?.held(way)? {
            Held::Items(items) => Some(items),
            _ => None,
        }
    }

    /// The collection whose documents `way` shows as a table or as cards; none in another view.
    pub(super) fn table_place(&self, tab: TabId, way: Way) -> Option<Spot> {
        match way {
            // Also before they are drawn, as when a window becomes too narrow for the table.
            Way::Table | Way::Cards => Some(self.front.firestore.collection(tab)?.spot().clone()),
            Way::Panel(level) => match self.pane(tab)?.held(way)? {
                Held::Documents(_) => self.listed_in(tab, level),
                _ => None,
            },
            Way::Tree | Way::Json => None,
        }
    }

    /// Tells the state which rows are selected in the table of `place`. The active one is the one
    /// the details show.
    pub(super) fn take_selection(
        &mut self,
        tab: TabId,
        way: Way,
        place: &Spot,
        cx: &Context<Self>,
    ) {
        let Some(Surface::Grid(table)) = self.pane(tab).and_then(|pane| pane.surface(way)) else {
            return;
        };
        let table = table.read(cx);
        let (selected, all) = (table.selected().clone(), table.is_all_selected());
        // Of a block, the details stay with the row where it was begun.
        let block = table.block();
        let active = table.active().row;
        if let Some(collection) = self.front.firestore.collection_mut(tab)
            && let Some(shown) = collection.table_of(place)
        {
            let order = shown.order();
            let begun = block.and_then(|block| order.row_at(block.begins()));
            let current = active
                .and_then(|place| order.row_at(place))
                .filter(|row| selected.contains(row))
                .or_else(|| {
                    let selected = selected.iter().copied();
                    selected.max_by_key(|row| order.place_of(*row))
                })
                .or(begun);
            collection.select_in(place, selected, current, all);
        }
    }

    /// The row at `row` of `tab`, to be found again when the user chooses what to do with it.
    pub(super) fn pointed(&self, tab: TabId, way: Way, row: usize) -> Option<Pointed> {
        let held = self.pane(tab)?.held(way)?.clone();
        Some(Pointed {
            tab,
            way,
            of: self.panel_of(tab, way),
            held,
            row,
        })
    }

    /// Where the `rows` that `pointed` was among are now; none when one of them is not shown.
    pub(super) fn places_now(
        &self,
        pointed: &Pointed,
        rows: &BTreeSet<usize>,
    ) -> Option<Vec<usize>> {
        let (tab, way) = (pointed.tab, pointed.way);
        // A panel may be of something else by now that has rows of the same names.
        let shown = self.current_way(tab) == Some(way) && self.panel_of(tab, way) == pointed.of;
        let now = self
            .pane(pointed.tab)
            .filter(|_| shown)?
            .held(pointed.way)?;
        let found = now.places_from(&pointed.held, rows, false);
        let mut places: Vec<usize> = found.into_values().collect();
        places.sort_unstable();
        (places.len() == rows.len()).then_some(places)
    }

    /// Where the row of `pointed` is now. When it is not shown any more, that is said, and
    /// nothing is done with the row that took its place.
    pub(super) fn found_again(
        &self,
        pointed: &Pointed,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let found = self.places_now(pointed, &BTreeSet::from([pointed.row]));
        if found.is_none() {
            let said = tr!("It is not shown any more, so nothing was done.");
            self.say_briefly(said, window, cx);
        }
        found?.first().copied()
    }

    /// The same, when it still has a value in `column`.
    pub(super) fn found_with(
        &self,
        pointed: &Pointed,
        column: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let row = self.found_again(pointed, window, cx)?;
        if self.value_at(pointed.tab, row, column).is_none() {
            let why = self.no_value(pointed.tab, column);
            let said = tr!("{reason} Nothing was done.", reason = why);
            self.say_briefly(said, window, cx);
            return None;
        }
        Some(row)
    }

    /// Where the document at `row` is.
    pub(super) fn document_at(&self, tab: TabId, way: Way, row: usize) -> Option<Spot> {
        let collection = self.front.firestore.collection(tab)?;
        let (shown, _) = self.pane(tab)?.held(way)?.document(row)?;
        Some(collection.spot_of_row(shown))
    }

    /// Enter or a double click: opens a document or what a reference refers to, and opens or
    /// closes what holds others.
    fn open_row(
        &mut self,
        tab: TabId,
        way: Way,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let spot = match self.pane(tab).and_then(|pane| pane.held(way)) {
            Some(Held::Documents(_)) => self.document_at(tab, way, row),
            Some(Held::Nodes(nodes)) => {
                if let Some(node) = nodes.to_load(row).filter(|_| !nodes.is_group(row)) {
                    self.load_below(tab, way, node, window, cx);
                    return;
                }
                if let Some(firecraft_model::firestore::Value::Reference(reference)) =
                    nodes.value(row)
                {
                    self.reference_spot(tab, reference)
                } else if nodes.document(row).is_some_and(|it| it.itself) {
                    self.document_at(tab, way, row)
                } else {
                    None
                }
            }
            _ => None,
        };
        if spot.is_some() {
            self.open_spot(spot, window, cx);
        } else {
            self.fold_row(tab, way, row, window, cx);
        }
    }

    /// Where `reference` leads: to a database of the same project, else nowhere (FS-089).
    pub(super) fn reference_spot(&self, tab: TabId, reference: &Reference) -> Option<Spot> {
        let state = &self.front.firestore;
        let this = state
            .collection(tab)
            .map(Collection::this)
            .or_else(|| state.document(tab).map(|document| document.this()))?;
        let pane = self.pane(tab)?;
        (reference.database.project() == this.project()).then(|| referred(&pane.spot, reference))
    }

    fn fold_row(
        &mut self,
        tab: TabId,
        way: Way,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(held) = self.pane(tab).and_then(|pane| pane.held(way)).cloned() else {
            return;
        };
        let place = self.place_in_panel(tab, way);
        let state = &mut self.front.firestore;
        let mut loads = None;
        match held {
            Held::Nodes(nodes) => {
                if nodes.open(row).is_none() {
                    return;
                }
                let Some(path) = nodes.path(row) else {
                    return;
                };
                let open = match state.collection_mut(tab) {
                    Some(collection) => match collection.open_in_mut(place.as_ref()) {
                        Some(open) => open,
                        None => return,
                    },
                    None => match state.document_mut(tab) {
                        Some(document) => &mut document.open,
                        None => return,
                    },
                };
                if !open.remove(&path) {
                    open.insert(path);
                    // The documents of a collection are read once it is opened (UX-110).
                    loads = nodes.to_load(row);
                }
            }
            Held::Lines(lines) => {
                if let (Some(line), Some(json)) = (lines.line(row), self.json_mut(tab, way)) {
                    json.toggle_fold(line);
                }
            }
            Held::Documents(_) | Held::Items(_) => return,
        }
        self.folded(tab, window, cx);
        if let Some(node) = loads {
            self.load_below(tab, way, node, window, cx);
        }
    }

    /// The JSON view of `tab`, or of the panel that `way` is.
    pub(super) fn json_mut(&mut self, tab: TabId, way: Way) -> Option<&mut JsonViewState> {
        let state = &mut self.front.firestore;
        if let Way::Panel(level) = way {
            return Some(&mut state.collection_mut(tab)?.panel_text_mut(level)?.view);
        }
        if state.collection(tab).is_some() {
            return Some(&mut state.collection_mut(tab)?.looks.json);
        }
        Some(&mut state.document_mut(tab)?.json)
    }

    /// Draws again what was folded or unfolded.
    pub(super) fn folded(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.panes.get_mut(&tab) {
            pane.folds = pane.folds.wrapping_add(1);
        }
        self.settle(window, cx);
    }

    /// Orders the loaded rows by `column` when they are all there is, and offers it with a
    /// warning when more exist or some cannot be read (UX-103). `adds` keeps the other columns of
    /// the order (UX-202).
    fn sort_by(
        &mut self,
        tab: TabId,
        way: Way,
        (column, adds): (&SharedString, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = self.table_place(tab, way);
        let collection = self.front.firestore.collection_mut(tab);
        let Some((place, collection)) = place.zip(collection) else {
            return;
        };
        let Some(table) = collection.table_of(&place) else {
            return;
        };
        if !collection.is_whole_in(&place) {
            let at = self.header_place(tab, cx);
            self.data_menu(tab, way, None, column, at, window, cx);
            return;
        }
        let sort = table.sort();
        let sorted = sort.iter().find(|(sorted, _)| *sorted == **column);
        // Alone, the click begins an order of this column, whatever others there were.
        let next = match sorted.filter(|_| adds || sort.len() == 1) {
            None => Some(false),
            Some((_, false)) => Some(true),
            Some((_, true)) => None,
        };
        let refused = table
            .why_not_sorted_too()
            .filter(|_| adds && sorted.is_none());
        let by = if adds {
            Sort::Too(column, next)
        } else {
            Sort::By(next.map(|down| (column.as_ref(), down)))
        };
        collection.sort_in(&place, by);
        self.settle(window, cx);
        if let Some(refused) = refused {
            self.say_briefly(refused, window, cx);
        }
    }

    fn header_place(&self, tab: TabId, cx: &Context<Self>) -> gpui::Point<gpui::Pixels> {
        match self.current_surface(tab) {
            Some(Surface::Grid(table)) => table.read(cx).below_active(),
            _ => gpui::Point::default(),
        }
    }
}

/// Where `reference` leads, from a place of the same project.
pub(super) fn referred(from: &Spot, reference: &Reference) -> Spot {
    Spot::database(&from.connection, reference.database.database()).at(reference.path.format())
}

pub(super) fn input<'a>(
    source: JsonSource<'a>,
    revision: u64,
    show: &'a Showing,
) -> JsonViewInput<'a> {
    JsonViewInput {
        label: "",
        source,
        revision,
        edit: EditOffer::NotOffered,
        settings: &show.settings,
        this: &show.this,
        system: Some(&show.system),
    }
}

/// The lines a view shows of a JSON text, which is written once for all its folds.
pub(super) trait CloneView {
    /// `there` is the text as it was written last.
    fn clone_view(&self, there: &mut Option<Rc<Prepared>>) -> Lines;
}

impl CloneView for JsonViewState {
    fn clone_view(&self, there: &mut Option<Rc<Prepared>>) -> Lines {
        let prepared = match there {
            Some(prepared) if prepared.key == self.prepared.key => prepared.clone(),
            _ => Rc::new(self.prepared.clone()),
        };
        *there = Some(prepared.clone());
        Lines::new(self, prepared)
    }
}

/// The name of the identifier column in what is copied.
pub(super) fn copied_name(column: &str, documents: &Documents) -> String {
    match documents.columns.get(column) {
        Some(written) => column_name(&written.key, column),
        None => column.to_owned(),
    }
}

/// What a copy calls the column `key`, which the table has under `name`.
pub(super) fn column_name(key: &ColumnKey, name: &str) -> String {
    match key {
        ColumnKey::Id => id_name(),
        ColumnKey::Metadata(key) => reserved_name(key),
        ColumnKey::Field(_) => name.to_owned(),
    }
}
