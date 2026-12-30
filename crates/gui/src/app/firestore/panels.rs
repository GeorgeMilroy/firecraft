//! The panels of a collection (UX-214): one beside the other for each level of the path that the
//! user follows, each with its own filter, menu, state and width. Where one region is shown at a
//! time, that is the panel in use, with the way back to the one before.
//!
//! The lines of the panels are rows as those of the other views are, so that what a menu or a key
//! means is found in the same way: in the panel in use, and in no other.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::Value;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::{
    DataView, Detailed, Item, Panel, PanelOf, PanelPath, PanelView, ShownPanels,
};
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::json_state::{JsonForm, JsonViewState, Prepared};
use firecraft_ui_core::data_views::tree_nodes::{Step, Tail};
use firecraft_ui_core::dates::number;
use firecraft_ui_core::tokens::shape::HALF;
use firecraft_ui_core::tokens::shell::{PANEL_MAX, SIDE_MIN};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Div, DragMoveEvent, ElementId, Empty, Entity, FocusHandle,
    Focusable as _, KeyDownEvent, MouseButton, Pixels, Role, ScrollHandle, SharedString, Stateful,
    Subscription, Window, div, point, px,
};

use super::super::AppView;
use super::super::offers::{Deed, Does, Offer, about, with_keys};
use super::super::parts::{loading, say, short, short_name, told, words};
use super::copying::cells_words;
use super::inspector::{edge, width_with};
use super::meant::Meant;
use super::navigator::icon_of;
use super::panel_rows::{Items, name_of};
use super::panes::{
    CloneView as _, Held, Pane, Seen, Surface, Way, indent, table_columns, tree_columns,
};
use super::show::{
    Documents, Lines, NAME, Nodes, VALUE, capital, documents_words, read_only_words, unread_words,
};
use super::tab::read;
use crate::components::button::{Button, Height, Kind};
use crate::components::field::{self, Breaks, TextField};
use crate::components::scroll::ScrollArea;
use crate::components::table::{Column, Event, Place};
use crate::components::{Look, Use, inner_ring, is_ringed};
use crate::icons::{Draw as _, Icon};
use crate::keys::is_typing;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// What is dragged when the edge of a panel is: its tab and its level.
struct Edge(TabId, usize);

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// What a panel is of: a collection or a document, and the steps to a value in that.
pub(super) type PlaceOf = (Spot, Vec<Item>);

/// What is kept for one panel.
struct Level {
    items: Rc<Items>,
    filter: Entity<TextField>,
    /// The whole of it, which has the focus while it has no lines.
    area: FocusHandle,
    load: FocusHandle,
    edge: FocusHandle,
    /// How wide the user made the names in its tree, in points, where nothing else keeps it.
    names: Option<f32>,
    /// Items under different parents are selected together in its tree (UX-218). It goes with the
    /// panel: nothing keeps it for another time.
    across: bool,
    /// Its text, which is written once for all its folds.
    prepared: Option<Rc<Prepared>>,
    /// Whether Find went to one of its lines, which is then the active one.
    found: bool,
    _events: [Subscription; 2],
}

/// The panels of one tab.
#[derive(Default)]
pub(super) struct Panels {
    levels: Vec<Level>,
    seen: Option<Seen>,
    focused: usize,
    scroll: ScrollHandle,
    /// The details are open beside them.
    has_details: bool,
    room: Room,
}

/// The room that the panels had when they were drawn last.
#[derive(Clone, Copy, Default)]
enum Room {
    #[default]
    Unknown,
    /// All of it was for the one in use.
    Alone,
    Wide {
        pixels: f32,
        scale: f32,
    },
}

/// How wide the first `count` panels are together, in points.
fn whole(path: &PanelPath, count: usize) -> f32 {
    (0..count).map(|level| path.width(level)).sum()
}

impl Panels {
    /// Whether items under different parents are selected together in the panel at `level`.
    pub(super) fn gathers(&self, level: usize) -> bool {
        self.levels.get(level).is_some_and(|it| it.across)
    }

    pub(super) fn gather(&mut self, level: usize, on: bool) {
        if let Some(there) = self.levels.get_mut(level) {
            there.across = on;
            // What it shows is made anew.
            self.seen = None;
        }
    }

    /// Scrolls sideways as little as shows the panel at `level`, and the one it leads to as far as
    /// there is room for both.
    fn reveal(&self, path: &PanelPath, level: usize, scale: f32) {
        self.reveal_in(
            path,
            level,
            scale,
            f32::from(self.scroll.bounds().size.width),
        );
    }

    /// The same with `view` as the room that there is, in pixels.
    fn reveal_in(&self, path: &PanelPath, level: usize, scale: f32, view: f32) {
        if view <= 0.0 {
            return;
        }
        let left = whole(path, level) * scale;
        let next = level.saturating_add(2).min(self.levels.len());
        let right = whole(path, next) * scale;
        let now = self.scroll.offset();
        let from = -f32::from(now.x);
        let to = from.max(right - view).min(left);
        if (to - from).abs() > f32::EPSILON {
            self.scroll.set_offset(point(px(-to), now.y));
        }
    }
}

/// Whether the text of a panel is of one document or a value in it, which the filter of its names
/// leaves as it is.
fn is_whole_text(panel: &Panel) -> bool {
    let of_one = matches!(panel.of, PanelOf::Document { .. } | PanelOf::Value { .. });
    of_one && panel.view == PanelView::Json
}

/// The view that a panel is in, whether or not there is something to draw.
fn shown_as(panel: &Panel) -> PanelView {
    match panel.view {
        // Only documents have columns.
        PanelView::Table if !matches!(panel.of, PanelOf::Documents(_)) => PanelView::List,
        view => view,
    }
}

/// How what a panel holds is drawn; none while it has nothing to draw.
fn drawn_as(panel: &Panel) -> Option<PanelView> {
    if is_whole_text(panel) {
        // At a path without a document there is no text.
        let there = !matches!(panel.of, PanelOf::Document { there: false, .. });
        return (there && panel.loaded > 0).then_some(PanelView::Json);
    }
    (!panel.items.is_empty()).then(|| shown_as(panel))
}

/// As what `held` is drawn.
pub(super) const fn view_of(held: &Held) -> PanelView {
    match held {
        Held::Documents(_) => PanelView::Table,
        Held::Nodes(_) => PanelView::Tree,
        Held::Lines(_) => PanelView::Json,
        Held::Items(_) => PanelView::List,
    }
}

/// How many lines a panel has, with how many of them its filter lets through (FS-053).
fn counted(panel: &Panel) -> String {
    // Also while a page is read, waited for or refused: until the last came, more may exist.
    let more = panel.ending.is_some();
    if !panel.filter.is_empty() && !is_whole_text(panel) {
        return tr!(
            "{passing} of {loaded} loaded",
            passing = number(panel.passing),
            loaded = number(panel.loaded)
        );
    }
    match panel.of {
        PanelOf::Documents(_) => documents_words(panel.loaded, more),
        _ => tr!(one: "{count} item", other: "{count} items", count = panel.loaded),
    }
}

/// Whether something is on its way to a panel.
fn is_busy(panel: &Panel) -> bool {
    panel.ending == Some(Tail::Loading) && !panel.waits
}

/// What a panel without lines says in their place.
fn nothing(panel: &Panel) -> String {
    if is_whole_text(panel) && matches!(panel.of, PanelOf::Document { there: false, .. }) {
        return tr!("There is no document at this path.");
    }
    if panel.waits {
        return tr!("Nothing more is read before you answer.");
    }
    if panel.loaded > 0 && !is_whole_text(panel) {
        return tr!("None of what is loaded passes the filter.");
    }
    match &panel.of {
        PanelOf::Absent => tr!(
            "It is not among what is loaded. Load more in the panel before it, or choose something \
             else there."
        ),
        _ if !panel.read => tr!("Not loaded"),
        _ if panel.ending.is_some() => tr!("Nothing was loaded yet."),
        PanelOf::Documents(_) if panel.unread > 0 => {
            tr!("None of the documents that were read can be shown here.")
        }
        PanelOf::Documents(_) => tr!("No documents"),
        PanelOf::Document { there: false, .. } => tr!("There is no document at this path."),
        PanelOf::Document { .. } => tr!("The document has no fields and no collections."),
        PanelOf::Value { .. } => tr!("It is empty."),
    }
}

const fn icon(of: &PanelOf) -> Icon {
    match of {
        PanelOf::Documents(_) => icon_of(SpotKind::Collection),
        PanelOf::Document { .. } => icon_of(SpotKind::Document),
        PanelOf::Value { .. } => Icon::Braces,
        PanelOf::Absent => Icon::Minus,
    }
}

/// Whether a panel has a field that filters it.
fn is_filtered(panel: &Panel) -> bool {
    let has_names = !matches!(panel.of, PanelOf::Absent) && !is_whole_text(panel);
    has_names && (panel.loaded > 0 || !panel.filter.is_empty())
}

/// What the button that reads more of a panel says, if it has one. It stays while it cannot be
/// pressed: whoever pressed it keeps the focus.
fn load_words(panel: &Panel) -> Option<String> {
    match &panel.ending {
        _ if matches!(panel.of, PanelOf::Absent) => None,
        Some(Tail::More) => Some(tr!("Load more")),
        Some(Tail::Failed(_)) => Some(tr!("Try again")),
        Some(Tail::Loading) if panel.loaded > 0 && matches!(panel.of, PanelOf::Documents(_)) => {
            Some(tr!("Load more"))
        }
        Some(Tail::Loading) => Some(tr!("Load")),
        None => (!panel.read).then(|| tr!("Load")),
    }
}

/// The ID of a part of the panel at `level`, which is another when the panel is of something else: a
/// press on what was there before says nothing of what is there now.
fn identity(part: &'static str, level: usize, of: &PanelOf) -> ElementId {
    let mut path = String::new();
    if let Some((spot, steps)) = of.place() {
        path.push_str(spot.path().unwrap_or_default());
        for step in steps {
            // No name in a path holds this.
            path.push(char::from(0));
            path.push_str(&step.name());
        }
    }
    ElementId::from((ElementId::from((part, level)), SharedString::from(path)))
}

/// That the row at `row` is what the panel after this one shows.
fn leading_on(row: usize) -> (usize, SharedString) {
    (row, tr!("Shown in the next panel").into())
}

const fn icon_of_view(view: PanelView) -> Icon {
    match view {
        PanelView::List => Icon::Rows2,
        PanelView::Table => Icon::Table,
        PanelView::Tree => Icon::ListTree,
        PanelView::Json => Icon::Braces,
    }
}

/// The step of a tree to `item` from what holds it.
fn step_of(item: Item) -> Step {
    match item {
        Item::Index(at) => Step::Index(at),
        Item::Collection(name) => Step::Group(name),
        Item::Document(name) | Item::Field(name) => Step::Field(name),
    }
}

/// What of a panel has the focus, of what is not always drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The panel itself, for want of anything in it.
    Area,
    Lines,
    Filter,
    Load,
}

impl AppView {
    // ----- what is kept -------------------------------------------------------------------------

    /// Brings the panels in line with the state. A panel of another place than before begins anew,
    /// and when it had the focus, that goes to the panel in use. Where the part that had it is not
    /// drawn any more, the focus stays in the panel.
    pub(super) fn sync_panels(
        &mut self,
        tab: TabId,
        pane: &mut Pane,
        mut seen: Seen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let collection = self.front.firestore.collection(tab)?;
        seen.panels = Some(collection.panels_seen());
        if pane.panels.seen.as_ref() == Some(&seen) {
            return Some(());
        }
        let show = self.showing_in(tab, collection.this());
        let ShownPanels { panels, focused } = collection.shown_panels();
        let collection = self.front.firestore.collection_mut(tab)?;
        collection.write_panels(&panels);
        let had = |it: &Level| it.area.contains_focused(window, cx);
        let had = pane.panels.levels.iter().position(had);
        let part = had.and_then(|had| Self::focused_part(pane, had, window, cx));
        let count = panels.len();
        let mut kept = pane.panels.levels.len();
        let mut name = pane.spot.id().to_owned();
        for (level, panel) in panels.into_iter().enumerate() {
            let next = panel.chosen.as_ref().map(name_of).unwrap_or_default();
            let items = Items::new(panel, std::mem::replace(&mut name, next), show.clone());
            let items = Rc::new(items);
            let there = pane.panels.levels.get(level);
            if there.is_none_or(|there| !there.items.is_of(&items)) {
                kept = kept.min(level);
                Self::end_panels(pane, level);
                let begun = self.begin_panel(tab, level, Rc::clone(&items), window, cx);
                pane.panels.levels.push(begun);
            } else if let Some(there) = pane.panels.levels.get_mut(level) {
                there.items = Rc::clone(&items);
            }
            let view = drawn_as(&items.panel).unwrap_or_default();
            let was = pane.held(Way::Panel(level));
            if was.is_some_and(|was| view_of(was) != view) {
                pane.let_go(Way::Panel(level));
            }
            let place = items.panel.of.place().map(|(spot, _)| spot);
            match (view, place) {
                (PanelView::Table, Some(spot)) => {
                    self.sync_table(tab, level, pane, &items, &spot, &seen, window, cx);
                }
                (PanelView::Tree, Some(_)) => {
                    self.sync_tree(tab, level, pane, &items, &seen, window, cx);
                }
                (PanelView::Json, Some(_)) => {
                    self.sync_panel_text(tab, level, pane, &items, &seen, window, cx);
                }
                _ => self.sync_lines(tab, level, pane, items, &seen, window, cx),
            }
        }
        kept = kept.min(count);
        Self::end_panels(pane, count);
        let collection = self.front.firestore.collection_mut(tab)?;
        if collection.focused_panel() != focused {
            collection.focus_panel(focused);
            seen.panels = Some(collection.panels_seen());
        }
        for level in 0..count {
            let way = Way::Panel(level);
            // A list shows what was chosen in it, in use or not.
            let selects = pane.held(way).map(view_of) != Some(PanelView::List);
            if let Some(Surface::Grid(table)) = pane.surface(way).filter(|_| selects) {
                table.update(cx, |table, cx| table.set_muted(level != focused, cx));
            }
        }
        let moved = pane.panels.focused != focused || kept < count;
        pane.panels.focused = focused;
        pane.panels.seen = Some(seen);
        if moved {
            let path = collection.panel_path();
            pane.panels.reveal(path, focused, Theme::of(cx).scale);
        }
        let to = had.and_then(|had| {
            if had >= kept {
                return Some(focused);
            }
            let panel = &pane.panels.levels.get(had)?.items.panel;
            let is_there = match part? {
                Part::Area => drawn_as(panel).is_none(),
                // It may be another table than before.
                Part::Lines => {
                    drawn_as(panel).is_some() && Self::is_in_lines(pane, had, window, cx)
                }
                Part::Filter => is_filtered(panel),
                Part::Load => load_words(panel).is_some(),
            };
            (!is_there).then_some(had)
        });
        if let Some(focus) = to.and_then(|to| Self::panel_focus(pane, to, cx)) {
            window.focus(&focus, cx);
        }
        Some(())
    }

    /// What of the panel at `level` has the focus.
    fn focused_part(pane: &Pane, level: usize, window: &Window, cx: &App) -> Option<Part> {
        let there = pane.panels.levels.get(level)?;
        let has = |focus: &FocusHandle| focus.contains_focused(window, cx);
        if there.area.is_focused(window) {
            Some(Part::Area)
        } else if has(&there.filter.focus_handle(cx)) {
            Some(Part::Filter)
        } else if there.load.is_focused(window) {
            Some(Part::Load)
        } else {
            Self::is_in_lines(pane, level, window, cx).then_some(Part::Lines)
        }
    }

    fn is_in_lines(pane: &Pane, level: usize, window: &Window, cx: &App) -> bool {
        let Some(Surface::Grid(table)) = pane.surface(Way::Panel(level)) else {
            return false;
        };
        table.focus_handle(cx).contains_focused(window, cx)
    }

    /// Lets go of the panels from `level` on.
    fn end_panels(pane: &mut Pane, level: usize) {
        pane.panels.levels.truncate(level);
        pane.keep_ways(|way| !matches!(way, Way::Panel(at) if at >= level));
    }

    fn begin_panel(
        &self,
        tab: TabId,
        level: usize,
        items: Rc<Items>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Level {
        let label = tr!("Filter {name}", name = short_name(&items.name));
        let typed = items.panel.filter.clone();
        let filter = cx.new(|cx| {
            TextField::new(label, Breaks::AtEnd, window, cx)
                .label_hidden()
                .compact()
                .placeholder(tr!("Filter what is loaded"))
                .search()
                .text(typed)
        });
        let changed = cx.subscribe_in(&filter, window, move |this, filter, event, window, cx| {
            if *event == field::Event::Changed {
                let text = filter.read(cx).value().to_owned();
                if let Some(collection) = this.front.firestore.collection_mut(tab) {
                    collection.filter_panel(level, &text);
                }
                this.settle(window, cx);
            }
        });
        let area = cx.focus_handle();
        // Whatever way the focus comes into a panel, that panel is the one in use.
        let entered = cx.on_focus_in(&area, window, move |this, window, cx| {
            this.use_panel(tab, level, window, cx);
        });
        Level {
            items,
            filter,
            area,
            load: cx.focus_handle().tab_stop(true),
            edge: cx.focus_handle().tab_stop(true),
            names: None,
            across: false,
            prepared: None,
            found: false,
            _events: [changed, entered],
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the parts of one view, made in one place"
    )]
    fn sync_lines(
        &self,
        tab: TabId,
        level: usize,
        pane: &mut Pane,
        items: Rc<Items>,
        seen: &Seen,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &items.panel;
        let chosen = panel.chosen.as_ref().and_then(|item| items.place(item));
        let busy = is_busy(panel);
        let has_lines = !panel.items.is_empty();
        let said = counted(panel);
        let name = tr!("Items of {name}", name = short_name(&items.name));
        let columns = vec![Column::new(NAME, tr!("Name"), SIDE_MIN).fills()];
        let held = Held::Items(Rc::clone(&items));
        let way = Way::Panel(level);
        // Until the user goes to a line, the active one is that which is chosen, or the first.
        let untouched = match pane.surface(way) {
            Some(Surface::Grid(table)) => table.read(cx).pointed().is_none(),
            _ => true,
        };
        let there = pane.panels.levels.get(level);
        let goes = untouched && !there.is_some_and(|there| there.found);
        let table = self.grid(
            tab,
            way,
            pane,
            name,
            columns,
            items,
            held,
            seen.clone(),
            window,
            cx,
        );
        table.update(cx, |table, cx| {
            // What is chosen is known by its name, which the state keeps.
            table.set_selection(Arc::new(BTreeSet::from_iter(chosen)), false, cx);
            let place = Place {
                row: has_lines.then(|| chosen.unwrap_or(0)),
                column: 0,
            };
            if goes && table.active() != place {
                table.go_to(place, cx);
            }
            table.set_busy(busy, cx);
            table.set_description(said, cx);
        });
    }

    /// The documents of the collection at `spot` as a table, whose order and selection are those that
    /// the state has for it.
    #[allow(
        clippy::too_many_arguments,
        reason = "the parts of one view, made in one place"
    )]
    fn sync_table(
        &self,
        tab: TabId,
        level: usize,
        pane: &mut Pane,
        items: &Items,
        spot: &Spot,
        seen: &Seen,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let collection = self.front.firestore.collection(tab);
        let Some((collection, shown)) = collection.and_then(|it| Some((it, it.table_of(spot)?)))
        else {
            return;
        };
        let show = self.showing_in(tab, collection.this());
        let columns = table_columns(shown, &show, &Theme::of(cx));
        let documents = Rc::new(Documents::new(shown, show));
        let (selected, all) = (shown.selected().clone(), shown.is_all_selected());
        let (busy, said) = (is_busy(&items.panel), counted(&items.panel));
        let leads = items.leading().map(|(row, _)| leading_on(row));
        let name = short_name(spot.path().unwrap_or_default());
        let name = tr!("Documents of {collection}", collection = name);
        let held = Held::Documents(Rc::clone(&documents));
        let way = Way::Panel(level);
        let seen = seen.clone();
        let table = self.grid(
            tab, way, pane, name, columns, documents, held, seen, window, cx,
        );
        table.update(cx, |table, cx| {
            table.set_selection(selected, all, cx);
            table.set_leads(leads, cx);
            table.set_busy(busy, cx);
            table.set_description(said, cx);
        });
    }

    /// Where the panels are in the window while they stand beside each other, for what is drawn over
    /// one of them.
    pub(super) fn panels_bounds(&self, tab: TabId, way: Way) -> Option<Bounds<Pixels>> {
        let several = matches!(way, Way::Panel(_)) && self.class_in(tab) != LayoutClass::Compact;
        let pane = self.pane(tab).filter(|_| several)?;
        Some(pane.panels.scroll.bounds())
    }

    /// The details open beside the panels of `tab`, or close: the one in use stays in view.
    pub(super) fn sync_room(&self, tab: TabId, pane: &mut Pane, cx: &App) {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return;
        };
        let has_details = collection.looks.view == DataView::Panels
            && collection.looks.details == Some(true)
            && self.class_in(tab) != LayoutClass::Compact;
        let had = std::mem::replace(&mut pane.panels.has_details, has_details);
        if has_details && !had {
            let scale = Theme::of(cx).scale;
            let room = f32::from(pane.panels.scroll.bounds().size.width);
            // They were not drawn yet.
            let room = room - self.inspector_width(tab) * scale;
            let (path, level) = (collection.panel_path(), pane.panels.focused);
            pane.panels.reveal_in(path, level, scale, room);
        }
    }

    /// Is told how wide the place of the panels of `tab` is, each time that it is drawn. When there
    /// is less room than before, the panel in use stays in view if it was; one that the user has
    /// scrolled away stays where it is.
    pub(super) fn measure_panels(
        &mut self,
        tab: TabId,
        pixels: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let scale = Theme::of(cx).scale;
        let is_alone = self.class_in(tab) == LayoutClass::Compact;
        let Some(collection) = self.front.firestore.collection(tab) else {
            return;
        };
        let Some(pane) = self.panes.get_mut(&tab) else {
            return;
        };
        let panels = &mut pane.panels;
        let now = if is_alone {
            Room::Alone
        } else {
            Room::Wide { pixels, scale }
        };
        let was = std::mem::replace(&mut panels.room, now);
        if is_alone || pixels <= 0.0 {
            return;
        }
        let path = collection.panel_path();
        let [left, right] = [0, 1].map(|more| whole(path, panels.focused.saturating_add(more)));
        let was_in_view = match was {
            Room::Unknown => false,
            Room::Alone => true,
            // In points, since the zoom takes room too.
            Room::Wide {
                pixels: before,
                scale: of,
            } => {
                let from = -f32::from(panels.scroll.offset().x) / of;
                let room = before / of;
                pixels / scale < room - 1.0 && left >= from - 1.0 && right <= from + room + 1.0
            }
        };
        if !was_in_view {
            return;
        }
        let offset = panels.scroll.offset();
        let from = -f32::from(offset.x);
        let to = from.max(right * scale - pixels).min(left * scale);
        if (to - from).abs() > f32::EPSILON {
            panels.scroll.set_offset(point(px(-to), offset.y));
            // It is told while the window is drawn, which shows it only the next time.
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
    }

    /// Scrolls sideways to the panel at `level`.
    pub(super) fn reveal_panel(&self, tab: TabId, level: usize, cx: &App) {
        let collection = self.front.firestore.collection(tab);
        if let Some((pane, collection)) = self.pane(tab).zip(collection) {
            let path = collection.panel_path();
            pane.panels.reveal(path, level, Theme::of(cx).scale);
        }
    }

    /// Find went to a line of the list in the panel at `level`.
    pub(super) fn found_in_list(&mut self, tab: TabId, level: usize) {
        let pane = self.pane_mut(tab);
        if let Some(there) = pane.and_then(|pane| pane.panels.levels.get_mut(level)) {
            there.found = true;
        }
    }

    /// What a panel holds as a tree, whose open nodes the state has.
    #[allow(
        clippy::too_many_arguments,
        reason = "the parts of one view, made in one place"
    )]
    fn sync_tree(
        &self,
        tab: TabId,
        level: usize,
        pane: &mut Pane,
        items: &Items,
        seen: &Seen,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &items.panel;
        let collection = self.front.firestore.collection(tab);
        let Some((collection, tree)) = collection.and_then(|it| Some((it, it.panel_tree(panel)?)))
        else {
            return;
        };
        let theme = Theme::of(cx);
        let is_of_documents = matches!(panel.of, PanelOf::Documents(_));
        // The filter of a document or a value is on the names in it.
        let only = (!is_of_documents && !panel.filter.is_empty()).then(|| {
            panel
                .items
                .iter()
                .map(|item| step_of(item.item()))
                .collect()
        });
        // What is in a document has no preview of its own.
        let place = is_of_documents.then_some(&tree.place);
        let preview = self.preview_in(tab, place);
        let show = self.showing_in(tab, collection.this());
        let most = show.settings.id_length();
        let most = most.map_or(usize::MAX, |most| most.saturating_add(1));
        let table = collection.table_of(&tree.place).filter(|_| is_of_documents);
        let ids = table.map_or(0, |table| table.widest_id());
        let given = match table {
            Some(table) => table.laid().name_width(),
            None => pane.panels.levels.get(level).and_then(|it| it.names),
        };
        let across = pane.panels.gathers(level);
        let nodes = Nodes::of_panel(tree, only, collection, preview, show).across(across);
        let nodes = Rc::new(nodes);
        let widest = ids.min(most).max(nodes.widest(indent(&theme)));
        // A panel has no more room than a narrow window.
        let columns = tree_columns(widest, given, true, &theme);
        let name = tr!("Tree of {name}", name = short_name(&items.name));
        let held = Held::Nodes(nodes.clone());
        let leads = items.leading().and_then(|(_, item)| match item {
            Item::Document(id) => nodes.row_with(&id),
            item => nodes.row_at_top(step_of(item)),
        });
        let leads = leads.map(leading_on);
        let way = Way::Panel(level);
        let mut seen = seen.clone();
        seen.across = across;
        let table = self.grid(tab, way, pane, name, columns, nodes, held, seen, window, cx);
        let (busy, said) = (is_busy(panel), counted(panel));
        table.update(cx, |table, cx| {
            table.set_leads(leads, cx);
            table.set_busy(busy, cx);
            table.set_description(said, cx);
        });
    }

    /// What a panel holds as JSON, which the state has written.
    #[allow(
        clippy::too_many_arguments,
        reason = "the parts of one view, made in one place"
    )]
    fn sync_panel_text(
        &self,
        tab: TabId,
        level: usize,
        pane: &mut Pane,
        items: &Items,
        seen: &Seen,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &items.panel;
        let collection = self.front.firestore.collection(tab);
        let text = collection.and_then(|it| it.panel_text(level));
        let (Some(text), Some(there)) = (text, pane.panels.levels.get_mut(level)) else {
            return;
        };
        let lines = if let Some(listed) = text.listed() {
            there.prepared = None;
            Lines::listed(listed.clone())
        } else {
            let one = match &panel.of {
                PanelOf::Document { row, .. } | PanelOf::Value { row, .. } => Some(row.clone()),
                PanelOf::Documents(_) | PanelOf::Absent => None,
            };
            let lines = text.view.clone_view(&mut there.prepared);
            lines.of(text.documents().cloned()).of_one(one)
        };
        let lines = (lines, text.view.prepared.widest);
        let name = tr!("JSON of {document}", document = short_name(&items.name));
        let way = Way::Panel(level);
        let table = self.text(tab, way, pane, name, lines, seen.clone(), window, cx);
        let (busy, said) = (is_busy(panel), counted(panel));
        table.update(cx, |table, cx| {
            table.set_busy(busy, cx);
            table.set_description(said, cx);
        });
    }

    /// What the panel `way` lists is called.
    pub(super) fn panel_name(&self, tab: TabId, way: Way) -> Option<String> {
        match way {
            Way::Panel(level) => Some(short_name(&self.items_at(tab, level)?.name)),
            _ => None,
        }
    }

    /// What the panel `way` is of; none for another view, and for what is not among what is
    /// loaded.
    pub(super) fn panel_of(&self, tab: TabId, way: Way) -> Option<PlaceOf> {
        match way {
            Way::Panel(level) => self.items_at(tab, level)?.panel.of.place(),
            _ => None,
        }
    }

    /// The collection or the document that the panel `way` is of or is in.
    pub(super) fn place_in_panel(&self, tab: TabId, way: Way) -> Option<Spot> {
        self.panel_of(tab, way).map(|(spot, _)| spot)
    }

    /// The collection in which `tab` creates a document and goes to one: its own, or while it shows
    /// panels that of the one in use, or that which the document of that is in. With its name where
    /// it is not the tab's own; none for a collection group, which is no place.
    pub(super) fn collection_in_use(&self, tab: TabId) -> Option<(Spot, Option<String>)> {
        let collection = self.front.firestore.collection(tab)?;
        let own = (!collection.is_group()).then(|| collection.spot());
        let of = |level: usize| match &self.items_at(tab, level)?.panel.of {
            // What the first one lists can be a group.
            PanelOf::Documents(_) if level == 0 => None,
            PanelOf::Documents(spot) => Some(spot.clone()),
            PanelOf::Document { spot, .. } | PanelOf::Value { spot, .. } => {
                let (above, _) = spot.path()?.rsplit_once('/')?;
                Some(spot.at(above))
            }
            PanelOf::Absent => None,
        };
        let in_panel = match self.way_of(tab, collection) {
            // One that shows nothing is after one that does.
            Way::Panel(level) => (0..=level).rev().find_map(of),
            _ => None,
        };
        let spot = in_panel.or_else(|| own.cloned())?;
        let name = (Some(&spot) != own).then(|| short(spot.id()));
        Some((spot, name))
    }

    /// What `tab` shows, by its name, while it shows panels: what is of the first of them or of its
    /// query says so, since another one can be in use.
    pub(super) fn named_beside_panels(&self, tab: TabId) -> Option<String> {
        let collection = self.front.firestore.collection(tab)?;
        let of_panels = collection.looks.view == DataView::Panels;
        let name = of_panels.then(|| short(collection.spot().id()))?;
        Some(if collection.is_group() {
            tr!("the collection group {name}", name = name)
        } else {
            name
        })
    }

    /// The level of the only panel that `tab` shows, where a low window has room for one line below
    /// it: that of the tab under the first panel, which is what the tab shows, and that of the panel
    /// under any other.
    pub(super) fn panel_alone(&self, tab: TabId) -> Option<usize> {
        let collection = self.front.firestore.collection(tab)?;
        let of_panels = collection.looks.view == DataView::Panels;
        let pane = self.pane(tab).filter(|_| of_panels && self.is_tight(tab))?;
        Some(pane.panels.focused)
    }

    /// The line of the panel at `level` that `row` of what it shows stands for, by its place among
    /// all that it lists; none for what is deeper than those, and for the lines of a text.
    fn line_of(&self, tab: TabId, level: usize, row: usize) -> Option<usize> {
        match self.pane(tab)?.held(Way::Panel(level))? {
            Held::Documents(_) | Held::Items(_) => Some(row),
            Held::Lines(_) => None,
            Held::Nodes(nodes) => {
                let item = match nodes.at_top(row)? {
                    Step::Row(_) => Item::Document(nodes.id(row)?.to_owned()),
                    Step::Field(name) => Item::Field(name),
                    Step::Group(name) => Item::Collection(name),
                    Step::Index(at) => Item::Index(at),
                    Step::Status => return None,
                };
                self.items_at(tab, level)?.place(&item)
            }
        }
    }

    /// The collection whose documents the panel at `level` lists.
    pub(super) fn listed_in(&self, tab: TabId, level: usize) -> Option<Spot> {
        match &self.items_at(tab, level)?.panel.of {
            PanelOf::Documents(spot) => Some(spot.clone()),
            _ => None,
        }
    }

    /// Why the panel at `level` shows no table though it is viewed as one: it has no row. None where
    /// it shows one, and in another view.
    pub(super) fn why_no_table(&self, tab: TabId, level: usize) -> Option<String> {
        let panel = &self.items_at(tab, level)?.panel;
        let is_empty = shown_as(panel) == PanelView::Table && drawn_as(panel).is_none();
        is_empty.then(|| {
            if panel.loaded > 0 {
                nothing(panel)
            } else {
                tr!("No document is loaded.")
            }
        })
    }

    /// Whether the panel at `level`, or anything in it, has the focus.
    pub(super) fn is_in_panel(&self, tab: TabId, level: usize, window: &Window, cx: &App) -> bool {
        let there = self.pane(tab).and_then(|it| it.panels.levels.get(level));
        there.is_some_and(|it| it.area.contains_focused(window, cx))
    }

    /// What has the focus when the panel at `level` is gone to: its lines, if it has any.
    fn panel_focus(pane: &Pane, level: usize, cx: &App) -> Option<FocusHandle> {
        let there = pane.panels.levels.get(level)?;
        match pane.surface(Way::Panel(level)) {
            Some(Surface::Grid(table)) if drawn_as(&there.items.panel).is_some() => {
                Some(table.focus_handle(cx))
            }
            _ => Some(there.area.clone()),
        }
    }

    /// What has the focus, when that is in the panels of the tab in front.
    pub(in crate::app) fn focused_in_panels(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<FocusHandle> {
        let (tab, _) = self.front.firestore_tab()?;
        let levels = &self.pane(tab)?.panels.levels;
        let mut areas = levels.iter().map(|it| &it.area);
        let is_in = areas.any(|area| area.contains_focused(window, cx));
        window.focused(cx).filter(|_| is_in)
    }

    /// Gives the focus to the panel in use, unless something lies over it or the tab in front shows
    /// no panels. Whether it did.
    pub(in crate::app) fn focus_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_covered() {
            return false;
        }
        let tab = self.front.firestore_tab().map(|(tab, _)| tab);
        let focus = tab.and_then(|tab| self.focus_in_panels(tab, window, cx));
        if let Some(focus) = &focus {
            window.focus(focus, cx);
        }
        focus.is_some()
    }

    /// A menu closed that was opened from `opener`, which had the focus in a panel. Where that is not
    /// drawn any more, the panel in use has it (UX-121).
    pub(in crate::app) fn regain_panel(
        &self,
        opener: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self
            .front
            .firestore_tab()
            .and_then(|(tab, _)| self.pane(tab));
        let mut levels = pane.into_iter().flat_map(|pane| &pane.panels.levels);
        if !levels.any(|it| it.area.contains(opener, window)) {
            self.focus_panel(window, cx);
        }
    }

    /// Whether `focus` is in a panel that is not the one in use, which it would bring into use.
    pub(in crate::app) fn is_in_another_panel(&self, focus: &FocusHandle, window: &Window) -> bool {
        let Some(tab) = self.tab_in_front() else {
            return false;
        };
        let Some((pane, Way::Panel(used))) = self.pane(tab).zip(self.current_way(tab)) else {
            return false;
        };
        let levels = pane.panels.levels.iter().enumerate();
        let mut others = levels.filter(|(level, _)| *level != used);
        others.any(|(_, it)| it.area.contains(focus, window))
    }

    /// What has the focus while `tab` draws panels: something in the panel in use. A tab that is of
    /// another project now, or that waits for something, keeps its panels and draws none.
    pub(super) fn focus_in_panels(
        &self,
        tab: TabId,
        window: &Window,
        cx: &App,
    ) -> Option<FocusHandle> {
        let Way::Panel(level) = self.current_way(tab)? else {
            return None;
        };
        let pane = self.pane(tab)?;
        let area = &pane.panels.levels.get(level)?.area;
        area.is_rendered(window)
            .then(|| Self::panel_focus(pane, level, cx))?
    }

    // ----- what the user does -------------------------------------------------------------------

    /// The panel at `level` is the one in use: menus, keys and the palette are for it.
    pub(in crate::app) fn use_panel(
        &mut self,
        tab: TabId,
        level: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(collection) = self.front.firestore.collection_mut(tab)
            && collection.looks.view == DataView::Panels
            && collection.focused_panel() != level
        {
            collection.focus_panel(level);
            self.settle(window, cx);
        }
    }

    /// Goes to the panel at `level`, with the focus.
    fn go_to_panel(
        &mut self,
        tab: TabId,
        level: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.focus_panel(level);
        }
        self.settle(window, cx);
        let focus = self.pane(tab).and_then(|pane| {
            let level = pane.panels.focused;
            Self::panel_focus(pane, level, cx)
        });
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
    }

    fn items_at(&self, tab: TabId, level: usize) -> Option<&Rc<Items>> {
        let levels = &self.pane(tab)?.panels.levels;
        levels.get(level).map(|level| &level.items)
    }

    /// Chooses the line at `row`, which is what asks for the panel after it, and with `goes_on`
    /// goes there. Where one panel is shown at a time that is the only way to see it.
    pub(in crate::app) fn choose_line(
        &mut self,
        tab: TabId,
        (level, row): (usize, usize),
        goes_on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((item, leads)) = self
            .items_at(tab, level)
            .and_then(|items| Some((items.item(row)?, items.leads(row))))
        else {
            return;
        };
        let one = self.class_in(tab) == LayoutClass::Compact;
        let next = level.saturating_add(1);
        let state = &mut self.front.firestore;
        if state.choose_in_panel(tab, level, Some(item)) {
            self.perform(read(Reading::Panel(tab, next)), window, cx);
        }
        if leads && (goes_on || one) {
            self.go_to_panel(tab, next, window, cx);
        } else {
            self.settle(window, cx);
        }
    }

    /// Chooses nothing any more in the panel at `level`, so that those after it go.
    fn choose_none(
        &mut self,
        tab: TabId,
        level: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.front.firestore.choose_in_panel(tab, level, None);
        self.settle(window, cx);
    }

    /// Whether the line at `row` is the one that is chosen.
    fn is_chosen(&self, tab: TabId, level: usize, row: usize) -> bool {
        let items = self.items_at(tab, level);
        items.is_some_and(|it| it.panel.chosen.is_some() && it.item(row) == it.panel.chosen)
    }

    /// Enter: opens a document or what a reference refers to, goes into what holds others, and
    /// shows another value whole.
    fn open_line(
        &mut self,
        tab: TabId,
        (level, row): (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(items) = self.items_at(tab, level).cloned() else {
            return;
        };
        if items.is_document(row) {
            let spot = self.document_at(tab, Way::Panel(level), row);
            self.open_spot(spot, window, cx);
        } else if let Some(Value::Reference(reference)) = items.value(row) {
            let spot = self.reference_spot(tab, reference);
            self.open_spot(spot, window, cx);
        } else if items.leads(row) {
            self.choose_line(tab, (level, row), true, window, cx);
        } else {
            self.expand(tab, row, VALUE, window, cx);
        }
    }

    /// F2 or a double click: edits the value in its place. What holds others, a document and a
    /// collection are opened as by Enter.
    fn edit_line(
        &mut self,
        tab: TabId,
        (level, row): (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let way = Way::Panel(level);
        if self.items_at(tab, level).is_some_and(|it| it.leads(row)) {
            self.open_line(tab, (level, row), window, cx);
        } else if !self.edit_cell(tab, way, (row, NAME), window, cx)
            && let Some(why) = self.why_not_in_place(tab, way, row)
        {
            self.say_briefly(why, window, cx);
        }
    }

    /// What `event` of the lines at `level` asks for. Whether that was something that panels alone
    /// have.
    pub(super) fn on_panel(
        &mut self,
        tab: TabId,
        level: usize,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Before anything is settled, which would give the table what was selected before.
        if matches!(event, Event::Selected)
            && let Some(place) = self.table_place(tab, Way::Panel(level))
        {
            self.take_selection(tab, Way::Panel(level), &place, cx);
        } else if matches!(event, Event::Selected) {
            self.point_in_panel(tab, level, cx);
        }
        // What follows asks which panel is in use, and the focus tells it only with the next frame.
        self.use_panel(tab, level, window, cx);
        // The lines of the other views are opened as those of the tab are.
        let held = self.pane(tab).and_then(|it| it.held(Way::Panel(level)));
        let is_list = matches!(held, Some(Held::Items(_)));
        match event {
            Event::Chosen(row) => self.choose_line(tab, (level, *row), false, window, cx),
            Event::Turned(row) if self.is_chosen(tab, level, *row) => {
                self.choose_none(tab, level, window, cx);
            }
            Event::Turned(row) => self.choose_line(tab, (level, *row), false, window, cx),
            Event::Opened { row, .. } if is_list => self.open_line(tab, (level, *row), window, cx),
            Event::Edit(row) => self.edit_line(tab, (level, *row), window, cx),
            _ => return false,
        }
        true
    }

    /// The document that the active line of the tree or the text at `level` is of is the current one
    /// of that panel, while something is selected there.
    fn point_in_panel(&mut self, tab: TabId, level: usize, cx: &App) {
        let way = Way::Panel(level);
        let Some(table) = self.table_of(tab, way) else {
            return;
        };
        let table = table.read(cx);
        let row = table.active().row.filter(|_| !table.selected().is_empty());
        let held = self.pane(tab).and_then(|pane| pane.held(way));
        let shown = row.zip(held).and_then(|(row, held)| held.document(row));
        let collection = self.front.firestore.collection(tab);
        let spot = shown.and_then(|(shown, _)| Some(collection?.spot_of_row(shown)));
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.point_in_panel(level, spot);
        }
    }

    /// What the place of the details says while there is no document in the table of `tab`, or in
    /// its panel in use, whose fields they could show.
    pub(super) fn no_details(&self, tab: TabId, cx: &App) -> String {
        let collection = self.front.firestore.collection(tab);
        let table = self.table_of(tab, Way::Table);
        let detailed = collection.map(|collection| {
            if matches!(self.current_way(tab), Some(Way::Panel(_))) {
                collection.detailed().clone()
            } else {
                collection.detailed_in_table(table.and_then(|table| table.read(cx).active().row))
            }
        });
        let path = |spot: &Spot| short_name(spot.path().unwrap_or_default());
        match detailed {
            Some(Detailed::Missing { spot, gone: true }) => tr!(
                "The document {document} is gone. It was deleted since it was read.",
                document = path(&spot)
            ),
            Some(Detailed::Missing { spot, gone: false }) => {
                tr!("There is no document at {path}.", path = path(&spot))
            }
            Some(Detailed::NotLoaded(spot)) => tr!(
                "The document {document} is not among what is loaded.",
                document = path(&spot)
            ),
            Some(Detailed::There { .. } | Detailed::Nothing) | None => {
                let way = self.current_way(tab);
                match way.and_then(|way| self.panel_name(tab, way)) {
                    Some(name) => tr!(
                        "Select a document in the panel {name} to see its fields here.",
                        name = name
                    ),
                    None => tr!("Select a document to see its fields here."),
                }
            }
        }
    }

    /// Left goes to the panel before, and Right into what the line leads to.
    fn panel_key(
        &mut self,
        tab: TabId,
        level: usize,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_typing(window) || event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "left" => {
                if let Some(before) = level.checked_sub(1) {
                    self.go_to_panel(tab, before, window, cx);
                }
            }
            "right" => {
                let table = self.table_of(tab, Way::Panel(level));
                if let Some(row) = table.and_then(|table| table.read(cx).active().row)
                    && let Some(row) = self.line_of(tab, level, row)
                    && self.items_at(tab, level).is_some_and(|it| it.leads(row))
                {
                    self.choose_line(tab, (level, row), true, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The ways in which the panel at `level` can be shown, of which one is chosen.
    fn view_offers(&self, tab: TabId, level: usize) -> Vec<Offer> {
        let Some(items) = self.items_at(tab, level) else {
            return Vec::new();
        };
        let of = items.panel.of.place();
        let documents = matches!(items.panel.of, PanelOf::Documents(_));
        let now = shown_as(&items.panel);
        let views = PanelView::of(documents).map(|view| {
            let of = of.clone();
            let deed = Deed::does(
                view.name(),
                Some(icon_of_view(view)),
                move |this, window, cx| {
                    // It may be a panel of something else by now.
                    if this.panel_of(tab, Way::Panel(level)) == of {
                        this.view_panel_as(tab, level, view, window, cx);
                    } else {
                        this.say_not_shown(window, cx);
                    }
                },
            );
            deed.one_of(view == now).into()
        });
        views.collect()
    }

    /// The same in one entry, for the panel in use while `tab` shows panels.
    pub(super) fn panel_views_offer(&self, tab: TabId) -> Option<Offer> {
        let Way::Panel(level) = self.current_way(tab)? else {
            return None;
        };
        let items = self.items_at(tab, level)?;
        items.panel.of.place()?;
        let name = short_name(&items.name);
        let icon = icon_of_view(shown_as(&items.panel));
        let deed = Deed::new(
            tr!("View the panel {name} as", name = name),
            Some(icon),
            Vec::new(),
        );
        Some(deed.inner(self.view_offers(tab, level)).into())
    }

    /// Shows what the panel at `level` holds as `view`. It is in use as soon as its menu is opened.
    pub(in crate::app) fn view_panel_as(
        &mut self,
        tab: TabId,
        level: usize,
        view: PanelView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.view_panel(level, view);
        }
        self.settle(window, cx);
    }

    /// Showing what the line at `row` leads to in the panel after it, or not any more.
    pub(super) fn choosing_offer(&self, tab: TabId, level: usize, row: usize) -> Option<Offer> {
        let row = self.line_of(tab, level, row)?;
        let items = self.items_at(tab, level).filter(|it| it.leads(row))?;
        let item = items.item(row)?;
        let chosen = self.is_chosen(tab, level, row);
        let (label, icon) = if chosen {
            (tr!("Close the panels after this one"), Icon::X)
        } else {
            (tr!("Show in the next panel"), Icon::ChevronRight)
        };
        let deed = Deed::does(label, Some(icon), move |this, window, cx| {
            let items = this.items_at(tab, level);
            // It is told by its name: others may have come before it.
            let row = items.and_then(|items| items.place(&item));
            match row {
                Some(row) if this.is_chosen(tab, level, row) == chosen => {
                    if chosen {
                        this.choose_none(tab, level, window, cx);
                    } else {
                        this.choose_line(tab, (level, row), false, window, cx);
                    }
                }
                Some(_) => {}
                None => {
                    let gone = tr!("It is not among what is loaded any more.");
                    this.front.firestore.tell(gone);
                    this.settle(window, cx);
                }
            }
        });
        Some(deed.into())
    }

    /// What the menu of the line at `row` of the list `items` offers. The key that copies takes the
    /// name of the line or its value (UX-105), so it stands beside the entry that does.
    pub(super) fn list_offers(
        &self,
        tab: TabId,
        way: Way,
        row: usize,
        items: &Rc<Items>,
        meant: Option<Meant>,
    ) -> Vec<Offer> {
        let offers = self.offers_in_list(tab, way, row, items, meant);
        with_keys(offers, &[Does::Copy], self.is_web())
    }

    fn offers_in_list(
        &self,
        tab: TabId,
        way: Way,
        row: usize,
        items: &Rc<Items>,
        meant: Option<Meant>,
    ) -> Vec<Offer> {
        if let Some(spot) = items.collection(row) {
            let path = short_name(spot.path().unwrap_or_default());
            return about(&path, self.spot_offers(&spot));
        }
        let Some(spot) = self.document_at(tab, way, row) else {
            return Vec::new();
        };
        if !items.is_document(row) {
            let held = Held::Items(Rc::clone(items));
            return self.value_offers(tab, (way, row), &held, Some(&spot));
        }
        let name = self.name_away(tab, &spot);
        let mut offers = self.opening_offers(tab, &spot, true);
        offers.push(Offer::Line);
        let missing = items.document(row).is_some_and(|(_, there)| !there);
        if missing {
            offers.push(self.create_offer(tab, &spot).into());
        } else if way.is_of_the_tab() {
            // The query is of the documents in the first panel.
            offers.extend(self.start_offer(tab, way, row, meant.as_ref()));
        }
        offers.extend(meant.map_or_else(Vec::new, |it| self.change_offers(tab, it)));
        let collection = tr!("Add a collection to {document}…", document = name.as_str());
        offers.push(self.collection_offer(&spot).away(collection).into());
        offers.push(Offer::Line);
        offers.extend(Self::name_copies(&spot));
        let pointed = self.pointed(tab, way, row).filter(|_| !missing);
        if let Some(pointed) = pointed {
            let [typed, plain] = self.copy_document_offers(&pointed, &name);
            // The key copies the line, which is the document.
            offers.extend([typed.shortcut(Some(self.copy_json_keys())), plain]);
        }
        offers
    }

    /// What is done with the text of the panel at `level`: which JSON it is, its folds, and what
    /// leads from it to editing the document that the line at `row` is of (UX-111).
    pub(super) fn text_offers(&self, tab: TabId, level: usize, row: usize) -> Vec<Offer> {
        let way = Way::Panel(level);
        let Some(collection) = self.front.firestore.collection(tab) else {
            return Vec::new();
        };
        let Some(text) = collection.panel_text(level) else {
            return Vec::new();
        };
        let of = self.panel_of(tab, way);
        let does = |label: String, icon: Icon, change: fn(&mut JsonViewState)| {
            let of = of.clone();
            Deed::does(label, Some(icon), move |this, window, cx| {
                // It may be another text by now.
                let same = this.panel_of(tab, way) == of;
                if let Some(json) = this.json_mut(tab, way).filter(|_| same) {
                    change(json);
                }
                this.folded(tab, window, cx);
            })
        };
        let form = match text.view.form {
            JsonForm::Typed => does(tr!("Show as plain JSON"), Icon::Braces, |json| {
                json.form = JsonForm::Plain;
            }),
            JsonForm::Plain => does(tr!("Show as Typed JSON"), Icon::Braces, |json| {
                json.form = JsonForm::Typed;
            }),
        };
        let large = text.view.is_large();
        let large = large.then(|| tr!("The text is too large to fold."));
        let fold = does(tr!("Fold all"), Icon::ChevronRight, JsonViewState::fold_all);
        let unfold = does(
            tr!("Unfold all"),
            Icon::ChevronDown,
            JsonViewState::unfold_all,
        );
        let mut offers: Vec<Offer> = vec![
            form.into(),
            fold.unless(large.clone()).into(),
            unfold.unless(large).into(),
        ];
        if let Some(spot) = self.document_at(tab, way, row) {
            let writing = &self.front.firestore.writing;
            let busy = writing.is_opening(&spot) || writing.is_changing(&spot);
            let locked = self.why_not_written(&spot);
            let name = self.name_away(tab, &spot);
            let edit = Deed::does(
                tr!("Edit as Typed JSON"),
                Some(Icon::Pencil),
                move |this, window, cx| this.edit_as_json(tab, spot.clone(), window, cx),
            );
            let edit = edit.away(tr!("Edit {document} as Typed JSON", document = name));
            let busy = busy.then(|| tr!("A change of it is under way."));
            offers.extend([Offer::Line, edit.unless(locked).unless(busy).into()]);
        }
        offers
    }

    /// The user made the names of the fields in the panel `way` this wide, in points: they have no
    /// layout that is kept.
    pub(super) fn set_panel_names(
        &mut self,
        tab: TabId,
        way: Way,
        width: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Way::Panel(level), Some(pane)) = (way, self.pane_mut(tab))
            && let Some(there) = pane.panels.levels.get_mut(level)
        {
            there.names = width;
        }
        self.folded(tab, window, cx);
    }

    fn set_panel_width(
        &mut self,
        tab: TabId,
        level: usize,
        width: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.set_panel_width(level, width);
            cx.notify();
        }
    }

    // ----- how it is drawn ----------------------------------------------------------------------

    /// The panels beside each other, or the one in use where there is no room for two.
    pub(super) fn panels_view(
        &self,
        tab: TabId,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pane = self.pane(tab)?;
        let panels = &pane.panels;
        if self.class_in(tab) == LayoutClass::Compact {
            let level = panels.focused;
            let panel = self.panel(tab, pane, (level, true), theme, window, cx)?;
            return Some(panel.size_full().into_any_element());
        }
        let path = self.front.firestore.collection(tab)?.panel_path();
        let all = panels.levels.len();
        let scale = theme.scale;
        // The bar is drawn over what it scrolls, and must not cover the feet.
        let view = f32::from(panels.scroll.bounds().size.width);
        let is_wider = whole(path, all) * scale > view;
        let bar = theme.widths.scroll_bar[0];
        let drawn: Vec<_> = (0..all)
            .filter_map(|level| {
                let panel = self.panel(tab, pane, (level, false), theme, window, cx)?;
                let width = px(path.width(level) * scale);
                Some(panel.flex_none().w(width).h_full())
            })
            .collect();
        // Over the panels, half of each on either side.
        let edges: Vec<_> = (0..all)
            .filter_map(|level| {
                let left = whole(path, level.saturating_add(1)) * scale;
                let edge = self.panel_edge(tab, pane, level, theme, cx)?;
                Some(edge.left(px(left - theme.shell.splitter * HALF)))
            })
            .collect();
        let row = div()
            .relative()
            .h_full()
            .w(px(whole(path, all) * scale))
            .flex()
            .when(is_wider, |el| el.pb(px(bar)))
            .children(drawn)
            .children(edges);
        let names = [tr!("Panels, down").into(), tr!("Panels").into()];
        let area = ScrollArea::new("panels", names, row).handle(panels.scroll.clone());
        Some(area.into_any_element())
    }

    fn panel(
        &self,
        tab: TabId,
        pane: &Pane,
        (level, alone): (usize, bool),
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let c = theme.colors;
        let there = pane.panels.levels.get(level)?;
        let panel = &there.items.panel;
        let in_use = level == pane.panels.focused;
        let name = short_name(&there.items.name);
        let all = pane.panels.levels.len();
        let called = tr!(
            "Panel {number} of {all}: {name}",
            number = number(level.saturating_add(1)),
            all = number(all),
            name = name.as_str()
        );
        let surface = pane.surface(Way::Panel(level));
        let lines = match surface {
            Some(Surface::Grid(table)) if drawn_as(panel).is_some() => {
                Some(table.clone().into_any_element())
            }
            _ => None,
        };
        let filter = is_filtered(panel).then(|| {
            div()
                .flex_none()
                .w_full()
                .p(theme.space.xs)
                .child(there.filter.clone())
        });
        let body = lines.unwrap_or_else(|| {
            let busy = is_busy(panel);
            let said = nothing(panel);
            let said = (!busy).then(|| say(&said, Type::Small, c.text_secondary, theme));
            div()
                .size_full()
                .p(theme.space.m)
                .children(said)
                .into_any_element()
        });
        let drawn = div()
            .id(identity("panel", level, &panel.of))
            .semantics(Role::Group, called, States::default())
            .track_focus(&there.area)
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(c.canvas)
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Edge>, _, cx| {
                    this.drag_panel(event, tab, level, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.panel_key(tab, level, event, window, cx);
            }))
            .children(self.panel_head(tab, pane, level, (in_use, alone), theme, cx))
            .children(filter)
            .children(self.text_line(tab, level, theme))
            .child(div().flex_1().min_h_0().w_full().child(body))
            .children(self.panel_foot(tab, level, (panel, &there.load), &name, theme, cx))
            // Without lines the panel itself has the focus.
            .when(is_ringed(&there.area, Look::Live, window), |el| {
                el.child(inner_ring(theme, theme.radius_row))
            });
        Some(drawn)
    }

    /// The name of a panel, under a line in the accent color where it is the one in use.
    fn panel_head(
        &self,
        tab: TabId,
        pane: &Pane,
        level: usize,
        (in_use, alone): (bool, bool),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let c = theme.colors;
        let there = pane.panels.levels.get(level)?;
        let before = level.checked_sub(1).filter(|_| alone);
        let before = before.and_then(|at| Some((at, pane.panels.levels.get(at)?)));
        let back = before.map(|(before, it)| {
            let name = tr!("Back to {name}", name = short_name(&it.items.name));
            Button::icon_only("panel-back", Icon::ChevronLeft, name)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.go_to_panel(tab, before, window, cx);
                }))
        });
        let name = short_name(&there.items.name);
        let (step, ink) = if in_use {
            (Type::Button, c.text)
        } else {
            (Type::Small, c.text_secondary)
        };
        let line = if in_use { c.accent } else { c.surface };
        let panel = &there.items.panel;
        let switch = (!matches!(panel.of, PanelOf::Absent)).then(|| {
            let view = shown_as(panel);
            let title = tr!("View the panel {name} as", name = name.as_str());
            let title = SharedString::from(title);
            let called = tr!(
                "View the panel {name} as, now {view}",
                name = name.as_str(),
                view = view.name()
            );
            let id = identity("panel-view", level, &panel.of);
            let button = Button::icon_only(id, icon_of_view(view), called)
                .height(Height::Compact)
                .on_menu(self.opens_menu(title, move |this| this.view_offers(tab, level), cx));
            let across = self.across_in_panel(tab, Way::Panel(level), cx);
            let both = div().flex_none().ml_auto().flex().gap(theme.space.xs);
            both.children(across).child(button)
        });
        let head = div()
            .flex_none()
            .w_full()
            .min_h(theme.control)
            .flex()
            .items_center()
            .gap(theme.space.s)
            .px(theme.space.s)
            .bg(c.surface)
            .border_t(theme.mark)
            .border_color(line)
            .children(back)
            .child(icon(&there.items.panel.of).draw(theme.icon_s, c.text_muted))
            .child(words(&name, step, ink, theme).truncate())
            .children(switch);
        Some(head)
    }

    /// The line over the text of a panel: that it is for reading only (UX-111), and which JSON it
    /// is.
    fn text_line(&self, tab: TabId, level: usize, theme: &Theme) -> Option<Div> {
        self.lines_in(tab, Way::Panel(level))?;
        let collection = self.front.firestore.collection(tab)?;
        let said = read_only_words(&collection.panel_text(level)?.view);
        // A text has no line that is all of what the next panel shows.
        let leads = self.items_at(tab, level).and_then(|items| items.leading());
        let leads = leads.map(|(_, item)| {
            tr!(
                "In the next panel: {name}",
                name = short_name(&name_of(&item))
            )
        });
        let ink = theme.colors.text_secondary;
        let said = [Some(said), leads].into_iter().flatten();
        let said = said.map(|said| say(&said, Type::Caption, ink, theme));
        let line = div().flex_none().w_full().px(theme.space.s);
        Some(line.pb(theme.space.xs).children(said))
    }

    /// How many rows are selected in the panel at `level`, where it is a table.
    fn selected_in(&self, tab: TabId, level: usize) -> usize {
        let place = self.table_place(tab, Way::Panel(level));
        let collection = self.front.firestore.collection(tab);
        let table = place.and_then(|place| collection?.table_of(&place));
        table.map_or(0, |table| table.selected().len())
    }

    /// How much of a panel is loaded, and what asks for more of it.
    fn panel_foot(
        &self,
        tab: TabId,
        level: usize,
        (panel, focus): (&Panel, &FocusHandle),
        name: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let c = theme.colors;
        let foot = div()
            .flex_none()
            .w_full()
            .min_h(theme.control)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.s)
            .px(theme.space.s)
            .py(theme.space.xs)
            .bg(c.surface)
            .border_t(theme.hairline)
            .border_color(c.border);
        if matches!(panel.of, PanelOf::Absent) {
            return Some(foot);
        }
        let count = (panel.read && panel.loaded > 0).then(|| counted(panel));
        let selected = self.selected_in(tab, level);
        let way = Way::Panel(level);
        let is_table = self.table_place(tab, way).is_some();
        let table = self.table_of(tab, way).filter(|_| is_table);
        let selected = (selected > 1)
            .then(|| tr!(one: "{count} selected", other: "{count} selected", count = selected));
        let selected = selected.or_else(|| self.gathered_words(tab, way, cx));
        let block = table.and_then(|table| table.read(cx).block());
        let block = block.map(cells_words);
        let unread = (panel.unread > 0).then(|| unread_words(panel.unread));
        let has_groups = matches!(panel.of, PanelOf::Document { .. });
        let waits = panel.waits.then(|| tr!("Waits for your answer"));
        let said = match &panel.ending {
            Some(Tail::Loading) => waits.clone(),
            Some(Tail::Failed(why)) => Some(tr!("{why}.", why = capital(why))),
            None if !panel.read && has_groups => Some(tr!("Its collections are not loaded.")),
            Some(Tail::More) | None => None,
        };
        let busy = is_busy(panel);
        let has_more = matches!(panel.ending, Some(Tail::More));
        let is_plain = count.is_some() && (has_more || panel.ending.is_none());
        let notes = [&selected, &block, &unread, &said];
        let is_said_by_the_tab = self.panel_alone(tab) == Some(0);
        if is_said_by_the_tab && is_plain && notes.iter().all(|it| it.is_none()) {
            return None;
        }
        let load = load_words(panel).map(|label| {
            let about = tr!("{action}: {name}", action = label.as_str(), name = name);
            let button = Button::new(("panel-load", level), about)
                .shown(label)
                .height(Height::Compact)
                .focus(focus.clone());
            match waits {
                Some(waits) => button.disabled(waits),
                None if busy => button.usable(Use::Busy),
                None => button.on_click(self.on(read(Reading::Panel(tab, level)), cx)),
            }
        });
        let foot = foot
            .children(count.map(|said| {
                told(
                    ("panel-count", level),
                    &said,
                    &said,
                    (Type::Caption, c.text),
                    theme,
                )
            }))
            .children(busy.then(|| loading(("panel-loading", level), &tr!("Loading…"), theme)))
            .children(
                selected
                    .into_iter()
                    .chain(block)
                    .chain(unread)
                    .chain(said)
                    .map(|said| say(&said, Type::Caption, c.text_secondary, theme)),
            )
            .children(load.map(|load| div().ml_auto().child(load)));
        Some(foot)
    }

    /// The edge after a panel, which is dragged or moved with the keys; pressed twice, the panel is
    /// as wide as it usually is.
    fn panel_edge(
        &self,
        tab: TabId,
        pane: &Pane,
        level: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let collection = self.front.firestore.collection(tab)?;
        let now = collection.panel_path().width(level);
        let there = pane.panels.levels.get(level)?;
        let focus = there.edge.clone();
        let name = short_name(&there.items.name);
        let range = [SIDE_MIN, PANEL_MAX];
        let label = tr!("Width of the panel {name}", name = name);
        let id = identity("panel-width", level, &there.items.panel.of);
        let drawn = edge(id, label, (now, range), focus, theme);
        Some(
            drawn
                .on_drag(Edge(tab, level), |edge, _, _, cx| {
                    let edge = Edge(edge.0, edge.1);
                    cx.new(|_| edge)
                })
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                        if event.click_count == 2 {
                            this.set_panel_width(tab, level, None, cx);
                        }
                    }),
                )
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if let Some(width) = width_with(event, now, range, true) {
                        cx.stop_propagation();
                        this.set_panel_width(tab, level, Some(width), cx);
                    }
                })),
        )
    }

    /// Follows the pointer with the edge of the panel at `level`.
    fn drag_panel(
        &mut self,
        event: &DragMoveEvent<Edge>,
        tab: TabId,
        level: usize,
        cx: &mut Context<Self>,
    ) {
        let dragged = event.drag(cx);
        if (dragged.0, dragged.1) == (tab, level) {
            let width = f32::from(event.event.position.x) - f32::from(event.bounds.left());
            let width = width / Theme::of(cx).scale;
            self.set_panel_width(tab, level, Some(width), cx);
        }
    }
}
