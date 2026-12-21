//! The workspace as a value: panes as a split tree, each with its tabs in order, and every rule
//! of spec 006, section 4 that says where a tab goes or what it keeps (UX-020 to UX-024, UX-305,
//! UX-307 to UX-310). It holds no toolkit type and draws nothing, so each rule can be checked
//! without a frame; [`super`] draws it.
//!
//! A tab here is where it is ([`Place`]: its type, connection, database, service and path) and
//! what its type keeps of its query and view ([`Detail`], which the model never reads), with its
//! custom title, pin, "not loaded" state, unsaved-edit mark and back and forward history. What
//! the tab shows (its results, its edits) is its type's, outside the model.
//!
//! The whole workspace can be given as a [`Session`] and taken back from one, with exactly the
//! members that the record of UX-024 holds; nothing here stores it.

use std::borrow::Cow;

use crate::tokens::workspace as limits;
use crate::wire;

/// A tab, for the life of the app. Not kept in the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(u64);

impl TabId {
    /// The tab with the number `raw`, as an action names one: for the examples of the actions
    /// and their tests.
    #[must_use]
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

/// A pane, for the life of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(u64);

impl PaneId {
    /// The pane with the number `raw`, as an action names one.
    #[must_use]
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

/// A split of the layout, for the life of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SplitId(u64);

/// The type of a tab (UX-306), by the name the session keeps: lower-case words joined by dots,
/// such as `connection.overview`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KindId(Cow<'static, str>);

impl KindId {
    /// The overview of a connection (UX-361): never replaced by another resource (UX-020).
    pub const OVERVIEW: Self = Self(Cow::Borrowed(wire!("connection.overview")));

    /// A type named by a constant of its package.
    #[must_use]
    pub const fn fixed(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }

    /// A type named as a session gives it back.
    #[must_use]
    pub fn named(name: impl Into<String>) -> Self {
        Self(Cow::Owned(name.into()))
    }

    /// The name the session keeps.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is a connection's overview, which no other resource replaces.
    #[must_use]
    pub fn is_overview(&self) -> bool {
        *self == Self::OVERVIEW
    }
}

/// Where a tab is: the resource it shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    /// Its type (UX-306).
    pub kind: KindId,
    /// The ID of its connection (UX-004).
    pub connection: String,
    /// The ID of its database, where it has one.
    pub database: Option<String>,
    /// The service, where it belongs to one (`firestore`).
    pub service: Option<String>,
    /// The path of its resource within the database, where it has one.
    pub path: Option<String>,
}

impl Place {
    /// The overview of the connection `connection` (UX-361).
    #[must_use]
    pub fn overview(connection: impl Into<String>) -> Self {
        Self {
            kind: KindId::OVERVIEW,
            connection: connection.into(),
            database: None,
            service: None,
            path: None,
        }
    }
}

/// What a tab's type keeps of its query and view, which the session holds (UX-024) and the
/// history returns to (UX-023). The model keeps it and never reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Detail {
    /// The tab's page size, when it has one of its own (FS-009).
    pub page_size: Option<u32>,
    /// The query, as the sequence number of its entry in `query_history`.
    pub query: Option<u64>,
    /// The view settings that a saved view holds, without a local filter's values, in the tab
    /// type's own form.
    pub view: Option<String>,
    /// The name of the saved view applied, if any.
    pub saved_view: Option<String>,
}

/// One resource with its query and view: what a tab shows, and each entry of its history.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Visit {
    pub place: Place,
    pub detail: Detail,
}

impl Visit {
    /// `place` with no query or view of its own.
    #[must_use]
    pub fn at(place: Place) -> Self {
        Self {
            place,
            detail: Detail::default(),
        }
    }
}

/// One tab.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    id: TabId,
    visit: Visit,
    title: Option<String>,
    pinned: bool,
    loaded: bool,
    unsaved: bool,
    /// The resources visited before this one, the oldest first.
    back: Vec<Visit>,
    /// The resources left by going back, the nearest first.
    forward: Vec<Visit>,
}

impl Tab {
    fn new(id: TabId, visit: Visit) -> Self {
        Self {
            id,
            visit,
            title: None,
            pinned: false,
            loaded: false,
            unsaved: false,
            back: Vec::new(),
            forward: Vec::new(),
        }
    }

    #[must_use]
    pub const fn id(&self) -> TabId {
        self.id
    }

    /// The resource it shows, with its query and view.
    #[must_use]
    pub const fn visit(&self) -> &Visit {
        &self.visit
    }

    /// The title the user gave it, if any (UX-307).
    #[must_use]
    pub fn custom_title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Whether it is pinned (UX-021).
    #[must_use]
    pub const fn pinned(&self) -> bool {
        self.pinned
    }

    /// Whether what it shows has been loaded since it was opened, restored, reopened or
    /// returned to (UX-024).
    #[must_use]
    pub const fn loaded(&self) -> bool {
        self.loaded
    }

    /// Whether it holds an edit that is not saved (UX-365).
    #[must_use]
    pub const fn unsaved(&self) -> bool {
        self.unsaved
    }

    /// Whether Back has somewhere to go (UX-023).
    #[must_use]
    pub const fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    /// Whether Forward has somewhere to go.
    #[must_use]
    pub const fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// How many entries its history holds, the resource shown included.
    #[must_use]
    pub const fn history_len(&self) -> usize {
        self.back
            .len()
            .saturating_add(self.forward.len())
            .saturating_add(1)
    }

    /// Goes to `visit`: the resource shown so far goes back, what lay ahead is dropped, and the
    /// oldest entries go once the history is full (UX-023).
    fn go_to(&mut self, visit: Visit) {
        let left = core::mem::replace(&mut self.visit, visit);
        self.back.push(left);
        self.forward.clear();
        while self.history_len() > limits::HISTORY && !self.back.is_empty() {
            self.back.remove(0);
        }
        self.loaded = false;
    }
}

/// One pane: its tabs in order and the one it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    id: PaneId,
    tabs: Vec<Tab>,
    focused: Option<TabId>,
}

impl Pane {
    const fn new(id: PaneId) -> Self {
        Self {
            id,
            tabs: Vec::new(),
            focused: None,
        }
    }

    #[must_use]
    pub const fn id(&self) -> PaneId {
        self.id
    }

    /// Its tabs, in order: the pinned ones first.
    #[must_use]
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// The tab it shows.
    #[must_use]
    pub const fn focused(&self) -> Option<TabId> {
        self.focused
    }

    fn position(&self, tab: TabId) -> Option<usize> {
        self.tabs.iter().position(|kept| kept.id == tab)
    }

    /// How many of its tabs are pinned: they come first.
    fn pinned_count(&self) -> usize {
        self.tabs.iter().take_while(|tab| tab.pinned).count()
    }

    /// Puts `tab` at `index`, moved into its group: pinned tabs before the others (UX-021).
    fn insert(&mut self, index: usize, tab: Tab) {
        let pinned = self.pinned_count();
        let index = if tab.pinned {
            index.min(pinned)
        } else {
            index.clamp(pinned, self.tabs.len())
        };
        self.tabs.insert(index, tab);
    }

    /// Takes `tab` out, and shows the one before it, or else the one after it, if it was shown.
    fn take(&mut self, tab: TabId) -> Option<(usize, Tab)> {
        let index = self.position(tab)?;
        let taken = self.tabs.remove(index);
        if self.focused == Some(tab) {
            self.focused = self
                .tabs
                .get(index.saturating_sub(1))
                .or_else(|| self.tabs.first())
                .map(|kept| kept.id);
        }
        Some((index, taken))
    }
}

/// Which way a split divides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    /// The second pane to the right of the first.
    Right,
    /// The second pane below the first.
    Below,
}

/// The panes as a tree of splits.
#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    Pane(PaneId),
    Split(Box<Split>),
}

/// A split: two parts, and the share of the first.
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub id: SplitId,
    pub direction: Direction,
    /// The first part's share of the space, between 0 and 1.
    pub ratio: f32,
    pub first: Layout,
    pub second: Layout,
}

impl Layout {
    /// The panes, in reading order: the first part of a split before the second.
    fn panes(&self, into: &mut Vec<PaneId>) {
        match self {
            Self::Pane(pane) => into.push(*pane),
            Self::Split(split) => {
                split.first.panes(into);
                split.second.panes(into);
            }
        }
    }

    /// The smallest size this part may be: each pane at its minimum, side by side or stacked.
    fn min_size(&self) -> (f32, f32) {
        match self {
            Self::Pane(_) => (limits::PANE_MIN_WIDTH, limits::PANE_MIN_HEIGHT),
            Self::Split(split) => {
                let (a_width, a_height) = split.first.min_size();
                let (b_width, b_height) = split.second.min_size();
                match split.direction {
                    Direction::Right => (a_width + b_width, a_height.max(b_height)),
                    Direction::Below => (a_width.max(b_width), a_height + b_height),
                }
            }
        }
    }

    /// Replaces the pane `pane` with `with`. Returns whether it was found.
    fn replace_pane(&mut self, pane: PaneId, with: &mut Option<Self>) -> bool {
        match self {
            Self::Pane(id) if *id == pane => match with.take() {
                Some(replacement) => {
                    *self = replacement;
                    true
                }
                None => false,
            },
            Self::Pane(_) => false,
            Self::Split(split) => {
                split.first.replace_pane(pane, with) || split.second.replace_pane(pane, with)
            }
        }
    }

    /// Takes the pane `pane` out of the tree: the split that held it gives its place to the
    /// other part (UX-022). Returns whether it was found below the root.
    fn remove_pane(&mut self, pane: PaneId) -> bool {
        let Self::Split(split) = self else {
            return false;
        };
        let keep = if split.first == Self::Pane(pane) {
            Some(core::mem::replace(&mut split.second, Self::Pane(pane)))
        } else if split.second == Self::Pane(pane) {
            Some(core::mem::replace(&mut split.first, Self::Pane(pane)))
        } else {
            None
        };
        match keep {
            Some(other) => {
                *self = other;
                true
            }
            None => split.first.remove_pane(pane) || split.second.remove_pane(pane),
        }
    }

    fn contains_split(&self, id: SplitId) -> bool {
        match self {
            Self::Pane(_) => false,
            Self::Split(split) => {
                split.id == id || split.first.contains_split(id) || split.second.contains_split(id)
            }
        }
    }

    fn split_mut(&mut self, id: SplitId) -> Option<&mut Split> {
        match self {
            Self::Pane(_) => None,
            Self::Split(split) => {
                if split.id == id {
                    return Some(split);
                }
                if split.first.contains_split(id) {
                    split.first.split_mut(id)
                } else {
                    split.second.split_mut(id)
                }
            }
        }
    }

    fn arrange(&self, area: Area, into: &mut Arrangement) {
        match self {
            Self::Pane(pane) => into.panes.push((*pane, area)),
            Self::Split(split) => {
                let (first_min, second_min) = (split.first.min_size(), split.second.min_size());
                let (total, low, high) = match split.direction {
                    Direction::Right => (area.width, first_min.0, area.width - second_min.0),
                    Direction::Below => (area.height, first_min.1, area.height - second_min.1),
                };
                let high = high.max(low);
                let position = (split.ratio * total).clamp(low, high);
                let (first, second, line) = match split.direction {
                    Direction::Right => (
                        Area::new(area.x, area.y, position, area.height),
                        Area::new(
                            area.x + position,
                            area.y,
                            area.width - position,
                            area.height,
                        ),
                        Area::new(area.x + position, area.y, 0.0, area.height),
                    ),
                    Direction::Below => (
                        Area::new(area.x, area.y, area.width, position),
                        Area::new(
                            area.x,
                            area.y + position,
                            area.width,
                            area.height - position,
                        ),
                        Area::new(area.x, area.y + position, area.width, 0.0),
                    ),
                };
                let before = into.panes.len();
                split.first.arrange(first, into);
                let middle = into.panes.len();
                split.second.arrange(second, into);
                into.splitters.push(Splitter {
                    split: split.id,
                    direction: split.direction,
                    line,
                    total,
                    position,
                    min: low,
                    max: high,
                    first: into
                        .panes
                        .get(before..middle)
                        .map(|panes| panes.iter().map(|(pane, _)| *pane).collect())
                        .unwrap_or_default(),
                    second: into
                        .panes
                        .get(middle..)
                        .map(|panes| panes.iter().map(|(pane, _)| *pane).collect())
                        .unwrap_or_default(),
                });
            }
        }
    }
}

/// A rectangle in points: where a pane or a splitter is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    #[must_use]
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Where each pane and splitter goes in an area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrangement {
    /// Each pane, in reading order, and its area.
    pub panes: Vec<(PaneId, Area)>,
    /// Each splitter: the inner ones first.
    pub splitters: Vec<Splitter>,
}

/// A splitter between the two parts of a split (UX-022).
#[derive(Clone, Debug, PartialEq)]
pub struct Splitter {
    pub split: SplitId,
    pub direction: Direction,
    /// The line between the parts: no width for a split to the right, no height for one below.
    pub line: Area,
    /// The size the split divides.
    pub total: f32,
    /// The size of its first part, and the limits that keep both parts at their minimum.
    pub position: f32,
    pub min: f32,
    pub max: f32,
    /// The panes of each part, in reading order.
    pub first: Vec<PaneId>,
    pub second: Vec<PaneId>,
}

/// Why a split cannot be made (UX-022, UX-083).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitRefusal {
    /// The focused pane has no tab to show in the new one.
    NothingToSplit,
    /// The window holds the most panes it may.
    TooMany,
    /// A pane would be narrower or lower than the smallest a pane may be.
    TooSmall,
}

/// What opening a resource does (UX-020, UX-305).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// It is open in a tab of the focused pane already: that tab is focused.
    Focus(TabId),
    /// It replaces the resource of the focused tab.
    Replace(TabId),
    /// It opens in a new tab after the focused one.
    Add,
}

/// A tab that was closed, as **Recently closed** lists it (UX-308).
#[derive(Clone, Debug, PartialEq)]
pub struct Closed {
    /// The pane it was in, and its place there.
    pub pane: PaneId,
    pub index: usize,
    pub visit: Visit,
    pub custom_title: Option<String>,
    pub pinned: bool,
    /// Its title as it was shown when it closed.
    pub shown_title: String,
}

/// The workspace: its panes, the focused one, and the tabs closed in this session.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    layout: Layout,
    panes: Vec<Pane>,
    focused: PaneId,
    closed: Vec<Closed>,
    next: u64,
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}

impl Workspace {
    /// One pane, without tabs.
    #[must_use]
    pub fn new() -> Self {
        let pane = PaneId(1);
        Self {
            layout: Layout::Pane(pane),
            panes: vec![Pane::new(pane)],
            focused: pane,
            closed: Vec::new(),
            next: pane.0.saturating_add(1),
        }
    }

    fn fresh(&mut self) -> u64 {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        id
    }

    /// The split tree.
    #[must_use]
    pub const fn layout(&self) -> &Layout {
        &self.layout
    }

    /// The panes, in reading order.
    #[must_use]
    pub fn pane_order(&self) -> Vec<PaneId> {
        let mut order = Vec::new();
        self.layout.panes(&mut order);
        order
    }

    #[must_use]
    pub fn pane(&self, pane: PaneId) -> Option<&Pane> {
        self.panes.iter().find(|kept| kept.id == pane)
    }

    fn pane_mut(&mut self, pane: PaneId) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|kept| kept.id == pane)
    }

    /// How many panes there are.
    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.panes.len()
    }

    /// The focused pane.
    #[must_use]
    pub const fn focused_pane(&self) -> PaneId {
        self.focused
    }

    /// The tab the focused pane shows.
    #[must_use]
    pub fn focused_tab(&self) -> Option<&Tab> {
        let pane = self.pane(self.focused)?;
        let id = pane.focused?;
        pane.tabs.iter().find(|tab| tab.id == id)
    }

    /// Every tab, pane by pane in reading order.
    #[must_use]
    pub fn tabs(&self) -> Vec<&Tab> {
        self.pane_order()
            .into_iter()
            .filter_map(|pane| self.pane(pane))
            .flat_map(|pane| pane.tabs.iter())
            .collect()
    }

    /// Whether no tab is open.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.panes.iter().all(|pane| pane.tabs.is_empty())
    }

    #[must_use]
    pub fn tab(&self, tab: TabId) -> Option<&Tab> {
        self.panes
            .iter()
            .flat_map(|pane| pane.tabs.iter())
            .find(|kept| kept.id == tab)
    }

    fn tab_mut(&mut self, tab: TabId) -> Option<&mut Tab> {
        self.panes
            .iter_mut()
            .flat_map(|pane| pane.tabs.iter_mut())
            .find(|kept| kept.id == tab)
    }

    /// The pane that holds `tab`, and its place there.
    #[must_use]
    pub fn locate(&self, tab: TabId) -> Option<(PaneId, usize)> {
        self.panes
            .iter()
            .find_map(|pane| pane.position(tab).map(|index| (pane.id, index)))
    }

    /// The tabs closed in this session, the most recent first (UX-308).
    #[must_use]
    pub fn closed(&self) -> &[Closed] {
        &self.closed
    }

    /// What opening `place` does: UX-305 first, then UX-020. With `new_tab` (a click with `Mod`
    /// held, a middle click, **Open in new tab**) it always opens a new tab.
    #[must_use]
    pub fn target(&self, place: &Place, new_tab: bool) -> Target {
        if new_tab {
            return Target::Add;
        }
        if let Some(pane) = self.pane(self.focused)
            && let Some(open) = pane.tabs.iter().find(|tab| tab.visit.place == *place)
        {
            return Target::Focus(open.id);
        }
        match self.focused_tab() {
            Some(focused)
                if focused.visit.place.connection == place.connection
                    && !focused.visit.place.kind.is_overview()
                    && !place.kind.is_overview() =>
            {
                Target::Replace(focused.id)
            }
            _ => Target::Add,
        }
    }

    /// Opens `visit` as [`Workspace::target`] says, and focuses its tab. A tab whose resource is
    /// replaced keeps the one it showed in its history, and is not loaded until its type loads
    /// it. Returns the tab and what was done.
    pub fn open(&mut self, visit: Visit, new_tab: bool) -> (TabId, Target) {
        let target = self.target(&visit.place, new_tab);
        let tab = match target {
            Target::Focus(tab) => {
                self.focus(tab);
                tab
            }
            Target::Replace(tab) => {
                if let Some(kept) = self.tab_mut(tab) {
                    kept.go_to(visit);
                }
                tab
            }
            Target::Add => self.add_after_focused(visit),
        };
        (tab, target)
    }

    /// A new tab showing `visit`, just after the focused tab of the focused pane, and focused.
    fn add_after_focused(&mut self, visit: Visit) -> TabId {
        let id = TabId(self.fresh());
        let focused = self.focused;
        if let Some(pane) = self.pane_mut(focused) {
            let index = pane
                .focused
                .and_then(|tab| pane.position(tab))
                .map_or(pane.tabs.len(), |at| at.saturating_add(1));
            pane.insert(index, Tab::new(id, visit));
            pane.focused = Some(id);
        }
        id
    }

    /// Focuses `tab`, and its pane. Returns whether it exists.
    pub fn focus(&mut self, tab: TabId) -> bool {
        let Some((pane, _)) = self.locate(tab) else {
            return false;
        };
        self.focused = pane;
        if let Some(kept) = self.pane_mut(pane) {
            kept.focused = Some(tab);
        }
        true
    }

    /// Focuses `pane`, with the tab it shows.
    pub fn focus_pane(&mut self, pane: PaneId) -> bool {
        let exists = self.pane(pane).is_some();
        if exists {
            self.focused = pane;
        }
        exists
    }

    /// Closes `tab`: it joins **Recently closed**, its pane shows the tab before it (or after),
    /// and a pane left without tabs closes, its space going to its neighbor (UX-022), unless it
    /// is the only one. `shown_title` is the title it shows now. Returns whether it was open.
    pub fn close(&mut self, tab: TabId, shown_title: String) -> bool {
        let Some((pane, _)) = self.locate(tab) else {
            return false;
        };
        let Some((index, taken)) = self.pane_mut(pane).and_then(|kept| kept.take(tab)) else {
            return false;
        };
        self.closed.insert(
            0,
            Closed {
                pane,
                index,
                visit: taken.visit,
                custom_title: taken.title,
                pinned: taken.pinned,
                shown_title,
            },
        );
        self.closed.truncate(limits::RECENTLY_CLOSED);
        self.close_if_empty(pane);
        true
    }

    /// Closes `pane` if it has no tab left and is not the only one: its neighbor takes its
    /// space, and the focus when it had it.
    fn close_if_empty(&mut self, pane: PaneId) {
        let empty = self.pane(pane).is_some_and(|kept| kept.tabs.is_empty());
        if !empty || self.panes.len() <= 1 {
            return;
        }
        let order = self.pane_order();
        let at = order.iter().position(|kept| *kept == pane).unwrap_or(0);
        if !self.layout.remove_pane(pane) {
            return;
        }
        self.panes.retain(|kept| kept.id != pane);
        if self.focused == pane {
            let neighbor = order
                .get(at.saturating_add(1))
                .or_else(|| order.get(at.saturating_sub(1)))
                .copied()
                .filter(|kept| *kept != pane);
            if let Some(neighbor) = neighbor {
                self.focused = neighbor;
            }
        }
    }

    /// The unpinned tabs of `tab`'s pane but `tab`: what **Close others** closes (UX-021).
    #[must_use]
    pub fn others(&self, tab: TabId) -> Vec<TabId> {
        self.locate(tab)
            .and_then(|(pane, _)| self.pane(pane))
            .map(|pane| {
                pane.tabs
                    .iter()
                    .filter(|kept| kept.id != tab && !kept.pinned)
                    .map(|kept| kept.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The unpinned tabs after `tab` in its pane: what **Close to the right** closes.
    #[must_use]
    pub fn to_the_right(&self, tab: TabId) -> Vec<TabId> {
        self.locate(tab)
            .and_then(|(pane, index)| {
                self.pane(pane).map(|pane| {
                    pane.tabs
                        .iter()
                        .skip(index.saturating_add(1))
                        .filter(|kept| !kept.pinned)
                        .map(|kept| kept.id)
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    /// Whether `tab` can move one place to the left (`left`) or right within its group of
    /// pinned or unpinned tabs.
    #[must_use]
    pub fn can_move(&self, tab: TabId, left: bool) -> bool {
        let Some((pane, index)) = self.locate(tab) else {
            return false;
        };
        let Some(pane) = self.pane(pane) else {
            return false;
        };
        let pinned = pane.pinned_count();
        let (start, end) = if index < pinned {
            (0, pinned)
        } else {
            (pinned, pane.tabs.len())
        };
        if left {
            index > start
        } else {
            index.saturating_add(1) < end
        }
    }

    /// Moves `tab` one place left or right (**Move left**, **Move right**, UX-021), never across
    /// the line between pinned and unpinned tabs. Returns whether it moved.
    pub fn move_by(&mut self, tab: TabId, left: bool) -> bool {
        if !self.can_move(tab, left) {
            return false;
        }
        let Some((pane, index)) = self.locate(tab) else {
            return false;
        };
        let Some(kept) = self.pane_mut(pane) else {
            return false;
        };
        let other = if left {
            index.saturating_sub(1)
        } else {
            index.saturating_add(1)
        };
        kept.tabs.swap(index, other);
        true
    }

    /// Moves `tab` to `index` of `pane` (dragging, UX-021, UX-022), within its group, and
    /// focuses it there. The pane it leaves closes if it is left empty. Returns whether it moved.
    pub fn move_to(&mut self, tab: TabId, pane: PaneId, index: usize) -> bool {
        let Some((from, at)) = self.locate(tab) else {
            return false;
        };
        if self.pane(pane).is_none() {
            return false;
        }
        let Some((_, taken)) = self.pane_mut(from).and_then(|kept| kept.take(tab)) else {
            return false;
        };
        // Within one pane, the places after the tab's own move up by one once it is taken out.
        let index = if from == pane && index > at {
            index.saturating_sub(1)
        } else {
            index
        };
        if let Some(target) = self.pane_mut(pane) {
            target.insert(index, taken);
            target.focused = Some(tab);
        }
        self.focused = pane;
        if from != pane {
            self.close_if_empty(from);
        }
        true
    }

    /// The pane after `pane` in reading order, the first after the last; `None` when there is
    /// only one.
    fn pane_after(&self, pane: PaneId, backwards: bool) -> Option<PaneId> {
        let order = self.pane_order();
        if order.len() <= 1 {
            return None;
        }
        let at = order.iter().position(|kept| *kept == pane)?;
        let next = if backwards {
            at.checked_sub(1).unwrap_or(order.len().saturating_sub(1))
        } else {
            at.saturating_add(1).checked_rem(order.len()).unwrap_or(0)
        };
        order.get(next).copied()
    }

    /// Moves `tab` to the end of the next pane (UX-310). Returns whether it moved: not when
    /// there is no other pane.
    pub fn move_to_next_pane(&mut self, tab: TabId) -> bool {
        let Some((pane, _)) = self.locate(tab) else {
            return false;
        };
        let Some(next) = self.pane_after(pane, false) else {
            return false;
        };
        let end = self.pane(next).map_or(0, |kept| kept.tabs.len());
        self.move_to(tab, next, end)
    }

    /// Focuses the next pane, or the previous one, in reading order (UX-310).
    pub fn focus_next_pane(&mut self, backwards: bool) -> bool {
        match self.pane_after(self.focused, backwards) {
            Some(next) => {
                self.focused = next;
                true
            }
            None => false,
        }
    }

    /// Pins or unpins `tab`: a pinned tab goes to the end of the pinned tabs, an unpinned one to
    /// the start of the others (UX-021).
    pub fn set_pinned(&mut self, tab: TabId, pinned: bool) -> bool {
        let Some((pane, _)) = self.locate(tab) else {
            return false;
        };
        let Some(kept) = self.pane_mut(pane) else {
            return false;
        };
        let focused = kept.focused;
        let Some((_, mut taken)) = kept.take(tab) else {
            return false;
        };
        taken.pinned = pinned;
        let index = kept.pinned_count();
        kept.insert(index, taken);
        // Taking it out may have moved the focus off it: the pane shows what it showed.
        kept.focused = focused;
        true
    }

    /// Opens a duplicate of `tab` just after it: the same resource, query and view, not loaded,
    /// pinned when it is, with no history of its own (UX-021). Returns the new tab.
    pub fn duplicate(&mut self, tab: TabId) -> Option<TabId> {
        let (pane, index) = self.locate(tab)?;
        let original = self.tab(tab)?;
        let mut copy = Tab::new(TabId(0), original.visit.clone());
        copy.pinned = original.pinned;
        let id = TabId(self.fresh());
        copy.id = id;
        let kept = self.pane_mut(pane)?;
        kept.insert(index.saturating_add(1), copy);
        kept.focused = Some(id);
        self.focused = pane;
        Some(id)
    }

    /// Gives `tab` the custom title `title`, or with `None` (or only spaces) its automatic title
    /// back (UX-307).
    pub fn rename(&mut self, tab: TabId, title: Option<&str>) -> bool {
        let title = title
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(|title| title.chars().take(limits::TITLE_CHARACTERS).collect());
        match self.tab_mut(tab) {
            Some(kept) => {
                kept.title = title;
                true
            }
            None => false,
        }
    }

    /// Changes the connection of `tab` in place, keeping its path, query, view and database: it
    /// is not loaded until the user loads it (UX-309).
    pub fn change_connection(&mut self, tab: TabId, connection: &str) -> bool {
        match self.tab_mut(tab) {
            Some(kept) if kept.visit.place.connection != connection => {
                kept.visit.place.connection = connection.to_owned();
                kept.loaded = false;
                true
            }
            Some(_) | None => false,
        }
    }

    /// Goes back in `tab`'s history, to the resource with its query and view, not loaded
    /// (UX-023). Returns whether there was an entry.
    pub fn back(&mut self, tab: TabId) -> bool {
        let Some(kept) = self.tab_mut(tab) else {
            return false;
        };
        let Some(previous) = kept.back.pop() else {
            return false;
        };
        let left = core::mem::replace(&mut kept.visit, previous);
        kept.forward.insert(0, left);
        kept.loaded = false;
        true
    }

    /// Goes forward in `tab`'s history (UX-023).
    pub fn forward(&mut self, tab: TabId) -> bool {
        let Some(kept) = self.tab_mut(tab) else {
            return false;
        };
        if kept.forward.is_empty() {
            return false;
        }
        let next = kept.forward.remove(0);
        let left = core::mem::replace(&mut kept.visit, next);
        kept.back.push(left);
        kept.loaded = false;
        true
    }

    /// Notes whether `tab` is loaded (UX-024).
    pub fn set_loaded(&mut self, tab: TabId, loaded: bool) {
        if let Some(kept) = self.tab_mut(tab) {
            kept.loaded = loaded;
        }
    }

    /// Notes whether `tab` holds an unsaved edit (UX-365).
    pub fn set_unsaved(&mut self, tab: TabId, unsaved: bool) {
        if let Some(kept) = self.tab_mut(tab) {
            kept.unsaved = unsaved;
        }
    }

    /// Notes the query and view `tab`'s type keeps now, for the history and the session.
    pub fn set_detail(&mut self, tab: TabId, detail: Detail) {
        if let Some(kept) = self.tab_mut(tab) {
            kept.visit.detail = detail;
        }
    }

    /// Whether a split of the focused pane in `direction` can be made where the workspace is
    /// `area`, and if not, why (UX-022).
    pub fn can_split(&self, direction: Direction, area: Area) -> Result<(), SplitRefusal> {
        if self.focused_tab().is_none() {
            return Err(SplitRefusal::NothingToSplit);
        }
        if self.panes.len() >= limits::MAX_PANES {
            return Err(SplitRefusal::TooMany);
        }
        let mut arrangement = Arrangement::default();
        self.layout.arrange(area, &mut arrangement);
        let Some((_, pane)) = arrangement
            .panes
            .iter()
            .find(|(pane, _)| *pane == self.focused)
        else {
            return Err(SplitRefusal::TooSmall);
        };
        // The pane is divided in the middle: both halves keep the smallest size, and so does
        // the whole tree with one more pane.
        let fits_halves = match direction {
            Direction::Right => {
                pane.width * limits::SPLIT_RATIO >= limits::PANE_MIN_WIDTH
                    && pane.height >= limits::PANE_MIN_HEIGHT
            }
            Direction::Below => {
                pane.height * limits::SPLIT_RATIO >= limits::PANE_MIN_HEIGHT
                    && pane.width >= limits::PANE_MIN_WIDTH
            }
        };
        if fits_halves {
            Ok(())
        } else {
            Err(SplitRefusal::TooSmall)
        }
    }

    /// Splits the focused pane in `direction` (UX-022): the new pane shows a duplicate of the
    /// focused tab, not loaded, and takes the focus. The size is not checked here: the caller
    /// asks [`Workspace::can_split`] first. Returns the new pane and its tab.
    pub fn split(&mut self, direction: Direction) -> Result<(PaneId, TabId), SplitRefusal> {
        let visit = self
            .focused_tab()
            .map(|tab| tab.visit.clone())
            .ok_or(SplitRefusal::NothingToSplit)?;
        if self.panes.len() >= limits::MAX_PANES {
            return Err(SplitRefusal::TooMany);
        }
        let old = self.focused;
        let new = PaneId(self.fresh());
        let split = SplitId(self.fresh());
        let tab = TabId(self.fresh());
        let mut replacement = Some(Layout::Split(Box::new(Split {
            id: split,
            direction,
            ratio: limits::SPLIT_RATIO,
            first: Layout::Pane(old),
            second: Layout::Pane(new),
        })));
        if !self.layout.replace_pane(old, &mut replacement) {
            return Err(SplitRefusal::NothingToSplit);
        }
        let mut pane = Pane::new(new);
        pane.tabs.push(Tab::new(tab, visit));
        pane.focused = Some(tab);
        self.panes.push(pane);
        self.focused = new;
        Ok((new, tab))
    }

    /// Where every pane and splitter goes in `area`, each part kept at its minimum size as far
    /// as the area allows.
    #[must_use]
    pub fn arrange(&self, area: Area) -> Arrangement {
        let mut arrangement = Arrangement::default();
        self.layout.arrange(area, &mut arrangement);
        arrangement
    }

    /// Whether every pane fits `area` at its minimum size; when not, the panes are shown one at
    /// a time (UX-022).
    #[must_use]
    pub fn fits(&self, width: f32, height: f32) -> bool {
        let (min_width, min_height) = self.layout.min_size();
        min_width <= width && min_height <= height
    }

    /// Gives the first part of `split` the share `ratio` (UX-022).
    pub fn set_ratio(&mut self, split: SplitId, ratio: f32) {
        if let Some(found) = self.layout.split_mut(split)
            && ratio.is_finite()
        {
            found.ratio = ratio.clamp(0.0, 1.0);
        }
    }

    /// Focuses the next tab of the focused pane, or the previous one, the first after the last
    /// (section 10).
    pub fn cycle_tab(&mut self, backwards: bool) -> bool {
        let focused = self.focused;
        let Some(pane) = self.pane_mut(focused) else {
            return false;
        };
        let count = pane.tabs.len();
        if count == 0 {
            return false;
        }
        let at = pane.focused.and_then(|tab| pane.position(tab)).unwrap_or(0);
        let next = if backwards {
            at.checked_sub(1).unwrap_or(count.saturating_sub(1))
        } else {
            at.saturating_add(1).checked_rem(count).unwrap_or(0)
        };
        pane.focused = pane.tabs.get(next).map(|tab| tab.id);
        true
    }

    /// Focuses the tab at `number` (from 1) of the focused pane, or its last with `None`.
    pub fn go_to_tab(&mut self, number: Option<usize>) -> bool {
        let focused = self.focused;
        let Some(pane) = self.pane_mut(focused) else {
            return false;
        };
        let found = match number {
            Some(number) => number.checked_sub(1).and_then(|at| pane.tabs.get(at)),
            None => pane.tabs.last(),
        }
        .map(|tab| tab.id);
        match found {
            Some(tab) => {
                pane.focused = Some(tab);
                true
            }
            None => false,
        }
    }

    /// Reopens the closed tab at `index` of **Recently closed** (UX-308): in its pane, or the
    /// focused one when that pane is gone, with its resource, query and view, not loaded.
    pub fn reopen(&mut self, index: usize) -> Option<TabId> {
        if index >= self.closed.len() {
            return None;
        }
        let closed = self.closed.remove(index);
        let id = TabId(self.fresh());
        let mut tab = Tab::new(id, closed.visit);
        tab.title = closed.custom_title;
        tab.pinned = closed.pinned;
        if let Some(pane) = self.pane_mut(closed.pane) {
            pane.insert(closed.index, tab);
            pane.focused = Some(id);
            self.focused = closed.pane;
        } else {
            let focused = self.focused;
            let pane = self.pane_mut(focused)?;
            let index = pane
                .focused
                .and_then(|kept| pane.position(kept))
                .map_or(pane.tabs.len(), |at| at.saturating_add(1));
            pane.insert(index, tab);
            pane.focused = Some(id);
        }
        Some(id)
    }

    /// Closes every tab of the connection `connection`, which was removed: they do not join
    /// **Recently closed**, and what it held of them goes too (CON-136). Returns the tabs closed.
    pub fn remove_connection(&mut self, connection: &str) -> Vec<TabId> {
        let gone: Vec<TabId> = self
            .tabs()
            .into_iter()
            .filter(|tab| tab.visit.place.connection == connection)
            .map(Tab::id)
            .collect();
        for tab in &gone {
            if let Some((pane, _)) = self.locate(*tab) {
                let _ = self.pane_mut(pane).and_then(|kept| kept.take(*tab));
                self.close_if_empty(pane);
            }
        }
        self.closed
            .retain(|closed| closed.visit.place.connection != connection);
        gone
    }

    /// The whole workspace as the session record holds it (UX-024).
    #[must_use]
    pub fn session(&self) -> Session {
        let order = self.pane_order();
        let focused = self.pane(self.focused).and_then(|pane| {
            let tab = pane.focused.and_then(|tab| pane.position(tab))?;
            let pane = order.iter().position(|kept| *kept == pane.id)?;
            Some(SessionFocus { pane, tab })
        });
        Session {
            layout: self.session_layout(&self.layout),
            focused,
        }
    }

    fn session_layout(&self, layout: &Layout) -> SessionLayout {
        match layout {
            Layout::Pane(pane) => SessionLayout::Pane(
                self.pane(*pane)
                    .map(|pane| pane.tabs.iter().map(SessionTab::of).collect())
                    .unwrap_or_default(),
            ),
            Layout::Split(split) => SessionLayout::Split {
                direction: split.direction,
                ratio: split.ratio,
                first: Box::new(self.session_layout(&split.first)),
                second: Box::new(self.session_layout(&split.second)),
            },
        }
    }

    /// The workspace that `session` gives back (UX-024): its panes, splits and tabs in order,
    /// every tab not loaded and with an empty history, and nothing in **Recently closed**. A
    /// pane without tabs gives its place to its neighbor; the focused pane shows the tab the
    /// session names, every other pane its first.
    #[must_use]
    pub fn from_session(session: &Session) -> Self {
        let mut workspace = Self {
            layout: Layout::Pane(PaneId(0)),
            panes: Vec::new(),
            focused: PaneId(0),
            closed: Vec::new(),
            next: 1,
        };
        let layout = workspace.take_layout(&session.layout);
        let Some(layout) = layout else {
            return Self::new();
        };
        workspace.layout = layout;
        let order = workspace.pane_order();
        workspace.focused = order.first().copied().unwrap_or(PaneId(0));
        if let Some(focus) = &session.focused
            && let Some(pane) = order.get(focus.pane).copied()
        {
            workspace.focused = pane;
            if let Some(kept) = workspace.pane_mut(pane)
                && let Some(tab) = kept.tabs.get(focus.tab).map(|tab| tab.id)
            {
                kept.focused = Some(tab);
            }
        }
        workspace
    }

    fn take_layout(&mut self, layout: &SessionLayout) -> Option<Layout> {
        match layout {
            SessionLayout::Pane(tabs) if tabs.is_empty() => None,
            SessionLayout::Pane(tabs) => {
                let id = PaneId(self.fresh());
                let mut pane = Pane::new(id);
                for kept in tabs {
                    let tab = TabId(self.fresh());
                    let mut restored = Tab::new(tab, kept.visit());
                    restored.title.clone_from(&kept.title);
                    restored.pinned = kept.pinned;
                    pane.insert(pane.tabs.len(), restored);
                }
                pane.focused = pane.tabs.first().map(|tab| tab.id);
                self.panes.push(pane);
                Some(Layout::Pane(id))
            }
            SessionLayout::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let first = self.take_layout(first);
                let second = self.take_layout(second);
                match (first, second) {
                    (Some(first), Some(second)) => Some(Layout::Split(Box::new(Split {
                        id: SplitId(self.fresh()),
                        direction: *direction,
                        ratio: if ratio.is_finite() {
                            ratio.clamp(0.0, 1.0)
                        } else {
                            limits::SPLIT_RATIO
                        },
                        first,
                        second,
                    }))),
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }
}

/// The workspace as the `workspace_session` record holds it (UX-024; spec 004, "Workspace
/// session"): the panes as a split tree, each with its tabs in order, and the focused tab.
/// Nothing else: not whether a tab is loaded, not its history, not **Recently closed**.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub layout: SessionLayout,
    /// The focused tab, by the place of its pane in reading order and its place in the pane.
    pub focused: Option<SessionFocus>,
}

/// A part of the split tree of a session.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionLayout {
    /// A pane and its tabs, in order.
    Pane(Vec<SessionTab>),
    /// A split, with its direction and the share of its first part.
    Split {
        direction: Direction,
        ratio: f32,
        first: Box<SessionLayout>,
        second: Box<SessionLayout>,
    },
}

/// Which tab is focused: the place of its pane in reading order, and its place in the pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionFocus {
    pub pane: usize,
    pub tab: usize,
}

/// One tab of a session, with the members of UX-024.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionTab {
    pub connection: String,
    pub database: Option<String>,
    pub service: Option<String>,
    /// The name of its type (UX-306).
    pub kind: String,
    pub path: Option<String>,
    pub page_size: Option<u32>,
    /// The sequence number of its query's entry in `query_history`.
    pub query: Option<u64>,
    /// Its view settings, without a local filter's values.
    pub view: Option<String>,
    pub saved_view: Option<String>,
    /// Its custom title, if it has one (UX-307).
    pub title: Option<String>,
    pub pinned: bool,
}

impl SessionTab {
    fn of(tab: &Tab) -> Self {
        let Visit { place, detail } = tab.visit.clone();
        Self {
            connection: place.connection,
            database: place.database,
            service: place.service,
            kind: place.kind.as_str().to_owned(),
            path: place.path,
            page_size: detail.page_size,
            query: detail.query,
            view: detail.view,
            saved_view: detail.saved_view,
            title: tab.title.clone(),
            pinned: tab.pinned,
        }
    }

    /// The resource, query and view this tab shows.
    #[must_use]
    pub fn visit(&self) -> Visit {
        Visit {
            place: Place {
                kind: KindId::named(self.kind.clone()),
                connection: self.connection.clone(),
                database: self.database.clone(),
                service: self.service.clone(),
                path: self.path.clone(),
            },
            detail: Detail {
                page_size: self.page_size,
                query: self.query,
                view: self.view.clone(),
                saved_view: self.saved_view.clone(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCUMENT: KindId = KindId::fixed("firestore.document");
    const COLLECTION: KindId = KindId::fixed("firestore.collection");

    fn place(kind: &KindId, connection: &str, path: &str) -> Place {
        Place {
            kind: kind.clone(),
            connection: connection.to_owned(),
            database: Some("(default)".to_owned()),
            service: Some("firestore".to_owned()),
            path: Some(path.to_owned()),
        }
    }

    fn document(connection: &str, path: &str) -> Visit {
        Visit::at(place(&DOCUMENT, connection, path))
    }

    fn opened(workspace: &mut Workspace, visit: Visit, new_tab: bool) -> TabId {
        workspace.open(visit, new_tab).0
    }

    fn titles(workspace: &Workspace, pane: PaneId) -> Vec<String> {
        workspace
            .pane(pane)
            .unwrap()
            .tabs()
            .iter()
            .map(|tab| tab.visit().place.path.clone().unwrap_or_default())
            .collect()
    }

    const WIDE: Area = Area::new(0.0, 0.0, 1600.0, 900.0);

    #[test]
    fn a_resource_of_the_same_connection_replaces_the_focused_tab_and_an_overview_is_kept() {
        firecraft_testkit::covers!("UX-020");
        let mut workspace = Workspace::new();
        let overview = opened(&mut workspace, Visit::at(Place::overview("alpha")), false);
        // An overview is never replaced: the document opens beside it.
        let (first, target) = workspace.open(document("alpha", "users/1"), false);
        assert_eq!(target, Target::Add);
        assert_ne!(first, overview);
        // Another resource of the same connection replaces the focused tab's.
        let (again, target) = workspace.open(document("alpha", "users/2"), false);
        assert_eq!(target, Target::Replace(first));
        assert_eq!(again, first);
        assert!(workspace.tab(first).unwrap().can_go_back());
        // Another connection opens a new tab; so does asking for one.
        let (other, target) = workspace.open(document("beta", "users/3"), false);
        assert_eq!(target, Target::Add);
        let (fresh, target) = workspace.open(document("beta", "users/4"), true);
        assert_eq!(target, Target::Add);
        assert_ne!(fresh, other);
        assert_eq!(workspace.tabs().len(), 4);
    }

    #[test]
    fn a_resource_open_in_the_focused_pane_focuses_its_tab() {
        firecraft_testkit::covers!("UX-305");
        let mut workspace = Workspace::new();
        let first = opened(&mut workspace, document("alpha", "users/1"), true);
        let _second = opened(&mut workspace, document("alpha", "users/2"), true);
        let (again, target) = workspace.open(document("alpha", "users/1"), false);
        assert_eq!(target, Target::Focus(first));
        assert_eq!(again, first);
        assert_eq!(workspace.focused_tab().unwrap().id(), first);
        assert_eq!(workspace.tabs().len(), 2);
        // Even with a new tab asked for, the rule of UX-305 does not apply: a new tab opens.
        let (copy, target) = workspace.open(document("alpha", "users/1"), true);
        assert_eq!(target, Target::Add);
        assert_ne!(copy, first);
    }

    #[test]
    fn tabs_close_move_and_pin_as_the_context_menu_says() {
        firecraft_testkit::covers!("UX-021");
        let mut workspace = Workspace::new();
        let pane = workspace.focused_pane();
        let a = opened(&mut workspace, document("alpha", "a"), true);
        let b = opened(&mut workspace, document("alpha", "b"), true);
        let c = opened(&mut workspace, document("alpha", "c"), true);
        let d = opened(&mut workspace, document("alpha", "d"), true);
        // Pinning moves a tab to the pinned group at the start, and it keeps its place there.
        assert!(workspace.set_pinned(c, true));
        assert_eq!(titles(&workspace, pane), ["c", "a", "b", "d"]);
        assert!(!workspace.can_move(c, true));
        assert!(
            !workspace.can_move(a, true),
            "an unpinned tab never passes a pinned one"
        );
        assert!(workspace.move_by(a, false));
        assert_eq!(titles(&workspace, pane), ["c", "b", "a", "d"]);
        // Close others and close to the right leave pinned tabs.
        assert_eq!(workspace.to_the_right(b), vec![a, d]);
        assert_eq!(workspace.others(a), vec![b, d]);
        // A dragged tab goes to its place within its group.
        assert!(workspace.move_to(d, pane, 0));
        assert_eq!(titles(&workspace, pane), ["c", "d", "b", "a"]);
        // Closing the focused tab shows the one before it.
        workspace.focus(b);
        assert!(workspace.close(b, "b".to_owned()));
        assert_eq!(workspace.focused_tab().unwrap().id(), d);
        // Unpinning puts the tab first among the unpinned.
        assert!(workspace.set_pinned(c, false));
        assert_eq!(titles(&workspace, pane), ["c", "d", "a"]);
    }

    #[test]
    fn a_duplicate_opens_just_after_its_tab_not_loaded() {
        firecraft_testkit::covers!("UX-021");
        let mut workspace = Workspace::new();
        let pane = workspace.focused_pane();
        let a = opened(&mut workspace, document("alpha", "a"), true);
        let _b = opened(&mut workspace, document("alpha", "b"), true);
        workspace.set_loaded(a, true);
        let copy = workspace.duplicate(a).unwrap();
        assert_eq!(titles(&workspace, pane), ["a", "a", "b"]);
        assert!(!workspace.tab(copy).unwrap().loaded());
        assert_eq!(workspace.focused_tab().unwrap().id(), copy);
    }

    #[test]
    fn a_split_holds_at_most_four_panes_each_at_least_its_minimum() {
        firecraft_testkit::covers!("UX-022");
        let mut workspace = Workspace::new();
        assert_eq!(
            workspace.can_split(Direction::Right, WIDE),
            Err(SplitRefusal::NothingToSplit)
        );
        let tab = opened(&mut workspace, document("alpha", "a"), true);
        assert_eq!(workspace.can_split(Direction::Right, WIDE), Ok(()));
        let (pane, copy) = workspace.split(Direction::Right).unwrap();
        assert_ne!(copy, tab);
        assert_eq!(workspace.focused_pane(), pane);
        assert_eq!(workspace.pane_count(), 2);
        workspace.split(Direction::Below).unwrap();
        workspace.split(Direction::Right).unwrap();
        assert_eq!(workspace.pane_count(), 4);
        assert_eq!(
            workspace.can_split(Direction::Right, WIDE),
            Err(SplitRefusal::TooMany)
        );
        // A narrow window refuses a split that would make a pane narrower than its minimum.
        let mut narrow = Workspace::new();
        opened(&mut narrow, document("alpha", "a"), true);
        let small = Area::new(0.0, 0.0, 400.0, 300.0);
        assert_eq!(
            narrow.can_split(Direction::Right, small),
            Err(SplitRefusal::TooSmall)
        );
        assert_eq!(
            narrow.can_split(Direction::Below, small),
            Err(SplitRefusal::TooSmall)
        );
    }

    #[test]
    fn panes_are_arranged_with_their_ratio_and_a_pane_left_empty_closes() {
        firecraft_testkit::covers!("UX-022");
        let mut workspace = Workspace::new();
        let first_pane = workspace.focused_pane();
        let tab = opened(&mut workspace, document("alpha", "a"), true);
        let (second_pane, copy) = workspace.split(Direction::Right).unwrap();
        let arrangement = workspace.arrange(WIDE);
        assert_eq!(arrangement.panes.len(), 2);
        assert_eq!(arrangement.panes[0].0, first_pane);
        assert_eq!(arrangement.panes[0].1.width, 800.0);
        let splitter = &arrangement.splitters[0];
        assert_eq!(splitter.min, limits::PANE_MIN_WIDTH);
        assert_eq!(splitter.max, 1600.0 - limits::PANE_MIN_WIDTH);
        workspace.set_ratio(splitter.split, 0.25);
        let arrangement = workspace.arrange(WIDE);
        assert_eq!(arrangement.panes[0].1.width, 400.0);
        assert!(workspace.fits(1600.0, 900.0));
        assert!(!workspace.fits(400.0, 900.0));
        // Closing the last tab of the second pane closes it; its space goes to the first.
        assert!(workspace.close(copy, "a".to_owned()));
        assert_eq!(workspace.pane_count(), 1);
        assert!(workspace.pane(second_pane).is_none());
        assert_eq!(workspace.focused_tab().unwrap().id(), tab);
        // The only pane stays, without tabs.
        assert!(workspace.close(tab, "a".to_owned()));
        assert_eq!(workspace.pane_count(), 1);
        assert!(workspace.is_empty());
    }

    #[test]
    fn a_tab_goes_back_and_forward_through_fifty_entries() {
        firecraft_testkit::covers!("UX-023");
        let mut workspace = Workspace::new();
        let tab = opened(&mut workspace, document("alpha", "0"), true);
        for index in 1..60 {
            let mut visit = document("alpha", &index.to_string());
            visit.detail.query = Some(index);
            workspace.open(visit, false);
        }
        let kept = workspace.tab(tab).unwrap();
        assert_eq!(kept.history_len(), limits::HISTORY);
        assert!(!kept.can_go_forward());
        assert!(workspace.back(tab));
        assert!(workspace.back(tab));
        let kept = workspace.tab(tab).unwrap();
        assert_eq!(kept.visit().place.path.as_deref(), Some("57"));
        assert_eq!(
            kept.visit().detail.query,
            Some(57),
            "the query comes back with it"
        );
        assert!(!kept.loaded(), "going back shows the resource not loaded");
        assert!(workspace.forward(tab));
        assert_eq!(
            workspace.tab(tab).unwrap().visit().place.path.as_deref(),
            Some("58")
        );
        // Opening another resource drops what lay ahead.
        workspace.open(document("alpha", "new"), false);
        assert!(!workspace.tab(tab).unwrap().can_go_forward());
        // The oldest entries went: going back as far as possible ends at entry 10.
        while workspace.back(tab) {}
        assert_eq!(
            workspace.tab(tab).unwrap().visit().place.path.as_deref(),
            Some("10")
        );
    }

    #[test]
    fn a_tab_shows_its_type_and_keeps_it_across_its_history() {
        firecraft_testkit::covers!("UX-306");
        let mut workspace = Workspace::new();
        let tab = opened(
            &mut workspace,
            Visit::at(place(&COLLECTION, "alpha", "users")),
            true,
        );
        workspace.open(document("alpha", "users/1"), false);
        assert_eq!(workspace.tab(tab).unwrap().visit().place.kind, DOCUMENT);
        workspace.back(tab);
        assert_eq!(workspace.tab(tab).unwrap().visit().place.kind, COLLECTION);
    }

    #[test]
    fn a_custom_title_is_trimmed_and_an_empty_one_restores_the_automatic_title() {
        firecraft_testkit::covers!("UX-307");
        let mut workspace = Workspace::new();
        let tab = opened(&mut workspace, document("alpha", "a"), true);
        assert!(workspace.rename(tab, Some("  Orders  ")));
        assert_eq!(workspace.tab(tab).unwrap().custom_title(), Some("Orders"));
        // The title survives navigation within the tab.
        workspace.open(document("alpha", "b"), false);
        assert_eq!(workspace.tab(tab).unwrap().custom_title(), Some("Orders"));
        let long = "x".repeat(500);
        workspace.rename(tab, Some(&long));
        assert_eq!(
            workspace
                .tab(tab)
                .unwrap()
                .custom_title()
                .map(|title| title.chars().count()),
            Some(limits::TITLE_CHARACTERS)
        );
        workspace.rename(tab, Some("   "));
        assert_eq!(workspace.tab(tab).unwrap().custom_title(), None);
    }

    #[test]
    fn recently_closed_keeps_twenty_and_reopens_where_the_tab_was() {
        firecraft_testkit::covers!("UX-308");
        let mut workspace = Workspace::new();
        let pane = workspace.focused_pane();
        let mut tabs = Vec::new();
        for index in 0..25 {
            tabs.push(opened(
                &mut workspace,
                document("alpha", &index.to_string()),
                true,
            ));
        }
        let mut visit = document("alpha", "kept");
        visit.detail.view = Some("columns".to_owned());
        let kept = opened(&mut workspace, visit.clone(), true);
        workspace.rename(kept, Some("Kept"));
        workspace.set_pinned(kept, true);
        for (index, tab) in tabs.iter().enumerate() {
            workspace.close(*tab, index.to_string());
        }
        workspace.close(kept, "Kept".to_owned());
        assert_eq!(workspace.closed().len(), limits::RECENTLY_CLOSED);
        assert_eq!(workspace.closed()[0].shown_title, "Kept");
        let back = workspace.reopen(0).unwrap();
        let reopened = workspace.tab(back).unwrap();
        assert_eq!(reopened.visit(), &visit);
        assert_eq!(reopened.custom_title(), Some("Kept"));
        assert!(reopened.pinned());
        assert!(!reopened.loaded());
        assert_eq!(workspace.locate(back), Some((pane, 0)));
        assert_eq!(workspace.closed().len(), limits::RECENTLY_CLOSED - 1);
        // A removed connection's tabs leave the list.
        workspace.remove_connection("alpha");
        assert!(workspace.closed().is_empty());
        assert!(workspace.is_empty());
    }

    #[test]
    fn changing_the_connection_keeps_the_place_and_history() {
        firecraft_testkit::covers!("UX-309");
        let mut workspace = Workspace::new();
        let tab = opened(&mut workspace, document("alpha", "a"), true);
        workspace.open(document("alpha", "b"), false);
        workspace.set_loaded(tab, true);
        assert!(workspace.change_connection(tab, "beta"));
        let kept = workspace.tab(tab).unwrap();
        assert_eq!(kept.visit().place.connection, "beta");
        assert_eq!(kept.visit().place.path.as_deref(), Some("b"));
        assert!(!kept.loaded());
        assert!(kept.can_go_back());
        assert!(
            !workspace.change_connection(tab, "beta"),
            "the same connection changes nothing"
        );
    }

    #[test]
    fn the_focus_moves_between_tabs_and_panes() {
        firecraft_testkit::covers!("UX-310");
        let mut workspace = Workspace::new();
        let first_pane = workspace.focused_pane();
        let a = opened(&mut workspace, document("alpha", "a"), true);
        let b = opened(&mut workspace, document("alpha", "b"), true);
        let c = opened(&mut workspace, document("alpha", "c"), true);
        assert!(workspace.cycle_tab(false));
        assert_eq!(
            workspace.focused_tab().unwrap().id(),
            a,
            "the first after the last"
        );
        assert!(workspace.cycle_tab(true));
        assert_eq!(workspace.focused_tab().unwrap().id(), c);
        assert!(workspace.go_to_tab(Some(2)));
        assert_eq!(workspace.focused_tab().unwrap().id(), b);
        assert!(!workspace.go_to_tab(Some(8)));
        assert!(workspace.go_to_tab(None));
        assert_eq!(workspace.focused_tab().unwrap().id(), c);
        let (second_pane, _) = workspace.split(Direction::Right).unwrap();
        assert!(workspace.focus_next_pane(false));
        assert_eq!(workspace.focused_pane(), first_pane);
        assert!(workspace.focus_next_pane(true));
        assert_eq!(workspace.focused_pane(), second_pane);
        // Moving a tab to the next pane takes it there, focused.
        workspace.focus(a);
        assert!(workspace.move_to_next_pane(a));
        assert_eq!(workspace.locate(a).map(|(pane, _)| pane), Some(second_pane));
        assert_eq!(workspace.focused_tab().unwrap().id(), a);
    }

    #[test]
    fn the_session_gives_back_the_same_workspace_not_loaded_and_without_history() {
        firecraft_testkit::covers!("UX-024");
        let mut workspace = Workspace::new();
        let overview = opened(&mut workspace, Visit::at(Place::overview("alpha")), true);
        let a = opened(&mut workspace, document("alpha", "a"), true);
        workspace.open(document("alpha", "a2"), false);
        workspace.set_detail(
            a,
            Detail {
                page_size: Some(50),
                query: Some(12),
                view: Some("columns".to_owned()),
                saved_view: Some("Recent".to_owned()),
            },
        );
        workspace.rename(a, Some("Mine"));
        workspace.set_pinned(overview, true);
        workspace.set_loaded(a, true);
        workspace.split(Direction::Right).unwrap();
        let b = opened(&mut workspace, document("beta", "b"), true);
        workspace.split(Direction::Below).unwrap();
        workspace.focus(b);
        workspace.close(overview, "Alpha".to_owned());
        workspace.reopen(0);
        workspace.focus(b);
        let session = workspace.session();
        let restored = Workspace::from_session(&session);
        assert_eq!(restored.session(), session);
        assert_eq!(restored.pane_count(), workspace.pane_count());
        assert_eq!(
            restored.focused_tab().unwrap().visit(),
            workspace.tab(b).unwrap().visit()
        );
        for tab in restored.tabs() {
            assert!(!tab.loaded(), "a restored tab is not loaded");
            assert_eq!(tab.history_len(), 1, "a restored tab has no history");
        }
        assert!(restored.closed().is_empty());
        let restored_tabs: Vec<(Visit, Option<String>, bool)> = restored
            .tabs()
            .iter()
            .map(|tab| (tab.visit().clone(), tab.title.clone(), tab.pinned()))
            .collect();
        let tabs: Vec<(Visit, Option<String>, bool)> = workspace
            .tabs()
            .iter()
            .map(|tab| (tab.visit().clone(), tab.title.clone(), tab.pinned()))
            .collect();
        assert_eq!(restored_tabs, tabs);
    }

    #[test]
    fn a_session_with_an_empty_pane_gives_its_place_to_its_neighbour() {
        firecraft_testkit::covers!("UX-024");
        let tab = SessionTab::of(&Tab::new(TabId(1), document("alpha", "a")));
        let session = Session {
            layout: SessionLayout::Split {
                direction: Direction::Right,
                ratio: f32::NAN,
                first: Box::new(SessionLayout::Pane(Vec::new())),
                second: Box::new(SessionLayout::Pane(vec![tab])),
            },
            focused: Some(SessionFocus { pane: 4, tab: 9 }),
        };
        let restored = Workspace::from_session(&session);
        assert_eq!(restored.pane_count(), 1);
        assert_eq!(restored.tabs().len(), 1);
        assert!(restored.focused_tab().is_some());
        let empty = Workspace::from_session(&Session {
            layout: SessionLayout::Pane(Vec::new()),
            focused: None,
        });
        assert!(empty.is_empty());
    }

    #[test]
    fn the_unsaved_mark_is_kept_on_the_tab() {
        firecraft_testkit::covers!("UX-365");
        let mut workspace = Workspace::new();
        let tab = opened(&mut workspace, document("alpha", "a"), true);
        workspace.set_unsaved(tab, true);
        assert!(workspace.tab(tab).unwrap().unsaved());
        let session = workspace.session();
        assert!(
            !Workspace::from_session(&session).tab_ids_unsaved(),
            "the session does not hold edits"
        );
    }

    impl Workspace {
        fn tab_ids_unsaved(&self) -> bool {
            self.tabs().iter().any(|tab| tab.unsaved())
        }
    }
}
