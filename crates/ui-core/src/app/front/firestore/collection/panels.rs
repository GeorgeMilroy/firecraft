//! The state of the panel view (UX-214): the path that the user follows from the collection down,
//! an item chosen in each panel, and how each panel is looked at. Nothing here draws.
//!
//! The panels show what the tab holds already: the rows of the collection, and what is loaded
//! below them for the tree as well. A panel that is not loaded is asked for by itself, as a node of
//! the tree is, so that both are counted, asked about and stopped in one way (FS-005, FS-140).
//!
//! What is chosen is known by its name, never by its place: rows that come, go or are read again
//! leave the path as it is. A panel whose item is not among what is loaded says so and waits.

use std::collections::HashMap;
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::Value;
use firecraft_model::json::{Limits, Style, Value as Json, read, write};

use super::super::query::index::{member, text};
use super::super::running::Reader;
use super::super::spot::{Spot, SpotKind};
use super::Collection;
use super::below::said;
use crate::data_views::find::matches;
use crate::data_views::rows::{DataRow, More, SortKey};
use crate::data_views::tree_nodes::Tail;
use crate::tokens::data::{PANEL_PATH_BYTES, PANELS_JSON_DEPTH};
use crate::tokens::shell::{PANEL, PANEL_MAX, SIDE_MIN};
use crate::wire;

/// What can be chosen in a panel, by its name there.
#[derive(Clone, PartialEq, Eq)]
pub enum Item {
    /// By its ID, as the row has it: in a collection group that is its whole path (FS-046).
    Document(String),
    Collection(String),
    Field(String),
    /// An element of an array.
    Index(usize),
}

/// The names are the project's data (SEC-091).
impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.kind())
    }
}

impl Item {
    const fn kind(&self) -> &'static str {
        match self {
            Self::Document(_) => wire!("document"),
            Self::Collection(_) => wire!("collection"),
            Self::Field(_) => wire!("field"),
            Self::Index(_) => wire!("index"),
        }
    }

    /// The name that its panel lists it under, and that the filter of the panel reads.
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Self::Document(name) | Self::Collection(name) | Self::Field(name) => name.clone(),
            Self::Index(at) => at.to_string(),
        }
    }

    fn named(kind: &str, name: &str) -> Option<Self> {
        // A name that is more than one part of a path would lead elsewhere than it says.
        let part = || Some(name.to_owned()).filter(|it| !it.is_empty() && !it.contains('/'));
        if kind == wire!("document") {
            (!name.is_empty()).then(|| Self::Document(name.to_owned()))
        } else if kind == wire!("collection") {
            part().map(Self::Collection)
        } else if kind == wire!("field") {
            Some(Self::Field(name.to_owned()))
        } else if kind == wire!("index") {
            name.parse().ok().map(Self::Index)
        } else {
            None
        }
    }

    /// Whether it can be chosen in the panel that `above` leads to; none is the first panel.
    fn follows(&self, above: Option<&Self>) -> bool {
        match (above, self) {
            (None, Self::Document(_))
            | (Some(Self::Document(_)), Self::Collection(_) | Self::Field(_))
            | (Some(Self::Field(_) | Self::Index(_)), Self::Field(_) | Self::Index(_)) => true,
            (Some(Self::Collection(_)), Self::Document(id)) => !id.contains('/'),
            _ => false,
        }
    }
}

/// How a panel shows what it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelView {
    /// The names, to choose from.
    #[default]
    List,
    Table,
    Tree,
    Json,
}

impl PanelView {
    pub const ALL: [Self; 4] = [Self::List, Self::Table, Self::Tree, Self::Json];

    /// Those in which a panel of documents, or of something else, can be shown: only documents
    /// have columns.
    pub fn of(documents: bool) -> impl Iterator<Item = Self> {
        let all = Self::ALL.into_iter();
        all.filter(move |view| documents || *view != Self::Table)
    }

    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::List => tr!("List"),
            Self::Table => tr!("Table"),
            Self::Tree => tr!("Tree"),
            Self::Json => tr!("JSON"),
        }
    }

    const fn kind(self) -> &'static str {
        match self {
            Self::List => wire!("list"),
            Self::Table => wire!("table"),
            Self::Tree => wire!("tree"),
            Self::Json => wire!("json"),
        }
    }
}

const PATH: &str = wire!("path");
const VIEWS: &str = wire!("views");
const FOCUS: &str = wire!("focus");
const WIDTHS: &str = wire!("widths");

/// A width that a panel can have, in whole points.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "within the range that is kept, which the clamp sees to"
)]
fn whole(width: f32) -> u16 {
    width.round().clamp(SIDE_MIN, PANEL_MAX) as u16
}

/// What of the panels is kept with the tab for the next start (UX-024). The filters are not: they
/// hold what was typed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PanelPath {
    /// What is chosen in each panel, from the first on.
    chosen: Vec<Item>,
    /// How each panel shows what it holds. Those after the last are lists.
    views: Vec<PanelView>,
    focus: usize,
    /// How wide the user made each, in points. A panel keeps its width when something else is
    /// chosen before it, and those after the last are as wide as usual.
    widths: Vec<Option<u16>>,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for PanelPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("panel_path"))
            .field(wire!("chosen"), &self.chosen.len())
            .field(wire!("focus"), &self.focus)
            .finish_non_exhaustive()
    }
}

impl PanelPath {
    /// What is chosen in the panel at `level`.
    #[must_use]
    pub fn chosen(&self, level: usize) -> Option<&Item> {
        self.chosen.get(level)
    }

    #[must_use]
    pub fn view(&self, level: usize) -> PanelView {
        self.views.get(level).copied().unwrap_or_default()
    }

    /// How wide the panel at `level` is, in points.
    #[must_use]
    pub fn width(&self, level: usize) -> f32 {
        let own = self.widths.get(level).copied().flatten();
        own.map_or(PANEL, f32::from)
    }

    fn set_width(&mut self, level: usize, width: Option<f32>) {
        if self.widths.len() <= level {
            self.widths.resize(level.saturating_add(1), None);
        }
        if let Some(there) = self.widths.get_mut(level) {
            *there = width.map(whole);
        }
        self.trim_widths();
    }

    fn trim_widths(&mut self) {
        while self.widths.last() == Some(&None) {
            self.widths.pop();
        }
    }

    /// Leaves nothing of the panels after the one at `level`.
    fn end_at(&mut self, level: usize) {
        self.chosen.truncate(level);
        self.views.truncate(level.saturating_add(1));
        self.focus = self.focus.min(level);
        self.trim();
    }

    /// The same views are always written the same way.
    fn trim(&mut self) {
        while self.views.last() == Some(&PanelView::List) {
            self.views.pop();
        }
    }

    fn set_view(&mut self, level: usize, view: PanelView) {
        if self.views.len() <= level {
            self.views
                .resize(level.saturating_add(1), PanelView::default());
        }
        if let Some(there) = self.views.get_mut(level) {
            *there = view;
        }
        self.trim();
    }

    /// The path as text; none when there is nothing to keep. A path that is too long is kept as
    /// far as there is room: it would take the room of the rest of the tab.
    pub(in crate::app::front::firestore) fn to_text(&self) -> Option<String> {
        if *self == Self::default() {
            return None;
        }
        let mut kept = self.clone();
        // No more than the panels that there are.
        kept.widths.truncate(kept.chosen.len().saturating_add(1));
        kept.trim_widths();
        if kept == Self::default() {
            return None;
        }
        loop {
            let text = kept.written();
            if text.len() <= PANEL_PATH_BYTES {
                return Some(text);
            }
            let last = kept.chosen.len().checked_sub(1)?;
            kept.end_at(last);
            kept.widths.truncate(last.saturating_add(1));
        }
    }

    fn written(&self) -> String {
        let string = |text: &str| Json::String(text.to_owned());
        let path = self.chosen.iter();
        let path = path.map(|item| Json::Array(vec![string(item.kind()), string(&item.name())]));
        let views = self.views.iter().map(|view| string(view.kind()));
        let mut members = vec![
            (PATH, Json::Array(path.collect())),
            (VIEWS, Json::Array(views.collect())),
            (FOCUS, string(&self.focus.to_string())),
        ];
        if !self.widths.is_empty() {
            let width = |width: &Option<u16>| width.map(|it| it.to_string()).unwrap_or_default();
            let widths = self.widths.iter().map(|it| string(&width(it)));
            members.push((WIDTHS, Json::Array(widths.collect())));
        }
        let members = members.into_iter();
        let members = members.map(|(name, value)| (name.to_owned(), value));
        write(&Json::Object(members.collect()), Style::Compact)
    }

    /// What [`Self::to_text`] wrote. A path is taken as far as this build knows it, and what is
    /// not of that form is no path.
    pub(in crate::app::front::firestore) fn from_text(kept: &str) -> Self {
        let limits = Limits {
            max_bytes: PANEL_PATH_BYTES,
            max_depth: PANELS_JSON_DEPTH,
        };
        let Ok(kept) = read(kept.as_bytes(), limits) else {
            return Self::default();
        };
        let list = |name: &str| match member(&kept, name) {
            Some(Json::Array(items)) => items.as_slice(),
            _ => &[],
        };
        let mut chosen: Vec<Item> = Vec::new();
        for step in list(PATH) {
            let Json::Array(step) = step else {
                break;
            };
            let [Json::String(kind), Json::String(name)] = step.as_slice() else {
                break;
            };
            let item = Item::named(kind, name).filter(|item| item.follows(chosen.last()));
            let Some(item) = item else {
                break;
            };
            chosen.push(item);
        }
        let view_of = |view: &Json| match view {
            Json::String(kind) => PanelView::ALL.into_iter().find(|it| it.kind() == kind),
            _ => None,
        };
        let views = list(VIEWS).iter();
        let views = views.map(|view| view_of(view).unwrap_or_default());
        let panels = chosen.len().saturating_add(1);
        let focus = text(&kept, FOCUS).and_then(|focus| focus.parse().ok());
        let width_of = |width: &Json| match width {
            Json::String(width) => width.parse::<u16>().ok(),
            _ => None,
        };
        let widths = list(WIDTHS).iter().take(panels);
        let widths = widths.map(|width| width_of(width).map(|it| whole(f32::from(it))));
        let mut path = Self {
            views: views.take(panels).collect(),
            focus: focus.unwrap_or(0_usize).min(chosen.len()),
            chosen,
            widths: widths.collect(),
        };
        path.trim();
        path.trim_widths();
        path
    }
}

/// The panels of a tab: the path, what is typed in the filter of each, and how each orders its
/// documents.
#[derive(Clone, Default)]
pub(super) struct Panels {
    path: Arc<PanelPath>,
    filters: Vec<String>,
    /// Counts what was typed.
    filtered: u64,
    /// By the path of the collection. Those of the tab have the order of its table.
    orders: HashMap<String, Vec<SortKey>>,
    revision: u64,
    /// What there was when each was last given its table.
    given: Option<PanelsSeen>,
}

impl Panels {
    pub(super) fn at(path: &Arc<PanelPath>) -> Self {
        Self {
            path: Arc::clone(path),
            ..Self::default()
        }
    }

    pub(super) const fn path(&self) -> &Arc<PanelPath> {
        &self.path
    }

    pub(super) fn are_filtered(&self) -> bool {
        self.filters.iter().any(|filter| !filter.is_empty())
    }

    /// The same in another place: what was typed is of the old one (UX-309), and so is the order,
    /// which names fields.
    pub(super) fn without_filters(self) -> Self {
        Self {
            filters: Vec::new(),
            orders: HashMap::new(),
            ..self
        }
    }

    const fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn filter(&self, level: usize) -> &str {
        self.filters.get(level).map_or("", String::as_str)
    }

    pub(super) const fn filtered(&self) -> u64 {
        self.filtered
    }

    pub(super) fn keep_order(&mut self, path: String, order: Vec<SortKey>) {
        self.orders.insert(path, order);
    }

    pub(super) fn order_of(&self, path: &str) -> Vec<SortKey> {
        self.orders.get(path).cloned().unwrap_or_default()
    }

    /// Whether there is something else than when this was asked last.
    pub(super) fn look(&mut self, now: PanelsSeen) -> bool {
        self.given.replace(now) != Some(now)
    }
}

/// What a panel is of.
#[derive(Clone)]
pub enum PanelOf {
    /// The documents of a collection, or in the first panel what the tab shows.
    Documents(Spot),
    /// The collections and the fields of a document, as the tab holds it. `there` is false for a
    /// path without a document, and for one that was deleted, which shows what it held (FS-205).
    Document {
        spot: Spot,
        row: Arc<DataRow>,
        there: bool,
    },
    /// What is in a map or an array of the document at `spot`.
    Value {
        spot: Spot,
        row: Arc<DataRow>,
        steps: Vec<Item>,
    },
    /// What was chosen before it is not among what is loaded.
    Absent,
}

impl PanelOf {
    /// The map or the array of a [`PanelOf::Value`].
    #[must_use]
    pub fn value(&self) -> Option<&Value> {
        match self {
            Self::Value { row, steps, .. } => value_at(row, steps),
            _ => None,
        }
    }

    /// The document or the collection that is asked for to fill it.
    const fn asked(&self) -> Option<&Spot> {
        match self {
            Self::Documents(spot) | Self::Document { spot, .. } => Some(spot),
            Self::Value { .. } | Self::Absent => None,
        }
    }
}

/// One line of a panel.
#[derive(Clone)]
pub enum PanelItem {
    Document {
        row: Arc<DataRow>,
        /// False for a path without a document, and for one that was deleted.
        there: bool,
    },
    Collection(String),
    Field(String),
    Index(usize),
}

impl PanelItem {
    /// What is chosen with it.
    #[must_use]
    pub fn item(&self) -> Item {
        match self {
            Self::Document { row, .. } => Item::Document(row.id.clone()),
            Self::Collection(name) => Item::Collection(name.clone()),
            Self::Field(name) => Item::Field(name.clone()),
            Self::Index(at) => Item::Index(*at),
        }
    }

    /// Whether it is counted: what was deleted is not (FS-205).
    fn is_counted(&self) -> bool {
        !matches!(self, Self::Document { row, .. } if row.is_deleted())
    }

    fn passes(&self, filter: &str) -> bool {
        match self {
            Self::Document { row, .. } => matches(&row.id, filter, false),
            Self::Collection(name) | Self::Field(name) => matches(name, filter, false),
            Self::Index(at) => matches(&at.to_string(), filter, false),
        }
    }
}

/// A panel as it is shown now.
pub struct Panel {
    pub of: PanelOf,
    pub chosen: Option<Item>,
    pub view: PanelView,
    pub filter: String,
    /// The loaded items whose names the filter lets through (FS-053).
    pub items: Vec<PanelItem>,
    /// How many of these are there, and how many are loaded.
    pub passing: usize,
    pub loaded: usize,
    /// How many documents arrived that cannot be read here, and are in no list (SEC-061).
    pub unread: u64,
    /// A page was answered. A panel of which none was waits for the user, also after a restart
    /// (UX-024).
    pub read: bool,
    /// What stands after the items.
    pub ending: Option<Tail>,
    /// Whether that waits for the answer to a question before a large read.
    pub waits: bool,
}

/// All panels, from the collection on.
pub struct ShownPanels {
    pub panels: Vec<Panel>,
    pub focused: usize,
}

/// What the panels were drawn from: while it is the same, they are too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelsSeen {
    rows: (u64, u64),
    below: u64,
    state: u64,
    ending: (bool, bool, bool),
}

/// Where an item leads.
enum Leads {
    To(PanelOf),
    /// It is there and holds nothing of its own.
    Nowhere,
    /// It is not among what is loaded.
    Missing,
}

fn value_at<'a>(row: &'a DataRow, steps: &[Item]) -> Option<&'a Value> {
    let (first, rest) = steps.split_first()?;
    let Item::Field(name) = first else {
        return None;
    };
    rest.iter()
        .try_fold(row.fields.get(name)?, |value, step| match (value, step) {
            (Value::Map(map), Item::Field(name)) => map.get(name),
            (Value::Array(items), Item::Index(at)) => items.get(*at),
            _ => None,
        })
}

impl Collection {
    /// What is chosen in the panels, and how each is looked at.
    #[must_use]
    pub const fn panel_path(&self) -> &Arc<PanelPath> {
        self.panels.path()
    }

    /// What the panels are drawn from now. [`Self::shown_panels`] is asked only when this changed.
    #[must_use]
    pub const fn panels_seen(&self) -> PanelsSeen {
        PanelsSeen {
            rows: (self.revision, self.loads),
            below: self.tree_revision,
            state: self.panels.revision,
            ending: (
                self.running.is_some(),
                self.asks.is_some(),
                self.halted.is_some(),
            ),
        }
    }

    /// Where `item` of the panel `of` at `level` leads. The first panel holds the rows of the tab,
    /// and in a collection group the same collection can come again below them.
    fn leads(&self, level: usize, of: &PanelOf, item: &Item) -> Leads {
        let value = |spot: &Spot, row: &Arc<DataRow>, steps: Vec<Item>| match value_at(row, &steps)
        {
            Some(Value::Map(_) | Value::Array(_)) => Leads::To(PanelOf::Value {
                spot: spot.clone(),
                row: Arc::clone(row),
                steps,
            }),
            Some(_) => Leads::Nowhere,
            None => Leads::Missing,
        };
        match (of, item) {
            (PanelOf::Documents(_), Item::Document(id)) if level == 0 => {
                let mut rows = self.shown.rows.iter().enumerate();
                rows.find(|(_, row)| row.id == *id)
                    .map_or(Leads::Missing, |(at, row)| {
                        Leads::To(PanelOf::Document {
                            spot: self.shown.spot_of(&self.spot, row),
                            row: Arc::clone(row),
                            there: !self.missing().contains(&at),
                        })
                    })
            }
            (PanelOf::Documents(spot), Item::Document(id)) => {
                let spot = spot.below(id);
                let row = spot.path().and_then(|path| self.below.found(path)).cloned();
                row.map_or(Leads::Missing, |row| {
                    let there = !row.is_deleted();
                    Leads::To(PanelOf::Document { spot, row, there })
                })
            }
            (PanelOf::Document { spot, .. }, Item::Collection(name)) => {
                let above = spot.path().unwrap_or_default();
                let listed = self.below.groups(above, 0).contains(name);
                // Until all names are there, one that was chosen before can still come.
                if listed || !self.below.is_whole(above) {
                    Leads::To(PanelOf::Documents(spot.below(name)))
                } else {
                    Leads::Missing
                }
            }
            (PanelOf::Document { spot, row, .. }, Item::Field(_)) => {
                value(spot, row, vec![item.clone()])
            }
            (PanelOf::Value { spot, row, steps }, Item::Field(_) | Item::Index(_)) => {
                let steps = steps.iter().chain([item]).cloned();
                value(spot, row, steps.collect())
            }
            _ => Leads::Missing,
        }
    }

    /// What each panel is of. A chosen value that holds nothing has no panel, even where more was
    /// chosen in it when it was a map, and nothing follows an item that is not among what is
    /// loaded. What was chosen further on is kept, and is shown once that item comes.
    fn places(&self) -> Vec<PanelOf> {
        let mut places = Vec::new();
        let mut here = PanelOf::Documents(self.spot.clone());
        for (level, item) in self.panels.path.chosen.iter().enumerate() {
            let next = match self.leads(level, &here, item) {
                Leads::To(next) => next,
                Leads::Missing => PanelOf::Absent,
                Leads::Nowhere => break,
            };
            let is_last = matches!(next, PanelOf::Absent);
            places.push(std::mem::replace(&mut here, next));
            if is_last {
                break;
            }
        }
        places.push(here);
        places
    }

    /// The panels, with what is loaded for each.
    #[must_use]
    pub fn shown_panels(&self) -> ShownPanels {
        let places = self.places();
        let focused = self.panels.path.focus.min(places.len().saturating_sub(1));
        let panels = places.into_iter().enumerate();
        let panels = panels.map(|(level, of)| self.panel(level, of));
        ShownPanels {
            panels: panels.collect(),
            focused,
        }
    }

    fn panel(&self, level: usize, of: PanelOf) -> Panel {
        let mut items = if level == 0 {
            self.first_items()
        } else {
            self.items_of(&of)
        };
        let count = |items: &[PanelItem]| items.iter().filter(|item| item.is_counted()).count();
        let loaded = count(&items);
        let filter = self.panels.filter(level).to_owned();
        if !filter.is_empty() {
            items.retain(|item| item.passes(&filter));
        }
        let (read, ending, unread) = match of.asked().and_then(Spot::path) {
            _ if level == 0 => (self.read, self.ending(), self.unread()),
            Some(path) => self.below.standing(path),
            None => (true, None, 0),
        };
        let waits = match of.asked().and_then(Spot::path) {
            _ if level == 0 => self.asks.is_some(),
            Some(path) => self.below.waits(path),
            None => false,
        };
        Panel {
            chosen: self.panels.path.chosen(level).cloned(),
            view: self.panels.path.view(level),
            passing: count(&items),
            of,
            filter,
            items,
            loaded,
            unread,
            read,
            ending,
            waits,
        }
    }

    /// The collection whose documents the panel at `level` lists; none for a panel of something
    /// else. What was chosen says it, whether or not it is loaded.
    pub(super) fn panel_place(&self, level: usize) -> Option<Spot> {
        let place = self.place_at(level)?;
        (place == self.spot || place.kind() == SpotKind::Collection).then_some(place)
    }

    /// The collection or the document that the panel at `level` is of; none for a panel of a value.
    pub(super) fn place_at(&self, level: usize) -> Option<Spot> {
        let chosen = self.panels.path.chosen.get(..level)?;
        let mut place = self.spot.clone();
        for item in chosen {
            place = match item {
                // In a collection group it is the whole path.
                Item::Document(id) if id.contains('/') => place.at(id.as_str()),
                Item::Document(name) | Item::Collection(name) => place.below(name),
                Item::Field(_) | Item::Index(_) => return None,
            };
        }
        Some(place)
    }

    /// The panel that lists the documents of the collection at `spot`.
    pub(super) fn level_of(&self, spot: &Spot) -> Option<usize> {
        let levels = 0..=self.panels.path.chosen.len();
        let mut levels = levels.filter(|level| self.panel_place(*level).as_ref() == Some(spot));
        levels.next()
    }

    /// The collections below the first panel whose documents are shown.
    pub(super) fn collections_shown(&self) -> Vec<Spot> {
        let places = self.places().into_iter().skip(1);
        let collections = places.filter_map(|of| match of {
            PanelOf::Documents(spot) => Some(spot),
            _ => None,
        });
        collections.collect()
    }

    /// The rows of the tab in the order of its table, without those that its own local filter
    /// holds back.
    fn first_items(&self) -> Vec<PanelItem> {
        let rows = self.order().iter();
        let rows = rows.filter_map(|at| Some((at, self.shown.rows.get(at)?)));
        rows.map(|(at, row)| PanelItem::Document {
            row: Arc::clone(row),
            there: !self.missing().contains(&at),
        })
        .collect()
    }

    fn items_of(&self, of: &PanelOf) -> Vec<PanelItem> {
        match of {
            PanelOf::Documents(spot) => {
                let path = spot.path().unwrap_or_default();
                let item = |row: &Arc<DataRow>| PanelItem::Document {
                    there: !row.is_deleted(),
                    row: Arc::clone(row),
                };
                // In the order of their table.
                match self.below.sheet(path) {
                    Some(sheet) => {
                        let rows = sheet.order().iter();
                        rows.filter_map(|at| sheet.rows().get(at).map(item))
                            .collect()
                    }
                    None => {
                        let rows = self.below.documents(path, 0);
                        rows.map(|(_, row)| item(row)).collect()
                    }
                }
            }
            PanelOf::Document { spot, row, .. } => {
                let names = self.below.groups(spot.path().unwrap_or_default(), 0);
                let names = names.iter().cloned().map(PanelItem::Collection);
                let fields = row.fields.iter();
                names
                    .chain(fields.map(|(name, _)| PanelItem::Field(name.clone())))
                    .collect()
            }
            PanelOf::Value { .. } => match of.value() {
                Some(Value::Map(map)) => {
                    let names = map.iter().map(|(name, _)| name.clone());
                    names.map(PanelItem::Field).collect()
                }
                Some(Value::Array(items)) => (0..items.len()).map(PanelItem::Index).collect(),
                _ => Vec::new(),
            },
            PanelOf::Absent => Vec::new(),
        }
    }

    /// What stands after the rows of the tab.
    fn ending(&self) -> Option<Tail> {
        if self.running.is_some() || self.asks.is_some() {
            return Some(Tail::Loading);
        }
        if let Some(halted) = &self.halted {
            return Some(Tail::Failed(said(&halted.report)));
        }
        (self.shown.more != More::None).then_some(Tail::More)
    }

    /// Chooses `item` in the panel at `level`, or nothing, and has that panel the focus. What was
    /// chosen after it goes, with the filters and views of the panels there; choosing the same
    /// once more changes nothing of them. Nothing is read: whether the panel after it was not asked
    /// for yet, so that [`Self::load_panel`] is the next step.
    pub fn choose_in_panel(&mut self, level: usize, item: Option<Item>) -> bool {
        let places = self.places();
        let Some(of) = places.get(level) else {
            return false;
        };
        let mut next = None;
        if let Some(item) = &item {
            next = match self.leads(level, of, item) {
                Leads::To(next) => Some(next),
                Leads::Nowhere => None,
                Leads::Missing => return false,
            };
        }
        let same = item.as_ref() == self.panels.path.chosen(level);
        let path = Arc::make_mut(&mut self.panels.path);
        if !same {
            path.end_at(level);
            path.chosen.extend(item);
            self.panels.filters.truncate(level.saturating_add(1));
        }
        path.focus = level;
        self.panels.changed();
        self.open_sheets();
        let path = next.as_ref().and_then(PanelOf::asked).and_then(Spot::path);
        path.is_some_and(|path| {
            let (read, ending, _) = self.below.standing(path);
            !read && ending.is_none()
        })
    }

    /// The panel in use. What was read since can have ended the path before it: what is shown says
    /// which it is then.
    #[must_use]
    pub fn focused_panel(&self) -> usize {
        self.panels.path.focus
    }

    /// Gives the panel at `level` the focus, or the last where there are not so many.
    pub fn focus_panel(&mut self, level: usize) {
        let last = self.places().len().saturating_sub(1);
        Arc::make_mut(&mut self.panels.path).focus = level.min(last);
        self.panels.changed();
    }

    /// Shows what the panel at `level` holds in another way.
    pub fn view_panel(&mut self, level: usize, view: PanelView) {
        if level < self.places().len() {
            Arc::make_mut(&mut self.panels.path).set_view(level, view);
            self.panels.changed();
        }
    }

    /// The user made the panel at `level` this wide, in points, or as wide as usual. What the panels
    /// hold stays as it is, so that nothing is made anew while an edge is dragged.
    pub fn set_panel_width(&mut self, level: usize, width: Option<f32>) {
        if level <= self.panels.path.chosen.len() {
            Arc::make_mut(&mut self.panels.path).set_width(level, width);
        }
    }

    /// Lists only what holds `text` in its name, of what is loaded in the panel at `level`.
    pub fn filter_panel(&mut self, level: usize, text: &str) {
        if level >= self.places().len() {
            return;
        }
        let filters = &mut self.panels.filters;
        if filters.len() <= level {
            filters.resize(level.saturating_add(1), String::new());
        }
        if let Some(filter) = filters.get_mut(level) {
            text.clone_into(filter);
        }
        self.panels.filtered = self.panels.filtered.wrapping_add(1);
        self.panels.changed();
        if let Some(spot) = self.panel_place(level) {
            self.select_shown(&spot);
        }
    }

    /// Asks for what comes next in the panel at `level`: its first page, one more, or the one that
    /// did not come.
    pub(in crate::app::front::firestore) fn load_panel(&mut self, engine: &Reader, level: usize) {
        if level == 0 {
            if self.halted.is_some() {
                self.again(engine);
            } else {
                self.more(engine);
            }
            return;
        }
        let places = self.places();
        let spot = places.get(level).and_then(PanelOf::asked);
        if let Some(spot) = spot
            && self.below.load(engine, spot, 0, None)
        {
            self.open_sheets();
            self.redraw_tree();
        }
    }
}
