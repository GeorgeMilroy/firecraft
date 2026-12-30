//! **Find** (UX-108): one bar for the table, the tree, the JSON, the details and the panel in use
//! of the tab in front, over all of it that is loaded. The search is
//! `firecraft_ui_core::data_views::search`'s, which goes on a slice at a time between frames;
//! here is what it searches, the bar, and the way to the current match. It asks nothing of the
//! server and selects nothing.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::collection::{Laid, PanelView};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::search::{Found, Ground, Hit, Search, mark_of};
use firecraft_ui_core::data_views::tree_nodes::{NodePath, Step};
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::tokens::data::{FIND_PAUSE, FIND_TEXT};
use gpui::accesskit::Live;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Role, SharedString,
    Subscription, Task, Window, div, px,
};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::super::parts::say;
use super::panel_rows::Items;
use super::panels::{PlaceOf, view_of};
use super::panes::{Held, Seen, Surface, Way, wide};
use super::several;
use super::show::{Documents, Lines, NAME, Nodes, VALUE};
use super::tab::strip;
use crate::components::button::{Button, Height, Kind};
use crate::components::cards::Cards;
use crate::components::details::Details;
use crate::components::field::{Breaks, Event, TextField};
use crate::components::popup::Opener;
use crate::components::table::{Finds, Place, Rows as _, Table};
use crate::icons::Icon;
use crate::keys::{self, is_typing};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, cleaned, cleaned_lines};
use crate::theme::Theme;

/// What is searched.
#[derive(Clone)]
enum Searched {
    /// The cells of the rows, in these columns.
    Cells(Rc<Documents>, Rc<Vec<String>>),
    /// Those of a result of several targets.
    Several(Rc<several::Documents>, Rc<Vec<String>>),
    Nodes(Rc<Nodes>),
    Lines(Rc<Lines>),
    /// The lines of a list in a panel.
    Items(Rc<Items>),
    /// The names and the values of the fields in the details.
    Fields(Rc<Vec<[SharedString; 2]>>),
}

impl Ground for Searched {
    fn count(&self) -> usize {
        match self {
            Self::Cells(documents, _) => documents.count(),
            Self::Several(documents, _) => documents.count(),
            Self::Nodes(nodes) => nodes.documents().len(),
            Self::Lines(lines) => lines.lines(),
            Self::Items(items) => items.count(),
            Self::Fields(fields) => fields.len(),
        }
    }

    fn identity(&self, unit: usize) -> u64 {
        match self {
            Self::Cells(documents, _) => mark_of(&documents.row(unit).map(|(_, row)| &row.id)),
            Self::Several(documents, _) => mark_of(&documents.identity(unit)),
            Self::Nodes(nodes) => mark_of(&nodes.documents().get(unit).map(|row| &row.id)),
            Self::Lines(lines) => lines.mark(unit),
            Self::Items(items) => items.mark(unit),
            Self::Fields(fields) => mark_of(&fields.get(unit).map(|[name, _]| name.as_ref())),
        }
    }

    fn visit(&self, unit: usize, visit: &mut dyn FnMut(u64, &str)) {
        match self {
            Self::Cells(documents, columns) => {
                for column in columns.iter() {
                    if let Some(text) = documents.text(unit, column) {
                        visit(mark_of(column.as_str()), &text);
                    }
                }
            }
            Self::Several(documents, columns) => {
                for column in columns.iter() {
                    if let Some(text) = documents.text(unit, column) {
                        visit(mark_of(column.as_str()), &text);
                    }
                }
            }
            Self::Nodes(nodes) => nodes.each_of(unit, &mut |steps, name, value| {
                visit(node_mark(steps, NAME), name);
                if let Some(value) = value {
                    visit(node_mark(steps, VALUE), value);
                }
            }),
            Self::Lines(lines) => {
                // A match in it is known again by this, which is worked out a slice at a time.
                lines.mark(unit);
                visit(0, &lines.drawn(unit));
            }
            Self::Items(items) => visit(mark_of(NAME), &items.searched(unit)),
            Self::Fields(fields) => {
                if let Some([name, value]) = fields.get(unit) {
                    visit(0, &cleaned(name));
                    visit(1, &cleaned_lines(value));
                }
            }
        }
    }

    fn counts_occurrences(&self) -> bool {
        matches!(self, Self::Lines(_))
    }
}

impl Searched {
    /// How many units from the first on are as they were in `before`, which was searched in the
    /// same view and written in the same way.
    fn same_as(&self, before: &Self) -> usize {
        match (self, before) {
            (Self::Cells(now, names), Self::Cells(before, then)) => {
                now.same_as(names, before, then)
            }
            (Self::Nodes(now), Self::Nodes(before)) => now.same_as(before),
            (Self::Lines(now), Self::Lines(before)) => now.same_as(before),
            (Self::Items(now), Self::Items(before)) => now.same_as(before),
            _ => 0,
        }
    }
}

/// What tells a cell of the tree from the others of its document.
fn node_mark(steps: &[Step], column: &str) -> u64 {
    mark_of(&(steps, column))
}

/// The rows of the view that shows what is searched.
enum Drawn {
    Pane(Held),
    /// Of a result of several targets.
    Several,
    /// The details have none.
    No,
}

/// What Find found, for the view that shows what is searched.
struct Findings {
    search: Rc<RefCell<Search>>,
    /// The rows as they are drawn, folds and all.
    held: Drawn,
    /// The columns whose cells are searched.
    columns: Rc<Vec<String>>,
}

impl Finds for Findings {
    fn cell(&self, row: usize, column: &str) -> Found {
        let search = self.search.borrow();
        match &self.held {
            Drawn::Pane(Held::Nodes(nodes)) => {
                let Some(path) = nodes.path(row) else {
                    return Found::No;
                };
                let Some((Step::Row(at), below)) = path.steps().split_first() else {
                    return Found::No;
                };
                search.found(*at, node_mark(below, column))
            }
            Drawn::Pane(Held::Lines(_)) | Drawn::No => Found::No,
            Drawn::Pane(Held::Documents(_) | Held::Items(_)) | Drawn::Several => {
                search.found(row, mark_of(column))
            }
        }
    }

    fn current(&self, row: usize) -> Option<SharedString> {
        let search = self.search.borrow();
        let hit = search.current().filter(|hit| hit.unit == row)?;
        let mut columns = self.columns.iter();
        let column = columns.find(|column| mark_of(column.as_str()) == hit.part)?;
        Some(column.clone().into())
    }

    fn ranges(&self, row: usize) -> Vec<(Range<usize>, Found)> {
        let Drawn::Pane(Held::Lines(lines)) = &self.held else {
            return Vec::new();
        };
        let Some(line) = lines.line(row) else {
            return Vec::new();
        };
        let search = self.search.borrow();
        let found = |is_current| {
            if is_current {
                Found::Current
            } else {
                Found::Match
            }
        };
        let hits = search.of_unit(line);
        hits.map(|(hit, is_current)| (hit.range.clone(), found(is_current)))
            .collect()
    }
}

/// The view that frames the matches.
#[derive(Clone, PartialEq)]
enum Shown {
    Table(Entity<Table>),
    Cards(Entity<Cards>),
    Details(Entity<Details>),
}

/// The state of what is searched.
#[derive(Clone, PartialEq)]
enum State {
    Pane(Seen),
    Several(several::Seen),
}

impl State {
    /// Whether what is there was written as in `before`: only which rows and which columns there
    /// are may differ.
    fn is_written_as(&self, before: &Self) -> bool {
        match (self, before) {
            (Self::Pane(now), Self::Pane(before)) => now.is_written_as(before),
            // What came of a target stands before that of the next, so it is searched anew.
            _ => false,
        }
    }
}

/// What is searched, and in which state.
#[derive(Clone, PartialEq)]
struct Of {
    /// The tab, what it shows, how, and whether it is its details.
    place: (TabId, Option<Spot>, Way, bool),
    /// Of a panel: what it is of, and how it shows that.
    panel: Option<(Option<PlaceOf>, PanelView)>,
    seen: State,
    /// Of the details.
    version: u64,
    columns: Rc<Vec<String>>,
}

/// The bar while it is open.
pub(in crate::app) struct Open {
    /// The bar as a whole.
    place: FocusHandle,
    field: Entity<TextField>,
    opener: Opener,
    /// That is a text field, which gets the focus back whatever is searched. The editor in a cell is
    /// none: the table knows whether it is in view.
    from_text: bool,
    search: Rc<RefCell<Search>>,
    match_case: bool,
    /// The details of the current document are searched, not the rows.
    in_details: bool,
    of: Option<Of>,
    searched: Option<Searched>,
    shown: Option<Shown>,
    /// What the current match is in.
    identity: Option<u64>,
    /// How many columns are hidden and not searched.
    hidden: usize,
    /// That some documents cannot be read, and are not searched (SEC-061).
    unread: Option<String>,
    running: Option<Task<()>>,
    _events: Subscription,
    _filtered: Option<Subscription>,
}

impl AppView {
    /// Whether the tab in front shows something that can be searched.
    fn can_find(&self) -> bool {
        self.found_in(false).is_some()
    }

    /// The tab in front, the way it shows its data, and the view that does.
    fn found_in(&self, in_details: bool) -> Option<(TabId, Way, Shown)> {
        if let Some(tab) = self.tab_in_front()
            && let Some((table, ..)) = self.searched_result(tab)
        {
            return Some((tab, Way::Table, Shown::Table(table.clone())));
        }
        let (tab, _) = self.front.firestore_tab()?;
        let way = self.current_way(tab)?;
        // The editor of a document is in the place of its data.
        if self.front.firestore.document(tab).is_some() && self.edit_in(tab).is_some() {
            return None;
        }
        let unread = self
            .front
            .firestore
            .collection(tab)
            .is_some_and(|collection| !collection.is_read());
        if unread {
            return None;
        }
        let pane = self.pane(tab)?;
        if in_details
            && matches!(way, Way::Table | Way::Panel(_))
            && self.edit_in(tab).is_none()
            && let Some(details) = pane.details()
        {
            return Some((tab, way, Shown::Details(details.clone())));
        }
        let shown = match pane.surface(way)? {
            Surface::Grid(table) => Shown::Table(table.clone()),
            Surface::Cards(cards) => Shown::Cards(cards.clone()),
        };
        Some((tab, way, shown))
    }

    pub(in crate::app) fn find_offer(&self) -> Option<Offer> {
        self.can_find().then(|| {
            Deed::does(
                tr!("Find in what is loaded"),
                Some(Icon::Search),
                |this, window, cx| this.open_finding(window, cx),
            )
            .shortcut(Some(keys::shown(shortcuts::FIND)))
            .into()
        })
    }

    /// Does what `event` asks of Find: to open the bar, or to go to another match.
    pub(in crate::app) fn finds_with(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_find() {
            return false;
        }
        if keys::is(shortcuts::FIND, event) {
            if !event.is_held {
                self.open_finding(window, cx);
            }
            return true;
        }
        let forward = keys::is(shortcuts::NEXT_MATCH, event);
        if self.finding.is_none() || !(forward || keys::is(shortcuts::PREVIOUS_MATCH, event)) {
            return false;
        }
        self.go_to_match(forward, window, cx);
        true
    }

    pub(super) const fn is_finding(&self) -> bool {
        self.finding.is_some()
    }

    /// Opens the bar for the view that has the focus: the details, or the documents.
    fn open_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from_text = is_typing(window) && !self.types_in_cell(window, cx);
        self.end_unchanged_cell(window, cx);
        let details = match self.found_in(true) {
            Some((_, _, Shown::Details(details))) => Some(details),
            _ => None,
        };
        let has_focus = |focus: FocusHandle| focus.contains_focused(window, cx);
        let in_bar = self
            .finding
            .as_ref()
            .is_some_and(|open| has_focus(open.field.focus_handle(cx)));
        let in_details = details.is_some_and(|details| {
            let details = details.read(cx);
            details.shows_fields() && details.has_focus(window, cx)
        });
        if let Some(open) = &mut self.finding {
            if !in_bar {
                open.opener = Opener::remember(window, cx);
                open.in_details = in_details;
                open.from_text = from_text;
            }
            let field = open.field.clone();
            field.update(cx, |field, cx| {
                field.focus(window, cx);
                field.select_all(cx);
            });
            self.sync_finding(window, cx);
            cx.notify();
            return;
        }
        let opener = Opener::remember(window, cx);
        let field = cx.new(|cx| {
            TextField::new(tr!("Find"), Breaks::AtEnd, window, cx)
                .label_hidden()
                .placeholder(tr!("Find"))
                .limit(FIND_TEXT)
                .search()
                .repeats()
        });
        let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            Event::Changed => this.seek(window, cx),
            Event::Submitted => this.go_to_match(true, window, cx),
            _ => {}
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        self.finding = Some(Open {
            place: cx.focus_handle(),
            field,
            opener,
            from_text,
            search: Rc::default(),
            match_case: false,
            in_details,
            of: None,
            searched: None,
            shown: None,
            identity: None,
            hidden: 0,
            unread: None,
            running: None,
            _events: events,
            _filtered: None,
        });
        self.sync_finding(window, cx);
        cx.notify();
    }

    /// Closes the bar. Whether it was drawn.
    pub(in crate::app) fn close_finding(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_find() {
            return false;
        }
        let Some(mut open) = self.finding.take() else {
            return false;
        };
        let shown = open.shown.take();
        if let Some(shown) = &shown {
            set_found(shown, None, cx);
        }
        // A press on one of its buttons leaves the focus on no control.
        let on_nothing = window.focused(cx).is_none() || self.handles.workspace.is_focused(window);
        if on_nothing || open.place.contains_focused(window, cx) {
            let tab = self.front.firestore_tab().map(|(tab, _)| tab);
            let is_there = open.opener.is_drawn(window);
            // The view that was searched, when what had the focus before is not there.
            let searched =
                shown.or_else(|| self.found_in(open.in_details).map(|(.., shown)| shown));
            match searched {
                _ if open.from_text && is_there => open.opener.give_back(window, cx),
                // What is being typed goes on where it can be seen.
                Some(Shown::Table(_)) if tab.is_some_and(|it| self.focus_cell(it, window, cx)) => {}
                // Where a panel draws no lines, it has the focus itself as soon as that is lost.
                Some(Shown::Table(table)) => window.focus(&table.focus_handle(cx), cx),
                Some(Shown::Cards(cards)) => window.focus(&cards.focus_handle(cx), cx),
                Some(Shown::Details(details)) if !is_there => {
                    window.focus(&details.focus_handle(cx), cx);
                }
                Some(Shown::Details(_)) | None => open.opener.give_back(window, cx),
            }
        }
        cx.notify();
        true
    }

    /// Searches for what the field holds now.
    fn seek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.finding else {
            return;
        };
        let query = open.field.read(cx).value().to_owned();
        if !open.search.borrow_mut().seek(&query, open.match_case) {
            return;
        }
        open.identity = None;
        self.run_finding(window, cx);
    }

    fn go_to_match(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The table goes to the match, and not with who types in a cell.
        let types = self.types_in_cell(window, cx);
        if let Some(open) = &self.finding {
            if types {
                open.field.update(cx, |field, cx| field.focus(window, cx));
            }
            open.search.borrow_mut().go(forward);
            self.after_finding(window, cx);
        }
    }

    /// Brings what is searched in line with what the tab in front shows now.
    pub(in crate::app) fn sync_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.finding else {
            return;
        };
        let found = self.found_in(open.in_details);
        let in_result = found
            .as_ref()
            .and_then(|(tab, ..)| self.searched_result(*tab));
        let several = in_result
            .as_ref()
            .map(|(_, documents, ..)| (*documents).clone());
        let of_result = in_result
            .zip(found.as_ref())
            .map(|(result, (tab, way, _))| {
                let (_, _, seen, columns) = result;
                Of {
                    place: (*tab, None, *way, false),
                    panel: None,
                    seen: State::Several(seen),
                    version: 0,
                    columns: Rc::new(columns),
                }
            });
        let of_pane = found.as_ref().and_then(|(tab, way, shown)| {
            let (_, spot) = self.front.firestore_tab()?;
            let details = match shown {
                Shown::Details(details) => Some(details.read(cx).version()),
                _ => None,
            };
            Some(Of {
                place: (*tab, Some(spot), *way, details.is_some()),
                panel: matches!(way, Way::Panel(_)).then(|| {
                    let held = self.pane(*tab).and_then(|pane| pane.held(*way));
                    let view = held.map(view_of).unwrap_or_default();
                    (self.panel_of(*tab, *way), view)
                }),
                seen: State::Pane(self.pane(*tab)?.seen(*way)?.of_text()),
                version: details.unwrap_or_default(),
                columns: Rc::new(self.searched_columns(*tab, *way)),
            })
        });
        let of = of_result.or(of_pane);
        let shown = found.as_ref().map(|(_, _, shown)| shown.clone());
        let held = found
            .as_ref()
            .and_then(|(tab, way, _)| self.pane(*tab)?.held(*way).cloned());
        let hidden = found.as_ref().map_or(0, |(tab, way, shown)| {
            let laid = self.laid_of(*tab, *way);
            laid.filter(|_| !matches!(shown, Shown::Details(_)))
                .map_or(0, Laid::hidden_columns)
        });
        let unread = found.as_ref().and_then(|(tab, _, _)| {
            let state = &self.front.firestore;
            match state.several(*tab) {
                Some(several) => several.unread_beside(),
                None => state.collection(*tab)?.unread_beside_found(),
            }
        });
        let Some(open) = &mut self.finding else {
            return;
        };
        open.hidden = hidden;
        open.unread = unread;
        let changed = open.of != of;
        if changed {
            let cells = several.clone().zip(of.as_ref());
            let cells = cells.map(|(it, of)| Searched::Several(it, of.columns.clone()));
            let searched = match (&shown, &held, &of) {
                _ if cells.is_some() => cells,
                (Some(Shown::Details(details)), _, _) => {
                    Some(Searched::Fields(Rc::new(details.read(cx).texts())))
                }
                (_, Some(Held::Documents(documents)), Some(of)) => {
                    Some(Searched::Cells(documents.clone(), of.columns.clone()))
                }
                (_, Some(Held::Nodes(nodes)), _) => Some(Searched::Nodes(nodes.clone())),
                (_, Some(Held::Lines(lines)), _) => Some(Searched::Lines(lines.clone())),
                (_, Some(Held::Items(items)), _) => Some(Searched::Items(items.clone())),
                _ => None,
            };
            match (&open.of, &of) {
                (Some(before), Some(now))
                    if before.place == now.place && before.panel == now.panel =>
                {
                    let same = match (&searched, &open.searched) {
                        (Some(searched), Some(old)) if now.seen.is_written_as(&before.seen) => {
                            searched.same_as(old)
                        }
                        _ => 0,
                    };
                    let identity = open.identity.take();
                    open.search.borrow_mut().again_from(same, identity);
                }
                _ => {
                    open.search.borrow_mut().elsewhere();
                    open.identity = None;
                }
            }
            open.searched = searched;
        }
        if open.shown != shown {
            if let Some(before) = &open.shown {
                set_found(before, None, cx);
            }
            open._filtered = match &shown {
                // Its own filter changes what it shows.
                Some(Shown::Details(details)) => {
                    Some(cx.observe_in(details, window, |this, details, window, cx| {
                        let version = details.read(cx).version();
                        let of = this.finding.as_ref().and_then(|open| open.of.as_ref());
                        if of.is_some_and(|of| of.version != version) {
                            this.sync_finding(window, cx);
                        }
                    }))
                }
                _ => None,
            };
            open.shown.clone_from(&shown);
        }
        // Folding makes other rows of the same text.
        if let (Some(shown), Some(of)) = (&shown, &of) {
            let findings = Findings {
                search: open.search.clone(),
                held: match held {
                    _ if several.is_some() => Drawn::Several,
                    Some(held) => Drawn::Pane(held),
                    None => Drawn::No,
                },
                columns: of.columns.clone(),
            };
            set_found(shown, Some(findings), cx);
        }
        open.of = of;
        if changed {
            self.run_finding(window, cx);
        }
    }

    /// The columns whose cells are searched: all that the user did not hide, those too for which
    /// a card has no room.
    fn searched_columns(&self, tab: TabId, way: Way) -> Vec<String> {
        if let Some(laid) = self.laid_of(tab, way) {
            let shown = laid.shown_columns().iter();
            return shown.map(|column| column.name()).collect();
        }
        // A list has the one column of its lines.
        let held = self.pane(tab).and_then(|pane| pane.held(way));
        let is_list = matches!(held, Some(Held::Items(_)));
        Vec::from_iter(is_list.then(|| NAME.to_owned()))
    }

    /// The columns of the table that `way` is; none for another view.
    fn laid_of(&self, tab: TabId, way: Way) -> Option<Laid<'_>> {
        if matches!(way, Way::Table | Way::Cards) {
            // Also of a result, which is no collection.
            return self.front.firestore.laid(tab);
        }
        let place = self.table_place(tab, way)?;
        let table = self.front.firestore.collection(tab)?.table_of(&place)?;
        Some(table.laid())
    }

    /// Searches the first slice at once, and the others between frames. A search that was going on
    /// ends.
    fn run_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.finding else {
            return;
        };
        open.running = None;
        if !self.step_finding(window, cx) {
            return;
        }
        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(FIND_PAUSE).await;
                let more = this.update_in(cx, |this, window, cx| this.step_finding(window, cx));
                if !more.unwrap_or(false) {
                    break;
                }
            }
        });
        if let Some(open) = &mut self.finding {
            open.running = Some(task);
        }
    }

    /// Searches one slice. Whether there is more.
    fn step_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = &self.finding else {
            return false;
        };
        let Some(searched) = &open.searched else {
            return false;
        };
        let more = {
            let mut search = open.search.borrow_mut();
            search.step(searched);
            search.is_running()
        };
        self.after_finding(window, cx);
        more
    }

    /// Draws the matches, and brings the current one into view when the user is to see it.
    fn after_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.finding else {
            return;
        };
        let (unit, hit) = {
            let mut search = open.search.borrow_mut();
            let unit = search.current().map(|hit| hit.unit);
            (unit, search.to_reveal())
        };
        let searched = open.searched.as_ref();
        open.identity = searched
            .zip(unit)
            .map(|(searched, unit)| searched.identity(unit));
        match &open.shown {
            Some(Shown::Table(table)) => table.update(cx, |_, cx| cx.notify()),
            Some(Shown::Cards(cards)) => cards.update(cx, |_, cx| cx.notify()),
            Some(Shown::Details(details)) => details.update(cx, |_, cx| cx.notify()),
            None => {}
        }
        cx.notify();
        if let Some(hit) = hit {
            self.reveal_match(&hit, window, cx);
        }
    }

    /// Goes to a match, and opens what hides it. Nothing is selected by it.
    fn reveal_match(&mut self, hit: &Hit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.finding else {
            return;
        };
        let (Some(of), Some(shown), Some(searched)) =
            (&open.of, open.shown.clone(), open.searched.clone())
        else {
            return;
        };
        let (tab, _, way, _) = of.place;
        if let Way::Panel(level) = way {
            self.reveal_panel(tab, level, cx);
        }
        match (&shown, &searched) {
            (Shown::Table(table), Searched::Cells(_, columns) | Searched::Several(_, columns)) => {
                let column = columns
                    .iter()
                    .position(|it| mark_of(it.as_str()) == hit.part);
                let place = Place {
                    row: Some(hit.unit),
                    column: column.unwrap_or_default(),
                };
                table.update(cx, |table, cx| table.go_to(place, cx));
            }
            (Shown::Table(table), Searched::Items(_)) => {
                if let Way::Panel(level) = way {
                    self.found_in_list(tab, level);
                }
                let place = Place {
                    row: Some(hit.unit),
                    column: 0,
                };
                table.update(cx, |table, cx| table.go_to(place, cx));
            }
            (Shown::Cards(cards), _) => cards.update(cx, |cards, cx| cards.go_to(hit.unit, cx)),
            (Shown::Details(details), _) => {
                details.update(cx, |details, cx| details.go_to(hit.unit, cx));
            }
            (Shown::Table(table), Searched::Nodes(nodes)) => {
                let mut found = None;
                nodes.each_of(hit.unit, &mut |steps, _, _| {
                    for column in [NAME, VALUE] {
                        if node_mark(steps, column) == hit.part {
                            found = Some((steps.to_vec(), column));
                        }
                    }
                });
                let Some((steps, column)) = found else {
                    return;
                };
                let mut path = NodePath::row(hit.unit);
                let mut around = Vec::new();
                for step in steps {
                    // What a panel is of is not closed, and other panels show it too.
                    if nodes.is_seen(path.steps()) {
                        around.push(path.clone());
                    }
                    path = path.with(step);
                }
                self.open_nodes(tab, way, around, window, cx);
                let nodes = self.nodes_in(tab, way);
                let place = nodes.and_then(|nodes| nodes.place(&path));
                table.update(cx, |table, cx| {
                    let column = table.columns().iter().position(|it| it.is(column));
                    let place = Place {
                        row: place,
                        column: column.unwrap_or_default(),
                    };
                    if place.row.is_some() {
                        table.go_to(place, cx);
                    }
                });
            }
            (Shown::Table(table), Searched::Lines(lines)) => {
                let before = lines
                    .drawn(hit.unit)
                    .get(..hit.range.start)
                    .map_or(0, |text| text.chars().count());
                let Some(json) = self.json_mut(tab, way) else {
                    return;
                };
                let folded = json.folded.len();
                json.go_to_line(hit.unit);
                let row = match &**lines {
                    Lines::Whole(_) => json.visible.binary_search(&hit.unit).ok(),
                    // It has no folds.
                    Lines::Listed(_) => Some(hit.unit),
                };
                if json.folded.len() != folded {
                    self.folded(tab, window, cx);
                }
                let theme = Theme::of(cx);
                let from = wide(before, &theme);
                // With a little of what is around it.
                let to = from + wide(hit.range.len().saturating_add(AROUND), &theme);
                table.update(cx, |table, cx| {
                    table.go_to(Place { row, column: 0 }, cx);
                    table.go_along((from - wide(AROUND, &theme)).max(0.0), to, cx);
                });
            }
            (Shown::Table(_), Searched::Fields(_)) => {}
        }
    }

    /// Opens the nodes at `paths`.
    fn open_nodes(
        &mut self,
        tab: TabId,
        way: Way,
        paths: Vec<NodePath>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = self.place_in_panel(tab, way);
        let state = &mut self.front.firestore;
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
        let before = open.len();
        open.extend(paths);
        if open.len() != before {
            self.folded(tab, window, cx);
        }
    }

    /// The bar over the data.
    /// The bar, in the tab that it searches: the one in front, and no other in view.
    pub(super) fn find_bar(
        &self,
        tab: TabId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.tab_in_front() != Some(tab) {
            return None;
        }
        let open = self.finding.as_ref().filter(|_| self.can_find())?;
        let c = theme.colors;
        let search = open.search.borrow();
        let none = search.count() == 0;
        let step = |id: &'static str, icon: Icon, name: String, forward: bool| {
            let keys = if forward {
                shortcuts::NEXT_MATCH
            } else {
                shortcuts::PREVIOUS_MATCH
            };
            let button = Button::icon_only(id, icon, name)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .shortcut(keys::shown(keys));
            if none {
                button.disabled(tr!("There is no match to go to."))
            } else {
                button.on_click(cx.listener(move |this, _, window, cx| {
                    this.go_to_match(forward, window, cx);
                }))
            }
        };
        let match_case = open.match_case;
        let case = Button::new("match-case", tr!("Match case"))
            .height(Height::Compact)
            .pressed(match_case)
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(open) = &mut this.finding {
                    open.match_case = !match_case;
                }
                this.seek(window, cx);
            }));
        let close = Button::icon_only("close-find", Icon::X, tr!("Close Find"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_finding(window, cx);
            }));
        let mut about = vec![match &open.shown {
            Some(Shown::Details(_)) => tr!("Searches the fields in the details"),
            _ => match open.of.as_ref().and_then(|of| {
                let (_, _, way, _) = of.place;
                self.panel_name(tab, way)
            }) {
                Some(name) => tr!("Searches what is loaded in the panel {name}", name = name),
                None => tr!("Searches loaded content only"),
            },
        }];
        about.extend(open.unread.clone());
        if open.hidden > 0 {
            about.push(tr!(
                one: "{count} hidden column is not searched",
                other: "{count} hidden columns are not searched",
                count = open.hidden
            ));
        }
        let position = search.position();
        // It stands there before anything is searched too, so that the first result is announced.
        let spoken = if position.is_empty() {
            tr!("Nothing is searched yet")
        } else {
            position.clone()
        };
        let status = States {
            live: Some(Live::Polite),
            ..States::default()
        };
        Some(
            strip("find", theme)
                .semantics(Role::Search, tr!("Find"), States::default())
                .track_focus(&open.place)
                .border_b(theme.hairline)
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.as_str();
                    let in_field = this
                        .finding
                        .as_ref()
                        .is_some_and(|open| open.field.focus_handle(cx).is_focused(window));
                    if key == "escape" {
                        cx.stop_propagation();
                        this.close_finding(window, cx);
                    } else if key == "enter" && event.keystroke.modifiers.shift && in_field {
                        cx.stop_propagation();
                        this.go_to_match(false, window, cx);
                    }
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(theme.widths.tab[1]))
                        .max_w(px(theme.widths.details))
                        .child(open.field.clone()),
                )
                .child(case)
                .child(
                    div()
                        .id("find-position")
                        .semantics(Role::Status, spoken, status)
                        .children(
                            (!position.is_empty())
                                .then(|| say(&position, Type::Small, c.text, theme)),
                        ),
                )
                .child(step(
                    "previous-match",
                    Icon::ArrowUp,
                    tr!("Previous match"),
                    false,
                ))
                .child(step("next-match", Icon::ArrowDown, tr!("Next match"), true))
                .children(
                    about
                        .into_iter()
                        .map(|text| say(&text, Type::Caption, c.text_secondary, theme)),
                )
                .child(div().flex_1())
                .child(close)
                .into_any_element(),
        )
    }
}

/// How many characters are brought into view on either side of a match in a long line.
const AROUND: usize = 8;

fn set_found(shown: &Shown, findings: Option<Findings>, cx: &mut Context<AppView>) {
    let findings = findings.map(Rc::new);
    match shown {
        Shown::Table(table) => {
            let found = findings.map(|it| it as Rc<dyn Finds>);
            table.update(cx, |table, cx| table.set_found(found, cx));
        }
        Shown::Cards(cards) => {
            let found = findings.map(|it| it as Rc<dyn Finds>);
            cards.update(cx, |cards, cx| cards.set_found(found, cx));
        }
        Shown::Details(details) => {
            let found = findings.map(|it| -> crate::components::details::Finds {
                Rc::new(move |place| {
                    let search = it.search.borrow();
                    [search.found(place, 0), search.found(place, 1)]
                })
            });
            details.update(cx, |details, cx| details.set_found(found, cx));
        }
    }
}
